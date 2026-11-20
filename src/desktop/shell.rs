//! The window frame, navigation rail, and active screen.
mod background;
mod logic;
mod modes;
mod pages;

use background::{needs_user, run_alerts};
#[cfg(test)]
pub(crate) use background::{
    close_plan_for, running_here, service_backed, stop_complete, stop_step, AlertKind, ClosePlan,
    RunAlert, StopStep,
};

use super::components::panel::{Panel, PanelState as SurfaceState};
use super::data::faults::{self, Fault};
use super::i18n::{fill, tr, Table};
use super::launch::{self, Launch, Square};
use super::model::*;
use super::motion::{self, mix, Driver, Tween};
use super::ornament::Emblem;
use super::palette::{self, NewWish, Overlay, Palette};
use super::settings::{self, FocusPanel, SettingPrior, WindowMode};
use super::theme::{self, Step, Tokened as _, Tokens, TypeSize};
use super::ux::Page;
use super::{
    composer::Composer, doctor::DoctorView, memory::MemoryView, ornament, quota,
    run_view::RunView, usage::UsageView, wishes::WishesView,
};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Placement, Selectable as _, StyledExt as _,
    TitleBar,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

const T: Table = &[
    ("What the current wish is doing", "目前的願望進行到哪裡"),
    ("Every wish, newest first", "所有願望，最新的在前"),
    (
        "Every wish, newest first. {} need you.",
        "所有願望，最新的在前。其中 {} 個需要你。",
    ),
    (
        "What Chronos remembers between wishes",
        "Chronos 在願望之間記住的事",
    ),
    ("Cost and context by wish", "每個願望的花費與內容量"),
    ("Environment checks and preferences", "環境檢查與偏好設定"),
    ("Research", "研究"),
    ("{} not ready", "{} 尚未就緒"),
    ("{}: {}", "{}：{}"),
    ("Search", "搜尋"),
    (
        "Search wishes, goals, modules, units and memory, or run a command",
        "搜尋願望、目標、模組、單元與記憶，或執行指令",
    ),
];

pub(super) fn start_mini_only(ephemeral: bool, mode: WindowMode, confirm_quit: bool) -> bool {
    !confirm_quit && logic::startup_windows(ephemeral, mode) == logic::Startup::MiniOnly
}

pub(super) fn record_change(
    state: &Entity<AppState>,
    prior: SettingPrior,
    now: SettingPrior,
    cx: &mut App,
) {
    if logic::should_record(&prior, &now) {
        state.update(cx, |state, _| state.record_undo(Undoable::Setting(prior)));
    }
}

const BADGE_TOP: f32 = -6.0;
const BADGE_RIGHT: f32 = -9.0;
const BADGE_HEIGHT: f32 = 15.0;
const BADGE_PADDING: f32 = 3.0;
const RAIL_ITEM_WIDTH: f32 = 64.0;
const RAIL_ITEM_HEIGHT: f32 = 52.0;
const ADD_ICON_SIZE: f32 = 18.0;
const NEW_WISH_WIDTH: f32 = 68.0;
const SEARCH_HEIGHT: f32 = 26.0;
const SEARCH_ICON_SIZE: f32 = 13.0;
const STRIP_DIVIDER_HEIGHT: f32 = 12.0;
const STRIP_DOT_SIZE: f32 = 6.0;
const RAIL_WIDTH: f32 = 80.0;
const RAIL_DIVIDER_WIDTH: f32 = 60.0;
const VISIBLE: f32 = 1.0;

/// How far a new screen drifts up into place as it crossfades in.
const SCREEN_DRIFT: f32 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Chrome {
    rail: bool,
    title_extras: bool,
    strip: bool,
    force_run: bool,
}

pub(super) fn chrome(mode: WindowMode) -> Chrome {
    let focus = matches!(mode, WindowMode::Focus(_));
    Chrome {
        rail: !focus,
        title_extras: !focus,
        strip: true,
        force_run: focus,
    }
}

/// The rail's screens, in order.
const SCREENS: [Screen; 5] = [
    Screen::Run,
    Screen::Wishes,
    Screen::Memory,
    Screen::Usage,
    Screen::Doctor,
];

const RAIL_SLOTS: usize = SCREENS.len() + 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RailTarget {
    Screen(Screen),
    Research,
}

impl RailTarget {
    fn slot(self) -> usize {
        match self {
            Self::Screen(screen) => slot(screen),
            Self::Research => SCREENS.len(),
        }
    }
}

fn slot(screen: Screen) -> usize {
    SCREENS.iter().position(|s| *s == screen).unwrap_or(0)
}

/// Splits a demo scene into an action and a hold time.
pub fn held_scene(scene: &str) -> Option<(&str, u64)> {
    let (what, ms) = scene.rsplit_once("-at-")?;
    Some((what, ms.parse().ok()?))
}

/// The first required check that failed. Optional tools report a warning and never block.
pub fn blocking_check(checks: &[Check]) -> Option<&Check> {
    checks
        .iter()
        .find(|check| check.status == CheckStatus::Fail)
}

/// A count that stays legible in both themes, which the kit's white-on-color badge does not.
fn count_badge(count: usize, t: &Tokens, d: theme::Density) -> impl IntoElement {
    h_flex()
        .absolute()
        .top(px(BADGE_TOP))
        .right(px(BADGE_RIGHT))
        .h(px(BADGE_HEIGHT))
        .min_w(px(BADGE_HEIGHT))
        .px(px(BADGE_PADDING))
        .justify_center()
        .rounded_full()
        .bg(t.fail)
        .border_1()
        .border_color(t.surface)
        .text_size(theme::font(d, TypeSize::Caption))
        .font_semibold()
        .text_color(t.canvas)
        .child(if count > 9 {
            "9+".to_string()
        } else {
            count.to_string()
        })
}

pub struct Shell {
    state: Entity<AppState>,
    // ux: begin page host
    page_view: Option<(super::ux::Page, AnyView)>,
    // ux: end
    run: Entity<RunView>,
    wishes: Entity<WishesView>,
    memory: Entity<MemoryView>,
    usage: Entity<UsageView>,
    doctor: Entity<DoctorView>,
    composer: Entity<Composer>,
    palette: Entity<Palette>,
    may_flash: bool,
    seen: HashMap<SharedString, RunStatus>,
    toasts: HashSet<SharedString>,
    viewing: Option<SharedString>,
    asking_close: bool,
    stopping: bool,
    stop_deadline: Option<Task<()>>,
    /// The newest entry of `AppState::errors` already shown.
    errors_shown: u64,
    /// Holds the keyboard when nothing else does, so window-wide keys see a key context; `?`
    /// is bound outside text boxes, which needs one.
    focus: FocusHandle,
    /// The opening ritual, while it plays.
    launch: Launch,
    /// Where the rail's portrait was last drawn, so the launch's keeper can land on it.
    rail_portrait: Rc<Cell<Option<Square>>>,
    /// The screen last drawn, the one a switch is leaving, and how far the switch has come.
    shown: Screen,
    // Keep a fault result visible after injection ends until its retry is clicked.
    panel_panics: HashSet<&'static str>,
    panel_faults: HashMap<&'static str, SurfaceState>,
    // The generation prevents an obsolete slow-fault timer from completing a newer one.
    panel_slow: HashMap<&'static str, (u64, u64, bool)>,
    panel_slow_generation: u64,
    leaving: Option<Screen>,
    switch: Tween,
    /// Selection and hover share one glow per rail slot.
    glows: motion::Glows<usize>,
    rail_focus: [FocusHandle; RAIL_SLOTS],
    ticker: quota::Ticker,
    hovered: Option<RailTarget>,
    applied_mode: WindowMode,
    applied_on_top: bool,
    mini: Option<AnyWindowHandle>,
    last_panel: FocusPanel,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    /// Plays the launch over this window.
    pub fn with_launch(mut self, launch: Launch) -> Self {
        self.launch = launch;
        self
    }

    /// Any key or click during the launch ends it at once. Returns whether it was playing.
    fn skip_launch(&mut self, cx: &mut Context<Self>) -> bool {
        crate::desktop::perf::interactive(cx);
        // A held demo frame is a still picture: stray input must not end it.
        if !self.launch.playing(motion::now(cx)) || motion::is_frozen(cx) {
            return false;
        }
        self.launch.skip();
        cx.notify();
        true
    }

    fn screen(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (id, kind, content) = match screen {
            Screen::Run => ("run.overview", FeedKind::Runs, div().id("run.overview").test_support().size_full().min_w_0().min_h_0().overflow_hidden().child(self.run.clone()).into_any_element()),
            Screen::Wishes => return self.wishes.clone().into_any_element(),
            Screen::Memory => ("memory.list", FeedKind::Memory, div().id("memory.list").test_support().size_full().min_w_0().min_h_0().overflow_hidden().child(self.memory.clone()).into_any_element()),
            Screen::Usage => ("usage.summary", FeedKind::Usage, div().id("usage.summary").test_support().size_full().min_w_0().min_h_0().overflow_hidden().child(self.usage.clone()).into_any_element()),
            Screen::Doctor => return self.doctor.clone().into_any_element(),
        };
        let fault = faults::active(id, cx);
        let slow_elapsed = if let Some(Fault::Slow { ms }) = fault.as_ref() {
            if !self.panel_slow.get(id).is_some_and(|(delay, _, _)| delay == ms) {
                self.panel_slow_generation = self.panel_slow_generation.wrapping_add(1);
                let generation = self.panel_slow_generation;
                self.panel_slow.insert(id, (*ms, generation, *ms == 0));
                if *ms > 0 {
                    let delay = Duration::from_millis(*ms);
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(delay).await;
                        let _ = this.update_in(cx, |this, _, cx| {
                            if let Some((_, current, elapsed)) = this.panel_slow.get_mut(id) {
                                if *current == generation { *elapsed = true; cx.notify(); }
                            }
                        });
                    }).detach();
                }
            }
            self.panel_slow.get(id).is_some_and(|(_, _, elapsed)| *elapsed)
        } else {
            self.panel_slow.remove(id);
            false
        };
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis().min(i64::MAX as u128) as i64;
        let mut state = logic::panel_state(self.state.read(cx).feeds.get(kind), fault.as_ref(), slow_elapsed, now_ms);
        let panic_active = fault == Some(Fault::Panic);
        match fault {
            Some(Fault::Panic) => { self.panel_faults.remove(id); }
            Some(Fault::Slow { .. }) if slow_elapsed => { self.panel_faults.remove(id); }
            Some(_) => { self.panel_faults.insert(id, state.clone()); }
            None => if let Some(pending) = self.panel_faults.get(id) { state = pending.clone(); },
        }
        if panic_active && state == SurfaceState::Ready { self.panel_panics.insert(id); }
        if self.panel_panics.contains(id) && !panic_active {
            state = SurfaceState::Failed { reason: "panel rendering failed".into() };
        }
        Panel::new(id, &state)
            .retry(cx.listener(move |this, _, _, cx| {
                this.panel_panics.remove(id);
                this.panel_faults.remove(id);
                this.panel_slow.remove(id);
                this.state.update(cx, |state, cx| state.retry(kind, cx));
                cx.notify();
            }))
            .content(move |_, _| content)
            .into_any_element()
    }

    fn nav_item(
        &self,
        id: &'static str,
        kind: Emblem,
        label: &'static str,
        hint: SharedString,
        target: RailTarget,
        active: bool,
        count: usize,
        (lit, hover): (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let focus = &self.rail_focus[target.slot()];
        let ring = focus.is_focused(window) && window.last_input_was_keyboard();
        let state = self.state.clone();
        // Glow and underline follow selection (lit); hover only tints the face.
        let face = mix(t.raised.opacity(theme::ornament_tokens::TRANSPARENT), t.raised, lit.max(hover));
        let colors = ButtonCustomVariant::new(cx)
            .color(face)
            .foreground(t.rail_ink(lit))
            .hover(face)
            .active(face);
        div()
            .id(("nav-glow", target.slot()))
            .relative()
            .rounded(theme::RADIUS)
            .when(lit > 0.01 && !ring, |this| {
                this.shadow(ornament::gold_glow(&t, lit))
            })
            .when(ring, |this| this.shadow(theme::focus_ring(&t)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(target);
                } else if this.hovered == Some(target) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .child(
                Button::new(id)
                    .track_focus(&focus.clone().tab_stop(true))
                    .custom(colors)
                    .selected(active)
                    .w(px(RAIL_ITEM_WIDTH))
                    .h(px(RAIL_ITEM_HEIGHT))
                    .rounded(theme::RADIUS)
                    .accessibility_label(tr(cx, T, label))
                    .tooltip(hint)
                    .tooltip_placement(Placement::Right)
                    .on_click(move |_, _, cx| {
                        state.update(cx, |s, cx| match target {
                            RailTarget::Screen(view) => {
                                s.close_page(cx);
                                s.set_view(view, cx);
                            }
                            RailTarget::Research => s.open_page(Page::Research, cx),
                        })
                    })
                    .child(
                        v_flex()
                            .items_center()
                            .gap(theme::space(d, Step::Xs))
                            .text_size(theme::font(d, TypeSize::Label))
                            .text_color(t.rail_ink(lit))
                            .child(
                                div()
                                    .relative()
                                    .child(ornament::emblem(kind, 20., t.rail_ink(lit)))
                                    .when(count > 0, |this| this.child(count_badge(count, &t, d))),
                            )
                            .child(tr(cx, T, label)),
                    ),
            )
            .when(shows_underline(lit), |this| {
                this.child(
                    div()
                        .id((ElementId::from(id), "underline"))
                        .test_support()
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .w_full()
                        .child(ornament::orbit_underline(t.gold, lit)),
                )
            })
    }

    fn new_wish_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let blocked = blocking_check(&self.state.read(cx).checks)
            .map(|check| (check.name.clone(), check.detail.clone()));
        let label = tr(cx, &[], "New wish");
        let button = theme::gold_leaf(Button::new("new-wish"), &t)
            .w(px(RAIL_ITEM_WIDTH))
            .h(px(RAIL_ITEM_HEIGHT))
            .px(theme::space(d, Step::Xs))
            .rounded(theme::RADIUS)
            .disabled(blocked.is_some())
            .accessibility_label(label)
            .tooltip_placement(Placement::Right)
            .on_click(cx.listener(|this, _, window, cx| this.new_wish(window, cx)))
            .child(
                v_flex()
                    .items_center()
                    .gap(theme::space(d, Step::Xs))
                    .text_size(theme::font(d, TypeSize::Label))
                    .font_medium()
                    .whitespace_nowrap()
                    .child(Icon::new(IconName::Plus).size(px(ADD_ICON_SIZE)))
                    .child(label.test_text(label)),
            );
        let Some((name, detail)) = blocked else {
            return v_flex().child(button.tooltip_with_action(label, &NewWish, None));
        };
        let reason: SharedString = fill(tr(cx, T, "{}: {}"), &[&name, &detail]).into();
        let state = self.state.clone();
        v_flex()
            .items_center()
            .gap(theme::space(d, Step::Xs))
            .child(button.tooltip(reason.clone()))
            .child(
                Button::new("setup-reason")
                    .text()
                    .w(px(NEW_WISH_WIDTH))
                    .h_auto()
                    .tooltip(reason)
                    .tooltip_placement(Placement::Right)
                    .on_click(move |_, _, cx| {
                        state.update(cx, |s, cx| s.set_view(Screen::Doctor, cx))
                    })
                    .child(
                        div()
                            .w_full()
                            .whitespace_normal()
                            .text_center()
                            .text_size(theme::font(d, TypeSize::Caption))
                            .line_height(theme::font(d, TypeSize::Body))
                            .text_color(t.review)
                            .child(fill(tr(cx, T, "{} not ready"), &[&name])),
                    ),
            )
    }

    /// The palette's door in the title bar, for people who have not learned Ctrl+K yet.
    fn search_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        let label = tr(cx, T, "Search");
        h_flex()
            .id("title-search")
            .flex_none()
            .h(px(SEARCH_HEIGHT))
            .px(theme::space(d, Step::Sm))
            .gap(theme::space(d, Step::Sm))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(t.border)
            .text_size(theme::font(d, TypeSize::Caption))
            .text_color(t.muted)
            .cursor_pointer()
            .hover(|this| this.bg(t.raised))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tr(
                    cx,
                    T,
                    "Search wishes, goals, modules, units and memory, or run a command",
                ))
                .build(window, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_palette(window, cx)))
            .child(Icon::new(IconName::Search).size(px(SEARCH_ICON_SIZE)))
            .child(label)
            .child(palette::key_cap(palette::keys_of(palette::Global::Palette)))
    }

    fn title_status(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let t = cx.tokens();
        let d = theme::density(cx);
        let state = self.state.read(cx);
        let run = state.run()?;
        let color = t.outcome(run.status, run.verified_end());
        let (project, label) = (run.project.clone(), tr(cx, &[], run.status_label()));
        Some(
            h_flex()
                .gap(theme::space(d, Step::Sm))
                .min_w_0()
                .child(div().w(theme::ornament_tokens::DIVIDER_LINE_HEIGHT).h(px(STRIP_DIVIDER_HEIGHT)).bg(t.border))
                .child(
                    div()
                        .text_size(theme::font(d, TypeSize::Body))
                        .text_color(t.muted)
                        .truncate()
                        .child(project),
                )
                .child(
                    h_flex()
                        .gap(theme::space(d, Step::Xs))
                        .flex_shrink_0()
                        .text_size(theme::font(d, TypeSize::Caption))
                        .text_color(color)
                        .child(div().size(px(STRIP_DOT_SIZE)).rounded_full().bg(color))
                        .child(label),
                ),
        )
    }
}

fn shows_underline(lit: f32) -> bool {
    lit > 0.01
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens();
        let d = theme::density(cx);
        let chrome = chrome(settings::Store::current(cx).mode);
        let ticking = quota::repaint_after(&self.state.read(cx).quota).is_some();
        self.ticker.sync(ticking, cx);
        let state = self.state.read(cx);
        let reduce = state.reduce_motion;
        let view = if chrome.force_run {
            Screen::Run
        } else {
            state.view
        };
        let composing = state.composing;
        let waiting = state.runs.iter().filter(|run| needs_user(run)).count();
        let active = if state.ux.page == Some(Page::Research) {
            RailTarget::Research
        } else {
            RailTarget::Screen(view)
        };
        let mut motion = Driver::new(reduce, cx);
        let now = motion.now();
        // ux: begin extreme strip
        let flash_started = state.ux.extreme_flash;
        let flash = super::doctor::extreme::flash_level(flash_started, now, reduce);
        motion.keep(flash > 0.0);
        if flash_started.is_some() && flash == 0.0 {
            self.state.update(cx, |s, _| s.ux.extreme_flash = None);
        }
        // quota::strip(...) is replaced here so the strip can receive interaction and flash.
        let strip = quota::strip_with(&self.state, flash, cx);
        // ux: end
        motion.track(&self.launch);
        let launching = self.launch.seconds(now).filter(|_| !reduce);

        if chrome.force_run {
            self.shown = Screen::Run;
            self.leaving = None;
            self.switch.jump(1.0);
        } else if view != self.shown {
            // Behind the launch the screen simply changes; after it, a switch crossfades.
            if launching.is_none() {
                self.leaving = Some(self.shown);
                self.switch.jump(0.0);
                self.switch.set(1.0, now, reduce);
            }
            self.shown = view;
        }
        let switch = motion.value(&self.switch);
        if switch >= 1.0 {
            self.leaving = None;
        }
        if !chrome.rail {
            self.hovered = None;
        }
        // ux: begin page host
        let page = self.page(window, cx);
        let page_open = page.is_some();
        let content = page.unwrap_or_else(|| self.screen(view, window, cx));
        // ux: end
        // The screen being left stays underneath while the new one fades in over it.
        let leaving = if page_open {
            None
        } else {
            self.leaving.map(|screen| self.screen(screen, window, cx))
        };
        let wishes_hint: SharedString = if waiting == 0 {
            tr(cx, T, "Every wish, newest first").into()
        } else {
            fill(
                tr(cx, T, "Every wish, newest first. {} need you."),
                &[&waiting.to_string()],
            )
            .into()
        };
        let status = self.title_status(cx);
        let search = self.search_button(cx);
        let new_wish = self.new_wish_button(cx);
        let [run_item, wishes_item, memory_item, usage_item, research_item, settings_item] = [
            ("nav-run", Emblem::Hourglass, "Run",
                tr(cx, T, "What the current wish is doing").into(), RailTarget::Screen(Screen::Run), 0),
            ("nav-wishes", Emblem::Scroll, "Wishes",
                wishes_hint, RailTarget::Screen(Screen::Wishes), waiting),
            ("nav-memory", Emblem::StarBook, "Memory",
                tr(cx, T, "What Chronos remembers between wishes").into(), RailTarget::Screen(Screen::Memory), 0),
            ("nav-usage", Emblem::Astrolabe, "Usage",
                tr(cx, T, "Cost and context by wish").into(), RailTarget::Screen(Screen::Usage), 0),
            ("nav-research", Emblem::StarBook, "Research",
                tr(cx, T, "Research").into(), RailTarget::Research, 0),
            ("nav-doctor", Emblem::Armillary, "Settings",
                tr(cx, T, "Environment checks and preferences").into(), RailTarget::Screen(Screen::Doctor), 0),
        ].map(|(id, emblem, label, hint, target, count)| {
            let selected = target == active;
            let glow = if selected {
                1.0
            } else if self.hovered == Some(target) {
                0.5
            } else {
                0.0
            };
            let slot = target.slot();
            self.glows.set(&slot, glow, now, reduce);
            let value = self.glows.value(&slot, &mut motion);
            let levels = ((value * 2.0 - 1.0).max(0.0), (value * 2.0).min(1.0));
            self.nav_item(id, emblem, label, hint, target, selected, count, levels, window, cx)
        });
        let rail_cell = self.rail_portrait.clone();
        // Hidden while the launch's keeper is on its way to this spot.
        let rail_portrait = div()
            .relative()
            .mt(theme::space(d, Step::Xs))
            .mb(theme::space(d, Step::Sm))
            .child(ornament::portrait(44.).opacity(if launching.is_some() { theme::ornament_tokens::TRANSPARENT } else { VISIBLE }))
            .child(
                canvas(
                    move |bounds, _, _| {
                        let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                        rail_cell.set(Some(Square {
                            x,
                            y,
                            side: f32::from(bounds.size.width),
                        }));
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        let viewport = window.viewport_size();
        let overlay = launching.map(|s| {
            let (w, h) = (f32::from(viewport.width), f32::from(viewport.height));
            launch::overlay(s, w, h, self.rail_portrait.get(), super::theme::night())
                .id("launch")
        });
        motion.finish(window);
        div()
            .size_full()
            .relative()
            .key_context("ChronosShell")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::escape_page))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.skip_launch(cx);
            }))
            .capture_key_down(cx.listener(|this, _: &KeyDownEvent, _, cx| {
                this.skip_launch(cx);
            }))
            .bg(tokens.canvas)
            .text_color(tokens.text)
            .child(
                v_flex()
                    .size_full()
                    .child(
                        TitleBar::new()
                            .on_close_window(cx.listener(|this, _, window, cx| {
                                if this.should_close(window, cx) {
                                    window.remove_window();
                                }
                            }))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .pr(theme::space(d, Step::Sm))
                                    .gap(theme::space(d, Step::Sm))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(theme::font(d, TypeSize::Body))
                                            .font_medium()
                                            .text_color(tokens.gold)
                                            .child("Axiom Chronos"),
                                    )
                                    .when(chrome.title_extras, |this| this.children(status))
                                    .child(div().flex_1())
                                    .when(chrome.title_extras, |this| this.child(search)),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .items_start()
                            .when(chrome.rail, |this| {
                                this.child(
                                    v_flex()
                                        .id("rail")
                                        .h_full()
                                        .w(px(RAIL_WIDTH))
                                        .flex_shrink_0()
                                        .p(theme::space(d, Step::Sm))
                                        .gap(theme::space(d, Step::Xs))
                                        .items_center()
                                        .bg(tokens.surface)
                                        .border_r_1()
                                        .border_color(tokens.border)
                                        .child(rail_portrait)
                                        .child(new_wish)
                                        .child(
                                            div()
                                                .w(px(RAIL_DIVIDER_WIDTH))
                                                .my(theme::space(d, Step::Xs))
                                                .child(ornament::divider(&tokens, 0.0)),
                                        )
                                        .child(run_item)
                                        .child(wishes_item)
                                        .child(memory_item)
                                        .child(usage_item)
                                        .child(research_item)
                                        .child(div().flex_1())
                                        .child(settings_item),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .relative()
                                    .child(ornament::backdrop(&tokens, cx.theme().is_dark()))
                                    .children(leaving.map(|screen| {
                                        div().absolute().top_0().left_0().size_full().child(screen)
                                    }))
                                    .child(
                                        div()
                                            .relative()
                                            .size_full()
                                            .top(px(SCREEN_DRIFT * (VISIBLE - switch)))
                                            .when(switch < 1.0, |this| this.opacity(switch))
                                            .child(content),
                                    ),
                            ),
                    )
                    .when(chrome.strip, |this| this.child(strip)),
            )
            .when(composing, |this| this.child(self.composer.clone()))
            .child(self.palette.clone())
            .children(overlay)
    }
}


#[cfg(test)]
mod accept;
#[cfg(test)]
mod ux_accept;
