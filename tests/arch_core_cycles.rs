use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};

use axiom::modes::readonly::{ReadOnly, ToolRequest};
use serde_json::json;

fn source(relative: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(relative))
        .unwrap_or_else(|error| panic!("cannot read {relative}: {error}"))
}

struct ModuleNames<'a> {
    name: &'a str,
    found: bool,
}

impl ModuleNames<'_> {
    fn check(&mut self, ident: &syn::Ident) {
        self.found |= ident == self.name;
    }

    fn check_use(&mut self, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => {
                self.check(&path.ident);
                self.check_use(&path.tree);
            }
            syn::UseTree::Name(name) => self.check(&name.ident),
            syn::UseTree::Rename(rename) => self.check(&rename.ident),
            syn::UseTree::Group(group) => group.items.iter().for_each(|item| self.check_use(item)),
            syn::UseTree::Glob(_) => {}
        }
    }
}

impl<'ast> Visit<'ast> for ModuleNames<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        for part in &path.segments {
            self.check(&part.ident);
        }
        visit::visit_path(self, path);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.check_use(&item.tree);
    }

    fn visit_macro(&mut self, item: &'ast syn::Macro) {
        if let Ok(args) = item.parse_body_with(
            syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated,
        ) {
            for arg in &args {
                self.visit_expr(arg);
            }
        }
        visit::visit_macro(self, item);
    }
}

fn no_module(relative: &str, name: &str, message: &str) {
    let parsed = syn::parse_file(&source(relative)).expect("module source parses as Rust");
    let mut scan = ModuleNames { name, found: false };
    scan.visit_file(&parsed);
    assert!(!scan.found, "{message}");
}

#[test]
fn storage_takes_build_identity_from_caller() {
    no_module(
        "src/storage/retention.rs",
        "engine",
        "retention must not name engine",
    );
}

#[test]
fn hook_line_limit_comes_from_base() {
    no_module(
        "src/usage/scan.rs",
        "hook",
        "usage scanner must not name hook",
    );
    assert!(
        source("src/usage/scan.rs").contains("base::MAX_READ_LINES"),
        "usage scanner must use the S2 line limit"
    );
}

#[test]
fn laya_directory_comes_from_base() {
    no_module(
        "src/usage/laya.rs",
        "laya",
        "Laya usage must not name the Laya module",
    );
    assert!(
        source("src/usage/laya.rs").contains("base::laya_dir"),
        "Laya usage must use the S2 path helper"
    );
}

#[test]
fn laya_usage_leaves_locking_to_caller() {
    no_module("src/usage/laya.rs", "orch", "Laya usage must not name orch");
}

#[test]
fn memory_uses_transaction_seam() {
    no_module("src/memory/mod.rs", "graph", "memory must not name graph");
}

#[test]
fn typed_write_data_is_reexported_by_graph() {
    let graph = source("src/graph/types.rs");
    let item = graph
        .lines()
        .find(|line| line.starts_with("pub use crate::base::"));
    assert!(
        item.is_some_and(|item| ["TypedWrite", "NodeSpec", "LinkSpec"]
            .iter()
            .all(|name| item.contains(name))),
        "graph must re-export the three typed-write data types from base"
    );
}

#[test]
fn plaza_memory_reports_uninitialized_without_creating_home() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("not-created");
    let readonly = ReadOnly::new(None, &home);
    for (tool, args) in [
        ("memory_search", json!({"query": "anything"})),
        ("memory_get", json!({"id": 1})),
    ] {
        let result = readonly.call(&ToolRequest { tool: tool.into(), args });
        assert!(
            !home.exists(),
            "{tool} must not create a memory directory or database"
        );
        assert_eq!(result.unwrap_err().kind, "memory_not_initialized");
    }
}

#[test]
fn plaza_memory_reads_without_migration() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("memory");
    std::fs::create_dir(&root).unwrap();
    let db_file = root.join("memory.db");
    let db = rusqlite::Connection::open(&db_file).unwrap();
    db.execute_batch("CREATE TABLE entries (id INTEGER PRIMARY KEY, project TEXT, unit TEXT,
         title TEXT, summary TEXT, body TEXT, symbols TEXT, wish TEXT, files TEXT,
         project_dir TEXT, created REAL, confirmed REAL, corrected REAL);
         CREATE VIRTUAL TABLE entries_fts USING fts5(title, summary, body, symbols, wish,
         content='entries', content_rowid='id', tokenize='trigram');
         INSERT INTO entries VALUES (42,'p','u','Fixture','summary','body','','wish','[]','',7,NULL,NULL);
         INSERT INTO entries_fts(entries_fts) VALUES ('rebuild');").unwrap();
    drop(db);
    let before = std::fs::read(&db_file).unwrap();
    let readonly = ReadOnly::new(None, home.path());
    for (tool, args, reply) in [
        (
            "memory_search",
            json!({"query": "Fixture"}),
            "/entries/0/id",
        ),
        ("memory_get", json!({"id": 42}), "/entry/id"),
    ] {
        let output = readonly
            .call(&ToolRequest { tool: tool.into(), args })
            .unwrap();
        let output: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(output.pointer(reply), Some(&json!(42)));
        assert!(
            std::fs::read(&db_file).unwrap() == before,
            "{tool} must leave the memory database byte-for-byte unchanged"
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    }
}

#[test]
fn doctor_drops_legacy_codegraph() {
    no_module(
        "src/cli/doctor.rs",
        "codegraph",
        "CLI doctor must not name codegraph",
    );
}

#[test]
fn doctor_delegates_checks_to_service() {
    let cli = source("src/cli/doctor.rs");
    assert!(
        cli.contains("service::diagnostics"),
        "CLI doctor must use service::diagnostics"
    );
    let service = source("src/service/diagnostics.rs");
    assert!(
        service.contains("graph::code"),
        "service diagnostics must use the built-in graph index"
    );
    no_module(
        "src/service/diagnostics.rs",
        "codegraph",
        "service diagnostics must not name codegraph",
    );
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("citation submodule directory is readable") {
        let entry = entry.expect("citation submodule entry is readable");
        let kind = entry
            .file_type()
            .expect("citation submodule entry has a type");
        let path = entry.path();
        if kind.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn citation_files_fit_line_budget() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/paper");
    let mut files = vec![root.join("citations.rs")];
    let children = root.join("citations");
    if children.exists() {
        rust_files(&children, &mut files);
    }
    let oversized: Vec<_> = files
        .iter()
        .filter_map(|path| {
            let lines = std::fs::read_to_string(path)
                .expect("citation source is readable")
                .lines()
                .count();
            (lines > 1000).then(|| (path.strip_prefix(&root).unwrap(), lines))
        })
        .collect();
    assert!(
        oversized.is_empty(),
        "citation sources must be at most 1000 lines: {oversized:?}"
    );
}
