//! Reads what the wish launch shows from a wish's store: the module map's KIND and SHARED_OWNER,
//! and the workers holding claims. A file that cannot be read gives `None`, never an empty or
//! zero answer.
use crate::desktop::ux::seams::launch::{LaunchFacts, ModuleFacts};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The parsed map of each store, kept while modules.md keeps its size and modification time.
#[derive(Default)]
pub(super) struct MapCache(HashMap<PathBuf, (u64, Option<SystemTime>, Option<Vec<ModuleFacts>>)>);

impl MapCache {
    /// The map's modules, and whether modules.md could be read; a map that could not be read is
    /// not kept, so the next call reads it again.
    fn modules(&mut self, store: &Path) -> (Option<Vec<ModuleFacts>>, bool) {
        let path = store.join("modules.md");
        let meta = match std::fs::metadata(&path) {
            Ok(meta) => meta,
            Err(e) => return (None, e.kind() == std::io::ErrorKind::NotFound),
        };
        let stamp = (meta.len(), meta.modified().ok());
        if let Some((len, modified, modules)) = self.0.get(&path) {
            if (*len, *modified) == stamp {
                return (modules.clone(), true);
            }
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            return (None, false);
        };
        let modules = crate::seams::store_reads().ok()
            .and_then(|reads| (reads.map)(&text).ok())
            .filter(|modules| !modules.is_empty())
            .map(|modules| modules.into_iter().map(|m| ModuleFacts {
                id: m.id.into(),
                kind: m.kind.map(Into::into),
                owner: m.shared_owner.map(Into::into),
            }).collect());
        self.0.insert(path, (stamp.0, stamp.1, modules.clone()));
        (modules, true)
    }

    pub(super) fn retain(&mut self, stores: &HashSet<PathBuf>) {
        self.0.retain(|path, _| path.parent().is_some_and(|store| stores.contains(store)));
    }

    /// The store's launch facts, and whether its files could be read: facts left unknown by a
    /// failed read are to be read again rather than kept.
    pub(super) fn facts(&mut self, store: &Path) -> (LaunchFacts, bool) {
        let (modules, map_read) = self.modules(store);
        let (workers, claims_read) = workers(store);
        (LaunchFacts { modules, workers }, map_read && claims_read)
    }
}

/// Distinct workers among the claims: by process id where the claim records one, else by attempt;
/// and whether claims.tsv could be read.
fn workers(store: &Path) -> (Option<usize>, bool) {
    let Ok(reads) = crate::seams::store_reads() else { return (None, true) };
    let claims = match (reads.claims)(store) {
        Ok(claims) => claims,
        Err(e) => return (None, e.kind != "io"),
    };
    let ids: HashSet<String> = claims.into_iter()
        .map(|c| if c.pid.is_empty() { format!("attempt:{}", c.attempt) } else { format!("pid:{}", c.pid) })
        .collect();
    (Some(ids.len()), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "## core
PURPOSE the core
KIND library
PATHS src/core/
DEPENDS none
CONTRACT c
ACCEPT test, `cargo test`

## ui
PURPOSE the ui
PATHS src/ui/
DEPENDS core
SHARED_OWNER core
CONTRACT c
ACCEPT test, `cargo test`
";

    #[test]
    fn kind_owner_and_workers_come_from_the_map_and_the_claims() {
        crate::compose_graph();
        let store = tempfile::tempdir().unwrap();
        let map = (crate::seams::store_reads().unwrap().map)(MAP).expect("a valid map for the test");
        assert_eq!(map.len(), 2);
        std::fs::write(store.path().join("modules.md"), MAP).unwrap();
        std::fs::write(store.path().join("claims.tsv"),
            "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\nu1\ta1\tsrc\t1\tcore\tw\t41\t\nu2\ta2\tsrc\t1\tcore\tw\t41\t\nu3\ta3\tsrc\t1\tui\tw\t42\t\n").unwrap();
        let (facts, _) = MapCache::default().facts(store.path());
        let core = facts.module("core").unwrap();
        assert_eq!(core.kind.as_deref(), Some("library"));
        assert_eq!(core.owner, None, "no SHARED_OWNER, so none is shown as set");
        let ui = facts.module("ui").unwrap();
        assert_eq!(ui.kind, None);
        assert_eq!(ui.owner.as_deref(), Some("core"));
        assert_eq!(facts.workers, Some(2), "two worker processes hold three claims");
    }

    #[test]
    fn an_unreadable_map_or_claims_file_is_unknown_not_empty() {
        crate::compose_graph();
        let store = tempfile::tempdir().unwrap();
        std::fs::write(store.path().join("modules.md"), "not a map").unwrap();
        std::fs::create_dir(store.path().join("claims.tsv")).unwrap();
        let (facts, _) = MapCache::default().facts(store.path());
        assert_eq!(facts.modules, None);
        assert_eq!(facts.workers, None, "an unreadable claims file is not zero workers");
        let fresh = tempfile::tempdir().unwrap();
        assert_eq!(MapCache::default().facts(fresh.path()).0.workers, Some(0), "no claims file: nobody holds a claim");
    }
}
