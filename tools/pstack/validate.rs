use super::{
    enumerate, files,
    map::{parse_map, Mapping},
    potato, release_scope, sha,
    test_ref::{path_in, relative_path, rust_test},
};
use regex::Regex;
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
};

fn string<'a>(value: &'a Map<String, Value>, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}
fn list(value: Option<&Value>) -> Vec<&str> {
    value
        .and_then(Value::as_array)
        .map(|v| v.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}
fn function_text(repo: &Path, reference: &str) -> Option<String> {
    let (file, name) = reference.split_once("::")?;
    if file.ends_with(".py") && file.starts_with("tools/") {
        let text = fs::read_to_string(path_in(repo, file)?).ok()?;
        let pattern = format!(r"(?m)^\s*def\s+{}\s*\(", regex::escape(name));
        return Regex::new(&pattern).ok()?.is_match(&text).then_some(text);
    }
    if file.starts_with("tests/") || file.starts_with("src/") {
        rust_test(repo, reference).map(|(body, _)| body)
    } else {
        None
    }
}

fn named_test_path(reference: &str) -> bool {
    reference.split_once("::").is_some_and(|(file, name)| {
        (((file.starts_with("tests/") || file.starts_with("src/")) && file.ends_with(".rs"))
            || (file.starts_with("tools/") && file.ends_with(".py")))
            && relative_path(Path::new(file))
            && name.split("::").all(|part| !part.trim().is_empty())
    })
}
fn exists(repo: &Path, reference: &str) -> bool {
    if reference.contains("::") {
        function_text(repo, reference).is_some()
    } else {
        path_in(repo, reference).is_some_and(|p| p.exists())
    }
}

fn approved_deviation(id: &str, state: &str, ruling: &str) -> bool {
    if ruling == "AM-2026-11-25-193" {
        // The Pstack 0.15.48 sync: enforced mechanisms whose upstream text was removed, the
        // Potato-backed skip gate, owner model rules and the reframe command.
        return matches!(
            id,
            "GD-06" | "PK-15" | "PL-020" | "PL-053" | "PL-067" | "PL-075" | "PL-076" | "PL-079"
                | "PL-086" | "PL-087" | "SK-03" | "SK-04" | "SK-39"
        ) && matches!(state, "planned" | "mechanism" | "skill");
    }
    if ruling != "R13" {
        return false;
    }
    match id {
        // D11 and Pstack §3.5, as amended by the supreme review and PB-12.
        "GD-16" | "GD-33" | "GD-80" | "PK-04" | "PK-08" | "PK-12" | "PK-13" | "PK-14"
        | "PL-054" | "PL-064" | "PL-071" | "PL-072" | "PL-074" | "PM-39" | "SK-28" | "SK-42" => {
            state == "deviation"
        }
        "AG-02" | "AU-01" | "AU-04" | "AU-05" | "AU-07" | "GD-05" | "GD-58" | "GD-87"
        | "PK-06" | "PK-11" | "PK-15" | "PL-017" | "PL-018" | "PL-043" | "PL-047" | "PL-056"
        | "PL-079" | "PL-082" | "PL-133" | "PM-16" | "PM-24" | "PM-27" | "SK-32" | "SK-37"
        | "SK-38" | "SK-40" | "SK-52" | "SK-53" | "SK-56" => {
            matches!(state, "planned" | "mechanism" | "skill")
        }
        _ => false,
    }
}

fn fragment_paths(
    entries: impl Iterator<Item = std::io::Result<PathBuf>>,
    findings: &mut Vec<String>,
) -> Vec<PathBuf> {
    let mut paths: Vec<_> = entries
        .filter_map(|entry| {
            entry
                .inspect_err(|error| {
                    findings.push(format!("reading map directory entry: {error}"));
                })
                .ok()
        })
        .filter(|p| {
            p.extension().is_some_and(|e| e == "toml")
                && !p.file_name().is_some_and(|name| name == "potato.toml")
        })
        .collect();
    paths.sort();
    paths
}

#[test]
fn fixture_fragment_listing_errors_fail_closed() {
    let entries = [
        Ok(PathBuf::from("owner.toml")),
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "fixture fragment unreadable",
        )),
    ];
    let mut findings = Vec::new();
    let paths = fragment_paths(entries.into_iter(), &mut findings);
    assert_eq!(
        paths,
        [PathBuf::from("owner.toml")],
        "readable owner fragments stay visible"
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.contains("fixture fragment unreadable")),
        "a failed directory entry must block the drift guard"
    );
}

fn mappings(maps: &Path, findings: &mut Vec<String>) -> Vec<(String, Mapping)> {
    let Ok(dir) = fs::read_dir(maps) else {
        findings.push(format!("missing map fragments {}", maps.display()));
        return Vec::new();
    };
    let paths = fragment_paths(dir.map(|entry| entry.map(|entry| entry.path())), findings);
    let mut out = Vec::new();
    for path in paths {
        match fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|s| parse_map(&s))
        {
            Ok(map) => out.push((
                path.file_stem().unwrap().to_string_lossy().into_owned(),
                map,
            )),
            Err(e) => findings.push(format!("{}: {e}", path.display())),
        }
    }
    if !out.iter().any(|(name, _)| name == "pstack-drift-guard") {
        findings.push("missing pstack-drift-guard.toml".into());
    }
    out
}

fn validate_entry(
    repo: &Path,
    owner: &str,
    entry: &Map<String, Value>,
    rulings: &[&str],
    findings: &mut Vec<String>,
) {
    let id = string(entry, "id");
    let state = string(entry, "state");
    for key in ["code"] {
        if entry.get(key).is_some_and(|v| {
            v.as_array().is_none_or(|a| {
                a.iter()
                    .any(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
            })
        }) {
            findings.push(format!("{id}: {key} must be an array of nonempty strings"));
        }
    }
    if entry.get("adds_change").is_some_and(|v| !v.is_boolean()) {
        findings.push(format!("{id}: adds_change must be boolean"));
    }
    if entry.get("tests").is_some_and(|v| {
        v.as_array()
            .is_none_or(|a| a.iter().any(|v| !v.is_object()))
    }) {
        findings.push(format!("{id}: tests must be an array of test references"));
    }
    if string(entry, "module") != owner {
        findings.push(format!("{id}: wrong module in {owner}.toml"));
    }
    if !["planned", "mechanism", "skill", "deviation"].contains(&state) {
        findings.push(format!("{id}: invalid state {state}"));
    }
    let code = list(entry.get("code"));
    let tests = entry
        .get("tests")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if state != "deviation" {
        if code.is_empty() || tests.is_empty() {
            findings.push(format!("{id}: needs code and named tests"));
        }
        for reference in &code {
            let (file, symbol) = reference.split_once("::").unwrap_or((reference, ""));
            if state == "planned" {
                if !relative_path(Path::new(file)) || reference.ends_with("::") {
                    findings.push(format!("{id}: invalid planned code path {reference}"));
                }
                continue;
            }
            if let Some(path) = path_in(repo, file).filter(|p| p.is_file()) {
                if !symbol.is_empty() {
                    let text = fs::read_to_string(path).unwrap_or_default();
                    let pattern = format!(r"\b{}\b", regex::escape(symbol));
                    if !Regex::new(&pattern).unwrap().is_match(&text) {
                        findings.push(format!("{id}: missing code symbol {reference}"));
                    }
                }
            } else {
                findings.push(format!("{id}: missing code path {reference}"));
            }
        }
        if !code.is_empty()
            && code.iter().all(|p| {
                matches!(
                    p.split("::").next().unwrap().rsplit('.').next(),
                    Some("md" | "txt")
                )
            })
        {
            let loader = state == "skill"
                && tests.iter().any(|t| {
                    let reference = t.get("fn").and_then(Value::as_str).unwrap_or("");
                    reference.starts_with("tests/pstack_skills.rs::")
                        && function_text(repo, reference).is_some_and(|body| {
                            code.iter()
                                .all(|p| body.contains(p.split("::").next().unwrap()))
                        })
                });
            if !loader {
                findings.push(format!(
                    "{id}: markdown-only entry lacks a named skill loader test"
                ));
            }
        }
        if state != "planned"
            && (string(entry, "today") != "mechanism"
                || entry.get("adds_change") == Some(&Value::Bool(true)))
            && !tests
                .iter()
                .any(|t| t.get("first").and_then(Value::as_str) == Some("beta1-red"))
        {
            findings.push(format!("{id}: needs beta1-red test"));
        }
    }
    for test in &tests {
        let name = test.get("fn").and_then(Value::as_str).unwrap_or("");
        if !named_test_path(name) || (state != "planned" && function_text(repo, name).is_none()) {
            findings.push(format!("{id}: missing named test {name}"));
        }
        if !matches!(
            test.get("first").and_then(Value::as_str),
            Some("beta1-red" | "pre-existing")
        ) {
            findings.push(format!("{id}: invalid first evidence for {name}"));
        }
        if let Some(platforms) = test.get("platforms") {
            let names = list(Some(platforms));
            if names.is_empty()
                || names.iter().any(|p| !["windows", "linux"].contains(p))
                || names.len() != platforms.as_array().map(Vec::len).unwrap_or(0)
            {
                findings.push(format!("{id}: invalid platforms for {name}"));
            }
        }
    }
    if state == "deviation" || entry.contains_key("deviation") {
        let deviation = entry.get("deviation").and_then(Value::as_object);
        if let Some(d) = deviation {
            let evidence = list(d.get("evidence"));
            let ruling = string(d, "ruling");
            if string(d, "reason").trim().is_empty()
                || evidence.is_empty()
                || evidence.iter().any(|e| !exists(repo, e))
            {
                findings.push(format!(
                    "{id}: deviation needs a reason and existing evidence"
                ));
            }
            if !rulings.contains(&ruling) || !approved_deviation(id, state, ruling) {
                let kind = if state == "deviation" { "full" } else { "partial" };
                findings.push(format!(
                    "{id}: {kind} deviation is not authorized by ruling {ruling}"
                ));
            }
        } else {
            findings.push(format!("{id}: missing deviation"));
        }
    }
}

pub fn check_tree(root: &Path, maps: &Path, repo: &Path) -> Vec<String> {
    let mut findings = Vec::new();
    let all = match files(root) {
        Ok(v) => v,
        Err(e) => return vec![e],
    };
    let units = match enumerate(root) {
        Ok(v) => v,
        Err(e) => return vec![e],
    };
    let fragments = mappings(maps, &mut findings);
    let Some((_, main)) = fragments
        .iter()
        .find(|(name, _)| name == "pstack-drift-guard")
    else {
        return findings;
    };
    let version = string(&main.metadata, "pstack_version");
    if version.is_empty() {
        findings.push("pstack-drift-guard.toml: missing pstack_version".into());
    }
    let source: Value = all
        .get("SOURCE.json")
        .and_then(|bytes| serde_json::from_slice(bytes).ok())
        .unwrap_or(Value::Null);
    if source.get("version").and_then(Value::as_str) != Some(version) {
        findings.push("SOURCE.json version differs from pstack-drift-guard.toml".into());
    }
    for path in ["plugin.json", ".cursor-plugin/plugin.json"] {
        let manifest: Value = all
            .get(path)
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or(Value::Null);
        if manifest.get("version").and_then(Value::as_str) != Some(version) {
            findings.push(format!(
                "{path} version differs from pstack-drift-guard.toml"
            ));
        }
    }
    if let Some(hashes) = source.get("files").and_then(Value::as_object) {
        for (path, bytes) in &all {
            if path == "SOURCE.json" {
                continue;
            }
            if hashes.get(path).and_then(Value::as_str) != Some(sha(bytes).as_str()) {
                findings.push(format!(
                    "SOURCE.json raw sha256 mismatch or unmapped file {path}"
                ));
            }
        }
        for path in hashes.keys() {
            if !all.contains_key(path) {
                findings.push(format!("SOURCE.json stale file {path}"));
            }
        }
    } else {
        findings.push("SOURCE.json missing files sha256 table".into());
    }
    if all.get("LICENSE") != fs::read(repo.join("licenses/pstack-MIT.txt")).ok().as_ref()
        || !all.contains_key("LICENSE")
    {
        findings.push("LICENSE differs from licenses/pstack-MIT.txt".into());
    }
    let actual: BTreeSet<_> = units.iter().map(|u| u.id.as_str()).collect();
    for unit in &units {
        match main.units.get(&unit.id) {
            None => findings.push(format!("unmapped unit {}", unit.id)),
            Some(value) => {
                let rows = list(value.get("rows"));
                if rows.is_empty() {
                    findings.push(format!("{} has no row", unit.id));
                }
                for row in &rows {
                    if !valid_row(row) {
                        findings.push(format!("{} unknown matrix row {row}", unit.id));
                    }
                }
                if value.get("sha256").and_then(Value::as_str) != Some(&unit.text_hash) {
                    findings.push(format!(
                        "{} stale sha256; rows {}",
                        unit.id,
                        rows.join(", ")
                    ));
                }
            }
        }
    }
    for id in main.units.keys() {
        if !actual.contains(id.as_str()) {
            findings.push(format!("stale unit {id}"));
        }
    }
    let rulings = list(main.metadata.get("rulings"));
    let mut seen = BTreeSet::new();
    let required_ports = [
        "watch-pr/cli.test.ts",
        "watch-pr/github.test.ts",
        "watch-pr/policy.test.ts",
    ];
    if main
        .units
        .values()
        .any(|v| list(v.get("rows")).contains(&"PK-07"))
    {
        for name in [
            "deslop",
            "control-cli",
            "control-ui",
            "create-skill",
            "autopilot",
        ] {
            let rows = list(main.external.get(name));
            if rows.is_empty() || rows.iter().any(|r| !valid_row(r)) {
                findings.push(format!(
                    "PK-07: external skill {name} needs matrix row links"
                ));
            }
        }
    }
    if main
        .units
        .values()
        .any(|v| list(v.get("rows")).contains(&"PM-42"))
    {
        for suffix in required_ports {
            let upstream = format!("skills/poteto-mode/scripts/{suffix}");
            if !fragments
                .iter()
                .flat_map(|(_, m)| &m.ports)
                .any(|p| string(p, "upstream") == upstream)
            {
                findings.push(format!("PM-42 missing Rust port for {upstream}"));
            }
        }
    }
    let anchored: BTreeSet<&str> = main
        .units
        .values()
        .flat_map(|unit| list(unit.get("rows")))
        .chain(main.external.values().flat_map(|rows| list(Some(rows))))
        .collect();
    let mut port_sources = BTreeSet::new();
    for (owner, fragment) in &fragments {
        for entry in &fragment.entries {
            let id = string(entry, "id");
            if !anchored.contains(id) {
                findings.push(format!(
                    "orphaned entry {id} in {owner}.toml: no vendored unit links this row"
                ));
            }
        }
        if owner != "pstack-drift-guard"
            && (!fragment.units.is_empty() || !fragment.metadata.is_empty())
        {
            findings.push(format!(
                "{owner}.toml: crosswalk/metadata belongs to pstack-drift-guard"
            ));
        }
        for entry in &fragment.entries {
            let id = string(entry, "id");
            if !valid_row(id) {
                findings.push(format!("unknown matrix entry {id}"));
            }
            if !seen.insert(id) {
                findings.push(format!("duplicate entry {id}"));
            }
            validate_entry(repo, owner, entry, &rulings, &mut findings);
        }
        for port in &fragment.ports {
            if !port_sources.insert(string(port, "upstream")) {
                findings.push(format!("duplicate Rust port {}", string(port, "upstream")));
            }
            validate_port(root, repo, port, &mut findings);
        }
    }
    findings
}

fn valid_row(id: &str) -> bool {
    include_str!("../../tests/fixtures/pstack_drift/matrix-rows.txt")
        .lines()
        .any(|line| line.trim() == id)
}

fn validate_port(root: &Path, repo: &Path, port: &Map<String, Value>, findings: &mut Vec<String>) {
    let upstream = string(port, "upstream");
    let hash = path_in(root, upstream)
        .and_then(|p| fs::read(p).ok())
        .map(|bytes| sha(&bytes));
    if hash.as_deref() != Some(string(port, "sha256")) {
        findings.push(format!("Rust port stale upstream {upstream}"));
    }
    let target = string(port, "port");
    if !target.starts_with("tests/") || rust_test(repo, target).is_none() {
        findings.push(format!("missing Rust port {target} for {upstream}"));
    }
    if string(port, "state") != "ported" {
        findings.push(format!("Rust port {upstream} not ported"));
    }
}

fn release_commit(repo: &Path) -> Result<String, String> {
    fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
        let output = axiom::base::proc::cmd("git")
            .arg("--no-optional-locks")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(format!(
                "cannot identify release tree: {}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }
    let commit = git(repo, &["rev-parse", "HEAD"])?;
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid release commit".into());
    }
    let status = git(repo, &["status", "--porcelain", "--untracked-files=all"])?;
    if !status.is_empty() {
        return Err(format!("dirty release tree: {status}"));
    }
    Ok(commit)
}

pub fn check_release(root: &Path, maps: &Path, repo: &Path) -> Vec<String> {
    let mut findings = check_tree(root, maps, repo);
    let fragments = mappings(maps, &mut findings);
    let Some((_, main)) = fragments.iter().find(|(n, _)| n == "pstack-drift-guard") else {
        return findings;
    };
    let entries: BTreeMap<_, _> = fragments
        .iter()
        .flat_map(|(_, m)| &m.entries)
        .map(|e| (string(e, "id"), e))
        .collect();
    for unit in main.units.values() {
        for row in list(unit.get("rows")) {
            if !entries.contains_key(row) {
                findings.push(format!("missing release entry {row}"));
            }
        }
    }
    for (name, rows) in &main.external {
        for row in list(Some(rows)) {
            if !entries.contains_key(row) {
                findings.push(format!(
                    "PK-07: external skill {name} missing release entry {row}"
                ));
            }
        }
    }
    let Some(evidence_path) = env::var_os("AXIOM_PSTACK_EVIDENCE").map(PathBuf::from) else {
        findings.push("AXIOM_PSTACK_EVIDENCE must name evidence JSON lines".into());
        return findings;
    };
    let evidence_text = match fs::read_to_string(&evidence_path) {
        Ok(evidence) => evidence,
        Err(error) => {
            findings.push(format!(
                "AXIOM_PSTACK_EVIDENCE ({}): {error}",
                evidence_path.display()
            ));
            return findings;
        }
    };
    let mut evidence = Vec::new();
    for line in evidence_text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(line) {
            Ok(v) => evidence.push(v),
            Err(e) => findings.push(format!("invalid release evidence: {e}")),
        }
    }
    let commit = release_commit(repo);
    if let Err(e) = &commit {
        findings.push(e.clone());
    }
    let readiness_path = "docs/release-readiness-3.0.0.md";
    let readiness = match fs::read_to_string(repo.join(readiness_path)) {
        Ok(readiness) => readiness,
        Err(error) => {
            findings.push(format!("{readiness_path}: {error}"));
            return findings;
        }
    };
    let sections = release_scope::readiness_sections(&readiness);
    for title in ["Fail-first evidence", "Pstack adoption"] {
        if !sections.contains_key(title) {
            findings.push(format!("{readiness_path} lacks ## {title}"));
        }
    }
    let reds = sections.get("Fail-first evidence").into_iter().flatten();
    let adoption = sections.get("Pstack adoption").into_iter().flatten();
    let planned = sections
        .get("Planned (3.1)")
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut deferrals = release_scope::readiness_rows(planned);
    let rulings = list(main.metadata.get("rulings"));
    match potato::read_rows(repo) {
        Ok(rows) => {
            findings.extend(potato::check_rows(&rows, potato::ROW_COUNT));
            findings.extend(potato::check_adopted(repo, &rows));
            findings.extend(
                rows.iter()
                    .filter(|row| string(row, "state") == "planned")
                    .filter_map(|row| {
                        let id = string(row, "id");
                        release_scope::check_deferral(
                            id,
                            string(row, "owner"),
                            row,
                            &rulings,
                            deferrals.remove(id).flatten(),
                        )
                    }),
            );
        }
        Err(error) => findings.push(error),
    }
    for (id, entry) in &entries {
        if string(entry, "state") == "planned" {
            findings.extend(release_scope::check_deferral(
                id,
                string(entry, "module"),
                entry,
                &rulings,
                deferrals.remove(id).flatten(),
            ));
            continue;
        }
        if let Some(tests) = entry.get("tests").and_then(Value::as_array) {
            for test in tests {
                let name = test.get("fn").and_then(Value::as_str).unwrap_or("");
                let platform = "windows";
                if test
                    .get("platforms")
                    .is_none_or(|platforms| list(Some(platforms)).contains(&platform))
                {
                    let row = evidence.iter().rev().find(|e| {
                        e.get("test").and_then(Value::as_str) == Some(name)
                            && e.get("platform").and_then(Value::as_str) == Some(platform)
                            && commit.as_ref().ok().is_some_and(|c| {
                                e.get("commit").and_then(Value::as_str) == Some(c.as_str())
                            })
                    });
                    let green = row.is_some_and(|e| {
                        e.get("status").and_then(Value::as_str) == Some("green")
                            && e.get("exit_code").and_then(Value::as_i64) == Some(0)
                            && e.get("skipped").and_then(Value::as_u64) == Some(0)
                    });
                    if !green {
                        findings.push(format!(
                            "{id}: {name} lacks exact-tree green evidence on {platform}"
                        ));
                    }
                }
                if test.get("first").and_then(Value::as_str) == Some("beta1-red") {
                    let red = reds.clone().any(|line| {
                        let row = line.trim();
                        let mut cells = row
                            .strip_prefix('|')
                            .unwrap_or(row)
                            .splitn(4, '|')
                            .map(str::trim);
                        let (Some(test), Some(tree), Some("FAIL"), Some(assertion)) =
                            (cells.next(), cells.next(), cells.next(), cells.next())
                        else {
                            return false;
                        };
                        let reference = test
                            .strip_prefix('`')
                            .and_then(|test| test.strip_suffix('`'))
                            .unwrap_or(test);
                        reference == name
                            && (tree.contains("stub") || tree.contains("deddcbde"))
                            && assertion.contains("assertion")
                            && !line.contains("error[E")
                    });
                    if !red {
                        findings.push(format!(
                            "{id}: {name} lacks named-assertion fail-first evidence on stub tree"
                        ));
                    }
                }
            }
        }
        if let Some(d) = entry.get("deviation").and_then(Value::as_object) {
            if !adoption.clone().any(|line| {
                let mut identifiers =
                    line.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
                identifiers.clone().any(|token| token == *id)
                    && identifiers.any(|token| token == string(d, "ruling"))
                    && line.contains(string(d, "reason"))
            }) {
                findings.push(format!(
                    "{id}: deviation missing reason/ruling in Pstack adoption"
                ));
            }
        }
    }
    findings.extend(
        deferrals
            .into_keys()
            .map(|id| format!("{id}: Planned (3.1) readiness row has no approved planned entry")),
    );
    findings
}
