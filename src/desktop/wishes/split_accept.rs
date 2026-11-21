use crate::desktop::{control, detail, wishes};
use crate::desktop::model::{AppState, Check, Run, RunStatus, UnitState};
use gpui_kit::{App, Context, Entity, SharedString, Window};
use std::{fs, path::Path};
#[allow(unused_imports)]
use wishes::read_state::{
    action_label, attention_key, change_mark, is_archived, is_unread, read_actions, unread_count,
    visible, ReadAction,
};

const MAX_LINES: usize = 800;

fn check_file(path: &Path, root: &Path, oversized: &mut Vec<String>) {
    let lines = fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
        .lines()
        .count();
    if lines > MAX_LINES {
        let relative = path.strip_prefix(root).expect("source under the desktop root");
        oversized.push(format!("{}: {lines}", relative.display()));
    }
}

fn check_directory(path: &Path, root: &Path, oversized: &mut Vec<String>) {
    for entry in fs::read_dir(path)
        .unwrap_or_else(|error| panic!("read directory {}: {error}", path.display()))
    {
        let entry = entry.expect("read split directory entry");
        let path = entry.path();
        if entry.file_type().expect("read split source file type").is_dir() {
            check_directory(&path, root, oversized);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            check_file(&path, root, oversized);
        }
    }
}

#[test]
fn wishes_detail_and_control_files_are_at_most_800_lines() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop");
    let mut oversized = Vec::new();
    for view in ["wishes", "detail", "control"] {
        check_file(&root.join(format!("{view}.rs")), &root, &mut oversized);
        check_directory(&root.join(view), &root, &mut oversized);
    }
    oversized.sort();
    assert!(
        oversized.is_empty(),
        "Wishes, Detail and Control source files must each be at most {MAX_LINES} lines: {}",
        oversized.join(", ")
    );
}

const _: fn(Entity<AppState>, &mut Window, &mut Context<wishes::WishesView>) -> wishes::WishesView =
    wishes::WishesView::new;
const _: fn(Entity<AppState>, &mut Window, &mut Context<detail::Detail>) -> detail::Detail =
    detail::Detail::new;
const _: fn(
    Entity<AppState>,
    SharedString,
    &mut Window,
    &mut Context<detail::sessions::SessionPage>,
) -> detail::sessions::SessionPage = detail::sessions::SessionPage::new;
const _: fn(Entity<AppState>, &mut Window, &mut Context<control::Control>) -> control::Control =
    control::Control::new;
const _: fn(&Entity<AppState>, &mut Window, &mut App) = control::open_control_dialog;
const _: fn(&Entity<AppState>, &mut Window, &mut App) = control::open_interjection_dialog;

const _: fn(&[Run], &[String]) -> [usize; 4] = wishes::filter_counts;
const _: fn(&[Run], wishes::Filter, &[String], u8) -> Vec<usize> = wishes::visible_runs;
const _: [RunStatus; 6] = wishes::GROUP_ORDER;
const _: fn(&[Run], &[usize]) -> Vec<wishes::RunGroup> = wishes::group_runs;
const _: fn(&[wishes::RunGroup]) -> Vec<wishes::LedgerRow> = wishes::ledger_rows;
const _: fn(&[wishes::LedgerRow], Option<usize>, isize) -> Option<usize> = wishes::step_cards;
const _: fn(wishes::LedgerRow) = |row| match row {
    wishes::LedgerRow::Divider { status, count } => {
        let _: (RunStatus, usize) = (status, count);
    }
    wishes::LedgerRow::Card(index) => {
        let _: usize = index;
    }
};
const _: fn(&SharedString, crate::desktop::i18n::Lang) -> SharedString = wishes::started_label;
const _: fn(usize, usize) -> String = wishes::progress_label;
const _: fn(Option<f64>) -> String = wishes::cost_label;
const _: fn(RunStatus) -> bool = wishes::can_resume;
const _: fn(&[Check]) -> Option<&Check> = wishes::wish_blocker;
const _: fn(RunStatus, bool) -> UnitState = wishes::glyph_state;
const _: fn(&str) -> Option<&str> = control::sendable;
const _: fn(&SharedString, &App) -> SharedString = control::source_label;
const _: fn(crate::desktop::i18n::Lang, &SharedString) -> SharedString = control::source_name;
const _: fn(&str, &str, Option<&str>) -> String = control::addressed_draft;
const _: fn() -> SharedString = control::now_clock;
