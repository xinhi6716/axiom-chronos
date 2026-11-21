use axiom::base::proc::cmd;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use syn::{Item, UseTree, Visibility};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub rule: String,
    pub modules: Vec<String>,
    pub files: Vec<String>,
    pub why: String,
    pub fix: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredRow {
    pub uses: usize,
    pub test_only: bool,
}

pub type ClassMap = BTreeMap<(String, String), BTreeMap<String, MeasuredRow>>;

#[derive(Debug, Clone, Default)]
pub struct MeasuredBypasses {
    pub presentation: ClassMap,
    pub research: ClassMap,
}

#[derive(Debug, Clone, Default)]
struct ProtocolExports {
    service: BTreeSet<String>,
    workshop: BTreeSet<String>,
}

const RESEARCH_MODULES: [&str; 3] = ["paper", "research_program", "research_workspace"];

fn git_optional_file(repo: &Path, commit: &str, path: &str) -> Result<Option<String>, String> {
    let ls = cmd("git")
        .current_dir(repo)
        .args(["ls-tree", "--name-only", commit, "--", path])
        .output()
        .map_err(|e| format!("git ls-tree {path}: {e}"))?;
    if !ls.status.success() {
        return Err(format!(
            "git ls-tree {path}: {}",
            String::from_utf8_lossy(&ls.stderr).trim()
        ));
    }
    let listed = String::from_utf8_lossy(&ls.stdout);
    if !listed.lines().any(|line| line.trim() == path) {
        return Ok(None);
    }
    let show = cmd("git")
        .current_dir(repo)
        .args(["cat-file", "blob", &format!("{commit}:{path}")])
        .output()
        .map_err(|e| format!("git cat-file {path}: {e}"))?;
    if !show.status.success() {
        return Err(format!(
            "git cat-file {path}: {}",
            String::from_utf8_lossy(&show.stderr).trim()
        ));
    }
    String::from_utf8(show.stdout)
        .map(Some)
        .map_err(|e| format!("{path}: invalid UTF-8: {e}"))
}

fn collect_pub_use_leaves(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<(Vec<String>, String)>) {
    match tree {
        UseTree::Path(node) => {
            prefix.push(node.ident.to_string().trim_start_matches("r#").to_owned());
            collect_pub_use_leaves(&node.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Group(node) => {
            for item in &node.items {
                collect_pub_use_leaves(item, prefix, out);
            }
        }
        UseTree::Name(node) => {
            let name = node.ident.to_string().trim_start_matches("r#").to_owned();
            if name == "self" {
                if let Some(last) = prefix.last().cloned() {
                    out.push((prefix.clone(), last));
                }
            } else {
                let mut full = prefix.clone();
                full.push(name.clone());
                out.push((full, name));
            }
        }
        UseTree::Rename(node) => {
            let orig = node.ident.to_string().trim_start_matches("r#").to_owned();
            let alias = node.rename.to_string().trim_start_matches("r#").to_owned();
            let mut full = prefix.clone();
            if orig != "self" {
                full.push(orig);
            }
            out.push((full, alias));
        }
        UseTree::Glob(_) => {}
    }
}

fn parse_reexports(source: &str, module_name: &str, allowed_submods: &[&str]) -> Result<BTreeSet<String>, String> {
    let ast = syn::parse_file(source).map_err(|e| format!("parse {module_name}/mod.rs: {e}"))?;
    let mut exports = BTreeSet::new();
    for item in &ast.items {
        let Item::Use(node) = item else { continue };
        if !matches!(node.vis, Visibility::Public(_)) {
            continue;
        }
        let mut leaves = Vec::new();
        collect_pub_use_leaves(&node.tree, &mut Vec::new(), &mut leaves);
        for (path, exported) in leaves {
            let trimmed: &[String] = match path.as_slice() {
                [a, b, rest @ ..] if a == "crate" && b == module_name => rest,
                [a, rest @ ..] if a == "self" => rest,
                other => other,
            };
            if trimmed
                .first()
                .is_some_and(|sub| allowed_submods.contains(&sub.as_str()))
            {
                exports.insert(exported);
            }
        }
    }
    Ok(exports)
}

fn load_protocol_exports(repo: &Path, commit: &str) -> Result<ProtocolExports, String> {
    let service = match git_optional_file(repo, commit, "src/service/mod.rs")? {
        Some(text) => parse_reexports(&text, "service", &["client", "protocol"])?,
        None => BTreeSet::new(),
    };
    let workshop = match git_optional_file(repo, commit, "src/workshop/mod.rs")? {
        Some(text) => parse_reexports(&text, "workshop", &["manifest", "permissions", "protocol"])?,
        None => BTreeSet::new(),
    };
    Ok(ProtocolExports { service, workshop })
}

fn symbol_starts_with(symbol: &str, prefix: &str) -> bool {
    symbol == prefix
        || symbol
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with("::"))
}

fn is_service_protocol_use(to: &str, symbol: &str, target_file: &str, exports: &ProtocolExports) -> bool {
    if to != "service" {
        return false;
    }
    if matches!(target_file, "src/service/protocol.rs" | "src/service/client.rs") {
        return true;
    }
    if symbol_starts_with(symbol, "service::protocol") || symbol_starts_with(symbol, "service::client") {
        return true;
    }
    symbol
        .strip_prefix("service::")
        .and_then(|rest| rest.split("::").next())
        .is_some_and(|item| exports.service.contains(item))
}

fn is_workshop_protocol_use(to: &str, symbol: &str, target_file: &str, exports: &ProtocolExports) -> bool {
    if to != "workshop" {
        return false;
    }
    if matches!(
        target_file,
        "src/workshop/manifest.rs" | "src/workshop/permissions.rs" | "src/workshop/protocol.rs"
    ) {
        return true;
    }
    if symbol_starts_with(symbol, "workshop::manifest")
        || symbol_starts_with(symbol, "workshop::permissions")
        || symbol_starts_with(symbol, "workshop::protocol")
    {
        return true;
    }
    symbol
        .strip_prefix("workshop::")
        .and_then(|rest| rest.split("::").next())
        .is_some_and(|item| exports.workshop.contains(item))
}

fn record_use(map: &mut ClassMap, from: &str, to: &str, file: &str, test_only: bool) -> Result<(), String> {
    let entry = map
        .entry((from.to_owned(), to.to_owned()))
        .or_default()
        .entry(file.to_owned())
        .or_insert(MeasuredRow {
            uses: 0,
            test_only: true,
        });
    entry.uses = entry
        .uses
        .checked_add(1)
        .ok_or_else(|| "bypass use count overflow".to_owned())?;
    entry.test_only &= test_only;
    Ok(())
}

pub fn classify_bypasses(repo: &Path, metrics: &Value) -> Result<MeasuredBypasses, String> {
    let commit = metrics["commit"]
        .as_str()
        .ok_or_else(|| "metrics missing commit string".to_owned())?;
    let uses = metrics["uses"]
        .as_array()
        .ok_or_else(|| "metrics missing uses array".to_owned())?;
    let exports = load_protocol_exports(repo, commit)?;
    let mut out = MeasuredBypasses::default();
    for item in uses {
        let from = item["from"].as_str().ok_or("use missing from")?;
        let to = item["to"].as_str().ok_or("use missing to")?;
        let file = item["file"].as_str().ok_or("use missing file")?;
        let symbol = item["symbol"].as_str().ok_or("use missing symbol")?;
        let target_file = item["target_file"].as_str().unwrap_or("");
        let test_only = item["test_only"].as_bool().ok_or("use missing test_only")?;

        if matches!(from, "desktop" | "cli")
            && !matches!(to, "base" | "seams")
            && !is_service_protocol_use(to, symbol, target_file, &exports)
        {
            record_use(&mut out.presentation, from, to, file, test_only)?;
        }

        let from_res = RESEARCH_MODULES.contains(&from);
        let to_res = RESEARCH_MODULES.contains(&to);
        if from_res != to_res && file != "src/cli/compose.rs" {
            let other = if from_res { to } else { from };
            if !matches!(other, "base" | "seams")
                && !is_workshop_protocol_use(to, symbol, target_file, &exports)
            {
                record_use(&mut out.research, from, to, file, test_only)?;
            }
        }
    }
    Ok(out)
}

fn validate_string_array(value: Option<&Value>, label: &str) -> Result<Vec<String>, String> {
    let arr = value
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{label} must be an array"))?;
    let mut out = Vec::with_capacity(arr.len());
    let mut seen = BTreeSet::new();
    for item in arr {
        let text = item
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("{label} entries must be non-empty strings"))?;
        if !seen.insert(text) {
            return Err(format!("duplicate entry {text:?} in {label}"));
        }
        out.push(text.to_owned());
    }
    Ok(out)
}

fn validate_single_class(
    value: &Value,
    name: &str,
) -> Result<BTreeMap<(String, String, String), String>, String> {
    let arr = value
        .as_array()
        .ok_or_else(|| format!("{name} must be an array"))?;
    let mut seen_edges = BTreeSet::new();
    let mut file_owners = BTreeMap::new();
    for edge in arr {
        let obj = edge
            .as_object()
            .ok_or_else(|| format!("{name} edge must be an object"))?;
        if obj.contains_key("unassigned_files") {
            return Err(format!("{name}: unassigned_files must be absent"));
        }
        let from = obj
            .get("from")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("{name}: missing from"))?;
        let to = obj
            .get("to")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("{name}: missing to"))?;
        if from == to || !seen_edges.insert((from.to_owned(), to.to_owned())) {
            return Err(format!("{name}: duplicate or self edge {from} -> {to}"));
        }
        let owners = validate_string_array(obj.get("owners"), &format!("{name}.owners"))?;
        if owners.is_empty() {
            return Err(format!("{name}: {from} -> {to} owners cannot be empty"));
        }
        let owner_set: BTreeSet<&str> = owners.iter().map(String::as_str).collect();
        let owner_files_obj = obj
            .get("owner_files")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{name}: {from} -> {to} missing owner_files"))?;
        let map_keys: BTreeSet<&str> = owner_files_obj.keys().map(String::as_str).collect();
        if map_keys != owner_set {
            return Err(format!(
                "{name}: {from} -> {to} owner_files keys must equal owners"
            ));
        }
        let mut owned_by_file = BTreeMap::new();
        for (owner, files_val) in owner_files_obj {
            let files = validate_string_array(
                Some(files_val),
                &format!("{name} {from}->{to} owner_files[{owner}]"),
            )?;
            if files.is_empty() {
                return Err(format!(
                    "{name}: {from} -> {to} owner_files[{owner}] cannot be empty"
                ));
            }
            for file in files {
                if owned_by_file.insert(file.clone(), owner.clone()).is_some() {
                    return Err(format!(
                        "{name}: {from} -> {to} file {file} assigned to multiple owners"
                    ));
                }
            }
        }
        let rows = obj
            .get("rows")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{name}: {from} -> {to} missing rows"))?;
        if rows.is_empty() {
            return Err(format!("{name}: {from} -> {to} rows cannot be empty"));
        }
        let mut row_files = BTreeSet::new();
        for row in rows {
            let r_from = row.get("from").and_then(Value::as_str);
            let r_to = row.get("to").and_then(Value::as_str);
            let file = row
                .get("file")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("{name}: {from} -> {to} row missing file"))?;
            let uses = row
                .get("uses")
                .and_then(Value::as_u64)
                .filter(|&n| n >= 1)
                .ok_or_else(|| format!("{name}: {from} -> {to} {file} uses must be >= 1"))?;
            let _ = uses;
            if row.get("test_only").and_then(Value::as_bool).is_none() {
                return Err(format!(
                    "{name}: {from} -> {to} {file} test_only must be boolean"
                ));
            }
            let owner = row
                .get("owner")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("{name}: {from} -> {to} {file} missing owner"))?;
            if r_from != Some(from) || r_to != Some(to) {
                return Err(format!(
                    "{name}: row endpoint mismatch on {from} -> {to} {file}"
                ));
            }
            if !row_files.insert(file.to_owned()) {
                return Err(format!("{name}: duplicate row for {from} -> {to} {file}"));
            }
            if owned_by_file.get(file).map(String::as_str) != Some(owner) {
                return Err(format!(
                    "{name}: {from} -> {to} {file} owner {owner} does not match owner_files"
                ));
            }
            file_owners.insert((from.to_owned(), to.to_owned(), file.to_owned()), owner.to_owned());
        }
        let owned_set: BTreeSet<String> = owned_by_file.keys().cloned().collect();
        if owned_set != row_files {
            return Err(format!(
                "{name}: {from} -> {to} owner_files must match rows files exactly"
            ));
        }
    }
    Ok(file_owners)
}

pub fn validate_bypass_classes(baseline: &Value) -> Result<(), String> {
    let has_pres = baseline.get("presentation_bypass").is_some();
    let has_res = baseline.get("research_bypass").is_some();
    if !has_pres && !has_res {
        return Ok(());
    }
    if has_pres != has_res {
        return Err("baseline must declare both presentation_bypass and research_bypass together".into());
    }
    let pres = validate_single_class(&baseline["presentation_bypass"], "presentation_bypass")?;
    let res = validate_single_class(&baseline["research_bypass"], "research_bypass")?;
    for (key, pres_owner) in &pres {
        if let Some(res_owner) = res.get(key) {
            if pres_owner != res_owner {
                return Err(format!(
                    "overlap row {} -> {} ({}) has conflicting owners: presentation_bypass={pres_owner}, research_bypass={res_owner}",
                    key.0, key.1, key.2
                ));
            }
        }
    }
    Ok(())
}

fn check_one_class(
    rule: &str,
    measured: &ClassMap,
    baseline_arr: Option<&Value>,
    final_check: bool,
    why_new: &str,
    fix: &str,
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    if final_check {
        for ((from, to), files) in measured {
            out.push(Diagnostic {
                rule: rule.into(),
                modules: vec![from.clone(), to.clone()],
                files: files.keys().cloned().collect(),
                why: format!("--final requires {rule} to be empty (ruling-r4)"),
                fix: fix.into(),
            });
        }
        return out;
    }
    let Some(arr) = baseline_arr.and_then(Value::as_array) else {
        return out;
    };
    let mut allowed: BTreeMap<(String, String), BTreeMap<String, bool>> = BTreeMap::new();
    for edge in arr {
        let from = edge["from"].as_str().unwrap_or_default().to_owned();
        let to = edge["to"].as_str().unwrap_or_default().to_owned();
        let entry = allowed.entry((from, to)).or_default();
        if let Some(rows) = edge["rows"].as_array() {
            for row in rows {
                if let (Some(f), Some(to_flag)) = (row["file"].as_str(), row["test_only"].as_bool()) {
                    entry.insert(f.to_owned(), to_flag);
                }
            }
        }
    }
    for ((from, to), files) in measured {
        match allowed.get(&(from.clone(), to.clone())) {
            None => {
                out.push(Diagnostic {
                    rule: rule.into(),
                    modules: vec![from.clone(), to.clone()],
                    files: files.keys().cloned().collect(),
                    why: why_new.into(),
                    fix: fix.into(),
                });
            }
            Some(allowed_files) => {
                let mut bad = Vec::new();
                for (file, row) in files {
                    match allowed_files.get(file) {
                        None => bad.push(file.clone()),
                        Some(&true) if !row.test_only => bad.push(file.clone()),
                        Some(_) => {}
                    }
                }
                if !bad.is_empty() {
                    out.push(Diagnostic {
                        rule: rule.into(),
                        modules: vec![from.clone(), to.clone()],
                        files: bad,
                        why: why_new.into(),
                        fix: fix.into(),
                    });
                }
            }
        }
    }
    out
}

pub fn check_bypasses(
    repo: &Path,
    metrics: &Value,
    baseline: &Value,
    final_check: bool,
) -> Result<(MeasuredBypasses, Vec<Diagnostic>), String> {
    validate_bypass_classes(baseline)?;
    let measured = classify_bypasses(repo, metrics)?;
    let mut diagnostics = check_one_class(
        "presentation_bypass",
        &measured.presentation,
        baseline.get("presentation_bypass"),
        final_check,
        "desktop and cli may depend only on base, seams, service/protocol.rs and service/client.rs (ruling-r4)",
        "route this dependency through service/protocol.rs, service/client.rs, base or seams; never grow presentation_bypass",
    );
    diagnostics.extend(check_one_class(
        "research_bypass",
        &measured.research,
        baseline.get("research_bypass"),
        final_check,
        "research modules (paper, research_program, research_workspace) may cross their boundary only via base, seams or workshop protocol (ruling-r4)",
        "route this dependency through seams::domain, base or workshop protocol; never grow research_bypass",
    ));
    Ok((measured, diagnostics))
}

fn class_reference_ok(
    candidate: &Value,
    reference: &Value,
    key: &str,
    measured: Option<&ClassMap>,
) -> bool {
    let ref_val = reference.get(key);
    let cand_val = candidate.get(key);
    match (ref_val, cand_val) {
        (None, None) => true,
        (None, Some(c)) => {
            if validate_single_class(c, key).is_err() {
                return false;
            }
            if let Some(m) = measured {
                check_one_class(key, m, Some(c), false, "", "").is_empty()
            } else {
                true
            }
        }
        (Some(_), None) => false,
        (Some(r), Some(c)) => {
            let (Some(r_arr), Some(c_arr)) = (r.as_array(), c.as_array()) else {
                return false;
            };
            let mut r_edges: BTreeMap<(&str, &str), BTreeMap<&str, (bool, &str)>> = BTreeMap::new();
            for edge in r_arr {
                let (Some(from), Some(to), Some(rows)) = (
                    edge["from"].as_str(),
                    edge["to"].as_str(),
                    edge["rows"].as_array(),
                ) else {
                    return false;
                };
                let entry = r_edges.entry((from, to)).or_default();
                for row in rows {
                    let (Some(file), Some(test_only), Some(owner)) = (
                        row["file"].as_str(),
                        row["test_only"].as_bool(),
                        row["owner"].as_str(),
                    ) else {
                        return false;
                    };
                    entry.insert(file, (test_only, owner));
                }
            }
            for edge in c_arr {
                let (Some(from), Some(to), Some(rows)) = (
                    edge["from"].as_str(),
                    edge["to"].as_str(),
                    edge["rows"].as_array(),
                ) else {
                    return false;
                };
                let Some(ref_rows) = r_edges.get(&(from, to)) else {
                    return false;
                };
                let mut c_files = BTreeSet::new();
                for row in rows {
                    let (Some(file), Some(test_only), Some(owner)) = (
                        row["file"].as_str(),
                        row["test_only"].as_bool(),
                        row["owner"].as_str(),
                    ) else {
                        return false;
                    };
                    let Some(&(ref_test_only, ref_owner)) = ref_rows.get(file) else {
                        return false;
                    };
                    if ref_test_only && !test_only {
                        return false;
                    }
                    if owner != ref_owner {
                        return false;
                    }
                    c_files.insert(file);
                }
                if let Some(m) = measured {
                    if let Some(active) = m.get(&(from.to_owned(), to.to_owned())) {
                        for active_file in active.keys() {
                            if !c_files.contains(active_file.as_str()) {
                                return false;
                            }
                        }
                    }
                }
            }
            true
        }
    }
}

pub fn bypass_reference_ok(
    candidate: &Value,
    reference: &Value,
    measured: Option<&MeasuredBypasses>,
) -> bool {
    class_reference_ok(
        candidate,
        reference,
        "presentation_bypass",
        measured.map(|m| &m.presentation),
    ) && class_reference_ok(
        candidate,
        reference,
        "research_bypass",
        measured.map(|m| &m.research),
    )
}

#[allow(dead_code)]
pub fn build_bypass_entries(
    measured: &ClassMap,
    owner_of: impl Fn(&str, &str, &str) -> Result<String, String>,
) -> Result<Value, String> {
    let mut edges = Vec::new();
    for ((from, to), files) in measured {
        let mut owner_files: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut rows = Vec::new();
        for (file, row) in files {
            let owner = owner_of(from, to, file)?;
            owner_files.entry(owner.clone()).or_default().push(file.clone());
            rows.push(json!({
                "from": from,
                "to": to,
                "file": file,
                "uses": row.uses,
                "test_only": row.test_only,
                "owner": owner,
            }));
        }
        let owners: Vec<String> = owner_files.keys().cloned().collect();
        edges.push(json!({
            "from": from,
            "to": to,
            "owners": owners,
            "owner_files": owner_files,
            "rows": rows,
        }));
    }
    Ok(Value::Array(edges))
}
