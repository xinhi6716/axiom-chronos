use super::{
    background::{clipped, open_session, TOAST_MESSAGE_CHARS},
    blocking_check, held_scene, pages, record_change, run_alerts, slot, Shell,
};
use crate::desktop::{
    composer::Composer,
    control::{ask, Ask},
    doctor::{self, DoctorView},
    i18n::{fill, tr, Lang, Table},
    launch::Launch,
    memory::MemoryView,
    mini,
    model::*,
    motion::{self, Curve, Pace, Tween},
    palette::{self, Command, NewWish, OpenPalette, Overlay, Palette, PaletteEvent, ShowShortcuts, Target},
    quota,
    run_view::RunView,
    settings::{self, FocusPanel, LanguageChoice, SettingPrior, ThemeChoice, WindowMode},
    theme,
    usage::UsageView,
    wishes::WishesView,
};
use gpui_kit::component::{
    button::Button, notification::{Notification, NotificationType}, ActiveTheme as _, WindowExt as _,
};
use gpui_kit::*;
use std::{cell::Cell, collections::{HashMap, HashSet}, rc::Rc, time::{Duration, Instant}};

use crate::desktop::{components::panel::PanelState, data::faults::Fault, model::FeedStatus};

pub(super) fn panel_state(feed: &FeedStatus, fault: Option<&Fault>, slow_elapsed: bool, now_ms: i64) -> PanelState {
    match fault {
        Some(Fault::Slow { .. }) if !slow_elapsed => return PanelState::Loading,
        Some(Fault::Corrupt) => return PanelState::Corrupt { reason: "injected corrupt".into() },
        Some(Fault::Missing) => return PanelState::Empty,
        Some(Fault::Stale { age_ms }) => return PanelState::Stale { since_ms: now_ms.saturating_sub(*age_ms) },
        Some(Fault::Offline) => return PanelState::Offline { reason: "injected offline".into() },
        _ => {}
    }
    if let Some((message, _)) = &feed.error {
        PanelState::Failed { reason: message.to_string() }
    } else if feed.loaded {
        PanelState::Ready
    } else {
        PanelState::Loading
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;
    use crate::desktop::components::panel::copy;
    use crate::desktop::i18n::Lang;
    use std::prelude::v1::test;
    use std::time::SystemTime;

    #[test]
    fn faults_and_feed_state_map_to_panel_states() {
        let ready = FeedStatus { loaded: true, error: None };
        for (fault, expected) in [
            (Fault::Slow { ms: 100 }, PanelState::Loading),
            (Fault::Corrupt, PanelState::Corrupt { reason: "injected corrupt".into() }),
            (Fault::Missing, PanelState::Empty),
            (Fault::Stale { age_ms: 40 }, PanelState::Stale { since_ms: 960 }),
            (Fault::Offline, PanelState::Offline { reason: "injected offline".into() }),
            (Fault::Panic, PanelState::Ready),
        ] {
            assert_eq!(panel_state(&ready, Some(&fault), false, 1000), expected);
        }
        assert_eq!(panel_state(&ready, Some(&Fault::Slow { ms: 100 }), true, 1000), PanelState::Ready);
        assert_eq!(panel_state(&ready, None, false, 1000), PanelState::Ready);
        assert_eq!(copy(Lang::En, &panel_state(&ready, None, false, 1000)), None);
        assert_eq!(panel_state(&FeedStatus::default(), None, false, 1000), PanelState::Loading);
        let failed = FeedStatus { loaded: true, error: Some(("failed".into(), SystemTime::now())) };
        assert_eq!(panel_state(&failed, None, false, 1000), PanelState::Failed { reason: "failed".into() });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    pub open_mini: bool,
    pub close_mini: bool,
    pub reopen_mini: bool,
    pub minimize_main: bool,
    pub restore_main: bool,
    pub force_run: bool,
}

pub(super) fn plan(applied: WindowMode, wanted: WindowMode, applied_on_top: bool, wanted_on_top: bool, mini_open: bool) -> Plan {
    let entering = wanted == WindowMode::Mini && !mini_open;
    let leaving = applied == WindowMode::Mini && wanted != WindowMode::Mini;
    Plan {
        open_mini: entering,
        close_mini: leaving,
        reopen_mini: wanted == WindowMode::Mini && mini_open && applied_on_top != wanted_on_top,
        minimize_main: entering,
        restore_main: leaving,
        force_run: applied != wanted && matches!(wanted, WindowMode::Focus(_)),
    }
}

pub(super) fn mode_after(command: &Command, current: WindowMode, _last_panel: FocusPanel) -> Option<WindowMode> {
    match command {
        Command::Focus(panel) => Some(current.toggle_focus(*panel)),
        Command::FullWindow => Some(WindowMode::Full),
        Command::Mini => Some(current.toggle_mini()),
        _ => None,
    }
}

pub(super) fn after_key_focus(current: WindowMode, last_panel: FocusPanel) -> WindowMode {
    if matches!(current, WindowMode::Focus(_)) { WindowMode::Full } else { WindowMode::Focus(last_panel) }
}
pub(super) fn after_key_mini(current: WindowMode) -> WindowMode { current.toggle_mini() }

#[derive(Debug, PartialEq)]
pub(super) enum UndoStep { Memory { id: i64, prior: MemoryPrior }, Setting(SettingPrior), Nothing }
pub(super) fn undo_step(u: Option<Undoable>) -> UndoStep {
    match u {
        Some(Undoable::Memory { id, prior }) => UndoStep::Memory { id, prior },
        Some(Undoable::Setting(prior)) => UndoStep::Setting(prior),
        None => UndoStep::Nothing,
    }
}
pub(super) fn should_record(prior: &SettingPrior, now: &SettingPrior) -> bool { prior != now }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Startup { MainOnly, MiniOnly }
pub(super) fn startup_windows(ephemeral: bool, mode: WindowMode) -> Startup {
    if ephemeral && mode == WindowMode::Mini { Startup::MiniOnly } else { Startup::MainOnly }
}

pub(super) const T: Table = &[
    ("You can't make a wish yet", "還不能許願"),
    ("{}: {}", "{}：{}"),
    ("Open Settings", "開啟設定"),
    ("Stop this wish?", "要停止這個願望嗎？"),
    ("It can be resumed later.", "之後可以接續。"),
    ("Keep running", "繼續執行"),
    (
        "Not connected to the engine, so nothing was sent.",
        "沒有連上引擎，所以沒有送出任何指令。",
    ),
    ("The mini window could not open", "無法開啟迷你視窗"),
];

const MODE_APPLY_DELAY_MS: u64 = 50;
const SCENE_DELAY_MS: u64 = 400;
const SCENE_FREEZE_DELAY_MS: u64 = 300;
struct SetupToast;

/// Sends a stop or resume for the run on screen; without an engine, says that nothing was sent.
fn command_or_report(
    state: &mut AppState,
    action: crate::desktop::model::Action,
    offline: &'static str,
    cx: &mut Context<AppState>,
) {
    let session = state.run().map(|run| run.session.clone());
    if state.backend.is_none() {
        state.report(action, session, offline);
        cx.notify();
        return;
    }
    match action {
        crate::desktop::model::Action::Stop => state.stop_current(cx),
        _ => state.resume_current(None, cx),
    }
}

impl Shell {
    pub fn new(
        state: Entity<AppState>,
        may_flash: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // ux: begin startup
        state.update(cx, |state, cx| {
            doctor::extreme::install_policy(state, cx)
        });
        if let Some(bg) = state.read(cx).ux.seams.background.clone() {
            let _ = bg.reattach();
        }
        // ux: end
        let mut seen = HashMap::new();
        run_alerts(&mut seen, &state.read(cx).runs);
        let subscriptions = vec![
            cx.observe_in(&state, window, |this, _, window, cx| {
                this.state_changed(window, cx)
            }),
            cx.observe_global_in::<settings::Store>(window, |this, window, cx| {
                this.apply_wanted(window, cx)
            }),
            cx.observe_window_bounds(window, |_, window, cx| {
                settings::remember_window(window.window_bounds(), cx);
            }),
            cx.observe_window_appearance(window, |_, window, cx| {
                settings::system_appearance_changed(window, cx);
            }),
        ];
        // The window-wide keys come from the shortcut table, so the overlay can never disagree with them.
        cx.bind_keys(palette::global_bindings());
        cx.bind_keys([pages::page_escape_binding()]);
        Self::on_global::<NewWish>(window, cx, Self::new_wish);
        Self::on_global::<OpenPalette>(window, cx, Self::toggle_palette);
        Self::on_global::<ShowShortcuts>(window, cx, Self::toggle_shortcuts);
        Self::on_global::<palette::Undo>(window, cx, Self::undo);
        Self::on_global::<palette::ToggleFocus>(window, cx, Self::toggle_focus);
        Self::on_global::<palette::ToggleMini>(window, cx, Self::toggle_mini);
        Self::on_global::<palette::ToggleDensity>(window, cx, Self::toggle_density);
        let palette = cx.new(|cx| Palette::new(state.clone(), window, cx));
        let focus = cx.focus_handle();
        let mut subscriptions = subscriptions;
        subscriptions.extend(motion::watch_window(window, cx));
        subscriptions.push(cx.subscribe_in(
            &palette,
            window,
            |this, _, event: &PaletteEvent, window, cx| {
                let PaletteEvent::Chose(target) = event;
                this.go_to(target.clone(), window, cx);
            },
        ));
        let shell = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            shell
                .update(cx, |shell, cx| shell.should_close(window, cx))
                .unwrap_or(true)
        });
        // Also consume a request already present before the first observation.
        if state.read(cx).feeds.quit_requested {
            cx.spawn_in(window, async move |this, cx| {
                let _ = this.update_in(cx, |this, window, cx| this.show_requested_quit(window, cx));
            })
            .detach();
        }
        let scene = state.read(cx).scene.clone();
        let shown = state.read(cx).view;
        let mut glows = motion::Glows::new(Pace::Glow);
        glows.set(&slot(shown), 1.0, motion::now(cx), true);
        let prefs = settings::Store::current(cx);
        let initial_mode = prefs.mode;
        let initial_on_top = prefs.mini_on_top;
        if initial_mode != WindowMode::Full {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(MODE_APPLY_DELAY_MS))
                    .await;
                let _ = this.update_in(cx, |this, window, cx| this.apply_wanted(window, cx));
            })
            .detach();
        }
        if let Some(scene) = scene {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(SCENE_DELAY_MS))
                    .await;
                let _ = this.update_in(cx, |this, window, cx| this.play_scene(&scene, window, cx));
            })
            .detach();
        }
        let shell = Self {
            run: cx.new(|cx| RunView::new(state.clone(), window, cx)),
            wishes: cx.new(|cx| WishesView::new(state.clone(), window, cx)),
            memory: cx.new(|cx| MemoryView::new(state.clone(), window, cx)),
            usage: cx.new(|cx| UsageView::new(state.clone(), window, cx)),
            doctor: cx.new(|cx| DoctorView::new(state.clone(), window, cx)),
            composer: cx.new(|cx| Composer::new(state.clone(), window, cx)),
            palette,
            // ux: begin page host
            page_view: None,
            // ux: end
            state,
            may_flash,
            seen,
            toasts: HashSet::new(),
            viewing: None,
            asking_close: false,
            stopping: false,
            stop_deadline: None,
            errors_shown: 0,
            focus,
            launch: Launch::none(),
            rail_portrait: Rc::new(Cell::new(None)),
            shown,
            panel_panics: HashSet::new(),
            panel_faults: HashMap::new(),
            panel_slow: HashMap::new(),
            panel_slow_generation: 0,
            leaving: None,
            switch: Tween::rest(1.0, Pace::Screen, Curve::EaseOut),
            glows,
            rail_focus: std::array::from_fn(|_| cx.focus_handle()),
            ticker: quota::Ticker::new(),
            hovered: None,
            applied_mode: WindowMode::Full,
            applied_on_top: initial_on_top,
            mini: None,
            last_panel: match initial_mode {
                WindowMode::Focus(panel) => panel,
                _ => FocusPanel::Graph,
            },
            _subscriptions: subscriptions,
        };
        if window.focused(cx).is_none() {
            shell.focus.focus(window, cx);
        }
        shell
    }

    pub(super) fn apply_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Keep the confirmation visible until it is dismissed, then apply the saved mode.
        if self.asking_close || self.state.read(cx).feeds.quit_requested {
            return;
        }
        let prefs = settings::Store::current(cx).clone();
        let plan = plan(
            self.applied_mode,
            prefs.mode,
            self.applied_on_top,
            prefs.mini_on_top,
            self.mini.is_some(),
        );
        if theme::density(cx) != prefs.density {
            theme::set_density(prefs.density, cx);
        }
        if let WindowMode::Focus(panel) = prefs.mode {
            self.last_panel = panel;
        }
        if plan.close_mini || plan.reopen_mini {
            if let Some(handle) = self.mini.take() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        if plan.open_mini || plan.reopen_mini {
            match mini::open_mini(self.state.clone(), prefs.mini_on_top, cx) {
                Ok(handle) => self.mini = Some(handle),
                Err(error) => {
                    self.applied_mode = WindowMode::Full;
                    settings::set_mode(WindowMode::Full, cx);
                    // gpui's Windows activate() restores minimized windows with SW_RESTORE.
                    window.activate_window();
                    self.state.update(cx, |state, cx| {
                        state.report(
                            crate::desktop::model::Action::ReadData,
                            None,
                            format!("mini window: {error}"),
                        );
                        cx.notify();
                    });
                    return;
                }
            }
        }
        if plan.minimize_main {
            window.minimize_window();
        }
        if plan.restore_main {
            // gpui's Windows activate() restores minimized windows with SW_RESTORE.
            window.activate_window();
        }
        if plan.force_run {
            self.state
                .update(cx, |state, cx| state.set_view(Screen::Run, cx));
        }
        self.applied_mode = prefs.mode;
        self.applied_on_top = prefs.mini_on_top;
        cx.notify();
    }

    fn set_mode(&mut self, mode: WindowMode, cx: &mut Context<Self>) {
        let prior = settings::set_mode(mode, cx);
        if let SettingPrior::Mode(WindowMode::Focus(panel)) = prior {
            self.last_panel = panel;
        }
        if let WindowMode::Focus(panel) = mode {
            self.last_panel = panel;
        }
        record_change(&self.state, prior, SettingPrior::Mode(mode), cx);
    }

    fn toggle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open(window, cx) {
            return;
        }
        let mode = after_key_focus(settings::Store::current(cx).mode, self.last_panel);
        self.set_mode(mode, cx);
    }
    fn toggle_mini(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open(window, cx) {
            return;
        }
        let mode = after_key_mini(settings::Store::current(cx).mode);
        self.set_mode(mode, cx);
    }
    fn toggle_density(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open(window, cx) {
            return;
        }
        let density = match theme::density(cx) {
            theme::Density::Comfortable => theme::Density::Dense,
            theme::Density::Dense => theme::Density::Comfortable,
        };
        let prior = settings::set_density(density, cx);
        record_change(&self.state, prior, SettingPrior::Density(density), cx);
    }
    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open(window, cx) || self.palette.read(cx).overlay() != Overlay::Closed {
            return;
        }
        let undo = self.state.update(cx, |state, _| state.take_undo());
        match undo_step(undo) {
            UndoStep::Memory { id, prior } => self
                .state
                .update(cx, |state, cx| state.undo_memory(id, prior, cx)),
            UndoStep::Setting(prior) => settings::restore(prior, &self.state, window, cx),
            UndoStep::Nothing => (),
        }
    }

    /// Runs `act` when the window-wide action `A` fires.
    fn on_global<A: gpui_kit::Action>(
        window: &mut Window,
        cx: &mut Context<Self>,
        act: fn(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        let (shell, handle) = (cx.weak_entity(), window.window_handle());
        App::on_action(cx, move |_: &A, cx: &mut App| {
            // A key press runs inside the window's own update, which cannot be re-entered.
            let shell = shell.clone();
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
                });
            });
        });
    }

    /// A dialog or the New wish form has the keyboard; window-wide overlays wait for it.
    pub(super) fn dialog_open(&self, window: &mut Window, cx: &mut App) -> bool {
        window.has_active_dialog(cx) || window.has_active_sheet(cx) || self.state.read(cx).composing
    }

    pub(super) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open(window, cx) {
            return;
        }
        self.palette
            .update(cx, |palette, cx| match palette.overlay() {
                Overlay::Search => palette.close(window, cx),
                _ => palette.open(window, cx),
            });
    }

    fn toggle_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open(window, cx) {
            return;
        }
        self.palette
            .update(cx, |palette, cx| match palette.overlay() {
                Overlay::Shortcuts => palette.close(window, cx),
                _ => palette.show_shortcuts(window, cx),
            });
    }

    /// Opens a run and selects something in it, found by id so a refresh in between does not
    /// change what is selected.
    fn open_at(
        &mut self,
        session: &SharedString,
        select: impl FnOnce(&Run) -> Selection,
        cx: &mut Context<Self>,
    ) {
        self.state.update(cx, |state, cx| {
            let Some(index) = state.runs.iter().position(|run| run.session == *session) else {
                return;
            };
            let selection = select(&state.runs[index]);
            state.open_run(index, cx);
            state.select(selection, cx);
        });
    }

    /// Where a palette result leads.
    fn go_to(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Command(command) => self.run_command(command, window, cx),
            Target::Run(session) => open_session(&self.state, &session, cx),
            Target::Goal(session, id) => self.open_at(
                &session,
                |run| {
                    let lead = run
                        .goals
                        .iter()
                        .find(|goal| goal.id == id)
                        .and_then(|goal| palette::goal_lead(run, goal));
                    lead.map_or(Selection::None, Selection::Module)
                },
                cx,
            ),
            Target::Module(session, id) => self.open_at(
                &session,
                |run| {
                    run.modules
                        .iter()
                        .position(|m| m.id == id)
                        .map_or(Selection::None, Selection::Module)
                },
                cx,
            ),
            Target::Unit(session, id) => self.open_at(
                &session,
                |run| {
                    run.units
                        .iter()
                        .position(|u| u.id == id)
                        .map_or(Selection::None, Selection::Unit)
                },
                cx,
            ),
            Target::Memory(id) => {
                self.state
                    .update(cx, |state, cx| state.set_view(Screen::Memory, cx));
                self.memory
                    .update(cx, |memory, cx| memory.reveal(id, window, cx));
            }
        }
    }

    fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::NewWish => self.new_wish(window, cx),
            Command::Open(screen) => self.state.update(cx, |state, cx| {
                state.close_page(cx);
                state.set_view(screen, cx)
            }),
            Command::ToggleTheme => {
                let choice = if cx.theme().is_dark() {
                    ThemeChoice::Light
                } else {
                    ThemeChoice::Dark
                };
                settings::set_theme(choice, window, cx);
            }
            Command::ToggleLanguage => {
                let choice = if *cx.global::<Lang>() == Lang::En {
                    LanguageChoice::ZhTw
                } else {
                    LanguageChoice::English
                };
                settings::set_language(choice, window, cx);
            }
            Command::Stop => {
                let state = self.state.clone();
                let offline = tr(cx, T, "Not connected to the engine, so nothing was sent.");
                ask(
                    Ask {
                        title: tr(cx, T, "Stop this wish?"),
                        detail: tr(cx, T, "It can be resumed later."),
                        confirm: tr(cx, &[], "Stop"),
                        back: tr(cx, T, "Keep running"),
                        danger: true,
                        focus_confirm: false,
                    },
                    window,
                    cx,
                    move |_, cx| {
                        state.update(cx, |state, cx| {
                            command_or_report(state, crate::desktop::model::Action::Stop, offline, cx)
                        })
                    },
                );
            }
            Command::Resume => {
                let offline = tr(cx, T, "Not connected to the engine, so nothing was sent.");
                self.state.update(cx, |state, cx| {
                    command_or_report(state, crate::desktop::model::Action::Resume, offline, cx)
                });
            }
            Command::Shortcuts => self
                .palette
                .update(cx, |palette, cx| palette.show_shortcuts(window, cx)),
            Command::Focus(_) | Command::FullWindow | Command::Mini => {
                if let Some(mode) =
                    mode_after(&command, settings::Store::current(cx).mode, self.last_panel)
                {
                    self.set_mode(mode, cx);
                }
            }
            Command::ToggleDensity => self.toggle_density(window, cx),
            Command::ToggleOnTop => {
                let on = !settings::Store::current(cx).mini_on_top;
                let prior = settings::set_mini_on_top(on, cx);
                record_change(&self.state, prior, SettingPrior::MiniOnTop(on), cx);
            }
            Command::Undo => self.undo(window, cx),
            // ux: begin commands
            // --- research workspace (phase 9) ---
            Command::Research => self
                .state
                .update(cx, |s, cx| s.open_page(crate::desktop::ux::Page::Research, cx)),
            // --- end research workspace (phase 9) ---
            Command::Storage => self
                .state
                .update(cx, |s, cx| s.open_page(crate::desktop::ux::Page::Storage, cx)),
            Command::Chat | Command::QuickTask | Command::Plaza => {
                use crate::desktop::ux::seams::ModeKind;
                let mode = match command {
                    Command::Chat => ModeKind::Chat,
                    Command::QuickTask => ModeKind::QuickTask,
                    _ => ModeKind::Plaza,
                };
                self.state.update(cx, |s, cx| {
                    s.ux.composer_prefill = None;
                    s.open_mode(mode, None, cx);
                });
            }
            Command::UsageForWish => self.state.update(cx, |s, cx| {
                let wish = s
                    .run()
                    .map(|r| s.ux.wish_ids.get(&r.session).unwrap_or(&r.session).clone());
                s.close_page(cx);
                s.show_usage_for(wish, cx);
            }),
            Command::CompareUsage => self.state.update(cx, |s, cx| {
                let mut ids = s.ux.usage_sessions.iter().map(|u| u.wish.clone());
                if let Some(first) = ids.next() {
                    if let Some(second) = ids.find(|id| id != &first) {
                        settings::Store::edit(cx, |prefs| {
                            prefs.ux.usage_wish = Some(first.to_string());
                            prefs.ux.usage_compare = Some(second.to_string());
                        });
                    }
                }
                s.close_page(cx);
                s.set_view(Screen::Usage, cx);
            }),
            Command::MarkAllRead => self.state.update(cx, |s, cx| s.mark_all_read(cx)),
            Command::ExtremeOn | Command::ExtremeOff => self
                .state
                .update(cx, |s, cx| s.set_extreme(command == Command::ExtremeOn, cx)),
            // ux: end
        }
    }

    pub(super) fn new_wish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette
            .update(cx, |palette, cx| palette.close(window, cx));
        if self.dialog_open(window, cx) {
            return;
        }
        let blocked = blocking_check(&self.state.read(cx).checks)
            .map(|check| (check.name.clone(), check.detail.clone()));
        let Some((name, detail)) = blocked else {
            self.state
                .update(cx, |state, cx| state.set_composing(true, cx));
            return;
        };
        let (state, open_settings) = (self.state.clone(), tr(cx, T, "Open Settings"));
        window.push_notification(
            Notification::new()
                .id::<SetupToast>()
                .with_type(NotificationType::Warning)
                .title(tr(cx, T, "You can't make a wish yet"))
                .message(clipped(
                    &fill(tr(cx, T, "{}: {}"), &[&name, &detail]),
                    TOAST_MESSAGE_CHARS,
                ))
                .action(move |_, _, cx| {
                    let state = state.clone();
                    Button::new("open-settings")
                        .label(open_settings)
                        .on_click(cx.listener(move |note, _, window, cx| {
                            state.update(cx, |state, cx| state.set_view(Screen::Doctor, cx));
                            note.dismiss(window, cx);
                        }))
                }),
            cx,
        );
    }

    /// Holds a demo transition at a particular moment after the first render.
    fn hold_transition(
        &mut self,
        what: &str,
        ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = Instant::now();
        motion::freeze(start, cx);
        match what {
            "switch" => self
                .state
                .update(cx, |state, cx| state.set_view(Screen::Wishes, cx)),
            "palette" => self.palette.update(cx, |palette, cx| {
                palette.open(window, cx);
                palette.type_query("read", window, cx);
            }),
            "palette-close" => {
                self.palette.update(cx, |palette, cx| {
                    palette.open(window, cx);
                    palette.type_query("read", window, cx);
                });
                // Opened long enough ago to be settled, closing now.
                motion::freeze(start + Pace::Open.duration() * 2, cx);
                self.palette
                    .update(cx, |palette, cx| palette.close(window, cx));
            }
            "progress" => self.state.update(cx, |state, cx| {
                if let Some(run) = state.current.and_then(|i| state.runs.get_mut(i)) {
                    crate::desktop::demo::advance(run);
                }
                cx.notify();
            }),
            _ => return,
        }
        let held = motion::now(cx) + Duration::from_millis(ms);
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SCENE_FREEZE_DELAY_MS))
                .await;
            let _ = cx.update(|_, cx| motion::freeze(held, cx));
        })
        .detach();
    }

    fn play_scene(&mut self, scene: &str, window: &mut Window, cx: &mut Context<Self>) {
        // `launch-at-<ms>` is held from the very start, before this runs.
        if let Some((what, ms)) = held_scene(scene).filter(|(what, _)| *what != "launch") {
            self.hold_transition(what, ms, window, cx);
            return;
        }
        match scene {
            "close-confirm" | "close-stop" => self.finish_close(window, cx),
            "rail-focus" => window.focus_next(cx),
            "needs-you" => self.state.update(cx, |state, cx| {
                state.runs[0].status = RunStatus::Blocked;
                state.runs[0].needs = vec![Need {
                    kind: NeedKind::Blocked,
                    title: "causal 模組的審查有重大問題，需要你決定".into(),
                    note: "Review failed twice. Decide whether to drop the module.".into(),
                }];
                state.runs[1].status = RunStatus::Done;
                state.runs[2].status = RunStatus::Waiting;
                state.runs[2].needs = vec![Need {
                    kind: NeedKind::Waiting,
                    title: "Background batch running".into(),
                    note: "Progress in reports/progress.json.".into(),
                }];
                cx.notify();
            }),
            "checks-failed" => self.state.update(cx, |state, cx| {
                state.checks[0].status = CheckStatus::Fail;
                state.checks[0].detail = "not on PATH".into();
                state.checks[1].status = CheckStatus::Fail;
                state.checks[1].detail = "not signed in: run `codex login`".into();
                cx.notify();
            }),
            "palette" => self.palette.update(cx, |palette, cx| {
                palette.open(window, cx);
                palette.type_query("read", window, cx);
            }),
            "palette-empty" => self
                .palette
                .update(cx, |palette, cx| palette.open(window, cx)),
            "palette-none" => self.palette.update(cx, |palette, cx| {
                palette.open(window, cx);
                palette.type_query("qqzz", window, cx);
            }),
            "shortcuts" => self.toggle_shortcuts(window, cx),
            // Types a query and presses Enter, to show where a result leads.
            jump if jump.starts_with("palette-go-") => {
                let query = jump["palette-go-".len()..].replace('_', " ");
                let query = if query == "d10 scorer" {
                    "d10_scorer".to_owned()
                } else {
                    query
                };
                self.palette.update(cx, |palette, cx| {
                    palette.open(window, cx);
                    palette.type_query(&query, window, cx);
                    palette.choose_selected(window, cx);
                });
            }
            "version-mismatch" => self.state.update(cx, |state, cx| {
                state.checks.push(Check {
                    name: "plugin".into(),
                    status: CheckStatus::Ok,
                    detail: "0.9.4".into(),
                });
                cx.notify();
            }),
            _ => {}
        }
    }
}
