use super::nodes::{MeshTip, state_mark};
use super::text::{TABLE, fmt_a, fmt_ab};
use crate::desktop::components::{Button, tokens::ButtonVariant};
use crate::desktop::i18n::tr;
use crate::desktop::model::{Phase, Run, TextSource, Unit, UnitState};
use crate::desktop::ornament;
use crate::desktop::theme::{self, Step as SpaceStep, Tokens, TypeSize};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const FRAME_STATUS_ALPHA_1: f32 = 0.55;
const FRAME_STATUS_ALPHA_2: f32 = 0.6;

pub(super) fn legend(run: &Run, t: &Tokens, cx: &App) -> impl IntoElement {
    let d = theme::density(cx);
    let order = [UnitState::Running, UnitState::Built, UnitState::Failed, UnitState::Verified, UnitState::Pending];
    h_flex()
        .flex_wrap()
        .flex_none()
        .gap(theme::space(d, SpaceStep::Md))
        .px(theme::space(d, SpaceStep::Md))
        .py(theme::space(d, SpaceStep::Sm))
        .border_b_1()
        .border_color(t.border)
        .children(order.into_iter().enumerate().map(|(i, state)| {
            let tip = match state {
                UnitState::Running => "Running: a unit is being worked on now",
                UnitState::Built => "Built: a unit is ready for verification",
                UnitState::Failed => "Failed: a unit needs attention",
                UnitState::Verified => "Verified: a unit has passed verification",
                UnitState::Pending => "Pending: a unit is waiting to start",
            };
            let tip: SharedString = tr(cx, TABLE, tip).into();
            let n = run.count(state);
            h_flex()
                .id(("mesh-legend", i))
                .tooltip(move |_, cx| cx.new(|_| MeshTip(tip.clone())).into())
                .gap(theme::space(d, SpaceStep::Sm))
                .text_size(theme::font(d, TypeSize::Caption))
                .text_color(if n > 0 { t.text } else { t.muted })
                .child(state_mark(state, 12., t.unit(state), 0.))
                .child(tr(cx, TABLE, state.label()))
                .child(div().text_color(t.muted).child(n.to_string()))
        }))
}

fn summary_fact(d: theme::Density, t: &Tokens, label: &'static str, value: SharedString, color: Hsla) -> impl IntoElement {
    v_flex()
        .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(label))
        .child(div().text_size(theme::font(d, TypeSize::Body)).text_color(color).child(value))
}

/// What a finished run produced. Units that are not verified are named, never counted as done.
pub(super) fn summary(run: &Run, t: &Tokens, cx: &App) -> impl IntoElement {
    let d = theme::density(cx);
    let total = run.units.len();
    let verified = run.count(UnitState::Verified);
    let headline = if total > 0 && verified == total {
        fmt_a(tr(cx, TABLE, "All {a} units verified"), total)
    } else {
        fmt_ab(tr(cx, TABLE, "{a} of {b} units verified"), verified, total)
    };
    let complete = total > 0 && verified == total;
    let (test, test_color) = match run.stages.iter().find(|s| s.name.as_ref() == "Full test").map(|s| s.phase) {
        Some(Phase::Done) => (tr(cx, TABLE, "Passed"), t.ok),
        Some(Phase::Failed) => (tr(cx, TABLE, "Failed"), t.fail),
        Some(Phase::Running) => (tr(cx, TABLE, "Running"), t.run),
        _ => (tr(cx, TABLE, "Not run"), t.muted),
    };
    let cost: SharedString = run.usage.total_usd.map_or("—".into(), |usd| format!("${usd:.2}").into());
    let time: SharedString = run.elapsed.as_ref().map_or_else(|| "—".into(), |e| crate::desktop::i18n::elapsed_label(e, *cx.global::<crate::desktop::i18n::Lang>()));
    let open: Vec<&Unit> = run.units.iter().filter(|u| u.state != UnitState::Verified).collect();
    let shown = open.len().min(5);
    let report = match &run.report {
        Some(TextSource::Inline(text)) => Some(text.clone()),
        _ => None,
    };
    let report_path = match &run.report {
        Some(TextSource::Path(path)) => Some(path.clone()),
        _ => None,
    };
    ornament::frame(t, if complete { t.ok.opacity(FRAME_STATUS_ALPHA_1) } else { t.review.opacity(FRAME_STATUS_ALPHA_2) }, t.surface)
        .flex()
        .flex_col()
        .flex_none()
        .m(theme::space(d, SpaceStep::Md))
        .px(theme::space(d, SpaceStep::Lg))
        .py(theme::space(d, SpaceStep::Md))
        .gap(theme::space(d, SpaceStep::Sm))
        .child(
            h_flex()
                .gap(theme::space(d, SpaceStep::Sm))
                .child(state_mark(
                    if complete { UnitState::Verified } else { UnitState::Built },
                    15.,
                    if complete { t.ok } else { t.review },
                    0.,
                ))
                .child(div().text_size(theme::font(d, TypeSize::Title)).text_color(t.text).child(headline)),
        )
        .child(ornament::divider(t, 0.0))
        .child(
            h_flex()
                .flex_wrap()
                .gap(theme::space(d, SpaceStep::Xl))
                .child(summary_fact(d, t, tr(cx, TABLE, "Full test"), test.into(), test_color))
                .child(summary_fact(d, t, tr(cx, TABLE, "Cost"), cost, t.text))
                .child(summary_fact(d, t, tr(cx, TABLE, "Time"), time, t.text)),
        )
        .when_some(report, |this, text| this.child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).line_clamp(2).child(text)))
        .when_some(report_path, |this, path| {
            this.child(
                Button::new("mesh-open-report", tr(cx, TABLE, "Open report"), t).variant(ButtonVariant::Ghost)
                    .on_click(move |_, _, cx| crate::desktop::targets::place::open_with_system(&path, cx)),
            )
        })
        .when(!open.is_empty(), |this| {
            this.child(
                v_flex()
                    .gap(theme::space(d, SpaceStep::Xs))
                    .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(tr(cx, TABLE, "Not verified")))
                    .children(open.iter().take(shown).map(|u| {
                        h_flex()
                            .gap(theme::space(d, SpaceStep::Sm))
                            .text_size(theme::font(d, TypeSize::Caption))
                            .child(state_mark(u.state, 12., t.unit(u.state), 0.))
                            .child(div().text_color(t.text).child(u.id.clone()))
                            .child(div().text_color(t.muted).child(tr(cx, TABLE, u.state.label())))
                    }))
                    .when(open.len() > shown, |this| {
                        this.child(
                            div()
                                .text_size(theme::font(d, TypeSize::Caption))
                                .text_color(t.muted)
                                .child(fmt_a(tr(cx, TABLE, "and {a} more"), open.len() - shown)),
                        )
                    }),
            )
        })
}
