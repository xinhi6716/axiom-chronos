use super::{append_row, digest, invalid, io, load_rows, now_ms, parse_portable, run_portable};
use crate::base::{self, Failure, Res};
use crate::seams::contracts::{BridgeCall, Requirement, UnitId};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BabysitPlan {
    pub ordered_blockers: Vec<(&'static str, String)>,
    pub auto_merge: bool,
}

fn bridge_call_for_require(unit: &UnitId, target: &str) -> Res<BridgeCall> {
    let target = target.trim();
    if !matches!(target, "chronos:reviewer" | "engine-astra:" | "chronos:pm-qa") {
        return Err(invalid(format!("unknown review requirement {target:?}")));
    }
    Ok(BridgeCall {
        tool: "orch".into(),
        args: vec![
            "review".into(),
            unit.as_str().into(),
            "--reviewer".into(),
            target.into(),
        ],
    })
}

pub fn requirements(store: &Path, unit: &UnitId) -> Res<Vec<Requirement>> {
    let mut out = Vec::new();
    for (idx, row) in super::super::evidence(store, unit.as_str())?
        .into_iter()
        .filter(|r| r.kind == "require")
        .enumerate()
    {
        let call = bridge_call_for_require(unit, &row.command)?;
        out.push(Requirement {
            unit: unit.clone(),
            id: format!("require-{}", idx + 1),
            text: format!("required review: {}", row.command),
            call,
        });
    }
    for row in load_rows(&store.join("evidence/requirements.jsonl"))? {
        if let Ok(req) = serde_json::from_value::<Requirement>(row) {
            if req.unit == *unit {
                out.push(req);
            }
        }
    }
    Ok(out)
}

pub fn record_requirement(store: &Path, req: &Requirement) -> Res<()> {
    if req.id.trim().is_empty()
        || req.call.tool.trim().is_empty()
        || req.call.args.is_empty()
    {
        return Err(invalid(
            "every recorded requirement must name a non-empty bridge tool and arguments",
        ));
    }
    let value = serde_json::to_value(req).map_err(invalid)?;
    append_row(&store.join("evidence/requirements.jsonl"), &value)
}

fn claims_perf_ceiling(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "no further gain",
        "hardware ceiling",
        "perf ceiling",
        "performance ceiling",
        "ceiling reached",
        "at the ceiling",
        "cannot be optimized further",
        "no further speedup",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

pub fn check_perf_ceiling_claim(text: &str, artifact: Option<&Path>) -> Res<()> {
    if !claims_perf_ceiling(text) {
        return Ok(());
    }
    let Some(path) = artifact else {
        return Err(Failure::new(
            "ungrounded_perf_claim",
            "perf ceiling or no-further-gain claim requires a measurement artifact",
        ));
    };
    if !path.is_file() {
        return Err(Failure::new(
            "ungrounded_perf_claim",
            format!("measurement artifact does not exist: {}", path.display()),
        ));
    }
    let data = fs::read_to_string(path).map_err(io)?;
    if data.trim().is_empty() {
        return Err(Failure::new(
            "ungrounded_perf_claim",
            format!("measurement artifact is empty: {}", path.display()),
        ));
    }
    if path.extension().is_some_and(|e| e == "json") {
        let _: Value = serde_json::from_str(&data).map_err(|e| {
            Failure::new(
                "ungrounded_perf_claim",
                format!("invalid JSON measurement artifact {}: {e}", path.display()),
            )
        })?;
    }
    Ok(())
}

pub(crate) fn check_unit_ceiling(store: &Path, repo: &Path, unit: &str) -> Res<()> {
    base::require_slug("unit", unit)?;
    let report = store.join("reports").join(format!("{unit}.md"));
    let message = match crate::storage::archive::read_to_string(&report) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(io(err)),
    };
    if !claims_perf_ceiling(&message) {
        return Ok(());
    }
    let scope = super::super::unit_brief(store, unit)?.scope;
    let tree = super::tree_for(repo, &scope)?;
    let attempt = super::super::evidence::current_attempt(store, unit)?;
    let receipt = load_rows(&store.join("evidence/proof.jsonl"))?
        .into_iter()
        .rfind(|r| r["unit"] == unit)
        .filter(|r| {
            r["v"] == 1
                && r["tree"] == tree
                && attempt
                    .as_ref()
                    .is_none_or(|id| r["attempt_id"].as_str() == Some(id.as_str()))
                && r["e04_proof"]["status"] == "PASS"
                && r["e04_proof"]["kind"] == "profile_pair"
        });
    let artifact = receipt
        .as_ref()
        .and_then(|r| r["e04_proof"]["artifact"].as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|reference| {
            let evidence = store.join(reference);
            if evidence.is_file() {
                evidence
            } else {
                repo.join(reference)
            }
        });
    check_perf_ceiling_claim(&message, artifact.as_deref())
}

pub(super) fn extract_error_paths(output: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        let candidate = trimmed
            .strip_prefix("-->")
            .or_else(|| trimmed.split_once("panicked at ").map(|(_, rest)| rest))
            .map(str::trim);
        if let Some(rest) = candidate {
            let drive = rest.as_bytes().get(1) == Some(&b':')
                && rest.as_bytes().get(2).is_some_and(|p| matches!(p, b'/' | b'\\'));
            let start = if drive { 2 } else { 0 };
            let end = rest[start..].find(':').map_or(rest.len(), |end| start + end);
            let path_part = rest[..end].trim();
            if !path_part.is_empty() {
                paths.push(path_part.replace('\\', "/"));
            }
        }
    }
    paths
}

pub(super) fn infra_signature(output: &str, timed_out: bool) -> Option<Vec<String>> {
    if timed_out {
        return Some(vec!["deadline".into()]);
    }
    let mut diagnostics = Vec::new();
    for line in output.lines() {
        for marker in [
            "STATUS_ACCESS_VIOLATION",
            "internal compiler error",
            "No space left on device",
        ] {
            if let Some(offset) = line.find(marker) {
                diagnostics.push(line[offset..].trim_end().to_owned());
            }
        }
    }
    diagnostics.sort_unstable();
    diagnostics.dedup();
    (!diagnostics.is_empty()).then_some(diagnostics)
}

pub fn classify_failure(diff_paths: &[String], output: &str, timed_out: bool) -> &'static str {
    if infra_signature(output, timed_out).is_some() {
        return "infra";
    }
    let norm_diff: Vec<String> = diff_paths
        .iter()
        .map(|p| {
            p.replace('\\', "/")
                .trim_start_matches("./")
                .trim_end_matches('/')
                .to_owned()
        })
        .collect();
    let referenced = extract_error_paths(output);
    if !referenced.is_empty()
        && !norm_diff.is_empty()
        && referenced.iter().all(|path| {
            let norm = path.trim_start_matches("./");
            !norm_diff
                .iter()
                .any(|d| {
                    d.is_empty()
                        || d == "."
                        || norm == d
                        || norm.ends_with(&format!("/{d}"))
                        || norm.starts_with(&format!("{d}/"))
                        || norm.contains(&format!("/{d}/"))
                })
        })
    {
        return "stale_base";
    }
    "real"
}

pub fn record_ci_observation(
    store: &Path,
    tree: &str,
    platform: &str,
    run_id: &str,
    exit: i32,
    command: &str,
    toolchain: &str,
    verified: bool,
) -> Res<Value> {
    if !["windows", "linux"].contains(&platform) {
        return Err(invalid("platform must be windows or linux"));
    }
    if tree.trim().is_empty()
        || run_id.trim().is_empty()
        || command.trim().is_empty()
        || toolchain.trim().is_empty()
    {
        return Err(invalid(
            "CI observation requires non-empty tree, run_id, command and toolchain",
        ));
    }
    if exit == 0 {
        return Err(invalid("external CI pass requires a trusted provenance provider"));
    }
    let row = json!({
        "v": 1,
        "tree": tree,
        "platform": platform,
        "run_id": run_id,
        "exit": exit,
        "command": command,
        "toolchain": toolchain,
        "provenance": "ci",
        "verified": verified,
        "ts_ms": now_ms(),
    });
    append_row(&store.join("evidence/ci.jsonl"), &row)?;
    Ok(row)
}

pub fn classify_babysit_blockers(
    conflicts: &[String],
    review_threads: &[String],
    ci_failures: &[String],
) -> BabysitPlan {
    let mut ordered = Vec::new();
    for item in conflicts {
        ordered.push(("conflict", item.clone()));
    }
    for item in review_threads {
        ordered.push(("review_thread", item.clone()));
    }
    for item in ci_failures {
        ordered.push(("ci", item.clone()));
    }
    BabysitPlan {
        ordered_blockers: ordered,
        auto_merge: false,
    }
}

fn oid(tree: &str) -> Res<&str> {
    tree.strip_prefix("tree:")
        .unwrap_or(tree)
        .trim()
        .chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| tree.strip_prefix("tree:").unwrap_or(tree).trim())
        .filter(|s| matches!(s.len(), 40 | 64))
        .ok_or_else(|| invalid(format!("invalid tree snapshot: {tree}")))
}

fn checkout_tree(repo: &Path, tree_oid: &str, dir: &Path) -> Res<()> {
    fs::create_dir_all(dir).map_err(io)?;
    let index = dir.with_extension("index");
    let run = |args: &[String]| -> Res<()> {
        let out = base::proc::cmd("git")
            .current_dir(repo)
            .env("GIT_INDEX_FILE", &index)
            .args(args)
            .output()
            .map_err(io)?;
        if !out.status.success() {
            return Err(invalid(String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(())
    };
    run(&["read-tree".into(), tree_oid.to_owned()])?;
    run(&[
        "checkout-index".into(),
        "--all".into(),
        format!("--prefix={}/", dir.display()),
    ])?;
    let _ = fs::remove_file(&index);
    Ok(())
}

pub fn run_regression_lane(
    store: &Path,
    repo: &Path,
    base_tree: &str,
    head_tree: &str,
    command: &str,
) -> Res<Value> {
    let cmd = parse_portable(command)?;
    let base_oid = oid(base_tree)?;
    let head_oid = oid(head_tree)?;
    let root = store.join("scratch/regression").join(base::unique());
    let base_dir = root.join("base");
    let head_dir = root.join("head");
    let run_leg = |tree_oid: &str, dir: &Path| -> Res<i32> {
        checkout_tree(repo, tree_oid, dir)?;
        let home = dir.with_extension("home");
        let (env, _) = super::isolated_env(&home, dir)?;
        let res = run_portable(&cmd, dir, Duration::from_secs(600), &env);
        let _ = fs::remove_dir_all(&home);
        res.map(|r| if r.timed_out && r.exit_code == 0 { 124 } else { r.exit_code })
    };
    let base_res = run_leg(base_oid, &base_dir);
    let head_res = run_leg(head_oid, &head_dir);
    let _ = fs::remove_dir_all(&root);
    let base_exit = base_res?;
    let head_exit = head_res?;
    let classification = match (base_exit == 0, head_exit == 0) {
        (true, true) => "pass",
        (true, false) => "regression",
        (false, false) => "base_failure",
        (false, true) => "fixed_on_head",
    };
    let row = json!({
        "v": 1,
        "base_tree": base_tree,
        "head_tree": head_tree,
        "command": command,
        "base_exit": base_exit,
        "head_exit": head_exit,
        "classification": classification,
        "ts_ms": now_ms(),
    });
    append_row(&store.join("evidence/regression.jsonl"), &row)?;
    Ok(row)
}

fn has_ident(text: &str, symbol: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|tok| tok == symbol)
}

fn walk_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Res<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir).map_err(io)? {
        let path = entry.map_err(io)?.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target" || n == ".git") {
                continue;
            }
            walk_rs_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn extract_directive_tokens(contract: &str, keyword: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for line in contract.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        for pair in words.windows(2) {
            if pair[0] == keyword {
                let cleaned = pair[1]
                    .trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != ':')
                    .to_owned();
                if !cleaned.is_empty() {
                    tokens.push(cleaned);
                }
            }
        }
    }
    tokens
}

pub fn check_legacy_symbols(store: &Path, module: &str, repo: &Path) -> Res<()> {
    let spec = super::module_spec(store, module)?;
    let exempt: BTreeSet<String> = extract_directive_tokens(&spec.contract, "EXTERNAL_COMPAT")
        .into_iter()
        .collect();
    let legacy: Vec<String> = extract_directive_tokens(&spec.contract, "LEGACY")
        .into_iter()
        .filter(|sym| !exempt.contains(sym))
        .collect();
    if legacy.is_empty() {
        return Ok(());
    }
    let mut files = Vec::new();
    walk_rs_files(&repo.join("src"), &mut files)?;
    for path in files {
        let text = fs::read_to_string(&path).map_err(io)?;
        for (idx, line) in text.lines().enumerate() {
            for sym in &legacy {
                if has_ident(line, sym) {
                    let rel = path
                        .strip_prefix(repo)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    return Err(Failure::new(
                        "legacy_symbol_present",
                        format!(
                            "LEGACY symbol {sym} for module {module} is still present at {rel}:{}",
                            idx + 1
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn declared_breaks(store: &Path, repo: &Path) -> Res<Vec<(String, String)>> {
    let mut breaks = Vec::new();
    let map_path = store.join("modules.md");
    if map_path.is_file() {
        let map = super::super::parse_map(&crate::base::read_view::read_to_string(&map_path).map_err(io)?)
            .map_err(invalid)?;
        for m in map.modules {
            let words: Vec<&str> = m.contract.split_whitespace().collect();
            let mut i = 0;
            while i + 3 < words.len() {
                if words[i] == "BREAKS" && words[i + 2] == "UNTIL" {
                    let target = words[i + 1].trim_end_matches([',', ';', '.']).to_owned();
                    let owner = words[i + 3].trim_end_matches([',', ';', '.']).to_owned();
                    if !target.is_empty() && !owner.is_empty() {
                        breaks.push((target, owner));
                    }
                    i += 4;
                } else {
                    i += 1;
                }
            }
        }
    }
    let reg_path = repo.join("engine/registry/gates.json");
    if reg_path.is_file() {
        if let Ok(reg) = serde_json::from_slice::<Value>(&fs::read(&reg_path).map_err(io)?) {
            for entry in reg["breaks"].as_array().into_iter().flatten() {
                if let (Some(target), Some(owner)) =
                    (entry["target"].as_str(), entry["until"].as_str())
                {
                    breaks.push((target.to_owned(), owner.to_owned()));
                }
            }
        }
    }
    Ok(breaks)
}

fn module_is_verified(store: &Path, module: &str) -> Res<bool> {
    if !store.join("units.tsv").is_file() {
        return Ok(false);
    }
    let units = super::super::read_units(store)?;
    let standing: Vec<_> = units
        .iter()
        .filter(|u| u.track == module && u.superseded_by().is_none())
        .collect();
    Ok(!standing.is_empty() && standing.iter().all(|u| u.state == "verified"))
}

pub fn break_is_tolerated(store: &Path, repo: &Path, target: &str) -> Res<bool> {
    for (declared, owner) in declared_breaks(store, repo)? {
        if declared == target && !module_is_verified(store, &owner)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn check_active_breaks(store: &Path, repo: &Path) -> Res<()> {
    for (declared, owner) in declared_breaks(store, repo)? {
        if !module_is_verified(store, &owner)? {
            return Err(Failure::new(
                "not_done",
                format!("unresolved BREAKS {declared} UNTIL {owner}"),
            ));
        }
    }
    Ok(())
}

pub fn record_module_red(
    store: &Path,
    module: &str,
    base_tree: &str,
    exit_code: i32,
    reason: &str,
) -> Res<()> {
    if module.trim().is_empty() || base_tree.trim().is_empty() || reason.trim().is_empty() {
        return Err(invalid("module RED requires module, base_tree and reason"));
    }
    let is_char = reason.starts_with("characterization:");
    if exit_code == 0 && !is_char {
        return Err(invalid(
            "module RED must exit non-zero unless recording an explicit characterization: reason",
        ));
    }
    let row = json!({
        "v": 1,
        "module": module,
        "base_tree": base_tree,
        "exit_code": exit_code,
        "reason": reason,
        "characterization": is_char,
        "ts_ms": now_ms(),
    });
    append_row(&store.join("evidence/module-red.jsonl"), &row)
}

pub fn check_module_red(store: &Path, module: &str, base_tree: &str) -> Res<()> {
    let rows = load_rows(&store.join("evidence/module-red.jsonl"))?;
    let found = rows.iter().any(|r| {
        r["module"] == module
            && r["base_tree"] == base_tree
            && (r["exit_code"].as_i64().is_some_and(|c| c != 0)
                || r["characterization"] == true)
            && r["reason"].as_str().is_some_and(|s| !s.trim().is_empty())
    });
    if !found {
        return Err(Failure::new(
            "missing_module_red",
            format!("module {module} has no recorded RED ACCEPT on base tree {base_tree}"),
        ));
    }
    Ok(())
}

pub fn record_parity_baseline(
    store: &Path,
    module: &str,
    fixture: &str,
    bytes: &[u8],
) -> Res<()> {
    base::require_slug("module", module)?;
    base::require_slug("fixture", fixture)?;
    let dir = store.join("evidence/parity").join(module);
    fs::create_dir_all(&dir).map_err(io)?;
    let bin_path = dir.join(format!("{fixture}.bin"));
    base::atomic_write(&bin_path, bytes).map_err(io)?;
    let row = json!({
        "v": 1,
        "module": module,
        "fixture": fixture,
        "sha256": digest(bytes),
        "bytes": bytes.len(),
        "ts_ms": now_ms(),
    });
    append_row(&store.join("evidence/parity.jsonl"), &row)
}

pub fn check_parity(store: &Path, module: &str, fixture: &str, actual: &[u8]) -> Res<()> {
    base::require_slug("module", module)?;
    base::require_slug("fixture", fixture)?;
    let bin_path = store
        .join("evidence/parity")
        .join(module)
        .join(format!("{fixture}.bin"));
    let expected = fs::read(&bin_path).map_err(|_| {
        Failure::new(
            "parity_mismatch",
            format!("missing parity baseline for {module}/{fixture}"),
        )
    })?;
    if expected != actual {
        let offset = expected
            .iter()
            .zip(actual.iter())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| expected.len().min(actual.len()));
        return Err(Failure::new(
            "parity_mismatch",
            format!(
                "parity diff for {module}/{fixture} at byte {offset} (expected {} bytes, got {} bytes)",
                expected.len(),
                actual.len()
            ),
        ));
    }
    Ok(())
}
