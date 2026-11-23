//! Drives the real shell from the keyboard alone, in a headless window: the command palette, the
//! shortcuts overlay and the jumps they make. Each step goes through the real key bindings.
use axiom::desktop::model::{AppState, Screen};
use axiom::desktop::{demo, i18n, theme, Shell, Store};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, TestAppContext, WindowBounds, WindowOptions};

const PALETTE: &str = if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" };
const NEW_WISH: &str = if cfg!(target_os = "macos") { "cmd-n" } else { "ctrl-n" };

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppState>) {
    open_with(cx, |_| {})
}

fn open_with(cx: &mut TestAppContext, change: impl FnOnce(&mut AppState)) -> (AnyWindowHandle, Entity<AppState>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
    });
    let mut initial = demo::state();
    change(&mut initial);
    let state = cx.new(|_| initial);
    let bounds = Bounds { origin: Point::default(), size: size(px(1440.), px(900.)) };
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
    let shell_state = state.clone();
    let (window, _) = cx
        .update(|cx| gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx))))
        .expect("open the shell");
    frame(cx, window);
    (window, state)
}

fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("render a frame");
    cx.run_until_parked();
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, keys: &str) {
    cx.update_window(window, |_, window, cx| window.press(keys, cx)).expect("press");
    frame(cx, window);
}

fn type_text(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    cx.update_window(window, |_, window, cx| window.input(text, cx)).expect("type");
    frame(cx, window);
}

fn shown(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> bool {
    cx.update_window(window, |_, window, _| window.try_find(id).is_some()).expect("query")
}

#[gpui_kit::test]
fn palette_opens_the_registered_routine_page(cx: &mut TestAppContext) {
    use axiom::desktop::ux::{real::routines::StoreRoutines, Page};

    let home = tempfile::tempdir().unwrap();
    let (window, state) = open_with(cx, |state| {
        state.ux.seams.routines = Some(std::sync::Arc::new(StoreRoutines::new(home.path().into())));
    });
    press(cx, window, PALETTE);
    type_text(cx, window, "Routine");
    press(cx, window, "enter");
    assert_eq!(
        state.read_with(cx, |state, _| state.ux.page.clone()),
        Some(Page::Routine),
        "a newly registered page must open through the same palette dispatch"
    );
    assert!(shown(cx, window, "routine.page"));
}

#[gpui_kit::test]
fn the_palette_finds_a_memory_and_goes_to_it(cx: &mut TestAppContext) {
    let (window, state) = open(cx);
    assert!(!shown(cx, window, "palette-scrim"));
    press(cx, window, PALETTE);
    assert!(shown(cx, window, "palette-scrim"), "the palette opens on its shortcut");
    type_text(cx, window, "tiled sheets");
    press(cx, window, "enter");
    assert!(!shown(cx, window, "palette-scrim"), "choosing a result closes the palette");
    assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Memory);
}

#[gpui_kit::test]
fn arrows_choose_a_command_and_escape_closes(cx: &mut TestAppContext) {
    let (window, state) = open(cx);
    press(cx, window, PALETTE);
    // Before anything is typed: Make a new wish, Stop the current wish, Go to Run, Go to Wishes, …
    for _ in 0..3 {
        press(cx, window, "down");
    }
    press(cx, window, "up");
    press(cx, window, "down");
    press(cx, window, "enter");
    assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Wishes);
    press(cx, window, PALETTE);
    assert!(shown(cx, window, "palette-scrim"));
    press(cx, window, "escape");
    assert!(!shown(cx, window, "palette-scrim"));
    assert_eq!(state.read_with(cx, |s, _| s.view), Screen::Wishes, "escape goes nowhere");
}

#[gpui_kit::test]
fn the_shortcut_key_toggles_the_palette(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    press(cx, window, PALETTE);
    assert!(shown(cx, window, "palette-scrim"));
    press(cx, window, PALETTE);
    assert!(!shown(cx, window, "palette-scrim"));
}

#[gpui_kit::test]
fn a_question_mark_shows_the_shortcuts_outside_text_boxes_only(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    press(cx, window, "?");
    assert!(shown(cx, window, "shortcuts-scrim"), "? opens the overlay");
    press(cx, window, "escape");
    assert!(!shown(cx, window, "shortcuts-scrim"), "escape closes it");
    // In the palette's text box, ? is a character to search for.
    press(cx, window, PALETTE);
    press(cx, window, "?");
    assert!(!shown(cx, window, "shortcuts-scrim"));
    assert!(shown(cx, window, "palette-scrim"));
}



#[gpui_kit::test]
fn an_at_sign_in_a_wish_offers_the_project_files(cx: &mut TestAppContext) {
    let repo = tempfile::tempdir().expect("temporary mention project");
    let git = axiom::base::proc::cmd("git")
        .args(["init", "--quiet"])
        .current_dir(repo.path())
        .status()
        .expect("initialize the mention project");
    assert!(git.success(), "Git initialized the temporary mention project");
    for name in ["desk.md", "palette.md"] {
        std::fs::write(repo.path().join(name), "").expect("write a mention candidate");
    }
    let (window, state) = open_with(cx, |s| s.runs[0].cwd = Some(repo.path().to_owned()));
    press(cx, window, NEW_WISH);
    assert!(state.read_with(cx, |s, _| s.composing), "Ctrl+N opens the dialog");
    type_text(cx, window, "fix @desk");
    assert!(shown(cx, window, "composer-mention"), "@ opens the file list");
    press(cx, window, "escape");
    assert!(!shown(cx, window, "composer-mention"), "escape closes the list");
    assert!(state.read_with(cx, |s, _| s.composing), "and leaves the dialog open");
    type_text(cx, window, " @palet");
    assert!(shown(cx, window, "composer-mention"));
    press(cx, window, "enter");
    assert!(!shown(cx, window, "composer-mention"), "enter inserts the path and closes the list");
    assert!(state.read_with(cx, |s, _| s.composing));
}

#[gpui_kit::test]
fn research_card_reopens_with_the_switch_off(cx: &mut TestAppContext) {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let (window, state) = open_with(cx, |s| s.runs[0].cwd = Some(repo));
    press(cx, window, NEW_WISH);
    assert!(shown(cx, window, "composer-research-switch"));
    assert!(!shown(cx, window, "composer-research-summary"), "research starts off");
    type_text(cx, window, "keep the typed wish");
    cx.update_window(window, |_, window, cx| window.click("composer-research-switch", cx)).unwrap();
    frame(cx, window);
    let summary = cx.update_window(window, |_, window, _| {
        gpui_kit::base::test_support::texts(window).iter()
            .filter(|text| text.path().contains(&"composer-research-summary".into()))
            .map(|text| text.text().to_owned()).collect::<Vec<_>>().join(" ")
    }).unwrap();
    assert!(summary.contains("3 rounds per phase") && summary.contains("Every member is metered"),
        "the new research card displays the rounds and metering: {summary}");
    assert!(!shown(cx, window, "composer-budget-settings"), "the retired budgets link cannot appear");

    cx.update_window(window, |_, window, cx| window.click("composer-wish", cx)).unwrap();
    frame(cx, window);
    press(cx, window, "ctrl-a");
    press(cx, window, "ctrl-c");
    let draft = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(draft.as_deref(), Some("keep the typed wish"));
    press(cx, window, "backspace");
    press(cx, window, "escape");
    assert!(!state.read_with(cx, |s, _| s.composing), "an empty draft closes from the keyboard");
    press(cx, window, NEW_WISH);
    assert!(shown(cx, window, "composer-research-switch"));
    assert!(!shown(cx, window, "composer-research-summary"), "research starts off again on reopen");
}
#[gpui_kit::test]
fn settings_budget_input_updates_the_store_and_shows_inline_validation(cx: &mut TestAppContext) {
    let (window, _) = open_with(cx, |s| s.view = Screen::Doctor);
    cx.update(|cx| {
        Store::edit(cx, |settings| {
            let budgets = &mut settings.council_budgets;
            budgets.fable = "NaN".into();
            budgets.astra = "NaN".into();
            budgets.argon = "NaN".into();
        });
    });
    frame(cx, window);
    assert!(
        !shown(cx, window, "council-budget-error"),
        "invalid legacy cap drafts do not trigger council budget validation",
    );

    let id = ElementId::from(("council-budget", 3_usize));
    cx.update_window(window, |_, window, cx| window.click((id, "input"), cx)).unwrap();
    frame(cx, window);
    press(cx,window,"ctrl-a");type_text(cx,window,"NaN");
    let value = cx.update(|cx| Store::current(cx).council_budgets.rounds.clone());
    assert_eq!(value, "NaN", "the edited rounds value reaches the store");
    let text=cx.update_window(window,|_,window,_|gpui_kit::base::test_support::texts(window).iter().map(|t|t.text().to_string()).collect::<Vec<_>>().join(" ")).unwrap();
    assert!(text.contains("Invalid budget") && text.contains("Maximum council rounds") && text.contains("NaN"),"{text}");
    let reported_caps: Vec<_> = ["AXIOM_FABLE_CAP_USD", "AXIOM_ASTRA_TOKEN_CAP", "AXIOM_ARGON_TOKEN_CAP"]
        .into_iter()
        .filter(|cap| text.contains(*cap))
        .collect();
    assert!(
        reported_caps.is_empty(),
        "inline council validation mentions removed cap variables: {reported_caps:?}",
    );
}

#[gpui_kit::test]
fn settings_codex_limit_validates_inline(cx: &mut TestAppContext) {
    let (window, _)=open_with(cx,|s|s.view=Screen::Doctor);
    cx.update_window(window, |_, window, cx| window.click((ElementId::from("codex-parallel-limit"), "input"), cx)).unwrap();
    frame(cx, window);
    press(cx,window,"ctrl-a");type_text(cx,window,"0");
    let text=cx.update_window(window,|_,window,_|gpui_kit::base::test_support::texts(window).iter().map(|t|t.text().to_string()).collect::<Vec<_>>().join(" ")).unwrap();
    assert!(text.contains("AXIOM_CODEX_MAX_PARALLEL") && text.contains("positive whole number"),"{text}");
    press(cx,window,"ctrl-a");type_text(cx,window,"3");
    assert!(!shown(cx,window,"codex-parallel-error"));
    let saved=cx.update(|cx|Store::current(cx).to_json());
    assert!(saved.contains("\"codex_max_parallel\": \"3\""), "{saved}");
}
