use super::*;

/// Where a shortcut works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Area {
    Anywhere,
    Palette,
    NewWish,
    Lists,
    Checklist,
    Log,
    Message,
    Files,
    Graph,
    Columns,
    Menu,
    Mini,
}

impl Area {
    pub(in crate::desktop) const ALL: [Area; 12] =
        [Area::Anywhere, Area::Palette, Area::NewWish, Area::Files, Area::Message, Area::Lists, Area::Checklist, Area::Graph, Area::Columns, Area::Log, Area::Menu, Area::Mini];

    pub(in crate::desktop) fn title(self) -> &'static str {
        match self {
            Area::Anywhere => "Anywhere",
            Area::Palette => "Command palette",
            Area::NewWish => "New wish dialog",
            Area::Lists => "Wishes and Memory lists",
            Area::Checklist => "Checklist",
            Area::Log => "Event log",
            Area::Message => "Message to the run",
            Area::Files => "File list after @",
            Area::Graph => "Graph",
            Area::Columns => "Column splitter",
            Area::Menu => "Menu",
            Area::Mini => "Mini window shortcuts",
        }
    }
}

/// Shortcuts the shell binds itself, for the whole window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Global {
    Palette,
    NewWish,
    Shortcuts,
    Undo,
    ToggleFocus,
    ToggleMini,
    ToggleDensity,
    ContextMenu,
}

pub(in crate::desktop) struct Shortcut {
    pub area: Area,
    /// Alternatives, each in gpui's keystroke syntax.
    pub keys: &'static [&'static str],
    pub does: &'static str,
    /// Set when the shell binds these keys from this row, so the overlay and the binding agree.
    pub global: Option<Global>,
}

/// The platform's command modifier: Ctrl, or Cmd on macOS.
pub(super) const fn primary(other: &'static str, mac: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

const fn row(area: Area, keys: &'static [&'static str], does: &'static str) -> Shortcut {
    Shortcut { area, keys, does, global: None }
}

/// Every keyboard shortcut the app has. The global ones are bound from here; the tests read the
/// sources of every screen and fail when a key handled there is missing from this table.
pub(in crate::desktop) const SHORTCUTS: &[Shortcut] = &[
    Shortcut { area: Area::Anywhere, keys: &[primary("ctrl-k", "cmd-k")], does: "Search and run commands", global: Some(Global::Palette) },
    Shortcut { area: Area::Anywhere, keys: &[primary("ctrl-n", "cmd-n")], does: "Make a new wish", global: Some(Global::NewWish) },
    Shortcut { area: Area::Anywhere, keys: &["?"], does: "Show keyboard shortcuts", global: Some(Global::Shortcuts) },
    Shortcut { area: Area::Anywhere, keys: &[primary("ctrl-z", "cmd-z")], does: "Undo the last change", global: Some(Global::Undo) },
    Shortcut { area: Area::Anywhere, keys: &[primary("ctrl-shift-f", "cmd-shift-f")], does: "Toggle focus mode", global: Some(Global::ToggleFocus) },
    Shortcut { area: Area::Anywhere, keys: &[primary("ctrl-shift-m", "cmd-shift-m")], does: "Toggle mini window", global: Some(Global::ToggleMini) },
    Shortcut { area: Area::Anywhere, keys: &[primary("ctrl-shift-d", "cmd-shift-d")], does: "Switch between comfortable and dense spacing", global: Some(Global::ToggleDensity) },
    Shortcut { area: Area::Anywhere, keys: &["shift-f10", "menu"], does: "Open the context menu", global: Some(Global::ContextMenu) },
    row(Area::Anywhere, &["tab", "shift-tab"], "Move between controls"),
    row(Area::Palette, &["up", "down"], "Move through the results"),
    row(Area::Palette, &["pageup", "pagedown"], "Move a page at a time"),
    row(Area::Palette, &["enter"], "Go to the selected result"),
    row(Area::Palette, &["escape"], "Close"),
    row(Area::NewWish, &[primary("ctrl-enter", "cmd-enter")], "Start the wish"),
    row(Area::NewWish, &["enter"], "New line"),
    row(Area::NewWish, &["@"], "Point at a file or folder in the project"),
    row(Area::NewWish, &["escape"], "Close the dialog (asks before losing text)"),
    row(Area::Files, &["up", "down"], "Choose in the file list"),
    row(Area::Files, &["enter", "tab"], "Insert the chosen path"),
    row(Area::Files, &["escape"], "Close the file list"),
    row(Area::Message, &["enter"], "Send"),
    row(Area::Message, &["shift-enter"], "New line"),
    row(Area::Lists, &[primary("ctrl-f", "cmd-f")], "Search the list"),
    row(Area::Lists, &["down"], "From the search box, move into the list"),
    row(Area::Lists, &["home", "end"], "First or last row"),
    row(Area::Lists, &["pageup", "pagedown"], "Move a page at a time"),
    row(Area::Lists, &["delete"], "Delete the selected memory (asks first)"),
    row(Area::Checklist, &["up", "down"], "Move through the checklist"),
    row(Area::Checklist, &["left", "right"], "Fold or unfold"),
    row(Area::Checklist, &["enter", "space"], "Select it everywhere"),
    row(Area::Checklist, &["home", "end"], "First or last item"),
    row(Area::Checklist, &["pageup", "pagedown"], "Move a page at a time"),
    row(Area::Checklist, &["escape"], "Clear the selection"),
    row(Area::Graph, &["up", "down", "left", "right"], "Move between nodes"),
    row(Area::Graph, &["enter"], "Select the node"),
    row(Area::Graph, &["escape"], "Clear the selection"),
    row(Area::Graph, &["f"], "Fit the graph"),
    row(Area::Graph, &[primary("ctrl-=", "cmd-="), primary("ctrl-+", "cmd-+")], "Zoom in"),
    row(Area::Graph, &[primary("ctrl--", "cmd--")], "Zoom out"),
    row(Area::Graph, &[primary("ctrl-0", "cmd-0")], "Reset zoom"),
    row(Area::Columns, &["alt-left", "alt-right"], "Resize the checklist column"),
    row(Area::Columns, &["alt-shift-left", "alt-shift-right"], "Resize the details column"),
    row(Area::Columns, &["alt-0"], "Default column widths"),
    row(Area::Menu, &["up", "down"], "Move through the menu"),
    row(Area::Menu, &["enter"], "Choose the entry"),
    row(Area::Menu, &["escape"], "Close the menu"),
    row(Area::Mini, &[primary("ctrl-shift-m", "cmd-shift-m")], "Back to the full app"),
    row(Area::Log, &["up", "down"], "Scroll a line"),
    row(Area::Log, &["pageup", "pagedown"], "Scroll a page"),
    row(Area::Log, &["home"], "Go to the oldest line"),
    row(Area::Log, &["end"], "Follow new lines"),
    row(Area::Log, &["escape"], "Close the log"),
];

/// The key context in which `?` opens the overlay: anywhere but a text box, where it is typed.
pub(super) const OUTSIDE_TEXT: &str = "!Input";

/// The window-wide bindings, made from the table's global rows.
pub(in crate::desktop) fn global_bindings() -> Vec<KeyBinding> {
    SHORTCUTS
        .iter()
        .filter_map(|shortcut| Some((shortcut.global?, shortcut.keys)))
        .flat_map(|(global, keys)| {
            keys.iter().map(move |&keys| match global {
                Global::Palette => KeyBinding::new(keys, OpenPalette, None),
                Global::NewWish => KeyBinding::new(keys, NewWish, None),
                Global::Shortcuts => KeyBinding::new(keys, ShowShortcuts, Some(OUTSIDE_TEXT)),
                Global::Undo => KeyBinding::new(keys, Undo, Some(OUTSIDE_TEXT)),
                Global::ToggleFocus => KeyBinding::new(keys, ToggleFocus, None),
                Global::ToggleMini => KeyBinding::new(keys, ToggleMini, None),
                Global::ToggleDensity => KeyBinding::new(keys, ToggleDensity, None),
                Global::ContextMenu => KeyBinding::new(keys, ContextMenu, Some(OUTSIDE_TEXT)),
            })
        })
        .collect()
}

/// The first keys of a global shortcut, to show beside the command it runs.
pub(in crate::desktop) fn keys_of(global: Global) -> &'static str {
    SHORTCUTS
        .iter()
        .find(|shortcut| shortcut.global == Some(global))
        .and_then(|shortcut| shortcut.keys.first().copied())
        .unwrap_or_default()
}

pub(in crate::desktop) fn in_area(area: Area) -> impl Iterator<Item = &'static Shortcut> {
    SHORTCUTS.iter().filter(move |shortcut| shortcut.area == area)
}

/// The sections and rows actually drawn by the shortcuts overlay.
pub(in crate::desktop) fn overlay_rows() -> Vec<(Area, Vec<(&'static [&'static str], &'static str)>)> {
    Area::ALL.iter().map(|&area| (area, in_area(area).map(|s| (s.keys, s.does)).collect())).collect()
}

/// A key cap. Keys that do not parse never reach here: the tests parse every row.
pub(in crate::desktop) fn key_cap(keys: &'static str) -> impl IntoElement {
    let stroke = Keystroke::parse(keys).unwrap_or_else(|_| Keystroke { key: keys.to_owned(), ..Default::default() });
    Kbd::new(stroke)
}
