use crate::{
    base::{events, Res},
    orch,
    usage::review_stats::{self, FirstPassInput, FixInput, ReviewInput, StoreSource},
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| {
        crate::orch::ext::install_steer(crate::service::steer::command);
        crate::orch::ext::install_lint(lint);
        crate::seams::install_repo_ops(Box::new(crate::evolve::repo::LayaRepoOps))
            .expect("compose RepoOps");
        review_stats::install_store_source(Box::new(OrchReviewStoreSource))
            .expect("compose review_stats StoreSource");
    });
}

struct OrchReviewStoreSource;

impl StoreSource for OrchReviewStoreSource {
    fn wish_stores(&self, root: &Path) -> Vec<PathBuf> {
        orch::wish_stores(root)
    }

    fn load_first_pass(&self, store: &Path) -> Res<FirstPassInput> {
        if !store.is_dir() {
            return Ok(FirstPassInput {
                events: vec![],
                units: vec![],
                routing: HashMap::new(),
                self_check_fixes: HashSet::new(),
            });
        }
        let _lock = orch::store::lock_store(store)?;
        let units: Vec<_> = if store.join("units.tsv").exists() {
            orch::read_units(store)?
                .into_iter()
                .map(|u| (u.id, u.state))
                .collect()
        } else {
            vec![]
        };
        let events = events::read_events(store, 0)?;
        let routing = orch::receipts::read_routing(store)?
            .into_iter()
            .map(|r| {
                (
                    r.unit,
                    (
                        r.model_used.unwrap_or(r.model_assigned),
                        r.effort.unwrap_or_default(),
                        r.risk.unwrap_or_default(),
                    ),
                )
            })
            .collect();
        let self_check_fixes = review_stats::self_check_fixes(store, &units, &events);
        Ok(FirstPassInput {
            events,
            units,
            routing,
            self_check_fixes,
        })
    }

    fn load_reviews(&self, store: &Path) -> Res<ReviewInput> {
        if !store.is_dir() {
            return Ok(ReviewInput {
                events: vec![],
                fixes: vec![],
            });
        }
        let _lock = orch::store::lock_store(store)?;
        let events = events::read_events(store, 0)?;
        let mut fixes = Vec::new();
        if events.iter().any(|event| event.kind == "review_recorded")
            && store.join("units.tsv").exists()
        {
            for unit in orch::read_units(store)? {
                let evidence = orch::evidence(store, &unit.id)?;
                let Some(brief) = fs::read_to_string(&unit.brief)
                    .ok()
                    .and_then(|s| orch::parse_brief(&s).ok())
                else {
                    continue;
                };
                fixes.push(FixInput {
                    unit: unit.id,
                    scope: brief.scope,
                    timestamps_ms: evidence
                        .iter()
                        .filter(|e| e.kind == orch::FIXES_KIND)
                        .filter_map(|e| orch::receipts::parse_timestamp(&e.ts))
                        .collect(),
                });
            }
        }
        Ok(ReviewInput { events, fixes })
    }
}

fn lint(args: &[String]) -> Option<i32> {
    if args.iter().any(|arg| arg == "--prose") {
        Some(crate::prose::command(args))
    } else if args.iter().any(|arg| arg == "--code") {
        Some(crate::slop::command(args))
    } else {
        None
    }
}
