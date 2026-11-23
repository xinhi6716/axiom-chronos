//! The wish launch. Once the architect's module map is fixed and work begins, the wish's real
//! modules register one by one with their owner and kind, the counters tick, a segmented strip
//! fills, and warm particles gather into a constellation for each module before settling where the
//! mesh draws its modules and handing over to the live Run view.
//!
//! It plays once per wish start and can be replayed on a running wish. A click, the Skip button or
//! Esc ends it at once; under reduced motion or a frozen clock it never plays, so captures and tests
//! always see the Run view itself.
use crate::desktop::i18n::{self, Lang, Table};
use crate::desktop::model::{Run, UnitState};
use crate::desktop::motion::{self, ease_out, lerp, seg, smooth, ASSEMBLY_HANDOVER, ASSEMBLY_MAX, ASSEMBLY_MIN, ASSEMBLY_REGISTER, ASSEMBLY_STEP};
use crate::desktop::ornament;
use crate::desktop::theme::{self, Density, Step, Tokens, TypeSize, STAMP_GOLD};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::*;
use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};

pub(super) const T: Table = &[
    ("Modules", "模組"),
    ("Units", "單元"),
    ("Workers", "工作者"),
    ("Skip", "略過"),
    ("{} units", "{} 個單元"),
    ("1 unit", "1 個單元"),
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
/// Where the mesh draws its core and its column of modules, as shares of the field.
const CORE_AT: (f32, f32) = (0.3, 0.5);
const COLUMN_AT: f32 = 0.64;
const COLUMN_SPAN: (f32, f32) = (0.14, 0.86);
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
    /// The plan goals the module delivers, or a dash when it serves none.
    pub owner: SharedString,
    /// How many units the module is built from.
    pub kind: SharedString,
    pub units: usize,
}

/// What the launch shows, read from the wish itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub entries: Vec<Entry>,
    pub workers: usize,
}

impl Plan {
    /// The launch for a run, or `None` when its module map is not fixed yet.
    pub fn of(run: &Run, lang: Lang) -> Option<Self> {
        if run.modules.is_empty() {
            return None;
        }
        let entries = run.modules.iter().enumerate().map(|(index, module)| {
            let owners: Vec<&str> = run.goals.iter().filter(|g| g.modules.contains(&index)).map(|g| g.id.as_ref()).collect();
            let units = module.units.len();
            let kind = if units == 1 {
                i18n::translate(lang, T, "1 unit").to_owned()
            } else {
                i18n::fill(i18n::translate(lang, T, "{} units"), &[&units.to_string()])
            };
            Entry {
                name: module.id.clone(),
                owner: if owners.is_empty() { "—".into() } else { owners.join(" ").into() },
                kind: kind.into(),
                units,
            }
        }).collect();
        let workers = run.units.iter().filter(|u| u.state == UnitState::Running).count();
        Some(Self { entries, workers })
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
    pub workers: usize,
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
        workers: (plan.workers as f32 * share).round() as usize,
        gather: (0..plan.entries.len()).map(|i| { let at = plan.registers_at(i); ease_out(seg(p, at, at + GATHER)) }).collect(),
        settle: smooth(seg(p, ASSEMBLY_REGISTER, 1.0 - ASSEMBLY_HANDOVER)),
        fade: seg(p, 1.0 - ASSEMBLY_HANDOVER, 1.0),
    })
}

/// Whether a wish has just started: it was watched with no module map, and now has one.
pub fn begins(watched_modules: Option<usize>, modules: usize) -> bool {
    watched_modules == Some(0) && modules > 0
}

fn scatter(module: usize, spark: usize) -> (f32, f32) {
    let seed = (module as u32).wrapping_mul(2_654_435_761) ^ (spark as u32).wrapping_mul(40_503);
    let a = (seed % 1000) as f32 / 1000.0;
    let b = ((seed / 1000) % 1000) as f32 / 1000.0;
    (0.06 + 0.88 * a, 0.08 + 0.84 * b)
}

/// Where module `index` of `n` shines in the constellation, and where the mesh draws it.
fn star(index: usize, n: usize, w: f32, h: f32) -> ((f32, f32), (f32, f32)) {
    let angle = index as f32 / n.max(1) as f32 * TAU - PI / 2.0;
    let r = RING * w.min(h);
    let ring = (w / 2.0 + r * angle.cos(), h / 2.0 + r * angle.sin());
    let k = if n > 1 { index as f32 / (n - 1) as f32 } else { 0.5 };
    let column = (w * COLUMN_AT, h * lerp(COLUMN_SPAN.0, COLUMN_SPAN.1, k));
    (ring, column)
}

/// Where spark `spark` of module `index` is drawn in a `w` by `h` field.
pub fn spark_at(index: usize, spark: usize, n: usize, w: f32, h: f32, gather: f32, settle: f32) -> (f32, f32) {
    let (sx, sy) = scatter(index, spark);
    let (ring, column) = star(index, n, w, h);
    let angle = spark as f32 / SPARKS as f32 * TAU;
    let home = (lerp(ring.0, column.0, settle), lerp(ring.1, column.1, settle));
    let near = (home.0 + CLUSTER * (1.0 - settle) * angle.cos(), home.1 + CLUSTER * (1.0 - settle) * angle.sin());
    (lerp(sx * w, near.0, gather), lerp(sy * h, near.1, gather))
}

fn paint_field(window: &mut Window, bounds: Bounds<Pixels>, f: &Frame, n: usize, warm: [Hsla; 2], line: Hsla) {
    let (ox, oy, w, h) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y), f32::from(bounds.size.width), f32::from(bounds.size.height));
    let square = |window: &mut Window, (x, y): (f32, f32), side: f32, color: Hsla| {
        let b = Bounds { origin: point(px(ox + x - side / 2.0), px(oy + y - side / 2.0)), size: size(px(side), px(side)) };
        window.paint_quad(fill(b, color));
    };
    let core = (w * CORE_AT.0, h * CORE_AT.1);
    let stars: Vec<(f32, f32)> = (0..f.registered).map(|i| {
        let (ring, column) = star(i, n, w, h);
        (lerp(ring.0, column.0, f.settle), lerp(ring.1, column.1, f.settle))
    }).collect();
    for pair in stars.windows(2) {
        let mut path = PathBuilder::stroke(px(1.0));
        path.move_to(point(px(ox + pair[0].0), px(oy + pair[0].1)));
        path.line_to(point(px(ox + pair[1].0), px(oy + pair[1].1)));
        if let Ok(path) = path.build() { window.paint_path(path, line.opacity(LINE_ALPHA * (1.0 - f.settle))); }
    }
    for s in &stars {
        let mut path = PathBuilder::stroke(px(1.0));
        path.move_to(point(px(ox + core.0), px(oy + core.1)));
        path.line_to(point(px(ox + s.0), px(oy + s.1)));
        if let Ok(path) = path.build() { window.paint_path(path, line.opacity(LINE_ALPHA * f.settle)); }
    }
    for (i, gather) in f.gather.iter().enumerate() {
        let color = warm[i % 2];
        for spark in 0..SPARKS {
            let at = spark_at(i, spark, n, w, h, *gather, f.settle);
            square(window, at, SPARK_SIDE, color.opacity(lerp(0.35, 0.9, *gather)));
        }
        if i < f.registered {
            square(window, stars[i], STAR_SIDE, STAMP_GOLD.opacity(*gather));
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

/// The launch drawn over the Run columns; `on_skip` ends it.
pub fn overlay(plan: &Plan, f: &Frame, t: &Tokens, d: Density, cx: &App, on_skip: impl Fn(&mut Window, &mut App) + 'static) -> impl IntoElement {
    let n = plan.entries.len();
    let total_units: usize = plan.entries.iter().map(|e| e.units).sum();
    let warm = [STAMP_GOLD, t.review];
    let line = t.orbit;
    let field = f.clone();
    let on_skip = std::rc::Rc::new(on_skip);
    let skip = on_skip.clone();
    let cells = (0..n).map(|i| div().flex_1().h(px(CELL_HEIGHT)).bg(if i < f.registered { STAMP_GOLD } else { t.border }));
    let rows = plan.entries.iter().take(f.registered).enumerate().map(|(i, e)| {
        h_row(d).id(("run-assembly-module", i)).test_support()
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(t.text).child(e.name.clone()))
            .child(tag(e.owner.clone(), t, d))
            .child(tag(e.kind.clone(), t, d))
    });
    div().id("run-assembly").test_support().absolute().inset_0().flex().flex_col()
        .bg(t.canvas.opacity(VEIL)).opacity(1.0 - f.fade)
        .p(theme::space(d, Step::Xl)).gap(theme::space(d, Step::Lg))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| { cx.stop_propagation(); on_skip(window, cx); })
        .child(div().flex().flex_row().items_end().gap(theme::space(d, Step::Xxl))
            .child(counter("Modules", format!("{}/{}", f.registered, n), t, d, cx))
            .child(counter("Units", format!("{}/{}", f.units, total_units), t, d, cx))
            .child(counter("Workers", f.workers.to_string(), t, d, cx))
            .child(div().flex_1())
            .child(crate::desktop::components::Button::new("run-assembly-skip", i18n::tr(cx, T, "Skip"), t)
                .variant(crate::desktop::components::ButtonVariant::Ghost)
                .on_click(move |_, window, cx| skip(window, cx))))
        .child(div().flex().flex_row().w_full().gap(px(CELL_GAP)).children(cells))
        .child(div().flex().flex_row().flex_1().min_h_0().gap(theme::space(d, Step::Lg))
            .child(div().flex().flex_col().flex_none().w(px(LIST_WIDTH)).gap(theme::space(d, Step::Xs)).overflow_hidden().children(rows))
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| paint_field(window, bounds, &field, n, warm, line)).flex_1().h_full()))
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

    fn plan() -> Plan {
        let state = demo::state();
        let run = state.runs.iter().find(|r| !r.modules.is_empty()).expect("a demo run with modules");
        Plan::of(run, Lang::En).expect("a fixed module map")
    }

    #[test]
    fn the_launch_lists_the_wish_s_real_modules_with_owner_and_kind() {
        let state = demo::state();
        let run = state.runs.iter().find(|r| !r.modules.is_empty()).unwrap();
        let p = Plan::of(run, Lang::En).unwrap();
        assert_eq!(p.entries.len(), run.modules.len());
        for (entry, module) in p.entries.iter().zip(&run.modules) {
            assert_eq!(entry.name, module.id);
            assert_eq!(entry.units, module.units.len());
        }
        assert!(p.entries.iter().any(|e| e.owner.starts_with('G')), "owners are the plan's goals");
        let mut empty = run.clone();
        empty.modules.clear();
        assert_eq!(Plan::of(&empty, Lang::En), None, "no module map, no launch");
        assert!(Plan::of(run, Lang::ZhTw).unwrap().entries.iter().all(|e| e.kind.contains("單元")));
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
    }

    #[test]
    fn the_constellation_settles_on_the_mesh_column_and_the_launch_ends_in_the_run_view() {
        let p = plan();
        let n = p.entries.len();
        let total = p.duration();
        let early = frame(&p, Duration::ZERO).unwrap();
        assert_eq!(early.settle, 0.0);
        assert_eq!(early.fade, 0.0);
        let (w, h) = (600.0, 400.0);
        let settled = spark_at(0, 3, n, w, h, 1.0, 1.0);
        let column = star(0, n, w, h).1;
        assert!((settled.0 - column.0).abs() < 0.01 && (settled.1 - column.1).abs() < 0.01, "sparks land on the module's place");
        assert_eq!(frame(&p, total), None, "over at its duration: the Run view itself");
        assert!(frame(&p, total.mul_f32(0.99)).unwrap().fade > 0.9, "it fades into the Run view");
    }

    #[test]
    fn a_launch_begins_only_when_a_watched_wish_gets_its_module_map() {
        assert!(begins(Some(0), 5));
        assert!(!begins(None, 5), "a wish first seen with its map does not replay by itself");
        assert!(!begins(Some(5), 5));
        assert!(!begins(Some(0), 0));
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
