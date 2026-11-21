use crate::{
    bypass::{self, Diagnostic, MeasuredBypasses},
    protocol::{protocol_file, Protocol},
    validate,
};
use axiom::base::proc::cmd;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

pub use crate::validate::{ruled_summary, tightening_problem};

pub const DEFAULT_BASE_REF: &str = "r13/official";
pub const LOCAL_REFERENCE_LIMIT: &str = "The local check is weaker because the merge-base fallback can retain debt already removed by the integrator.";

const GUARDED: [&str; 4] = ["desktop", "cli", "orch", "bridge"];

#[derive(Debug, Clone, Default)]
pub struct CheckOptions {
    pub reference: Option<Value>,
    pub merging: Vec<String>,
    pub final_check: bool,
}

#[derive(Debug, Clone, Default)]
pub struct GateEnv {
    pub baseline_override: Option<String>,
    pub base_ref: Option<String>,
    pub merging: Vec<String>,
    pub final_check: bool,
}

impl GateEnv {
    pub fn from_process() -> Self {
        let baseline_override = std::env::var("AXIOM_ARCH_BASELINE")
            .ok()
            .filter(|v| !v.is_empty());
        let base_ref = std::env::var("AXIOM_ARCH_BASE_REF")
            .ok()
            .filter(|v| !v.is_empty());
        let merging = std::env::var("AXIOM_ARCH_MERGING_MODULES")
            .unwrap_or_default()
            .split(',')
            .filter(|owner| !owner.is_empty())
            .map(str::to_owned)
            .collect();
        let final_check = std::env::var("AXIOM_ARCH_FINAL").as_deref() == Ok("1");
        Self {
            baseline_override,
            base_ref,
            merging,
            final_check,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GateOutcome {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub struct ReferencePath {
    path: PathBuf,
    _temp: Option<tempfile::TempDir>,
}

impl ReferencePath {
    pub fn as_path(&self) -> &Path {
        &self.path
    }
}

pub fn measure_commit(repo: &Path, rev: &str) -> Result<Value, String> {
    static CACHE: OnceLock<Mutex<BTreeMap<(PathBuf, String), Value>>> = OnceLock::new();
    let canonical = fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf());
    let key = (canonical, rev.to_owned());
    let cache = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Some(hit) = cache.lock().unwrap().get(&key).cloned() {
        return Ok(hit);
    }
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir: {e}"))?;
    let clone = cmd("git")
        .args([
            "clone",
            "--shared",
            "--no-checkout",
            &repo.to_string_lossy(),
            &dir.path().to_string_lossy(),
        ])
        .output()
        .map_err(|e| format!("git clone: {e}"))?;
    if !clone.status.success() {
        return Err(format!(
            "git clone failed: {}",
            String::from_utf8_lossy(&clone.stderr).trim()
        ));
    }
    let point = cmd("git")
        .current_dir(dir.path())
        .args(["update-ref", "--no-deref", "HEAD", rev])
        .output()
        .map_err(|e| format!("git update-ref: {e}"))?;
    if !point.status.success() {
        return Err(format!(
            "git update-ref {rev} failed: {}",
            String::from_utf8_lossy(&point.stderr).trim()
        ));
    }
    let measured = axiom::slop::edges(dir.path()).map_err(|e| format!("{e}"))?;
    cache.lock().unwrap().insert(key, measured.clone());
    Ok(measured)
}

fn source_revision(repo: &Path) -> Result<String, String> {
    let git = |args: &[&str]| {
        let result = cmd("git")
            .current_dir(repo)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args(args)
            .output()
            .map_err(|e| format!("git {}: {e}", args[0]))?;
        if !result.status.success() {
            return Err(format!(
                "git {}: {}",
                args[0],
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }
        Ok(String::from_utf8_lossy(&result.stdout).into_owned())
    };
    let revision = git(&["rev-parse", "--verify", "HEAD^{commit}"])?;
    let status = git(&[
        "status",
        "--porcelain=v1",
        "--untracked-files=all",
        "--ignored=traditional",
        "--ignore-submodules=none",
        "--",
        ":(glob)src/**/*.rs",
        ":(glob)tests/**/*.rs",
    ])?;
    if !status.is_empty() {
        return Err(format!(
            "dirty_source_tree: commit or remove Rust changes under src/ and tests/ before checking HEAD:\n{status}"
        ));
    }
    Ok(revision.trim().to_owned())
}

pub fn measure_repo_cached(repo: &Path, cache_key: Option<&Path>) -> Result<Value, String> {
    type CachedMeasurement = (PathBuf, String, Value);
    static HEAD_CACHE: OnceLock<Mutex<Option<CachedMeasurement>>> = OnceLock::new();
    let revision = source_revision(repo)?;
    let slot = cache_key
        .filter(|root| *root == repo)
        .map(|_| HEAD_CACHE.get_or_init(|| Mutex::new(None)));
    if let Some(slot) = slot {
        if let Some((cached_repo, cached_revision, measured)) = slot.lock().unwrap().as_ref() {
            if cached_repo == repo && cached_revision == &revision {
                return Ok(measured.clone());
            }
        }
    }

    let measured = axiom::slop::edges(repo).map_err(|e| format!("{e}"))?;
    if source_revision(repo)? != revision || measured["commit"].as_str() != Some(revision.as_str()) {
        return Err("source_revision_changed: HEAD changed while measuring architecture".into());
    }
    if let Some(slot) = slot {
        *slot.lock().unwrap() = Some((repo.to_owned(), revision, measured.clone()));
    }
    Ok(measured)
}

pub fn extract_git_reference(repo: &Path, base: &str) -> Result<ReferencePath, String> {
    let git = |args: &[&str]| -> Result<Vec<u8>, String> {
        let output = cmd("git")
            .current_dir(repo)
            .args(args)
            .output()
            .map_err(|e| {
                format!(
                    "E2: cannot resolve the local reference with `git {}`: {e}\n{LOCAL_REFERENCE_LIMIT} Set AXIOM_ARCH_BASELINE to the integrator copy or AXIOM_ARCH_BASE_REF to a valid ref.",
                    args.join(" ")
                )
            })?;
        if !output.status.success() {
            return Err(format!(
                "E2: cannot resolve the local reference with `git {}`: {}\n{LOCAL_REFERENCE_LIMIT} Set AXIOM_ARCH_BASELINE to the integrator copy or AXIOM_ARCH_BASE_REF to a valid ref.",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(output.stdout)
    };
    let merge_base = String::from_utf8_lossy(&git(&["merge-base", "HEAD", base])?)
        .trim()
        .to_owned();
    let content = git(&["show", &format!("{merge_base}:engine/arch/baseline.json")])?;
    let directory = tempfile::tempdir().map_err(|e| format!("tempdir: {e}"))?;
    let path = directory.path().join("baseline.json");
    fs::write(&path, content).map_err(|e| format!("write reference baseline: {e}"))?;
    Ok(ReferencePath {
        path,
        _temp: Some(directory),
    })
}

fn resolve_reference(repo: &Path, env: &GateEnv) -> Result<Value, String> {
    let require_integrator = !env.merging.is_empty() || env.final_check;
    if let Some(path) = &env.baseline_override {
        let bytes = fs::read(path).map_err(|e| format!("{path}: cannot read reference baseline: {e}"))?;
        let parsed: Value = serde_json::from_slice(&bytes)
            .map_err(|e| format!("{path}: invalid reference baseline JSON: {e}"))?;
        validate::validate_baseline(&parsed)?;
        return Ok(parsed);
    }
    if require_integrator {
        return Err(format!(
            "E2: merge and final checks require AXIOM_ARCH_BASELINE pointing to the integrator's current copy. {LOCAL_REFERENCE_LIMIT}"
        ));
    }
    let base = env.base_ref.as_deref().unwrap_or(DEFAULT_BASE_REF);
    let extracted = extract_git_reference(repo, base)?;
    let bytes = fs::read(extracted.as_path())
        .map_err(|e| format!("cannot read extracted reference baseline: {e}"))?;
    let parsed: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid extracted reference baseline JSON: {e}"))?;
    validate::validate_baseline(&parsed)?;
    Ok(parsed)
}

fn e1_violations(metrics: &Value, old: &Value) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let edges = metrics["edges"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let edge_files = |pred: &dyn Fn(&str, &str) -> bool| -> Vec<String> {
        let mut set = BTreeSet::new();
        for e in edges {
            if let (Some(a), Some(b), Some(files)) = (
                e["from"].as_str(),
                e["to"].as_str(),
                e["files"].as_array(),
            ) {
                if pred(a, b) {
                    for f in files.iter().filter_map(Value::as_str) {
                        set.insert(f.to_owned());
                    }
                }
            }
        }
        set.into_iter().collect()
    };

    let old_cycles: BTreeSet<(String, String)> = old["cycles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned())))
        .collect();
    for pair in metrics["cycles"].as_array().into_iter().flatten() {
        if let (Some(a), Some(b)) = (pair[0].as_str(), pair[1].as_str()) {
            if !old_cycles.contains(&(a.to_owned(), b.to_owned())) {
                let mut modules = vec![a.to_owned(), b.to_owned()];
                modules.sort();
                out.push(Diagnostic {
                    rule: "new_pair".into(),
                    modules,
                    files: edge_files(&|f, t| (f == a && t == b) || (f == b && t == a)),
                    why: "a new bidirectional dependency fuses two modules so neither can be layered, split or tested alone (A20 S1)".into(),
                    fix: "remove one direction: move the shared item down to base or seams, add a seam trait, or pass the value as data".into(),
                });
            }
        }
    }

    let old_sccs: Vec<BTreeSet<String>> = old["sccs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| g.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect())
        .collect();
    for group in metrics["sccs"].as_array().into_iter().flatten() {
        let nodes: BTreeSet<String> = group.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        if old_sccs.iter().any(|prev| nodes.is_subset(prev)) {
            continue;
        }
        let best = old_sccs
            .iter()
            .map(|prev| nodes.intersection(prev).cloned().collect::<BTreeSet<_>>())
            .min_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)))
            .unwrap_or_default();
        let joined: BTreeSet<String> = nodes.difference(&best).cloned().collect();
        let files = edge_files(&|f, t| {
            nodes.contains(f) && nodes.contains(t) && (joined.contains(f) || joined.contains(t))
        });
        out.push(Diagnostic {
            rule: "scc_join".into(),
            modules: joined.into_iter().collect(),
            files,
            why: "a growing strongly connected component prevents its modules from being layered, split or tested alone (A20 S1)".into(),
            fix: "break the cycle: move shared items down to base or seams, add a seam trait, or pass values as data".into(),
        });
    }

    let mut old_domain: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for e in old["domain_edges"].as_array().into_iter().flatten() {
        if let (Some(a), Some(b), Some(files)) = (e["from"].as_str(), e["to"].as_str(), e["files"].as_array()) {
            old_domain.insert(
                (a.to_owned(), b.to_owned()),
                files.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            );
        }
    }
    for e in metrics["domain_edges"].as_array().into_iter().flatten() {
        if let (Some(a), Some(b), Some(files)) = (e["from"].as_str(), e["to"].as_str(), e["files"].as_array()) {
            let allowed = old_domain.get(&(a.to_owned(), b.to_owned()));
            let extra: Vec<String> = files
                .iter()
                .filter_map(Value::as_str)
                .filter(|f| !allowed.is_some_and(|set| set.contains(*f)))
                .map(str::to_owned)
                .collect();
            if !extra.is_empty() {
                out.push(Diagnostic {
                    rule: "domain_edge".into(),
                    modules: vec![a.to_owned(), b.to_owned()],
                    files: extra,
                    why: "orchestration and bridge code must not gain dependencies on research domain modules (A20 Pstack)".into(),
                    fix: "move domain work to its domain module and call it through a seam trait or pass data".into(),
                });
            }
        }
    }

    let old_big: BTreeSet<&str> = old["big_files"].as_array().into_iter().flatten().filter_map(|r| r["path"].as_str()).collect();
    for row in metrics["big_files"].as_array().into_iter().flatten() {
        if let (Some(path), Some(lines)) = (row["path"].as_str(), row["lines"].as_u64()) {
            if lines > 1000 && !old_big.contains(path) {
                let module = path.split('/').nth(1).unwrap_or("").trim_end_matches(".rs").to_owned();
                out.push(Diagnostic {
                    rule: "big_file".into(),
                    modules: vec![module],
                    files: vec![path.to_owned()],
                    why: "a new source file over 1000 lines concentrates responsibilities and makes changes harder to review (D5)".into(),
                    fix: "split the file into focused modules so each source file has at most 1000 lines".into(),
                });
            }
        }
    }

    for module in GUARDED {
        let mut allowed: BTreeSet<&str> = old["fan_out"].get(module).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
        allowed.extend(old.get("fan_out_targets").and_then(|t| t.get(module)).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str));
        let mut extra: Vec<&str> = metrics["fan_out"].get(module).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|t| !allowed.contains(t)).collect();
        extra.sort_unstable();
        for target in extra {
            out.push(Diagnostic {
                rule: "fan_out".into(),
                modules: vec![module.to_owned(), target.to_owned()],
                files: edge_files(&|f, t| f == module && t == target),
                why: "a growing host or orchestration dependency set increases coupling and the scope of changes (E1)".into(),
                fix: "remove the new dependency by moving shared items down, adding a seam trait, or passing data".into(),
            });
        }
    }
    out
}

type Importers<'a> = BTreeMap<(&'a str, &'a str), BTreeSet<String>>;

#[derive(Default)]
struct LayeredUses<'a> {
    upward: Importers<'a>,
    same_layer: BTreeMap<u64, Importers<'a>>,
    protocol_dependencies: Importers<'a>,
    workshop_protocol_only: BTreeMap<(&'a str, &'a str), bool>,
}

fn layered_uses<'a>(
    metrics: &'a Value,
    ranks: &BTreeMap<String, u64>,
    measured: &MeasuredBypasses,
) -> Result<LayeredUses<'a>, String> {
    let mut layers = LayeredUses::default();
    for usage in metrics["uses"].as_array().ok_or("metrics missing uses")? {
        let from = usage["from"].as_str().ok_or("use missing from")?;
        let to = usage["to"].as_str().ok_or("use missing to")?;
        let file = usage["file"].as_str().ok_or("use missing file")?;
        let symbol = usage["symbol"].as_str().ok_or("use missing symbol")?;
        let destination = measured.protocol_targets.get(symbol).copied().flatten();
        let rank = |module, protocol: Option<Protocol>| {
            if protocol.is_some() {
                Ok(0)
            } else {
                ranks.get(module).copied().ok_or_else(|| format!("missing layer for {module}"))
            }
        };
        let origin = protocol_file(file);
        let from_rank = rank(from, origin)?;
        let to_rank = rank(to, destination)?;
        let pair = (from, to);
        if origin.is_some() && to != "base" && destination != origin {
            layers.protocol_dependencies.entry(pair).or_default().insert(file.to_owned());
        }
        if from_rank < to_rank {
            layers.upward.entry(pair).or_default().insert(file.to_owned());
        } else if from_rank == to_rank {
            layers.same_layer.entry(from_rank).or_default()
                .entry(pair).or_default().insert(file.to_owned());
        }
        if to == "workshop" {
            let protocol_use = destination == Some(Protocol::Workshop);
            let only = layers.workshop_protocol_only.entry(pair).or_insert(true);
            *only &= protocol_use;
        }
    }
    Ok(layers)
}

fn ruled_failures(
    metrics: &Value,
    old: &Value,
    measured_bypasses: &MeasuredBypasses,
    merging: &[String],
    final_check: bool,
) -> Result<Vec<Diagnostic>, String> {
    if old.get("layers").is_none() {
        if !merging.is_empty() || final_check {
            return Err("merge/final checks require a ruled baseline".into());
        }
        return Ok(Vec::new());
    }
    let ranks = validate::parse_layers(&old["layers"])?;
    let mut allowed: BTreeMap<(String, String), &Value> = BTreeMap::new();
    for row in old["upward"].as_array().ok_or("missing upward array")? {
        let a = row["from"].as_str().ok_or("upward missing from")?;
        let b = row["to"].as_str().ok_or("upward missing to")?;
        allowed.insert((a.to_owned(), b.to_owned()), row);
    }
    let merging_set: BTreeSet<&str> = merging.iter().map(String::as_str).collect();
    let edges = metrics["edges"].as_array().ok_or("metrics missing edges")?;
    let layers = layered_uses(metrics, &ranks, measured_bypasses)?;
    let mut out = Vec::new();

    for (&(a, b), files) in &layers.upward {
        let mut mods = vec![a.to_owned(), b.to_owned()];
        mods.sort();
        match allowed.get(&(a.to_owned(), b.to_owned())).filter(|_| !final_check) {
            None => out.push(Diagnostic {
                rule: "upward_edge".into(),
                modules: mods,
                files: files.iter().cloned().collect(),
                why: "unlisted upward dependencies violate the ruled layer order".into(),
                fix: "break this edge using the R2-3 method; never add an allowance".into(),
            }),
            Some(assignment) => {
                if assignment.get("owner_files").is_some() {
                    let covered = validate::covered_owner_files(assignment);
                    let uncovered: Vec<String> = files.difference(&covered).cloned().collect();
                    if !uncovered.is_empty() {
                        out.push(Diagnostic {
                            rule: "upward_edge".into(),
                            modules: mods.clone(),
                            files: uncovered,
                            why: "importer files not covered by owner_files violate the ruled partition".into(),
                            fix: "remove the upward import or assign the importer file through a council ruling".into(),
                        });
                    }
                }
                let assigned_owners: BTreeSet<&str> = assignment["owners"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let active_owners: Vec<&str> = assigned_owners.intersection(&merging_set).copied().collect();
                if !active_owners.is_empty() {
                    let owned: Vec<String> = if let Some(of) = assignment.get("owner_files").and_then(Value::as_object) {
                        let mut owner_set = BTreeSet::new();
                        for owner in &active_owners {
                            for f in of.get(*owner).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                                owner_set.insert(f.to_owned());
                            }
                        }
                        files.intersection(&owner_set).cloned().collect()
                    } else {
                        files.iter().cloned().collect()
                    };
                    if !owned.is_empty() {
                        out.push(Diagnostic {
                            rule: "assigned_upward_edge".into(),
                            modules: mods,
                            files: owned,
                            why: "the merging owner still carries its assigned upward import".into(),
                            fix: "finish the assigned importer files before merging; other owners retain their own debt".into(),
                        });
                    }
                }
            }
        }
    }

    for imports in layers.same_layer.values() {
        let pairs: Vec<_> = imports.keys().copied().collect();
        for group in validate::strongly_connected(&pairs) {
            let gset: BTreeSet<&str> = group.iter().map(String::as_str).collect();
            let mut files = BTreeSet::new();
            for (&(a, b), importers) in imports {
                if gset.contains(a) && gset.contains(b) {
                    files.extend(importers.iter().cloned());
                }
            }
            out.push(Diagnostic {
                rule: "same_layer_scc".into(),
                modules: group,
                files: files.into_iter().collect(),
                why: "same-layer SCCs are independently forbidden by R2-1".into(),
                fix: "break a direction inside this same-layer cycle".into(),
            });
        }
    }

    if final_check {
        for (&(from, to), files) in &layers.protocol_dependencies {
            out.push(Diagnostic {
                rule: "protocol_dependency".into(),
                modules: vec![from.to_owned(), to.to_owned()],
                files: files.iter().cloned().collect(),
                why: "R4 allows protocol files to depend only on base and their own protocol".into(),
                fix: "move shared definitions to base or pass data from the host".into(),
            });
        }
        for group in metrics["sccs"].as_array().into_iter().flatten() {
            let mods: Vec<String> = group.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
            let gset: BTreeSet<&str> = mods.iter().map(String::as_str).collect();
            let mut files = BTreeSet::new();
            for edge in edges {
                if let (Some(a), Some(b)) = (edge["from"].as_str(), edge["to"].as_str()) {
                    if gset.contains(a) && gset.contains(b) {
                        for f in edge["files"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                            files.insert(f.to_owned());
                        }
                    }
                }
            }
            out.push(Diagnostic {
                rule: "final_scc".into(),
                modules: mods,
                files: files.into_iter().collect(),
                why: "arch-close requires a DAG".into(),
                fix: "remove all remaining cycles".into(),
            });
        }
    }

    let targets_obj = old["fan_out_targets"].as_object().ok_or("missing fan_out_targets")?;
    for module in metrics["top_modules"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let target_list = targets_obj.get(module).and_then(Value::as_array).ok_or_else(|| format!("missing fan_out_targets for {module}"))?;
        let target_set: BTreeSet<&str> = target_list.iter().filter_map(Value::as_str).collect();
        let workshop_protocol = matches!(module, "paper" | "research_program" | "research_workspace")
            && !target_set.contains("workshop")
            && layers.workshop_protocol_only.get(&(module, "workshop")) == Some(&true);
        let target = target_set.len().checked_add(usize::from(workshop_protocol))
            .ok_or("protocol fan-out target count overflow")?;
        let debt = if final_check {
            0
        } else {
            let mut debt_targets = BTreeSet::new();
            for edge in edges {
                if let (Some(a), Some(b)) = (edge["from"].as_str(), edge["to"].as_str()) {
                    if a == module && !target_set.contains(b) {
                        let is_upward = layers.upward.contains_key(&(a, b));
                        let key = (a.to_owned(), b.to_owned());
                        let is_bypass = measured_bypasses.presentation.contains_key(&key)
                            || measured_bypasses.research.contains_key(&key);
                        if is_upward || is_bypass {
                            debt_targets.insert(b);
                        }
                    }
                }
            }
            debt_targets.len()
        };
        let allowed_count = target.checked_add(debt).ok_or("fan-out target count overflow")?;
        let current = metrics["fan_out"].get(module).and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        if current > allowed_count {
            let mut files = BTreeSet::new();
            for edge in edges {
                if edge["from"].as_str() == Some(module) {
                    for f in edge["files"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                        files.insert(f.to_owned());
                    }
                }
            }
            out.push(Diagnostic {
                rule: "fan_out_target".into(),
                modules: vec![module.to_owned()],
                files: files.into_iter().collect(),
                why: format!("fan-out exceeds ruled target {target} including base and seams (remaining debt {debt})"),
                fix: "reduce distinct targets; do not raise the ruled fan-out target".into(),
            });
        }
    }
    Ok(out)
}

pub fn format_diagnostics(rows: &[Diagnostic]) -> String {
    let mut out = String::new();
    for row in rows {
        out.push_str(&format!("rule: {}\n", row.rule));
        out.push_str(&format!("modules: {}\n", row.modules.join(", ")));
        for file in &row.files {
            out.push_str(&format!("file: {file}\n"));
        }
        out.push_str(&format!("why: {}\n", row.why));
        out.push_str(&format!("fix: {}\n\n", row.fix));
    }
    out
}

pub fn check_repo_inner(
    repo: &Path,
    baseline_path: &Path,
    opts: &CheckOptions,
    cache_root: Option<&Path>,
) -> GateOutcome {
    let metrics = match measure_repo_cached(repo, cache_root) {
        Ok(m) => m,
        Err(err) => return GateOutcome { code: 2, stdout: String::new(), stderr: err },
    };
    let bytes = match fs::read(baseline_path) {
        Ok(b) => b,
        Err(err) => return GateOutcome { code: 2, stdout: String::new(), stderr: format!("{}: {err}", baseline_path.display()) },
    };
    let old: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(err) => return GateOutcome { code: 2, stdout: String::new(), stderr: format!("{}: {err}", baseline_path.display()) },
    };
    if let Err(err) = validate::validate_baseline(&old) {
        return GateOutcome { code: 2, stdout: String::new(), stderr: format!("{}: {err}", baseline_path.display()) };
    }
    if opts.reference.is_some()
        && (old.get("presentation_bypass").is_none() || old.get("research_bypass").is_none())
    {
        return GateOutcome {
            code: 2,
            stdout: String::new(),
            stderr: format!(
                "{}: candidate baseline must declare presentation_bypass and research_bypass",
                baseline_path.display()
            ),
        };
    }
    let (measured_bypasses, bypass_diags) =
        match bypass::check_bypasses(repo, &metrics, &old, opts.final_check) {
            Ok(res) => res,
            Err(err) => return GateOutcome { code: 2, stdout: String::new(), stderr: format!("{}: {err}", baseline_path.display()) },
        };
    let mut failures = e1_violations(&metrics, &old);
    match ruled_failures(&metrics, &old, &measured_bypasses, &opts.merging, opts.final_check) {
        Ok(diags) => failures.extend(diags),
        Err(err) => return GateOutcome { code: 2, stdout: String::new(), stderr: format!("{}: {err}", baseline_path.display()) },
    }
    failures.extend(bypass_diags);
    if let Some(reference) = &opts.reference {
        failures.extend(validate::reference_failures(
            &old,
            reference,
            Some(&metrics),
            Some(&measured_bypasses),
        ));
    }
    if !failures.is_empty() {
        return GateOutcome {
            code: 1,
            stdout: format_diagnostics(&failures),
            stderr: String::new(),
        };
    }
    let pairs = metrics["cycles"].as_array().map(Vec::len).unwrap_or(0);
    let sccs = metrics["sccs"].as_array().map(Vec::len).unwrap_or(0);
    GateOutcome {
        code: 0,
        stdout: format!("arch ratchet: ok ({pairs} pairs, {sccs} SCCs)\n"),
        stderr: String::new(),
    }
}

pub fn check_repo(repo: &Path, baseline: &Path, opts: &CheckOptions) -> GateOutcome {
    check_repo_inner(repo, baseline, opts, None)
}

pub fn check_repo_with_env(repo: &Path, baseline: &Path, env: &GateEnv) -> GateOutcome {
    check_repo_with_env_cached(repo, baseline, env, None)
}

pub fn check_repo_with_env_cached(
    repo: &Path,
    baseline: &Path,
    env: &GateEnv,
    cache_root: Option<&Path>,
) -> GateOutcome {
    let reference = match resolve_reference(repo, env) {
        Ok(r) => r,
        Err(err) => return GateOutcome { code: 2, stdout: String::new(), stderr: err },
    };
    let opts = CheckOptions {
        reference: Some(reference),
        merging: env.merging.clone(),
        final_check: env.final_check,
    };
    check_repo_inner(repo, baseline, &opts, cache_root)
}
