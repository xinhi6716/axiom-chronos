use super::adapter::{ResearchAdapter, ResearchFeeds, ResearchSeams};
use crate::research_workspace::index::{
    ArtifactStatus, Filter, Index, IndexEvent, Indexer, Op, Query, QueryPage, RefreshReport,
    RowRef, Sort,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn check_sizes(path: &Path, oversized: &mut Vec<(PathBuf, usize)>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            check_sizes(&entry.unwrap().path(), oversized);
        }
    } else if path.extension().is_some_and(|extension| extension == "rs") {
        let lines = fs::read_to_string(path).unwrap().lines().count();
        if lines > 800 {
            oversized.push((path.to_owned(), lines));
        }
    }
}

#[test]
fn research_split_files_stay_within_800_lines() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut oversized = Vec::new();
    for path in [
        "desktop/research/adapter.rs",
        "desktop/research/adapter",
        "research_workspace/index.rs",
        "research_workspace/index",
        "research_workspace/rram.rs",
        "research_workspace/rram",
    ] {
        check_sizes(&src.join(path), &mut oversized);
    }
    assert!(
        oversized.is_empty(),
        "research split files must be at most 800 lines: {oversized:?}"
    );
}

const _: fn(&ResearchAdapter, &mut gpui_kit::App) -> ResearchFeeds = ResearchAdapter::feeds;
const _: fn(
    ResearchSeams,
    Option<std::sync::Arc<dyn crate::desktop::ux::seams::Interjections>>,
) -> ResearchAdapter = ResearchAdapter::new;
const _: fn(&Index, &Query) -> crate::base::Res<QueryPage> = Index::query;
const _: fn(&Index) -> crate::base::Res<(Index, RefreshReport)> = Index::refresh;
const _: fn(&Index, &str) -> ArtifactStatus = Index::status;
const _: fn(&Indexer) -> Option<std::sync::Arc<Index>> = Indexer::latest;
const _: Option<(Filter, Sort, Op, RowRef<'static>, IndexEvent)> = None;
