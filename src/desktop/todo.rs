use super::run_view::run_icon;
use crate::desktop::components::{Button, ButtonVariant};
use gpui_kit::component::{list::ListItem, v_virtual_list};

use super::i18n::{tr, Table};
use super::model::{panel_state, AppState, GoalItem, MenuAction, MenuTarget, Module, Phase, Run, RunStatus, Selection, Unit, UnitState};
use super::model::facade::{keys, settings, work};
use super::motion::{self, ease_out, Curve, Driver, Pace, Spin, Tween};
use super::theme::{self, Step, TypeSize, Tokened as _, Tokens};
use gpui_kit::component::menu::ContextMenuExt as _;
use mod_logic::{glow_target, menu_anchor, menu_target, view_of, GlowKey, TodoView};

mod mod_logic;

gpui_kit::actions!(chronos_checklist, [OpenChecklistMenu]);
/// The checklist binds its own context-menu keys, so it names no other view's action.
const CHECKLIST_CONTEXT: &str = "ChecklistList";

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    h_flex, v_flex, ElementExt as _, IconName, Selectable as _, Sizable as _,
    VirtualListScrollHandle,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

const T: Table = &[
    ("Loading checklist…", "正在載入清單…"),
    ("Checklist unavailable", "清單無法載入"),
    ("Checklist may be out of date", "清單可能不是最新資料"),
    ("All", "全部"),
    ("Active", "進行中"),
    ("Needs review", "待審查"),
    ("Partly verified", "部分驗收"),
    ("Modules not known yet", "尚未對應模組"),
    ("No units yet", "尚無單元"),
    ("units", "單元"),
    ("Goals", "目標"),
    ("verified", "已驗收"),
    ("Not linked to a goal", "未對應目標"),
    ("1 attempt", "嘗試 1 次"),
    ("{n} attempts", "嘗試 {n} 次"),
    ("Astra is planning…", "Astra 正在規劃…"),
    ("The critic is reviewing the plan…", "第二審正在檢查計畫…"),
    ("The architect is splitting the plan into modules…", "正在把計畫切成模組…"),
    ("Getting the work ready…", "正在準備工作…"),
    ("Planning stopped before a plan was made.", "規劃中斷，尚未產生計畫。"),
    ("Splitting the plan into modules stopped.", "切分模組時中斷。"),
    ("This wish needs you before it can go on.", "這個願望需要你處理後才能繼續。"),
    ("This wish ended before the plan was split into modules.", "這個願望在切分模組前就結束了。"),
    ("Waiting on a background batch.", "正在等待背景批次。"),
    ("Waiting for the usage limit to reset.", "正在等待用量額度恢復。"),
    ("This wish stopped before it finished.", "這個願望在完成前就停止了。"),
    ("This wish needs you before it can plan.", "這個願望需要你處理後才能規劃。"),
    ("This wish ended without a plan.", "這個願望結束時沒有產生計畫。"),
    ("Make a wish and its goals will be listed here.", "許願後，目標會列在這裡。"),
    ("No units are running.", "目前沒有進行中的單元。"),
    ("No units need review.", "沒有待審查的單元。"),
    ("No units have failed.", "沒有失敗的單元。"),
    ("There is nothing in this plan yet.", "這份計畫還沒有內容。"),
    ("Show all", "顯示全部"),
    ("Back to active work", "回到進行中的項目"),
];

const MAX_TITLE_LINES: usize = 2;
const RIGHT_PAD: f32 = 12.0;
const FRACTION_W: f32 = 44.0;
const META_LINE: f32 = 15.0;
const SECTION_H: f32 = 30.0;
const FALLBACK_WIDTH: f32 = 320.0;

/// Where a row's parts sit, and how its title is set.
struct Tier {
    chevron: f32,
    icon: f32,
    size: f32,
    text: f32,
    line: f32,
    pad: f32,
}

const GOAL: Tier = Tier { chevron: 4.0, icon: 20.0, size: 16.0, text: 42.0, line: 18.0, pad: 8.0 };
const MODULE: Tier = Tier { chevron: 18.0, icon: 35.0, size: 14.0, text: 55.0, line: 17.0, pad: 6.0 };
const UNIT: Tier = Tier { chevron: 0.0, icon: 42.0, size: 13.0, text: 61.0, line: 16.0, pad: 5.0 };

/// How far an item has come. Goals and modules derive it from their units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Progress {
    Unknown,
    Pending,
    Partial,
    Running,
    Review,
    Failed,
    Done,
}

impl Progress {
    fn of_unit(state: UnitState) -> Self {
        match state {
            UnitState::Pending => Self::Pending,
            UnitState::Running => Self::Running,
            UnitState::Built => Self::Review,
            UnitState::Verified => Self::Done,
            UnitState::Failed => Self::Failed,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Modules not known yet",
            Self::Pending => UnitState::Pending.label(),
            Self::Partial => "Partly verified",
            Self::Running => UnitState::Running.label(),
            Self::Review => UnitState::Built.label(),
            Self::Failed => UnitState::Failed.label(),
            Self::Done => UnitState::Verified.label(),
        }
    }
}

/// Unit counts by state. A unit that cannot be found counts as unknown, so it can never read as done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    verified: usize,
    review: usize,
    running: usize,
    failed: usize,
    pending: usize,
    unknown: usize,
}

impl Tally {
    fn add(&mut self, state: Option<UnitState>) {
        match state {
            Some(UnitState::Verified) => self.verified += 1,
            Some(UnitState::Built) => self.review += 1,
            Some(UnitState::Running) => self.running += 1,
            Some(UnitState::Failed) => self.failed += 1,
            Some(UnitState::Pending) => self.pending += 1,
            None => self.unknown += 1,
        }
    }

    fn of(run: &Run, units: &[usize]) -> Self {
        let mut tally = Self::default();
        for &unit in units {
            tally.add(run.units.get(unit).map(|u| u.state));
        }
        tally
    }

    fn of_run(run: &Run) -> Self {
        let mut tally = Self::default();
        for unit in &run.units {
            tally.add(Some(unit.state));
        }
        tally
    }

    fn merge(&mut self, other: Self) {
        self.verified += other.verified;
        self.review += other.review;
        self.running += other.running;
        self.failed += other.failed;
        self.pending += other.pending;
        self.unknown += other.unknown;
    }

    fn total(self) -> usize {
        self.verified + self.review + self.running + self.failed + self.pending + self.unknown
    }

    fn progress(self) -> Progress {
        if self.failed > 0 {
            Progress::Failed
        } else if self.running > 0 {
            Progress::Running
        } else if self.review > 0 {
            Progress::Review
        } else if self.total() > 0 && self.verified == self.total() {
            Progress::Done
        } else if self.verified > 0 {
            Progress::Partial
        } else {
            Progress::Pending
        }
    }

    fn needs_attention(self) -> bool {
        self.running + self.failed + self.review > 0
    }
}

fn module_tallies(run: &Run) -> Vec<Tally> {
    run.modules.iter().map(|m| Tally::of(run, &m.units)).collect()
}

/// A goal's counts and state. With no module it can name, its state is neutral.
fn goal_summary(goal: &GoalItem, tallies: &[Tally]) -> (Tally, Progress) {
    let mut tally = Tally::default();
    let mut known = 0;
    for (i, &module) in goal.modules.iter().enumerate() {
        if goal.modules[..i].contains(&module) {
            continue;
        }
        match tallies.get(module) {
            Some(counts) => {
                known += 1;
                tally.merge(*counts);
            }
            None => tally.unknown += 1,
        }
    }
    (tally, if known == 0 { Progress::Unknown } else { tally.progress() })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Active,
    Review,
    Failed,
}

impl Filter {
    const ALL: [Self; 4] = [Self::All, Self::Active, Self::Review, Self::Failed];

    fn matches(self, state: UnitState) -> bool {
        match self {
            Self::All => true,
            Self::Active => state == UnitState::Running,
            Self::Review => state == UnitState::Built,
            Self::Failed => state == UnitState::Failed,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Active => "Active",
            Self::Review => "Needs review",
            Self::Failed => "Failed",
        }
    }

    fn count(self, tally: Tally) -> usize {
        match self {
            Self::All => tally.total(),
            Self::Active => tally.running,
            Self::Review => tally.review,
            Self::Failed => tally.failed,
        }
    }

    fn empty_text(self) -> &'static str {
        match self {
            Self::All => "There is nothing in this plan yet.",
            Self::Active => "No units are running.",
            Self::Review => "No units need review.",
            Self::Failed => "No units have failed.",
        }
    }
}

/// Which goals and modules the user opened or closed. Everything else follows its default.
#[derive(Debug, Default)]
struct Expansion {
    goals: HashMap<usize, bool>,
    modules: HashMap<usize, bool>,
}

impl Expansion {
    fn set(&mut self, key: RowKey, open: bool) {
        match key {
            RowKey::Goal(goal) => {
                self.goals.insert(goal, open);
            }
            RowKey::Module { module, .. } => {
                self.modules.insert(module, open);
            }
            RowKey::Section | RowKey::Unit { .. } => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RowKey {
    Goal(usize),
    Section,
    Module { goal: Option<usize>, module: usize },
    Unit { goal: Option<usize>, module: Option<usize>, unit: usize },
}

impl RowKey {
    fn parent(self) -> Option<Self> {
        match self {
            Self::Module { goal: Some(goal), .. } => Some(Self::Goal(goal)),
            Self::Unit { goal, module: Some(module), .. } => Some(Self::Module { goal, module }),
            _ => None,
        }
    }

    fn id(self) -> ElementId {
        let code = match self {
            Self::Goal(goal) => goal as u64,
            Self::Section => 0,
            Self::Module { goal, module } => (slot(goal) << 24) | module as u64,
            Self::Unit { goal, module, unit } => (slot(goal) << 48) | (slot(module) << 24) | unit as u64,
        };
        ElementId::NamedInteger(
            match self {
                Self::Goal(_) => "todo-goal",
                Self::Section => "todo-section",
                Self::Module { .. } => "todo-module",
                Self::Unit { .. } => "todo-unit",
            }
            .into(),
            code,
        )
    }

    fn tier(self) -> &'static Tier {
        match self {
            Self::Goal(_) | Self::Section => &GOAL,
            Self::Module { .. } => &MODULE,
            Self::Unit { .. } => &UNIT,
        }
    }

    fn title_width(self, list_width: f32) -> f32 {
        let trailing = if matches!(self, Self::Module { .. }) { FRACTION_W } else { 0.0 };
        (list_width - self.tier().text - RIGHT_PAD - trailing).max(40.0)
    }
}

fn slot(index: Option<usize>) -> u64 {
    index.map_or(0, |i| i as u64 + 1)
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    key: RowKey,
    /// For a goal, its number and title, the number taking the first `badge_len` bytes.
    title: SharedString,
    badge_len: usize,
    original: Option<SharedString>,
    progress: Progress,
    tally: Tally,
    attempts: u32,
    /// `None` when there is nothing under this row to open.
    open: Option<bool>,
    selected: bool,
    lines: usize,
    clipped: bool,
}

impl Row {
    fn new(key: RowKey, title: SharedString, progress: Progress, tally: Tally) -> Self {
        Self {
            key,
            title,
            badge_len: 0,
            original: None,
            progress,
            tally,
            attempts: 0,
            open: None,
            selected: false,
            lines: 1,
            clipped: false,
        }
    }

    fn height(&self) -> f32 {
        let lines = self.lines.clamp(1, MAX_TITLE_LINES) as f32;
        let tier = self.key.tier();
        match self.key {
            RowKey::Goal(_) => tier.pad * 2.0 + tier.line * lines + META_LINE,
            RowKey::Section => SECTION_H,
            RowKey::Module { .. } => tier.pad * 2.0 + tier.line * lines,
            RowKey::Unit { .. } => tier.pad * 2.0 + tier.line * lines + META_LINE,
        }
    }
}

/// Flattens the plan into the rows to draw. Every module and unit appears somewhere, and a filter
/// never hides the item that is selected.
fn build_rows(run: &Run, expansion: &Expansion, filter: Filter, selection: &Selection) -> Vec<Row> {
    let tallies = module_tallies(run);
    let filtering = filter != Filter::All;
    let unit_shown = |unit: usize| {
        *selection == Selection::Unit(unit) || run.units.get(unit).is_some_and(|u| filter.matches(u.state))
    };
    let module_shown = |module: usize| {
        !filtering || *selection == Selection::Module(module) || run.modules[module].units.iter().any(|&u| unit_shown(u))
    };
    let push_unit = |rows: &mut Vec<Row>, goal: Option<usize>, module: Option<usize>, unit: usize| {
        let item = &run.units[unit];
        let mut row = Row::new(
            RowKey::Unit { goal, module, unit },
            item.title.clone(),
            Progress::of_unit(item.state),
            Tally::default(),
        );
        row.attempts = item.attempts;
        row.selected = *selection == Selection::Unit(unit);
        rows.push(row);
    };
    let push_module = |rows: &mut Vec<Row>, goal: Option<usize>, module: usize| {
        let item = &run.modules[module];
        let tally = tallies[module];
        let open = filtering
            || expansion.modules.get(&module).copied().unwrap_or_else(|| tally.needs_attention());
        let title = if item.purpose.is_empty() { item.id.clone() } else { item.purpose.clone() };
        let mut row = Row::new(RowKey::Module { goal, module }, title, tally.progress(), tally);
        row.open = (!filtering && !item.units.is_empty()).then_some(open);
        row.selected = *selection == Selection::Module(module);
        rows.push(row);
        if open {
            for &unit in item.units.iter().filter(|&&u| u < run.units.len() && unit_shown(u)) {
                push_unit(rows, goal, Some(module), unit);
            }
        }
    };

    let mut rows = Vec::with_capacity(run.goals.len() + run.modules.len() + run.units.len());
    let mut linked = vec![false; run.modules.len()];
    for (g, goal) in run.goals.iter().enumerate() {
        let mut modules: Vec<usize> = Vec::with_capacity(goal.modules.len());
        for &module in &goal.modules {
            if module < run.modules.len() && !modules.contains(&module) {
                linked[module] = true;
                modules.push(module);
            }
        }
        let shown: Vec<usize> = modules.iter().copied().filter(|&m| module_shown(m)).collect();
        if filtering && shown.is_empty() {
            continue;
        }
        let (tally, progress) = goal_summary(goal, &tallies);
        let open = filtering
            || expansion.goals.get(&g).copied().unwrap_or(progress != Progress::Done);
        let mut row = Row::new(RowKey::Goal(g), format!("{} {}", goal.id, goal.title).into(), progress, tally);
        row.badge_len = goal.id.len();
        row.open = (!filtering && !shown.is_empty()).then_some(open);
        rows.push(row);
        if open {
            for module in shown {
                push_module(&mut rows, Some(g), module);
            }
        }
    }

    let mut listed = vec![false; run.units.len()];
    for module in &run.modules {
        for &unit in &module.units {
            if let Some(seen) = listed.get_mut(unit) {
                *seen = true;
            }
        }
    }
    let loose: Vec<usize> = (0..run.modules.len()).filter(|&m| !linked[m] && module_shown(m)).collect();
    let orphans: Vec<usize> = (0..run.units.len()).filter(|&u| !listed[u] && unit_shown(u)).collect();
    if !run.goals.is_empty() && !(loose.is_empty() && orphans.is_empty()) {
        rows.push(Row::new(RowKey::Section, SharedString::default(), Progress::Unknown, Tally::default()));
    }
    for module in loose {
        push_module(&mut rows, None, module);
    }
    for unit in orphans {
        push_unit(&mut rows, None, None, unit);
    }
    rows
}

/// A goal has no selection of its own, so choosing it selects the module where it most needs a look.
fn goal_lead(run: &Run, goal: usize) -> Option<usize> {
    let rank = |progress| match progress {
        Progress::Failed => 0,
        Progress::Running => 1,
        Progress::Review => 2,
        Progress::Partial => 3,
        Progress::Pending | Progress::Unknown => 4,
        Progress::Done => 5,
    };
    run.goals
        .get(goal)?
        .modules
        .iter()
        .copied()
        .filter(|&m| m < run.modules.len())
        .min_by_key(|&m| rank(Tally::of(run, &run.modules[m].units).progress()))
}

fn selection_of(run: &Run, key: RowKey) -> Selection {
    match key {
        RowKey::Goal(goal) => goal_lead(run, goal).map_or(Selection::None, Selection::Module),
        RowKey::Section => Selection::None,
        RowKey::Module { module, .. } => Selection::Module(module),
        RowKey::Unit { unit, .. } => Selection::Unit(unit),
    }
}

/// Opens whatever hides `selection`, so a selection made elsewhere can be shown here.
fn expand_for(run: &Run, expansion: &mut Expansion, selection: &Selection) {
    let module = match *selection {
        Selection::None => return,
        Selection::Module(module) => module,
        Selection::Unit(unit) => {
            let declared = run.units.get(unit).map(|u| u.module);
            let found = declared
                .filter(|&m| run.modules.get(m).is_some_and(|x| x.units.contains(&unit)))
                .or_else(|| run.modules.iter().position(|x| x.units.contains(&unit)));
            let Some(module) = found else { return };
            expansion.modules.insert(module, true);
            module
        }
    };
    if let Some(goal) = run.goals.iter().position(|g| g.modules.contains(&module)) {
        expansion.goals.insert(goal, true);
    }
}

/// The row the list keeps in view: running work, then failures, then what waits for review.
fn follow_target(rows: &[Row]) -> Option<usize> {
    let rank = |row: &Row| match row.progress {
        Progress::Running => Some(0),
        Progress::Failed => Some(1),
        Progress::Review => Some(2),
        _ => None,
    };
    let depth = |row: &Row| match row.key {
        RowKey::Unit { .. } => 0,
        RowKey::Module { .. } => 1,
        _ => 2,
    };
    rows.iter()
        .enumerate()
        .filter_map(|(i, row)| rank(row).map(|r| ((r, depth(row), i), i)))
        .min_by_key(|(order, _)| *order)
        .map(|(_, i)| i)
}

fn row_top(rows: &[Row], index: usize) -> f32 {
    rows[..index].iter().map(Row::height).sum()
}

fn content_height(rows: &[Row]) -> f32 {
    rows.iter().map(Row::height).sum()
}

fn is_visible(top: f32, height: f32, scroll: f32, viewport: f32) -> bool {
    top >= scroll - 0.5 && top + height <= scroll + viewport + 0.5
}

fn centered_scroll(top: f32, height: f32, viewport: f32, content: f32) -> f32 {
    (top + height / 2.0 - viewport / 2.0).clamp(0.0, (content - viewport).max(0.0))
}

fn nearest_scroll(top: f32, height: f32, scroll: f32, viewport: f32) -> f32 {
    if top < scroll {
        top
    } else if top + height > scroll + viewport {
        top + height - viewport
    } else {
        scroll
    }
}

/// Where to scroll so that what was on top of the list stays there after the rows change.
fn anchored_scroll(old: &[Row], new: &[Row], scroll: f32) -> f32 {
    let mut top = 0.0;
    let mut first = None;
    for (i, row) in old.iter().enumerate() {
        if top + row.height() > scroll {
            first = Some((i, scroll - top));
            break;
        }
        top += row.height();
    }
    let Some((start, offset)) = first else { return scroll };
    for (distance, row) in old[start..].iter().enumerate() {
        if let Some(found) = new.iter().position(|n| n.key == row.key) {
            let inside = if distance == 0 { offset } else { 0.0 };
            return row_top(new, found) + inside;
        }
    }
    scroll
}

#[derive(Clone, Debug, PartialEq)]
struct PlanNote {
    text: &'static str,
    detail: Option<SharedString>,
    busy: bool,
    failed: bool,
}

/// What to say while there is no plan yet, from the stages and the run's status.
fn plan_note(run: &Run) -> PlanNote {
    let say = |text: &'static str| PlanNote { text, detail: None, busy: false, failed: false };
    let planned = !run.goals.is_empty();
    if let Some(stage) = run.stages.iter().find(|s| s.phase == Phase::Failed) {
        let text = if planned { "Splitting the plan into modules stopped." } else { "Planning stopped before a plan was made." };
        return PlanNote { detail: stage.note.clone(), failed: true, ..say(text) };
    }
    match run.status {
        RunStatus::Waiting => return say("Waiting on a background batch."),
        RunStatus::LimitWait => return say("Waiting for the usage limit to reset."),
        RunStatus::Interrupted => return say("This wish stopped before it finished."),
        RunStatus::Blocked => {
            return say(if planned { "This wish needs you before it can go on." } else { "This wish needs you before it can plan." })
        }
        RunStatus::Done => {
            return say(if planned { "This wish ended before the plan was split into modules." } else { "This wish ended without a plan." })
        }
        RunStatus::Active => {}
    }
    match run.stages.iter().find(|s| s.phase == Phase::Running) {
        Some(stage) => PlanNote {
            detail: stage.note.clone(),
            busy: true,
            ..say(match stage.name.as_ref() {
                "Astra" => "Astra is planning…",
                "Critic" => "The critic is reviewing the plan…",
                "Architect" => "The architect is splitting the plan into modules…",
                _ => "Getting the work ready…",
            })
        },
        None => say("Getting the work ready…"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rebuild {
    /// New data: stay put, and keep active work in view while following.
    Data,
    /// The list changed size: while following, start again from the top if the work still fits.
    Viewport,
    /// A different list: other rows, so the old position means nothing.
    Fresh,
    /// The user changed what is open: stay put and do not chase anything.
    Manual,
    /// The selection changed: bring it into view.
    Reveal,
}

fn progress_color(t: &Tokens, progress: Progress) -> Hsla {
    match progress {
        Progress::Unknown | Progress::Pending => t.idle,
        Progress::Partial => t.gold,
        Progress::Running => t.run,
        Progress::Review => t.review,
        Progress::Failed => t.fail,
        Progress::Done => t.ok,
    }
}

fn state_mark(progress: Progress, size: f32, live: bool, t: &Tokens) -> AnyElement {
    let color = progress_color(t, progress);
    let inner_size = (size - 2.0).max(8.0);
    let dot_size = size * 0.34;
    const CIRCLE_STROKE: f32 = 1.4;
    let icon = |name: IconName| run_icon(name, Step::Md, color, &t).into_any_element();
    let ring = |dashed: bool, dot: bool| {
        div()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(inner_size))
                    .rounded_full()
                    .border(px(CIRCLE_STROKE))
                    .border_color(color)
                    .when(dashed, |this| this.border_dashed())
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(dot, |this| this.child(div().size(px(dot_size)).rounded_full().bg(color))),
            )
            .into_any_element()
    };
    match progress {
        Progress::Running if live => Spin::new(IconName::LoaderCircle)
            .size(px(size))
            .color(color)
            .into_any_element(),
        Progress::Running => icon(IconName::LoaderCircle),
        Progress::Done => icon(IconName::CircleCheck),
        Progress::Failed => icon(IconName::CircleX),
        Progress::Review => icon(IconName::Eye),
        Progress::Pending => ring(false, false),
        Progress::Partial => ring(false, true),
        Progress::Unknown => ring(true, false),
    }
}

fn attempts_text(cx: &App, attempts: u32) -> String {
    if attempts == 1 {
        tr(cx, T, "1 attempt").to_owned()
    } else {
        tr(cx, T, "{n} attempts").replace("{n}", &attempts.to_string())
    }
}

fn fraction(tally: Tally) -> String {
    if tally.total() == 0 {
        "—".to_owned()
    } else {
        format!("{}/{}", tally.verified, tally.total())
    }
}

pub struct Todo {
    state: Entity<AppState>,
    focus: FocusHandle,
    scroll: VirtualListScrollHandle,
    filter: Filter,
    expansion: Expansion,
    rows: Rc<Vec<Row>>,
    sizes: Rc<Vec<Size<Pixels>>>,
    tally: Tally,
    goals_done: usize,
    goals_total: usize,
    live: bool,
    cursor: Option<RowKey>,
    /// Whether the list keeps active work in view; off once the user has moved away from it.
    follow: bool,
    rebuild: Option<Rebuild>,
    session: Option<SharedString>,
    selection: Selection,
    /// The list's width and height at the last prepaint.
    viewport: Rc<Cell<(f32, f32)>>,
    list_bounds: Rc<Cell<Bounds<Pixels>>>,
    row_bounds: Rc<RefCell<HashMap<RowKey, Bounds<Pixels>>>>,
    measured: (f32, f32),
    measured_density: Option<theme::Density>,
    /// The scroll position when the last frame was prepainted, to notice the user scrolling.
    painted_scroll: Rc<Cell<f32>>,
    forced_width: Option<f32>,
    /// The header's figures, gliding to each new count: verified, review, running, failed, total.
    figures: [Tween; 5],
    /// Rows that arrived while the list was on screen, and when; they ease in.
    arrivals: Vec<(RowKey, Instant)>,
    glows: motion::Glows<GlowKey>,
    glow_levels: HashMap<GlowKey, f32>,
}

/// How far a new row slides in from the left as it fades in.
const ROW_DRIFT: f32 = 10.0;

fn figures_of(tally: Tally) -> [f32; 5] {
    [tally.verified, tally.review, tally.running, tally.failed, tally.total()].map(|n| n as f32)
}

mod behavior;
fn meta_color(t: &Tokens, progress: Progress) -> Hsla {
    match progress {
        Progress::Unknown | Progress::Pending | Progress::Done => t.muted,
        other => progress_color(t, other),
    }
}

fn edit_run(state: &mut AppState, edit: impl FnOnce(&mut Run)) {
    if let Some(run) = state.current.and_then(|i| state.runs.get_mut(i)) {
        edit(run);
    }
}

fn plan_scene(run: &mut Run) {
    run.goals.clear();
    run.modules.clear();
    run.units.clear();
    for (i, stage) in run.stages.iter_mut().enumerate() {
        stage.phase = if i == 0 { Phase::Running } else { Phase::Waiting };
        stage.note = (i == 0).then(|| "14 min".into());
    }
}

fn goals_only_scene(run: &mut Run) {
    run.modules.clear();
    run.units.clear();
    for goal in &mut run.goals {
        goal.modules.clear();
    }
    for (i, stage) in run.stages.iter_mut().enumerate() {
        stage.phase = match i {
            0 | 1 => Phase::Done,
            2 => Phase::Running,
            _ => Phase::Waiting,
        };
    }
}

fn unlinked_scene(run: &mut Run) {
    run.goals[2].modules = vec![99];
    run.goals[1].modules.clear();
    run.goals.push(GoalItem {
        id: "G6".into(),
        title: "A goal whose modules were never named by the plan, with a long title that needs wrapping across lines to read".into(),
        modules: vec![],
    });
    run.goals[3].modules.retain(|&m| m != 11);
    run.units[1].title = "Retry every transient failure at the shared I/O layer with exponential backoff, keeping the attempt count visible to the caller and never retrying a change that already landed".into();
}

fn big_scene(run: &mut Run) {
    let states = [
        UnitState::Verified,
        UnitState::Verified,
        UnitState::Verified,
        UnitState::Built,
        UnitState::Pending,
        UnitState::Failed,
        UnitState::Pending,
        UnitState::Verified,
        UnitState::Running,
        UnitState::Pending,
    ];
    let template = run.units[0].clone();
    run.goals.clear();
    run.modules.clear();
    run.units.clear();
    for m in 0..64 {
        let mut units = vec![];
        for u in 0..10 {
            let state = if m < 40 { UnitState::Verified } else { states[(m + u) % states.len()] };
            units.push(run.units.len());
            let mut unit = template.clone();
            unit.id = format!("u{m}_{u}").into();
            unit.title = format!("Implement step {u} of module {m} with its tests").into();
            unit.module = m;
            unit.state = state;
            unit.attempts = (m + u) as u32 % 3;
            run.units.push(unit);
        }
        run.modules.push(Module {
            id: format!("m{m}").into(),
            purpose: format!("Module {m}: a part of the plan").into(),
            depends: vec![],
            units,
            contract: None,
        });
        if m % 8 == 0 {
            run.goals.push(GoalItem {
                id: format!("G{}", m / 8 + 1).into(),
                title: format!("Deliver the {}th slice of the plan", m / 8 + 1).into(),
                modules: vec![],
            });
        }
        let last = run.goals.len() - 1;
        run.goals[last].modules.push(m);
    }
}

fn measure(rows: &mut [Row], list_width: f32, density: theme::Density, window: &Window) {
    let system = window.text_system().clone();
    let base = window.text_style().font();
    let wrapper = |size: TypeSize, weight: FontWeight| {
        system.line_wrapper(Font { weight, ..base.clone() }, theme::font(density, size))
    };
    let mut goal = wrapper(TypeSize::Body, FontWeight::SEMIBOLD);
    let mut module = wrapper(TypeSize::Label, FontWeight::MEDIUM);
    let mut unit = wrapper(TypeSize::Caption, FontWeight::NORMAL);
    for row in rows.iter_mut() {
        let width = px(row.key.title_width(list_width));
        let fragments = [LineFragment::text(&row.title)];
        let adjust = IndentAdjustment::default();
        let lines = 1 + match row.key {
            RowKey::Goal(_) => goal.wrap_line(&fragments, width, adjust).count(),
            RowKey::Module { .. } => module.wrap_line(&fragments, width, adjust).count(),
            RowKey::Unit { .. } => unit.wrap_line(&fragments, width, adjust).count(),
            RowKey::Section => 0,
        };
        row.lines = lines.min(MAX_TITLE_LINES);
        row.clipped = lines > MAX_TITLE_LINES;
    }
}

#[cfg(test)]
mod accept;

#[cfg(test)]
mod tests;

#[cfg(test)]
fn production_source() -> String {
    [include_str!("todo.rs"), include_str!("todo/behavior.rs")].iter().map(|s| s.split_once("#[cfg(test)]").map_or(*s, |(prod, _)| prod)).collect::<Vec<_>>().join("\n")
}
