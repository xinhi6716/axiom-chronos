use super::{
    ast::{self, Edge},
    git::{error, Git},
    rules,
};
use crate::base::Res;
use proc_macro2::TokenTree;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use syn::visit::{self, Visit};

pub fn edges(repo: &Path) -> Res<Value> {
    let git = Git(repo);
    let commit = git.revision("HEAD")?;
    let paths = git.paths(&commit, "src")?;
    if !paths.iter().any(|path| path.starts_with("src/")) {
        return Err(error("slop_io", "no src/ directory in the selected commit"));
    }
    let mut sources = BTreeMap::new();
    for path in paths.into_iter().chain(git.paths(&commit, "tests")?) {
        if path.ends_with(".rs") && !rules::S03.exempts(&path) {
            sources.insert(path.clone(), git.blob(&commit, &path)?);
        }
    }
    let parsed = sources
        .iter()
        .map(|(file, source)| Ok((file.clone(), ast::parse(file, source)?)))
        .collect::<Res<BTreeMap<_, _>>>()?;
    let mut index = ast::Index::new(parsed.keys().map(String::as_str), parsed.get("src/lib.rs"));
    index.resolve_files(&parsed);

    let mut uses = BTreeMap::new();
    let mut local = Vec::new();
    let mut bound = BTreeMap::new();
    let mut declared = BTreeSet::new();
    let mut globs = BTreeMap::<Vec<String>, Vec<Vec<String>>>::new();
    let mut binaries = BTreeMap::new();
    let mut exports = BTreeMap::new();
    let mut big_files = Vec::new();
    let mut ignored = Vec::new();
    let mut group_skips = BTreeMap::new();
    let mut private = BTreeSet::new();
    let mut line_comments = 0usize;
    for (file, ast) in &parsed {
        let src = file.starts_with("src/");
        let source = &sources[file];
        let scan = ast::scan(file, source, ast, src.then_some(&index))?;
        for entry in scan.ignores {
            let test = entry.test.rsplit("::").next().unwrap_or(&entry.test);
            ignored.push((file, test.to_owned(), entry.reason));
        }
        if !src && file != "tests/desktop_architecture.rs" {
            continue;
        }
        let mut facts = Facts::default();
        facts.visit_file(ast);
        if !src {
            group_skips = facts.group_skips;
            continue;
        }
        line_comments = line_comments
            .checked_add(rules::comments(file, source)?.len())
            .ok_or_else(|| error("slop_metrics", "line comment count overflow"))?;
        let lines = source.lines().count();
        if lines > 800 {
            big_files.push(json!({"path": file, "lines": lines}));
        }
        if !file.starts_with("src/desktop/ux/real/") {
            private.extend(
                facts
                    .background
                    .into_iter()
                    .map(|line| format!("{file}:{line}")),
            );
        }
        local.extend(scan.local.into_iter().filter(|edge| !edge.binary));
        for binding in scan.bindings {
            let mut key = binding.module;
            key.push(binding.name);
            bound.insert(key, binding.target);
        }
        declared.extend(scan.declared);
        for (module, target) in scan.globs {
            globs.entry(module).or_default().push(target);
        }
        for edge in scan.edges {
            let key = (&edge.file, edge.line, &edge.symbol);
            if edge.binary {
                binaries.insert((key.0.clone(), key.1, key.2.clone()),
                    json!({"file": edge.file, "line": edge.line, "module": edge.to, "symbol": edge.symbol}));
                continue;
            }
            if edge.reexport {
                exports.insert((key.0.clone(), key.1, edge.from.clone(), edge.to.clone(), key.2.clone()),
                    json!({"file": edge.file, "line": edge.line, "from": edge.from, "to": edge.to, "symbol": edge.symbol}));
            }
            if edge.from != "crate" {
                let key = (
                    edge.from.clone(),
                    edge.to.clone(),
                    edge.file.clone(),
                    edge.line,
                    edge.symbol.clone(),
                );
                uses.entry(key)
                    .and_modify(|old: &mut Edge| old.test_only &= edge.test_only)
                    .or_insert(edge);
            }
        }
    }
    let names = Names { bound: &bound, declared: &declared, globs: &globs, index: &index };
    let reexport_uses = through_bindings(local, &names)?;
    let mut grouped = BTreeMap::<_, (BTreeSet<_>, bool)>::new();
    for edge in uses.values() {
        let (files, test) = grouped
            .entry((edge.from.as_str(), edge.to.as_str()))
            .or_insert_with(|| (BTreeSet::new(), true));
        files.insert(edge.file.as_str());
        *test &= edge.test_only;
    }
    let mut edges = Vec::new();
    let mut cycles = Vec::new();
    let mut fan_out = BTreeMap::<&str, Vec<&str>>::new();
    let mut reverse = BTreeMap::<&str, Vec<&str>>::new();
    let mut domain_edges = Vec::new();
    for (&(a, b), (files, test)) in &grouped {
        let edge = json!({"from": a, "to": b, "files": files, "test_only": test});
        if a < b && grouped.contains_key(&(b, a)) {
            cycles.push([a, b]);
        }
        if matches!(a, "orch" | "bridge")
            && matches!(b, "research_program" | "research_workspace" | "paper")
        {
            domain_edges.push(edge.clone());
        }
        fan_out.entry(a).or_default().push(b);
        reverse.entry(b).or_default().push(a);
        edges.push(edge);
    }
    let mut sccs = Vec::new();
    let mut assigned = BTreeSet::new();
    for node in fan_out.keys().copied() {
        if assigned.contains(node) {
            continue;
        }
        let out = reachable(node, &fan_out);
        let back = reachable(node, &reverse);
        let component: Vec<_> = out.intersection(&back).copied().collect();
        assigned.extend(component.iter().copied());
        if component.len() > 1 {
            sccs.push(component);
        }
    }
    ignored.sort();
    let pub_mods: BTreeSet<_> = parsed
        .get("src/lib.rs")
        .into_iter()
        .flat_map(|file| &file.items)
        .filter_map(|item| match item {
            syn::Item::Mod(node)
                if matches!(node.vis, syn::Visibility::Public(_)) && node.content.is_none() =>
            {
                Some(node.ident.to_string().trim_start_matches("r#").to_owned())
            }
            _ => None,
        })
        .collect();
    Ok(json!({
        "version": 1, "commit": commit, "top_modules": index.top,
        "edges": edges, "cycles": cycles, "fan_out": fan_out, "domain_edges": domain_edges,
        "big_files": big_files, "pub_mods": pub_mods,
        "ignored": ignored.into_iter().map(|(file, test, reason)| json!({"file": file, "test": test, "reason": reason})).collect::<Vec<_>>(),
        "group_skips": group_skips.into_iter().map(|(group, reason)| json!({"group": group, "reason": reason})).collect::<Vec<_>>(),
        "private_service_background": private, "line_comments": line_comments, "sccs": sccs,
        "uses": uses.into_values().collect::<Vec<_>>(),
        "bin_uses": binaries.into_values().collect::<Vec<_>>(),
        "reexports": exports.into_values().collect::<Vec<_>>(),
        "reexport_uses": reexport_uses,
    }))
}

/// What the crate's modules name: `use` bindings, defined or imported names, and glob imports.
struct Names<'a> {
    bound: &'a BTreeMap<Vec<String>, Vec<String>>,
    declared: &'a BTreeSet<Vec<String>>,
    globs: &'a BTreeMap<Vec<String>, Vec<Vec<String>>>,
    index: &'a ast::Index,
}

impl Names<'_> {
    /// A binding named like a real module only stands for a value at the end of a path; before
    /// more segments the name is the module (types and modules share one namespace).
    fn binding(&self, pieces: &[String]) -> Option<(usize, Vec<String>)> {
        (2..=pieces.len())
            .rev()
            .filter(|&n| n == pieces.len() || !self.index.is_module(&pieces[..n]))
            .find_map(|n| self.bound.get(&pieces[..n]).map(|target| (n, target.clone())))
    }

    /// The name right after the path's longest module prefix, when that module neither defines
    /// nor imports it by name, resolved through the module's glob imports.
    fn glob(&self, pieces: &[String]) -> Option<(usize, Vec<String>)> {
        let k = (1..pieces.len()).rev().find(|&k| self.index.is_module(&pieces[..k]))?;
        if self.declared.contains(&pieces[..=k]) {
            return None;
        }
        let mut seen = BTreeSet::from([pieces[..k].to_vec()]);
        self.through_globs(&pieces[..k], &pieces[k], &mut seen)
            .map(|target| (k + 1, target))
    }

    fn through_globs(
        &self,
        module: &[String],
        name: &String,
        seen: &mut BTreeSet<Vec<String>>,
    ) -> Option<Vec<String>> {
        for target in self.globs.get(module).into_iter().flatten() {
            if !seen.insert(target.clone()) {
                continue;
            }
            let mut key = target.clone();
            key.push(name.clone());
            if let Some(bound) = self.bound.get(&key) {
                return Some(bound.clone());
            }
            if self.declared.contains(&key) || self.index.is_module(&key) {
                return Some(key);
            }
            if let Some(found) = self.through_globs(target, name, seen) {
                return Some(found);
            }
        }
        None
    }
}

/// Same-module paths that reach another top module through `use` bindings or glob imports
/// (re-exports and imports seen from child modules). They never enter `uses`, which keeps
/// measure.py parity.
fn through_bindings(local: Vec<Edge>, names: &Names) -> Res<Vec<Edge>> {
    let mut out = BTreeMap::new();
    for mut edge in local {
        let mut pieces: Vec<String> = edge.symbol.split("::").map(str::to_owned).collect();
        let mut seen = BTreeSet::new();
        let mut via = "reexport";
        while pieces.first() == Some(&edge.from) {
            let Some((n, target)) = names.binding(&pieces).or_else(|| {
                let found = names.glob(&pieces);
                if found.is_some() {
                    via = "glob";
                }
                found
            }) else {
                break;
            };
            if !seen.insert(pieces[..n].to_vec()) {
                return Err(error(
                    "slop_metrics",
                    format!("{}:{}: cyclic use binding {}", edge.file, edge.line, edge.symbol),
                ));
            }
            pieces = target.iter().chain(&pieces[n..]).cloned().collect();
        }
        let Some(to) = pieces.first().filter(|to| **to != edge.from) else {
            continue;
        };
        edge.to = to.clone();
        edge.symbol = pieces.join("::");
        edge.via = via;
        out.entry((edge.file.clone(), edge.line, edge.symbol.clone()))
            .and_modify(|old: &mut Edge| old.test_only &= edge.test_only)
            .or_insert(edge);
    }
    Ok(out.into_values().collect())
}

fn reachable<'a>(node: &'a str, links: &BTreeMap<&'a str, Vec<&'a str>>) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut pending = vec![node];
    while let Some(next) = pending.pop() {
        if seen.insert(next) {
            pending.extend(links.get(next).into_iter().flatten().copied());
        }
    }
    seen
}

#[derive(Default)]
struct Facts {
    module: Vec<String>,
    group_skips: BTreeMap<String, String>,
    background: BTreeSet<usize>,
}

impl<'ast> Visit<'ast> for Facts {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        self.module.push(node.ident.to_string());
        visit::visit_item_mod(self, node);
        self.module.pop();
    }

    fn visit_ident(&mut self, id: &'ast syn::Ident) {
        if id == "ServiceBackground" {
            self.background.insert(id.span().start().line);
        }
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        if !node.path.is_ident("group_tests") {
            return;
        }
        let tokens: Vec<_> = node.tokens.clone().into_iter().collect();
        for window in tokens.windows(3) {
            let [TokenTree::Ident(group), TokenTree::Punct(colon), TokenTree::Literal(reason)] =
                window
            else {
                continue;
            };
            if colon.as_char() == ':' {
                if let Ok(reason) = syn::parse_str::<syn::LitStr>(&reason.to_string()) {
                    let key = self
                        .module
                        .last()
                        .map_or_else(|| group.to_string(), |m| format!("{m}::{group}"));
                    self.group_skips.insert(key, reason.value());
                }
            }
        }
    }
}
