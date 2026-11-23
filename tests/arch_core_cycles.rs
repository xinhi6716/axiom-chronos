use std::path::{Path, PathBuf};
use syn::visit::{self, Visit};

use axiom::modes::readonly::{ReadOnly, ToolRequest};
use serde_json::json;

fn source(relative: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(relative))
        .unwrap_or_else(|error| panic!("cannot read {relative}: {error}"))
}

struct ModuleNames<'a> {
    parent: Option<&'a str>,
    name: &'a str,
    found: bool,
}

impl ModuleNames<'_> {
    fn check(&mut self, parent: Option<&syn::Ident>, ident: &syn::Ident) {
        self.found |= ident == self.name
            && self.parent.is_none_or(|name| parent.is_some_and(|ident| ident == name));
    }

    fn check_use(&mut self, parent: Option<&syn::Ident>, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => {
                self.check(parent, &path.ident);
                self.check_use(Some(&path.ident), &path.tree);
            }
            syn::UseTree::Name(name) => self.check(parent, &name.ident),
            syn::UseTree::Rename(rename) => self.check(parent, &rename.ident),
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    self.check_use(parent, item);
                }
            }
            syn::UseTree::Glob(_) => {}
        }
    }
}

impl<'ast> Visit<'ast> for ModuleNames<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let mut parent = None;
        for part in &path.segments {
            self.check(parent, &part.ident);
            parent = Some(&part.ident);
        }
        visit::visit_path(self, path);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.check_use(None, &item.tree);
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

fn refers_to(relative: &str, parent: Option<&str>, name: &str) -> bool {
    let parsed = syn::parse_file(&source(relative)).expect("module source parses as Rust");
    let mut scan = ModuleNames { parent, name, found: false };
    scan.visit_file(&parsed);
    scan.found
}

fn no_module(relative: &str, name: &str, message: &str) {
    assert!(!refers_to(relative, None, name), "{message}");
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
fn cleanup_and_lease_acquisition_share_a_lock() {
    use axiom::storage::{retention, Class, Ledger, Owner};
    use std::{fs, sync::mpsc, thread, time::Duration};

    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let path = root.join("scratch");
    let child = path.join("active");
    fs::create_dir_all(&child).unwrap();
    let ledger = Ledger::open(root).unwrap();
    let owner = Owner { project: "test".into(), wish: None };
    ledger.register(&path, Class::Scratch, &owner, json!({})).unwrap();
    let lease = ledger.lease(&child).unwrap();

    let lock = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(root.join("storage/paths.lock")).unwrap();
    lock.lock().unwrap();
    let (remove_started, starting_remove) = mpsc::channel();
    let (removed, removal) = mpsc::channel();
    let (lease_started, starting_lease) = mpsc::channel();
    let (leased, leasing) = mpsc::channel();
    thread::scope(|scope| {
        let path = &path;
        let child = &child;
        scope.spawn(move || {
            remove_started.send(()).unwrap();
            let result = retention::remove_entry(root, path, "test", 42).outcome;
            removed.send(result).unwrap();
        });
        scope.spawn(move || {
            let ledger = Ledger::open(root).unwrap();
            lease_started.send(()).unwrap();
            let new_lease = ledger.lease(child);
            leased.send(new_lease).unwrap();
        });
        starting_remove.recv().unwrap();
        starting_lease.recv().unwrap();
        let removal_while_locked = removal.recv_timeout(Duration::from_millis(400));
        let lease_while_locked = leasing.try_recv();
        drop(lock);
        assert!(
            matches!(removal_while_locked, Err(mpsc::RecvTimeoutError::Timeout))
                && matches!(lease_while_locked, Err(mpsc::TryRecvError::Empty)),
            "cleanup and acquisition must both wait for the shared path lock"
        );
        assert_eq!(removal.recv().unwrap(), "skipped: in use");
        assert!(leasing.recv().unwrap().is_ok());
    });
    assert!(path.is_dir());
    drop(lease);
    assert_eq!(retention::remove_entry(root, &path, "test", 43).outcome, "done");
    assert!(!path.exists());
}

fn recover_interrupted_deletion(recreate: bool) {
    use axiom::storage::{retention, Class, EntryState, Ledger, Owner};
    use std::{fs, sync::atomic::AtomicBool};

    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let path = root.join("scratch");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("old"), b"old payload").unwrap();
    let ledger = Ledger::open(root).unwrap();
    let owner = Owner { project: "test".into(), wish: None };
    ledger.register(&path, Class::Scratch, &owner, json!({})).unwrap();
    let db = rusqlite::Connection::open(root.join("storage/ledger.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_delete BEFORE UPDATE OF state ON ledger_entries
         WHEN new.state='deleted' BEGIN SELECT RAISE(ABORT, 'interrupted deletion'); END;"
    ).unwrap();
    let initial = retention::remove_entry(root, &path, "test", 42);
    assert!(initial.outcome.contains("interrupted deletion"));
    db.execute_batch("DROP TRIGGER fail_delete").unwrap();
    if recreate {
        fs::create_dir(&path).unwrap();
        fs::write(path.join("replacement"), b"replacement").unwrap();
        ledger.register(&path, Class::Scratch, &owner, json!({})).unwrap();
    }

    let execute = || retention::execute(
        root, &retention::Plan::default(), 43, &AtomicBool::new(false),
    ).unwrap();
    let resumed = execute();
    assert_eq!(resumed.records.iter().map(|rec| rec.outcome.as_str()).collect::<Vec<_>>(),
        ["done"], "an interrupted deletion must be recovered from its journal");
    assert!(execute().records.is_empty(), "successful recovery must retire the claim");
    let audits = fs::read_to_string(retention::audit_log(root)).unwrap();
    assert_eq!(audits.lines().count(), 2, "audit the failed attempt and one successful recovery");
    let expected = if recreate { EntryState::Present } else { EntryState::Deleted };
    assert_eq!(ledger.get(&path).unwrap().unwrap().state, expected);
    assert!(ledger.lease(&path).is_ok(), "recovery must release the path claim");
    if recreate {
        assert_eq!(fs::read(path.join("replacement")).unwrap(), b"replacement");
    } else {
        assert!(!path.exists());
    }
}

#[test]
fn retention_recovers_interrupted_deletion() {
    recover_interrupted_deletion(false);
}

#[test]
fn retention_recovery_preserves_registered_replacement() {
    recover_interrupted_deletion(true);
}

fn check_cli_storage_roots(split: bool) {
    use axiom::storage::{Class, Ledger, Owner};
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("config");
    let data = temp.path().join(if split { "data" } else { "config/." });
    let roots = if split { vec![&home, &data] } else { vec![&home] };
    let owner = Owner { project: "test".into(), wish: None };
    for root in &roots {
        let path = root.join("scratch-test");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("data"), b"12345").unwrap();
        let ledger = Ledger::open(root).unwrap();
        ledger.register(&path, Class::Scratch, &owner, json!({})).unwrap();
        ledger.touch(&path, 0).unwrap();
    }
    let run = |args: &[&str]| -> serde_json::Value {
        let output = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"))
            .env("AXIOM_HOME", &home)
            .env_remove("AXIOM_DATA_HOME")
            .env("CLAUDE_PLUGIN_DATA", &data)
            .args(args)
            .output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let usage = run(&["storage", "--json", "--measure"]);
    let preview = run(&["storage", "clean", "--json"]);
    assert!(roots.iter().all(|root| root.join("scratch-test").exists()));
    let result = run(&["storage", "clean", "--pressure", "--yes", "--json"]);
    assert_eq!(
        (usage["by_class"]["scratch"]["bytes"].as_u64().unwrap(),
            preview["plan"]["items"].as_array().unwrap().len(),
            result["outcome"]["records"].as_array().unwrap().len(),
            roots.iter().filter(|root| root.join("scratch-test").exists()).count()),
        (5 * roots.len() as u64, roots.len(), roots.len(), 0),
        "listing, routine preview and confirmed pressure cleanup must cover each distinct ledger once"
    );
}

#[test]
fn storage_cli_covers_split_roots() {
    check_cli_storage_roots(true);
}

#[test]
fn storage_cli_counts_same_root_once() {
    check_cli_storage_roots(false);
}

#[test]
fn hook_line_limit_comes_from_base() {
    no_module(
        "src/usage/scan.rs",
        "hook",
        "usage scanner must not name hook",
    );
    assert!(
        refers_to("src/usage/scan.rs", Some("base"), "MAX_READ_LINES"),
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
        refers_to("src/usage/laya.rs", Some("base"), "laya_dir"),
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
    let desktop = source("src/desktop/ux/real/wiring/live.rs");
    assert!(
        desktop.contains("service::diagnostics"),
        "desktop doctor must use service::diagnostics directly"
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
            (lines >= 800).then(|| (path.strip_prefix(&root).unwrap(), lines))
        })
        .collect();
    assert!(
        oversized.is_empty(),
        "citation sources must be below 800 lines: {oversized:?}"
    );
}
