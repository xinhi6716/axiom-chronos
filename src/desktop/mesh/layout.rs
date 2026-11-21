use super::geometry::{CONTROLS_BAND, Pt, Rect, View};
use crate::desktop::model::{Module, Run, Selection, UnitState};

/// Modules with more units than this fold away their quiet ones.
const FOLD_ABOVE: usize = 6;
pub(super) const CARD_H: f32 = 40.0;
pub(super) const CHIP_H: f32 = 24.0;
pub(super) const CHIP_MIN_W: f32 = 112.0;
pub(super) const CHIP_MAX_W: f32 = 200.0;
pub(super) const CHIP_GAP: f32 = 10.0;
/// Vertical distance between chips in one column; a second column sits half a step down so wires pass between.
pub(super) const STEP_SINGLE: f32 = 30.0;
pub(super) const STEP_DOUBLE: f32 = 32.0;
const LANE_GAP_MIN: f32 = 6.0;
const LANE_GAP_MAX: f32 = 16.0;
const EDGE_PAD: f32 = 14.0;
/// How far a card may sit below the top of its lane, so tall lanes keep it in view.
const MAX_CARD_DROP: f32 = 36.0;
pub(super) const SCROLLBAR_ROOM: f32 = 12.0;

/// A thing on the graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Node {
    Core,
    Module(usize),
    Unit(usize),
    /// Quiet units folded into one node: the module, and the state they share.
    Folded(usize, UnitState),
}

/// A cubic from `from` to the knee, then a straight run to `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Wire {
    pub(super) from: Pt,
    pub(super) knee: f32,
    pub(super) to: Pt,
}

impl Wire {
    /// The two control points of the curve, and where it ends.
    pub(super) fn curve(&self) -> [Pt; 3] {
        let dx = (self.knee - self.from.x) * 0.55;
        [
            Pt { x: self.from.x + dx, y: self.from.y },
            Pt { x: self.knee - dx, y: self.to.y },
            Pt { x: self.knee, y: self.to.y },
        ]
    }

    pub(super) fn curve_len(&self) -> f32 {
        (self.knee - self.from.x).hypot(self.to.y - self.from.y)
    }

    pub(super) fn length(&self) -> f32 {
        self.curve_len() + (self.to.x - self.knee)
    }

    pub(super) fn at(&self, t: f32) -> Pt {
        let [c1, c2, end] = self.curve();
        let share = self.curve_len() / self.length().max(f32::EPSILON);
        if t < share {
            let s = t / share;
            let u = 1.0 - s;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * s, 3.0 * u * s * s, s * s * s);
            Pt {
                x: a * self.from.x + b * c1.x + c * c2.x + d * end.x,
                y: a * self.from.y + b * c1.y + c * c2.y + d * end.y,
            }
        } else {
            let s = (t - share) / (1.0 - share).max(f32::EPSILON);
            Pt { x: end.x + (self.to.x - end.x) * s, y: end.y }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ModuleBox {
    pub(super) index: usize,
    pub(super) rect: Rect,
    pub(super) state: UnitState,
    pub(super) running: bool,
    pub(super) verified: usize,
    pub(super) total: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ChipBox {
    pub(super) node: Node,
    pub(super) module: usize,
    pub(super) rect: Rect,
    pub(super) state: UnitState,
    /// Units this chip stands for: one, or the number folded.
    pub(super) count: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Graph {
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) core_x: f32,
    pub(super) core_r: f32,
    /// Where the fan of wires ends and straight runs into the second column begin.
    pub(super) knee: f32,
    pub(super) live: bool,
    pub(super) modules: Vec<ModuleBox>,
    pub(super) chips: Vec<ChipBox>,
}

/// Column positions for a given panel width.
struct Columns {
    core_x: f32,
    core_r: f32,
    card_x: f32,
    card_w: f32,
    chip_x: [f32; 2],
    chip_w: f32,
    count: usize,
}

fn columns(width: f32, min_card_w: f32) -> Columns {
    let pad = (width * 0.03).clamp(8.0, 20.0);
    let core_r = if width < 420.0 { 15.0 } else { 26.0 };
    let reach = (width * 0.085).clamp(14.0, 96.0);
    let card_w = (width * 0.26).clamp(92.0, 220.0).max(min_card_w);
    let fan = (width * 0.08).clamp(16.0, 96.0);
    let core_x = pad + core_r;
    let card_x = pad + core_r * 2.0 + reach;
    let chips_at = card_x + card_w + fan;
    let room = (width - chips_at - SCROLLBAR_ROOM - pad).max(64.0);
    let count = if room >= CHIP_MIN_W * 2.0 + CHIP_GAP { 2 } else { 1 };
    let chip_w = ((room - CHIP_GAP * (count - 1) as f32) / count as f32).min(CHIP_MAX_W);
    let used = chip_w * count as f32 + CHIP_GAP * (count - 1) as f32;
    let spare = (room - used).max(0.0);
    let card_x = card_x + spare * 0.4;
    let chips_at = chips_at + spare;
    Columns {
        core_x,
        core_r,
        card_x,
        card_w,
        chip_x: [chips_at, chips_at + chip_w + CHIP_GAP],
        chip_w,
        count,
    }
}

/// The aggregate state of a module. Work in progress outranks a failure beside it; the failed chip still shows.
pub(super) fn module_state(run: &Run, module: &Module) -> UnitState {
    let has = |state| module.units.iter().any(|&u| run.units[u].state == state);
    if has(UnitState::Running) {
        UnitState::Running
    } else if has(UnitState::Failed) {
        UnitState::Failed
    } else if has(UnitState::Built) {
        UnitState::Built
    } else if has(UnitState::Pending) || module.units.is_empty() {
        UnitState::Pending
    } else {
        UnitState::Verified
    }
}

/// The chips of one module: its units in order, with quiet ones folded when the module is large.
fn lane_items(run: &Run, index: usize, selection: &Selection) -> Vec<(Node, UnitState, usize)> {
    let module = &run.modules[index];
    let keep_all = module.units.len() <= FOLD_ABOVE || *selection == Selection::Module(index);
    let folded_count = |state: UnitState| {
        let n = module
            .units
            .iter()
            .filter(|&&u| run.units[u].state == state && *selection != Selection::Unit(u))
            .count();
        if keep_all || n < 2 { 0 } else { n }
    };
    let (verified, pending) = (folded_count(UnitState::Verified), folded_count(UnitState::Pending));
    let mut items: Vec<(Node, UnitState, usize)> = module
        .units
        .iter()
        .filter(|&&u| {
            let state = run.units[u].state;
            let folded = (state == UnitState::Verified && verified > 0) || (state == UnitState::Pending && pending > 0);
            !folded || *selection == Selection::Unit(u)
        })
        .map(|&u| (Node::Unit(u), run.units[u].state, 1))
        .collect();
    if verified > 0 {
        items.push((Node::Folded(index, UnitState::Verified), UnitState::Verified, verified));
    }
    if pending > 0 {
        items.push((Node::Folded(index, UnitState::Pending), UnitState::Pending, pending));
    }
    items
}

/// Lays the run out inside a panel of the given size. Pure: the same inputs give the same graph.
pub(super) fn layout(run: &Run, width: f32, view_h: f32, selection: &Selection) -> Graph {
    layout_with_min_card(run, width, view_h, selection, 0.0)
}

/// Choose the same layout for painting and fitting a panel.
pub(super) fn panel_layout(run: &Run, width: f32, view_h: f32, selection: &Selection) -> Graph {
    let graph = layout(run, width, view_h, selection);
    if width < 720.0 && graph.content().is_some_and(|c| c.h > (view_h - CONTROLS_BAND).max(0.0)) {
        layout_with_min_card(run, 720.0, view_h, selection, 240.0)
    } else {
        graph
    }
}

fn layout_with_min_card(run: &Run, width: f32, view_h: f32, selection: &Selection, min_card_w: f32) -> Graph {
    let cols = columns(width, min_card_w);
    let slot = |i: usize| -> (usize, f32) {
        match cols.count {
            1 => (0, i as f32 * STEP_SINGLE),
            _ => (i % 2, (i / 2) as f32 * STEP_DOUBLE + (i % 2) as f32 * STEP_DOUBLE / 2.0),
        }
    };
    let lanes: Vec<_> = (0..run.modules.len())
        .map(|index| {
            let items = lane_items(run, index, selection);
            let items_h = (0..items.len()).map(|i| slot(i).1 + CHIP_H).fold(0.0, f32::max);
            (items, items_h, items_h.max(CARD_H))
        })
        .collect();
    let total: f32 = lanes.iter().map(|(_, _, h)| h).sum();
    let gaps = lanes.len().saturating_sub(1) as f32;
    let gap = if gaps > 0.0 {
        ((view_h - EDGE_PAD * 2.0 - total) / gaps).clamp(LANE_GAP_MIN, LANE_GAP_MAX)
    } else {
        0.0
    };
    let content = total + gap * gaps + EDGE_PAD * 2.0;
    let mut y = EDGE_PAD + ((view_h - content) / 2.0).max(0.0);
    let mut modules = Vec::with_capacity(lanes.len());
    let mut chips = Vec::new();
    for (index, (items, items_h, lane_h)) in lanes.into_iter().enumerate() {
        let module = &run.modules[index];
        modules.push(ModuleBox {
            index,
            rect: Rect { x: cols.card_x, y: y + ((lane_h - CARD_H) / 2.0).min(MAX_CARD_DROP), w: cols.card_w, h: CARD_H },
            state: module_state(run, module),
            running: module.units.iter().any(|&u| run.units[u].state == UnitState::Running),
            verified: run.module_done(module),
            total: module.units.len(),
        });
        let items_y = y + (lane_h - items_h) / 2.0;
        for (i, (node, state, count)) in items.into_iter().enumerate() {
            let (column, dy) = slot(i);
            chips.push(ChipBox {
                node,
                module: index,
                rect: Rect { x: cols.chip_x[column], y: items_y + dy, w: cols.chip_w, h: CHIP_H },
                state,
                count,
            });
        }
        y += lane_h + gap;
    }
    Graph {
        width,
        height: content.max(view_h),
        core_x: cols.core_x,
        core_r: cols.core_r,
        knee: cols.chip_x[0] - 8.0,
        live: run.is_live(),
        modules,
        chips,
    }
}

impl Graph {
    /// Where the core is drawn. It follows the view sideways but stays at the middle of the panel
    /// while the rest pans up and down, so it is never lost.
    pub(super) fn core(&self, view_h: f32, view: &View) -> Pt {
        Pt { x: self.core_x * view.zoom + view.pan.x, y: view_h / 2.0 }
    }

    /// The core's radius on screen: it scales with the view, within limits that keep the hourglass legible.
    pub(super) fn core_radius(&self, view: &View) -> f32 {
        self.core_r * view.zoom.clamp(0.6, 1.6)
    }

    /// A core wire, in panel pixels.
    pub(super) fn core_wire(&self, m: &ModuleBox, view_h: f32, view: &View) -> Wire {
        let from = self.core(view_h, view);
        let card = view.rect(m.rect);
        Wire {
            from: Pt { x: from.x + self.core_radius(view), y: from.y },
            knee: card.x,
            to: Pt { x: card.x, y: card.cy() },
        }
    }

    /// A wire from a module to one of its chips, in panel pixels.
    pub(super) fn chip_wire(&self, chip: &ChipBox, view: &View) -> Wire {
        let card = self.modules[chip.module].rect;
        let knee = if chip.rect.x > self.knee + 8.5 { self.knee } else { chip.rect.x };
        let from = view.to_screen(Pt { x: card.right(), y: card.cy() });
        let to = view.to_screen(Pt { x: chip.rect.x, y: chip.rect.cy() });
        Wire { from, knee: knee * view.zoom + view.pan.x, to }
    }

    /// What is under a point in panel pixels, seen through `view`.
    pub(super) fn hit(&self, p: Pt, view_h: f32, view: &View) -> Option<Node> {
        let core = self.core(view_h, view);
        if (p.x - core.x).hypot(p.y - core.y) <= self.core_radius(view) + 4.0 {
            return Some(Node::Core);
        }
        let at = view.to_graph(p);
        self.chips
            .iter()
            .find(|c| c.rect.contains(at))
            .map(|c| c.node)
            .or_else(|| self.modules.iter().find(|m| m.rect.contains(at)).map(|m| Node::Module(m.index)))
    }

    /// Everything that pans, in graph units: the cards, the chips and the core's column.
    pub(super) fn content(&self) -> Option<Rect> {
        let mut rects = self.modules.iter().map(|m| m.rect).chain(self.chips.iter().map(|c| c.rect));
        let first = rects.next()?;
        let all = rects.fold(first, |acc, r| acc.union(&r));
        let left = self.core_x - self.core_r;
        Some(Rect { x: left.min(all.x), y: all.y, w: all.right() - left.min(all.x), h: all.h })
    }

    /// The chips of one module, in the order they are laid out.
    fn chips_of(&self, module: usize) -> impl Iterator<Item = &ChipBox> {
        self.chips.iter().filter(move |c| c.module == module)
    }

    /// Where an arrow key moves the keyboard cursor: right from a module to its first unit, left
    /// back to the module and then the core, up and down between siblings. A move with nowhere
    /// to go stays put. With no cursor, or one on something no longer drawn, it starts at the
    /// first module.
    pub(super) fn step(&self, from: Option<Node>, step: Step) -> Option<Node> {
        let first = || self.modules.first().map(|m| Node::Module(m.index)).or(Some(Node::Core));
        let Some(from) = from.filter(|&n| n == Node::Core || self.rect_of(n).is_some()) else {
            return first();
        };
        let to = match (from, step) {
            (Node::Core, Step::Right | Step::Down) => first(),
            (Node::Core, _) => None,
            (Node::Module(_), Step::Left) => Some(Node::Core),
            (Node::Module(m), Step::Right) => self.chips_of(m).next().map(|c| c.node),
            (Node::Module(m), Step::Up) => m.checked_sub(1).map(Node::Module),
            (Node::Module(m), Step::Down) => (m + 1 < self.modules.len()).then_some(Node::Module(m + 1)),
            (chip, step) => {
                let module = self.module_of(chip)?;
                let siblings: Vec<Node> = self.chips_of(module).map(|c| c.node).collect();
                let at = siblings.iter().position(|&n| n == chip)?;
                match step {
                    Step::Left => Some(Node::Module(module)),
                    Step::Right => None,
                    Step::Up => at.checked_sub(1).map(|i| siblings[i]),
                    Step::Down => siblings.get(at + 1).copied(),
                }
            }
        };
        to.or(Some(from))
    }

    pub(super) fn rect_of(&self, node: Node) -> Option<Rect> {
        match node {
            Node::Module(m) => self.modules.get(m).map(|b| b.rect),
            Node::Core => None,
            _ => self.chips.iter().find(|c| c.node == node).map(|c| c.rect),
        }
    }

    pub(super) fn module_of(&self, node: Node) -> Option<usize> {
        match node {
            Node::Core => None,
            Node::Module(m) | Node::Folded(m, _) => Some(m),
            _ => self.chips.iter().find(|c| c.node == node).map(|c| c.module),
        }
    }
}

/// An arrow key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Up,
    Down,
    Left,
    Right,
}

/// What a node selects when it is clicked or opened with Enter. A fold opens its module.
pub(super) fn selection_of(node: Option<Node>) -> Selection {
    match node {
        Some(Node::Module(m)) | Some(Node::Folded(m, _)) => Selection::Module(m),
        Some(Node::Unit(u)) => Selection::Unit(u),
        Some(Node::Core) | None => Selection::None,
    }
}

/// Fit the laid-out content above the controls, without enlarging small runs.
pub(super) fn initial_view(graph: &Graph, width: f32, view_h: f32) -> View {
    let Some(content) = graph.content() else { return View::default() };
    let height = (view_h - CONTROLS_BAND).max(f32::MIN_POSITIVE);
    let mut zoom = (width / content.w.max(f32::MIN_POSITIVE)).min(height / content.h.max(f32::MIN_POSITIVE)).min(1.0);
    // The core stays legible below 60% instead of shrinking with the cards.
    // Account for its actual radius when horizontal space is the limiting axis.
    let radius = graph.core_r * zoom.clamp(0.6, 1.6);
    let left = (content.x * zoom).min(graph.core_x * zoom - radius);
    if content.right() * zoom - left > width && zoom < 0.6 {
        zoom = zoom.min(((width - graph.core_r * 0.6) / (content.right() - graph.core_x)).max(f32::MIN_POSITIVE));
    }
    if zoom == 1.0 && content.x >= 0.0 && content.right() <= width && content.y >= 0.0 && content.bottom() <= height {
        return View::default();
    }
    let left = (content.x * zoom).min(graph.core_x * zoom - graph.core_r * zoom.clamp(0.6, 1.6));
    View { zoom, pan: Pt {
        x: (width - (content.right() * zoom - left)) / 2.0 - left,
        y: (height - content.h * zoom) / 2.0 - content.y * zoom,
    } }
}

pub(super) fn selected_node(selection: &Selection) -> Option<Node> {
    match selection {
        Selection::None => None,
        Selection::Module(m) => Some(Node::Module(*m)),
        Selection::Unit(u) => Some(Node::Unit(*u)),
    }
}
