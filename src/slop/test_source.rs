use super::{
    ast,
    git::{error, Git},
    syntax::{ident, test_only},
};
use crate::base::Res;
use std::{collections::BTreeSet, ops::Range, path::Path};
use syn::{
    spanned::Spanned,
    visit::{self, Visit},
    Item,
};

/// Prove that the desktop delta leaves production source unchanged. Missing Git
/// objects, unknown module declarations, and unparseable source fail closed.
pub(crate) fn desktop_test_only(
    repo: &Path,
    revision: &str,
    run: &str,
    candidate: &str,
    current_source: &str,
    scope: &[String],
) -> Res<bool> {
    let git = Git(repo);
    let revision = git.revision(revision)?;
    let (run, candidate) = git.trees(run, candidate)?;
    let scope: Vec<_> = scope.iter().map(|path| path.replace('\\', "/")).collect();
    let changes = |base: &str| {
        let mut args = vec![
            "--literal-pathspecs",
            "diff",
            "--raw",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "-z",
            base,
            &candidate,
            "--",
        ];
        args.extend(scope.iter().map(|path| path.trim_start_matches("./")));
        git.text(&args)
    };
    let mut base = run.as_str();
    let mut delta = changes(base)?;
    if !delta.split_terminator('\0').skip(1).step_by(2).any(desktop) {
        base = &revision;
        delta = changes(base)?;
    }
    let before = Tree {
        git: &git,
        tree: base,
        context: &revision,
        scope: &scope,
    };
    let after = Tree {
        tree: &candidate,
        context: current_source,
        ..before
    };
    let mut fields = delta.split_terminator('\0');
    while let Some(meta) = fields.next() {
        let file = fields
            .next()
            .ok_or_else(|| error("slop_diff", "missing changed path"))?;
        if !desktop(file) {
            continue;
        }
        let mut modes = meta.trim_start_matches(':').split_whitespace();
        let old_mode = modes.next().unwrap_or_default();
        let new_mode = modes.next().unwrap_or_default();
        if !file.ends_with(".rs")
            || !["000000", "100644", "100755"].contains(&old_mode)
            || !["000000", "100644", "100755"].contains(&new_mode)
            || old_mode != "000000" && new_mode != "000000" && old_mode != new_mode
        {
            return Ok(false);
        }
        let old = before.production(file, old_mode != "000000")?;
        let new = after.production(file, new_mode != "000000")?;
        if old != new {
            return Ok(false);
        }
    }
    Ok(true)
}

fn desktop(path: &str) -> bool {
    path.starts_with("src/desktop/") || path == "src/desktop.rs"
}

#[derive(Clone, Copy)]
struct Tree<'a> {
    git: &'a Git<'a>,
    tree: &'a str,
    context: &'a str,
    scope: &'a [String],
}

impl Tree<'_> {
    fn tree_for(&self, file: &str) -> &str {
        if self.scope.iter().any(|path| {
            let path = path.trim_start_matches("./").trim_end_matches('/');
            matches!(path, "" | ".")
                || file == path
                || file
                    .strip_prefix(path)
                    .is_some_and(|suffix| suffix.starts_with('/'))
        }) {
            self.tree
        } else {
            self.context
        }
    }

    fn test_module(&self, file: &str, visiting: &mut BTreeSet<String>) -> Res<bool> {
        if !visiting.insert(file.to_owned()) {
            return Ok(false);
        }
        let result = self.module_references_are_test_only(file, visiting);
        visiting.remove(file);
        result
    }

    fn module_references_are_test_only(
        &self,
        file: &str,
        visiting: &mut BTreeSet<String>,
    ) -> Res<bool> {
        let mut parents = BTreeSet::new();
        let mut parent = file.rsplit_once('/').map(|(parent, _)| parent);
        while let Some(dir) = parent {
            parents.insert(format!("{dir}.rs"));
            parents.insert(format!("{dir}/mod.rs"));
            parent = dir.rsplit_once('/').map(|(parent, _)| parent);
        }
        parents.extend(["src/lib.rs".to_owned(), "src/main.rs".to_owned()]);
        let anchor = file.strip_suffix("/mod.rs").unwrap_or(file);
        let name = anchor.rsplit('/').next().unwrap_or(anchor);
        let suffix = if file.ends_with("/mod.rs") {
            format!("{name}/mod.rs")
        } else {
            name.to_owned()
        };
        for tree in [self.tree, self.context] {
            for path in self.git.files_mentioning(tree, &suffix)? {
                if self.tree_for(&path) == tree {
                    parents.insert(path);
                }
            }
            if self.tree == self.context {
                break;
            }
        }
        parents.remove(file);
        let mut found = false;
        for parent in parents {
            let Some(source) = self.git.optional_blob(self.tree_for(&parent), &parent)? else {
                continue;
            };
            if source.contains(&suffix) && source.contains("include!") {
                return Ok(false);
            }
            let ast = ast::parse(&parent, &source)?;
            let (dir, filename) = parent.rsplit_once('/').unwrap_or(("", &parent));
            let stem = filename.trim_end_matches(".rs");
            let search = if matches!(stem, "mod" | "lib" | "main") || parent.starts_with("src/bin/")
            {
                dir.to_owned()
            } else {
                format!("{dir}/{stem}")
            };
            let mut references = Vec::new();
            declarations(
                &ast.items,
                file,
                &search,
                dir,
                test_only(&ast.attrs),
                &mut references,
            );
            if references.is_empty() {
                continue;
            }
            found = true;
            if references.contains(&false) && !self.test_module(&parent, visiting)? {
                return Ok(false);
            }
        }
        Ok(found)
    }

    fn production(&self, file: &str, present: bool) -> Res<(String, String)> {
        if !present {
            return Ok(Default::default());
        }
        let source = self.git.blob(self.tree, file)?;
        let source = source.strip_prefix('\u{feff}').unwrap_or(&source);
        let parsed = ast::parse(file, source)?;
        if test_only(&parsed.attrs) || self.test_module(file, &mut BTreeSet::new())? {
            return Ok(Default::default());
        }
        let mut test_items = TestItems(Vec::new());
        test_items.visit_file(&parsed);
        let mut kept = String::new();
        let mut start = 0;
        for range in test_items.0 {
            let text = source
                .get(start..range.start)
                .ok_or_else(|| error("slop_parse", format!("{file}: invalid test item span")))?;
            kept.push_str(text);
            start = range.end;
        }
        kept.push_str(
            source
                .get(start..)
                .ok_or_else(|| error("slop_parse", format!("{file}: invalid test item span")))?,
        );
        let tokens = kept
            .parse::<proc_macro2::TokenStream>()
            .map_err(|e| error("slop_parse", format!("{file}: {e}")))?;
        let lines = kept
            .lines()
            .map(str::trim_end)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        Ok((tokens.to_string(), lines))
    }
}

fn declarations(
    items: &[Item],
    file: &str,
    search: &str,
    dir: &str,
    testing: bool,
    found: &mut Vec<bool>,
) {
    for item in items {
        let Item::Mod(item) = item else { continue };
        let testing = testing || test_only(&item.attrs);
        if let Some((_, children)) = &item.content {
            let dir = format!("{search}/{}", ident(&item.ident));
            declarations(children, file, &dir, &dir, testing, found);
        } else if ast::module_candidates(item, search, dir)
            .iter()
            .any(|target| target == file)
        {
            found.push(testing);
        }
    }
}

struct TestItems(Vec<Range<usize>>);

macro_rules! test_items {
    ($method:ident, $item:ident, $($variant:ident),+) => {
        fn $method(&mut self, item: &'ast syn::$item) {
            let attrs = match item {
                $(syn::$item::$variant(item) => item.attrs.as_slice(),)+
                _ => &[],
            };
            if test_only(attrs) {
                self.0.push(item.span().byte_range());
            } else {
                visit::$method(self, item);
            }
        }
    };
}

impl<'ast> Visit<'ast> for TestItems {
    test_items!(
        visit_item,
        Item,
        Const,
        Enum,
        ExternCrate,
        Fn,
        ForeignMod,
        Impl,
        Macro,
        Mod,
        Static,
        Struct,
        Trait,
        TraitAlias,
        Type,
        Union,
        Use
    );
    test_items!(visit_impl_item, ImplItem, Const, Fn, Type, Macro);
    test_items!(visit_trait_item, TraitItem, Const, Fn, Type, Macro);
    test_items!(visit_foreign_item, ForeignItem, Fn, Static, Type, Macro);
}
