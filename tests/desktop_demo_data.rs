use proc_macro2::{TokenStream, TokenTree};
use regex::Regex;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
use syn::{
    visit::{self, Visit},
    Attribute, ItemMod, LitStr, Meta,
};

fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("test")
            || (attr.path().is_ident("cfg")
                && attr.parse_args::<syn::Path>().is_ok_and(|path| path.is_ident("test")))
    })
}

#[derive(Default)]
struct TestModules {
    named: Vec<String>,
    explicit: Vec<PathBuf>,
}

impl<'ast> Visit<'ast> for TestModules {
    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        if module.content.is_none() && test_only(&module.attrs) {
            let explicit = module.attrs.iter().find_map(|attr| match &attr.meta {
                Meta::NameValue(value) if value.path.is_ident("path") => match &value.value {
                    syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(path), .. }) => Some(path.value()),
                    _ => None,
                },
                _ => None,
            });
            if let Some(path) = explicit {
                self.explicit.push(PathBuf::from(path));
            } else {
                self.named.push(module.ident.to_string());
            }
        }
        visit::visit_item_mod(self, module);
    }
}

struct Scan<'a> {
    forbidden: &'a Regex,
    lines: BTreeSet<usize>,
}

impl Scan<'_> {
    fn macro_literals(&mut self, tokens: TokenStream) {
        for token in tokens {
            match token {
                TokenTree::Group(group) => self.macro_literals(group.stream()),
                TokenTree::Literal(literal) => {
                    if let Ok(string) = syn::parse2::<LitStr>(TokenTree::Literal(literal).into()) {
                        self.visit_lit_str(&string);
                    }
                }
                _ => (),
            }
        }
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    fn visit_file(&mut self, file: &'ast syn::File) {
        if !test_only(&file.attrs) {
            visit::visit_file(self, file);
        }
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        if !test_only(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if !test_only(&function.attrs) {
            visit::visit_item_fn(self, function);
        }
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        self.macro_literals(invocation.tokens.clone());
    }

    fn visit_lit_str(&mut self, literal: &'ast LitStr) {
        if self.forbidden.is_match(&literal.value()) {
            self.lines.insert(literal.span().start().line);
        }
    }
}

fn forbidden_paths() -> Regex {
    Regex::new(r"(?i)\b[a-z]:[/\\]|ml_hfo2|chronos-r5|open_design").unwrap()
}

#[test]
fn no_local_paths_in_demo_data() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src/desktop"), &mut files);
    files.sort();
    let syntax: Vec<_> = files
        .iter()
        .map(|path| {
            let source = fs::read_to_string(path).unwrap();
            syn::parse_file(&source).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        })
        .collect();

    let mut fixtures = BTreeSet::new();
    let mut fixture_dirs = BTreeSet::new();
    for (path, tree) in files.iter().zip(&syntax) {
        let parent = path.parent().unwrap();
        let module_dir = if path.file_name().unwrap() == "mod.rs" {
            parent.to_path_buf()
        } else {
            path.with_extension("")
        };
        let mut modules = TestModules::default();
        modules.visit_file(tree);
        let explicit = modules.explicit.into_iter().map(|relative| parent.join(relative));
        let named = modules.named.into_iter().flat_map(|name| {
            [module_dir.join(format!("{name}.rs")), module_dir.join(name).join("mod.rs")]
        });
        for candidate in explicit.chain(named) {
            if let Ok(fixture) = candidate.canonicalize() {
                let descendants = if fixture.file_name().unwrap() == "mod.rs" {
                    fixture.parent().unwrap().to_path_buf()
                } else {
                    fixture.with_extension("")
                };
                fixture_dirs.insert(descendants);
                fixtures.insert(fixture);
            }
        }
    }

    let forbidden = forbidden_paths();
    let mut violations = Vec::new();
    for (path, tree) in files.iter().zip(&syntax) {
        let canonical = path.canonicalize().unwrap();
        if fixtures.contains(&canonical) || fixture_dirs.iter().any(|dir| canonical.starts_with(dir)) {
            continue;
        }
        let mut scan = Scan { forbidden: &forbidden, lines: BTreeSet::new() };
        scan.visit_file(tree);
        let relative = path.strip_prefix(root).unwrap();
        for line in scan.lines {
            violations.push(format!("{}:{line}", relative.to_string_lossy().replace('\\', "/")));
        }
    }
    assert!(
        violations.is_empty(),
        "desktop production string literals contain local paths or project names:\n{}",
        violations.join("\n")
    );
}

#[test]
fn path_scan_covers_raw_escaped_and_macro_literals() {
    let tree = syn::parse_file(
        r##"
        const RAW: &str = r"E:\demo\notes.md";
        const ESCAPED: &str = "folders Z:\\demo and notes";
        const OWNER: &str = concat!("ML_HfO2", "ml_hfo2", "chronos-r5", "OPEN_DESIGN");
        const RELATIVE: &str = "see notes/setup.md or https://example.com";
        // Y:/only-a-comment
        #[cfg(test)]
        mod tests { const FIXTURE: &str = "X:/classification-input"; }
        "##,
    )
    .unwrap();
    let forbidden = forbidden_paths();
    let mut scan = Scan { forbidden: &forbidden, lines: BTreeSet::new() };
    scan.visit_file(&tree);
    assert_eq!(scan.lines, BTreeSet::from([2, 3, 4]));
    for marker in ["ML_HfO2", "ml_hfo2", "chronos-r5", "OPEN_DESIGN"] {
        assert!(forbidden.is_match(marker), "missed owner marker {marker}");
    }
}

#[test]
fn desk_gates_sources_are_at_most_800_lines() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = [
        "src/desktop/model.rs",
        "src/desktop/model/facade/settings.rs",
        "src/desktop/model/facade/work.rs",
        "src/council/mod.rs",
    ]
    .into_iter()
    .map(|path| root.join(path))
    .collect::<Vec<_>>();
    for dir in ["src/desktop/model/parts", "src/council/core"] {
        let dir = root.join(dir);
        if dir.is_dir() {
            rust_files(&dir, &mut files);
        }
    }
    files.sort();
    let oversized: Vec<_> = files
        .iter()
        .filter_map(|path| {
            let lines = fs::read_to_string(path).unwrap().lines().count();
            (lines > 800).then(|| format!("{}: {lines}", path.strip_prefix(root).unwrap().display()))
        })
        .collect();
    assert!(oversized.is_empty(), "desk-gates sources exceed 800 lines:\n{}", oversized.join("\n"));
}
