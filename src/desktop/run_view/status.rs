//! The selected wish's status.json. File access is confined to Source::poll,
//! which data::Feed executes on its background executor.
use crate::desktop::{data::Snapshot, i18n::{fill, translate, Lang, Table}};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

/// What a wish without a usable status file is missing, said in the status mark's tooltip.
pub(super) const MISSING: &str = "Live status is not available: the watch service has no current, readable status.json for this wish";
const TEXT: Table = &[
    (MISSING, "即時狀態無法取得：監看服務沒有這個願望可讀的最新 status.json"),
    ("Running: {}", "執行中：{}"),
    ("Stuck: {} — {} — {}", "卡住：{} — {} — {}"),
    ("Remaining: {} units, {} modules", "剩餘：{} 個單元、{} 個模組"),
    ("ETA: {}–{} min", "預估：{}–{} 分鐘"),
];
const STATUS_PERIOD_MS: u64 = 100;
pub(super) const PERIOD: std::time::Duration = std::time::Duration::from_millis(STATUS_PERIOD_MS);

#[derive(Deserialize)]
pub(super) struct Status {
    version: u32,
    pub(super) wish: String,
    pub(super) generated_ms: u64,
    running: Vec<Running>,
    stuck: Vec<Stuck>,
    remaining: Remaining,
    eta: Option<Eta>,
    alerts: Vec<Alert>,
    summary: String,
}
#[derive(Deserialize)]
struct Running {
    unit: Option<String>,
    module: Option<String>,
    stage: String,
    since_ms: u64,
}
#[derive(Deserialize)]
struct Stuck { what: String, why: String, since_ms: u64, action: String }
#[derive(Deserialize)]
struct Remaining { units: u64, modules: u64 }
#[derive(Deserialize)]
struct Eta { low_min: u64, high_min: u64 }
#[derive(Deserialize)]
struct Alert { kind: String, at_ms: u64, text: String }
pub(super) fn decode(value: &Value) -> Option<Status> {
    let s: Status = serde_json::from_value(value.clone()).ok()?;
    (s.version == 1 && value.get("eta").is_some()
        && s.eta.as_ref().is_none_or(|e| e.low_min <= e.high_min)
        && s.running.iter().all(|r| r.since_ms <= s.generated_ms)
        && s.stuck.iter().all(|r| r.since_ms <= s.generated_ms)).then_some(s)
}

pub(super) use super::adapter_status::{selected_store, StatusSource};
#[derive(Default)]
pub(super) struct PanelText {
    pub(super) running: Vec<String>,
    pub(super) stuck: Vec<String>,
    pub(super) remaining: String,
    pub(super) eta: Option<String>,
    pub(super) summary: String,
    pub(super) unavailable: Option<String>,
}
fn current(snapshot: &Snapshot<Value>) -> Option<Status> {
    if snapshot.state != crate::desktop::components::panel::PanelState::Ready { return None; }
    decode(snapshot.value.as_deref()?)
}
pub(super) fn panel_text(snapshot: &Snapshot<Value>, lang: Lang) -> PanelText {
    let Some(s) = current(snapshot) else { return unavailable(lang); };
    let running_format = translate(lang, TEXT, "Running: {}");
    let running = s.running.iter().map(|r| {
        let parts = [r.unit.as_deref(), r.module.as_deref(), Some(r.stage.as_str())];
        let label = parts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        fill(running_format, &[&label])
    }).collect();
    PanelText {
        running,
        stuck: s.stuck.iter().map(|r| fill(translate(lang, TEXT, "Stuck: {} — {} — {}"), &[&r.what, &r.why, &r.action])).collect(),
        remaining: fill(translate(lang, TEXT, "Remaining: {} units, {} modules"), &[&s.remaining.units.to_string(), &s.remaining.modules.to_string()]),
        eta: s.eta.map(|e| fill(translate(lang, TEXT, "ETA: {}–{} min"), &[&e.low_min.to_string(), &e.high_min.to_string()])),
        summary: s.summary,
        unavailable: None,
    }
}
pub(super) fn unavailable(lang: Lang) -> PanelText {
    PanelText { unavailable: Some(translate(lang, TEXT, MISSING).into()), ..Default::default() }
}
/// Watch publishes alerts in append-only history order. Two entries can have the same display fields.
pub(super) fn new_alert_notices(snapshot: &Snapshot<Value>, seen: &mut HashSet<String>) -> Vec<String> {
    let Some(s) = current(snapshot) else { return Vec::new(); };
    s.alerts.into_iter().enumerate().filter_map(|(index, a)| {
        let key = serde_json::to_string(&(&s.wish, index, &a.kind, a.at_ms, &a.text)).expect("alert key tuple");
        seen.insert(key).then_some(a.text)
    }).collect()
}

pub(super) fn panel(text: PanelText, cx: &gpui_kit::App) -> gpui_kit::AnyElement {
    use crate::desktop::{components::panel::{Panel, PanelState}, theme::{self, Step, Tokened as _, TypeSize}};
    use gpui_kit::{base::{TestSupportExt as _, TestTextExt as _}, component::v_flex, *};
    let t = cx.tokens();
    let d = theme::density(cx);
    if let Some(message) = text.unavailable {
        return gpui_kit::component::h_flex().size_full().items_center().px(theme::space(d, Step::Lg))
            .child(crate::desktop::components::IconButton::new("run-status-feed", gpui_kit::component::IconName::Info, message.clone(), &t)
                .variant(crate::desktop::components::ButtonVariant::Ghost).tooltip(message))
            .into_any_element();
    }
    let lines: Vec<_> = text.running.into_iter().chain(text.stuck).chain([text.remaining]).chain(text.eta).chain([text.summary]).collect();
    Panel::new("run.status", &PanelState::Ready).content(move |_, _| {
        v_flex().id("run-status-feed").test_support().w_full().min_w_0()
            .p(theme::space(d, Step::Sm)).gap(theme::space(d, Step::Xs))
            .text_size(theme::font(d, TypeSize::Caption)).text_color(t.text)
            .children(lines.into_iter().map(|line| div().w_full().whitespace_normal().child(line.clone().test_text(line))))
            .into_any_element()
    }).into_any_element()
}

#[cfg(test)]
#[path = "status_accept.rs"]
mod accept;
