//! Asking the graph for the modules of every store shown costs it one sweep, whatever the number
//! of stores (AM-2026-12-02-258 (3)): a write to memory.db used to cost about two connections and
//! a write transaction for each store, and the references of each module a connection per query.
use super::module_refs;
use crate::graph::{ingest::sync_orch, store::take_test_sessions, GraphStore};
use std::path::{Path, PathBuf};

const MAP: &str = "# Map\n\n## m1\nPURPOSE    core things\nPATHS      src/a/\nDEPENDS    none\nCONTRACT   a stays stable\nACCEPT     tests/a.py `pytest tests/a.py`\n\n## m2\nPURPOSE    second\nPATHS      src/b/\nDEPENDS    m1\nCONTRACT   b\nACCEPT     tests/b.py `pytest tests/b.py`\n\nFULL TEST  `pytest`\n";

/// `n` stores whose maps have m1 and m2, m2 depending on m1, and the graph holding their modules.
fn graphed(home: &Path, n: usize) -> Vec<PathBuf> {
    let repo = home.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let graph = GraphStore::open(home).unwrap();
    (0..n)
        .map(|i| {
            let store = home.join("orchestrate/proj").join(format!("w-1762682400000-c{i:05}"));
            std::fs::create_dir_all(&store).unwrap();
            std::fs::write(store.join("modules.md"), MAP).unwrap();
            std::fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na1\tm1\tbuilt\t\t\t\t\n").unwrap();
            sync_orch(&graph, &store, &repo).unwrap();
            store
        })
        .collect()
}

/// The connections opened, and write transactions begun, to ask for the modules of `n` stores
/// right after a memory entry was written, as a live unit writes one at its start and its end.
fn sessions_per_write(n: usize) -> (usize, usize) {
    crate::compose_graph();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let stores = graphed(&home, n);
    let stores: Vec<&Path> = stores.iter().map(PathBuf::as_path).collect();
    module_refs(&home, &stores);
    rusqlite::Connection::open(home.join("memory/memory.db"))
        .unwrap()
        .execute("INSERT INTO entries (project, unit, title, summary, body, symbols, wish, files, project_dir, created) VALUES ('proj', 'u1', 'one', 'summary', 'body', '', 'wish', '[]', '/nowhere', 1000.0)", [])
        .unwrap();
    take_test_sessions();
    let read = module_refs(&home, &stores);
    let sessions = take_test_sessions();
    assert!(read.values().all(|refs| refs.len() == 2), "every store's two modules are read: {read:?}");
    sessions
}

#[test]
fn the_modules_of_eight_stores_cost_the_graph_what_two_do_after_a_memory_db_write() {
    let (few, many) = (sessions_per_write(2), sessions_per_write(8));
    assert_eq!(many, few, "asking for the modules after a memory.db write opened (connections, write transactions) {few:?} beside 2 stores and {many:?} beside 8");
}
