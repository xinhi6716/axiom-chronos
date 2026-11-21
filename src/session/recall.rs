use crate::{
    base::{proc, Failure, Res},
    graph, memory,
    orch::{self, packet::PacketExtras},
};
use serde::Deserialize;
use std::{fs, path::Path, time::Duration};

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let output = proc::cmd("git")
        .current_dir(repo)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn named_target<'a>(wish: &'a str, units: &[orch::Unit]) -> Option<&'a str> {
    let mut words = wish
        .split_whitespace()
        .map(|s| s.trim_matches(['`', '"', '\'', ',', ';', ':', '(', ')']));
    while let Some(word) = words.next() {
        if word.contains('/')
            || (word.contains('.') && !word.ends_with('.'))
            || units.iter().any(|u| u.track == word || u.id == word)
        {
            return Some(word);
        }
        if matches!(word, "module" | "bug" | "area" | "file" | "issue") {
            return words.next();
        }
    }
    None
}

fn git_history(repo: &Path, target: &str) -> String {
    let history = if target.contains('/') || target.contains('.') {
        git(
            repo,
            &[
                "--literal-pathspecs",
                "log",
                "-1",
                "--format=%h %s",
                "--",
                target,
            ],
        )
    } else {
        git(
            repo,
            &[
                "log",
                "-1",
                "--fixed-strings",
                "--regexp-ignore-case",
                "--grep",
                target,
                "--format=%h %s",
                "--",
            ],
        )
    };
    match history.as_deref() {
        Some("") => "null result".into(),
        None => "skipped (history unavailable)".into(),
        Some(hit) => hit.into(),
    }
}

#[derive(Deserialize)]
struct Source {
    id: String,
    #[serde(flatten)]
    probe: Probe,
}

#[derive(Deserialize)]
#[serde(tag = "probe", rename_all = "lowercase")]
enum Probe {
    Always,
    Command { argv: Vec<String> },
    Mcp { server: String },
}

fn sources() -> Res<Vec<Source>> {
    let invalid = |e: serde_json::Error| Failure::new("invalid_source_roster", e.to_string());
    include_str!("../../engine/pstack/sources.toml")
        .split("[[source]]")
        .skip(1)
        .map(|row| {
            let mut fields = serde_json::Map::new();
            for line in row
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.starts_with('#'))
            {
                let (key, value) = line
                    .split_once('=')
                    .ok_or_else(|| Failure::new("invalid_source_roster", line))?;
                fields.insert(
                    key.trim().into(),
                    serde_json::from_str(value.trim()).map_err(invalid)?,
                );
            }
            serde_json::from_value(fields.into()).map_err(invalid)
        })
        .collect()
}

fn github(repo: &Path, target: &str, probe: &[String]) -> Res<String> {
    let (executable, auth) = probe
        .split_first()
        .filter(|(cmd, _)| cmd.as_str() == "gh")
        .ok_or_else(|| Failure::new("invalid_source_roster", "expected a gh availability probe"))?;
    let cmd = match crate::base::resolve_command("AXIOM_GH_CMD", executable) {
        Ok(cmd) => cmd,
        Err(e) if e.kind == "not_installed" => return Ok("skipped (no connector)".into()),
        Err(e) => return Err(e),
    };
    let run = |args: &[String]| {
        let mut argv = cmd.clone();
        argv.extend_from_slice(args);
        crate::provenance::run_bounded(&argv, Some(repo), Duration::from_secs(10))
            .filter(|out| out.success)
    };
    if run(auth).is_none() {
        return Ok("skipped (no connector)".into());
    }
    let args = [
        "issue",
        "list",
        "--state",
        "all",
        "--search",
        target,
        "--json",
        "number,title,url",
    ];
    let Some(out) = run(&args.map(str::to_owned)) else {
        return Ok("skipped (query failed)".into());
    };
    #[derive(Deserialize)]
    struct Issue {
        number: u64,
        title: String,
        url: String,
    }
    let issues: Vec<Issue> = serde_json::from_str(&out.stdout)
        .map_err(|e| Failure::new("invalid_source_result", e.to_string()))?;
    if issues.is_empty() {
        return Ok("null result".into());
    }
    Ok(issues
        .into_iter()
        .map(|i| format!("#{} {} {}", i.number, i.title, i.url))
        .collect::<Vec<_>>()
        .join(" | "))
}

fn sweep(repo: &Path, target: &str, extras: &mut PacketExtras) -> Res<()> {
    let config: serde_json::Value = match fs::read(repo.join(".mcp.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| Failure::new("invalid_json", e.to_string()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Value::Null,
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    for source in sources()? {
        let result = match source.probe {
            Probe::Always if source.id == "git" => git_history(repo, target),
            Probe::Command { argv } if source.id == "github" => github(repo, target, &argv)?,
            Probe::Mcp { server } => {
                if config["mcpServers"].get(&server).is_some() {
                    "skipped (connector not queried)".into()
                } else {
                    "skipped (no connector)".into()
                }
            }
            _ => return Err(Failure::new("invalid_source_roster", source.id)),
        };
        extras.sources.insert(source.id, result);
    }
    Ok(())
}

pub(super) fn collect(store: &Path, repo: &Path, wish: &str) -> Res<PacketExtras> {
    let (home, owner) = orch::storage_context(store)?;
    let units = if store.join("units.tsv").is_file() {
        orch::read_units(store)?
    } else {
        vec![]
    };
    let target = named_target(wish, &units);
    let mut extras = PacketExtras {
        git_head: git(repo, &["rev-parse", "--verify", "HEAD"]),
        ..Default::default()
    };
    if let Some(t) = target {
        sweep(repo, t, &mut extras)?;
    }
    if home.join("memory").is_dir() {
        let mem = memory::Memory::open(&home)?;
        let digest = mem.digest(&owner.project, None)?;
        extras.digest.extend(
            digest["digest"]
                .as_str()
                .unwrap_or_default()
                .lines()
                .map(str::to_owned),
        );
        if let Some(t) = target.filter(|s| !memory::query_terms(s).is_empty()) {
            let result = mem.search(t, Some(&owner.project), 5)?;
            for e in result["entries"].as_array().into_iter().flatten() {
                extras.digest.push(format!(
                    "{}: {}{}",
                    e["id"],
                    e["summary"].as_str().unwrap_or_default(),
                    if e["stale"] == true { " [stale]" } else { "" }
                ));
            }
        }
    }
    let health = graph::code::health(&home, repo)?;
    extras.graph = Some(format!(
        "{}; {} indexed files; {} stale",
        health.state, health.files, health.stale_files
    ));
    for unit in units.iter().filter(|u| u.state == "verified") {
        let expected = orch::evidence(store, &unit.id)?
            .into_iter()
            .rfind(|e| e.kind == "verify");
        let current = orch::unit_brief(store, &unit.id)
            .ok()
            .map(|b| orch::snapshot(repo, &b.scope));
        if !expected
            .zip(current)
            .is_some_and(|(e, tree)| !tree.is_empty() && e.commit == tree)
        {
            extras.stale_units.insert(unit.id.clone());
        }
    }
    Ok(extras)
}
