use crate::desktop::{
    memory::{project_counts, visible_memories, MemoryView},
    model::{AppState, MemoryEntry},
    usage::{compare, note_text, role_key, role_name, warning_texts, wish_scope, UsageView},
};
use gpui_kit::{Context, Entity, SharedString, Window};
use std::{fs, path::Path};

const _: fn(Entity<AppState>, &mut Window, &mut Context<MemoryView>) -> MemoryView = MemoryView::new;
const _: fn(Entity<AppState>, &mut Window, &mut Context<UsageView>) -> UsageView = UsageView::new;
const _: fn(&mut MemoryView, i64, &mut Window, &mut Context<MemoryView>) = MemoryView::reveal;
const _: fn(&[MemoryEntry]) -> Vec<(SharedString, usize)> = project_counts;
const _: fn(&[MemoryEntry], Option<&str>, &[String]) -> Vec<usize> = visible_memories;
const _: () = {
    let _ = (note_text, role_key, role_name, warning_texts);
    let _: Option<wish_scope::WishUsage> = None;
    let _ = (wish_scope::unique, wish_scope::aggregate, wish_scope::wishes, wish_scope::search);
    let _ = compare::compare;
};

#[test]
fn split_panels_keep_each_source_file_within_the_line_budget() {
    fn check(path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                check(&entry.unwrap().path());
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let lines = fs::read_to_string(path).unwrap().lines().count();
            assert!(lines <= 800, "split panel source must be at most 800 lines: {} has {lines}", path.display());
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop");
    for path in ["usage.rs", "usage", "memory.rs", "memory"] {
        check(&root.join(path));
    }
}
