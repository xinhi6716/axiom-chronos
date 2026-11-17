use crate::{
    base::{proc, Failure, Res},
    graph, memory,
    orch::{self, packet::PacketExtras},
};
use std::{fs, path::Path};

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

fn sweep(repo: &Path, target: &str, extras: &mut PacketExtras) -> Res<()> {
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
    extras.sources.insert(
        "git".into(),
        match history.as_deref() {
            Some("") => "null result".into(),
            None => "skipped (history unavailable)".into(),
            Some(hit) => hit.into(),
        },
    );
    let config: serde_json::Value = match fs::read(repo.join(".mcp.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| Failure::new("invalid_json", e.to_string()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::Value::Null,
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    for name in [
        "issue-tracker",
        "slack",
        "linear",
        "notion",
        "datadog",
        "databricks",
        "sentry",
        "incidents",
    ] {
        let configured = config["mcpServers"]
            .as_object()
            .is_some_and(|s| s.contains_key(name));
        extras.sources.insert(
            name.into(),
            if configured {
                "skipped (connector not queried)"
            } else {
                "skipped (no connector)"
            }
            .into(),
        );
    }
    Ok(())
}

pub(super) fn collect(store: &Path, repo: &Path, wish: &str) -> Res<PacketExtras> {
    let (home, owner) = orch::storage_context(store);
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
