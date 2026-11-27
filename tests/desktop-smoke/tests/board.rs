//! Board rendering in the real Shell, with isolated demo data.
use axiom::desktop::{demo, i18n, theme, Shell, Store};
use axiom::desktop::model::{AppState, RunStatus};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, Point, TestAppContext, WindowBounds, WindowOptions};

fn open(cx: &mut TestAppContext, width: f32, height: f32) -> (AnyWindowHandle, Entity<AppState>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        theme::apply(ThemeMode::Dark, None, cx);
        i18n::set(i18n::Lang::En, cx);
        cx.set_global(Store::open(true).unwrap());
    });
    let state = cx.new(|_| demo::state());
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: size(px(width), px(height)) })), ..Default::default() };
    let shell_state = state.clone();
    let (window, _) = cx.update(|cx| gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(shell_state, false, window, cx)))).unwrap();
    for _ in 0..4 { state.update(cx, |_, cx| cx.notify()); frame(cx, window); }
    (window, state)
}

fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| { window.refresh(); window.render_frame(cx); }).unwrap();
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    cx.update_window(window, |_, window, cx| window.click(id, cx)).unwrap();
    frame(cx, window);
}

fn board_texts(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> Vec<String> {
    cx.update_window(window, |_, window, _| {
        let id: ElementId = id.into();
        gpui_kit::base::test_support::texts(window).into_iter().filter(|t| t.path().contains(&id) && t.visible()).map(|t| t.text().to_string()).collect()
    }).unwrap()
}

#[gpui_kit::test]
fn strip_lists_attention_in_both_languages(cx: &mut TestAppContext) {
    let (window, state) = open(cx, 1100., 700.);
    let en = board_texts(cx, window, "board-strip");
    cx.update(|cx| i18n::set(i18n::Lang::ZhTw, cx));
    frame(cx, window);
    let zh = board_texts(cx, window, "board-strip");
    let mut cases = Vec::new();
    for status in [RunStatus::Active, RunStatus::Waiting, RunStatus::Interrupted, RunStatus::Done, RunStatus::Blocked] {
        state.update(cx, |state, cx| {
            let need = state.runs[2].needs[0].clone();
            let mut quiet = state.runs[0].clone();
            quiet.status = RunStatus::Active;
            quiet.needs.clear();
            let mut other = state.runs[1].clone();
            other.status = status;
            other.needs = if status == RunStatus::Active { vec![need] } else { vec![] };
            state.runs = vec![quiet, other, state.runs[2].clone()];
            state.runs[2].status = RunStatus::Done;
            cx.notify();
        });
        for lang in [i18n::Lang::En, i18n::Lang::ZhTw] {
            cx.update(|cx| i18n::set(lang, cx));
            frame(cx, window);
            cases.push(board_texts(cx, window, "board-strip"));
        }
    }
    let reason = vec!["billing · A production credential is needed".to_string()];
    let check = vec!["rram-batch · A production credential is needed".to_string()];
    assert_eq!((en, zh, cases), (reason.clone(), reason, vec![
        check.clone(), check,
        vec![], vec![],
        vec!["rram-batch · Resume the interrupted wish".into()],
        vec!["rram-batch · 繼續中斷的願望".into()],
        vec![], vec![],
        vec!["rram-batch · Retry or waive causal".into()],
        vec!["rram-batch · 重試或豁免 causal".into()],
    ]));
}

#[gpui_kit::test]
fn strip_does_not_reserve_a_row_when_no_run_needs_attention(cx: &mut TestAppContext) {
    let (window, state) = open(cx, 1100., 700.);
    let before = cx.update_window(window, |_, window, _| window.try_find("board-strip").map(|e| e.bounds().size.height)).unwrap();
    state.update(cx, |state, cx| { for run in &mut state.runs { if run.status != RunStatus::Done { run.status = RunStatus::Active; run.needs.clear(); } } cx.notify(); });
    frame(cx, window);
    let after = cx.update_window(window, |_, window, _| window.try_find("board-strip").map(|e| e.bounds().size.height)).unwrap();
    assert_eq!((before, after), (Some(px(24.)), None));
}

#[gpui_kit::test]
fn settings_language_changes_demo_board_sentence(cx: &mut TestAppContext) {
    let (window, state) = open(cx, 1440., 900.);
    state.update(cx, |state, cx| {
        state.runs.retain(|run| run.project == "rram-batch");
        state.current = Some(0);
        cx.notify();
    });
    frame(cx, window);
    let en = board_texts(cx, window, "overview-board").join(" ");
    click(cx, window, "nav-doctor");
    click(cx, window, "lang-zh");
    click(cx, window, "nav-run");
    let zh = board_texts(cx, window, "overview-board").join(" ");
    // A Waiting wish with no decision keeps the writer's summary and replaces only its next step.
    assert!(en.contains("Work progress has been updated") && en.contains("Waiting for the batch to finish; nothing needed from you now"), "{en}");
    assert!(zh.contains("工作進度已更新") && zh.contains("等待批次完成，目前無須操作"), "{zh}");
    assert!(!en.contains("Continue with the next step") && !zh.contains("繼續下一步"), "{en} / {zh}");
}

/// In zh-TW with plain words on, the board cards and the strip show a need title in the same
/// plain words as the banner and Mini (findings [20]/[26]).
#[gpui_kit::test]
fn board_cards_and_strip_use_the_plain_need(cx: &mut TestAppContext) {
    use axiom::desktop::model::facade::work;
    use std::{sync::Arc, time::Duration};
    const ORIGINAL: &str = "A production credential is needed";
    const PLAIN: &str = "需要一組正式環境的通行憑證";
    struct Rewrite;
    impl work::Runner for Rewrite {
        fn run(&self, prompt: &str) -> Result<String, String> {
            let lines: Vec<String> = serde_json::from_str(prompt).map_err(|e| e.to_string())?;
            let shown: Vec<&str> = lines.iter().map(|line| if line == ORIGINAL { PLAIN } else { line.as_str() }).collect();
            serde_json::to_string(&shown).map_err(|e| e.to_string())
        }
    }
    let mut other = cx.new_app();
    let mut seen = Vec::new();
    let strip = format!("billing · {PLAIN}");
    for (app, (width, height), id, expected) in [(cx, (1920., 1200.), "overview-board", PLAIN), (&mut other, (1100., 700.), "board-strip", strip.as_str())] {
        let (window, _) = open(app, width, height);
        app.update(|cx| {
            i18n::set(i18n::Lang::ZhTw, cx);
            work::install(cx, true, work::Source::Fake(Arc::new(Rewrite)));
            work::plain(cx, &ORIGINAL.into());
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while app.update(|cx| work::plain(cx, &ORIGINAL.into()).shown.as_ref() != PLAIN) {
            assert!(std::time::Instant::now() < deadline, "plain rewrite never loaded");
            std::thread::sleep(Duration::from_millis(10));
            app.executor().advance_clock(Duration::from_millis(25));
            app.run_until_parked();
        }
        frame(app, window);
        let text = board_texts(app, window, id).join(" ");
        seen.push((id, text.contains(expected), text.contains(ORIGINAL), text));
    }
    let wrong: Vec<_> = seen.iter().filter(|(_, plain, original, _)| !plain || *original).collect();
    assert!(wrong.is_empty(), "the board must show the plain need, not the original: {wrong:?}");
}
