//! The Celestial Order's ornaments, after the Chronos portrait: the tarot frame, the measured
//! divider, the state glyphs, the fixed star field and the portrait itself.
//! The geometry functions are pure, so the drawing can be tested without a window.
use super::model::UnitState;
use crate::desktop::theme::{font, lift_shadow, ornament_tokens as ot, selection_glow, space, Density, Step, Tokens, TypeSize, RADIUS_CARD};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;
use std::borrow::Cow;
use std::f32::consts::TAU;

/// Caption ornaments use paths rather than platform fonts. Order follows the model table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Celestial { Sun, Moon, Earth, Star, Jupiter, Saturn, Venus, Mercury, Gemini, Dot }

fn celestial_arc(x:f32,y:f32,r:f32,from:f32,to:f32,steps:usize) -> Vec<(f32,f32)> {
    arc(x,y,r,from,to,steps).into_iter().map(|p|(f32::from(p.x),f32::from(p.y))).collect()
}

pub fn celestial_paths(glyph: Celestial, side: f32) -> Vec<Vec<(f32, f32)>> {
    use Celestial::*;
    let circle = |x, y, r| celestial_arc(x, y, r, 0., 360., 32);
    let paths = match glyph {
        Sun => vec![circle(6.,6.,4.3),circle(6.,6.,0.65)],
        Moon => vec![celestial_arc(6.5,6.,4.6,60.,300.,28),celestial_arc(8.8,6.,4.05,90.,270.,24)],
        Earth => vec![circle(6.,7.6,3.1),vec![(6.,0.8),(6.,4.5)],vec![(3.9,2.5),(8.1,2.5)]],
        Star => vec![vec![(6.,0.6),(7.5,4.5),(11.4,6.),(7.5,7.5),(6.,11.4),(4.5,7.5),(0.6,6.),(4.5,4.5),(6.,0.6)]],
        Jupiter => vec![vec![(2.,2.),(4.,1.4),(5.,2.3),(4.7,4.),(2.,7.),(10.,7.)],vec![(8.,1.),(8.,11.)]],
        Saturn => vec![vec![(4.,0.8),(4.,10.7)],vec![(1.7,3.),(6.5,3.)],vec![(4.,6.),(6.,4.8),(8.,5.2),(8.7,6.8),(7.5,9.8),(8.5,11.),(10.,10.6)]],
        Venus => vec![circle(6.,3.8,2.9),vec![(6.,6.7),(6.,11.2)],vec![(3.6,9.),(8.4,9.)]],
        Mercury => vec![circle(6.,5.,2.6),celestial_arc(6.,0.8,2.6,0.,180.,16),vec![(6.,7.6),(6.,11.4)],vec![(3.6,9.5),(8.4,9.5)]],
        Gemini => vec![vec![(3.7,2.),(3.7,10.)],vec![(8.3,2.),(8.3,10.)],vec![(1.,1.),(3.5,2.),(8.5,2.),(11.,1.)],vec![(1.,11.),(3.5,10.),(8.5,10.),(11.,11.)]],
        Dot => vec![circle(6.,6.,1.1)],
    };
    paths.into_iter().map(|p| p.into_iter().map(|(x,y)| (x*side/12.,y*side/12.)).collect()).collect()
}

pub fn celestial(t: &Tokens, glyph: Celestial, side: f32) -> impl IntoElement {
    let ink = if glyph == Celestial::Dot { t.muted } else { t.gold };
    canvas(|_,_,_| (), move |bounds,_,window,_| {
        let b = Box2::of(bounds);
        for path in celestial_paths(glyph, side) {
            let path: Vec<_> = path.into_iter().map(|(x,y)| point(px(b.x+x),px(b.y+y))).collect();
            stroke(window, &path, false, 1.15, ink);
        }
    }).flex_none().size(px(side))
}

/// The asset path of the portrait. Served by [`Assets`] from the PNG inside `assets/chronos.ico`.
pub const PORTRAIT: &str = "chronos/portrait.png";
static ICON: &[u8] = include_bytes!("../../assets/chronos.ico");

/// How far the frame's second hairline sits inside the first.
pub const FRAME_INSET: f32 = 3.0;
/// Half the diagonal of a corner stud.
pub const STUD: f32 = 2.0;
/// The side of one checkerboard cell of the divider.
pub const CHECKER_CELL: f32 = 4.0;
/// How far the divider's cells lean from the orbit line toward the muted type.
const CHECKER_INK: f32 = 0.35;
pub const DIVIDER_H: f32 = 12.0;

/// Seconds per breath for everything that moves: within the 1.5 to 3 s the design allows.
pub const BREATH_SECONDS: f32 = 2.4;

/// The fixed star field: one cell in this many pixels may hold a star.
const STAR_CELL: f32 = 86.0;
const STAR_CHANCE: u32 = 62;
/// Stars stay below this opacity, so they are atmosphere and never compete with content.
pub const STAR_MAX_ALPHA: f32 = 0.055;

/// The largest PNG image inside an ICO file. Windows icons store their 256px image as PNG.
pub fn ico_png(ico: &[u8]) -> Option<&[u8]> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(ico.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(ico.get(i..i + 4)?.try_into().ok()?) as usize);
    if u16_at(0)? != 0 || u16_at(2)? != 1 {
        return None;
    }
    (0..u16_at(4)? as usize)
        .filter_map(|i| {
            let entry = 6 + 16 * i;
            let side = match *ico.get(entry)? {
                0 => 256,
                n => n as u32,
            };
            let (len, offset) = (u32_at(entry + 8)?, u32_at(entry + 12)?);
            let data = ico.get(offset..offset.checked_add(len)?)?;
            data.starts_with(b"\x89PNG\r\n\x1a\n").then_some((side, data))
        })
        .max_by_key(|(side, _)| *side)
        .map(|(_, data)| data)
}

/// The app's asset source: the kit's icons, plus the portrait cut from the window icon so the art
/// is stored once.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == PORTRAIT {
            return match ico_png(ICON) {
                Some(png) => Ok(Some(Cow::Borrowed(png))),
                None => Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "assets/chronos.ico holds no PNG image to draw the portrait from",
                )
                .into()),
            };
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut names = gpui_kit::assets::Assets.list(path)?;
        if PORTRAIT.starts_with(path) {
            names.push(PORTRAIT.into());
        }
        Ok(names)
    }
}

/// The portrait at a given size.
pub fn portrait(side: f32) -> Img {
    img(PORTRAIT).flex_none().size(px(side))
}

/// The portrait large and dim, for the space behind an empty state. Its edges dissolve into the
/// canvas, and the bottom fades out fully, so text placed below it sits on the plain canvas.
pub fn portrait_backdrop(t: &Tokens, side: f32, dark: bool) -> Div {
    let fade = |angle: f32| linear_gradient(angle, linear_color_stop(t.canvas, 0.0), linear_color_stop(t.canvas.opacity(ot::TRANSPARENT), 1.0));
    let edge = relative(ot::BACKDROP_EDGE);
    div()
        .relative()
        .flex_none()
        .size(px(side))
        .child(portrait(side).opacity(if dark { ot::BACKDROP_DARK_ALPHA } else { ot::BACKDROP_LIGHT_ALPHA }))
        .child(div().absolute().left_0().right_0().top_0().h(edge).bg(fade(180.0)))
        .child(div().absolute().top_0().bottom_0().left_0().w(edge).bg(fade(90.0)))
        .child(div().absolute().top_0().bottom_0().right_0().w(edge).bg(fade(270.0)))
        .child(div().absolute().left_0().right_0().bottom_0().h(relative(ot::BACKDROP_BOTTOM)).bg(fade(0.0)))
}

/// A periodic 0..1 swell, 0 at rest. Everything that moves in the app breathes at this pace.
pub fn breath(seconds: f32) -> f32 {
    0.5 - 0.5 * (TAU * seconds / BREATH_SECONDS).cos()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Box2 {
    fn of(bounds: Bounds<Pixels>) -> Self {
        Self {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            w: f32::from(bounds.size.width),
            h: f32::from(bounds.size.height),
        }
    }

    fn bounds(&self) -> Bounds<Pixels> {
        Bounds { origin: point(px(self.x), px(self.y)), size: size(px(self.w), px(self.h)) }
    }
}

/// Where the parts of a tarot frame go inside `outer`.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameGeometry {
    pub outer: Box2,
    /// The second hairline, or `None` when the frame is too small to hold it.
    pub inner: Option<Box2>,
    /// Centres of the corner studs on the rounded corners' midpoints, clockwise from the top left.
    pub studs: [(f32, f32); 4],
}

pub fn frame_geometry(outer: Box2) -> FrameGeometry {
    let room = FRAME_INSET * 2.0 + 2.0;
    let inner = (outer.w > room && outer.h > room).then(|| Box2 {
        x: outer.x + FRAME_INSET,
        y: outer.y + FRAME_INSET,
        w: outer.w - FRAME_INSET * 2.0,
        h: outer.h - FRAME_INSET * 2.0,
    });
    // On the outer hairline's centre line, half a pixel inside the box.
    let (l, t, r, b) = (outer.x + 0.5, outer.y + 0.5, outer.x + outer.w - 0.5, outer.y + outer.h - 0.5);
    let k = f32::from(RADIUS_CARD) * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
    FrameGeometry { outer, inner, studs: [(l + k, t + k), (r - k, t + k), (r - k, b - k), (l + k, b - k)] }
}

fn diamond(window: &mut Window, (x, y): (f32, f32), half: f32, color: Hsla) {
    let mut b = PathBuilder::fill();
    b.move_to(point(px(x), px(y - half)));
    b.line_to(point(px(x + half), px(y)));
    b.line_to(point(px(x), px(y + half)));
    b.line_to(point(px(x - half), px(y)));
    b.close();
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn paint_frame(window: &mut Window, bounds: Bounds<Pixels>, line: Hsla, inner: Hsla, stud: Hsla) {
    let g = frame_geometry(Box2::of(bounds));
    window.paint_quad(outline(g.outer.bounds(), line, BorderStyle::Solid).corner_radii(RADIUS_CARD));
    if let Some(box2) = g.inner {
        window.paint_quad(outline(box2.bounds(), inner, BorderStyle::Solid).corner_radii((RADIUS_CARD - px(FRAME_INSET)).max(Pixels::ZERO)));
    }
    for center in g.studs {
        diamond(window, center, STUD, stud);
    }
}

/// The tarot frame for moments that matter: a hairline in `line`, a second hairline inset 3px in
/// `orbit`, and gold diamond studs at the corners. `fill` is the frame's opaque background.
/// Add padding and children to the returned element as to any `div`.
pub fn frame(t: &Tokens, line: Hsla, fill: Hsla) -> Div {
    let (inner, stud) = (t.orbit, t.gold);
    div().relative().rounded(RADIUS_CARD).bg(fill).child(
        canvas(|_, _, _| (), move |bounds, _, window, _| paint_frame(window, bounds, line, inner, stud))
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
    )
}

/// The Secession divider: two rows of square cells in a checkerboard, as the 1900s print borders.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckerGeometry {
    /// Each painted cell as (x, y, side), in the divider's own coordinates.
    pub cells: Vec<(f32, f32, f32)>,
}

/// Whole cells only, centred across `width` between the margins, so both ends finish on a cell.
pub fn checker_geometry(width: f32, height: f32, margin: f32) -> CheckerGeometry {
    let room = width - margin * 2.0;
    if !(room.is_finite() && height.is_finite()) || room < CHECKER_CELL * 2.0 || height < CHECKER_CELL * 2.0 {
        return CheckerGeometry { cells: Vec::new() };
    }
    let columns = (room / CHECKER_CELL).floor() as usize;
    let left = margin + (room - columns as f32 * CHECKER_CELL) / 2.0;
    let top = ((height - CHECKER_CELL * 2.0) / 2.0).floor();
    let cells = (0..2)
        .flat_map(|row| (0..columns).filter(move |column| (column + row) % 2 == 0).map(move |column| (row, column)))
        .map(|(row, column)| (left + column as f32 * CHECKER_CELL, top + row as f32 * CHECKER_CELL, CHECKER_CELL))
        .collect();
    CheckerGeometry { cells }
}

fn paint_divider(window: &mut Window, bounds: Bounds<Pixels>, ink: Hsla, margin: f32) {
    let o = Box2::of(bounds);
    for (x, y, side) in checker_geometry(o.w, o.h, margin).cells {
        let cell = Bounds { origin: point(px((o.x + x).floor()), px((o.y + y).floor())), size: size(px(side), px(side)) };
        window.paint_quad(fill(cell, ink));
    }
}

/// The checkerboard divider across the available width, leaving `margin` at each end.
pub fn divider(t: &Tokens, margin: f32) -> impl IntoElement {
    let ink = checker_ink(t);
    canvas(|_, _, _| (), move |bounds, _, window, _| paint_divider(window, bounds, ink, margin))
        .w_full()
        .h(px(DIVIDER_H))
        .flex_none()
}

/// The divider's cells: structure drawn in the type colour, quiet enough never to read as text.
pub fn checker_ink(t: &Tokens) -> Hsla {
    crate::desktop::motion::mix(t.orbit, t.muted, CHECKER_INK)
}

fn arc(cx: f32, cy: f32, r: f32, from_deg: f32, to_deg: f32, steps: usize) -> Vec<Point<Pixels>> {
    (0..=steps)
        .map(|i| {
            let a = (from_deg + (to_deg - from_deg) * i as f32 / steps as f32).to_radians();
            point(px(cx + r * a.cos()), px(cy + r * a.sin()))
        })
        .collect()
}

fn stroke(window: &mut Window, points: &[Point<Pixels>], closed: bool, width: f32, color: Hsla) {
    let mut b = PathBuilder::stroke(px(width));
    b.add_polygon(points, closed);
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn dot(window: &mut Window, cx: f32, cy: f32, r: f32, color: Hsla) {
    let bounds = Bounds { origin: point(px(cx - r), px(cy - r)), size: size(px(r * ot::DIAMETER_FACTOR), px(r * ot::DIAMETER_FACTOR)) };
    window.paint_quad(fill(bounds, color).corner_radii(px(r)));
}

/// Paints the shape that says a state, centred on `(cx, cy)` within radius `r`:
/// a steady star when verified, a breathing ring when running, an open eye when it needs review,
/// a broken ring with a cross when it failed, and a faint point while it waits.
/// `breath` is 0..1; pass a constant when nothing should move.
pub fn paint_glyph(window: &mut Window, cx: f32, cy: f32, r: f32, state: UnitState, color: Hsla, breath: f32) {
    let line = (r * 0.16).clamp(1.1, 1.8);
    let at = |x: f32, y: f32| point(px(cx + x * r), px(cy + y * r));
    match state {
        UnitState::Verified => {
            let mut b = PathBuilder::fill();
            let k = 0.17;
            b.move_to(at(0.0, -1.0));
            b.curve_to(at(1.0, 0.0), at(k, -k));
            b.curve_to(at(0.0, 1.0), at(k, k));
            b.curve_to(at(-1.0, 0.0), at(-k, k));
            b.curve_to(at(0.0, -1.0), at(-k, -k));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        }
        UnitState::Running => {
            let ring = r * (0.62 + 0.26 * breath);
            stroke(window, &arc(cx, cy, ring, 0.0, 360.0, 40), true, line, color.opacity(ot::RUNNING_ALPHA - ot::RUNNING_ALPHA_RANGE * breath));
            dot(window, cx, cy, r * 0.3, color);
        }
        UnitState::Built => {
            let mut b = PathBuilder::stroke(px(line));
            b.move_to(at(-1.0, 0.0));
            b.curve_to(at(1.0, 0.0), at(0.0, -0.95));
            b.curve_to(at(-1.0, 0.0), at(0.0, 0.95));
            b.close();
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
            dot(window, cx, cy, r * 0.3, color);
        }
        UnitState::Failed => {
            let ring = r * 0.86;
            stroke(window, &arc(cx, cy, ring, -30.0, 120.0, 20), false, line, color);
            stroke(window, &arc(cx, cy, ring, 150.0, 300.0, 20), false, line, color);
            let c = 0.36;
            stroke(window, &[at(-c, -c), at(c, c)], false, line, color);
            stroke(window, &[at(-c, c), at(c, -c)], false, line, color);
        }
        UnitState::Pending => dot(window, cx, cy, (r * 0.26).max(1.7), color),
    }
}

/// A state glyph as an element of `side` pixels.
pub fn glyph(state: UnitState, side: f32, color: Hsla, breath: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let b = Box2::of(bounds);
        paint_glyph(window, b.x + b.w / 2.0, b.y + b.h / 2.0, side * 0.42, state, color, breath);
    })
    .flex_none()
    .size(px(side))
}

fn ring_points(cx: f32, cy: f32, r: f32, from: f32, to: f32) -> Vec<Point<Pixels>> {
    let (sin, cos) = (-20.0f32).to_radians().sin_cos();
    (0..=32)
        .map(|i| {
            let a = from + (to - from) * i as f32 / 32.0;
            let (x, y) = (r * a.cos(), r * 0.34 * a.sin());
            point(px(cx + x * cos - y * sin), px(cy + x * sin + y * cos))
        })
        .collect()
}

/// A ringed body, as the graph draws a module: a planet holding the state glyph, inside a tilted
/// ring whose near half passes in front of it. `fill` is the planet's face.
#[allow(clippy::too_many_arguments)]
pub fn paint_body(window: &mut Window, cx: f32, cy: f32, r: f32, state: UnitState, color: Hsla, ring: Hsla, fill: Hsla, breath: f32) {
    let planet = r * 0.62;
    stroke(window, &ring_points(cx, cy, r, std::f32::consts::PI, TAU), false, 1.0, ring);
    dot(window, cx, cy, planet, fill);
    stroke(window, &arc(cx, cy, planet, 0.0, 360.0, 36), true, 1.0, color.opacity(ot::BODY_ALPHA));
    paint_glyph(window, cx, cy, planet * 0.74, state, color, breath);
    stroke(window, &ring_points(cx, cy, r, 0.0, std::f32::consts::PI), false, 1.0, ring);
}

pub fn body(state: UnitState, side: f32, color: Hsla, ring: Hsla, fill: Hsla, breath: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let b = Box2::of(bounds);
        paint_body(window, b.x + b.w / 2.0, b.y + b.h / 2.0, side * 0.5, state, color, ring, fill, breath);
    })
    .flex_none()
    .size(px(side))
}

/// One fixed star: position in panel coordinates, radius and opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Star {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub alpha: f32,
}

fn hash(a: u32, b: u32, salt: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9e37_79b1) ^ b.wrapping_mul(0x85eb_ca77) ^ salt.wrapping_mul(0xc2b2_ae3d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// The sparse star field behind the graph. Each star belongs to a fixed cell of the panel, so a
/// star never moves, and resizing only reveals or hides stars at the edges.
pub fn star_field(width: f32, height: f32) -> Vec<Star> {
    if width <= 0.0 || height <= 0.0 {
        return vec![];
    }
    let (cols, rows) = ((width / STAR_CELL).ceil() as u32, (height / STAR_CELL).ceil() as u32);
    let unit = |h: u32| (h % 10_000) as f32 / 10_000.0;
    let mut stars = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            if hash(col, row, 1) % 100 >= STAR_CHANCE {
                continue;
            }
            let x = (col as f32 + unit(hash(col, row, 2))) * STAR_CELL;
            let y = (row as f32 + unit(hash(col, row, 3))) * STAR_CELL;
            if x >= width || y >= height {
                continue;
            }
            let bright = unit(hash(col, row, 4));
            stars.push(Star { x, y, r: 0.6 + bright * 0.8, alpha: 0.018 + bright * (STAR_MAX_ALPHA - 0.018) });
        }
    }
    stars
}

pub fn paint_stars(window: &mut Window, origin: (f32, f32), stars: &[Star], ink: Hsla) {
    for star in stars {
        dot(window, origin.0 + star.x, origin.1 + star.y, star.r, ink.opacity(star.alpha));
    }
}

/// Paints part of a circle of radius `r` around `(cx, cy)`, as the graph's faint orbits.
pub fn paint_orbit_arc(window: &mut Window, cx: f32, cy: f32, r: f32, from_deg: f32, to_deg: f32, color: Hsla) {
    paint_orbit_arc_with_width(window, cx, cy, r, from_deg, to_deg, color, 1.0);
}

fn paint_orbit_arc_with_width(window: &mut Window, cx: f32, cy: f32, r: f32, from_deg: f32, to_deg: f32, color: Hsla, width: f32) {
    let steps = ((to_deg - from_deg).abs() / 2.0).ceil().max(8.0) as usize;
    stroke(window, &arc(cx, cy, r, from_deg, to_deg, steps), false, width, color);
}

/// Static layers shared by the backdrop and its contrast checks.
#[derive(Clone, Debug, PartialEq)]
pub struct BackdropLayers {
    pub stars: Vec<Star>,
    pub glow_alpha: f32,
    pub vignette_alpha: f32,
}

pub fn backdrop_layers(w: f32, h: f32, dark: bool) -> BackdropLayers {
    BackdropLayers { stars: star_field(w, h), glow_alpha: if dark { 0.05 } else { 0.02 }, vignette_alpha: if dark { 0.15 } else { 0.04 } }
}

/// A fixed canvas: no clock, animation, or frame requests.
pub fn backdrop(t: &Tokens, dark: bool) -> impl IntoElement {
    let (ground, glow, ink) = (t.canvas, t.gold, t.text);
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let b = Box2::of(bounds);
        let layers = backdrop_layers(b.w, b.h, dark);
        window.paint_quad(fill(bounds, ground));
        // Nested, translucent rounded rectangles approximate a diffuse central glow. Their
        // cumulative opacity at the centre is exactly glow_alpha.
        let n = 24;
        let alpha = 1.0 - (1.0 - layers.glow_alpha).powf(1.0 / n as f32);
        for i in (1..=n).rev() {
            let scale = i as f32 / n as f32;
            let (w, h) = (b.w * 0.8 * scale, b.h * 0.8 * scale);
            let rect = Box2 { x: b.x + (b.w - w) / 2.0, y: b.y + (b.h - h) / 2.0, w, h };
            window.paint_quad(fill(rect.bounds(), glow.opacity(alpha)).corner_radii(px(w.min(h) / ot::HALVE)));
        }
        let shade = ot::VIGNETTE_SHADE;
        for (rect, angle) in [
            (Box2 { x: b.x, y: b.y, w: b.w * 0.3, h: b.h }, 90.0),
            (Box2 { x: b.x + b.w * 0.7, y: b.y, w: b.w * 0.3, h: b.h }, 270.0),
            (Box2 { x: b.x, y: b.y, w: b.w, h: b.h * 0.3 }, 180.0),
            (Box2 { x: b.x, y: b.y + b.h * 0.7, w: b.w, h: b.h * 0.3 }, 0.0),
        ] {
            let fade = linear_gradient(angle, linear_color_stop(shade.opacity(layers.vignette_alpha), 0.0), linear_color_stop(shade.opacity(ot::TRANSPARENT), 1.0));
            window.paint_quad(fill(rect.bounds(), fade));
        }
        paint_stars(window, (b.x, b.y), &layers.stars, ink);
    }).absolute().top_0().left_0().size_full()
}

pub const TITLE_FALLBACK: &str = "Palatino Linotype";

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0x2fff | 0x3040..=0x30ff | 0x3100..=0x312f | 0x31a0..=0x31bf | 0x31c0..=0x31ef | 0x31f0..=0x31ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x323af)
}

pub fn title_family(text: &str) -> &'static str {
    if text.chars().any(is_cjk) { "Microsoft JhengHei" } else { "Constantia" }
}

pub fn section_caps(text: &str) -> String {
    text.chars().map(|c| c.to_ascii_uppercase()).collect()
}

pub fn tracked(text: &str) -> String {
    spaced(text, false)
}

/// A Secession heading: wide tracking for Latin letters and figures as well as for CJK.
/// gpui has no letter spacing, so the tracking is a hair space between neighbouring glyphs.
pub fn tracked_latin(text: &str) -> String {
    spaced(text, true)
}

fn spaced(text: &str, latin: bool) -> String {
    let mut out = String::new();
    let mut previous: Option<char> = None;
    for c in text.chars() {
        if let Some(p) = previous {
            let both_cjk = is_cjk(p) && is_cjk(c);
            let both_latin = latin && p.is_ascii_alphanumeric() && c.is_ascii_alphanumeric();
            if both_cjk || both_latin { out.push('\u{200a}'); }
        }
        out.push(c);
        previous = Some(c);
    }
    out
}

struct TitleStyle {
    family: &'static str,
    fallback: &'static str,
    bold: bool,
    size: f32,
}

fn title_style(text: &str) -> TitleStyle {
    TitleStyle { family: title_family(text), fallback: TITLE_FALLBACK, bold: text.chars().any(is_cjk), size: 22.0 }
}

pub fn page_title(t: &Tokens, text: impl Into<SharedString>) -> Div {
    let text = text.into();
    let style = title_style(&text);
    let size = px(style.size);
    let mut title = div().font_family(style.family).text_color(t.text).text_size(size)
        .font_weight(if style.bold { FontWeight::BOLD } else { FontWeight::SEMIBOLD }).child(text.clone().test_text(text));
    title.text_style().font_fallbacks = Some(FontFallbacks::from_fonts(vec![style.fallback.to_string()]));
    title
}

pub fn section_label(t: &Tokens, text: &str) -> Div {
    crate::desktop::components::section_heading(t, text).child(divider(t, 0.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emblem { Hourglass, Scroll, StarBook, Astrolabe, Armillary, ResearchLens }

impl Emblem {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Hourglass => "hourglass",
            Self::Scroll => "scroll",
            Self::StarBook => "star-book",
            Self::Astrolabe => "astrolabe",
            Self::Armillary => "armillary",
            Self::ResearchLens => "research-lens",
        }
    }
}

/// Each polyline is in the square's coordinate system; shapes keep a margin for the ink.
pub fn emblem_strokes(kind: Emblem, side: f32) -> Vec<Vec<(f32, f32)>> {
    let circle = |cx: f32, cy: f32, rx: f32, ry: f32| -> Vec<(f32, f32)> {
        (0..=48).map(|i| { let a = TAU * i as f32 / 48.0; (cx + rx * a.cos(), cy + ry * a.sin()) }).collect()
    };
    let lines: Vec<Vec<(f32, f32)>> = match kind {
        Emblem::Hourglass => vec![vec![(0.22,0.14),(0.78,0.14)], vec![(0.22,0.86),(0.78,0.86)], vec![(0.28,0.14),(0.31,0.28),(0.5,0.5),(0.69,0.72),(0.72,0.86)], vec![(0.72,0.14),(0.69,0.28),(0.5,0.5),(0.31,0.72),(0.28,0.86)], vec![(0.39,0.75),(0.5,0.65),(0.61,0.75)]],
        Emblem::Scroll => vec![vec![(0.23,0.23),(0.23,0.72),(0.29,0.79),(0.76,0.79),(0.81,0.73),(0.76,0.67),(0.68,0.67),(0.68,0.79)], vec![(0.23,0.23),(0.29,0.17),(0.73,0.17),(0.78,0.23),(0.73,0.29),(0.23,0.29)], vec![(0.36,0.41),(0.66,0.41)], vec![(0.36,0.52),(0.66,0.52)], vec![(0.36,0.63),(0.57,0.63)]],
        Emblem::StarBook => vec![vec![(0.12,0.24),(0.32,0.2),(0.5,0.27),(0.68,0.2),(0.88,0.24),(0.88,0.76),(0.68,0.72),(0.5,0.79),(0.32,0.72),(0.12,0.76),(0.12,0.24)], vec![(0.5,0.27),(0.5,0.79)], vec![(0.69,0.35),(0.72,0.43),(0.8,0.46),(0.72,0.49),(0.69,0.57),(0.66,0.49),(0.58,0.46),(0.66,0.43),(0.69,0.35)]],
        Emblem::Astrolabe => vec![circle(0.5,0.48,0.34,0.34), circle(0.5,0.48,0.25,0.25), vec![(0.5,0.1),(0.5,0.86)], vec![(0.12,0.48),(0.88,0.48)], vec![(0.28,0.7),(0.72,0.26)], vec![(0.37,0.9),(0.63,0.9)]],
        Emblem::Armillary => vec![circle(0.5,0.45,0.34,0.34), circle(0.5,0.45,0.15,0.34), circle(0.5,0.45,0.34,0.12), vec![(0.2,0.62),(0.8,0.28)], vec![(0.5,0.79),(0.5,0.9)], vec![(0.3,0.9),(0.7,0.9)]],
        Emblem::ResearchLens => vec![
            circle(0.42, 0.40, 0.28, 0.28),
            vec![(0.62, 0.60), (0.85, 0.83)],
            vec![(0.31, 0.40), (0.42, 0.51), (0.55, 0.30)],
        ],
    };
    let side = side.max(0.0);
    lines.into_iter().map(|line| line.into_iter().map(|(x,y)| (x * side, y * side)).collect()).collect()
}

pub fn emblem(kind: Emblem, side: f32, ink: Hsla) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let b = Box2::of(bounds);
        for line in emblem_strokes(kind, side) {
            let points: Vec<_> = line.into_iter().map(|(x,y)| point(px(b.x + x), px(b.y + y))).collect();
            stroke(window, &points, false, 1.4, ink);
        }
    }).flex_none().size(px(side))
}

fn underline_points(b: Box2, lit: f32) -> Vec<Point<Pixels>> {
    if lit.clamp(0.0, 1.0) <= 0.0 { return Vec::new(); }
    (0..=32).map(|i| {
        let a = std::f32::consts::PI * (0.12 + 0.76 * i as f32 / 32.0);
        point(px(b.x + b.w / ot::ARC_CENTER + b.w * ot::ARC_WIDTH * a.cos()), px(b.y + b.h * ot::ARC_TOP + b.h * ot::ARC_HEIGHT * a.sin()))
    }).collect()
}

pub fn orbit_underline(ink: Hsla, lit: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let lit = lit.clamp(0.0, 1.0);
        let points = underline_points(Box2::of(bounds), lit);
        if !points.is_empty() { stroke(window, &points, false, 1.0, ink.opacity(ink.a * lit)); }
    }).w_full().h(ot::ARC_ELEMENT_HEIGHT).flex_none()
}

pub fn ring_sweep(verified: usize, total: usize) -> Option<f32> {
    (total != 0).then(|| (verified as f64 / total as f64).min(1.0) as f32)
}

const RING_TRACK_WIDTH: f32 = 1.0;
const RING_ARC_WIDTH: f32 = 2.0;
const RING_TRACK_ALPHA: f32 = 0.35;
const RING_ARC_ALPHA: f32 = 1.0;

fn ring_arcs(t: &Tokens, sweep: f32) -> Vec<(f32, f32, f32, Hsla)> {
    let mut arcs = vec![(0.0, 360.0, RING_TRACK_WIDTH, t.orbit.opacity(RING_TRACK_ALPHA))];
    if sweep > 0.0 {
        arcs.push((-90.0, -90.0 + 360.0 * sweep, RING_ARC_WIDTH, t.gold.opacity(RING_ARC_ALPHA)));
    }
    arcs
}

pub fn progress_ring(t: &Tokens, verified: usize, total: usize, side: f32) -> Option<AnyElement> {
    let sweep = ring_sweep(verified, total)?;
    let arcs = ring_arcs(t, sweep);
    Some(canvas(|_, _, _| (), move |bounds, _, window, _| {
        let b = Box2::of(bounds);
        let (cx, cy, r) = (b.x + b.w / 2.0, b.y + b.h / 2.0, (side / 2.0 - 1.0).max(0.0));
        for &(from, to, width, color) in &arcs {
            paint_orbit_arc_with_width(window, cx, cy, r, from, to, color, width);
        }
    }).flex_none().size(px(side)).into_any_element())
}

fn gold_fill_stops(t: &Tokens) -> [LinearColorStop; 2] {
    let leaf = t.gold_leaf(super::theme::Press::Normal);
    [linear_color_stop(leaf.top, 0.0), linear_color_stop(leaf.bottom, 1.0)]
}

pub fn gold_fill(t: &Tokens) -> Background {
    let [top, bottom] = gold_fill_stops(t);
    linear_gradient(180.0, top, bottom)
}

pub fn gold_glow(t: &Tokens, strength: f32) -> Vec<BoxShadow> {
    let strength = strength.clamp(0.0, 1.0);
    vec![BoxShadow { color: t.gold.opacity(ot::GOLD_GLOW_ALPHA * strength), offset: Point::default(), blur_radius: ot::GOLD_GLOW_BLUR, spread_radius: ot::GOLD_GLOW_SPREAD, inset: false }]
}

/// The fraction of a bulb occupied by sand.
pub fn sand_height(share_left: f32) -> f32 {
    if share_left.is_nan() { 0.0 } else { share_left.clamp(0.0, 1.0) }
}

/// Hourglass coordinates are local to a square, with sand bounds before clipping to the bulbs.
#[derive(Clone, Debug, PartialEq)]
pub struct HourglassGeometry {
    pub upper: Vec<(f32, f32)>,
    pub lower: Vec<(f32, f32)>,
    pub neck: (f32, f32),
    pub upper_sand: Box2,
    pub lower_sand: Box2,
}

impl HourglassGeometry {
    /// Sand rises from the bottom of each bulb; the returned rectangles are clipped to its outline when painted.
    pub fn sand_rects(&self, share_left: f32) -> (Box2, Box2) {
        let share = sand_height(share_left);
        let portion = |rect: Box2, amount: f32| {
            let h = rect.h * amount;
            Box2 { y: rect.y + rect.h - h, h, ..rect }
        };
        (portion(self.upper_sand, share), portion(self.lower_sand, 1.0 - share))
    }
}

pub fn hourglass_geometry(side: f32) -> HourglassGeometry {
    let s = if side.is_finite() { side.max(0.0) } else { 0.0 };
    let points = |p: &[(f32, f32)]| p.iter().map(|&(x, y)| (x * s, y * s)).collect();
    HourglassGeometry {
        upper: points(&[(0.28, 0.14), (0.72, 0.14), (0.69, 0.28), (0.5, 0.5), (0.31, 0.28)]),
        lower: points(&[(0.5, 0.5), (0.69, 0.72), (0.72, 0.86), (0.28, 0.86), (0.31, 0.72)]),
        neck: (0.5 * s, 0.5 * s),
        upper_sand: Box2 { x: 0.28 * s, y: 0.14 * s, w: 0.44 * s, h: 0.36 * s },
        lower_sand: Box2 { x: 0.28 * s, y: 0.5 * s, w: 0.44 * s, h: 0.36 * s },
    }
}

// Clip the bulb polygon to the horizontal sand surface before filling it.
fn paint_sand(window: &mut Window, origin: (f32, f32), bulb: &[(f32, f32)], rect: Box2, gold: Hsla) {
    if rect.h <= 0.0 { return; }
    let mut clipped = Vec::new();
    let mut previous = *bulb.last().unwrap();
    for &current in bulb {
        let (inside, was_inside) = (current.1 >= rect.y, previous.1 >= rect.y);
        if inside != was_inside {
            let fraction = (rect.y - previous.1) / (current.1 - previous.1);
            clipped.push((previous.0 + fraction * (current.0 - previous.0), rect.y));
        }
        if inside { clipped.push(current); }
        previous = current;
    }
    if clipped.len() < 3 { return; }
    let points: Vec<_> = clipped.iter().map(|&(x, y)| point(px(origin.0 + x), px(origin.1 + y))).collect();
    let mut path = PathBuilder::fill();
    path.add_polygon(&points, true);
    if let Ok(path) = path.build() { window.paint_path(path, gold); }
}

/// A static hourglass. An unknown share is shown as an empty glass with a muted dashed line.
pub fn hourglass(t: &Tokens, share_left: Option<f32>, ink: Hsla, side: f32) -> impl IntoElement {
    let g = hourglass_geometry(side);
    let (gold, muted) = (t.gold, t.muted);
    let side = if side.is_finite() { side.max(0.0) } else { 0.0 };
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let b = Box2::of(bounds);
        let origin = (b.x, b.y);
        if let Some(share) = share_left {
            let (upper, lower) = g.sand_rects(share);
            paint_sand(window, origin, &g.upper, upper, gold);
            paint_sand(window, origin, &g.lower, lower, gold);
        } else {
            for (a, z) in [(0.38, 0.43), (0.47, 0.53), (0.57, 0.62)] {
                stroke(window, &[point(px(b.x + a * side), px(b.y + ot::HOURGLASS_DASH_Y * side)), point(px(b.x + z * side), px(b.y + ot::HOURGLASS_DASH_Y * side))], false, 1.0, muted.opacity(ot::HOURGLASS_DASH_ALPHA));
            }
        }
        for bulb in [&g.upper, &g.lower] {
            let points: Vec<_> = bulb.iter().map(|&(x, y)| point(px(b.x + x), px(b.y + y))).collect();
            stroke(window, &points, true, 1.4, ink);
        }
        for y in [0.14, 0.86] {
            stroke(window, &[point(px(b.x + ot::HOURGLASS_BAR_LEFT * side), px(b.y + y * side)), point(px(b.x + ot::HOURGLASS_BAR_RIGHT * side), px(b.y + y * side))], false, 1.4, ink);
        }
        dot(window, b.x + g.neck.0, b.y + g.neck.1, 0.7, ink);
    }).flex_none().size(px(side))
}

pub fn raised_card_shadows(t: &Tokens, lift: f32, selected: f32) -> Vec<BoxShadow> {
    let mut shadows = lift_shadow(t, lift);
    shadows.extend(selection_glow(t, selected));
    shadows
}

pub fn raised_card(t: &Tokens, lift: f32, selected: f32) -> Div {
    div().bg(t.raised).border_1().border_color(t.border).rounded(RADIUS_CARD).shadow(raised_card_shadows(t, lift, selected))
}

pub fn empty_state(t: &Tokens, title: SharedString, line: SharedString) -> Div {
    let d = Density::Comfortable;
    frame(t, t.border, t.surface).flex().flex_col().items_center().justify_center()
        .text_center().p(space(d, Step::Xl)).gap(space(d, Step::Sm))
        .child(div().text_size(font(d, TypeSize::Title)).text_color(t.text).child(title))
        .child(div().text_size(font(d, TypeSize::Body)).text_color(t.muted).child(line))
}

pub fn stale_note(t: &Tokens, text: SharedString) -> Div {
    let d = Density::Comfortable;
    let color = t.review;
    let side = space(d, Step::Xs);
    div().flex().items_center().gap(space(d, Step::Sm)).text_size(font(d, TypeSize::Caption)).text_color(color)
        .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
            let b = Box2::of(bounds);
            dot(window, b.x + b.w / 2.0, b.y + b.h / 2.0, b.w.min(b.h) / 2.0, color);
        }).size(side).flex_none())
        .child(div().truncate().child(text))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod celestial_tests;
