use super::{keys, Direction, GraphStore, Node, NodeRef};
use rusqlite::Connection;
use crate::base::{
    listing::{database, Shown},
    Failure, Res,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

pub const MAX_NEIGHBOURS: usize = 24;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Neighbour {
    pub key: String,
    pub kind: String,
    pub label: String,
    pub edge: String,
    pub outgoing: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GraphRef {
    pub key: String,
    pub kind: String,
    pub source: Option<String>,
    pub status: String,
    pub revision: i64,
    pub neighbours: Vec<Neighbour>,
    pub omitted: usize,
}

static READS: AtomicUsize = AtomicUsize::new(0);

#[doc(hidden)]
pub fn reads() -> usize {
    READS.load(Ordering::Relaxed)
}

fn read<T>(f: impl FnOnce() -> Res<T>) -> Res<T> {
    READS.fetch_add(1, Ordering::Relaxed);
    f()
}

fn empty_ref(key: String, kind: &str, status: &str, revision: i64) -> GraphRef {
    GraphRef {
        key,
        kind: kind.into(),
        source: None,
        status: status.into(),
        revision,
        neighbours: Vec::new(),
        omitted: 0,
    }
}

fn refs_for_node(store: &GraphStore, node: Node) -> Res<GraphRef> {
    let edges = read(|| store.edges(node.id, Direction::Both, MAX_NEIGHBOURS))?;
    let total: usize = read(|| {
        store.read(|db| {
            db.query_row(
                "SELECT count(*) FROM g_edges WHERE src=?1 OR dst=?1",
                [node.id],
                |r| r.get(0),
            )
            .map_err(|e| Failure::new("io", e.to_string()))
        })
    })?;
    let mut neighbours = Vec::with_capacity(edges.len());
    for edge in edges {
        let outgoing = edge.src.scope == node.scope && edge.src.key == node.key;
        let other = if outgoing { &edge.dst } else { &edge.src };
        let target = read(|| store.node(other))?
            .ok_or_else(|| Failure::new("io", "missing edge endpoint"))?;
        neighbours.push(Neighbour {
            key: target.key,
            kind: target.kind,
            label: target.label,
            edge: edge.kind,
            outgoing,
        });
    }
    let revision = read(|| store.revision())?;
    Ok(GraphRef {
        key: node.key,
        kind: node.kind,
        source: node.source.map(|s| s.locator),
        status: node.state,
        revision,
        omitted: total.saturating_sub(neighbours.len()),
        neighbours,
    })
}

fn existing(home: &Path) -> Res<Option<GraphStore>> {
    let Some(store) = GraphStore::open_existing(home)? else {
        return Ok(None);
    };
    if read(|| store.ready())? {
        Ok(Some(store))
    } else {
        Ok(None)
    }
}

pub fn memory_refs(home: &Path, entry_ids: &[i64]) -> BTreeMap<i64, GraphRef> {
    let store = match existing(home) {
        Ok(Some(store)) => store,
        Ok(None) => return BTreeMap::new(),
        Err(_) => {
            return entry_ids
                .iter()
                .map(|&id| (id, empty_ref(keys::entry(id), "entry", "error", 0)))
                .collect()
        }
    };
    entry_ids.iter().map(|&id| {
        let key = keys::entry(id);
        let result = (|| -> Res<GraphRef> {
            let mut node = read(|| store.node_by_entry(id))?;
            if node.is_none() {
                let refs: Vec<NodeRef> = read(|| store.read(|db| {
                    let mut q = db.prepare("SELECT scope,key FROM g_nodes WHERE key=?1 AND kind='entry' AND state='tombstone' ORDER BY id").map_err(|e| Failure::new("io", e.to_string()))?;
                    let rows = q.query_map([&key], |r| Ok(NodeRef { scope: r.get(0)?, key: r.get(1)? })).map_err(|e| Failure::new("io", e.to_string()))?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(|e| Failure::new("io", e.to_string()))
                }))?;
                if let Some(reference) = refs.first() { node = read(|| store.node(reference))?; }
            }
            match node {
                Some(node) => refs_for_node(&store, node),
                None => Ok(empty_ref(key.clone(), "entry", "missing", read(|| store.revision())?)),
            }
        })();
        (id, result.unwrap_or_else(|_| empty_ref(key, "entry", "error", 0)))
    }).collect()
}

/// The module references read for each store, kept while memory.db shows no write since the graph
/// was last asked, and while its revision stays; any write to the graph moves the revision. So a
/// desktop that asks again for every store when memory.db changes reads the graph again only
/// when it changed (AM-2026-12-02-257 (2)).
struct Kept {
    home: PathBuf,
    /// memory.db as it showed when its revision was last read, and whether it had settled then;
    /// a write that soon after may not show in its stamps.
    db: Option<Shown>,
    settled: bool,
    revision: i64,
    refs: HashMap<PathBuf, BTreeMap<String, GraphRef>>,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

pub fn module_refs(home: &Path, wish_store: &Path) -> BTreeMap<String, GraphRef> {
    modules_refs(home, &[wish_store]).remove(wish_store).unwrap_or_default()
}

/// The module references of each of `stores`, as `module_refs` gives them, asked of the graph
/// in one sweep (AM-2026-12-02-258 (3)): while memory.db shows no write since the last sweep they
/// are given as kept, with no connection at all; otherwise one connection asks the graph's
/// revision, after filing the entries waiting to be filed only when there are any, and when the
/// revision moved each store's references are asked again on that connection, two queries a
/// module, with no write transaction. A write to memory.db therefore costs the graph the same
/// whatever the number of stores shown, rather than connections and write transactions for each.
pub fn modules_refs(home: &Path, stores: &[&Path]) -> HashMap<PathBuf, BTreeMap<String, GraphRef>> {
    let db = || database(&home.join("memory/memory.db"));
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let quiet = kept.as_ref().is_some_and(|kept| kept.home == home && kept.settled && kept.db == db());
    if let Some(kept) = kept.as_ref().filter(|kept| quiet && stores.iter().all(|store| kept.refs.contains_key(*store))) {
        return stores.iter().map(|store| (store.to_path_buf(), kept.refs[*store].clone())).collect();
    }
    let none = || stores.iter().map(|store| (store.to_path_buf(), BTreeMap::new())).collect();
    let Ok(Some(graph)) = GraphStore::open_existing(home) else {
        return none();
    };
    let Ok(Some((c, revision))) = read(|| sweep(&graph)) else {
        return none();
    };
    let shown = db();
    let kept = match kept.as_mut().filter(|kept| kept.home == home) {
        Some(kept) => kept,
        None => kept.insert(Kept { home: home.to_path_buf(), db: None, settled: false, revision, refs: HashMap::new() }),
    };
    if kept.revision != revision {
        kept.refs.clear();
        kept.revision = revision;
    }
    kept.settled = shown.as_ref().is_some_and(Shown::settled);
    kept.db = shown;
    let mut refs = HashMap::new();
    for store in stores {
        let read = match kept.refs.get(*store) {
            Some(read) => read.clone(),
            None => {
                let Some(wish) = store.file_name().and_then(|s| s.to_str()) else {
                    refs.insert(store.to_path_buf(), BTreeMap::new());
                    continue;
                };
                let (read, whole) = store_refs(&c, wish, revision);
                // What could not be read is read again next time.
                if whole {
                    kept.refs.insert(store.to_path_buf(), read.clone());
                }
                read
            }
        };
        refs.insert(store.to_path_buf(), read);
    }
    refs
}

/// One connection to a ready graph, with the entries waiting to be filed filed, and the graph's
/// revision then; `None` while the graph is not ready. Whether any entry waits is asked first, so
/// a sweep with none begins no write transaction.
fn sweep(graph: &GraphStore) -> Res<Option<(Connection, i64)>> {
    let (c, ready) = graph.reader()?;
    if !ready {
        return Ok(None);
    }
    let io = |e: rusqlite::Error| Failure::new("io", e.to_string());
    let waiting: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM g_dirty_entries)", [], |r| r.get(0)).map_err(io)?;
    if waiting {
        graph.process_dirty()?;
    }
    let revision = c.query_row("SELECT revision FROM g_meta WHERE singleton=1", [], |r| r.get(0)).map_err(io)?;
    Ok(Some((c, revision)))
}

/// The references of the modules of the store `wish` at `revision`, read on `c` as
/// `refs_for_node` reads them, and whether each could be read.
fn store_refs(c: &Connection, wish: &str, revision: i64) -> (BTreeMap<String, GraphRef>, bool) {
    let io = |e: rusqlite::Error| Failure::new("io", e.to_string());
    let prefix = format!("module:{wish}/");
    let modules = read(|| {
        let mut q = c
            .prepare_cached("SELECT n.id,n.key,n.kind,s.locator,n.state FROM g_nodes n LEFT JOIN g_sources s ON s.id=n.source WHERE n.kind='module' AND substr(n.key,1,length(?1))=?1 ORDER BY n.scope,n.key")
            .map_err(io)?;
        let rows = q.query_map([&prefix], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, String>(4)?)));
        let modules = rows.map_err(io)?.collect::<Result<Vec<_>, _>>().map_err(io);
        modules
    });
    let Ok(modules) = modules else {
        return (BTreeMap::new(), false);
    };
    let mut whole = true;
    let refs = modules
        .into_iter()
        .map(|(id, key, kind, source, status)| {
            let read = read(|| neighbours(c, id)).map(|(neighbours, total)| GraphRef {
                key: key.clone(),
                kind,
                source,
                status,
                revision,
                omitted: total.saturating_sub(neighbours.len()),
                neighbours,
            });
            whole &= read.is_ok();
            (key.clone(), read.unwrap_or_else(|_| empty_ref(key, "module", "error", 0)))
        })
        .collect();
    (refs, whole)
}

/// The neighbours of node `id` as `GraphStore::edges` orders them, at most `MAX_NEIGHBOURS`,
/// with their labels as `GraphStore::node` gives them, and how many edges it has in all.
fn neighbours(c: &Connection, id: i64) -> Res<(Vec<Neighbour>, usize)> {
    let io = |e: rusqlite::Error| Failure::new("io", e.to_string());
    let mut q = c
        .prepare_cached("SELECT e.kind,e.src=?1,o.key,o.kind,CASE WHEN o.kind='entry' THEN COALESCE(en.title,'') ELSE o.label END FROM g_edges e JOIN g_nodes a ON a.id=e.src JOIN g_nodes b ON b.id=e.dst JOIN g_sources s ON s.id=e.source JOIN g_nodes o ON o.id=CASE WHEN e.src=?1 THEN e.dst ELSE e.src END LEFT JOIN entries en ON en.id=o.entry_id WHERE (e.src=?1 OR e.dst=?1) ORDER BY e.kind,e.weight DESC,CASE WHEN e.src=?1 THEN b.key ELSE a.key END LIMIT ?2")
        .map_err(io)?;
    let rows = q.query_map(rusqlite::params![id, MAX_NEIGHBOURS as i64], |r| {
        Ok(Neighbour { edge: r.get(0)?, outgoing: r.get(1)?, key: r.get(2)?, kind: r.get(3)?, label: r.get(4)? })
    });
    let neighbours = rows.map_err(io)?.collect::<Result<Vec<_>, _>>().map_err(io)?;
    let total: i64 = c.query_row("SELECT count(*) FROM g_edges WHERE src=?1 OR dst=?1", [id], |r| r.get(0)).map_err(io)?;
    Ok((neighbours, usize::try_from(total).unwrap_or(0)))
}
