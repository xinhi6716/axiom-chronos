use crate::base::{Failure, Res};
use crate::orch::report::git;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use syn::{spanned::Spanned, Item, Visibility};

fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}

fn tree_oid(tree: &str) -> &str {
    tree.strip_prefix("tree:").unwrap_or(tree)
}

fn has_ident(text: &str, symbol: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|tok| tok == symbol)
}

fn public_items(src: &str) -> BTreeMap<String, String> {
    let Ok(file) = syn::parse_file(src) else {
        return BTreeMap::new();
    };
    let mut map = BTreeMap::new();
    for item in file.items {
        let (vis, name, span) = match &item {
            Item::Fn(i) => (&i.vis, i.sig.ident.to_string(), i.span()),
            Item::Struct(i) => (&i.vis, i.ident.to_string(), i.span()),
            Item::Enum(i) => (&i.vis, i.ident.to_string(), i.span()),
            Item::Trait(i) => (&i.vis, i.ident.to_string(), i.span()),
            Item::Const(i) => (&i.vis, i.ident.to_string(), i.span()),
            Item::Type(i) => (&i.vis, i.ident.to_string(), i.span()),
            _ => continue,
        };
        if !matches!(vis, Visibility::Inherited) {
            if let Some(body) = src.get(span.byte_range()) {
                map.insert(name, body.to_owned());
            }
        }
    }
    map
}

pub(crate) fn changed_public_symbols(
    repo: &Path,
    before: &str,
    after: &str,
    scope: &[String],
) -> Res<Vec<String>> {
    let before = tree_oid(before);
    let after = tree_oid(after);
    if before.is_empty() || after.is_empty() {
        return Ok(Vec::new());
    }
    let raw = git(
        repo,
        &[
            "diff-tree",
            "-r",
            "--diff-filter=AM",
            "--name-only",
            "-z",
            before,
            after,
        ],
    )?;
    let prefix = crate::orch::report::project_prefix(repo)?;
    let mut symbols = BTreeSet::new();
    for path in String::from_utf8_lossy(&raw)
        .split('\0')
        .filter(|p| p.ends_with(".rs"))
    {
        let rel = path.strip_prefix(&prefix).unwrap_or(path);
        if !scope.is_empty() && !scope.iter().any(|s| {
            let s = s.replace('\\', "/");
            rel == s || rel.starts_with(&format!("{}/", s.trim_end_matches('/')))
        }) {
            continue;
        }
        let new_bytes = git(repo, &["show", &format!("{after}:{path}")])?;
        let new_src = String::from_utf8_lossy(&new_bytes);
        let old_exists = git(repo, &["ls-tree", "-z", before, "--", path])?;
        let old_src = if old_exists.is_empty() {
            String::new()
        } else {
            String::from_utf8_lossy(&git(repo, &["show", &format!("{before}:{path}")])?).into_owned()
        };
        let old_items = public_items(&old_src);
        let new_items = public_items(&new_src);
        for (name, body) in new_items {
            if old_items.get(&name) != Some(&body) {
                symbols.insert(name);
            }
        }
        for name in old_items.keys() {
            if !new_src.contains(name) {
                symbols.insert(name.clone());
            }
        }
    }
    Ok(symbols.into_iter().collect())
}

fn walk_rs(dir: &Path, out: &mut Vec<PathBuf>) -> Res<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir).map_err(io)? {
        let path = entry.map_err(io)?.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target" || n == ".git") {
                continue;
            }
            walk_rs(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn in_scope(rel: &str, scope: &[String]) -> bool {
    scope.iter().any(|s| {
        let s = s.replace('\\', "/");
        rel == s || rel.starts_with(&format!("{}/", s.trim_end_matches('/')))
    })
}

pub(crate) fn out_of_scope_dependents(
    repo: &Path,
    before: &str,
    after: &str,
    scope: &[String],
) -> Res<Vec<(String, Vec<String>)>> {
    let symbols = changed_public_symbols(repo, before, after, scope)?;
    if symbols.is_empty() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    walk_rs(&repo.join("src"), &mut files)?;
    walk_rs(&repo.join("tests"), &mut files)?;
    files.sort();
    let mut hits = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(repo)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if in_scope(&rel, scope) {
            continue;
        }
        let text = fs::read_to_string(&path).map_err(io)?;
        let matched: Vec<String> = symbols
            .iter()
            .filter(|sym| has_ident(&text, sym))
            .cloned()
            .collect();
        if !matched.is_empty() {
            hits.push((rel, matched));
        }
    }
    Ok(hits)
}

pub fn caller_verify_targets(
    repo: &Path,
    before: &str,
    after: &str,
    scope: &[String],
) -> Res<Vec<String>> {
    let dependents = out_of_scope_dependents(repo, before, after, scope)?;
    let mut targets = BTreeSet::new();
    for (rel, _) in dependents {
        if let Some(rest) = rel.strip_prefix("tests/") {
            if !rest.contains('/') {
                if let Some(stem) = rest.strip_suffix(".rs") {
                    targets.insert(stem.to_owned());
                }
            }
        }
    }
    Ok(targets.into_iter().collect())
}

fn read_at_tree(repo: &Path, tree: &str, rel: &str) -> Option<String> {
    let oid = tree_oid(tree);
    if !oid.is_empty() {
        if let Ok(bytes) = git(repo, &["show", &format!("{oid}:{rel}")]) {
            return Some(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    let path = repo.join(rel);
    path.is_file().then(|| fs::read_to_string(path).ok()).flatten()
}

pub fn validate_blast_radius(repo: &Path, tree: &str, verdict: &Value) -> Res<()> {
    let err = |msg: String| Failure::new("invalid_blast_radius", msg);
    let Some(br) = verdict.get("blast_radius") else {
        return Ok(());
    };
    if br["what_it_does"]
        .as_str()
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return Err(err("blast_radius.what_it_does must be non-empty".into()));
    }
    for risk in br["risks"].as_array().into_iter().flatten() {
        let fl = risk["file_line"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| err("blast_radius risk missing file_line".into()))?;
        let (path, line_str) = fl
            .rsplit_once(':')
            .ok_or_else(|| err(format!("blast_radius file_line must be path:line, got {fl}")))?;
        let line: usize = line_str
            .parse()
            .map_err(|_| err(format!("invalid line number in file_line: {fl}")))?;
        let content = read_at_tree(repo, tree, path)
            .ok_or_else(|| err(format!("file_line path does not resolve at {tree}: {fl}")))?;
        let max_lines = content.lines().count().max(1);
        if line == 0 || line > max_lines {
            return Err(err(format!(
                "file_line {fl} out of bounds (1..={max_lines})"
            )));
        }
    }
    for item in br["cleared"].as_array().into_iter().flatten() {
        let what = item["what"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| err("blast_radius cleared item missing what".into()))?;
        if item["why"]
            .as_str()
            .map(str::trim)
            .is_none_or(str::is_empty)
        {
            return Err(err(format!(
                "blast_radius cleared item {what} has empty why"
            )));
        }
        let target_path = what.split(':').next().unwrap_or(what);
        let resolves = read_at_tree(repo, tree, target_path).is_some()
            || repo.join(target_path).exists();
        if !resolves {
            return Err(err(format!(
                "blast_radius cleared item does not resolve on tree: {what}"
            )));
        }
    }
    Ok(())
}

pub fn check_blast_radius_dependents(
    repo: &Path,
    before: &str,
    after: &str,
    scope: &[String],
    verdict: &Value,
) -> Res<()> {
    let dependents = out_of_scope_dependents(repo, before, after, scope)?;
    if dependents.is_empty() {
        return Ok(());
    }
    let br = &verdict["blast_radius"];
    let mut covered = BTreeSet::new();
    for risk in br["risks"].as_array().into_iter().flatten() {
        if let Some(fl) = risk["file_line"].as_str() {
            let path = fl.rsplit_once(':').map_or(fl, |(p, _)| p).replace('\\', "/");
            covered.insert(path);
        }
    }
    for item in br["cleared"].as_array().into_iter().flatten() {
        if let Some(what) = item["what"].as_str() {
            let path = what.split(':').next().unwrap_or(what).replace('\\', "/");
            covered.insert(path);
        }
    }
    let missing: Vec<String> = dependents
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| !covered.contains(path))
        .collect();
    if !missing.is_empty() {
        return Err(Failure::new(
            "unchecked_dependent",
            format!(
                "out-of-scope dependents neither listed as risk nor cleared: {}",
                missing.join(", ")
            ),
        ));
    }
    Ok(())
}
