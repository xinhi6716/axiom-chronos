use super::*;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::component::ElementExt as _;
use crate::desktop::model::facade::work::{self as activity, LiveStage, OpenActivity, Pulse, Worker};
use gpui_kit::base::TestTextExt as _;
use std::rc::Rc;
use crate::desktop::viz;

pub(super) const TIMELINE_WINDOW: usize = 64;

pub(super) fn timeline(id: &'static str, items: impl IntoIterator<Item = viz::TimelineItem>, t: &Tokens, d: Density) -> AnyElement {
    let mut window = viz::Bounded::new(TIMELINE_WINDOW);
    for item in items { window.insert((item.at_ms, item.id.clone()), item); }
    let items: Vec<_> = window.iter().map(|(_, item)| item.clone()).collect();
    let labels = items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>().join(" · ");
    viz::timeline(id, &items, &viz::Selection::default(), t, d).test_text(labels).into_any_element()
}

pub(super) fn heartbeat(p: Pulse, now_ms: i64, lang: Lang, t: &Tokens, d: Density) -> AnyElement {
    let text = activity::heartbeat_text(p, now_ms, lang);
    div()
        .id("run-heartbeat")
        .test_support()
        .text_size(theme::font(d, TypeSize::Caption))
        .text_color(t.muted)
        .child(text.clone().test_text(text))
        .into_any_element()
}
pub(super) fn live_stage_label(
    stage: &LiveStage,
    _now_ms: i64,
    _lang: Lang,
    t: &Tokens,
    d: Density,
) -> AnyElement {
    let text = format!("{} · {}", stage.name, stage.actor);
    div()
        .id("run-live-stage")
        .test_support()
        .text_size(theme::font(d, TypeSize::Caption))
        .text_color(t.text)
        .child(text.clone().test_text(text))
        .into_any_element()
}
pub(super) fn claude_card(
    a: &OpenActivity,
    _now_ms: i64,
    lang: Lang,
    t: &Tokens,
    d: Density,
) -> AnyElement {
    let text = activity::activity_text(a, lang);
    div()
        .id("run-claude-activity")
        .test_support()
        .w_full()
        .p(theme::space(d, Step::Sm))
        .border_1()
        .border_color(t.border)
        .text_size(theme::font(d, TypeSize::Caption))
        .text_color(t.text)
        .child(timeline("run-activity-timeline", [viz::TimelineItem { id: a.id.to_string(), at_ms: a.since_ms, label: text, tone: viz::Tone::Neutral }], t, d))
        .into_any_element()
}
pub(super) fn who_running(
    workers: Vec<(Worker, Option<SharedString>)>,
    lang: Lang,
    t: &Tokens,
    d: Density,
    on_watch: Rc<dyn Fn(SharedString, &mut Window, &mut App)>,
) -> AnyElement {
    let header = if lang == Lang::En {
        "Working now"
    } else {
        "正在工作"
    };
    let watch_label = if lang == Lang::En { "Watch" } else { "觀看" };
    v_flex()
        .id("who-running")
        .test_support()
        .w_full()
        .p(theme::space(d, Step::Sm))
        .gap(theme::space(d, Step::Sm))
        .border_1()
        .border_color(t.border)
        .text_size(theme::font(d, TypeSize::Caption))
        .text_color(t.text)
        .child(header.test_text(header))
        .children(
            workers
                .into_iter()
                .enumerate()
                .map(|(i, (worker, session))| {
                    let on_watch = on_watch.clone();
                    let text = format!("{} · {}", worker.who, worker.what);
                    h_flex()
                        .id(("who-row", i))
                        .test_support()
                        .w_full()
                        .items_center()
                        .gap(theme::space(d, Step::Sm))
                        .child(div().flex_1().min_w_0().child(text.clone().test_text(text)))
                        .when_some(session, |row, session| {
                            row.child(
                                div().id(("watch-session", i)).child(Button::new(("watch-session-control", i), watch_label, &t).variant(ButtonVariant::Secondary).accessibility_label(watch_label).on_click(move |_, window, cx| {
                                        on_watch(session.clone(), window, cx)
                                    }).test_text(watch_label)),
                            )
                        })
                }),
        )
        .into_any_element()
}
