//! Compact view of unfinished work; window switching is owned by the shell.
//! It renders from a plain snapshot of the board; the window, the shell actions and the
//! platform title bar come from its composition seam, crate::desktop::targets::mini.
use super::components::{panel::{Panel, PanelState}, tooltip};
use super::data::faults::{self, Fault};
use super::i18n::{self, tr, Lang, Table};
use super::model::facade::keys::{keys_of, Global};
use super::model::facade::settings::{SettingPrior, Store, UxPrefs, WindowMode};
use super::model::facade::work::{glyph_state, is_unread};
use super::model::{self, AppState, FeedKind, FeedStatus, RunStatus};
use super::ornament::{self, Emblem};
use super::theme::{self, Step, Tokened as _, TypeSize};
use crate::base::{Failure, Res};
use crate::desktop::targets::place;
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The panel id of the cards area, as declared by the "mini" target.
const BODY: &str = "mini.body";
const PIN: &str = "action:mini.pin";
const BACK: &str = "action:mini.back";
/// Wraps the first card, so the declared open action is one reachable element.
const OPEN_WISH: &str = "action:mini.open-wish";
const RULE_HEIGHT: f32 = 1.;
const T: Table = &[
    ("Chronos", "Chronos"),
    ("Keep on top", "保持在最上層"),
    ("Stop keeping on top", "取消保持在最上層"),
    ("Nothing is in progress", "目前沒有進行中的願望"),
    ("{} wish in progress", "{} 個願望進行中"),
    ("{} wishes in progress", "{} 個願望進行中"),
    ("{}, {} needs you", "{}，{} 個需要你"),
    ("{}, {} need you", "{}，{} 個需要你"),
    ("{}, {} unread", "{}，{} 個未讀"),
    ("Needs you", "需要你"),
    ("Back to full app", "返回完整應用程式"),
    ("Back to full app ({})", "返回完整應用程式（{}）"),
];

#[derive(Debug, PartialEq, Eq)]
struct MiniRow { session: SharedString, needs_you: bool }

fn rows(state: &AppState, prefs: &UxPrefs) -> Vec<MiniRow> {
    model::board_runs_with_prefs(state, prefs).into_iter().map(|i| {
        let run = &state.runs[i];
        MiniRow { session: run.session.clone(), needs_you: model::needs_you(run) }
    }).collect()
}

fn summary_line(open: usize, needs: usize, lang: Lang) -> String {
    if open == 0 { return i18n::translate(lang, T, "Nothing is in progress").into(); }
    let key = if open == 1 { "{} wish in progress" } else { "{} wishes in progress" };
    let line = i18n::fill(i18n::translate(lang, T, key), &[&open.to_string()]);
    if needs == 0 { line } else {
        let key = if needs == 1 { "{}, {} needs you" } else { "{}, {} need you" };
        i18n::fill(i18n::translate(lang, T, key), &[&line, &needs.to_string()])
    }
}

fn summary_with_unread(open: usize, needs: usize, unread: usize, lang: Lang) -> String {
    let summary = summary_line(open, needs, lang);
    if unread > 0 { i18n::fill(i18n::translate(lang, T, "{}, {} unread"), &[&summary, &unread.to_string()]) } else { summary }
}

fn back_tip_text(keys: &str, lang: Lang) -> String {
    if keys.is_empty() { i18n::translate(lang, T, "Back to full app").into() }
    else { i18n::fill(i18n::translate(lang, T, "Back to full app ({})"), &[keys]) }
}
#[derive(Debug, PartialEq)]
pub(crate) struct MiniPlan {
    pub bounds: Option<Bounds<Pixels>>,
    pub display_id: Option<u32>,
    pub focus: bool,
    pub show: bool,
}

pub(crate) fn window_plan(placed: Option<&place::Chosen>, offscreen: bool, window_size: Size<Pixels>) -> MiniPlan {
    if let Some(chosen) = placed {
        let inputs = place::window_inputs(chosen, window_size);
        return MiniPlan { bounds: Some(inputs.bounds), display_id: inputs.display_id, show: inputs.show, focus: inputs.focus };
    }
    MiniPlan {
        bounds: offscreen.then_some(Bounds { origin: place::offscreen_origin(), size: window_size }),
        display_id: None,
        focus: !offscreen,
        show: true,
    }
}


#[doc(hidden)]
pub type PlacementCompletion = Box<dyn FnOnce(Res<()>, &mut App)>;

pub(super) struct PlacementProbe(pub(super) Box<dyn FnOnce(PlacementCompletion)>);

impl gpui_kit::Global for PlacementProbe {}

#[doc(hidden)]
pub fn observe_next_placement_for_test(
    cx: &mut App,
    observer: impl FnOnce(PlacementCompletion) + 'static,
) {
    assert!(cx.is_test(), "Mini placement injection requires a test App");
    cx.set_global(PlacementProbe(Box::new(observer)));
}

/// Opens Mini from the Shell's window switch; the perf root records its frames.
pub fn open_mini(
    state: Entity<AppState>,
    on_top: bool,
    on_failure: impl FnOnce(AnyWindowHandle, Failure, &mut App) + 'static,
    cx: &mut App,
) -> Res<AnyWindowHandle> {
    super::targets::mini::open_from_shell(state, on_top, on_failure, cx)
}

/// Opens Mini at startup; desktop::run instruments the returned window itself.
pub fn open_mini_at(
    state: Entity<AppState>,
    on_top: bool,
    offscreen: bool,
    on_failure: impl FnOnce(AnyWindowHandle, Failure, &mut App) + 'static,
    cx: &mut App,
) -> Res<AnyWindowHandle> {
    super::targets::mini::open_window(state, on_top, offscreen, on_failure, cx)
}

pub(crate) fn back_transition() -> (WindowMode, SettingPrior) { (WindowMode::Full, SettingPrior::Mode(WindowMode::Full)) }
pub(crate) fn pin_prior(on: bool) -> SettingPrior { SettingPrior::MiniOnTop(!on) }

fn open_card(state: &Entity<AppState>, session: &SharedString, cx: &mut App) {
    let opened = state.update(cx, |state, cx| {
        if let Some(index) = state.runs.iter().position(|run| run.session == *session) {
            state.open_run(index, cx);
            true
        } else { false }
    });
    if opened { super::targets::mini::back_to_full(state, cx); }
}

/// One card, as plain data.
#[derive(Clone, Debug, PartialEq)]
struct MiniCard {
    session: SharedString,
    project: SharedString,
    status: RunStatus,
    verified_end: bool,
    status_label: &'static str,
    line: String,
}

/// Everything the cards area shows, taken from the model once per frame.
#[derive(Clone, Debug, PartialEq)]
struct MiniSnapshot {
    cards: Vec<MiniCard>,
    open: usize,
    needs: usize,
    unread: usize,
    feed: FeedStatus,
}

fn snapshot(state: &AppState, prefs: &UxPrefs, line: impl Fn(usize) -> String) -> MiniSnapshot {
    let list = rows(state, prefs);
    let indices = model::board_runs_with_prefs(state, prefs);
    let unread = indices.iter().filter(|&&i| is_unread(&state.runs[i], prefs)).count();
    let cards = indices.into_iter().map(|i| {
        let run = &state.runs[i];
        MiniCard { session: run.session.clone(), project: run.project.clone(), status: run.status,
            verified_end: run.verified_end(), status_label: run.status_label(), line: line(i) }
    }).collect();
    MiniSnapshot { cards, open: list.len(), needs: list.iter().filter(|row| row.needs_you).count(), unread,
        feed: state.feeds.get(FeedKind::Runs).clone() }
}

/// The cards area follows the runs feed; an injected fault wins over it.
fn panel_state(feed: &FeedStatus, fault: Option<&Fault>, slow_elapsed: bool, now_ms: i64) -> PanelState {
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

/// Keeps a fault's state (and a caught render panic) on screen until Retry is pressed.
#[derive(Debug, Default)]
struct FaultLatch { held: Option<PanelState>, panicked: bool }

impl FaultLatch {
    fn resolve(&mut self, state: PanelState, fault: Option<&Fault>, slow_elapsed: bool) -> PanelState {
        let mut state = state;
        match fault {
            Some(Fault::Panic) => self.held = None,
            Some(Fault::Slow { .. }) if slow_elapsed => self.held = None,
            Some(_) => self.held = Some(state.clone()),
            None => if let Some(held) = &self.held { state = held.clone(); },
        }
        let panic_active = fault == Some(&Fault::Panic);
        if panic_active && state == PanelState::Ready { self.panicked = true; }
        if self.panicked && !panic_active { state = PanelState::Failed { reason: "panel rendering failed".into() }; }
        state
    }
    fn retry(&mut self) { *self = Self::default(); }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis().min(i64::MAX as u128) as i64
}

pub struct MiniView {
    state: Entity<AppState>,
    focus: FocusHandle,
    pin_focus: FocusHandle,
    back_focus: FocusHandle,
    card_focus: HashMap<SharedString, FocusHandle>,
    latch: FaultLatch,
    /// The injected slow delay being waited out: (ms, generation, elapsed).
    slow: Option<(u64, u64, bool)>,
    slow_generation: u64,
}

impl MiniView {
    pub(crate) fn new(state: Entity<AppState>, focus_window: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let closing_state = state.clone();
        window.on_window_should_close(cx, move |_, cx| {
            super::targets::mini::back_to_full(&closing_state, cx);
            true
        });
        let focus = cx.focus_handle();
        if focus_window { focus.focus(window, cx); }
        Self { state, focus, pin_focus: cx.focus_handle().tab_stop(true), back_focus: cx.focus_handle().tab_stop(true),
            card_focus: HashMap::new(), latch: FaultLatch::default(), slow: None, slow_generation: 0 }
    }

    /// Whether an injected slow delay has passed; starts its timer the first time it is seen.
    fn slow_elapsed(&mut self, fault: Option<&Fault>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(Fault::Slow { ms }) = fault else { self.slow = None; return false };
        if !self.slow.is_some_and(|(delay, _, _)| delay == *ms) {
            self.slow_generation = self.slow_generation.wrapping_add(1);
            let generation = self.slow_generation;
            self.slow = Some((*ms, generation, *ms == 0));
            if *ms > 0 {
                let delay = Duration::from_millis(*ms);
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = this.update_in(cx, |this, _, cx| {
                        if let Some((_, current, elapsed)) = this.slow.as_mut() {
                            if *current == generation { *elapsed = true; cx.notify(); }
                        }
                    });
                }).detach();
            }
        }
        self.slow.is_some_and(|(_, _, elapsed)| elapsed)
    }

    fn body_state(&mut self, feed: &FeedStatus, window: &mut Window, cx: &mut Context<Self>) -> PanelState {
        let fault = faults::active(BODY, cx);
        let slow_elapsed = self.slow_elapsed(fault.as_ref(), window, cx);
        let state = panel_state(feed, fault.as_ref(), slow_elapsed, now_ms());
        self.latch.resolve(state, fault.as_ref(), slow_elapsed)
    }
}

impl Render for MiniView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = if window.viewport_size().height < px(super::targets::mini::MINI_HEIGHT) {
            theme::Density::Dense
        } else { theme::density(cx) };
        let lang = *cx.global::<Lang>();
        let on = Store::current(cx).mini_on_top;
        let snap = {
            let app: &App = cx;
            let state = self.state.read(app);
            snapshot(state, &Store::current(app).ux, |index| super::targets::mini::board_line(state, index, app))
        };
        let body_state = self.body_state(&snap.feed, window, cx);
        self.card_focus.retain(|session, _| snap.cards.iter().any(|card| card.session == *session));
        let summary = summary_with_unread(snap.open, snap.needs, snap.unread, lang);
        let mut list = v_flex().w_full().gap(theme::space(d, Step::Sm))
            .child(div().text_size(theme::font(d, TypeSize::Body)).text_color(t.muted).child(summary));
        for (position, card) in snap.cards.into_iter().enumerate() {
            let focus = self.card_focus.entry(card.session.clone()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
            let ring = focus.is_focused(window);
            let ink = t.outcome(card.status, card.verified_end);
            let label = tr(cx, &[], card.status_label);
            let session = card.session.clone();
            let click_session = session.clone();
            let click_state = self.state.clone();
            let key_state = self.state.clone();
            let element = v_flex().id(("mini-card", position)).test_support().track_focus(&focus)
                .w_full().min_w_0().gap(theme::space(d, Step::Xs)).p(theme::space(d, Step::Sm))
                .rounded(theme::RADIUS).border_1().border_color(t.border).bg(t.raised).cursor_pointer()
                .when(ring, |this| this.border_2().border_color(t.gold).shadow(theme::focus_ring(&t)))
                .on_click(move |_, _, cx| open_card(&click_state, &click_session, cx))
                .on_key_down(move |event, _, cx| { if event.keystroke.key == "enter" { cx.stop_propagation(); open_card(&key_state, &session, cx); } })
                .child(h_flex().w_full().min_w_0().gap(theme::space(d, Step::Sm))
                    .child(ornament::glyph(glyph_state(card.status, card.verified_end), f32::from(theme::font(d, TypeSize::Heading)), ink, 0.0))
                    .child(div().flex_1().min_w_0().truncate().child(card.project.clone().test_text(card.project)))
                    .child(div().text_color(ink).text_size(theme::font(d, TypeSize::Caption)).child(label.test_text(label))))
                .child(div().w_full().text_color(t.muted).text_size(theme::font(d, TypeSize::Caption)).child(card.line.clone().test_text(card.line)));
            list = list.child(if position == 0 {
                div().id(OPEN_WISH).test_support().w_full().child(element).into_any_element()
            } else { element.into_any_element() });
        }
        let content = div().id("mini-cards-scroll").flex_1().min_h_0().overflow_y_scroll().p(theme::space(d, Step::Md)).child(list);
        let body = Panel::new(BODY, &body_state)
            .retry(cx.listener(|this, _, _, cx| {
                this.latch.retry();
                this.slow = None;
                this.state.update(cx, |state, cx| state.retry(FeedKind::Runs, cx));
                cx.notify();
            }))
            .content(move |_, _| content.into_any_element());
        let strip = super::targets::mini::quota_strip(&self.state, window, cx);
        let back_tip: SharedString = back_tip_text(keys_of(Global::ToggleMini), lang).into();
        let pin_tip: SharedString = if on { tr(cx, T, "Stop keeping on top") } else { tr(cx, T, "Keep on top") }.into();
        let pin_ring = self.pin_focus.is_focused(window);
        let back_ring = self.back_focus.is_focused(window);
        let pin_state = self.state.clone();
        let pin_key_state = self.state.clone();
        let close_state = self.state.clone();
        let back_state = self.state.clone();
        let back_key_state = self.state.clone();
        let header = h_flex().w_full().items_center().gap(theme::space(d, Step::Sm))
            .child(ornament::emblem(Emblem::Hourglass, f32::from(theme::font(d, TypeSize::Title)), t.gold))
            .child(div().text_size(theme::font(d, TypeSize::Title)).text_color(t.gold).child(tr(cx, T, "Chronos")))
            .child(div().flex_1())
            .child(div().id(PIN).test_support().child(
                div().id("mini-pin").test_support().track_focus(&self.pin_focus).cursor_pointer().px(theme::space(d, Step::Sm))
                .border_2().border_color(if pin_ring { t.gold } else { t.canvas }).when(pin_ring, |this| this.shadow(theme::focus_ring(&t)))
                .text_color(if on { t.gold } else { t.muted }).text_size(theme::font(d, TypeSize::Title))
                .tooltip(move |window, cx| tooltip("mini-pin-tip", pin_tip.clone(), None, window, cx))
                .on_click(move |_, _, cx| super::targets::mini::toggle_pin(&pin_state, on, cx))
                .on_key_down(move |event, _, cx| { if event.keystroke.key == "enter" { cx.stop_propagation(); super::targets::mini::toggle_pin(&pin_key_state, on, cx); } })
                .child(gpui_kit::assets::IconName::Pin)));
        v_flex().track_focus(&self.focus).size_full().bg(t.canvas).text_color(t.text)
            .child(super::targets::mini::title_bar(header.into_any_element(), move |window, cx| {
                super::targets::mini::back_to_full(&close_state, cx);
                window.remove_window();
            }))
            .child(div().id("mini-rule").w_full().h(px(RULE_HEIGHT)).bg(t.gold))
            .child(div().id(BODY).test_support().flex_1().min_h_0().flex().flex_col().child(body))
            .child(div().px(theme::space(d, Step::Md)).pb(theme::space(d, Step::Sm))
                .child(div().id(BACK).test_support().w_full().child(
                    div().id("mini-back").test_support().track_focus(&self.back_focus).w_full().h(theme::row_height(d)).flex().items_center().justify_center().cursor_pointer()
                    .rounded(theme::RADIUS).border_1().border_color(t.border).bg(t.raised).text_color(t.text)
                    .when(back_ring, |this| this.border_2().border_color(t.gold).shadow(theme::focus_ring(&t)))
                    .tooltip(move |window, cx| tooltip("mini-back-tip", back_tip.clone(), None, window, cx))
                    .on_click(move |_, _, cx| super::targets::mini::back_to_full(&back_state, cx))
                    .on_key_down(move |event, _, cx| { if event.keystroke.key == "enter" { cx.stop_propagation(); super::targets::mini::back_to_full(&back_key_state, cx); } })
                    .child(tr(cx, T, "Back to full app")))))
            .child(strip)
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn snapshot_preserves_board_order() {
        let mut state = crate::desktop::demo::state();
        let mut active = crate::desktop::demo::sample_run();
        active.session = "active".into();
        active.status = RunStatus::Active;
        active.needs.clear();
        let mut blocked = active.clone();
        blocked.session = "blocked".into();
        blocked.status = RunStatus::Blocked;
        state.runs = vec![active, blocked];
        let board = snapshot(&state, &UxPrefs::default(), |_| String::new());
        let sessions: Vec<_> = board.cards.iter().map(|card| card.session.as_ref()).collect();
        assert_eq!(sessions, ["blocked", "active"], "Mini snapshot preserves board order");
    }

    #[test]
    fn snapshot_preserves_empty_board() {
        let mut state = crate::desktop::demo::state();
        let mut completed = crate::desktop::demo::sample_run();
        completed.status = RunStatus::Done;
        state.runs = vec![completed];
        let board = snapshot(&state, &UxPrefs::default(), |_| String::new());
        assert!(board.cards.is_empty(), "Mini snapshot preserves empty board");
    }

    #[test]
    fn mini_faults_produce_panel_states() {
        use crate::desktop::{components::panel::PanelState, data::faults::Fault};
        let feed = FeedStatus { loaded: true, error: None };
        for (fault, expected) in [
            (Fault::Missing, PanelState::Empty),
            (Fault::Corrupt, PanelState::Corrupt { reason: "injected corrupt".into() }),
            (Fault::Offline, PanelState::Offline { reason: "injected offline".into() }),
        ] {
            assert_eq!(
                panel_state(&feed, Some(&fault), false, 1000),
                expected,
                "Mini panel represents the injected fault {fault:?}"
            );
        }
    }

    fn installed_placements() -> [place::Chosen; 2] {
        [
            place::Chosen::Offscreen,
            place::Chosen::Display { id: 2, origin: point(px(-1880.), px(40.)) },
        ]
    }

    #[test]
    fn installed_placement_controls_bounds() {
        let window_size = size(px(380.), px(520.));
        for chosen in installed_placements() {
            for offscreen in [false, true] {
                let plan = window_plan(Some(&chosen), offscreen, window_size);
                assert_eq!(
                    plan.bounds,
                    Some(place::window_bounds(&chosen, window_size)),
                    "C17: installed placement chooses Mini bounds",
                );
            }
        }
    }

    #[test]
    fn installed_placement_controls_focus_and_visibility() {
        let window_size = size(px(380.), px(520.));
        for chosen in installed_placements() {
            for offscreen in [false, true] {
                let plan = window_plan(Some(&chosen), offscreen, window_size);
                assert_eq!(
                    (plan.focus, plan.show),
                    (false, false),
                    "C17: installed placement stays unfocused and hidden until verification",
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{demo, model::RunStatus, wishes};
    use crate::desktop::targets::mini::{kind_for, MINI_WIDTH, MINI_HEIGHT};
    use std::prelude::v1::test;

    #[test]
    fn rows_only_unfinished_needing_you_first() {
        let mut state = demo::state();
        let prefs = super::super::ux::prefs::UxPrefs::default();
        demo::apply_data_scene(&mut state, "at-rest");
        assert!(rows(&state, &prefs).is_empty());
        let template = state.runs[0].clone();
        state.runs = (0..6).map(|i| { let mut r = template.clone(); r.session = format!("{i}").into(); r.needs.clear(); r }).collect();
        state.runs[0].status = RunStatus::Active;
        state.runs[1].status = RunStatus::Done;
        state.runs[2].status = RunStatus::Blocked;
        state.runs[3].status = RunStatus::LimitWait;
        state.runs[4].status = RunStatus::Waiting;
        state.runs[5].status = RunStatus::Active;
        let list = rows(&state, &prefs);
        assert_eq!(list.iter().map(|r| (r.session.as_ref(), r.needs_you)).collect::<Vec<_>>(), [("2", true), ("4", true), ("0", false), ("3", false), ("5", false)]);
        state.runs[2].status = RunStatus::Done;
        assert_eq!(rows(&state, &prefs).iter().map(|r| (r.session.as_ref(), r.needs_you)).collect::<Vec<_>>(), [("4", true), ("0", false), ("3", false), ("5", false)]);
    }

    #[test]
    fn rows_follow_read_and_archive_state_unless_attention_needed() {
        use wishes::read_state::{change_mark, ReadAction};
        let mut state = demo::state();
        let mut run = demo::sample_run();
        run.status = RunStatus::Active; run.needs.clear();
        let mut unread = run.clone(); unread.session = "unread".into();
        let mut archived = run.clone(); archived.session = "archived".into();
        let mut needed = run.clone(); needed.session = "needed".into(); needed.status = RunStatus::Blocked;
        state.runs = vec![run, unread, archived, needed];
        let mut prefs = super::super::ux::prefs::UxPrefs::default();
        change_mark(&state.runs[0], &mut prefs, ReadAction::MarkRead);
        change_mark(&state.runs[2], &mut prefs, ReadAction::Archive);
        change_mark(&state.runs[3], &mut prefs, ReadAction::MarkRead);
        assert_eq!(rows(&state, &prefs).iter().map(|r| r.session.as_ref()).collect::<Vec<_>>(), ["needed", "unread"]);
    }

    #[test]
    fn summaries_in_both_languages() {
        for (open, needs, en, zh) in [
            (0, 0, "Nothing is in progress", "目前沒有進行中的願望"),
            (1, 0, "1 wish in progress", "1 個願望進行中"),
            (1, 1, "1 wish in progress, 1 needs you", "1 個願望進行中，1 個需要你"),
            (2, 0, "2 wishes in progress", "2 個願望進行中"),
            (2, 1, "2 wishes in progress, 1 needs you", "2 個願望進行中，1 個需要你"),
            (2, 2, "2 wishes in progress, 2 need you", "2 個願望進行中，2 個需要你"),
        ] {
            assert_eq!(summary_line(open, needs, Lang::En), en);
            assert_eq!(summary_line(open, needs, Lang::ZhTw), zh);
        }
    }

    #[test]
    fn unread_summaries_in_both_languages() {
        for (open, needs, unread, en, zh) in [
            (0, 0, 0, "Nothing is in progress", "目前沒有進行中的願望"),
            (2, 1, 0, "2 wishes in progress, 1 needs you", "2 個願望進行中，1 個需要你"),
            (1, 0, 1, "1 wish in progress, 1 unread", "1 個願望進行中，1 個未讀"),
            (2, 1, 2, "2 wishes in progress, 1 needs you, 2 unread", "2 個願望進行中，1 個需要你，2 個未讀"),
        ] {
            assert_eq!(summary_with_unread(open, needs, unread, Lang::En), en);
            assert_eq!(summary_with_unread(open, needs, unread, Lang::ZhTw), zh);
        }
    }

    #[test]
    fn window_kind_and_size() {
        assert_eq!(kind_for(true), WindowKind::PopUp);
        assert_eq!(kind_for(false), WindowKind::Normal);
        assert_eq!((MINI_WIDTH, MINI_HEIGHT), (380., 520.));
    }

    #[test]
    fn back_tip_with_and_without_shortcut() {
        for (lang, plain, with_keys) in [
            (Lang::En, "Back to full app", "Back to full app (Ctrl-M)"),
            (Lang::ZhTw, "返回完整應用程式", "返回完整應用程式（Ctrl-M）"),
        ] {
            assert_eq!(back_tip_text("", lang), plain);
            assert_eq!(back_tip_text("Ctrl-M", lang), with_keys);
        }
    }

    #[test]
    fn mode_and_pin_outcomes() {
        assert_eq!(back_transition(), (WindowMode::Full, SettingPrior::Mode(WindowMode::Full)));
        assert_eq!(pin_prior(false), SettingPrior::MiniOnTop(true));
        assert_eq!(pin_prior(true), SettingPrior::MiniOnTop(false));
    }

    #[test]
    fn translation_keys() {
        for key in ["Chronos", "Stop keeping on top", "Keep on top", "Back to full app",
            "Back to full app ({})", "Nothing is in progress", "{} wish in progress",
            "{} wishes in progress", "{}, {} needs you", "{}, {} need you"] {
            assert!(T.iter().any(|(en, _)| *en == key), "missing {key}");
        }
    }
}
