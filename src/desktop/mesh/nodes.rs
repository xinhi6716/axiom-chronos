use super::Mesh;
use super::geometry::{Pt, Rect};
use super::labels::{TIP_MAX_H, TIP_W, label_obstacles, place_tip, tip_rect};
use super::layout::{CHIP_MIN_W, ChipBox, ModuleBox, Node, module_state};
use super::text::{PlainTitle, TABLE, current_stage, fmt_a, fmt_ab, plain_title, stage_label, stage_role};
use crate::desktop::i18n::{self, Lang, tr};
use crate::desktop::model::{Run, Unit, UnitState};
use crate::desktop::motion::mix;
use crate::desktop::ornament;
use crate::desktop::theme::{self, Step as SpaceStep, Tokened as _, Tokens, TypeSize};
use gpui_kit::base::{TestSupportExt as _, TestTextExt as _};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;

/// Below this chip height on screen, chips and cards are drawn without words.
const LABEL_MIN_CHIP_H: f32 = 20.0;

const STATE_FADE_1: f32 = 1.0;
const OPTION_FADE: f32 = 1.0;
const SHADOW_OFFSET_1: f32 = 0.0;
const SHADOW_OFFSET_2: f32 = 0.0;
const SHADOW_SPREAD: f32 = 0.0;
const PENDING_BORDER_ALPHA: f32 = 0.8;
const BUILT_BORDER_ALPHA_1: f32 = 0.6;
const VERIFIED_BORDER_ALPHA: f32 = 0.85;
const VERIFIED_GLOW_ALPHA_1: f32 = 0.22;
const VERIFIED_GLOW_ALPHA_2: f32 = 0.16;
const FAILED_BORDER_ALPHA_1: f32 = 0.75;
const FOCUS_LEFT_INSET: f32 = 4.0;
const FOCUS_TOP_INSET: f32 = 4.0;
const FOCUS_WIDTH_INSET: f32 = 8.0;
const FOCUS_HEIGHT_INSET: f32 = 8.0;
const FOCUS_BORDER_WIDTH: f32 = 1.5;
const FOCUS_BORDER_ALPHA: f32 = 0.9;
const CARD_HOVER_ALPHA: f32 = 0.7;
const BODY_FADE_1: f32 = 1.0;
const CARD_TEXT_SCALE_1: f32 = 13.0;
const CARD_TEXT_SCALE_2: f32 = 12.0;
const CARD_TEXT_SCALE_3: f32 = 20.0;
const COUNT_TEXT_SCALE_1: f32 = 12.0;
const COUNT_TEXT_SCALE_2: f32 = 12.0;
const COUNT_TEXT_SCALE_3: f32 = 18.0;
const CARD_GAP_SCALE_1: f32 = 3.0;
const CARD_GAP_SCALE_2: f32 = 5.0;
const CARD_LEFT_PADDING_SCALE_1: f32 = 4.0;
const CARD_LEFT_PADDING_SCALE_2: f32 = 8.0;
const CARD_RIGHT_PADDING_SCALE_1: f32 = 8.0;
const CARD_RIGHT_PADDING_SCALE_2: f32 = 14.0;
const CARD_CONTENT_GAP_SCALE_1: f32 = 5.0;
const CARD_CONTENT_GAP_SCALE_2: f32 = 8.0;
const PROGRESS_HEIGHT_SCALE_1: f32 = 2.0;
const PROGRESS_HEIGHT_SCALE_2: f32 = 1.0;
const PROGRESS_HEIGHT_SCALE_3: f32 = 4.0;
const PROGRESS_TRACK_ALPHA: f32 = 0.6;
const PROGRESS_QUIET_ALPHA: f32 = 0.55;
const CHIP_HOVER_ALPHA: f32 = 0.7;
const CHIP_RADIUS_SCALE_1: f32 = 3.0;
const CHIP_RADIUS_SCALE_2: f32 = 3.0;
const COMPACT_PADDING_SCALE_1: f32 = 6.0;
const COMPACT_PADDING_SCALE_2: f32 = 4.0;
const COMPACT_FILL_ALPHA: f32 = 0.18;
const CHIP_TEXT_SCALE_1: f32 = 12.0;
const CHIP_TEXT_SCALE_2: f32 = 12.0;
const CHIP_TEXT_SCALE_3: f32 = 18.0;
const CHIP_GAP_SCALE_1: f32 = 4.0;
const CHIP_GAP_SCALE_2: f32 = 7.0;
const CHIP_PADDING_SCALE_1: f32 = 6.0;
const CHIP_PADDING_SCALE_2: f32 = 10.0;

/// The small shape that says a state without relying on color. `breath` swells the running ring.
pub(super) fn state_mark(state: UnitState, size_px: f32, color: Hsla, breath: f32) -> AnyElement {
    ornament::glyph(state, size_px, color, breath).into_any_element()
}

/// A state mark that is changing: the old shape fades out under the new one as it fades in.
fn mark_between(blend: Option<(UnitState, f32)>, state: UnitState, size_px: f32, t: &Tokens, breath: f32) -> AnyElement {
    let Some((from, k)) = blend else { return state_mark(state, size_px, t.unit(state), breath) };
    div()
        .relative()
        .flex_none()
        .size(px(size_px))
        .child(div().absolute().top_0().left_0().child(state_mark(from, size_px, t.unit(from).opacity(STATE_FADE_1 - k), 0.0)))
        .child(div().absolute().top_0().left_0().child(state_mark(state, size_px, t.unit(state).opacity(k), breath)))
        .into_any_element()
}

/// A node's look partway from one state to the next.
pub(super) fn look_between(from: &NodeLook, to: &NodeLook, k: f32) -> NodeLook {
    let glow = match (from.glow, to.glow) {
        (None, None) => None,
        (Some(a), None) => Some(a.opacity(a.a * (OPTION_FADE - k))),
        (None, Some(b)) => Some(b.opacity(b.a * k)),
        (Some(a), Some(b)) => Some(mix(a, b, k)),
    };
    NodeLook { border: mix(from.border, to.border, k), fill: mix(from.fill, to.fill, k), glow, text: mix(from.text, to.text, k) }
}

fn glow(color: Hsla, blur: f32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: point(px(SHADOW_OFFSET_1), px(SHADOW_OFFSET_2)),
        blur_radius: px(blur),
        spread_radius: px(SHADOW_SPREAD),
        inset: false,
    }]
}

/// Border, fill, glow and text colors for a node in a given state.
#[derive(Clone, Copy)]
pub(super) struct NodeLook {
    pub(super) border: Hsla,
    pub(super) fill: Hsla,
    pub(super) glow: Option<Hsla>,
    text: Hsla,
}

pub(super) fn node_look(t: &Tokens, state: UnitState, base: Hsla, dark: bool) -> NodeLook {
    let color = t.unit(state);
    let tint = |c: Hsla, a: f32| base.blend(c.opacity(a));
    match state {
        UnitState::Pending => NodeLook { border: t.orbit.opacity(PENDING_BORDER_ALPHA), fill: base, glow: None, text: t.muted },
        UnitState::Verified => NodeLook { border: t.orbit, fill: base, glow: None, text: t.muted },
        UnitState::Built => NodeLook { border: color.opacity(BUILT_BORDER_ALPHA_1), fill: tint(color, 0.05), glow: None, text: t.text },
        UnitState::Running => NodeLook {
            border: t.gold.opacity(VERIFIED_BORDER_ALPHA),
            fill: tint(t.gold, if dark { 0.06 } else { 0.08 }),
            glow: Some(t.gold.opacity(if dark { VERIFIED_GLOW_ALPHA_1 } else { VERIFIED_GLOW_ALPHA_2 })),
            text: t.text,
        },
        UnitState::Failed => NodeLook { border: color.opacity(FAILED_BORDER_ALPHA_1), fill: tint(color, 0.07), glow: None, text: t.text },
    }
}

fn glyph_side(r: Rect, zoom: f32) -> f32 {
    (24.0 * zoom).clamp(8.0, 40.0).min(r.h - 4.0).max(4.0)
}

pub(super) fn unit_chip_label(unit: &Unit, title: &PlainTitle) -> SharedString {
    if unit.title.is_empty() { unit.id.clone() } else { title.shown.clone() }
}

pub(super) fn unit_tooltip_lines(unit: &Unit, title: PlainTitle) -> Vec<SharedString> {
    let mut lines = Vec::new();
    if unit.title != unit.id || title.original.is_some() {
        lines.push(title.shown);
    }
    lines.extend(title.original);
    lines
}

impl Mesh {
    /// A gold ring just outside a node, marking the keyboard cursor.
    pub(super) fn cursor_ring(&self, r: Rect, t: &Tokens) -> AnyElement {
        div()
            .absolute()
            .left(px(r.x - FOCUS_LEFT_INSET))
            .top(px(r.y - FOCUS_TOP_INSET))
            .w(px(r.w + FOCUS_WIDTH_INSET))
            .h(px(r.h + FOCUS_HEIGHT_INSET))
            .rounded(theme::RADIUS)
            .border(px(FOCUS_BORDER_WIDTH))
            .border_color(t.gold.opacity(FOCUS_BORDER_ALPHA))
            .into_any_element()
    }

    pub(super) fn card_view(&self, m: &ModuleBox, r: Rect, run: &Run, t: &Tokens, dark: bool, breath: f32, levels: &HashMap<Node, (f32, f32)>, cx: &App) -> AnyElement {
        let (select, hover) = levels.get(&Node::Module(m.index)).copied().unwrap_or_default();
        let blend = self.blend_of(Node::Module(m.index), cx);
        let look = node_look(t, m.state, t.surface, dark);
        let look = blend.map_or(look, |(from, k)| look_between(&node_look(t, from, t.surface, dark), &look, k));
        let border = mix(mix(look.border, t.text.opacity(CARD_HOVER_ALPHA), hover), t.gold, select);
        let mut shadow = look.glow.map_or_else(Vec::new, |color| glow(color, 12.));
        shadow.extend(theme::selection_glow(t, select));
        let body_breath = if m.running { breath } else { 0.0 };
        let side = glyph_side(r, self.view.zoom);
        let body: AnyElement = match blend {
            None => ornament::body(m.state, side, t.unit(m.state), t.orbit, look.fill, body_breath).into_any_element(),
            Some((from, k)) => div()
                .relative()
                .flex_none()
                .size(px(side))
                .child(div().absolute().top_0().left_0().child(ornament::body(from, side, t.unit(from).opacity(BODY_FADE_1 - k), t.orbit, look.fill, 0.0)))
                .child(div().absolute().top_0().left_0().child(ornament::body(
                    m.state,
                    side,
                    t.unit(m.state).opacity(k),
                    t.orbit.opacity(k),
                    look.fill.opacity(k),
                    body_breath,
                )))
                .into_any_element(),
        };
        let share = |n: usize| if m.total == 0 { 0.0 } else { n as f32 / m.total as f32 };
        let zoom = self.view.zoom;
        let worded = r.h >= 12.0;
        let text_size = px((CARD_TEXT_SCALE_1 * zoom).clamp(CARD_TEXT_SCALE_2, CARD_TEXT_SCALE_3));
        let count_size = px((COUNT_TEXT_SCALE_1 * zoom).clamp(COUNT_TEXT_SCALE_2, COUNT_TEXT_SCALE_3));
        let run_ref = &run.modules[m.index];
        let count = |state| run_ref.units.iter().filter(|&&u| run.units[u].state == state).count();
        let segments = [
            (m.verified, t.ok),
            (count(UnitState::Built), t.review),
            (count(UnitState::Running), t.run),
            (count(UnitState::Failed), t.fail),
        ];
        v_flex()
            .id(("mesh-module-node", m.index))
            .opacity(self.presence_of(Node::Module(m.index), cx))
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .justify_center()
            .gap(px((CARD_GAP_SCALE_1 * zoom).min(CARD_GAP_SCALE_2)))
            .pl(px((CARD_LEFT_PADDING_SCALE_1 * zoom).min(CARD_LEFT_PADDING_SCALE_2)))
            .pr(px((CARD_RIGHT_PADDING_SCALE_1 * zoom).min(CARD_RIGHT_PADDING_SCALE_2)))
            .overflow_hidden()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(border)
            .bg(look.fill)
            .shadow(shadow)
            .child(
                h_flex()
                    .gap(px((CARD_CONTENT_GAP_SCALE_1 * zoom).min(CARD_CONTENT_GAP_SCALE_2)))
                    .child(body)
                    .when(worded, |this| {
                        this.child(div().id(("mesh-module-label", m.index)).flex_1().min_w_0().truncate().text_size(text_size).line_height(text_size * 1.15).text_color(if m.state == UnitState::Verified { t.muted } else { t.text }).child(run_ref.id.clone().test_text(run_ref.id.clone())).test_support())
                    })
                    .when(worded && r.w >= 120.0, |this| {
                        this.child(div().flex_none().text_size(count_size).text_color(t.muted).child(format!("{}/{}", m.verified, m.total)))
                    }),
            )
            .child(
                h_flex()
                    .h(px((PROGRESS_HEIGHT_SCALE_1 * zoom).clamp(PROGRESS_HEIGHT_SCALE_2, PROGRESS_HEIGHT_SCALE_3)))
                    .w_full()
                    .overflow_hidden()
                    .bg(t.orbit.opacity(PROGRESS_TRACK_ALPHA))
                    .children(segments.into_iter().filter(|(n, _)| *n > 0).map(|(n, color)| {
                        let quiet = m.state == UnitState::Verified;
                        div().h_full().w(relative(share(n))).bg(if quiet { color.opacity(PROGRESS_QUIET_ALPHA) } else { color })
                    })),
            )
            .test_support().into_any_element()
    }

    pub(super) fn chip_view(&self, index: usize, chip: &ChipBox, r: Rect, run: &Run, t: &Tokens, dark: bool, breath: f32, levels: &HashMap<Node, (f32, f32)>, cx: &App) -> AnyElement {
        let (select, hover) = levels.get(&chip.node).copied().unwrap_or_default();
        let blend = self.blend_of(chip.node, cx);
        let look = node_look(t, chip.state, t.surface, dark);
        let look = blend.map_or(look, |(from, k)| look_between(&node_look(t, from, t.surface, dark), &look, k));
        let border = mix(mix(look.border, t.text.opacity(CHIP_HOVER_ALPHA), hover), t.gold, select);
        let mut shadow = look.glow.map_or_else(Vec::new, |color| glow(color, 9.));
        shadow.extend(theme::selection_glow(t, select));
        let zoom = self.view.zoom;
        if r.h < LABEL_MIN_CHIP_H {
            // Too small for words: a tinted body in the state's color, its shape kept when it fits.
            let color = blend.map_or(t.unit(chip.state), |(from, k)| mix(t.unit(from), t.unit(chip.state), k));
            let radius = px((CHIP_RADIUS_SCALE_1 * zoom).min(CHIP_RADIUS_SCALE_2));
            return div()
                .id(("mesh-chip-node", index))
                .opacity(self.presence_of(chip.node, cx))
                .absolute()
                .left(px(r.x))
                .top(px(r.y))
                .w(px(r.w))
                .h(px(r.h))
                .flex()
                .items_center()
                .px(px((COMPACT_PADDING_SCALE_1 * zoom).min(COMPACT_PADDING_SCALE_2)))
                .rounded(radius)
                .border_1()
                .border_color(border)
                .shadow(shadow)
                .bg(look.fill.blend(color.opacity(COMPACT_FILL_ALPHA)))
                .when(r.h >= 10.0, |this| this.child(mark_between(blend, chip.state, r.h - 4.0, t, breath)))
                .test_support().into_any_element();
        }
        let text_size = px((CHIP_TEXT_SCALE_1 * zoom).clamp(CHIP_TEXT_SCALE_2, CHIP_TEXT_SCALE_3));
        let label: SharedString = match chip.node {
            Node::Unit(u) => {
                let unit = &run.units[u];
                unit_chip_label(unit, &plain_title(cx, &unit.title))
            }
            Node::Folded(_, state) => {
                let word = if state == UnitState::Verified { "verified" } else { "pending" };
                format!("+{} {}", chip.count, tr(cx, TABLE, word)).into()
            }
            _ => SharedString::default(),
        };
        let retries: Option<SharedString> = match chip.node {
            Node::Unit(u) if r.w >= CHIP_MIN_W && run.units[u].attempts > 1 => Some(format!("×{}", run.units[u].attempts).into()),
            _ => None,
        };
        h_flex()
            .id(("mesh-chip-node", index))
            .opacity(self.presence_of(chip.node, cx))
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .gap(px((CHIP_GAP_SCALE_1 * zoom).min(CHIP_GAP_SCALE_2)))
            .px(px((CHIP_PADDING_SCALE_1 * zoom).min(CHIP_PADDING_SCALE_2)))
            .overflow_hidden()
            .rounded(theme::RADIUS_SMALL)
            .border_1()
            .border_color(border)
            .bg(look.fill)
            .shadow(shadow)
            .child(mark_between(blend, chip.state, (13.0 * zoom).clamp(10.0, 22.0), t, breath))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text_size)
                    .text_color(look.text)
                    .child(label),
            )
            .when_some(retries, |this, text| this.child(div().flex_none().text_size(text_size).text_color(t.muted).child(text)))
            .test_support().into_any_element()
    }

    fn tooltip_body(&self, node: Node, run: &Run, t: &Tokens, cx: &App) -> Option<AnyElement> {
        let d = theme::density(cx);
        let heading = |text: SharedString, mono: bool| {
            div()
                .text_size(theme::font(d, TypeSize::Body))
                .text_color(t.text)
                .when(mono, |this| this.font_family(cx.theme().mono_font_family.clone()))
                .child(text)
        };
        let note = |text: SharedString| div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(text);
        let state_line = |state: UnitState, extra: Option<SharedString>| {
            h_flex()
                .gap(theme::space(d, SpaceStep::Sm))
                .text_size(theme::font(d, TypeSize::Caption))
                .child(state_mark(state, 12., t.unit(state), 0.))
                .child(div().text_color(t.unit(state)).child(tr(cx, TABLE, state.label())))
                .when_some(extra, |this, text| this.child(div().text_color(t.muted).child(text)))
        };
        let body = v_flex().gap(theme::space(d, SpaceStep::Xs));
        let body = match node {
            Node::Core => {
                let stage = current_stage(run).map(|s| fmt_a(tr(cx, TABLE, "Stage: {a}"), stage_label(cx, &s.name)));
                let role = current_stage(run).and_then(|s| stage_role(&s.name)).map(|id| i18n::role_tooltip(*cx.global::<Lang>(), id));
                body.child(heading("Chronos".into(), false))
                    .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.status(run.status)).child(tr(cx, TABLE, run.status.label())))
                    .when_some(stage, |this, line| this.child(note(line.into())))
                    .when_some(role, |this, line| this.child(note(line)))
                    .child(note(tr(cx, TABLE, "Click to return to the overview").into()))
            }
            Node::Module(m) => {
                let module = run.modules.get(m)?;
                let state = module_state(run, module);
                let verified = fmt_ab(tr(cx, TABLE, "{a} of {b} verified"), run.module_done(module), module.units.len());
                let depends: Vec<&str> = module.depends.iter().filter_map(|&d| run.modules.get(d)).map(|d| d.id.as_ref()).collect();
                let depends = (!depends.is_empty()).then(|| fmt_a(tr(cx, TABLE, "Depends on {a}"), depends.join(", ")));
                body.child(heading(module.id.clone(), false))
                    .child(note(module.purpose.clone()))
                    .child(state_line(state, Some(verified.into())))
                    .when_some(depends, |this, line| this.child(note(line.into())))
            }
            Node::Unit(u) => {
                let unit = run.units.get(u)?;
                let lines = unit_tooltip_lines(unit, plain_title(cx, &unit.title));
                let attempts = (unit.attempts > 0).then(|| fmt_a(tr(cx, TABLE, "Attempt {a}"), unit.attempts).into());
                let module = run.modules.get(unit.module).map(|m| fmt_a(tr(cx, TABLE, "Module {a}"), m.id.as_ref()));
                body.child(heading(unit.id.clone(), true))
                    .children(lines.into_iter().map(note))
                    .child(state_line(unit.state, attempts))
                    .when_some(module, |this, line| this.child(note(line.into())))
            }
            Node::Folded(m, state) => {
                let module = run.modules.get(m)?;
                let n = module.units.iter().filter(|&&u| run.units[u].state == state).count();
                let key = if state == UnitState::Verified { "{a} verified units of {b}" } else { "{a} pending units of {b}" };
                let names: Vec<&str> = module
                    .units
                    .iter()
                    .filter(|&&u| run.units[u].state == state)
                    .take(6)
                    .map(|&u| run.units[u].id.as_ref())
                    .collect();
                let more = (n > names.len()).then(|| fmt_a(tr(cx, TABLE, "and {a} more"), n - names.len()));
                body.child(state_line(state, None))
                    .child(heading(fmt_ab(tr(cx, TABLE, key), n, module.id.as_ref()).into(), false))
                    .child(note(names.join(", ").into()))
                    .when_some(more, |this, line| this.child(note(line.into())))
                    .child(note(tr(cx, TABLE, "Click to list them in the graph").into()))
            }
        };
        Some(body.into_any_element())
    }

    pub(super) fn tooltip_view(&self, node: Node, run: &Run, t: &Tokens, labels: &[Rect], cx: &App) -> Option<AnyElement> {
        let d = theme::density(cx);
        let body = self.tooltip_body(node, run, t, cx)?;
        let core = self.graph.core(self.view_h, &self.view);
        let at = match node {
            Node::Core => Pt { x: core.x + self.graph.core_radius(&self.view) + 10.0, y: core.y - 24.0 },
            Node::Module(_) => {
                let r = self.view.rect(self.graph.rect_of(node)?);
                Pt { x: r.x, y: r.bottom() + 6.0 }
            }
            _ => {
                let r = self.view.rect(self.graph.rect_of(node)?);
                Pt { x: r.right() + 8.0, y: r.y - 2.0 }
            }
        };
        let node_rect = self.view.rect(self.graph.rect_of(node).unwrap_or(Rect { x: core.x, y: core.y, w: 0.0, h: 0.0 }));
        let mut obstacles = label_obstacles(&self.graph, self.view, core, (self.view_w, self.view_h));
        obstacles.extend_from_slice(labels);
        let place = place_tip(at, node_rect, self.view_w, self.view_h, &obstacles);
        let shown = tip_rect(place, self.view_w, self.view_h);
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .position(point(px(shown.x), px(shown.y)))
                    .anchor(Anchor::TopLeft)
                    .snap_to_window_with_margin(Pixels::ZERO)
                    .child(
                        div()
                            .w(px(TIP_W))
                            .max_h(px(TIP_MAX_H))
                            .overflow_hidden()
                            .p(theme::space(d, SpaceStep::Md))
                            .rounded(theme::RADIUS)
                            .border_1()
                            .border_color(t.border)
                            .bg(t.raised)
                            .shadow_lg()
                            .child(body),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

}

pub(super) struct MeshTip(pub(super) SharedString);
impl Render for MeshTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let d = theme::density(cx);
        div().p(theme::space(d, SpaceStep::Sm)).rounded(theme::RADIUS).border_1()
            .border_color(t.border).bg(t.raised).text_color(t.text)
            .text_size(theme::font(d, TypeSize::Caption)).child(self.0.clone())
    }
}
