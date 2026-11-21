use crate::bypass::{self, Diagnostic, MeasuredBypasses};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const REQUIRED_KEYS: [&str; 7] = [
    "version",
    "commit",
    "cycles",
    "sccs",
    "domain_edges",
    "big_files",
    "fan_out",
];
const RULE_KEYS: [&str; 3] = ["layers", "upward", "fan_out_targets"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuledSummary {
    pub upward_edges: usize,
    pub upward_uses: usize,
    pub same_layer_edges: usize,
    pub same_layer_sccs: usize,
}

fn is_hex40(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn string_vec(val: Option<&Value>, label: &str) -> Result<Vec<String>, String> {
    let arr = val
        .and_then(Value::as_array)
        .ok_or_else(|| format!("invalid {label}"))?;
    arr.iter()
        .map(|item| {
            item.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| format!("invalid {label}"))
        })
        .collect()
}

pub fn parse_layers(layers: &Value) -> Result<BTreeMap<String, u64>, String> {
    let arr = layers
        .as_array()
        .ok_or_else(|| "invalid layers".to_owned())?;
    let mut ranks = BTreeMap::new();
    for layer in arr {
        let rank = layer
            .get("layer")
            .and_then(Value::as_u64)
            .ok_or_else(|| "invalid layer number".to_owned())?;
        let modules = string_vec(layer.get("modules"), "layer modules")?;
        if modules.is_empty() {
            return Err("empty layer modules".into());
        }
        for module in modules {
            if ranks.insert(module.clone(), rank).is_some() {
                return Err(format!("duplicate module {module} in layers"));
            }
        }
    }
    if ranks.is_empty() {
        return Err("layers cannot be empty".into());
    }
    Ok(ranks)
}

fn validate_upward_rows(rules: &Value, ranks: &BTreeMap<String, u64>) -> Result<(), String> {
    let upward = rules
        .get("upward")
        .and_then(Value::as_array)
        .ok_or_else(|| "invalid ruled upward list".to_owned())?;
    let mut seen = BTreeSet::new();
    for row in upward {
        let obj = row.as_object().ok_or("invalid ruled upward row")?;
        if obj.contains_key("unassigned_files") {
            return Err("unassigned_files must be absent".into());
        }
        let from = obj.get("from").and_then(Value::as_str).ok_or("invalid upward from")?;
        let to = obj.get("to").and_then(Value::as_str).ok_or("invalid upward to")?;
        let Some(&rf) = ranks.get(from) else {
            return Err(format!("unknown upward source module {from}"));
        };
        let Some(&rt) = ranks.get(to) else {
            return Err(format!("unknown upward target module {to}"));
        };
        if rf >= rt || !seen.insert((from.to_owned(), to.to_owned())) {
            return Err("ruled upward rows need distinct upward edges".into());
        }
        let owners = string_vec(obj.get("owners"), "owners")?;
        let method = obj.get("method").and_then(Value::as_str).filter(|s| !s.is_empty());
        let break_side = obj.get("break_side").and_then(Value::as_str).filter(|s| !s.is_empty());
        if owners.is_empty() || method.is_none() || break_side.is_none() {
            return Err("invalid ruled owner/method".into());
        }
        if let Some(of_val) = obj.get("owner_files") {
            let of_obj = of_val
                .as_object()
                .ok_or("owner_files must map each importer owner to its files")?;
            let owner_set: BTreeSet<&str> = owners.iter().map(String::as_str).collect();
            let of_keys: BTreeSet<&str> = of_obj.keys().map(String::as_str).collect();
            if of_keys != owner_set {
                return Err("owner_files must map each importer owner to its files".into());
            }
            for files_val in of_obj.values() {
                if string_vec(Some(files_val), "owner_files")?.is_empty() {
                    return Err("owner_files must map each importer owner to its files".into());
                }
            }
        }
    }
    Ok(())
}

pub fn validate_baseline(value: &Value) -> Result<(), String> {
    let obj = value.as_object().ok_or("baseline must be an object")?;
    for key in REQUIRED_KEYS {
        if !obj.contains_key(key) {
            return Err(format!("baseline is missing required view key {key}"));
        }
    }
    if obj["version"].as_u64() != Some(1) {
        return Err("baseline version must be 1".into());
    }
    let commit = obj["commit"].as_str().ok_or("baseline needs a known 40-digit commit")?;
    if !is_hex40(commit) {
        return Err("baseline needs a known 40-digit commit".into());
    }
    for key in ["cycles", "sccs"] {
        let arr = obj[key].as_array().ok_or_else(|| format!("invalid {key}"))?;
        for row in arr {
            let names = string_vec(Some(row), key)?;
            if names.len() < 2 || (key == "cycles" && names.len() != 2) {
                return Err(format!("invalid {key}"));
            }
        }
    }
    for row in obj["domain_edges"].as_array().ok_or("invalid domain_edges")? {
        let r = row.as_object().ok_or("invalid domain_edges row")?;
        if r.get("from").and_then(Value::as_str).is_none_or(str::is_empty)
            || r.get("to").and_then(Value::as_str).is_none_or(str::is_empty)
        {
            return Err("invalid domain edge".into());
        }
        let _ = string_vec(r.get("files"), "domain_edges files")?;
    }
    for row in obj["big_files"].as_array().ok_or("invalid big_files")? {
        let r = row.as_object().ok_or("invalid big_files row")?;
        if r.get("path").and_then(Value::as_str).is_none_or(str::is_empty)
            || r.get("lines").and_then(Value::as_u64).is_none_or(|n| n <= 1000)
        {
            return Err("invalid big file".into());
        }
    }
    let fan_out = obj["fan_out"].as_object().ok_or("invalid fan_out")?;
    for v in fan_out.values() {
        let _ = string_vec(Some(v), "fan_out")?;
    }
    if RULE_KEYS.iter().any(|k| obj.contains_key(*k)) {
        if !RULE_KEYS.iter().all(|k| obj.contains_key(*k)) {
            return Err("incomplete ruled baseline metadata".into());
        }
        let ranks = parse_layers(&obj["layers"])?;
        validate_upward_rows(value, &ranks)?;
        let targets = obj["fan_out_targets"].as_object().ok_or("invalid fan_out_targets")?;
        let modules: BTreeSet<&str> = ranks.keys().map(String::as_str).collect();
        let target_keys: BTreeSet<&str> = targets.keys().map(String::as_str).collect();
        if target_keys != modules {
            return Err("invalid fan_out_targets".into());
        }
        for (module, list) in targets {
            let items = string_vec(Some(list), "fan_out_targets")?;
            if items.iter().any(|t| !modules.contains(t.as_str()) || t == module) {
                return Err("invalid fan_out_targets".into());
            }
        }
    }
    bypass::validate_bypass_classes(value)?;
    Ok(())
}

pub fn strongly_connected(edges: &[(&str, &str)]) -> Vec<Vec<String>> {
    fn reach<'a>(start: &'a str, links: &BTreeMap<&'a str, Vec<&'a str>>) -> BTreeSet<&'a str> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(node) = stack.pop() {
            if seen.insert(node) {
                if let Some(next) = links.get(node) {
                    stack.extend(next.iter().copied());
                }
            }
        }
        seen
    }
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut rev: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for &(a, b) in edges {
        adj.entry(a).or_default().push(b);
        rev.entry(b).or_default().push(a);
    }
    let mut assigned = BTreeSet::new();
    let mut sccs = Vec::new();
    for &node in adj.keys() {
        if assigned.contains(node) {
            continue;
        }
        let out = reach(node, &adj);
        let back = reach(node, &rev);
        let comp: Vec<String> = out.intersection(&back).map(|s| (*s).to_owned()).collect();
        for m in &comp {
            assigned.insert(m.clone());
        }
        if comp.len() > 1 {
            sccs.push(comp);
        }
    }
    sccs.sort();
    sccs
}

pub fn ruled_summary(metrics: &Value, rules: &Value) -> Result<RuledSummary, String> {
    let ranks = parse_layers(&rules["layers"])?;
    let edges = metrics["edges"].as_array().ok_or("metrics missing edges")?;
    let uses = metrics["uses"].as_array().ok_or("metrics missing uses")?;
    let mut upward_edges = 0usize;
    let mut same_edges = Vec::new();
    for edge in edges {
        let a = edge["from"].as_str().ok_or("edge missing from")?;
        let b = edge["to"].as_str().ok_or("edge missing to")?;
        let ra = *ranks.get(a).ok_or_else(|| format!("missing layer for {a}"))?;
        let rb = *ranks.get(b).ok_or_else(|| format!("missing layer for {b}"))?;
        if ra < rb {
            upward_edges = upward_edges.checked_add(1).ok_or("upward_edges overflow")?;
        } else if ra == rb {
            same_edges.push((a, b));
        }
    }
    let mut upward_uses = 0usize;
    for u in uses {
        let a = u["from"].as_str().ok_or("use missing from")?;
        let b = u["to"].as_str().ok_or("use missing to")?;
        let ra = *ranks.get(a).ok_or_else(|| format!("missing layer for {a}"))?;
        let rb = *ranks.get(b).ok_or_else(|| format!("missing layer for {b}"))?;
        if ra < rb {
            upward_uses = upward_uses.checked_add(1).ok_or("upward_uses overflow")?;
        }
    }
    let same_sccs = strongly_connected(&same_edges);
    Ok(RuledSummary {
        upward_edges,
        upward_uses,
        same_layer_edges: same_edges.len(),
        same_layer_sccs: same_sccs.len(),
    })
}

pub fn edge_files_map(metrics: &Value) -> BTreeMap<(String, String), BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for edge in metrics["edges"].as_array().into_iter().flatten() {
        if let (Some(a), Some(b), Some(files)) = (
            edge["from"].as_str(),
            edge["to"].as_str(),
            edge["files"].as_array(),
        ) {
            out.insert(
                (a.to_owned(), b.to_owned()),
                files.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            );
        }
    }
    out
}

pub fn covered_owner_files(row: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(map) = row.get("owner_files").and_then(Value::as_object) {
        for files in map.values() {
            for f in files.as_array().into_iter().flatten().filter_map(Value::as_str) {
                out.insert(f.to_owned());
            }
        }
    }
    out
}

pub fn tightening_problem(
    old: &Value,
    new: &Value,
    measured_files: Option<&BTreeSet<String>>,
) -> Option<&'static str> {
    if old["method"] != new["method"] || old["break_side"] != new["break_side"] {
        return Some("ruled method and break side cannot change");
    }
    let old_owners: BTreeSet<&str> = old["owners"].as_array()?.iter().filter_map(Value::as_str).collect();
    let new_owners: BTreeSet<&str> = new["owners"].as_array()?.iter().filter_map(Value::as_str).collect();
    if !old_owners.is_subset(&new_owners) {
        return Some("ruled owners may only be extended");
    }
    if let Some(before) = old.get("owner_files").and_then(Value::as_object) {
        let Some(after) = new.get("owner_files").and_then(Value::as_object) else {
            return Some("ruled owner files may only be extended");
        };
        for (owner, files) in before {
            let before_set: BTreeSet<&str> = files.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let after_set: BTreeSet<&str> = after.get(owner).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            if !before_set.is_subset(&after_set) {
                return Some("ruled owner files may only be extended");
            }
        }
    }
    if let Some(new_of) = new.get("owner_files").and_then(Value::as_object) {
        let covered = covered_owner_files(new);
        if let Some(active) = measured_files {
            if !active.is_subset(&covered) {
                return Some("owner_files must cover all measured importer files");
            }
        }
        if old.get("owner_files").is_none() {
            let Some(active) = measured_files else {
                return Some("ruled owner files cannot narrow an unpartitioned owner");
            };
            for owner in &old_owners {
                let owner_set: BTreeSet<String> = new_of
                    .get(*owner)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                if !active.is_subset(&owner_set) {
                    return Some("ruled owner files cannot narrow an unpartitioned owner");
                }
            }
        }
    }
    None
}

pub fn reference_failures(
    candidate: &Value,
    reference: &Value,
    metrics: Option<&Value>,
    measured_bypasses: Option<&MeasuredBypasses>,
) -> Vec<Diagnostic> {
    let ref_cycles: BTreeSet<(&str, &str)> = reference["cycles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p[0].as_str()?, p[1].as_str()?)))
        .collect();
    let mut allowed = candidate["cycles"]
        .as_array()
        .into_iter()
        .flatten()
        .all(|p| p[0].as_str().zip(p[1].as_str()).is_some_and(|pair| ref_cycles.contains(&pair)));

    let ref_sccs: Vec<BTreeSet<&str>> = reference["sccs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| g.as_array().into_iter().flatten().filter_map(Value::as_str).collect())
        .collect();
    allowed &= candidate["sccs"].as_array().into_iter().flatten().all(|g| {
        let set: BTreeSet<&str> = g.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        ref_sccs.iter().any(|old| set.is_subset(old))
    });

    let ref_big: BTreeSet<&str> = reference["big_files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["path"].as_str())
        .collect();
    allowed &= candidate["big_files"]
        .as_array()
        .into_iter()
        .flatten()
        .all(|r| r["path"].as_str().is_some_and(|p| ref_big.contains(p)));

    let mut ref_domain: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for r in reference["domain_edges"].as_array().into_iter().flatten() {
        if let (Some(a), Some(b)) = (r["from"].as_str(), r["to"].as_str()) {
            ref_domain.insert(
                (a, b),
                r["files"].as_array().into_iter().flatten().filter_map(Value::as_str).collect(),
            );
        }
    }
    allowed &= candidate["domain_edges"].as_array().into_iter().flatten().all(|r| {
        let Some((a, b)) = r["from"].as_str().zip(r["to"].as_str()) else {
            return false;
        };
        let files: BTreeSet<&str> = r["files"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        ref_domain.get(&(a, b)).is_some_and(|old| files.is_subset(old))
    });

    if let (Some(c_fo), Some(r_fo)) = (candidate["fan_out"].as_object(), reference["fan_out"].as_object()) {
        allowed &= c_fo.iter().all(|(m, targets)| {
            let c_set: BTreeSet<&str> = targets.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let r_set: BTreeSet<&str> = r_fo.get(m).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            c_set.is_subset(&r_set)
        });
    } else {
        allowed = false;
    }

    if reference.get("layers").is_some() {
        let efiles = metrics.map(edge_files_map);
        allowed &= candidate.get("layers") == reference.get("layers");
        if let (Some(c_ft), Some(r_ft)) = (
            candidate.get("fan_out_targets").and_then(Value::as_object),
            reference.get("fan_out_targets").and_then(Value::as_object),
        ) {
            let c_keys: BTreeSet<&str> = c_ft.keys().map(String::as_str).collect();
            let r_keys: BTreeSet<&str> = r_ft.keys().map(String::as_str).collect();
            allowed &= c_keys == r_keys
                && c_ft.iter().all(|(m, list)| {
                    let cs: BTreeSet<&str> = list.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    let rs: BTreeSet<&str> = r_ft[m].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    cs.is_subset(&rs)
                });
        } else {
            allowed = false;
        }
        if let (Some(c_up), Some(r_up)) = (
            candidate.get("upward").and_then(Value::as_array),
            reference.get("upward").and_then(Value::as_array),
        ) {
            allowed &= c_up.iter().all(|row| {
                let key = row["from"].as_str().zip(row["to"].as_str()).map(|(a, b)| (a.to_owned(), b.to_owned()));
                let measured = efiles
                    .as_ref()
                    .and_then(|m| key.as_ref().map(|k| m.get(k).cloned().unwrap_or_default()));
                r_up.iter().any(|old| {
                    old["from"] == row["from"]
                        && old["to"] == row["to"]
                        && tightening_problem(old, row, measured.as_ref()).is_none()
                })
            });
        } else {
            allowed = false;
        }
    }

    allowed &= bypass::bypass_reference_ok(candidate, reference, measured_bypasses);

    if allowed {
        Vec::new()
    } else {
        vec![Diagnostic {
            rule: "baseline_growth".into(),
            modules: Vec::new(),
            files: vec!["engine/arch/baseline.json".into()],
            why: "candidate baseline increases or reassigns integrator debt".into(),
            fix: "restore the integrator metadata and only remove resolved entries".into(),
        }]
    }
}
