use super::{executors::Executors, git::error};
use crate::base::{Failure, Res};
use proc_macro2::Span;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use syn::{
    spanned::Spanned,
    visit::{self, Visit},
    Attribute, Expr, Item, Meta, UseTree,
};

type Names = Vec<String>;
type Bindings = BTreeMap<String, Names>;

struct Import {
    path: Names,
    local: Option<String>,
    span: Span,
    prefix_lines: Vec<usize>,
}

fn imports(tree: &UseTree, path: &mut Vec<(String, usize)>, out: &mut Vec<Import>) {
    let (local, span, component) = match tree {
        UseTree::Path(node) => {
            path.push((ident(&node.ident), node.ident.span().start().line));
            imports(&node.tree, path, out);
            path.pop();
            return;
        }
        UseTree::Group(node) => {
            for tree in &node.items {
                imports(tree, path, out);
            }
            return;
        }
        UseTree::Name(node) if node.ident == "self" && !path.is_empty() => {
            (path.last().map(|(name, _)| name.clone()), node.span(), None)
        }
        UseTree::Name(node) => (
            Some(ident(&node.ident)),
            node.span(),
            Some(ident(&node.ident)),
        ),
        UseTree::Rename(node) => (
            Some(ident(&node.rename)),
            node.span(),
            (node.ident != "self" || path.is_empty()).then(|| ident(&node.ident)),
        ),
        UseTree::Glob(node) => (None, node.span(), Some("*".into())),
    };
    let mut parts: Names = path.iter().map(|(name, _)| name.clone()).collect();
    parts.extend(component);
    out.push(Import {
        path: parts,
        local,
        span,
        prefix_lines: path.iter().map(|(_, line)| *line).collect(),
    });
}

fn bindings<'a>(items: impl IntoIterator<Item = &'a Item>) -> Bindings {
    let mut out = Bindings::new();
    for item in items {
        match item {
            Item::Use(item) if item.leading_colon.is_none() => {
                let mut leaves = Vec::new();
                imports(&item.tree, &mut Vec::new(), &mut leaves);
                for leaf in leaves {
                    if let Some(local) = leaf.local {
                        out.insert(local, leaf.path);
                    }
                }
            }
            Item::ExternCrate(item) => {
                let name = ident(&item.ident);
                let alias = item
                    .rename
                    .as_ref()
                    .map_or_else(|| name.clone(), |(_, id)| ident(id));
                out.insert(alias, vec![name]);
            }
            Item::Mod(item) => {
                out.insert(ident(&item.ident), Vec::new());
            }
            _ => {}
        }
    }
    out
}

fn ident(value: &syn::Ident) -> String {
    let value = value.to_string();
    value.strip_prefix("r#").unwrap_or(&value).to_owned()
}

fn parts(path: &syn::Path) -> Names {
    path.segments.iter().map(|seg| ident(&seg.ident)).collect()
}

pub(super) fn parse(file: &str, source: &str) -> Res<syn::File> {
    syn::parse_file(source).map_err(|e| {
        error(
            "slop_parse",
            format!("{file}:{}: {e}", e.span().start().line),
        )
    })
}

fn requires_test(meta: &Meta) -> bool {
    if let Meta::Path(path) = meta {
        return path.is_ident("test");
    }
    let Meta::List(list) = meta else {
        return false;
    };
    let parser = syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated;
    let Ok(terms) = list.parse_args_with(parser) else {
        return false;
    };
    if list.path.is_ident("all") {
        terms.iter().any(requires_test)
    } else {
        list.path.is_ident("any") && !terms.is_empty() && terms.iter().all(requires_test)
    }
}

fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg") && a.parse_args::<Meta>().is_ok_and(|m| requires_test(&m)))
    })
}

fn ignore_reasons(meta: &Meta, reasons: &mut Vec<String>) -> syn::Result<()> {
    if meta.path().is_ident("ignore") {
        let reason = match meta {
            Meta::NameValue(value) => match &value.value {
                Expr::Lit(expr) => match &expr.lit {
                    syn::Lit::Str(reason) => reason.value(),
                    _ => String::new(),
                },
                _ => String::new(),
            },
            _ => String::new(),
        };
        reasons.push(reason);
    } else if let Meta::List(list) = meta {
        if list.path.is_ident("cfg_attr") {
            let args = list.parse_args_with(
                syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated,
            )?;
            for meta in args.iter().skip(1) {
                ignore_reasons(meta, reasons)?;
            }
        }
    }
    Ok(())
}

pub(super) struct Index {
    pub top: BTreeSet<String>,
    root_items: BTreeSet<String>,
    root_bindings: Bindings,
    exported_macros: Bindings,
    pub modules: BTreeMap<Names, String>,
    paths: BTreeMap<String, (Names, bool)>,
}

fn physical(file: &str) -> Names {
    let Some(file) = file.strip_prefix("src/") else {
        return Vec::new();
    };
    if matches!(file, "lib.rs" | "main.rs") || file.starts_with("bin/") {
        return Vec::new();
    }
    let mut path: Names = file
        .trim_end_matches(".rs")
        .split('/')
        .map(str::to_owned)
        .collect();
    if path.last().is_some_and(|name| name == "mod") {
        path.pop();
    }
    path
}

impl Index {
    pub fn new<'a>(paths: impl IntoIterator<Item = &'a str>, root: Option<&syn::File>) -> Self {
        let mut out = Self {
            top: BTreeSet::new(),
            root_items: BTreeSet::new(),
            root_bindings: root.map(|file| bindings(&file.items)).unwrap_or_default(),
            exported_macros: Bindings::new(),
            modules: BTreeMap::new(),
            paths: BTreeMap::new(),
        };
        for file in paths {
            let path = physical(file);
            if let Some(owner) = path.first() {
                out.top.insert(owner.clone());
                out.modules.insert(path.clone(), file.to_owned());
                out.paths.insert(file.to_owned(), (path, false));
            }
        }
        if let Some(root) = root {
            for item in &root.items {
                let id = match item {
                    Item::Mod(x) => {
                        out.top.insert(ident(&x.ident));
                        &x.ident
                    }
                    Item::Const(x) => &x.ident,
                    Item::Enum(x) => &x.ident,
                    Item::Fn(x) => &x.sig.ident,
                    Item::Macro(x) => {
                        if let Some(id) = &x.ident {
                            id
                        } else {
                            continue;
                        }
                    }
                    Item::Static(x) => &x.ident,
                    Item::Struct(x) => &x.ident,
                    Item::Trait(x) => &x.ident,
                    Item::Type(x) => &x.ident,
                    Item::Union(x) => &x.ident,
                    _ => continue,
                };
                out.root_items.insert(ident(id));
            }
            out.declarations("src/lib.rs", &root.items);
        }
        out
    }

    fn declarations(&mut self, file: &str, items: &[Item]) {
        let (module, test) = self.location(file);
        let directory = file.rsplit_once('/').map_or("", |(dir, _)| dir);
        let stem = file
            .rsplit('/')
            .next()
            .unwrap_or(file)
            .trim_end_matches(".rs");
        let search = if matches!(stem, "lib" | "main" | "mod") {
            directory.into()
        } else {
            format!("{directory}/{stem}")
        };
        self.children(file, items, &module, &search, directory, test);
    }

    fn children(
        &mut self,
        file: &str,
        items: &[Item],
        parent: &[String],
        search: &str,
        explicit_dir: &str,
        inherited_test: bool,
    ) {
        for item in items {
            let Item::Mod(item) = item else {
                continue;
            };
            let name = ident(&item.ident);
            let mut module = parent.to_vec();
            module.push(name.clone());
            let test = inherited_test || test_only(&item.attrs);
            if let Some((_, children)) = &item.content {
                self.modules
                    .entry(module.clone())
                    .or_insert_with(|| file.to_owned());
                let search = format!("{search}/{name}");
                self.children(file, children, &module, &search, &search, test);
                continue;
            }
            let explicit = item.attrs.iter().find_map(|a| {
                let Meta::NameValue(meta) = &a.meta else {
                    return None;
                };
                let Expr::Lit(lit) = &meta.value else {
                    return None;
                };
                let syn::Lit::Str(path) = &lit.lit else {
                    return None;
                };
                meta.path.is_ident("path").then(|| path.value())
            });
            let candidates = match explicit {
                Some(path) => vec![normalize(&format!("{explicit_dir}/{path}"))],
                None => vec![
                    format!("{search}/{name}.rs"),
                    format!("{search}/{name}/mod.rs"),
                ],
            };
            if let Some(target) = candidates
                .into_iter()
                .find(|candidate| self.paths.contains_key(candidate))
            {
                self.paths.insert(target.clone(), (module.clone(), test));
                self.modules.insert(module, target);
            }
        }
    }

    pub fn resolve_files(&mut self, files: &BTreeMap<String, syn::File>) {
        let mut files: Vec<_> = files
            .iter()
            .filter(|(file, _)| file.starts_with("src/"))
            .collect();
        files.sort_by_key(|(file, _)| physical(file).len());
        for (file, ast) in &files {
            self.declarations(file, &ast.items);
        }
        for (file, ast) in files {
            if file != "src/main.rs" && !file.starts_with("src/bin/") {
                let (owner, _) = self.location(file);
                self.collect_exported_macros(&ast.items, &owner);
            }
        }
    }

    fn collect_exported_macros(&mut self, items: &[Item], owner: &[String]) {
        for item in items {
            match item {
                Item::Macro(item) if item.attrs.iter().any(|attr| attr.path().is_ident("macro_export")) => {
                    if let Some(name) = &item.ident {
                        let name = ident(name);
                        if !owner.is_empty() {
                            let mut path = owner.to_vec();
                            path.push(name.clone());
                            self.exported_macros.insert(name, path);
                        }
                    }
                }
                Item::Mod(item) => {
                    if let Some((_, items)) = &item.content {
                        let mut path = owner.to_vec();
                        path.push(ident(&item.ident));
                        self.collect_exported_macros(items, &path);
                    }
                }
                _ => {}
            }
        }
    }

    pub fn is_module(&self, path: &[String]) -> bool {
        self.modules.contains_key(path)
    }

    fn location(&self, file: &str) -> (Names, bool) {
        self.paths
            .get(file)
            .cloned()
            .unwrap_or_else(|| (physical(file), false))
    }
}

fn normalize(path: &str) -> String {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "." | "" => {}
            ".." if parts.last().is_some_and(|part| *part != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

#[derive(Debug, Serialize)]
pub(super) struct Edge {
    pub from: String,
    pub to: String,
    pub file: String,
    pub line: usize,
    pub symbol: String,
    pub test_only: bool,
    pub via: &'static str,
    pub target_file: String,
    #[serde(skip)]
    pub reexport: bool,
    #[serde(skip)]
    pub binary: bool,
    #[serde(skip)]
    pub end_line: usize,
    #[serde(skip)]
    pub prefix_lines: Vec<usize>,
}

pub(super) struct Ignore {
    pub first: usize,
    pub last: usize,
    pub test: String,
    pub reason: String,
}

pub(super) struct Delay {
    pub file: String,
    pub line: usize,
    pub snippet: String,
    pub last: usize,
}

/// A `use` binding declared at module level: `module::name` stands for `target`.
pub(super) struct Binding {
    pub module: Names,
    pub name: String,
    pub target: Names,
}

pub(super) struct Scan {
    pub edges: Vec<Edge>,
    /// Paths that stay inside their own top module; a re-export may still carry them out of it.
    pub local: Vec<Edge>,
    pub bindings: Vec<Binding>,
    pub ignores: Vec<Ignore>,
    pub delays: Vec<Delay>,
}

pub(super) fn scan(file: &str, text: &str, ast: &syn::File, index: Option<&Index>) -> Res<Scan> {
    let (module, inherited_test) =
        index.map_or_else(|| (physical(file), false), |ix| ix.location(file));
    let mut visitor = Scanner {
        file,
        text: ast_source(text),
        module,
        index,
        binary: file == "src/main.rs" || file.starts_with("src/bin/"),
        scopes: vec![bindings(&ast.items)],
        executors: Executors::default(),
        is_test: inherited_test || file.starts_with("tests/") || test_only(&ast.attrs),
        result: Scan {
            edges: Vec::new(),
            local: Vec::new(),
            bindings: Vec::new(),
            ignores: Vec::new(),
            delays: Vec::new(),
        },
        failure: None,
    };
    visitor.visit_file(ast);
    visitor.failure.map_or(Ok(visitor.result), Err)
}

fn ast_source(text: &str) -> &str {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.starts_with("#!") && !text.starts_with("#![") {
        return text.find('\n').map_or("", |index| &text[index..]);
    }
    text
}

struct Scanner<'a> {
    file: &'a str,
    text: &'a str,
    index: Option<&'a Index>,
    module: Names,
    scopes: Vec<Bindings>,
    executors: Executors,
    binary: bool,
    is_test: bool,
    result: Scan,
    failure: Option<Failure>,
}

impl Scanner<'_> {
    fn expand(&self, path: &[String], scope: usize) -> Names {
        let mut path = path.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(first) = path.first() {
            if matches!(
                first.as_str(),
                "crate" | "self" | "super" | "axiom" | "std" | "core"
            ) {
                break;
            }
            let binding = self.scopes[scope..]
                .iter()
                .rev()
                .find_map(|scope| scope.get(first));
            let Some(binding) = binding.filter(|binding| !binding.is_empty()) else {
                break;
            };
            if !seen.insert(first.clone()) || binding.first() == Some(first) {
                break;
            }
            path = binding.iter().chain(&path[1..]).cloned().collect();
        }
        path
    }

    fn edge(
        &mut self,
        path: &[String],
        first: Span,
        last: Span,
        reexport: bool,
        prefix_lines: Option<Vec<usize>>,
    ) -> Option<Names> {
        let index = self.index?;
        let expanded = self.expand(path, 0);
        let mut via = "crate";
        let mut pieces: Names = match expanded.first().map(String::as_str) {
            Some("axiom") if self.binary => expanded[1..].to_vec(),
            Some(_) if self.binary => return None,
            Some("crate") => expanded[1..].to_vec(),
            Some("self") => self.module.iter().chain(&expanded[1..]).cloned().collect(),
            Some("super") => {
                via = "super";
                let n = expanded.iter().take_while(|part| *part == "super").count();
                let Some(parent) = self.module.len().checked_sub(n) else {
                    self.unresolved(first, path, "climbs above the crate root");
                    return None;
                };
                self.module[..parent]
                    .iter()
                    .chain(&expanded[n..])
                    .cloned()
                    .collect()
            }
            Some(name)
                if prefix_lines.is_some() && self.module.is_empty() && index.top.contains(name) =>
            {
                expanded
            }
            _ => return None,
        };
        let mut visited = BTreeSet::new();
        while let Some(target) = pieces.first().filter(|target| !index.top.contains(*target)) {
            if !visited.insert(target.clone()) {
                self.unresolved(first, path, "cyclic crate-root re-export");
                return None;
            }
            if let Some(alias) = index
                .root_bindings
                .get(target)
                .or_else(|| index.exported_macros.get(target))
                .filter(|alias| !alias.is_empty())
            {
                let rest = if matches!(alias[0].as_str(), "crate" | "self") {
                    &alias[1..]
                } else if index.top.contains(&alias[0]) || index.root_items.contains(&alias[0]) {
                    alias
                } else {
                    return None;
                };
                pieces = rest.iter().chain(&pieces[1..]).cloned().collect();
                via = "root";
            } else if index.root_items.contains(target) {
                return None;
            } else {
                self.unresolved(first, path, &format!("unknown crate-root name {target}"));
                return None;
            }
        }
        let target = pieces.first()?;
        let owner = self.module.first().map_or("crate", String::as_str);
        let local = target == owner;
        let target_file = (1..=pieces.len())
            .rev()
            .find_map(|n| index.modules.get(&pieces[..n]))
            .cloned()
            .unwrap_or_else(|| self.file.to_owned());
        let edge = Edge {
            from: owner.into(),
            to: target.clone(),
            file: self.file.to_owned(),
            line: first.start().line,
            end_line: last.end().line,
            prefix_lines: prefix_lines.unwrap_or_default(),
            symbol: pieces.join("::"),
            test_only: self.is_test,
            via,
            target_file,
            reexport,
            binary: self.binary,
        };
        if local {
            self.result.local.push(edge);
        } else {
            self.result.edges.push(edge);
        }
        Some(pieces)
    }

    fn unresolved(&mut self, at: Span, path: &[String], reason: &str) {
        if self.failure.is_none() {
            self.failure = Some(error(
                "unresolved_path",
                format!(
                    "{}:{}: {}: {reason}",
                    self.file,
                    at.start().line,
                    path.join("::")
                ),
            ));
        }
    }

    fn delay(&mut self, span: Span) {
        let line = span.start().line;
        let Some(snippet) = self.text.get(span.byte_range()) else {
            self.failure = Some(error(
                "slop_parse",
                format!("{}:{line}: invalid delay span", self.file),
            ));
            return;
        };
        self.result.delays.push(Delay {
            file: self.file.to_owned(),
            line,
            last: span.end().line,
            snippet: snippet.split_whitespace().collect::<Vec<_>>().join(" "),
        });
    }
}

impl<'ast> Visit<'ast> for Scanner<'_> {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let Some((_, items)) = &node.content else {
            return;
        };
        let test = self.is_test;
        self.is_test |= test_only(&node.attrs);
        self.module.push(ident(&node.ident));
        let scopes = std::mem::replace(&mut self.scopes, vec![bindings(items)]);
        visit::visit_item_mod(self, node);
        self.scopes = scopes;
        self.module.pop();
        self.is_test = test;
    }

    fn visit_block(&mut self, node: &'ast syn::Block) {
        self.scopes
            .push(bindings(node.stmts.iter().filter_map(|stmt| match stmt {
                syn::Stmt::Item(item) => Some(item),
                _ => None,
            })));
        self.executors.enter();
        visit::visit_block(self, node);
        self.executors.leave();
        self.scopes.pop();
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let name = ident(&node.sig.ident);
        let test = self.is_test;
        self.is_test |= test_only(&node.attrs);
        for attr in &node.attrs {
            let mut reasons = Vec::new();
            if let Err(e) = ignore_reasons(&attr.meta, &mut reasons) {
                self.failure = Some(error(
                    "slop_parse",
                    format!("{}:{}: {e}", self.file, e.span().start().line),
                ));
                return;
            }
            if reasons.is_empty() {
                continue;
            }
            let qualified = self
                .module
                .iter()
                .chain(std::iter::once(&name))
                .cloned()
                .collect::<Vec<_>>();
            let qualified = qualified.join("::");
            self.result.ignores.extend(reasons.into_iter().map(|reason| Ignore {
                first: attr.span().start().line,
                last: attr.span().end().line,
                test: qualified.clone(),
                reason,
            }));
        }
        let executors = std::mem::replace(&mut self.executors, Executors::function(&node.sig));
        visit::visit_item_fn(self, node);
        self.executors = executors;
        self.is_test = test;
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let test = self.is_test;
        self.is_test |= test_only(&node.attrs);
        let executors = std::mem::replace(&mut self.executors, Executors::function(&node.sig));
        visit::visit_impl_item_fn(self, node);
        self.executors = executors;
        self.is_test = test;
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        if node.leading_colon.is_some() {
            return;
        }
        let test = self.is_test;
        self.is_test |= test_only(&node.attrs);
        let mut leaves = Vec::new();
        imports(&node.tree, &mut Vec::new(), &mut leaves);
        let reexport = matches!(node.vis, syn::Visibility::Public(_));
        let module_level = self.scopes.len() == 1;
        for leaf in leaves {
            let target = self.edge(
                &leaf.path,
                leaf.span,
                leaf.span,
                reexport,
                Some(leaf.prefix_lines),
            );
            if let (true, Some(name), Some(target)) = (module_level, leaf.local, target) {
                self.result.bindings.push(Binding { module: self.module.clone(), name, target });
            }
        }
        self.is_test = test;
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if path.leading_colon.is_none() && path.segments.len() > 1 {
            let _ = self.edge(&parts(path), path.span(), path.span(), false, None);
        }
        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        use syn::parse::Parser;
        let exprs = syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated;
        if let Ok(expressions) = exprs.parse2(node.tokens.clone()) {
            for expr in &expressions {
                self.visit_expr(expr);
            }
        } else if self.index.is_some() {
            super::tokens::paths(node.tokens.clone(), &mut |path, first, last| {
                let _ = self.edge(path, first, last, false, None);
            });
        }
        visit::visit_macro(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let Expr::Path(path) = node.func.as_ref() {
            if self.expand(&parts(&path.path), 0) == ["std", "thread", "sleep"] {
                self.delay(node.span());
            }
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_await(&mut self, node: &'ast syn::ExprAwait) {
        if let Expr::MethodCall(call) = node.base.as_ref() {
            if call.method == "timer" && self.executors.recognizes(&call.receiver) {
                self.delay(node.span());
            }
        }
        visit::visit_expr_await(self, node);
    }

    fn visit_local(&mut self, node: &'ast syn::Local) {
        visit::visit_local(self, node);
        let is_executor = node
            .init
            .as_ref()
            .is_some_and(|init| self.executors.recognizes(&init.expr));
        self.executors.bind(&node.pat, is_executor);
    }
}
