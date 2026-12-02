//! The modules' graph, which memory.db holds, as the screen shows it (AM-2026-12-02-258 (3)): a
//! write to memory.db asks the graph once, not once per store, and what the graph changed reaches
//! the screen however it was kept.
use super::*;
use crate::graph::{ingest::sync_orch, Batch, EdgeSpec, GraphStore, NodeRef, NodeSpec, SourceSpec};

/// `n` finished wishes of project proj, each with a store whose map has m1 and m2, and the graph
/// holding their modules.
fn graphed(home: &Path, n: usize) {
    let repo = home.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let graph = GraphStore::open(home).unwrap();
    for i in 0..n {
        let wish = format!("w-1762682400000-c{i:05}");
        goal_file(home, &format!("s{i}"), json!({"wish":format!("wish {i}"),"wish_id":wish,"project":"proj","status":"done","cwd":"E:\\codex\\proj"}));
        let store = home.join("orchestrate/proj").join(&wish);
        write(&store.join("modules.md"), MAP);
        write(&store.join("units.tsv"), &format!("{UNITS}a1\tm1\tbuilt\t\t\t\t\n"));
        sync_orch(&graph, &store, &repo).unwrap();
    }
}

/// An engine over `n` graphed wishes, shown and settled.
fn shown(n: usize) -> Rig {
    let mut rig = rig();
    graphed(&rig.engine.home.clone(), n);
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    rig.engine.tick();
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    rig
}

/// A memory entry, as a live unit records one at its start and its end.
fn remember(home: &Path, title: &str) {
    rusqlite::Connection::open(home.join("memory/memory.db"))
        .unwrap()
        .execute(
            "INSERT INTO entries (project, unit, title, summary, body, symbols, wish, files, project_dir, created) VALUES ('proj', 'u1', ?1, 'summary', 'body', '', 'wish', '[]', '/nowhere', 1000.0)",
            [title],
        )
        .unwrap();
}

/// The graph connections opened, and write transactions begun, to show one memory.db write
/// beside `n` stores: at once, and once more after the write settles.
fn sessions_per_write(n: usize) -> (usize, usize) {
    let mut rig = shown(n);
    crate::graph::store::take_test_sessions();
    remember(&rig.engine.home.clone(), "one");
    rig.engine.tick();
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    rig.engine.tick();
    crate::graph::store::take_test_sessions()
}

/// A memory.db write asks the graph once for every store, not once per store: as many
/// connections and write transactions beside 8 stores as beside 2 (AM-2026-12-02-258 (3)).
#[test]
fn a_memory_db_write_costs_the_graph_the_same_beside_eight_stores_as_beside_two() {
    let (few, many) = (sessions_per_write(2), sessions_per_write(8));
    assert_eq!(many, few, "a memory.db write opened (connections, write transactions) {few:?} to the graph beside 2 stores and {many:?} beside 8");
}

/// Ticks until `shown` holds, as memory.db is asked a moment after it changes.
fn tick_until(rig: &mut Rig, shown: impl Fn(&Rig) -> bool) -> bool {
    (0..50).any(|_| {
        rig.engine.tick();
        std::thread::sleep(Duration::from_millis(100));
        shown(rig)
    })
}

/// A write to the graph, and a memory entry's title changed, after the modules' references were
/// read and kept, both reach the screen (review of AM-2026-12-02-257: the kept references had no
/// test of it).
#[test]
fn a_graph_write_and_an_entry_title_changed_after_a_kept_read_reach_the_screen() {
    let mut rig = shown(1);
    let home = rig.engine.home.clone();
    let m1 = "module:w-1762682400000-c00000/m1";
    assert!(rig.engine.mesh_graph_sent.contains_key(m1), "the module is shown: {:?}", rig.engine.mesh_graph_sent.keys());
    let graph = GraphStore::open(&home).unwrap();
    let scope = graph.scope(&home.join("repo"), None).unwrap().id;
    let file = "file:src/a/x.rs";
    let node = NodeSpec { key: file.into(), kind: "file".into(), label: "x.rs".into(), summary: String::new(), attrs: json!({}), entry_id: None, state: "active".into() };
    let owns = EdgeSpec { src: NodeRef { scope, key: m1.into() }, dst: NodeRef { scope, key: file.into() }, kind: "owns".into(), locator: String::new(), weight: 100, state: "active".into(), attrs: json!({}) };
    let source = SourceSpec { kind: "test".into(), locator: "test".into(), sha256: "hash".into(), version: "1".into(), state: "active".into() };
    graph.write(&Batch { scope, source, nodes: vec![node], edges: vec![owns], replace_source: false }).unwrap();
    let owned = |rig: &Rig| rig.engine.mesh_graph_sent.get(m1).is_some_and(|r| r.neighbours.iter().any(|n| n.key == file));
    assert!(tick_until(&mut rig, owned), "a graph write after the references were kept did not reach the screen: {:?}", rig.engine.mesh_graph_sent.get(m1));
    remember(&home, "one");
    let revision = |rig: &Rig| rig.engine.mesh_graph_sent.get(m1).map(|r| r.revision);
    let filed = revision(&rig);
    assert!(tick_until(&mut rig, |rig| revision(rig) != filed), "a memory entry filed in the graph did not move the revision shown");
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    let before = revision(&rig);
    rusqlite::Connection::open(home.join("memory/memory.db")).unwrap().execute("UPDATE entries SET title='renamed' WHERE title='one'", []).unwrap();
    assert!(tick_until(&mut rig, |rig| revision(rig) != before), "an entry's title changed after the references were kept did not reach the screen");
}
