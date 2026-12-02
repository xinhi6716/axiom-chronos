use super::{keys, Direction, GraphStore, Node, NodeRef};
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
    let Some(wish) = wish_store.file_name().and_then(|s| s.to_str()) else {
        return BTreeMap::new();
    };
    let db = || database(&home.join("memory/memory.db"));
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let quiet = kept.as_ref().is_some_and(|kept| kept.home == home && kept.settled && kept.db == db());
    if let Some(refs) = kept.as_ref().filter(|_| quiet).and_then(|kept| kept.refs.get(wish_store)) {
        return refs.clone();
    }
    let Ok(Some(store)) = existing(home) else {
        return BTreeMap::new();
    };
    // Entries waiting to be filed move the revision once filed.
    let Ok(revision) = read(|| store.process_dirty().and_then(|_| store.revision())) else {
        return BTreeMap::new();
    };
    let shown = db();
    let kept = match kept.as_mut().filter(|kept| kept.home == home && kept.revision == revision) {
        Some(kept) => kept,
        None => kept.insert(Kept { home: home.to_path_buf(), db: None, settled: false, revision, refs: HashMap::new() }),
    };
    kept.settled = shown.as_ref().is_some_and(Shown::settled);
    kept.db = shown;
    if let Some(refs) = kept.refs.get(wish_store) {
        return refs.clone();
    }
    let (refs, whole) = read_module_refs(&store, wish);
    // What could not be read is read again next time.
    if whole {
        kept.refs.insert(wish_store.to_path_buf(), refs.clone());
    }
    refs
}

/// The references of the modules of the store `wish`, and whether each could be read.
fn read_module_refs(store: &GraphStore, wish: &str) -> (BTreeMap<String, GraphRef>, bool) {
    let prefix = format!("module:{wish}/");
    let references: Vec<NodeRef> = match read(|| {
        store.read(|db| {
        let mut q = db.prepare("SELECT scope,key FROM g_nodes WHERE kind='module' AND substr(key,1,length(?1))=?1 ORDER BY scope,key").map_err(|e| Failure::new("io", e.to_string()))?;
        let rows = q.query_map([&prefix], |r| Ok(NodeRef { scope: r.get(0)?, key: r.get(1)? })).map_err(|e| Failure::new("io", e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| Failure::new("io", e.to_string()))
    })
    }) {
        Ok(refs) => refs,
        Err(_) => return (BTreeMap::new(), false),
    };
    let mut whole = true;
    let refs = references
        .into_iter()
        .map(|reference| {
            let key = reference.key.clone();
            let result = read(|| store.node(&reference))
                .and_then(|n| n.ok_or_else(|| Failure::new("io", "missing module")))
                .and_then(|n| refs_for_node(store, n));
            whole &= result.is_ok();
            (
                key.clone(),
                result.unwrap_or_else(|_| empty_ref(key, "module", "error", 0)),
            )
        })
        .collect();
    (refs, whole)
}
