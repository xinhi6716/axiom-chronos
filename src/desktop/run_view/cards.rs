//! Setup problems, the no-run state, the summary when a run ends and the graph column.
use super::*;

/// The dim portrait behind the no-runs state.
const PORTRAIT_SIDE: f32 = 260.0;
const CHECK_LABEL_WIDTH: f32 = 104.0;
const EMPTY_CARD_MAX_WIDTH: f32 = 640.0;
const SUMMARY_CARD_MAX_WIDTH: f32 = 560.0;
const FAILURE_BORDER_OPACITY: f32 = 0.4;
const SUMMARY_BACKDROP_OPACITY: f32 = 0.72;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::component::ElementExt as _;

impl RunView {
    pub(super) fn setup_card(&self, failures: &[&Check], cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let state = self.state.clone();
        let settings = self.state.clone();
        v_flex()
            .w_full()
            .gap(theme::space(theme::density(cx), Step::Sm))
            .px(theme::space(theme::density(cx), Step::Lg))
            .py(theme::space(theme::density(cx), Step::Md))
            .rounded(theme::RADIUS)
            .bg(t.surface)
            .border_1()
            .border_color(t.fail.opacity(FAILURE_BORDER_OPACITY))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(theme::space(theme::density(cx), Step::Md))
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap(theme::space(theme::density(cx), Step::Sm))
                            .text_size(theme::font(theme::density(cx), TypeSize::Body))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child(run_icon(IconName::TriangleAlert, Step::Lg, t.fail, &t))
                            .child(div().min_w_0().truncate().child(tr(cx, TEXT, "Chronos cannot start a wish yet"))),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap(theme::space(theme::density(cx), Step::Xs))
                            .child(
                                Button::new("setup-settings", tr(cx, TEXT, "Open Settings"), &t).variant(ButtonVariant::Ghost).on_click(move |_, _, cx| settings.update(cx, |s, cx| s.set_view(Screen::Doctor, cx))),
                            )
                            .child(
                                Button::new("setup-recheck", tr(cx, TEXT, "Check again"), &t).variant(ButtonVariant::Secondary).leading_icon(IconName::RefreshCw).on_click(move |_, _, cx| {
                                        state.update(cx, |s, cx| s.recheck(cx))
                                    }),
                            ),
                    ),
            )
            .children(failures.iter().enumerate().map(|(i, check)| {
                let fix = fix_hint(&check.name);
                let detail: SharedString = without_fix(&check.detail, fix).to_owned().into();
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(theme::space(theme::density(cx), Step::Md))
                    .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                    .child(
                        h_flex()
                            .w(px(CHECK_LABEL_WIDTH))
                            .flex_none()
                            .gap(theme::space(theme::density(cx), Step::Sm))
                            .items_center()
                            .text_color(t.text)
                            .font_weight(FontWeight::MEDIUM)
                            .child(run_icon(IconName::CircleX, Step::Md, t.fail, &t))
                            .child(div().min_w_0().truncate().child(check.name.clone())),
                    )
                    .child(
                        v_flex()
                            .id(("setup-check", i))
                            .flex_1()
                            .min_w_0()
                            .gap(theme::space(theme::density(cx), Step::Xs))
                            .tooltip(tooltip(check.detail.clone()))
                            .child(div().w_full().text_color(t.text).line_clamp(2).child(detail))
                            .when_some(fix, |this, fix| {
                                this.child(div().w_full().text_color(t.muted).child(tr(cx, TEXT, fix)))
                            }),
                    )
            }))
    }

    pub(super) fn retry_note(&self, message: SharedString, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let state = self.state.clone();
        h_flex().w_full().items_center().gap(theme::space(theme::density(cx), Step::Sm))
            .px(theme::space(theme::density(cx), Step::Lg))
            .child(ornament::stale_note(&t, message))
            .child(Button::new("retry-runs", tr(cx, TEXT, "Try again"), &t).variant(ButtonVariant::Ghost).on_click(move |_, _, cx| state.update(cx, |s, cx| s.retry(FeedKind::Runs, cx))))
    }

    pub(super) fn no_run(&self, no_runs: bool, failures: &[&Check], cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let blocked = !failures.is_empty();
        let compose = self.state.clone();
        let wishes = self.state.clone();
        let (title, description) = if no_runs {
            (
                "Start with a wish",
                "Say what you want done. Chronos plans it, builds it and checks every piece.",
            )
        } else {
            ("No wish is open", "Open one from Wishes, or make a new one.")
        };
        v_flex()
            .id("run-empty")
            .size_full()
            .items_center()
            .justify_center()
            .gap(theme::space(theme::density(cx), Step::Xl))
            .p(theme::space(theme::density(cx), Step::Xxl))
            .overflow_y_scrollbar()
            .child(ornament::portrait_backdrop(&t, PORTRAIT_SIDE, cx.theme().is_dark()))
            .when_some(self.first_day_card(cx), |this, card| {
                this.child(div().w_full().max_w(px(EMPTY_CARD_MAX_WIDTH)).child(card))
            })
            .when(blocked, |this| {
                this.child(div().w_full().max_w(px(EMPTY_CARD_MAX_WIDTH)).child(self.setup_card(failures, cx)))
            })
            .child(
                crate::desktop::components::EmptyState::new("run-empty-message", tr(cx, TEXT, title), &t)
                    .description(tr(cx, TEXT, description))
                    .action(v_flex().gap(theme::space(theme::density(cx), Step::Sm))
                        .child(Button::new("make-a-wish", tr(cx, TEXT, "Make a wish"), &t).gold_leaf().disabled(blocked)
                            .on_click(move |_, _, cx| compose.update(cx, |s, cx| s.set_composing(true, cx))))
                        .when(!no_runs, |this| this.child(Button::new("open-wishes", tr(cx, TEXT, "Open Wishes"), &t)
                            .variant(ButtonVariant::Ghost).on_click(move |_, _, cx| wishes.update(cx, |s, cx| s.set_view(Screen::Wishes, cx))))))
            )
    }

    pub(super) fn summary_tile(label: &'static str, cx: &App) -> Div {
        let t = cx.tokens();
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(theme::space(theme::density(cx), Step::Xs))
            .px(theme::space(theme::density(cx), Step::Md))
            .py(theme::space(theme::density(cx), Step::Md))
            .rounded(theme::RADIUS)
            .bg(t.raised)
            .child(div().truncate().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, TEXT, label)))
    }

    pub(super) fn attention_list(&self, run: &Run, summary: &Summary, driver: &mut motion::Driver, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.tokens();
        let mut rows: Vec<AnyElement> = summary
            .unverified
            .iter()
            .map(|&index| {
                let unit = &run.units[index];
                let (title, tooltip) = attention_title(work::plain(cx, &unit.title));
                let color = t.unit(unit.state);
                let state = self.state.clone();
                let hover_key: SharedString = format!("hover:{}", unit.id).into();
                let selection_key: SharedString = format!("sel:{}", unit.id).into();
                let lift = self.glows.value(&hover_key, driver);
                let selected = self.glows.value(&selection_key, driver);
                ornament::raised_card(&t, lift, selected)
                    .id(("attention-card", index))
                    .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                        let reduce = this.state.read(cx).reduce_motion;
                        this.glows.set(&hover_key, if *inside { 1.0 } else { 0.0 }, motion::now(cx), reduce);
                        cx.notify();
                    }))
                    .child(Button::new(("attention-unit", index), title, &t).variant(ButtonVariant::Ghost).tooltip(tooltip).on_click(move |_, _, cx| state.update(cx, |s, cx| s.select(Selection::Unit(index), cx))))
                    .into_any_element()
            })
            .collect();
        let line = |id: (&'static str, usize), icon: IconName, color: Hsla, text: SharedString| {
            h_flex()
                .id(id)
                .w_full()
                .min_w_0()
                .gap(theme::space(theme::density(cx), Step::Sm))
                .px(theme::space(theme::density(cx), Step::Sm))
                .py(theme::space(theme::density(cx), Step::Xs))
                .items_start()
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .tooltip(tooltip(text.clone()))
                .child(div().flex_none().mt(theme::space(theme::density(cx), Step::Xs)).child(run_icon(icon, Step::Md, color, &t)))
                .child(div().flex_1().min_w_0().line_clamp(2).text_color(t.text).child(text))
                .into_any_element()
        };
        rows.extend(
            run.stages
                .iter()
                .enumerate()
                .filter(|(_, s)| s.phase == Phase::Failed && !s.name.eq_ignore_ascii_case(FULL_TEST))
                .map(|(i, s)| {
                    let name = stage_name(&s.name, cx);
                    let mut text = tr(cx, TEXT, "{stage} failed").replace("{stage}", &name);
                    if let Some(note) = s.note.as_ref().filter(|n| !n.is_empty()) {
                        text.push_str(&format!(" · {note}"));
                    }
                    line(("attention-stage", i), IconName::CircleX, t.fail, text.into())
                }),
        );
        rows.extend(
            usage::warning_texts(run, *cx.global::<Lang>())
                .into_iter()
                .enumerate()
                .map(|(i, w)| line(("attention-warning", i), IconName::TriangleAlert, t.review, w)),
        );
        rows
    }

    pub(super) fn summary(&self, run: &Run, summary: &Summary, driver: &mut motion::Driver, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let (headline, count) = summary.headline();
        let headline: SharedString = match count {
            Some(count) => counted(headline, count, cx),
            None => tr(cx, TEXT, headline).into(),
        };
        let (accent, icon) = match summary.verdict {
            Verdict::Clean => (t.ok, IconName::CircleCheck),
            Verdict::TestFailed => (t.fail, IconName::CircleX),
            Verdict::NotVerified if run.count(UnitState::Failed) > 0 => (t.fail, IconName::TriangleAlert),
            Verdict::NotVerified | Verdict::TestNotRun | Verdict::NoUnits => (t.review, IconName::TriangleAlert),
        };
        let units_value: SharedString = if summary.total == 0 {
            UNKNOWN.into()
        } else {
            format!("{} / {}", summary.verified, summary.total).into()
        };
        let (test_word, test_color, test_icon): (&'static str, Hsla, Option<IconName>) = match summary.full_test {
            FullTest::Passed => ("Passed", t.ok, Some(IconName::CircleCheck)),
            FullTest::Failed => ("Failed", t.fail, Some(IconName::CircleX)),
            FullTest::NotRun => ("Did not run", t.review, Some(IconName::Dash)),
            FullTest::Unknown => (UNKNOWN, t.muted, None),
        };
        let attention = self.attention_list(run, summary, driver, cx);
        let attention_count = attention.len();
        let report = self.report_link(run, cx);
        let inline_report = match (&run.report, self.report_open) {
            (Some(TextSource::Inline(text)), true) => Some(beginning(text, LONG_TEXT_CHARS)),
            _ => None,
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p(theme::space(theme::density(cx), Step::Lg))
            .bg(t.canvas.opacity(SUMMARY_BACKDROP_OPACITY))
            .child(
                ornament::frame(&t, accent.opacity(crate::desktop::components::FRAME_BORDER_OPACITY), t.surface)
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(SUMMARY_CARD_MAX_WIDTH))
                    .max_h_full()
                    .child(
                        h_flex()
                            .flex_none()
                            .w_full()
                            .items_center()
                            .gap(theme::space(theme::density(cx), Step::Md))
                            .px(theme::space(theme::density(cx), Step::Lg))
                            .pt(theme::space(theme::density(cx), Step::Lg))
                            .pb(theme::space(theme::density(cx), Step::Md))
                            .child(run_icon(icon, Step::Lg, accent, &t))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(theme::font(theme::density(cx), TypeSize::Title))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child(headline),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("summary-body")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .gap(theme::space(theme::density(cx), Step::Md))
                            .px(theme::space(theme::density(cx), Step::Lg))
                            .pb(theme::space(theme::density(cx), Step::Md))
                            .overflow_y_scrollbar()
                            .child(
                                h_flex()
                                    .flex_none()
                                    .w_full()
                                    .items_stretch()
                                    .gap(theme::space(theme::density(cx), Step::Sm))
                                    .child(
                                        Self::summary_tile("Units verified", cx)
                                            .child(
                                                div()
                                                    .text_size(theme::font(theme::density(cx), TypeSize::Heading))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(t.text)
                                                    .child(units_value),
                                            )
                                            .child(Progress::new("summary-units", summary.fraction(), &t)),
                                    )
                                    .child(
                                        Self::summary_tile(FULL_TEST, cx)
                                            .child(
                                                h_flex()
                                                    .gap(theme::space(theme::density(cx), Step::Sm))
                                                    .items_center()
                                                    .text_size(theme::font(theme::density(cx), TypeSize::Heading))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(test_color)
                                                    .when_some(test_icon, |this, icon| {
                                                        this.child(run_icon(icon, Step::Lg, t.text, &t))
                                                    })
                                                    .child(tr(cx, TEXT, test_word)),
                                            )
                                            .when_some(summary.full_test_note.clone(), |this, note| {
                                                this.child(div().truncate().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(note))
                                            }),
                                    )
                                    .child(
                                        Self::summary_tile("Cost", cx)
                                            .child(
                                                div()
                                                    .text_size(theme::font(theme::density(cx), TypeSize::Heading))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(t.text)
                                                    .child(cost_text(run.usage.total_usd)),
                                            )
                                            .child(div().truncate().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(
                                                cx,
                                                TEXT,
                                                if run.usage.total_usd.is_some() { "API-price equivalent" } else { "Not reported" },
                                            ))),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_none()
                                    .w_full()
                                    .gap(theme::space(theme::density(cx), Step::Xs))
                                    .when(attention_count > 0, |this| {
                                        this.child(
                                            ornament::section_label(&t, tr(cx, TEXT, "What needs attention")),
                                        )
                                    })
                                    .when(summary.verdict == Verdict::Clean && attention_count == 0, |this| {
                                        this.child(
                                            h_flex()
                                                .gap(theme::space(theme::density(cx), Step::Sm))
                                                .px(theme::space(theme::density(cx), Step::Sm))
                                                .py(theme::space(theme::density(cx), Step::Xs))
                                                .items_center()
                                                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                                                .text_color(t.text)
                                                .child(run_icon(IconName::Check, Step::Md, t.ok, &t))
                                                .child(tr(cx, TEXT, "Nothing needs attention")),
                                        )
                                    })
                                    .children(attention),
                            )
                            .when_some(inline_report, |this, (text, cut)| {
                                this.child(
                                    v_flex()
                                        .flex_none()
                                        .w_full()
                                        .gap(theme::space(theme::density(cx), Step::Xs))
                                        .p(theme::space(theme::density(cx), Step::Md))
                                        .rounded(theme::RADIUS)
                                        .bg(t.raised)
                                        .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                                        .text_color(t.text)
                                        .child(div().w_full().max_w(theme::READ_WIDTH).whitespace_normal().child(SharedString::from(text.to_owned())))
                                        .when(cut, |this| {
                                            this.child(div().text_color(t.muted).child(tr(
                                                cx,
                                                TEXT,
                                                "The report is longer than this. Only its beginning is shown.",
                                            )))
                                        }),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(theme::space(theme::density(cx), Step::Sm))
                            .px(theme::space(theme::density(cx), Step::Lg))
                            .py(theme::space(theme::density(cx), Step::Md))
                            .border_t_1()
                            .border_color(t.border)
                            .child(report)
                            .child(
                                Button::new("see-graph", tr(cx, TEXT, "See the graph"), &t).variant(ButtonVariant::Secondary).on_click({
                                        let session = run.session.clone();
                                        cx.listener(move |this, _, _, cx| {
                                            this.hidden_summaries.insert(session.clone());
                                            cx.notify();
                                        })
                                    }),
                            ),
                    ),
            )
    }

    pub(super) fn report_link(&self, run: &Run, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        match run.report.clone() {
            None => div()
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.muted)
                .child(tr(cx, TEXT, "No report was written"))
                .into_any_element(),
            Some(TextSource::Path(path)) => Button::new("open-report", tr(cx, TEXT, "Open the report"), &t).variant(ButtonVariant::Ghost).leading_icon(IconName::FileText).tooltip(path.display().to_string()).on_click(cx.listener(move |this, _, window, cx| {
                    this.open_path(path.clone(), "That report file no longer exists", window, cx)
                })).into_any_element(),
            Some(TextSource::Inline(_)) => Button::new("open-report", tr(cx, TEXT, if self.report_open { "Hide the report" } else { "Open the report" }), &t).variant(ButtonVariant::Ghost).leading_icon(IconName::FileText).on_click(cx.listener(|this, _, _, cx| {
                    this.report_open = !this.report_open;
                    cx.notify();
                })).into_any_element(),
        }
    }

    pub(super) fn graph_column(&self, run: &Run, driver: &mut motion::Driver, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let summary = (run.status == RunStatus::Done).then(|| Summary::of(run));
        let hidden = self.hidden_summaries.contains(&run.session);
        let session = run.session.clone();
        column(self.mesh.clone())
            .relative()
            .map(|this| match &summary {
                Some(summary) if !hidden => this.child(self.summary(run, summary, driver, cx)).into_any_element(),
                Some(_) => this
                    .child(
                        h_flex().absolute().top_3().left_0().right_0().justify_center().child(
                            Button::new("show-summary", tr(cx, TEXT, "Show the summary"), &t).variant(ButtonVariant::Secondary).leading_icon(IconName::FileText).on_click(cx.listener(move |this, _, _, cx| {
                                    this.hidden_summaries.remove(&session);
                                    cx.notify();
                                })),
                        ),
                    )
                    .into_any_element(),
                None => this.into_any_element(),
            })
    }
}
