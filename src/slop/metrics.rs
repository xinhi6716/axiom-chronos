use super::{
    ast::{self, Edge},
    git::{error, io, Git},
    rules,
};
use crate::base::Res;
use proc_macro2::TokenTree;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use syn::visit::{self, Visit};

pub fn edges(repo: &Path) -> Res<Value> {
    let commit = Git(repo).revision("HEAD")?;
    let mut sources = BTreeMap::new();
    collect(repo, &repo.join("src"), &mut sources)?;
    let tests = repo.join("tests");
    match fs::metadata(&tests) {
        Ok(_) => collect(repo, &tests, &mut sources)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(&tests, e)),
    }
    let parsed = sources
        .iter()
        .map(|(file, source)| Ok((file.clone(), ast::parse(file, source)?)))
        .collect::<Res<BTreeMap<_, _>>>()?;
    let mut index = ast::Index::new(parsed.keys().map(String::as_str), parsed.get("src/lib.rs"));
    index.resolve_files(&parsed);

    let mut uses = BTreeMap::new();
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
    }))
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

fn collect(root: &Path, directory: &Path, files: &mut BTreeMap<String, String>) -> Res<()> {
    for entry in fs::read_dir(directory).map_err(|e| io(directory, e))? {
        let entry = entry.map_err(|e| io(directory, e))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| io(&path, e))?;
        if kind.is_dir() {
            collect(root, &path, files)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            if !kind.is_file() {
                return Err(error(
                    "slop_io",
                    format!("{}: expected regular Rust file", path.display()),
                ));
            }
            let name = path
                .strip_prefix(root)
                .ok()
                .and_then(Path::to_str)
                .ok_or_else(|| {
                    error(
                        "slop_io",
                        format!("invalid UTF-8 Rust path: {}", path.display()),
                    )
                })?;
            if rules::S03.exempts(&name.replace('\\', "/")) {
                continue;
            }
            let text = fs::read_to_string(&path).map_err(|e| io(&path, e))?;
            files.insert(name.replace('\\', "/"), text);
        }
    }
    Ok(())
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
