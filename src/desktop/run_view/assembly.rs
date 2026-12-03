//! The wish launch. Once the architect's module map is accepted and work begins, the wish's real
//! modules register one by one with the owner and kind the map gives them, the counters tick, a
//! segmented strip fills, and warm particles gather into a constellation for each module before
//! settling onto the very cards the Run mesh draws, and handing over to the live Run view.
//!
//! It plays once per wish start (see `ux::seams::launch`) and can be replayed on a running wish. A click,
//! the Skip button or Esc ends it at once; under reduced motion or a frozen clock it never plays,
//! so captures and tests always see the Run view itself.
use crate::desktop::i18n::{self, Lang, Table};
use crate::desktop::model::{Run, Stars};
use crate::desktop::motion::{self, ease_out, lerp, seg, smooth, ASSEMBLY_HANDOVER, ASSEMBLY_MAX, ASSEMBLY_MIN, ASSEMBLY_REGISTER, ASSEMBLY_STEP};
use crate::desktop::ornament;
use crate::desktop::theme::{self, Density, Step, Tokens, TypeSize, STAMP_GOLD};
use crate::desktop::theme::field_tokens::{HAIRLINE, HALVE, OPAQUE, SPARK_ALPHA_FAR, SPARK_ALPHA_NEAR};
use crate::desktop::ux::seams::launch::LaunchFacts;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};

pub(super) const T: Table = &[
    ("Modules", "模組"),
    ("Units", "單元"),
    ("Workers", "工作者"),
    ("Skip", "略過"),
    ("Owner {}", "擁有者 {}"),
    ("Kind {}", "類型 {}"),
    ("Owner not set", "未設擁有者"),
    ("Kind not set", "未設類型"),
    ("Owner unknown", "擁有者不明"),
    ("Kind unknown", "類型不明"),
    ("Starting the wish", "願望啟動"),
    ("Play the launch", "重播啟動"),
    ("Replays the start of this wish: its modules registering one by one.", "重播這個願望的啟動：模組逐一登記。"),
];

/// The share of the launch over which each module's particles gather after it registers.
const GATHER: f32 = 0.24;
/// Particles per module.
const SPARKS: usize = 7;
/// The constellation's radius as a share of the smaller side of the field.
const RING: f32 = 0.3;
/// How far a module's particles sit from its star, in pixels.
const CLUSTER: f32 = 9.0;
const SPARK_SIDE: f32 = 3.0;
const STAR_SIDE: f32 = 6.0;
const LIST_WIDTH: f32 = 240.0;
const CELL_GAP: f32 = 2.0;
const CELL_HEIGHT: f32 = 6.0;
const VEIL: f32 = 0.97;
const LINE_ALPHA: f32 = 0.45;

/// One module as the launch lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: SharedString,
    /// The index of the module in the run, where the mesh draws it.
    pub index: usize,
    /// The map's SHARED_OWNER, or a phrase that says it is not set or not known.
    pub owner: SharedString,
    /// The map's KIND, or a phrase that says it is not set or not known.
    pub kind: SharedString,
    pub units: usize,
}

/// What the launch shows, read from the wish itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub entries: Vec<Entry>,
    /// Distinct workers holding a claim, or `None` when that is not known.
    pub workers: Option<usize>,
}

impl Plan {
    /// The launch for a run, or `None` when its module map is not fixed yet.
    pub fn of(run: &Run, facts: Option<&LaunchFacts>, lang: Lang) -> Option<Self> {
        if run.modules.is_empty() {
            return None;
        }
        let tr = |key: &'static str| i18n::translate(lang, T, key);
        let entries = run.modules.iter().enumerate().map(|(index, module)| {
            let known = facts.and_then(|f| f.modules.as_ref()).is_some();
            let map = facts.and_then(|f| f.module(&module.id));
            let field = |value: Option<&SharedString>, set: &'static str, unset: &'static str, unknown: &'static str| -> SharedString {
                match value {
                    Some(v) => i18n::fill(tr(set), &[v.as_ref()]).into(),
                    None if known => tr(unset).into(),
                    None => tr(unknown).into(),
                }
            };
            Entry {
                name: module.id.clone(),
                index,
                owner: field(map.and_then(|m| m.owner.as_ref()), "Owner {}", "Owner not set", "Owner unknown"),
                kind: field(map.and_then(|m| m.kind.as_ref()), "Kind {}", "Kind not set", "Kind unknown"),
                units: module.units.len(),
            }
        }).collect();
        Some(Self { entries, workers: facts.and_then(|f| f.workers) })
    }

    pub fn duration(&self) -> Duration {
        let n = u32::try_from(self.entries.len() + 4).unwrap_or(u32::MAX);
        ASSEMBLY_STEP.saturating_mul(n).clamp(ASSEMBLY_MIN, ASSEMBLY_MAX)
    }

    fn registers_at(&self, index: usize) -> f32 {
        ASSEMBLY_REGISTER * index as f32 / self.entries.len().max(1) as f32
    }
}

/// One moment of the launch.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub registered: usize,
    pub units: usize,
    pub workers: Option<usize>,
    /// How far each module's particles have gathered into its star, 0..1.
    pub gather: Vec<f32>,
    /// How far the constellation has moved to the mesh's layout, 0..1.
    pub settle: f32,
    /// How far the launch has faded into the Run view, 0..1.
    pub fade: f32,
}

/// The launch `elapsed` after it began, or `None` once it is over.
pub fn frame(plan: &Plan, elapsed: Duration) -> Option<Frame> {
    let total = plan.duration().as_secs_f32();
    let p = elapsed.as_secs_f32() / total;
    if !(0.0..1.0).contains(&p) {
        return None;
    }
    let registered = (0..plan.entries.len()).filter(|&i| plan.registers_at(i) <= p).count();
    let units = plan.entries.iter().take(registered).map(|e| e.units).sum();
    let share = registered as f32 / plan.entries.len().max(1) as f32;
    Some(Frame {
        registered,
        units,
        workers: plan.workers.map(|w| (w as f32 * share).round() as usize),
        gather: (0..plan.entries.len()).map(|i| { let at = plan.registers_at(i); ease_out(seg(p, at, at + GATHER)) }).collect(),
        settle: smooth(seg(p, ASSEMBLY_REGISTER, 1.0 - ASSEMBLY_HANDOVER)),
        fade: seg(p, 1.0 - ASSEMBLY_HANDOVER, 1.0),
    })
}

/// How much of the roster (counters, strip and module list) still shows: whole until the
/// constellation starts to settle, gone by the hand-over, which draws only the veil and the field.
pub fn roster(f: &Frame) -> f32 {
    1.0 - f.settle
}

/// Whether the launch still hides the Run view whole, so the Run panes need not be drawn beneath
/// it. The mesh keeps the card positions of its last draw, so the stars still land on its cards.
pub fn covers(f: &Frame) -> bool {
    f.fade == 0.0
}

/// What one pass of the Run panes measured that decides where the stars land.
#[derive(Debug)]
struct Measured {
    layout: (f32, f32, Option<f32>),
    stars: Option<Stars>,
}

impl Measured {
    fn same_geometry(&self, other: &Self) -> bool {
        // At fractional DPI, subtracting a moving window-space origin can leave
        // rounding noise even when the layout inside the panes is unchanged.
        let near = |a: f32, b: f32| (a - b).abs() <= 1.0 / 1024.0;
        let near_point = |(x, y), (a, b)| near(x, a) && near(y, b);
        let ((width, height, clip), (next_width, next_height, next_clip)) = (self.layout, other.layout);
        let same_clip = match (clip, next_clip) {
            (Some(a), Some(b)) => near(a, b),
            _ => clip == next_clip,
        };
        near(width, next_width) && near(height, next_height) && same_clip
            && self.stars.as_ref().zip(other.stars.as_ref()).is_some_and(|(a, b)| {
                near_point(a.core, b.core) && a.modules.len() == b.modules.len()
                    && a.modules.iter().zip(&b.modules).all(|((i, a), (j, b))| i == j && near_point(*a, *b))
            })
    }
}

/// Where the stars land once the Run layout has settled. The Run view reports each pass's column
/// width, overview height, overview clip and mesh cards; the panes record their corner as they are
/// laid out.
#[derive(Debug, Default)]
pub struct Landing {
    corner: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    last: Option<Measured>,
}

impl Landing {
    /// The cards measured from the panes' corner, once two passes in a row measured the same
    /// `layout` (column width, overview height, the height the overview shows next) and cards,
    /// the layout gate's settle rule; `None` while the layout still moves, so the panes are laid
    /// out again before the stars use it. The corner itself may move while the screen slides in:
    /// the launch is drawn from the same corner.
    pub fn settled(&mut self, layout: (f32, f32, Option<f32>), stars: Option<Stars>) -> Option<Stars> {
        let now = Measured { layout, stars: stars.map(|s| s.from_origin(self.corner.get())) };
        let same = self.last.as_ref().is_some_and(|last| last.same_geometry(&now));
        let settled = now.stars.clone().filter(|_| same);
        self.last = Some(now);
        settled
    }

    /// Records where the panes are laid out; give it to their `on_prepaint`.
    pub fn corner(&self) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let corner = self.corner.clone();
        move |bounds, _, _| corner.set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)))
    }
}

fn scatter(module: usize, spark: usize) -> (f32, f32) {
    let seed = (module as u32).wrapping_mul(2_654_435_761) ^ (spark as u32).wrapping_mul(40_503);
    let a = (seed % 1000) as f32 / 1000.0;
    let b = ((seed / 1000) % 1000) as f32 / 1000.0;
    (0.06 + 0.88 * a, 0.08 + 0.84 * b)
}

/// Where module `index` of `n` shines in the constellation of a `w` by `h` field.
fn ring(index: usize, n: usize, w: f32, h: f32) -> (f32, f32) {
    let angle = index as f32 / n.max(1) as f32 * TAU - PI / 2.0;
    let r = RING * w.min(h);
    (w / 2.0 + r * angle.cos(), h / 2.0 + r * angle.sin())
}

/// Where a module's star is: on its ring, moving to `land` (the mesh card) as the launch settles.
/// With no card to land on it stays on its ring and fades with the launch.
pub fn star_at(index: usize, n: usize, w: f32, h: f32, settle: f32, land: Option<(f32, f32)>) -> (f32, f32) {
    let from = ring(index, n, w, h);
    land.map_or(from, |to| (lerp(from.0, to.0, settle), lerp(from.1, to.1, settle)))
}

/// Where spark `spark` of module `index` is drawn in a `w` by `h` field.
pub fn spark_at(index: usize, spark: usize, n: usize, (w, h): (f32, f32), gather: f32, settle: f32, land: Option<(f32, f32)>) -> (f32, f32) {
    let (sx, sy) = scatter(index, spark);
    let home = star_at(index, n, w, h, settle, land);
    let angle = spark as f32 / SPARKS as f32 * TAU;
    let spread = CLUSTER * if land.is_some() { 1.0 - settle } else { 1.0 };
    let near = (home.0 + spread * angle.cos(), home.1 + spread * angle.sin());
    (lerp(sx * w, near.0, gather), lerp(sy * h, near.1, gather))
}

/// The landing points of the modules and of the core; `stars` are measured from the field's corner.
fn landing(plan: &Plan, stars: Option<&Stars>) -> (Vec<Option<(f32, f32)>>, Option<(f32, f32)>) {
    let modules = plan.entries.iter().map(|e| stars.and_then(|s| s.module(e.index))).collect();
    (modules, stars.map(|s| s.core))
}

fn paint_field(window: &mut Window, bounds: Bounds<Pixels>, plan: &Plan, f: &Frame, stars: Option<&Stars>, warm: [Hsla; 2], line: Hsla) {
    let (ox, oy, w, h) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y), f32::from(bounds.size.width), f32::from(bounds.size.height));
    let n = plan.entries.len();
    let (lands, core) = landing(plan, stars);
    let square = |window: &mut Window, (x, y): (f32, f32), side: f32, color: Hsla| {
        let b = Bounds { origin: point(px(ox + x - side / HALVE), px(oy + y - side / HALVE)), size: size(px(side), px(side)) };
        window.paint_quad(fill(b, color));
    };
    let strokes = |window: &mut Window, segments: &mut dyn Iterator<Item = ((f32, f32), (f32, f32))>, color: Hsla| {
        let mut path = PathBuilder::stroke(px(HAIRLINE));
        let mut any = false;
        for (a, b) in segments {
            path.move_to(point(px(ox + a.0), px(oy + a.1)));
            path.line_to(point(px(ox + b.0), px(oy + b.1)));
            any = true;
        }
        if let (true, Ok(path)) = (any, path.build()) { window.paint_path(path, color); }
    };
    let stars_now: Vec<(f32, f32)> = (0..f.registered).map(|i| star_at(i, n, w, h, f.settle, lands[i])).collect();
    strokes(window, &mut stars_now.windows(2).map(|pair| (pair[0], pair[1])), line.opacity(LINE_ALPHA * (OPAQUE - f.settle)));
    if let Some(core) = core {
        strokes(window, &mut stars_now.iter().map(|s| (core, *s)), line.opacity(LINE_ALPHA * f.settle));
    }
    for (i, gather) in f.gather.iter().enumerate() {
        let color = warm[i % 2];
        for spark in 0..SPARKS {
            let at = spark_at(i, spark, n, (w, h), *gather, f.settle, lands[i]);
            square(window, at, SPARK_SIDE, color.opacity(lerp(SPARK_ALPHA_FAR, SPARK_ALPHA_NEAR, *gather)));
        }
        if i < f.registered {
            square(window, stars_now[i], STAR_SIDE, STAMP_GOLD.opacity(*gather));
        }
    }
}

fn counter(label: &'static str, value: String, t: &Tokens, d: Density, cx: &App) -> Div {
    div().flex().flex_col().gap(theme::space(d, Step::Xs))
        .child(div().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(ornament::tracked_latin(&ornament::section_caps(i18n::tr(cx, T, label)))))
        .child(div().text_size(theme::font(d, TypeSize::Heading)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(value))
}

fn tag(text: SharedString, t: &Tokens, d: Density) -> Div {
    div().flex_none().px(theme::space(d, Step::Xs)).border_1().border_color(t.border).rounded(theme::RADIUS_SMALL)
        .text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted).child(text)
}

/// The launch drawn over the Run columns, with `stars` measured from their corner; `on_skip` ends it.
pub fn overlay(plan: &Plan, f: &Frame, stars: Option<Stars>, t: &Tokens, d: Density, cx: &App, on_skip: impl Fn(&mut Window, &mut App) + 'static) -> impl IntoElement {
    let n = plan.entries.len();
    let total_units: usize = plan.entries.iter().map(|e| e.units).sum();
    let warm = [STAMP_GOLD, t.review];
    let line = t.orbit;
    let field = f.clone();
    let field_plan = plan.clone();
    let landings = div().absolute().top_0().left_0().size_0().children(
        stars.iter().flat_map(|s| plan.entries.iter().filter_map(move |e| s.module(e.index).map(|at| (e.index, at)))).map(|(i, (x, y))| {
            div().id(("run-assembly-landing", i)).test_support().absolute().left(px(x - STAR_SIDE / HALVE)).top(px(y - STAR_SIDE / HALVE)).size(px(STAR_SIDE))
        }));
    let on_skip = std::rc::Rc::new(on_skip);
    let skip = on_skip.clone();
    let shown = roster(f);
    let cells = (0..n).map(|i| div().flex_1().h(px(CELL_HEIGHT)).bg(if i < f.registered { STAMP_GOLD } else { t.border }));
    let rows = plan.entries.iter().take(if shown > 0.0 { f.registered } else { 0 }).enumerate().map(|(i, e)| {
        h_row(d).id(("run-assembly-module", i)).test_support()
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(t.text).child(e.name.clone()))
            .child(tag(e.owner.clone(), t, d))
            .child(tag(e.kind.clone(), t, d))
    });
    let field_layer = canvas(|_, _, _| (), move |bounds, _, window, _| paint_field(window, bounds, &field_plan, &field, stars.as_ref(), warm, line)).absolute().inset_0();
    div().id("run-assembly").test_support().absolute().inset_0().flex().flex_col()
        .bg(t.canvas.opacity(VEIL)).opacity(OPAQUE - f.fade)
        .child(field_layer)
        .child(landings)
        .p(theme::space(d, Step::Xl)).gap(theme::space(d, Step::Lg))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| { cx.stop_propagation(); on_skip(window, cx); })
        .child(div().flex().flex_row().items_end().gap(theme::space(d, Step::Xxl))
            .when(shown > 0.0, |row| row
                .child(counter("Modules", format!("{}/{}", f.registered, n), t, d, cx).opacity(shown))
                .child(counter("Units", format!("{}/{}", f.units, total_units), t, d, cx).opacity(shown))
                .child(counter("Workers", f.workers.map_or_else(|| "—".to_owned(), |w| w.to_string()), t, d, cx).opacity(shown)))
            .child(div().flex_1())
            .child(crate::desktop::components::Button::new("run-assembly-skip", i18n::tr(cx, T, "Skip"), t)
                .variant(crate::desktop::components::ButtonVariant::Ghost)
                .on_click(move |_, window, cx| skip(window, cx))))
        .child(div().flex().flex_row().w_full().h(px(CELL_HEIGHT)).gap(px(CELL_GAP)).opacity(shown).when(shown > 0.0, |strip| strip.children(cells)))
        .child(div().flex().flex_row().flex_1().min_h_0().gap(theme::space(d, Step::Lg))
            .child(div().flex().flex_col().flex_none().w(px(LIST_WIDTH)).gap(theme::space(d, Step::Xs)).overflow_hidden().opacity(shown).children(rows)))
}

fn h_row(d: Density) -> Div {
    div().flex().flex_row().items_center().gap(theme::space(d, Step::Sm)).w_full()
}

/// A launch in progress: what it shows and when it began.
#[derive(Clone, Debug)]
pub struct Playing {
    pub session: SharedString,
    pub plan: Plan,
    pub since: Instant,
}

impl Playing {
    /// The frame to draw now, or `None` once it is over or when motion lands at once.
    pub fn frame(&self, now: Instant, lands_at_once: bool) -> Option<Frame> {
        if lands_at_once { return None; }
        frame(&self.plan, now.saturating_duration_since(self.since))
    }
}

/// Whether the launch may play at all: never under reduced motion or a frozen clock.
pub fn may_play(cx: &App) -> bool {
    !motion::lands_at_once(cx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    use crate::desktop::demo;
    use crate::desktop::ux::seams::launch::ModuleFacts;

    fn run() -> Run {
        let state = demo::state();
        state.runs.iter().find(|r| !r.modules.is_empty()).expect("a demo run with modules").clone()
    }

    fn facts(run: &Run) -> LaunchFacts {
        let mut modules: Vec<ModuleFacts> = run.modules.iter().map(|m| ModuleFacts { id: m.id.clone(), kind: None, owner: None }).collect();
        modules[0].kind = Some("scaffold".into());
        modules[1].owner = Some(run.modules[0].id.clone());
        LaunchFacts { modules: Some(modules), workers: Some(3) }
    }

    fn plan() -> Plan {
        let run = run();
        Plan::of(&run, Some(&facts(&run)), Lang::En).expect("a fixed module map")
    }

    #[test]
    fn the_launch_lists_the_wish_s_real_modules_with_the_map_s_owner_and_kind() {
        let run = run();
        let p = Plan::of(&run, Some(&facts(&run)), Lang::En).unwrap();
        assert_eq!(p.entries.len(), run.modules.len());
        for (i, (entry, module)) in p.entries.iter().zip(&run.modules).enumerate() {
            assert_eq!(entry.name, module.id);
            assert_eq!(entry.index, i);
            assert_eq!(entry.units, module.units.len());
        }
        assert_eq!(p.entries[0].kind.as_ref(), "Kind scaffold", "the map's KIND");
        assert_eq!(p.entries[1].owner.as_ref(), format!("Owner {}", run.modules[0].id), "the map's SHARED_OWNER");
        assert_eq!(p.entries[1].kind.as_ref(), "Kind not set", "a field the map leaves out says so");
        assert_eq!(p.entries[0].owner.as_ref(), "Owner not set");
        assert!(p.entries.iter().all(|e| !e.owner.starts_with('G')), "plan goals are not owners");
        assert_eq!(p.workers, Some(3), "workers come from the claims, not from running units");
        let unknown = Plan::of(&run, None, Lang::En).unwrap();
        assert!(unknown.entries.iter().all(|e| e.owner.as_ref() == "Owner unknown" && e.kind.as_ref() == "Kind unknown"));
        assert_eq!(unknown.workers, None, "unknown workers are not zero");
        let mut empty = run.clone();
        empty.modules.clear();
        assert_eq!(Plan::of(&empty, None, Lang::En), None, "no module map, no launch");
        assert_eq!(Plan::of(&run, None, Lang::ZhTw).unwrap().entries[0].kind.as_ref(), "類型不明");
    }

    #[test]
    fn modules_register_one_by_one_and_the_counters_tick_to_the_totals() {
        let p = plan();
        let total = p.duration();
        assert!(total >= ASSEMBLY_MIN && total <= ASSEMBLY_MAX, "3-5 s: {total:?}");
        let mut last = 0;
        for k in 0..100 {
            let f = frame(&p, total.mul_f32(k as f32 / 100.0)).expect("still playing");
            assert!(f.registered >= last, "registration never goes back");
            assert!(f.registered <= last + 2, "modules register one by one");
            last = f.registered;
        }
        let late = frame(&p, total.mul_f32(0.9)).unwrap();
        assert_eq!(late.registered, p.entries.len());
        assert_eq!(late.units, p.entries.iter().map(|e| e.units).sum::<usize>());
        assert_eq!(late.workers, p.workers);
        assert!(late.gather.iter().all(|g| *g == 1.0), "every constellation has gathered");
        assert!(frame(&p, total.mul_f32(0.1)).unwrap().registered < p.entries.len());
        let blind = Plan { workers: None, ..p };
        assert_eq!(frame(&blind, total.mul_f32(0.9)).unwrap().workers, None);
    }

    #[test]
    fn the_constellation_settles_on_the_mesh_cards_and_the_launch_ends_in_the_run_view() {
        let p = plan();
        let n = p.entries.len();
        let total = p.duration();
        let early = frame(&p, Duration::ZERO).unwrap();
        assert_eq!(early.settle, 0.0);
        assert_eq!(early.fade, 0.0);
        let field = (600.0, 400.0);
        let origin = (300.0, 120.0);
        let stars = Stars { core: (340.0, 320.0), modules: vec![(0, (512.5, 161.0)), (1, (512.5, 205.0))] };
        let (lands, core) = landing(&p, Some(&stars.from_origin(origin)));
        assert_eq!(lands[0], Some((212.5, 41.0)), "window pixels of the card, in the field's own pixels");
        assert_eq!(core, Some((40.0, 200.0)));
        assert_eq!(lands[2], None, "a module the mesh did not draw has nowhere to land");
        let settled = frame(&p, total.mul_f32(1.0 - ASSEMBLY_HANDOVER)).unwrap();
        assert_eq!(settled.settle, 1.0, "settled before the hand-over");
        for spark in 0..SPARKS {
            let at = spark_at(0, spark, n, field, 1.0, settled.settle, lands[0]);
            assert!((at.0 - 212.5).abs() < 0.01 && (at.1 - 41.0).abs() < 0.01, "spark {spark} ends on the card: {at:?}");
        }
        assert_eq!(star_at(1, n, field.0, field.1, 1.0, lands[1]), (212.5, 85.0));
        assert_eq!(star_at(2, n, field.0, field.1, 1.0, None), ring(2, n, field.0, field.1), "no card: it stays and fades");
        assert_eq!(frame(&p, total), None, "over at its duration: the Run view itself");
        assert!(frame(&p, total.mul_f32(0.99)).unwrap().fade > 0.9, "it fades into the Run view");
    }

    #[test]
    fn the_roster_fades_as_the_constellation_settles_and_the_veil_alone_hands_over() {
        let p = plan();
        let total = p.duration();
        let early = frame(&p, total.mul_f32(0.3)).unwrap();
        assert_eq!((roster(&early), covers(&early)), (1.0, true), "the roster shows whole and the Run view is hidden");
        let settling = frame(&p, total.mul_f32((ASSEMBLY_REGISTER + 1.0 - ASSEMBLY_HANDOVER) / 2.0)).unwrap();
        assert!(roster(&settling) > 0.0 && roster(&settling) < 1.0, "it fades as the stars move: {}", roster(&settling));
        let handing = frame(&p, total.mul_f32(1.0 - ASSEMBLY_HANDOVER / 2.0)).unwrap();
        assert_eq!(roster(&handing), 0.0, "gone by the hand-over");
        assert!(!covers(&handing), "the Run view shows through as the veil lifts");
    }

    #[test]
    fn the_stars_land_only_on_a_layout_that_two_passes_in_a_row_measured_alike() {
        let cards = |y: f32| Some(Stars { core: (340.0, y), modules: vec![(0, (512.5, y))] });
        let mut landing = Landing::default();
        landing.corner.set((100.0, 50.0));
        assert_eq!(landing.settled((900.0, 0.0, None), None), None, "a mesh that never drew has no cards");
        assert_eq!(landing.settled((900.0, 0.0, None), cards(200.0)), None, "first measured cards: not yet known to stay");
        assert_eq!(landing.settled((760.0, 0.0, None), cards(200.0)), None, "the column width moved");
        assert_eq!(landing.settled((760.0, 378.0, None), cards(200.0)), None, "the overview height moved");
        assert_eq!(landing.settled((760.0, 378.0, Some(24.0)), cards(200.0)), None, "the overview's clip moved");
        assert_eq!(landing.settled((760.0, 378.0, Some(24.0)), cards(128.0)), None, "the cards moved");
        let settled = landing.settled((760.0, 378.0, Some(24.0)), cards(128.0)).expect("two passes alike");
        assert_eq!(settled.module(0), Some((412.5, 78.0)), "measured from the panes' corner");
        landing.corner.set((100.0, 40.0));
        assert_eq!(landing.settled((760.0, 378.0, Some(24.0)), cards(118.0)), Some(settled), "the screen slid in: the panes and their cards moved together");
        assert_eq!(landing.settled((760.0, 378.0, Some(24.0)), cards(130.0)), None, "the cards moved inside the panes");
    }

    #[test]
    fn fractional_dpi_rounding_does_not_drop_a_settled_landing() {
        let mut landing = Landing::default();
        let before = Stars { core: (457.13553, 483.66669), modules: vec![(0, (522.11273, 361.60528))] };
        let after = Stars { core: (457.13553, 481.0), modules: vec![(0, (522.11273, 358.9386))] };
        let layout = (1020.0, 379.33334, Some(24.000015));
        landing.corner.set((80.0, 232.66667));
        assert_eq!(landing.settled(layout, Some(before.clone())), None);
        assert!(landing.settled(layout, Some(before)).is_some());

        let corner = (80.0, 230.0);
        landing.corner.set(corner);
        let layout = (1020.0, 379.33334, Some(24.0));
        assert_eq!(landing.settled(layout, Some(after.clone())), Some(after.clone().from_origin(corner)));
        let mut moved = after;
        let (_, (_, y)) = &mut moved.modules[0];
        *y += 1.0 / 1.5;
        assert_eq!(landing.settled(layout, Some(moved)), None, "a one-device-pixel move still invalidates the landing");
    }

    #[test]
    fn reduced_motion_or_a_frozen_clock_never_plays_it() {
        let p = plan();
        let since = Instant::now();
        let playing = Playing { session: "s".into(), plan: p, since };
        assert!(playing.frame(since, false).is_some());
        assert_eq!(playing.frame(since, true), None);
    }
}
