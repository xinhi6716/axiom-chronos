mod ux_support;
use axiom::base::{Failure, Res};
use axiom::desktop::model::{Backend, WishRequest};
use axiom::desktop::{
    demo,
    i18n::Lang,
    model::{facade::keys, AppState, MenuAction, MenuTarget, RunStatus, Screen},
    ux::{
        seams::{FakeGh, FakeOptimizer, GhOutcome, Proposal},
        Page,
    },
};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    div, px, AnyWindowHandle, AppContext as _, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, TestSupportExt as _,
    Window, WindowOptions,
};
use std::{cell::RefCell, rc::Rc, sync::Arc, time::Duration};

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>) {
    cx.update_window(window, |_, w, cx| w.click(id, cx))
        .unwrap();
    ux_support::capture(cx, window);
}
fn value(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> String {
    cx.update_window(window, |_, w, _| {
        w.elements()
            .into_iter()
            .find(|e| e.path().contains(&id.into()) && e.value().is_some())
            .and_then(|e| e.value().map(str::to_owned))
            .unwrap_or_default()
    })
    .unwrap()
}
fn set(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>, text: &str) {
    click(cx, window, id);
    cx.update_window(window, |_, w, cx| {
        w.press("ctrl-a", cx);
        w.input(text, cx);
    })
    .unwrap();
    ux_support::capture(cx, window);
}
fn set_github_reference(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    set(cx, window, (ElementId::from("github-import-field"), "input"), text);
}
fn wait_for(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    for _ in 0..100 {
        ux_support::capture(cx, window);
        if cx
            .update_window(window, |_, w, _| w.try_find(id).is_some())
            .unwrap()
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("missing {id}");
}
fn proposal() -> Proposal {
    Proposal {
        goal: "Verified goal".into(),
        scope: "Scope".into(),
        limits: "Limits".into(),
        acceptance: "Acceptance".into(),
        ambiguities: vec!["Which outcome?".into()],
    }
}
fn gh_success() -> GhOutcome {
    GhOutcome::Exit { code: 0, stdout: r#"{"number":42,"title":"Issue title","body":"Issue body","url":"https://github.com/acme/repo/issues/42","labels":[]}"#.into(), stderr: String::new() }
}
fn open(
    cx: &mut TestAppContext,
    lang: Lang,
    state: axiom::desktop::model::AppState,
) -> (
    AnyWindowHandle,
    gpui_kit::Entity<axiom::desktop::model::AppState>,
) {
    let (window, state) = ux_support::open(cx, lang, state, Screen::Wishes);
    state.update(cx, |s, cx| s.set_composing(true, cx));
    ux_support::capture(cx, window);
    (window, state)
}

#[gpui_kit::test]
fn palette_confirms_with_modified_enter(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for keys in ["shift-enter", "ctrl-enter"] {
        let (window, state) = ux_support::open(cx, Lang::En, demo::state(), Screen::Run);
        let palette = if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-k" };
        cx.update_window(window, |_, w, cx| w.press(palette, cx))
            .unwrap();
        ux_support::capture(cx, window);
        assert!(cx.update_window(window, |_, w, _| w.try_find("palette-scrim").is_some()).unwrap());
        cx.update_window(window, |_, w, cx| w.input("tiled sheets", cx))
            .unwrap();
        ux_support::capture(cx, window);
        cx.update_window(window, |_, w, cx| w.press(keys, cx))
            .unwrap();
        ux_support::capture(cx, window);
        let closed = cx
            .update_window(window, |_, w, _| w.try_find("palette-scrim").is_none())
            .unwrap();
        if !closed || state.read_with(cx, |s, _| s.view) != Screen::Memory {
            failures.push(keys);
        }
    }
    assert!(
        failures.is_empty(),
        "modified Enter must open the selected memory and close the palette: {failures:?}"
    );
}

#[derive(Clone)]
struct MenuTrigger {
    state: Entity<AppState>,
    target: MenuTarget,
    dispatched: Rc<RefCell<Vec<(MenuAction, MenuTarget)>>>,
}

impl Render for MenuTrigger {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let Self {
            state,
            target,
            dispatched,
        } = self.clone();
        div()
            .id("menu-trigger")
            .test_support()
            .w(px(120.))
            .h(px(40.))
            .child("Actions")
            .context_menu(move |menu, _, cx| {
                let dispatched = dispatched.clone();
                keys::context_menu(
                    menu,
                    target.clone(),
                    state.clone(),
                    Rc::new(move |action, target, _, _| {
                        dispatched.borrow_mut().push((action, target));
                    }),
                    cx,
                )
            })
    }
}

fn click_after_menu_state_change(
    cx: &mut TestAppContext,
    initial: AppState,
    target: MenuTarget,
    label: &str,
    change: impl FnOnce(&mut AppState),
) -> Vec<(MenuAction, MenuTarget)> {
    let state = cx.new(|_| initial);
    let dispatched = Rc::new(RefCell::new(Vec::new()));
    let trigger = MenuTrigger {
        state: state.clone(),
        target,
        dispatched: dispatched.clone(),
    };
    let (window, _) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| trigger)).unwrap()
    });
    ux_support::capture(cx, window);
    cx.update_window(window, |_, w, cx| w.right_click("menu-trigger", cx))
        .unwrap();
    ux_support::capture(cx, window);
    cx.update_window(window, |_, w, _| {
        let item = w.within("popup-menu").find_by_label(label);
        assert!(item.visible(), "{label} must be visible when the menu opens");
    })
    .unwrap();

    state.update(cx, |state, cx| {
        change(state);
        cx.notify();
    });
    ux_support::capture(cx, window);
    cx.update_window(window, |_, w, cx| {
        let mut menu = w.within("popup-menu");
        let item = menu.find_by_label(label);
        menu.click(item.path().last().unwrap().clone(), cx);
    })
    .unwrap();
    ux_support::capture(cx, window);
    assert!(
        cx.update_window(window, |_, w, _| w.try_find("popup-menu").is_none())
            .unwrap(),
        "clicking {label} must dismiss the open menu",
    );
    dispatched.take()
}

#[gpui_kit::test]
fn context_menu_rechecks_targets_at_click(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        axiom::desktop::i18n::set(Lang::En, cx);
    });
    let initial = demo::state();
    let run = &initial.runs[0];
    let session = run.session.clone();
    let unit = run.units[0].id.clone();
    let run_target = MenuTarget::Run(session.clone());
    let unit_target = MenuTarget::Unit {
        session: session.clone(),
        unit: unit.clone(),
    };
    let reordered = click_after_menu_state_change(
        cx,
        demo::state(),
        run_target.clone(),
        "Open",
        |state| {
            let mut other = state.runs[0].clone();
            other.session = "inserted-run".into();
            state.runs.insert(0, other);
        },
    );
    assert_eq!(
        reordered,
        vec![(MenuAction::OpenRun, run_target.clone())],
        "clicking Open must dispatch the original run after reordering",
    );
    let removed_run =
        click_after_menu_state_change(cx, demo::state(), run_target, "Open", |state| {
            state.runs.retain(|run| run.session != session);
        });
    let removed_unit =
        click_after_menu_state_change(cx, initial, unit_target, "Open details", |state| {
            state.runs[0].units.retain(|item| item.id != unit);
        });
    assert!(
        removed_run.is_empty() && removed_unit.is_empty(),
        "clicking menu items for removed targets must not dispatch: run={removed_run:?}, unit={removed_unit:?}",
    );
}

#[gpui_kit::test]
fn context_menu_rechecks_run_status_at_click(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        axiom::desktop::i18n::set(Lang::En, cx);
    });
    let mut initial = demo::state();
    initial.runs[0].status = RunStatus::Waiting;
    let target = MenuTarget::Run(initial.runs[0].session.clone());
    let dispatched = click_after_menu_state_change(cx, initial, target, "Resume", |state| {
        state.runs[0].status = RunStatus::Done;
    });
    assert!(
        dispatched.is_empty(),
        "clicking Resume after the run finishes must not dispatch: {dispatched:?}",
    );
}

fn run_with_fake_commands(test: &str) -> bool {
    const CHILD: &str = "AXIOM_COMPOSER_FAKE_COMMAND_TEST";
    if std::env::var(CHILD).as_deref() == Ok(test) {
        return true;
    }

    let sandbox = tempfile::tempdir().unwrap();
    let source = sandbox.path().join("fake.rs");
    std::fs::write(&source, r###"
fn main() {
    use std::io::Read;
    let cli = std::env::args().collect::<Vec<_>>();
    let program = std::env::current_exe().unwrap();
    match program.file_stem().and_then(|name| name.to_str()) {
        Some("claude") => {
            assert_eq!(cli.get(1).map(String::as_str), Some("-p"));
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input).unwrap();
            assert!(input.ends_with("Original fallback wish"));
            println!("{}", r#"{"goal":"Optimizer subprocess proposal","scope":"Scope","limits":"Limits","acceptance":"Accept","ambiguities":[]}"#);
        }
        Some("gh") => {
            assert_eq!(&cli[1..], ["issue", "view", "42", "--repo", "acme/repo", "--json", "number,title,body,url,labels"]);
            println!("{}", r#"{"number":42,"title":"GitHub subprocess issue","body":"Issue body","url":"https://github.com/acme/repo/issues/42","labels":[]}"#);
        }
        _ => panic!("unexpected fake command: {cli:?}"),
    }
}
"###).unwrap();
    let claude = sandbox.path().join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    let gh = sandbox.path().join(format!("gh{}", std::env::consts::EXE_SUFFIX));
    let compiler = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let compiled = axiom::base::proc::cmd(compiler)
        .arg(&source)
        .arg("-o")
        .arg(&claude)
        .current_dir(sandbox.path())
        .output()
        .expect("compile the fake commands");
    assert!(
        compiled.status.success(),
        "fake command compilation: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    std::fs::copy(&claude, &gh).unwrap();
    let home = sandbox.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let output = axiom::base::proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .current_dir(sandbox.path())
        .env(CHILD, test)
        .env("PATH", sandbox.path())
        .env("AXIOM_HOME", home)
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env("AXIOM_CLAUDE_CMD", serde_json::json!([claude]).to_string())
        .env("AXIOM_GH_CMD", serde_json::json!([gh]).to_string())
        .env("AXIOM_AGY_CMD", serde_json::json!([claude]).to_string())
        .env("AXIOM_CODEX_CMD", serde_json::json!([claude]).to_string())
        .output()
        .expect("run the action with fake commands in an isolated process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{test} in the isolated test process:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr),
    );
    false
}

fn wait_for_action(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    mut complete: impl FnMut(&mut TestAppContext) -> bool,
) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        ux_support::capture(cx, window);
        if complete(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn optimizer_action_uses_default_subprocess(cx: &mut TestAppContext) {
    if !run_with_fake_commands("optimizer_action_uses_default_subprocess") {
        return;
    }
    let mut state = demo::state();
    state.ux.seams.optimizer = None;
    state.ux.composer_prefill = Some("Original fallback wish".into());
    let (window, _) = open(cx, Lang::En, state);
    click(cx, window, "optimizer-run");
    let has_proposal = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, w, _| w.try_find("optimizer-adopt").is_some()).unwrap()
    };
    wait_for_action(cx, window, has_proposal);
    assert!(has_proposal(cx), "Optimize with no runner seam must render the default Claude subprocess proposal");
    click(cx, window, "optimizer-adopt");
    assert!(value(cx, window, "composer-wish").contains("Optimizer subprocess proposal"));
}

#[gpui_kit::test]
fn github_action_uses_default_subprocess(cx: &mut TestAppContext) {
    if !run_with_fake_commands("github_action_uses_default_subprocess") {
        return;
    }
    let mut state = demo::state();
    state.ux.seams.github = None;
    let (window, _) = open(cx, Lang::En, state);
    click(cx, window, "github-import");
    set_github_reference(cx, window, "acme/repo#42");
    click(cx, window, "github-import-go");
    let has_draft = |cx: &mut TestAppContext| value(cx, window, "composer-wish").contains("GitHub subprocess issue");
    wait_for_action(cx, window, has_draft);
    assert!(has_draft(cx), "GitHub Import with no runner seam must insert the default gh subprocess draft");
}

#[gpui_kit::test]
fn research_shows_rounds_and_metering_without_member_caps(cx: &mut TestAppContext) {
    let mut legacy_controls = Vec::new();
    for (lang, summary, review, legacy_link) in [
        (Lang::En, "7 rounds per phase · Every member is metered", "Argon reviews in every round", "Change budgets in Settings"),
        (Lang::ZhTw, "每階段 7 輪 · 每位成員皆計量", "Argon 每輪都會審查", "到設定調整預算"),
    ] {
        let (window, _) = open(cx, lang, demo::state());
        cx.update(|cx| {
            axiom::desktop::Store::edit(cx, |settings| {
                settings.council_budgets.fable = "invalid legacy cap".into();
                settings.council_budgets.astra = "invalid legacy cap".into();
                settings.council_budgets.argon = "invalid legacy cap".into();
                settings.council_budgets.rounds = "7".into();
            });
        });
        click(cx, window, "composer-research-switch");
        let visible = ux_support::capture(cx, window);
        assert!(
            visible.iter().any(|line| line.text.contains(review)),
            "advanced research must say Argon reviews in every round in {lang:?}"
        );
        assert!(
            visible.iter().any(|line| line.text == summary),
            "advanced research must show only configured rounds and member metering: {visible:?}"
        );
        let legacy_text = visible.iter().any(|line| {
            line.text.contains("Fable $") || line.text.contains(legacy_link)
        });
        let legacy_ids = cx
            .update_window(window, |_, w, _| {
                ["composer-budget-summary", "composer-budget-settings"]
                    .into_iter()
                    .filter(|id| w.try_find(*id).is_some())
                    .collect::<Vec<_>>()
            })
            .unwrap();
        if legacy_text || !legacy_ids.is_empty() {
            legacy_controls.push((lang, legacy_text, legacy_ids));
        }
    }
    assert!(
        legacy_controls.is_empty(),
        "advanced research must hide the legacy cap summary and Settings link in both languages: {legacy_controls:?}"
    );
}

#[gpui_kit::test]
fn evolve_target_opens_a_planned_notice(cx: &mut TestAppContext) {
    use axiom::desktop::{targets, Shell};

    for (lang, notice, close) in [
        (Lang::En, "Planned (3.1)", "Close"),
        (Lang::ZhTw, "預計於 3.1 推出", "關閉"),
    ] {
        let (window, _) = ux_support::open(cx, lang, demo::state(), Screen::Run);
        let target = targets::find("dialog.evolve").expect("registered evolve target");
        let result = cx
            .update_window(window, |root, window, cx| {
                let shell = root.downcast::<gpui_kit::base::Root>().ok().unwrap()
                    .read(cx).view().clone().downcast::<Shell>().ok().unwrap();
                shell.update(cx, |shell, cx| {
                    shell.open_target(&target, targets::CaptureState::Live, window, cx)
                })
            })
            .unwrap();
        assert!(result.is_ok(), "the registered evolve target must open: {result:?}");
        assert!(
            targets::prepare(&target, targets::CaptureState::Live, &mut demo::state()).is_ok(),
            "the registered evolve notice must prepare for a Live capture"
        );
        let visible = ux_support::capture(cx, window);
        assert!(visible.iter().any(|line| line.text == notice
            && line.path.iter().any(|id| id == "dialog.evolve.prompt")),
            "the evolve dialog must show the localized 3.1 notice");
        let (label, in_frame) = cx.update_window(window, |_, w, _| {
            let action = w.find("action:dialog.evolve.confirm");
            (
                action.label().map(str::to_owned),
                action.path().contains(&"dialog.evolve.prompt".into()),
            )
        }).unwrap();
        assert_eq!(
            label.as_deref(),
            Some(close),
            "the evolve dialog action must acknowledge the notice"
        );
        assert!(in_frame, "the registered evolve action must be inside the dialog frame footer");
        click(cx, window, "action:dialog.evolve.confirm");
        assert!(ux_support::capture(cx, window).iter().all(|line| line.text != notice),
            "acknowledging the evolve notice must close the dialog");
    }
}

#[gpui_kit::test]
fn composer_workflows_in_both_languages(cx: &mut TestAppContext) {
    for lang in [Lang::En, Lang::ZhTw] {
        let optimizer = Arc::new(FakeOptimizer::new(vec![
            Ok(proposal()),
            Ok(proposal()),
            Err(Failure::new("timeout", "timeout")),
            Ok(proposal()),
            Err(Failure::new("failed", "unavailable")),
            Ok(proposal()),
        ]));
        let gh = Arc::new(FakeGh::new(vec![
            gh_success(),
            GhOutcome::Exit {
                code: 1,
                stdout: String::new(),
                stderr: "gh auth login".into(),
            },
        ]));
        let mut state = demo::state();
        state.ux.seams.optimizer = Some(optimizer.clone());
        state.ux.seams.github = Some(gh.clone());
        state.ux.composer_prefill = Some("original".into());
        let (window, state) = open(cx, lang, state);
        assert_eq!(optimizer.calls(), 0);
        assert_eq!(value(cx, window, "composer-wish"), "original");
        assert!(state.read_with(cx, |s, _| s.ux.composer_prefill.is_none()));
        click(cx, window, "optimizer-run");
        wait_for(cx, window, "optimizer-diff");
        set(cx, window, "composer-wish", "must not replace original");
        assert_eq!(value(cx, window, "composer-wish"), "original");
        cx.update_window(window, |_, w, cx| {
            w.click((ElementId::from(("optimizer-answer", 0_usize)), "input"), cx);
            w.input("Chosen outcome", cx);
        })
        .unwrap();
        ux_support::capture(cx, window);
        click(cx, window, "optimizer-adopt");
        assert!(value(cx, window, "composer-wish").contains("Chosen outcome"));
        assert!(value(cx, window, "composer-wish").contains("Verified goal"));
        set(cx, window, "composer-wish", "keep this");
        click(cx, window, "optimizer-run");
        wait_for(cx, window, "optimizer-diff");
        click(cx, window, "optimizer-cancel");
        assert_eq!(value(cx, window, "composer-wish"), "keep this");
        click(cx, window, "optimizer-run");
        wait_for(cx, window, "optimizer-retry");
        click(cx, window, "optimizer-retry");
        wait_for(cx, window, "optimizer-diff");
        click(cx, window, "optimizer-cancel");
        click(cx, window, "optimizer-run");
        wait_for(cx, window, "optimizer-retry");
        click(cx, window, "optimizer-retry");
        wait_for(cx, window, "optimizer-diff");
        click(cx, window, "optimizer-cancel");
        click(cx, window, "wish-templates");
        click(cx, window, "fix-bug");
        assert_eq!(value(cx, window, "composer-wish"), "keep this");
        click(cx, window, "ask-back");
        assert_eq!(value(cx, window, "composer-wish"), "keep this");
        click(cx, window, "wish-templates");
        click(cx, window, "fix-bug");
        click(cx, window, "ask-confirm");
        assert_ne!(value(cx, window, "composer-wish"), "keep this");
        click(cx, window, "github-import");
        set_github_reference(cx, window, "acme/repo#42");
        click(cx, window, "github-import-go");
        for _ in 0..100 {
            ux_support::capture(cx, window);
            if value(cx, window, "composer-wish").contains("Issue title") {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(value(cx, window, "composer-wish").contains("Issue body"));
        assert_eq!(
            gh.calls()[0],
            [
                "issue",
                "view",
                "42",
                "--repo",
                "acme/repo",
                "--json",
                "number,title,body,url,labels"
            ]
        );
        click(cx, window, "github-import");
        set_github_reference(cx, window, "acme/repo#42");
        click(cx, window, "github-import-go");
        wait_for(cx, window, "github-import-error");
        assert!(ux_support::shows(
            &ux_support::capture(cx, window),
            "github-import-error",
            if lang == Lang::En {
                "Sign in with gh auth login."
            } else {
                "請使用 gh auth login 登入。"
            }
        ));
        for bad in ["acme/repo#42;pwd", "acme/repo#42&pwd", "acme/repo#$(pwd)"] {
            set_github_reference(cx, window, bad);
            click(cx, window, "github-import-go");
        }
        assert_eq!(gh.calls().len(), 2);
        set(cx, window, "composer-wish", "carry this");
        click(cx, window, "mode-chat");
        assert_eq!(
            state.read_with(cx, |s, _| s.ux.page.clone()),
            Some(Page::Chat)
        );
        assert!(!state.read_with(cx, |s, _| s.composing));
    }
}

#[gpui_kit::test]
fn live_seams_hide_mode_picker(cx: &mut TestAppContext) {
    let mut state = demo::state();
    state.ux.seams.optimizer = None;
    state.ux.seams.github = None;
    state.ux.seams.modes = None;
    let (window, _) = open(cx, Lang::En, state);
    assert!(cx
        .update_window(window, |_, w, _| w.try_find("mode-picker").is_none())
        .unwrap());
}

#[derive(Clone)]
struct RecordingBackend(Rc<RefCell<Vec<WishRequest>>>);
impl Backend for RecordingBackend {
    fn start_wish(&self, request: WishRequest) -> Res<()> {
        self.0.borrow_mut().push(request);
        Ok(())
    }
    fn interject(&self, _: &str, _: &str) -> Res<()> {
        Ok(())
    }
    fn stop(&self, _: &str) -> Res<()> {
        Ok(())
    }
    fn resume(&self, _: &str, _: Option<&str>) -> Res<()> {
        Ok(())
    }
    fn delete_memory(&self, _: i64) -> Res<()> {
        Ok(())
    }
    fn correct_memory(&self, _: i64, _: &str) -> Res<()> {
        Ok(())
    }
    fn refresh(&self) -> Res<()> {
        Ok(())
    }
    fn recheck(&self) -> Res<()> {
        Ok(())
    }
    fn follow(&self, _: &str) -> Res<()> {
        Ok(())
    }
}

#[gpui_kit::test]
fn start_submits_current_box_after_each_workflow(cx: &mut TestAppContext) {
    for workflow in ["adopt", "github", "template"] {
        let requests = Rc::new(RefCell::new(Vec::new()));
        let mut state = demo::state();
        state.backend = Some(Box::new(RecordingBackend(requests.clone())));
        let folder =
            std::env::temp_dir().join(format!("axiom-composer-{}-{workflow}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let index = state.current.unwrap();
        state.runs[index].cwd = Some(folder.clone());
        state.ux.composer_prefill = Some("  original wish  ".into());
        state.ux.seams.optimizer = Some(Arc::new(FakeOptimizer::new(vec![Ok(proposal())])));
        state.ux.seams.github = Some(Arc::new(FakeGh::new(vec![gh_success()])));
        let (window, _) = open(cx, Lang::En, state);
        match workflow {
            "adopt" => {
                click(cx, window, "optimizer-run");
                wait_for(cx, window, "optimizer-diff");
                click(cx, window, "optimizer-adopt");
            }
            "github" => {
                click(cx, window, "github-import");
                set_github_reference(cx, window, "acme/repo#42");
                click(cx, window, "github-import-go");
                for _ in 0..100 {
                    ux_support::capture(cx, window);
                    if value(cx, window, "composer-wish").contains("Issue title") {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(value(cx, window, "composer-wish").contains("Issue title"));
            }
            _ => {
                click(cx, window, "wish-templates");
                click(cx, window, "fix-bug");
                click(cx, window, "ask-confirm");
            }
        }
        let box_text = value(cx, window, "composer-wish");
        assert!(!box_text.trim().is_empty());
        for _ in 0..200 {
            ux_support::capture(cx, window);
            let enabled = cx
                .update_window(window, |_, w, _| {
                    w.elements().iter().any(|e| {
                        e.path().contains(&"composer-start".into()) && e.disabled() == Some(false)
                    })
                })
                .unwrap();
            if enabled {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        click(cx, window, "composer-start");
        assert_eq!(
            requests.borrow().len(),
            1,
            "{workflow}: start did not reach backend"
        );
        assert_eq!(requests.borrow()[0].wish, box_text.trim(), "{workflow}");
        std::fs::remove_dir(&folder).unwrap();
    }
}

#[gpui_kit::test]
fn advanced_research_launch_omits_legacy_budgets(cx: &mut TestAppContext) {
    let requests = Rc::new(RefCell::new(Vec::new()));
    let folder = tempfile::tempdir().unwrap();
    let mut state = demo::state();
    state.backend = Some(Box::new(RecordingBackend(requests.clone())));
    state.runs[state.current.unwrap()].cwd = Some(folder.path().to_owned());
    state.ux.composer_prefill = Some("Research this project".into());
    let (window, _) = open(cx, Lang::En, state);
    cx.update(|cx| {
        axiom::desktop::Store::edit(cx, |settings| {
            settings.council_budgets.rounds = "7".into();
            settings.council_budgets.fable = "invalid legacy cap".into();
        });
    });
    click(cx, window, "composer-research-switch");
    for _ in 0..200 {
        ux_support::capture(cx, window);
        if cx.update_window(window, |_, w, _| w.find("composer-start").disabled())
            .unwrap() == Some(false)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    click(cx, window, "composer-start");
    let requests = requests.borrow();
    assert_eq!(requests.len(), 1, "advanced research Start must reach the backend");
    assert!(requests[0].advanced_research, "the request must enable advanced research");
    assert_eq!(requests[0].council_budgets, None,
        "the live service must receive advanced research without a legacy budget payload");
}

#[gpui_kit::test]
fn other_mode_choices_close_composer_and_wish_stays(cx: &mut TestAppContext) {
    for (id, page) in [("mode-quick", Page::QuickTask), ("mode-plaza", Page::Plaza)] {
        let (window, state) = open(cx, Lang::En, demo::state());
        set(cx, window, "composer-wish", "carry this");
        click(cx, window, "mode-wish");
        assert!(state.read_with(cx, |s, _| s.composing));
        assert_eq!(value(cx, window, "composer-wish"), "carry this");
        click(cx, window, id);
        assert_eq!(state.read_with(cx, |s, _| s.ux.page.clone()), Some(page));
        assert!(!state.read_with(cx, |s, _| s.composing));
    }
}

#[gpui_kit::test]
fn blank_wish_disables_optimizer(cx: &mut TestAppContext) {
    let optimizer = Arc::new(FakeOptimizer::new(vec![Ok(proposal())]));
    let mut state = demo::state();
    state.ux.seams.optimizer = Some(optimizer.clone());
    let (window, _) = open(cx, Lang::En, state);
    set(cx, window, "composer-wish", "   ");
    let disabled = cx
        .update_window(window, |_, w, _| {
            w.elements()
                .iter()
                .any(|e| e.path().contains(&"optimizer-run".into()) && e.disabled() == Some(true))
        })
        .unwrap();
    assert!(disabled);
    click(cx, window, "optimizer-run");
    assert_eq!(optimizer.calls(), 0);
}
