pub(super) const REVEAL_MARGIN: f32 = 24.0;

/// How far out and in the graph can be zoomed. The floor is low enough to frame a 900-unit run.
pub(super) const MIN_ZOOM: f32 = 0.1;
pub(super) const MAX_ZOOM: f32 = 3.0;

/// Zoom per pixel of Ctrl+wheel: one wheel notch (about 20 px) is roughly 10%.
const WHEEL_ZOOM_RATE: f32 = 0.005;

/// However far the graph is panned, this much of it stays in the panel.
pub(super) const KEEP_VISIBLE: f32 = 80.0;
const FIT_PAD: f32 = 24.0;
/// The zoom controls' box at the panel's bottom-right, and its gap from the panel's edge. The width
/// has a little slack for the longer English label.
const CONTROLS_W: f32 = 200.0;
const CONTROLS_H: f32 = 44.0;
const CONTROLS_INSET: f32 = 10.0;
/// Clear space kept between the controls and anything else drawn near them.
pub(super) const CONTROLS_GAP: f32 = 12.0;
/// The strip along the bottom that Fit and keyboard reveal leave free for the controls.
pub(super) const CONTROLS_BAND: f32 = CONTROLS_H + CONTROLS_INSET + CONTROLS_GAP;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Pt {
    pub(super) x: f32,
    pub(super) y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rect {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

impl Rect {
    pub(super) fn right(&self) -> f32 {
        self.x + self.w
    }

    pub(super) fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub(super) fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }

    pub(super) fn contains(&self, p: Pt) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub(super) fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }

    pub(super) fn union(&self, other: &Rect) -> Rect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Rect { x, y, w: self.right().max(other.right()) - x, h: self.bottom().max(other.bottom()) - y }
    }
}

/// How the graph is looked at. The layout is in graph units; a point is drawn at
/// `graph * zoom + pan`, in pixels from the panel's top left. Zoom 1 with no pan is the graph
/// exactly as laid out, and a vertical pan is what scrolling used to be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    pub(super) zoom: f32,
    pub(super) pan: Pt,
}

impl Default for View {
    fn default() -> Self {
        Self { zoom: 1.0, pan: Pt::default() }
    }
}

impl View {
    pub(super) fn to_screen(&self, p: Pt) -> Pt {
        Pt { x: p.x * self.zoom + self.pan.x, y: p.y * self.zoom + self.pan.y }
    }

    pub(super) fn to_graph(&self, p: Pt) -> Pt {
        Pt { x: (p.x - self.pan.x) / self.zoom, y: (p.y - self.pan.y) / self.zoom }
    }

    pub(super) fn rect(&self, r: Rect) -> Rect {
        let at = self.to_screen(Pt { x: r.x, y: r.y });
        Rect { x: at.x, y: at.y, w: r.w * self.zoom, h: r.h * self.zoom }
    }

    /// Zoomed by `factor` about a point on screen, which keeps the same spot of the graph under it.
    pub(super) fn zoomed_about(self, anchor: Pt, factor: f32) -> View {
        let zoom = (self.zoom * factor).clamp(self.zoom.min(MIN_ZOOM), MAX_ZOOM);
        let under = self.to_graph(anchor);
        View { zoom, pan: Pt { x: anchor.x - under.x * zoom, y: anchor.y - under.y * zoom } }
    }

    pub(super) fn panned(self, dx: f32, dy: f32) -> View {
        View { zoom: self.zoom, pan: Pt { x: self.pan.x + dx, y: self.pan.y + dy } }
    }
}

/// The zoom factor for a Ctrl+wheel movement: up zooms in, down out, by the same ratio.
pub(super) fn wheel_zoom(dy: f32) -> f32 {
    (dy * WHEEL_ZOOM_RATE).exp()
}

/// Keeps a pan on one axis within reach: at least `KEEP_VISIBLE` of the content (or all of it,
/// when smaller) stays in the panel.
fn clamp_axis(pan: f32, lo: f32, hi: f32, zoom: f32, panel: f32) -> f32 {
    let keep = KEEP_VISIBLE.min((hi - lo) * zoom).min(panel).max(0.0);
    let (min, max) = (keep - hi * zoom, panel - keep - lo * zoom);
    if min > max {
        (min + max) / 2.0
    } else {
        pan.clamp(min, max)
    }
}

/// The view with the graph kept in reach and the zoom within its range.
pub(super) fn clamp_view(view: View, content: Option<Rect>, width: f32, height: f32) -> View {
    // An initial fit can be smaller than the interactive zoom floor for very large runs.
    let zoom = view.zoom.clamp(f32::MIN_POSITIVE, MAX_ZOOM);
    let Some(c) = content else {
        return View { zoom, ..view };
    };
    View {
        zoom,
        pan: Pt {
            x: clamp_axis(view.pan.x, c.x, c.right(), zoom, width),
            y: clamp_axis(view.pan.y, c.y, c.bottom(), zoom, height),
        },
    }
}

/// The view that frames all of `content` in the panel, centred, never enlarged past its true size.
pub(super) fn fit_view(content: Rect, width: f32, height: f32) -> View {
    // The bottom strip belongs to the zoom controls, so the graph is framed above it.
    let height = (height - CONTROLS_BAND).max(1.0);
    let zoom = ((width - FIT_PAD * 2.0) / content.w.max(1.0))
        .min((height - FIT_PAD * 2.0) / content.h.max(1.0))
        .clamp(MIN_ZOOM, 1.0);
    View {
        zoom,
        pan: Pt {
            x: (width - content.w * zoom) / 2.0 - content.x * zoom,
            y: (height - content.h * zoom) / 2.0 - content.y * zoom,
        },
    }
}

/// Where the zoom controls sit in a panel of this size.
pub(super) fn controls_rect(width: f32, height: f32) -> Rect {
    Rect {
        x: width - CONTROLS_INSET - CONTROLS_W,
        y: height - CONTROLS_INSET - CONTROLS_H,
        w: CONTROLS_W,
        h: CONTROLS_H,
    }
}

/// The view that brings `rect` (in graph units) on screen, leaving the view alone when it already is.
pub(super) fn reveal_view(view: View, rect: Rect, width: f32, height: f32) -> View {
    let s = view.rect(rect);
    let mut pan = view.pan;
    if s.y < REVEAL_MARGIN || s.bottom() > height - CONTROLS_BAND {
        pan.y += height / 2.0 - s.cy();
    }
    if s.x < 0.0 || s.right() > width {
        pan.x += width / 2.0 - (s.x + s.w / 2.0);
    }
    View { zoom: view.zoom, pan }
}
