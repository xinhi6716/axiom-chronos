use super::*;
use std::prelude::v1::test;
use crate::desktop::{palette, demo, model::{MenuAction, MenuTarget}, ux::Page};

#[test]
fn legacy_context_menu_is_palettes() {
    assert_eq!(gpui_kit::Action::name(&LegacyContextMenu), "chronos::ContextMenu");
    assert_eq!(std::any::TypeId::of::<LegacyContextMenu>(), std::any::TypeId::of::<palette::ContextMenu>());
}

#[test]
fn context_menu_action() {
    assert_eq!(gpui_kit::Action::name(&ContextMenu), "chronos_keys::ContextMenu");
    let _binding = gpui_kit::KeyBinding::new("shift-f10", ContextMenu, Some("!Input"));
}

#[test]
fn context_menu_action_is_not_palettes() {
    let facade_name = gpui_kit::Action::name(&ContextMenu);
    let palette_name = gpui_kit::Action::name(&palette::ContextMenu);
    assert_eq!(palette_name, "chronos::ContextMenu");
    // The overlays task must switch the palette to the facade action.
    assert_ne!(facade_name, palette_name);
}

#[test]
fn shortcut_table_matches_owner() {
    const fn primary(win: &'static str, mac: &'static str) -> &'static str {
        if cfg!(target_os = "macos") { mac } else { win }
    }

    let expected: &[(Area, &[&str], &str, Option<Global>)] = &[
        (Area::Anywhere, &[primary("ctrl-k", "cmd-k")], "Search and run commands", Some(Global::Palette)),
        (Area::Anywhere, &[primary("ctrl-n", "cmd-n")], "Make a new wish", Some(Global::NewWish)),
        (Area::Anywhere, &["?"], "Show keyboard shortcuts", Some(Global::Shortcuts)),
        (Area::Anywhere, &[primary("ctrl-z", "cmd-z")], "Undo the last change", Some(Global::Undo)),
        (Area::Anywhere, &[primary("ctrl-shift-f", "cmd-shift-f")], "Toggle focus mode", Some(Global::ToggleFocus)),
        (Area::Anywhere, &[primary("ctrl-shift-m", "cmd-shift-m")], "Toggle mini window", Some(Global::ToggleMini)),
        (Area::Anywhere, &[primary("ctrl-shift-d", "cmd-shift-d")], "Switch between comfortable and dense spacing", Some(Global::ToggleDensity)),
        (Area::Anywhere, &["shift-f10", "menu"], "Open the context menu", Some(Global::ContextMenu)),
        (Area::Anywhere, &["tab", "shift-tab"], "Move between controls", None),
        (Area::Palette, &["up", "down"], "Move through the results", None),
        (Area::Palette, &["pageup", "pagedown"], "Move a page at a time", None),
        (Area::Palette, &["enter"], "Go to the selected result", None),
        (Area::Palette, &["escape"], "Close", None),
        (Area::NewWish, &[primary("ctrl-enter", "cmd-enter")], "Start the wish", None),
        (Area::NewWish, &["enter"], "New line", None),
        (Area::NewWish, &["@"], "Point at a file or folder in the project", None),
        (Area::NewWish, &["escape"], "Close the dialog (asks before losing text)", None),
        (Area::Files, &["up", "down"], "Choose in the file list", None),
        (Area::Files, &["enter", "tab"], "Insert the chosen path", None),
        (Area::Files, &["escape"], "Close the file list", None),
        (Area::Message, &["enter"], "Send", None),
        (Area::Message, &["shift-enter"], "New line", None),
        (Area::Lists, &[primary("ctrl-f", "cmd-f")], "Search the list", None),
        (Area::Lists, &["down"], "From the search box, move into the list", None),
        (Area::Lists, &["home", "end"], "First or last row", None),
        (Area::Lists, &["pageup", "pagedown"], "Move a page at a time", None),
        (Area::Lists, &["delete"], "Delete the selected memory (asks first)", None),
        (Area::Checklist, &["up", "down"], "Move through the checklist", None),
        (Area::Checklist, &["left", "right"], "Fold or unfold", None),
        (Area::Checklist, &["enter", "space"], "Select it everywhere", None),
        (Area::Checklist, &["home", "end"], "First or last item", None),
        (Area::Checklist, &["pageup", "pagedown"], "Move a page at a time", None),
        (Area::Checklist, &["escape"], "Clear the selection", None),
        (Area::Graph, &["up", "down", "left", "right"], "Move between nodes", None),
        (Area::Graph, &["enter"], "Select the node", None),
        (Area::Graph, &["escape"], "Clear the selection", None),
        (Area::Graph, &["f"], "Fit the graph", None),
        (Area::Graph, &[primary("ctrl-=", "cmd-="), primary("ctrl-+", "cmd-+")], "Zoom in", None),
        (Area::Graph, &[primary("ctrl--", "cmd--")], "Zoom out", None),
        (Area::Graph, &[primary("ctrl-0", "cmd-0")], "Reset zoom", None),
        (Area::Columns, &["alt-left", "alt-right"], "Resize the checklist column", None),
        (Area::Columns, &["alt-shift-left", "alt-shift-right"], "Resize the details column", None),
        (Area::Columns, &["alt-0"], "Default column widths", None),
        (Area::Menu, &["up", "down"], "Move through the menu", None),
        (Area::Menu, &["enter"], "Choose the entry", None),
        (Area::Menu, &["escape"], "Close the menu", None),
        (Area::Mini, &[primary("ctrl-shift-m", "cmd-shift-m")], "Back to the full app", None),
        (Area::Log, &["up", "down"], "Scroll a line", None),
        (Area::Log, &["pageup", "pagedown"], "Scroll a page", None),
        (Area::Log, &["home"], "Go to the oldest line", None),
        (Area::Log, &["end"], "Follow new lines", None),
        (Area::Log, &["escape"], "Close the log", None),
    ];
    let actual: Vec<_> = SHORTCUTS.iter().map(|s| (s.area, s.keys, s.does, s.global)).collect();
    assert_eq!(actual, expected, "shortcut rows match the pre-migration table");

    let areas = [
        (Area::Anywhere, "Anywhere"),
        (Area::Palette, "Command palette"),
        (Area::NewWish, "New wish dialog"),
        (Area::Files, "File list after @"),
        (Area::Message, "Message to the run"),
        (Area::Lists, "Wishes and Memory lists"),
        (Area::Checklist, "Checklist"),
        (Area::Graph, "Graph"),
        (Area::Columns, "Column splitter"),
        (Area::Log, "Event log"),
        (Area::Menu, "Menu"),
        (Area::Mini, "Mini window shortcuts"),
    ];
    assert_eq!(Area::ALL, areas.map(|(area, _)| area));
    let overlays = overlay_rows();
    assert_eq!(overlays.len(), areas.len());
    for (index, (area, title)) in areas.into_iter().enumerate() {
        let rows: Vec<_> = expected.iter().filter(|r| r.0 == area).map(|r| (r.1, r.2)).collect();
        assert_eq!(area.title(), title);
        assert_eq!(in_area(area).count(), rows.len());
        assert_eq!(overlays[index], (area, rows));
    }

    let globals = expected.iter().filter_map(|r| Some((r.3?, r.1)));
    for (global, keys) in globals.clone() {
        assert_eq!(keys_of(global), keys[0], "global display chord for {global:?}");
    }
    let expected_bindings: Vec<_> = globals.flat_map(|(global, keys)| {
        let context = matches!(global, Global::Shortcuts | Global::Undo | Global::ContextMenu)
            .then_some("!Input");
        keys.iter().map(move |key| (global, *key, context))
    }).collect();
    let bindings: Vec<_> = global_bindings().iter().map(|b| (b.global, b.keys, b.context)).collect();
    assert_eq!(bindings, expected_bindings, "global chords and key contexts");
}

#[test]
fn labels() {
    for (input, expected) in [("ctrl-k", vec!["Ctrl", "K"]), ("?", vec!["?"]), ("shift-f10", vec!["Shift", "F10"]), ("alt-shift-left", vec!["Alt", "Shift", "Left"]), ("ctrl-=", vec!["Ctrl", "="]), ("bad-key-extra", vec!["bad-key-extra"]), ("pageup", vec!["Page Up"]), ("escape", vec!["Esc"]), ("secondary-k", vec!["secondary-k"])] {
        assert_eq!(key_labels(input), expected, "{input}");
    }
}

#[test]
fn menus_match_model_and_labels() {
    use MenuAction::*;
    let labels = [
        (OpenRun, "Open"),
        (Resume, "Resume"),
        (OpenFolder, "Open folder"),
        (CopySessionId, "Copy session id"),
        (OpenDetail, "Open details"),
        (CopyText, "Copy"),
        (CopyMemory, "Copy"),
        (CommentOn, "Comment on this item"),
        (CorrectMemory, "Correct…"),
        (DeleteMemory, "Delete…"),
    ];
    for (action, expected) in labels {
        assert_eq!(action_label(action), expected, "action label for {action:?}");
    }
    assert_eq!(MENU_LABELS, &[
        ("Open", "開啟"),
        ("Resume", "接續"),
        ("Open folder", "開啟資料夾"),
        ("Copy session id", "複製工作階段 ID"),
        ("Open details", "開啟詳細資料"),
        ("Copy", "複製"),
        ("Comment on this item", "評論此項目"),
        ("Correct…", "修正…"),
        ("Delete…", "刪除…"),
    ], "localized menu labels match the pre-migration table");

    let state = demo::state();
    let session = state.runs[0].session.clone();
    let targets = [
        MenuTarget::Run(session.clone()),
        MenuTarget::Module { session: session.clone(), module: state.runs[0].modules[0].id.clone() },
        MenuTarget::Unit { session: session.clone(), unit: state.runs[0].units[0].id.clone() },
        MenuTarget::Memory(41),
        MenuTarget::Module { session, module: "missing".into() },
    ];
    for target in targets {
        let expected = state.menu_entries(&target);
        let items = menu_items(&state, &target);
        assert_eq!(items.len(), expected.len());
        for (item, (action, enabled)) in items.iter().zip(expected) {
            assert_eq!((item.action, item.enabled), (action, enabled));
            assert_eq!(item.label, labels.iter().find(|(candidate, _)| *candidate == action).unwrap().1);
        }
    }
}

fn missing_pages(entries: &[PageEntry], kinds: &[&str]) -> Vec<String> { kinds.iter().filter(|k| !entries.iter().any(|e| e.kind == **k)).map(|k| (*k).to_owned()).collect() }
#[test]
fn pages_and_negative_control() {
    let entries = registered_pages();
    assert_eq!(entries.iter().map(|e| e.kind).collect::<Vec<_>>(), Page::KINDS);
    for entry in &entries {
        assert_eq!(entry.needs_subject, matches!(entry.kind, "session" | "paper"));
        if entry.needs_subject {
            assert_eq!(entry.construct(None), None, "{} requires a subject", entry.kind);
        }
        let page = entry.construct(Some("selected-id".into())).unwrap();
        assert_eq!(page.kind(), entry.kind);
        if let Page::Session(id) | Page::Paper(id) = page {
            assert_eq!(id.as_ref(), "selected-id");
        }
    }
    assert!(missing_pages(&entries, Page::KINDS).is_empty());
    assert_eq!(missing_pages(&entries[..entries.len()-1], Page::KINDS), vec![entries.last().unwrap().kind]);
}

fn no_view_imports(source: &str) -> bool {
    use syn::visit::{self, Visit};
    fn forbidden(parts: &[String]) -> bool {
        let rest = if parts.starts_with(&["crate".into(), "desktop".into()]) { &parts[2..] }
            else if parts.first().is_some_and(|p| p == "super" || p == "desktop") { &parts[1..] }
            else { return false };
        let names = ["settings", "palette", "wishes", "control", "detail", "usage", "quota", "plain_text", "evolve", "memory", "doctor", "run_view", "todo", "mesh", "shell", "composer", "mini", "superswitch", "research", "paper", "launch"];
        rest.first().is_some_and(|p| names.contains(&p.as_str())) ||
            rest.first().is_some_and(|p| p == "ux") && rest.get(1).is_some_and(|p| p == "celestial" || p == "composer")
    }
    fn uses(tree: &syn::UseTree, path: &mut Vec<String>) -> bool {
        match tree {
            syn::UseTree::Path(p) => { path.push(p.ident.to_string()); let found = uses(&p.tree, path); path.pop(); found }
            syn::UseTree::Name(n) => { path.push(n.ident.to_string()); let found = forbidden(path); path.pop(); found }
            syn::UseTree::Rename(n) => {
                path.push(n.ident.to_string());
                let allowed = path.iter().map(String::as_str).eq(["crate", "desktop", "palette", "ContextMenu"])
                    && n.rename == "LegacyContextMenu";
                let found = !allowed && forbidden(path);
                path.pop(); found
            }
            syn::UseTree::Glob(_) => forbidden(path),
            syn::UseTree::Group(g) => g.items.iter().any(|item| uses(item, path)),
        }
    }
    struct Scan(bool);
    impl<'ast> Visit<'ast> for Scan {
        fn visit_item_use(&mut self, item: &'ast syn::ItemUse) { self.0 |= uses(&item.tree, &mut Vec::new()); }
        fn visit_path(&mut self, path: &'ast syn::Path) {
            self.0 |= forbidden(&path.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>());
            visit::visit_path(self, path);
        }
    }
    let mut scan = Scan(false);
    scan.visit_file(&syn::parse_file(source).unwrap());
    !scan.0
}
#[test]
fn no_view_paths_and_negative_control() {
    assert!(no_view_imports(include_str!("keys.rs")));
    assert!(!no_view_imports("use crate::desktop::palette::Area;"));
    assert!(!no_view_imports("use crate::desktop::palette::ContextMenu;"));
    assert!(!no_view_imports("use crate::desktop::palette::Area as LegacyContextMenu;"));
    assert!(!no_view_imports("use crate::desktop::palette::ContextMenu as Other;"));
}
