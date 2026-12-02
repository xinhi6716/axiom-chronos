//! The modules' graph, which memory.db holds, as the screen shows it (AM-2026-12-02-258 (3)): the
//! graph is asked once for every store, and what it changed reaches the screen however the
//! references were kept. What one sweep costs the graph is tested with the graph.
use super::*;

const WISH: &str = "w-1762682400000-c00000";

/// One finished wish of project proj whose store's map has m1 and m2, m2 depending on m1, and the
/// graph holding the two modules and that edge. The graph is written as the orchestrator's sync
/// writes it, in memory.db itself.
fn graphed(home: &Path) -> rusqlite::Connection {
    goal_file(home, "s0", json!({"wish":"wish","wish_id":WISH,"project":"proj","status":"done","cwd":"E:\\codex\\proj"}));
    let store = home.join("orchestrate/proj").join(WISH);
    write(&store.join("modules.md"), MAP);
    write(&store.join("units.tsv"), &format!("{UNITS}a1\tm1\tbuilt\t\t\t\t\n"));
    memory_entries(home);
    let db = rusqlite::Connection::open(home.join("memory/memory.db")).unwrap();
    db.execute_batch(&format!(
        "INSERT INTO g_scopes(project_key, root, worktree) VALUES ('proj', '/repo', '');
         INSERT INTO g_sources(scope, kind, locator, sha256, version, state, observed_at) VALUES (1, 'orch', 'orch:{WISH}|modules.md', 'h', '1', 'active', 0);
         INSERT INTO g_nodes(scope, key, kind, label, summary, attrs, source, state, revision) VALUES (1, 'module:{WISH}/m1', 'module', 'm1', '', '{{}}', 1, 'active', 1);
         INSERT INTO g_nodes(scope, key, kind, label, summary, attrs, source, state, revision) VALUES (1, 'module:{WISH}/m2', 'module', 'm2', '', '{{}}', 1, 'active', 1);
         INSERT INTO g_edges(src, dst, kind, source, locator, weight, state, attrs) SELECT b.id, a.id, 'depends_on', 1, '', 100, 'active', '{{}}' FROM g_nodes a, g_nodes b WHERE a.key='module:{WISH}/m1' AND b.key='module:{WISH}/m2';
         UPDATE g_meta SET revision = revision + 1;"
    ))
    .unwrap();
    db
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
    let mut rig = rig();
    let db = graphed(&rig.engine.home.clone());
    let no_codex = Err(Failure::new("not_installed", "no codex in tests"));
    *rig.engine.codex.resolve_override.lock().unwrap() = Some(no_codex);
    rig.engine.memory_busy = true;
    let m1 = format!("module:{WISH}/m1");
    let shown = |rig: &Rig| rig.engine.mesh_graph_sent.get(&m1).cloned();
    assert!(tick_until(&mut rig, |rig| shown(rig).is_some()), "the module is shown: {:?}", rig.engine.mesh_graph_sent.keys());
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    // A write to the graph: m1 comes to own a file.
    db.execute_batch(&format!(
        "INSERT INTO g_nodes(scope, key, kind, label, summary, attrs, source, state, revision) VALUES (1, 'file:src/a/x.rs', 'file', 'x.rs', '', '{{}}', 1, 'active', (SELECT revision + 1 FROM g_meta));
         INSERT INTO g_edges(src, dst, kind, source, locator, weight, state, attrs) SELECT a.id, b.id, 'owns', 1, '', 100, 'active', '{{}}' FROM g_nodes a, g_nodes b WHERE a.key='module:{WISH}/m1' AND b.key='file:src/a/x.rs';
         UPDATE g_meta SET revision = revision + 1;"
    ))
    .unwrap();
    let owned = |rig: &Rig| shown(rig).is_some_and(|r| r.neighbours.iter().any(|n| n.key == "file:src/a/x.rs"));
    assert!(tick_until(&mut rig, owned), "a graph write after the references were kept did not reach the screen: {:?}", shown(&rig));
    std::thread::sleep(settle() + Duration::from_millis(500));
    rig.engine.tick();
    let before = shown(&rig).map(|r| r.revision);
    db.execute("UPDATE entries SET title='renamed' WHERE title='one'", []).unwrap();
    assert!(tick_until(&mut rig, |rig| shown(rig).map(|r| r.revision) != before), "an entry's title changed after the references were kept did not reach the screen");
}
