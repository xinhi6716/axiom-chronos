use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Setup,
    Shortlist,
    Estimate,
    Progress,
    Stopped,
    Changelog,
    Preview,
    Readiness,
}

fn label(lang: Lang, en: &'static str, zh: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::ZhTw => zh,
    }
}

impl Stage {
    fn settings_collapsed(self) -> bool {
        matches!(self, Self::Progress | Self::Changelog | Self::Readiness | Self::Preview)
    }
    fn current(status: Option<&PaperView>, estimated: bool) -> Self {
        let Some(status) = status else {
            return Self::Setup;
        };
        if status.running {
            Self::Progress
        } else if status.last_error.is_some() {
            Self::Stopped
        } else if !status.readiness.is_empty() {
            Self::Readiness
        } else if status.pdf.is_some() {
            Self::Preview
        } else if !status.passes.is_empty() {
            Self::Progress
        } else if !status.changelog.is_empty() {
            Self::Changelog
        } else if estimated || status.journal.is_some() {
            Self::Estimate
        } else if !status.shortlist.is_empty() {
            Self::Shortlist
        } else {
            Self::Setup
        }
    }

    fn first_section(self) -> Option<&'static str> {
        match self {
            Self::Shortlist | Self::Estimate | Self::Stopped => Some("paper.shortlist.list"),
            Self::Progress => Some("paper.progress.passes"),
            Self::Changelog => Some("paper.changelog.log"),
            Self::Preview => Some("paper.preview.document"),
            Self::Readiness => Some("paper.readiness.status"),
            Self::Setup => None,
        }
    }

    fn section_order(self, id: &str) -> u8 {
        if self.first_section() == Some(id) {
            0
        } else if self == Self::Readiness && id == "paper.preview.document" {
            1
        } else {
            2
        }
    }

    fn heading(
        self,
        status: Option<&PaperView>,
        estimated: bool,
        ack: bool,
        stale: bool,
        lang: Lang,
    ) -> String {
        match self {
            Self::Setup => "",
            Self::Shortlist => label(lang, "Choose a journal", "選擇期刊"),
            Self::Estimate if stale => label(lang, "Get a new estimate", "重新取得估算"),
            Self::Estimate if ack => label(lang, "Estimate confirmed", "估算已確認"),
            Self::Estimate if estimated => {
                label(lang, "Estimate awaiting confirmation", "估算待確認")
            }
            Self::Estimate => label(lang, "Review the estimate", "檢視估算"),
            Self::Progress => return progress::summary(status, lang),
            Self::Stopped => {
                let heading = label(lang, "Run stopped", "執行已停止");
                return match status.and_then(|status| status.last_error.as_ref()) {
                    Some((kind, _)) => format!("{heading} · {kind}"),
                    None => heading.into(),
                };
            }
            Self::Changelog => label(lang, "Review manuscript changes", "檢視稿件變更"),
            Self::Preview => label(lang, "Manuscript preview", "稿件預覽"),
            Self::Readiness if status.is_some_and(|s| s.readiness.iter().all(|gate| gate.ok)) => {
                if status.is_some_and(|s| s.pdf.is_some()) {
                    label(
                        lang,
                        "Readiness checks complete · Open the manuscript",
                        "就緒檢查已完成 · 開啟稿件",
                    )
                } else {
                    label(
                        lang,
                        "Readiness checks complete · PDF unavailable",
                        "就緒檢查已完成 · 目前無法開啟 PDF",
                    )
                }
            }
            Self::Readiness => label(
                lang,
                "Review the remaining readiness checks",
                "檢視尚待處理的就緒檢查",
            ),
        }
        .into()
    }
}

#[::core::prelude::v1::test]
fn paper_stage_controls_actions_and_settings() {
    use crate::desktop::ux::seams::{GateRow, JournalRow};

    let mut status = PaperView::default();
    let setup = Stage::current(Some(&status), false);
    status.journal = Some(JournalRow::default());
    let estimate = Stage::current(Some(&status), true);
    status.running = true;
    let running = Stage::current(Some(&status), true);
    status.running = false;
    status.pdf = Some("manuscript.pdf".into());
    let preview = Stage::current(Some(&status), true);
    status.readiness.push(GateRow { label: "Review".into(), ok: true, detail: None });
    let readiness = Stage::current(Some(&status), true);
    // (estimate, start, cancel, summary, settings collapsed)
    let rows = [
        (setup, false, false, false, (true, false, false, true, false)),
        (estimate, true, false, false, (false, false, false, true, false)),
        (estimate, true, true, false, (false, true, false, true, false)),
        (running, true, false, true, (false, false, true, false, true)),
        (running, false, true, true, (false, false, true, false, true)),
        (running, true, false, false, (false, false, false, true, true)),
        (readiness, true, false, false, (false, false, false, true, true)),
        (preview, true, false, false, (false, false, false, true, true)),
        (readiness, false, false, false, (true, false, false, true, true)),
        (readiness, true, true, false, (false, true, false, true, true)),
        (preview, false, false, false, (true, false, false, true, true)),
        (preview, true, true, false, (false, true, false, true, true)),
    ];
    let wrong: Vec<_> = rows.into_iter().filter_map(|(stage, estimated, can_start, running, expected)| {
        let actions = stage.actions(estimated, can_start, running);
        let got = (actions.estimate, actions.start, actions.cancel, actions.summary, stage.settings_collapsed());
        (got != expected).then(|| format!(
            "{stage:?} estimated={estimated} can_start={can_start} running={running}: got {got:?}, want {expected:?}"
        ))
    }).collect();
    assert!(wrong.is_empty(), "stage actions differ:\n{}", wrong.join("\n"));
}

pub(super) struct StageActions {
    pub(super) estimate: bool,
    pub(super) start: bool,
    pub(super) cancel: bool,
    /// Whether the current estimate and its Acknowledge control are shown.
    pub(super) summary: bool,
}

#[::core::prelude::v1::test]
fn round5_paper_failure_before_first_pass_offers_retry() {
    let status = PaperView { last_error: Some(("estimate_changed".into(), "estimate has changed".into())), ..PaperView::default() };
    let stage = Stage::current(Some(&status), true);
    assert_eq!(stage.heading(Some(&status), true, false, false, Lang::En), "Run stopped · estimate_changed");
    assert_eq!(stage.heading(Some(&status), true, false, false, Lang::ZhTw), "執行已停止 · estimate_changed");
    assert!(stage.actions(false, false, false).estimate);
    assert!(stage.actions(true, true, false).start);
}

impl Stage {
    fn estimate_is_primary(self) -> bool {
        matches!(self, Self::Estimate | Self::Stopped)
    }

    /// While a run is active only Cancel is offered. Otherwise every stage, including the
    /// ones after a finished run, can get an estimate, acknowledge it and start again.
    fn actions(self, estimated: bool, can_start: bool, running: bool) -> StageActions {
        StageActions {
            estimate: !running && !estimated,
            start: !running && can_start,
            cancel: running,
            summary: !running,
        }
    }
}

impl Render for PaperPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.update_status(window, cx);
        self.update_preview();
        if matches!(self.preview, Some(PreviewView::Ready(_))) && !capture_content_ready(cx) {
            cx.set_global(PreviewReady);
        }
        let lang = *cx.global::<Lang>();
        let t = cx.tokens();
        let state = self.state.clone();
        let density = theme::density(cx);
        let full_spacing =
            crate::desktop::layout::Breakpoint::of(f32::from(window.viewport_size().width))
                != crate::desktop::layout::Breakpoint::Narrow;
        let stage = Stage::current(self.status.as_ref(), self.estimate.is_some());
        let stage_heading = stage.heading(
            self.status.as_ref(),
            self.estimate.is_some(),
            self.ack,
            self.estimate_stale,
            lang,
        );
        let mut page = v_flex()
            .id("paper-page")
            .test_support()
            .size_full()
            .p(theme::space(density, if full_spacing { theme::Step::Md } else { theme::Step::Sm }))
            .gap(theme::space(density, if full_spacing { theme::Step::Sm } else { theme::Step::Xs }))
            .text_color(t.text)
            .child(
                div()
                    .id("action:paper.back")
                    .test_support()
                    .flex()
                    .items_start()
                    .child(
                        Button::new("paper-back", tr(lang, "Back"), &t)
                            .on_click(move |_, _, cx| state.update(cx, |s, cx| s.close_page(cx)))
                            .test_text(tr(lang, "Back")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::space(density, theme::Step::Sm))
                    .when(full_spacing, |title| {
                        title
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(theme::font(density, theme::TypeSize::Heading))
                    })
                    .child(tr(lang, "Write paper").test_text(tr(lang, "Write paper")))
                    .when(!full_spacing && stage != Stage::Setup, |title| {
                        title.child(marked("paper-stage", stage_heading.clone()))
                    }),
            );
        if self.service.is_none() {
            return page
                .child(tr(lang, "Service unavailable"))
                .into_any_element();
        }
        if let Some(e) = self.error.clone() {
            page = page.child(marked("paper-error", e));
        }
        let mut status_content = v_flex();
        if let Some(e) = self.status_error.clone() {
            status_content = status_content.child(marked("paper-error", e));
        }
        if let Some(s) = &self.status {
            if let Some((kind, reason)) = &s.last_error {
                status_content =
                    status_content.child(marked("paper-error", format!("{kind}: {reason}")));
            }
            for gate in &s.steps {
                if let Some(detail) = &gate.detail {
                    status_content = status_content.child(marked(
                        "paper-error",
                        format!(
                            "{} · {} · {detail}",
                            step_label(lang, &gate.label),
                            if gate.ok { "✓" } else { "✗" }
                        ),
                    ));
                }
            }
        } else {
            status_content = status_content.child(tr(lang, "Loading"));
        }
        if crate::desktop::data::faults::active("paper.page", cx)
            == Some(crate::desktop::data::faults::Fault::Panic)
        {
            self.status_panel_panicked = true;
        }
        let feed = self.feed.clone();
        let mut panel_state = feed
            .as_ref()
            .map(|f| f.snapshot().state)
            .unwrap_or(crate::desktop::components::panel::PanelState::Ready);
        if self.status_panel_panicked {
            panel_state = crate::desktop::components::panel::PanelState::Failed {
                reason: "panel rendering failed".into(),
            };
        }
        page = page.child(
            crate::desktop::components::panel::Panel::new("paper.page", &panel_state)
                .retry(cx.listener(move |this, _, _, cx| {
                    this.status_panel_panicked = false;
                    if let Some(feed) = &feed {
                        feed.retry();
                    }
                    cx.notify();
                }))
                .content(move |_, _| status_content.into_any_element()),
        );
        if full_spacing && stage != Stage::Setup {
            let heading = stage_heading;
            page = page.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(theme::font(density, theme::TypeSize::Title))
                    .child(marked("paper-stage", heading)),
            );
        }
        let collapsible = stage.settings_collapsed();
        let form = v_flex()
            .id("paper.form.panel")
            .test_support()
            .when(collapsible, |form| {
                use gpui_kit::component::IconName;
                let header = label(lang, "Models and journal settings", "模型與期刊設定");
                form.child(Button::new("paper-settings", header, &t)
                    .variant(ButtonVariant::Ghost)
                    .leading_icon(if self.settings_expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings_expanded = !this.settings_expanded;
                        cx.notify();
                    }))
                    .test_text(header))
            })
            .when(!collapsible && full_spacing && stage != Stage::Setup, |form| {
                form.child(marked(
                    "paper-settings",
                    label(lang, "Models and journal settings", "模型與期刊設定").into(),
                ))
            })
            .when(!collapsible || self.settings_expanded, |form| {
                form.child(self.form.render(lang, self.models_loaded && stage == Stage::Setup, self.pending, cx))
            });
        let form = self.panel("paper.form.panel", form.into_any_element(), cx);
        let section_status = |id| {
            self.panel_feeds
                .get(id)
                .and_then(|feed| feed.snapshot().value)
        };
        let list_status = section_status("paper.shortlist.list");
        let passes_status = section_status("paper.progress.passes");
        let logs_status = section_status("paper.changelog.log");
        let readiness_status = section_status("paper.readiness.status");
        let list = v_flex()
            .id("paper.shortlist.list")
            .test_support()
            .children(shortlist::render(list_status.as_deref(), lang, cx));
        let list = self.panel("paper.shortlist.list", list.into_any_element(), cx);
        let passes = div()
            .flex()
            .when(stage == Stage::Progress, |passes| passes.flex_col())
            .when(stage != Stage::Progress, |passes| passes.flex_wrap())
            .when(full_spacing, |passes| {
                passes.gap(theme::space(density, theme::Step::Xs))
            })
            .id("paper.progress.passes")
            .test_support()
            .children(progress::render(passes_status.as_deref(), lang, &t));
        let passes = self.panel("paper.progress.passes", passes.into_any_element(), cx);
        let logs = v_flex()
            .id("paper.changelog.log")
            .test_support()
            .children(changelog::render(logs_status.as_deref(), lang));
        let logs = self.panel("paper.changelog.log", logs.into_any_element(), cx);
        let preview = v_flex()
            .id("paper.preview.document")
            .test_support()
            .children(preview::render(
                self.preview.as_ref(),
                self.preview_pdf.is_some(),
                stage == Stage::Preview || stage == Stage::Readiness,
                lang,
                cx,
            ));
        let preview = self.panel("paper.preview.document", preview.into_any_element(), cx);
        let mut readiness = v_flex()
            .id("paper.readiness.status")
            .test_support();
        if let Some(status) = &readiness_status {
            if !status.readiness.is_empty() {
                readiness = readiness.child(marked("paper-readiness-label", tr(lang, "Readiness").into()));
            }
            for gate in &status.readiness {
                readiness = readiness.child(marked(
                    "paper-readiness-condition",
                    format!(
                        "{} · {} · {}",
                        step_label(lang, &gate.label),
                        if gate.ok { "✓" } else { "✗" },
                        gate.detail.as_deref().map_or(
                            "",
                            |detail| if detail == "Review complete" {
                                label(lang, "Review complete", "審查完成")
                            } else {
                                detail
                            }
                        )
                    ),
                ));
            }
        }
        let readiness = self.panel("paper.readiness.status", readiness.into_any_element(), cx);
        let mut sections = vec![
            ("paper.progress.passes", passes),
            ("paper.changelog.log", logs),
            ("paper.preview.document", preview),
            ("paper.shortlist.list", list),
            ("paper.readiness.status", readiness),
        ];
        // Make an unavailable section's retry visible without hiding its siblings.
        sections.sort_by_key(|(id, _)| {
            let failed = self.panel_panics.contains(id)
                || self.panel_feeds.get(id).is_some_and(|feed| {
                    !matches!(
                        feed.snapshot().state,
                        crate::desktop::components::panel::PanelState::Ready
                    )
                });
            (!failed, stage.section_order(id))
        });
        let form = div()
            .w(relative(if !full_spacing || stage == Stage::Setup {
                theme::paper_tokens::FORM_SHARE_WIDE
            } else {
                theme::paper_tokens::FORM_SHARE
            }))
            .flex_shrink_0()
            .h_full()
            .min_w_0()
            .min_h_0()
            .child(div().size_full().overflow_y_scrollbar().child(form));
        let workspace = v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .when(full_spacing, |side| side.gap(theme::space(density, theme::Step::Sm)))
            .overflow_y_scrollbar()
            .text_size(theme::font(
                density,
                if !full_spacing || stage == Stage::Setup {
                    theme::TypeSize::Caption
                } else {
                    theme::TypeSize::Body
                },
            ))
            .line_height(if !full_spacing || stage == Stage::Setup {
                theme::font(density, theme::TypeSize::Caption) * (4. / 3.)
            } else {
                theme::paper_tokens::SIDE_BODY_LINE_HEIGHT
            })
            .children(sections.into_iter().map(|(_, element)| element));
        let content = gpui_kit::component::h_flex()
            .items_start()
            .flex_1()
            .min_h_0()
            .gap(theme::space(density, theme::Step::Sm));
        let content = if stage == Stage::Setup {
            content.child(form).child(workspace)
        } else {
            content.child(workspace).child(form)
        };
        let chosen = self.has_chosen_journal();
        let running = self.status.as_ref().is_some_and(|s| s.running);
        let busy = self.pending || running;
        let actions = stage.actions(
            self.estimate.is_some() && !self.estimate_stale,
            start_with_estimate(chosen, self.estimate.as_ref(), self.ack, busy),
            running,
        );
        let estimate = self.render_estimate(lang, &t, stage.estimate_is_primary(), &actions, cx);
        let page = if stage.estimate_is_primary() {
            page.child(estimate).child(content)
        } else {
            page.child(content).child(estimate)
        };
        page.when(actions.start, |page| page.child(self.render_start(lang, &t, stage.estimate_is_primary(), cx)))
            .into_any_element()
    }
}

#[::core::prelude::v1::test]
fn review_stages_promote_the_next_pass_and_readiness() {
    use crate::desktop::ux::seams::{GateRow, PassRow};

    let mut status = PaperView {
        passes: (1..=2)
            .map(|number| PassRow {
                number,
                status: "Ok".into(),
            })
            .collect(),
        ..PaperView::default()
    };
    let stage = Stage::current(Some(&status), true);
    assert_eq!(stage.first_section(), Some("paper.progress.passes"));
    assert_eq!(
        stage.heading(Some(&status), true, false, false, Lang::En),
        "2 of 4 passes complete · Next pass 3 · Gemini"
    );
    status.readiness.push(GateRow {
        label: "Review".into(),
        ok: true,
        detail: None,
    });
    let stage = Stage::current(Some(&status), true);
    assert_eq!(stage.first_section(), Some("paper.readiness.status"));
    assert_eq!(
        stage.heading(Some(&status), true, false, false, Lang::ZhTw),
        "就緒檢查已完成 · 目前無法開啟 PDF"
    );
    status.pdf = Some("manuscript.pdf".into());
    assert!(
        stage.section_order("paper.preview.document")
            < stage.section_order("paper.progress.passes")
    );
    assert_eq!(
        stage.heading(Some(&status), true, false, false, Lang::En),
        "Readiness checks complete · Open the manuscript"
    );
}
