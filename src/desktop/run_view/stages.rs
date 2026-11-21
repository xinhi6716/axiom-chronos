use super::*;
use crate::desktop::model::Stage;

const COMPLETED_STAGE_OPACITY: f32 = 0.78;
const VERIFIED_CONNECTOR_OPACITY: f32 = 0.55;
const STAGE_MAX_WIDTH: f32 = 128.0;
const STAGE_CONNECTOR_MIN_WIDTH: f32 = 10.0;
pub(super) const STAGE_NAMES: [&str; 7] = ["Astra", "Critic", "Architect", "Build", "Full test", "Memory", "Report"];

pub(super) fn stage_tip(name: &str, lang: Lang) -> SharedString {
    let id = match name {
        "Astra" => Some("astra"), "Critic" => Some("critic"),
        "Architect" => Some("architect"), "Memory" => Some("memory-keeper"), _ => None,
    };
    if let Some(id) = id { return crate::desktop::i18n::role_tooltip(lang, id); }
    let key = match name {
        "Build" => "Build implements and checks the planned units.",
        "Full test" => "Full test checks the completed work together.",
        "Report" => "Report records the outcome of the wish.",
        _ => return name.to_owned().into(),
    };
    translate(lang, TEXT, key).into()
}

/// A stage as it should read given what its run is doing now. A stage still marked running
/// in a paused run is not running, and one still waiting in a finished run never will.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StageState {
    Done,
    Running,
    Waiting,
    Failed,
    NeedsYou,
    OnBatch,
    OnLimit,
    Skipped,
    Unfinished,
}

impl StageState {
    pub(super) fn of(phase: Phase, status: RunStatus) -> Self {
        match (phase, status) {
            (Phase::Done, _) => Self::Done,
            (Phase::Failed, _) => Self::Failed,
            (Phase::Skipped, _) => Self::Skipped,
            (_, RunStatus::Done) => Self::Unfinished,
            (Phase::Waiting, _) => Self::Waiting,
            (Phase::Running, RunStatus::Active) => Self::Running,
            (Phase::Running, RunStatus::Waiting) => Self::OnBatch,
            (Phase::Running, RunStatus::LimitWait) => Self::OnLimit,
            (Phase::Running, RunStatus::Blocked | RunStatus::Interrupted) => Self::NeedsYou,
        }
    }

    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Done => "Done",
            Self::Running => "Running",
            Self::Waiting => "Waiting",
            Self::Failed => "Failed",
            Self::NeedsYou => RunStatus::Blocked.label(),
            Self::OnBatch => RunStatus::Waiting.label(),
            Self::OnLimit => RunStatus::LimitWait.label(),
            Self::Skipped => "Skipped",
            Self::Unfinished => "Not finished",
        }
    }

    fn color(self, t: &Tokens) -> Hsla {
        match self {
            Self::Done => t.ok,
            Self::Running => t.run,
            Self::Waiting | Self::Unfinished | Self::Skipped => t.idle,
            Self::Failed | Self::NeedsYou => t.fail,
            Self::OnBatch | Self::OnLimit => t.review,
        }
    }

    fn is_current(self) -> bool {
        matches!(self, Self::Running | Self::Failed | Self::NeedsYou | Self::OnBatch | Self::OnLimit)
    }
}

pub(super) fn stage_key(name: &str) -> Option<&'static str> {
    STAGE_NAMES.iter().copied().find(|key| *key == name)
}

pub(super) fn stage_name(name: &SharedString, cx: &App) -> SharedString {
    stage_key(name).map_or_else(|| name.clone(), |key| tr(cx, TEXT, key).into())
}

fn stage_icon(state: StageState, animate: bool, t: &Tokens, d: Density) -> AnyElement {
    let color = state.color(t);
    let icon = |name: IconName| run_icon(name, Step::Lg, color, &t).into_any_element();
    match state {
        StageState::Done => icon(IconName::CircleCheck),
        StageState::Running if animate => {
            motion::Spin::new(IconName::LoaderCircle).color(color).size(theme::font(d, TypeSize::Title)).into_any_element()
        }
        StageState::Running => icon(IconName::LoaderCircle),
        StageState::Failed => icon(IconName::CircleX),
        StageState::NeedsYou => icon(IconName::CircleAlert),
        StageState::OnBatch | StageState::OnLimit => icon(IconName::Pause),
        StageState::Unfinished | StageState::Skipped => icon(IconName::Dash),
        StageState::Waiting => div()
            .size(theme::font(d, TypeSize::Caption))
            .m(theme::RADIUS_SMALL / 2.0)
            .rounded_full()
            .border_2()
            .border_color(color.opacity(crate::desktop::components::FRAME_BORDER_OPACITY))
            .into_any_element(),
    }
}

fn stage_cell(index: usize, stage: &Stage, status: RunStatus, last: bool, animate: bool, cx: &App) -> impl IntoElement {
    let t = cx.tokens();
    let state = StageState::of(stage.phase, status);
    let name = stage_name(&stage.name, cx);
    let word = tr(cx, TEXT, state.word());
    let note = stage.note.as_ref().filter(|n| !n.is_empty());
    let duty = stage_tip(&stage.name, *cx.global::<Lang>());
    let tip = match note {
        Some(note) => format!("{duty}\n{name}: {word}\n{note}"),
        None => format!("{duty}\n{name}: {word}"),
    };
    let caption: SharedString = note.cloned().unwrap_or_else(|| word.into());
    let name_color = if state.is_current() {
        t.text
    } else if state == StageState::Done {
        t.text.opacity(COMPLETED_STAGE_OPACITY)
    } else {
        t.muted
    };
    h_flex()
        .id(("stage", index))
        .map(|this| if last { this.max_w(px(STAGE_MAX_WIDTH)) } else { this.flex_1() })
        .min_w_0()
        .items_center()
        .gap(theme::space(theme::density(cx), Step::Sm))
        .tooltip(tooltip(tip))
        .child(div().flex_none().child(stage_icon(state, animate, &t, theme::density(cx))))
        .child(
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                        .font_weight(if state.is_current() { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                        .text_color(name_color)
                        .child(name),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                        .text_color(if state == StageState::Failed { t.fail } else { t.muted })
                        .child(caption),
                ),
        )
        .when(!last, |this| {
            this.child(
                div()
                    .flex_1()
                    .min_w(px(STAGE_CONNECTOR_MIN_WIDTH))
                    .h(theme::RADIUS_SMALL / 2.0)
                    .mx(theme::space(theme::density(cx), Step::Sm))
                    .bg(if state == StageState::Done { t.ok.opacity(VERIFIED_CONNECTOR_OPACITY) } else { t.border }),
            )
        })
}

pub(super) fn stage_rail(run: &Run, animate: bool, cx: &App) -> impl IntoElement {
    let t = cx.tokens();
    let rail = h_flex()
        .flex_none()
        .w_full()
        .items_center()
        .px(theme::space(theme::density(cx), Step::Xl))
        .py(theme::space(theme::density(cx), Step::Sm))
        .border_b_1()
        .border_color(t.border);
    if run.stages.is_empty() {
        return rail.text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, TEXT, "Stages have not been reported yet"));
    }
    let last = run.stages.len() - 1;
    rail.children(
        run.stages
            .iter()
            .enumerate()
            .map(|(i, stage)| stage_cell(i, stage, run.status, i == last, animate, cx)),
    )
}
