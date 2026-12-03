use crate::base::Res;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

mod ast;
mod executors;
mod git;
mod inventory;
mod metrics;
mod rules;
mod syntax;
mod test_source;
mod tokens;

pub(crate) use test_source::desktop_test_only;

use git::{error, Git};
use rules::{S01, S02, S03, S04, S05};

pub use metrics::edges;

#[derive(Debug)]
pub struct Violation {
    pub file: String,
    pub line: usize,
    pub rule_id: String,
    pub why: String,
    pub how: String,
    pub example: String,
    pub kind: ViolationKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViolationKind {
    Slop,
    Comment,
}

impl Violation {
    pub fn for_worker(&self) -> String {
        format!(
            "[RULE {}] at {}:{}\nWHY: {}\nHOW TO FIX: {}\nEXAMPLE: {}\n",
            self.rule_id, self.file, self.line, self.why, self.how, self.example
        )
    }
}

pub fn lint_diff(
    repo: &Path,
    base: &str,
    head: &str,
    layers: Option<&Value>,
) -> Res<Vec<Violation>> {
    let git = Git(repo);
    let (base, head) = git.trees(base, head)?;
    lint(&git, &base, &head, layers.map(layer_map).transpose()?.as_ref(), None)
}

pub(crate) fn lint_candidate(
    repo: &Path,
    base: &str,
    head: &str,
    layers: Option<&Value>,
    paths: Option<&BTreeSet<String>>,
    owns_path: &dyn Fn(&str) -> bool,
) -> Res<Vec<Violation>> {
    if paths.is_some_and(|paths| {
        !paths.iter().any(|path| path.ends_with(".rs") || path == inventory::INVENTORY)
    }) {
        layers.map(layer_map).transpose()?;
        return Ok(Vec::new());
    }
    let git = Git(repo);
    let (base, head) = git.trees(base, head)?;
    lint(&git, &base, &head, layers.map(layer_map).transpose()?.as_ref(), Some(owns_path))
}

fn lint(
    git: &Git<'_>,
    base: &str,
    head: &str,
    layers: Option<&BTreeMap<String, u64>>,
    owns_path: Option<&dyn Fn(&str) -> bool>,
) -> Res<Vec<Violation>> {
    let mut violations = Vec::new();
    let changes = git.changes(base, head)?;
    let mut parsed = BTreeMap::new();
    let mut sources = BTreeMap::new();
    for change in &changes {
        let Some(file) = change.after.as_ref().filter(|file| !S01.exempts(file)) else {
            continue;
        };
        if change.added.is_empty() {
            continue;
        }
        let source = git.blob(head, file)?;
        let lines = source.lines().count();
        if lines > 800 && !S02.exempts(file) {
            let grew = match &change.before {
                Some(before) => lines > git.blob(base, before)?.lines().count(),
                None => true,
            };
            if grew {
                violations.push(S02.finding(file, change.added[0].start));
            }
        }
        for comment in rules::comments(file, &source)? {
            if change.includes(comment.line) {
                violations.extend(rules::comment_finding(file, comment));
            }
        }
        parsed.insert(file.clone(), ast::parse(file, &source)?);
        sources.insert(file.clone(), source);
    }
    let index = if layers.is_some() && parsed.keys().any(|file| file.starts_with("src/")) {
        let mut paths = BTreeMap::new();
        let mut macros = BTreeMap::new();
        // A unit tree contains its frozen scope only. Resolve names outside it
        // from the committed tree, excluding every path owned by the unit.
        let context = if owns_path.is_some() { git.checked_out_tree()? } else { None };
        if let (Some(context), Some(owns_path)) = (context.as_deref(), owns_path) {
            paths.extend(git.paths(context, "src")?.into_iter()
                .filter(|path| !owns_path(path)).map(|path| (path, context)));
            macros.extend(git.files_with_macro_exports(context)?.into_iter()
                .filter(|path| !owns_path(path)).map(|path| (path, context)));
        }
        for path in git.paths(head, "src")? {
            macros.remove(&path);
            paths.insert(path, head);
        }
        macros.extend(git.files_with_macro_exports(head)?.into_iter().map(|path| (path, head)));
        let root = if parsed.contains_key("src/lib.rs") {
            None
        } else {
            paths.get("src/lib.rs").map(|tree| {
                ast::parse("src/lib.rs", &git.blob(tree, "src/lib.rs")?)
            }).transpose()?
        };
        let mut index = ast::Index::new(
            paths
                .keys()
                .map(String::as_str)
                .filter(|p| p.ends_with(".rs")),
            parsed.get("src/lib.rs").or(root.as_ref()),
        );
        for (file, tree) in macros {
            if !parsed.contains_key(&file) {
                let ast = ast::parse(&file, &git.blob(tree, &file)?)?;
                parsed.insert(file, ast);
            }
        }
        index.resolve_files(&parsed);
        Some(index)
    } else {
        None
    };
    let mut registry = None;
    let mut waits = BTreeMap::new();
    for change in &changes {
        let Some(file) = &change.after else {
            continue;
        };
        let Some(ast) = parsed.get(file) else {
            continue;
        };
        let ix = index.as_ref().filter(|_| file.starts_with("src/"));
        let scan = ast::scan(file, &sources[file], ast, ix)?;
        if let Some(layers) = layers.filter(|_| !S03.exempts(file)) {
            for edge in scan.edges.iter().filter(|e| !e.binary && e.from != "crate") {
                let Some(line) = change.first_in(edge.line, edge.end_line).or_else(|| {
                    edge.prefix_lines
                        .iter()
                        .copied()
                        .find(|&line| change.includes(line))
                }) else {
                    continue;
                };
                let rank = |module: &str| {
                    layers.get(module).ok_or_else(|| {
                        error(
                            "slop_layers",
                            format!("missing layer for {module} ({}:{})", edge.file, edge.line),
                        )
                    })
                };
                if rank(&edge.from)? < rank(&edge.to)? {
                    violations.push(S03.finding(file, line));
                }
            }
        }
        for entry in scan
            .ignores
            .iter()
            .filter(|i| !S04.exempts(file) && change.intersects(i.first, i.last))
        {
            if registry.is_none() {
                registry = Some(
                    git.optional_blob(head, "engine/arch/ignored.toml")?
                        .map(|text| rules::IgnoreRegistry::parse(&text))
                        .transpose()?
                        .unwrap_or_default(),
                );
            }
            let bare = entry.test.rsplit("::").next();
            let unique = !scan
                .ignores
                .iter()
                .any(|other| other.test != entry.test && other.test.rsplit("::").next() == bare);
            if !registry
                .as_ref()
                .is_some_and(|reg| reg.contains(file, &entry.test, &entry.reason, unique))
            {
                violations.push(S04.finding(file, entry.first));
            }
        }
        if !S05.exempts(file) {
            waits.insert(file.clone(), scan.delays);
        }
    }
    for site in inventory::check(git, base, head, &changes, waits)? {
        violations.push(S05.finding(&site.file, site.line));
    }
    violations.sort_by(|a, b| (&a.file, a.line, &a.rule_id).cmp(&(&b.file, b.line, &b.rule_id)));
    violations.dedup_by(|a, b| a.file == b.file && a.line == b.line && a.rule_id == b.rule_id);
    Ok(violations)
}

fn layer_map(value: &Value) -> Res<BTreeMap<String, u64>> {
    let invalid = || error("slop_layers", "invalid architecture layers");
    let value = value
        .pointer("/structure/layers")
        .or_else(|| value.get("layers"))
        .unwrap_or(value);
    let mut map = BTreeMap::new();
    for layer in value.as_array().ok_or_else(invalid)? {
        let rank = layer
            .get("layer")
            .and_then(Value::as_u64)
            .ok_or_else(invalid)?;
        for module in layer
            .get("modules")
            .and_then(Value::as_array)
            .ok_or_else(invalid)?
        {
            let name = module
                .as_str()
                .filter(|name| !name.is_empty())
                .ok_or_else(invalid)?;
            if map.insert(name.to_owned(), rank).is_some() {
                return Err(error("slop_layers", format!("duplicate layer for {name}")));
            }
        }
    }
    if map.is_empty() {
        return Err(invalid());
    }
    Ok(map)
}

fn configured_layers(git: &Git<'_>, rev: &str) -> Res<Option<BTreeMap<String, u64>>> {
    let paths = [
        "docs/investigation/council/record.json",
        "engine/arch/baseline.json",
    ];
    for path in paths {
        if let Some(text) = git.optional_blob(rev, path)? {
            let config = serde_json::from_str(&text)
                .map_err(|e| error("slop_layers", format!("{path}: {e}")))?;
            return layer_map(&config).map(Some);
        }
    }
    Ok(None)
}

pub fn command(args: &[String]) -> i32 {
    match run(args) {
        Ok(code) => code,
        Err(failure) => {
            eprintln!("axiom: {failure}");
            2
        }
    }
}

fn run(args: &[String]) -> Res<i32> {
    let mut options = args.iter().map(String::as_str);
    let (mut base, mut head, mut ratchet) = ("HEAD^", "HEAD", false);
    let mut seen = BTreeSet::new();
    while let Some(option) = options.next() {
        if !seen.insert(option) {
            return Err(error("slop_usage", format!("duplicate option {option}")));
        }
        match option {
            "--code" => {}
            "--ratchet" => ratchet = true,
            "--base" | "--head" => {
                let value = options.next().ok_or_else(|| {
                    error("slop_usage", format!("missing revision after {option}"))
                })?;
                if option == "--base" {
                    base = value;
                } else {
                    head = value;
                }
            }
            _ => return Err(error("slop_usage", format!("unknown option {option}"))),
        }
    }
    let root = Git(Path::new(".")).root()?;
    let git = Git(&root);
    let base = git.revision(base)?;
    let head = git.revision(head)?;
    let layers = configured_layers(&git, &base)?;
    if layers.is_none() {
        eprintln!("axiom lint --code: S03 disabled (no architecture layers)");
    }
    let violations = lint(&git, &base, &head, layers.as_ref(), None)?;
    if !violations.is_empty() {
        for violation in violations {
            eprint!("{}", violation.for_worker());
        }
        return Ok(1);
    }
    if ratchet {
        inventory::ratchet(&git, &base, &head)?;
    }
    Ok(0)
}
