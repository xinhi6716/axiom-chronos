use super::{LoadState, Workbench};
use crate::desktop::{
    components::{panel::PanelState, Button, SplitHandle, TextField},
    i18n::{translate, Lang, Table},
    layout::persist,
    theme::{self, Density, Step, Tokened as _},
};
use gpui_kit::{
    base::{TestSupportExt as _, TestTextExt as _},
    component::input::InputState,
    *,
};
use std::path::PathBuf;

const T: Table = &[
    ("Destination", "目的地"),
    ("View checks on Map", "到地圖查看檢查"),
    ("Enter a destination", "請輸入目的地"),
    ("Export CSV", "匯出 CSV"),
    ("Export evidence bundle", "匯出證據包"),
    ("Freeze snapshot", "凍結快照"),
    (
        "No evidence in the current dataset filter",
        "目前資料集篩選條件中沒有證據",
    ),
    ("Research home is not configured", "尚未設定研究主目錄"),
    (
        "Within Research exports, Vault and memory are not in this version.",
        "在研究匯出中，此版本不包含知識庫與記憶功能。",
    ),
];
fn tr(lang: Lang, key: &'static str) -> &'static str {
    translate(lang, T, key)
}

fn destination_notice(lang: Lang) -> &'static str {
    tr(lang, "Within Research exports, Vault and memory are not in this version.")
}

#[::core::prelude::v1::test]
fn review_research_export_capability_notice_names_its_scope() {
    assert!(destination_notice(Lang::En).contains("Research exports"),
        "the Vault and Memory limitation must be scoped to research exports");
    assert!(destination_notice(Lang::ZhTw).contains("研究匯出"));
}
fn marked(id: impl Into<ElementId>, text: String) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .child(text.clone().test_text(text))
}
#[derive(Clone, Copy)]
enum Action {
    Csv,
    Bundle,
    Snapshot,
}
pub struct ExportsPanel {
    panic_pending: bool,
    wb: Entity<Workbench>,
    dest: Entity<InputState>,
    error: Option<String>,
    sizes: Option<Vec<f32>>,
}
impl ExportsPanel {
    pub fn new(wb: Entity<Workbench>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dest = cx.new(|cx| InputState::new(window, cx));
        cx.observe(&wb, |_, _, cx| cx.notify()).detach();
        Self {
            panic_pending: false,
            wb,
            dest,
            error: None,
            sizes: persist::sizes("research.exports", cx),
        }
    }
    fn run(&mut self, action: Action, cx: &mut Context<Self>) {
        let dest = self.dest.read(cx).value().to_string();
        if dest.trim().is_empty() {
            self.error = Some(tr(*cx.global::<Lang>(), "Enter a destination").into());
            cx.notify();
            return;
        }
        self.error = None;
        let dest = PathBuf::from(dest.trim());
        self.wb.update(cx, |wb, cx| {
            match action {
                Action::Csv => wb.port.export_csv(dest),
                Action::Bundle => wb.port.export_bundle(dest),
                Action::Snapshot => wb.port.export_snapshot(dest),
            }
            wb.refresh_tab_feeds(cx);
        });
    }
}
impl ExportsPanel {
    fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = *cx.global::<Lang>();
        let colors = cx.tokens();
        let gap = theme::space(Density::default(), Step::Sm);
        let wb = self.wb.read(cx);
        let snapshot = wb.exports_feed.snapshot();
        let mut panel = div()
            .id("research-exports-panel")
            .test_support()
            .flex()
            .flex_col()
            .gap(gap)
            .text_color(colors.text)
            .child(marked(
                "research-exports-vault-status",
                destination_notice(lang).into(),
            ));
        if !matches!(wb.load, LoadState::Ready) {
            return panel.child(super::empty_state(lang));
        }
        let dest_input = self.dest.clone();
        let left_content = div()
            .flex()
            .flex_col()
            .gap(gap)
            .child(tr(lang, "Destination"))
            .child(
                div()
                    .id("research-exports-dest")
                    .test_support()
                    .on_click(move |_, window, cx| {
                        dest_input.read(cx).focus_handle(cx).focus(window, cx)
                    })
                    .child(TextField::new(
                        "research-exports-dest-field",
                        &self.dest,
                        &colors,
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(gap)
                    .child(
                        Button::new("research-exports-csv", tr(lang, "Export CSV"), &colors)
                            .on_click(cx.listener(|this, _, _, cx| this.run(Action::Csv, cx))),
                    )
                    .child(
                        Button::new(
                            "research-exports-bundle",
                            tr(lang, "Export evidence bundle"),
                            &colors,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.run(Action::Bundle, cx))),
                    )
                    .child(
                        Button::new(
                            "research-exports-snapshot",
                            tr(lang, "Freeze snapshot"),
                            &colors,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.run(Action::Snapshot, cx))),
                    ),
            );
        let mut right = div().flex().flex_col().gap(gap);
        if let PanelState::Failed { reason }
        | PanelState::Corrupt { reason }
        | PanelState::Offline { reason } = &snapshot.state
        {
            right = right.child(marked("research-exports-error", reason.clone()));
        }
        if let Some(display) = snapshot.value {
            let repro = if lang == Lang::ZhTw {
                &display.repro_zh
            } else {
                &display.repro_en
            };
            if !repro.is_empty() {
                let wb = self.wb.clone();
                panel = panel.child(
                    div().flex().flex_wrap().items_center().gap(gap)
                        .child(div().font_weight(FontWeight::MEDIUM)
                            .child(marked("research-exports-repro", repro.clone())))
                        .child(Button::new("research-exports-checks", tr(lang, "View checks on Map"), &colors)
                            .on_click(move |_, _, cx| wb.update(cx, |wb, cx| wb.set_tab(super::Tab::Map, cx)))),
                );
            }
            for notice in &display.notices {
                if notice.kind == "unavailable" {
                    continue;
                }
                let message = match notice.message.as_str() {
                    "No evidence in the current dataset filter" => {
                        tr(lang, "No evidence in the current dataset filter").to_owned()
                    }
                    "Research home is not configured" => {
                        tr(lang, "Research home is not configured").to_owned()
                    }
                    _ => format!("{}: {}", notice.kind, notice.message),
                };
                right = right.child(marked("research-exports-error", message));
            }
            for (i, result) in display
                .results
                .iter()
                .filter(|r| r.path.is_some())
                .enumerate()
            {
                let hash = result.sha256.as_deref().unwrap_or("");
                right = right.child(marked(
                    SharedString::from(format!("research-exports-result-{i}")),
                    format!(
                        "{} · {} · {}",
                        result.path.as_ref().unwrap().display(),
                        result.rows,
                        &hash[..hash.len().min(12)]
                    ),
                ));
            }
            let handoff = display.results.iter().rev().find_map(|result| {
                if lang == Lang::ZhTw {
                    result.handoff_zh.as_ref()
                } else {
                    result.handoff.as_ref()
                }
            });
            if let Some(handoff) = handoff {
                right = right.child(marked("research-exports-handoff", handoff.clone()));
            }
        }
        if let Some(error) = &self.error {
            right = right.child(marked("research-exports-error", error.clone()));
        }
        let available = window.viewport_size().width.as_f32();
        let default = available / 2.;
        let widths = self
            .sizes
            .clone()
            .filter(|s| s.len() == 2)
            .unwrap_or_else(|| vec![default, default]);
        let left = widths[0].clamp(0., available);
        let handle = cx.entity().clone();
        let split =
            SplitHandle::new("research-exports-split", &colors).on_resize(move |delta, _, cx| {
                handle.update(cx, |this, cx| {
                    let left = (widths[0] + delta.as_f32()).clamp(0., available);
                    let next = vec![left, (available - left).max(0.)];
                    this.sizes = Some(next.clone());
                    this.wb.update(cx, |wb, cx| wb.remember_layout("research.exports", next, cx));
                    cx.notify();
                });
            });
        panel = panel.child(
            div()
                .flex()
                .w_full()
                .child(div().w(px(left)).child(left_content))
                .child(
                    div()
                        .id("research-exports-split-frame")
                        .test_support()
                        .child(split),
                )
                .child(div().flex_1().child(right)),
        );
        panel
    }
}

impl Render for ExportsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let feed = self.wb.read(cx).exports_feed.clone();
        let mut state = feed.snapshot().state;
        let active = crate::desktop::data::faults::active("research.exports.panel", cx)
            == Some(crate::desktop::data::faults::Fault::Panic);
        if active && state == PanelState::Ready {
            self.panic_pending = true;
        }
        if self.panic_pending && !active {
            state = PanelState::Failed {
                reason: "panel rendering failed".into(),
            };
        }
        let handle = cx.entity().clone();
        crate::desktop::components::panel::Panel::new("research.exports.panel", &state)
            .retry(cx.listener(|this, _, _, cx| {
                this.panic_pending = false;
                this.wb.read(cx).exports_feed.retry();
                cx.notify();
            }))
            .content(move |window, cx| {
                handle.update(cx, |this, cx| {
                    this.render_content(window, cx).into_any_element()
                })
            })
    }
}
