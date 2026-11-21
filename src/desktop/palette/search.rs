use super::*;
use super::shortcuts::Global;
use crate::desktop::model::facade::work::unread_count;

const SCORE_MATCH: i32 = 16;
const BONUS_START: i32 = 10;
const BONUS_BOUNDARY: i32 = 8;
const BONUS_CAMEL: i32 = 6;
const BONUS_CONSECUTIVE: i32 = 10;
const BONUS_WHOLE: i32 = 24;
const GAP_START: i32 = 3;
const GAP_EXTEND: i32 = 2;
const GAP_CAP: usize = 24;
const LEAD_CAP: usize = 30;
/// A match scoring less than this per query character is noise: letters strewn across the text.
const MIN_PER_CHAR: i32 = 7;
/// How many places the first query character may start a scattered match from.
const MAX_STARTS: usize = 24;

/// A query matched against one text: higher scores are better matches, and `positions` holds the
/// byte offset of every matched character, for highlighting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct Match {
    pub score: i32,
    pub positions: Vec<usize>,
}

fn fold(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

fn is_separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '_' | '-' | '/' | '\\' | '.' | ':' | ',' | '(' | ')' | '[' | ']' | '·' | '›' | '，' | '。' | '、' | '：' | '「' | '」')
}

/// How strongly a character at this place starts a word.
fn boundary(prev: Option<char>, cur: char) -> i32 {
    match prev {
        None => BONUS_START,
        Some(p) if is_separator(p) || !p.is_alphanumeric() => BONUS_BOUNDARY,
        Some(p) if p.is_lowercase() && cur.is_uppercase() => BONUS_CAMEL,
        // A change of script, as from Latin letters to Chinese, also starts a word.
        Some(p) if p.is_ascii() != cur.is_ascii() => BONUS_CAMEL,
        _ => 0,
    }
}

fn score_positions(chars: &[char], idx: &[usize]) -> i32 {
    let mut score = 0;
    for (k, &i) in idx.iter().enumerate() {
        let bonus = boundary(i.checked_sub(1).map(|p| chars[p]), chars[i]);
        score += SCORE_MATCH + if k == 0 { bonus * 2 } else { bonus };
        if k > 0 {
            let gap = i - idx[k - 1] - 1;
            score += if gap == 0 { BONUS_CONSECUTIVE } else { -GAP_START - gap.min(GAP_CAP) as i32 * GAP_EXTEND };
        }
    }
    score -= idx[0].min(LEAD_CAP) as i32 / 2;
    if idx.len() == chars.len() {
        score += BONUS_WHOLE;
    }
    score
}

/// Matches `query` against `text`, ignoring case: every query character must appear in order.
/// Contiguous runs, word starts and early matches score higher; scattered letters do not match.
pub(in crate::desktop) fn fuzzy(query: &str, text: &str) -> Option<Match> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).map(fold).collect();
    if q.is_empty() || text.is_empty() {
        return None;
    }
    // Rejects most texts before anything is allocated.
    let mut need = 0;
    for c in text.chars() {
        if need < q.len() && fold(c) == q[need] {
            need += 1;
        }
    }
    if need < q.len() {
        return None;
    }
    let indexed: Vec<(usize, char)> = text.char_indices().collect();
    let chars: Vec<char> = indexed.iter().map(|&(_, c)| c).collect();
    let lower: Vec<char> = chars.iter().map(|&c| fold(c)).collect();
    let (m, n) = (q.len(), lower.len());
    let mut best: Option<(i32, Vec<usize>)> = None;
    let mut consider = |idx: Vec<usize>| {
        let score = score_positions(&chars, &idx);
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, idx));
        }
    };
    let mut contiguous = false;
    if m <= n {
        for s in 0..=n - m {
            if lower[s..s + m] == q[..] {
                contiguous = true;
                consider((s..s + m).collect());
            }
        }
    }
    if !contiguous {
        let mut starts = 0;
        for s in 0..n {
            if lower[s] != q[0] {
                continue;
            }
            starts += 1;
            if starts > MAX_STARTS {
                break;
            }
            let mut k = 0;
            let mut end = None;
            for (i, &c) in lower.iter().enumerate().skip(s) {
                if c == q[k] {
                    k += 1;
                    if k == m {
                        end = Some(i);
                        break;
                    }
                }
            }
            // No full match from here means none from any later start either.
            let Some(end) = end else { break };
            // Walking back from the end finds the tightest window that still holds the query.
            let mut idx = Vec::with_capacity(m);
            let mut k = m;
            for i in (s..=end).rev() {
                if lower[i] == q[k - 1] {
                    idx.push(i);
                    k -= 1;
                    if k == 0 {
                        break;
                    }
                }
            }
            idx.reverse();
            consider(idx);
        }
    }
    let (score, idx) = best?;
    if score < m as i32 * MIN_PER_CHAR {
        return None;
    }
    Some(Match { score, positions: idx.into_iter().map(|i| indexed[i].0).collect() })
}

/// Byte ranges to highlight, from the byte offsets of matched characters.
pub(in crate::desktop) fn mark_ranges(text: &str, positions: &[usize]) -> Vec<Range<usize>> {
    let mut sorted = positions.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut ranges: Vec<Range<usize>> = vec![];
    for at in sorted {
        let Some(c) = text.get(at..).and_then(|rest| rest.chars().next()) else { continue };
        let range = at..at + c.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => ranges.push(range),
        }
    }
    ranges
}

/// `text` with its matched characters drawn stronger.
pub(in crate::desktop) fn marked(text: SharedString, positions: &[usize], strong: Hsla) -> StyledText {
    let style = HighlightStyle { color: Some(strong), font_weight: Some(FontWeight::BOLD), ..Default::default() };
    let ranges = mark_ranges(&text, positions);
    StyledText::new(text).with_highlights(ranges.into_iter().map(|range| (range, style)))
}

// ---------------------------------------------------------------------------------------------
// What the palette searches
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Command {
    // --- research workspace (phase 9) ---
    Research,
    // --- end research workspace (phase 9) ---
    NewWish,
    Open(Screen),
    ToggleTheme,
    ToggleLanguage,
    Stop,
    Resume,
    Shortcuts,
    Focus(FocusPanel),
    FullWindow,
    Mini,
    ToggleDensity,
    ToggleOnTop,
    Undo,
    // ux: begin commands
    Storage, Chat, QuickTask, Plaza, UsageForWish, CompareUsage, MarkAllRead, ExtremeOn, ExtremeOff,
    // ux: end
}

/// Where choosing a result goes. Runs, modules and units are named by id, so a refresh that
/// reorders them between the search and the choice still lands on the right one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Target {
    Command(Command),
    Run(SharedString),
    Goal(SharedString, SharedString),
    Module(SharedString, SharedString),
    Unit(SharedString, SharedString),
    Memory(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Kind {
    Command,
    Wish,
    Goal,
    Module,
    Unit,
    Memory,
}

impl Kind {
    pub(in crate::desktop) fn label(self) -> &'static str {
        match self {
            Kind::Command => "Command",
            Kind::Wish => "Wish",
            Kind::Goal => "Goal",
            Kind::Module => "Module",
            Kind::Unit => "Unit",
            Kind::Memory => "Memory",
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::desktop) struct Item {
    pub kind: Kind,
    pub title: SharedString,
    /// Words shown beside the title, searched almost as strongly: an id or a purpose.
    pub detail: SharedString,
    /// Where the item lives, shown at the right.
    pub place: SharedString,
    /// Searched only for whole words or parts of them, never for strewn letters.
    pub keywords: SharedString,
    pub target: Target,
    /// Belongs to the run on screen, which ranks it a little higher.
    pub current: bool,
    pub unit_state: Option<UnitState>,
    /// A run's status and whether it ended verified.
    pub status: Option<(RunStatus, bool)>,
    pub keys: Option<&'static str>,
    pub icon: Option<IconKind>,
}

/// The icons rows may carry. Kept as plain data so items can cross to the background search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum IconKind {
    Plus,
    Run,
    Wishes,
    Memory,
    Usage,
    Settings,
    Sun,
    Moon,
    Globe,
    Stop,
    Play,
    Keys,
    Goal,
    Module,
}

impl IconKind {
    pub(super) fn name(self) -> IconName {
        match self {
            IconKind::Plus => IconName::Plus,
            IconKind::Run => IconName::LayoutDashboard,
            IconKind::Wishes => IconName::Inbox,
            IconKind::Memory => IconName::BookOpen,
            IconKind::Usage => IconName::ChartPie,
            IconKind::Settings => IconName::Settings,
            IconKind::Sun => IconName::Sun,
            IconKind::Moon => IconName::Moon,
            IconKind::Globe => IconName::Globe,
            IconKind::Stop => IconName::Square,
            IconKind::Play => IconName::Play,
            IconKind::Keys => IconName::Asterisk,
            IconKind::Goal => IconName::Star,
            IconKind::Module => IconName::Network,
        }
    }
}

pub(super) fn command(title: &'static str, target: Command, icon: IconKind, keys: Option<&'static str>, lang: Lang) -> Item {
    Item {
        kind: Kind::Command,
        title: translate(lang, T, title).into(),
        detail: SharedString::default(),
        place: SharedString::default(),
        // The English words stay searchable in Chinese, so either language finds a command.
        keywords: title.into(),
        target: Target::Command(target),
        current: false,
        unit_state: None,
        status: None,
        keys,
        icon: Some(icon),
    }
}

/// The module whose selection stands for a goal: the first that is not yet verified, else the
/// first. A goal has no selection of its own.
pub(in crate::desktop) fn goal_lead(run: &Run, goal: &GoalItem) -> Option<usize> {
    let open = |&&m: &&usize| run.modules.get(m).is_some_and(|module| run.module_done(module) < module.units.len());
    goal.modules.iter().find(open).or(goal.modules.first()).copied().filter(|&m| m < run.modules.len())
}

/// Everything the palette can find, in the order it is listed before anything is typed.
pub(in crate::desktop) fn index(state: &AppState, lang: Lang, dark: bool, prefs: &super::super::ux::prefs::UxPrefs) -> Vec<Item> {
    let t = |en: &'static str| translate(lang, T, en);
    let mut items = vec![command("Make a new wish", Command::NewWish, IconKind::Plus, Some(keys_of(Global::NewWish)), lang)];
    if let Some(run) = state.run() {
        let can = offer(run.status, run.hosted, run.cwd.is_some(), run.report.is_some());
        let wish = one_line(&SharedString::from(clean_wish(&run.wish)));
        if can.stop {
            let mut stop = command("Stop the current wish", Command::Stop, IconKind::Stop, None, lang);
            stop.detail = wish.clone();
            items.push(stop);
        }
        if can_resume(run.status) {
            let title = if run.status == RunStatus::Waiting { "Resume the current wish now" } else { "Resume the current wish" };
            let mut resume = command(title, Command::Resume, IconKind::Play, None, lang);
            resume.detail = wish;
            items.push(resume);
        }
    }
    for (title, screen, icon) in [
        ("Go to Run", Screen::Run, IconKind::Run),
        ("Go to Wishes", Screen::Wishes, IconKind::Wishes),
        ("Go to Memory", Screen::Memory, IconKind::Memory),
        ("Go to Usage", Screen::Usage, IconKind::Usage),
        ("Go to Settings", Screen::Doctor, IconKind::Settings),
    ] {
        items.push(command(title, Command::Open(screen), icon, None, lang));
    }
    items.push(if dark {
        command("Switch to the light theme", Command::ToggleTheme, IconKind::Sun, None, lang)
    } else {
        command("Switch to the dark theme", Command::ToggleTheme, IconKind::Moon, None, lang)
    });
    items.push(match lang {
        Lang::ZhTw => command("Show the interface in English", Command::ToggleLanguage, IconKind::Globe, None, lang),
        Lang::En => command("Show the interface in Traditional Chinese (繁體中文)", Command::ToggleLanguage, IconKind::Globe, None, lang),
    });
    for (title, target, icon, keys) in [
        ("Focus on the graph", Command::Focus(FocusPanel::Graph), IconKind::Module, Some(keys_of(Global::ToggleFocus))),
        ("Focus on the checklist", Command::Focus(FocusPanel::Checklist), IconKind::Goal, Some(keys_of(Global::ToggleFocus))),
        ("Back to the full window", Command::FullWindow, IconKind::Run, None),
        ("Mini window", Command::Mini, IconKind::Run, Some(keys_of(Global::ToggleMini))),
        ("Switch between comfortable and dense spacing", Command::ToggleDensity, IconKind::Settings, Some(keys_of(Global::ToggleDensity))),
        ("Keep the mini window on top", Command::ToggleOnTop, IconKind::Settings, None),
        ("Undo the last change", Command::Undo, IconKind::Keys, Some(keys_of(Global::Undo))),
    ] {
        items.push(command(title, target, icon, keys, lang));
    }
    items.push(command("Keyboard shortcuts", Command::Shortcuts, IconKind::Keys, Some(keys_of(Global::Shortcuts)), lang));
    // --- research workspace (phase 9) ---
    if state.ux.research.research_home.is_some() { items.push(command("Research workbench", Command::Research, IconKind::Module, None, lang)); }
    // --- end research workspace (phase 9) ---
    // ux: begin commands
    if state.ux.seams.storage.is_some() { items.push(command("Storage", Command::Storage, IconKind::Settings, None, lang)); }
    if state.ux.seams.modes.is_some() {
        for (title, target, icon) in [("Chat",Command::Chat,IconKind::Run),("Quick task",Command::QuickTask,IconKind::Goal),("Plaza",Command::Plaza,IconKind::Module)] { items.push(command(title,target,icon,None,lang)); }
    }
    if state.run().is_some() { items.push(command("Usage for this wish",Command::UsageForWish,IconKind::Usage,None,lang)); }
    if state.ux.usage_sessions.iter().map(|s| &s.wish).collect::<std::collections::HashSet<_>>().len() >= 2 { items.push(command("Compare usage",Command::CompareUsage,IconKind::Usage,None,lang)); }
    if unread_count(&state.runs, prefs) > 0 { items.push(command("Mark all read",Command::MarkAllRead,IconKind::Wishes,None,lang)); }
    let (title, target) = if prefs.extreme { ("Extreme mode off",Command::ExtremeOff) } else { ("Extreme mode on",Command::ExtremeOn) };
    items.push(command(title,target,IconKind::Settings,None,lang));
    // ux: end

    for (i, run) in state.runs.iter().enumerate() {
        let current = state.current == Some(i);
        let project = run.project.as_ref();
        let session = run.session.clone();
        items.push(Item {
            kind: Kind::Wish,
            title: one_line(&SharedString::from(clean_wish(&run.wish))),
            detail: SharedString::default(),
            place: fill(t("Wishes · {}"), &[project]).into(),
            keywords: format!("{project} {}", translate(lang, T, run.status_label())).into(),
            target: Target::Run(session.clone()),
            current,
            unit_state: None,
            status: Some((run.status, run.verified_end())),
            keys: None,
            icon: None,
        });
        for goal in &run.goals {
            items.push(Item {
                kind: Kind::Goal,
                title: goal.title.clone(),
                detail: goal.id.clone(),
                place: fill(t("{} › Goals"), &[project]).into(),
                keywords: SharedString::default(),
                target: Target::Goal(session.clone(), goal.id.clone()),
                current,
                unit_state: None,
                status: None,
                keys: None,
                icon: Some(IconKind::Goal),
            });
        }
        for module in &run.modules {
            items.push(Item {
                kind: Kind::Module,
                title: module.id.clone(),
                detail: module.purpose.clone(),
                place: fill(t("{} › Modules"), &[project]).into(),
                keywords: SharedString::default(),
                target: Target::Module(session.clone(), module.id.clone()),
                current,
                unit_state: None,
                status: None,
                keys: None,
                icon: Some(IconKind::Module),
            });
        }
        for unit in &run.units {
            let module = run.modules.get(unit.module).map_or("", |m| m.id.as_ref());
            items.push(Item {
                kind: Kind::Unit,
                title: unit.title.clone(),
                detail: if unit.title == unit.id { SharedString::default() } else { unit.id.clone() },
                place: fill(t("{} › {}"), &[project, module]).into(),
                keywords: SharedString::default(),
                target: Target::Unit(session.clone(), unit.id.clone()),
                current,
                unit_state: Some(unit.state),
                status: None,
                keys: None,
                icon: None,
            });
        }
    }
    for entry in &state.memory {
        items.push(Item {
            kind: Kind::Memory,
            title: entry.title.clone(),
            detail: SharedString::default(),
            place: fill(t("Memory · {}"), &[entry.project.as_ref()]).into(),
            keywords: entry.body.clone(),
            target: Target::Memory(entry.id),
            current: false,
            unit_state: None,
            status: None,
            keys: None,
            icon: Some(IconKind::Memory),
        });
    }
    items
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct Hit {
    pub item: usize,
    pub score: i32,
    pub title_marks: Vec<usize>,
    pub detail_marks: Vec<usize>,
}

/// How many results are kept for one query.
pub(in crate::desktop) const LIMIT: usize = 60;
/// Wishes listed before anything is typed.
pub(super) const RECENT_WISHES: usize = 8;
const CURRENT_BONUS: i32 = 6;
const KEYWORD_PER_CHAR: i32 = 6;
/// Up to this many items are searched on the main thread: well under a millisecond.
pub(in crate::desktop) const SYNC_LIMIT: usize = 1500;

fn literal(term: &str, text: &str) -> Option<i32> {
    let found = if text.is_ascii() && term.is_ascii() {
        text.to_ascii_lowercase().contains(&term.to_ascii_lowercase())
    } else {
        text.to_lowercase().contains(&term.to_lowercase())
    };
    found.then(|| term.chars().count() as i32 * KEYWORD_PER_CHAR)
}

fn score_item(item: &Item, terms: &[&str]) -> Option<Hit> {
    let mut hit = Hit { item: 0, score: 0, title_marks: vec![], detail_marks: vec![] };
    for term in terms {
        let title = fuzzy(term, &item.title);
        let detail = fuzzy(term, &item.detail).map(|m| Match { score: m.score * 3 / 4, ..m });
        match (title, detail) {
            (Some(t), Some(d)) if d.score > t.score => {
                hit.score += d.score;
                hit.detail_marks.extend(d.positions);
            }
            (Some(t), _) => {
                hit.score += t.score;
                hit.title_marks.extend(t.positions);
            }
            (None, Some(d)) => {
                hit.score += d.score;
                hit.detail_marks.extend(d.positions);
            }
            (None, None) => hit.score += literal(term, &item.place).or_else(|| literal(term, &item.keywords))?,
        }
    }
    if item.current {
        hit.score += CURRENT_BONUS;
    }
    Some(hit)
}

/// `hits`, which index `old`, moved onto `new` by target: a result whose item moved follows it,
/// one whose item is gone is dropped. Marks survive only where the shown text is unchanged.
pub(in crate::desktop) fn remap_hits(old: &[Item], hits: &[Hit], new: &[Item]) -> Vec<Hit> {
    hits.iter()
        .filter_map(|hit| {
            let before = old.get(hit.item)?;
            let (at, after) = new.iter().enumerate().find(|(_, item)| item.target == before.target)?;
            let mut moved = Hit { item: at, ..hit.clone() };
            if after.title != before.title {
                moved.title_marks.clear();
            }
            if after.detail != before.detail {
                moved.detail_marks.clear();
            }
            Some(moved)
        })
        .collect()
}

/// The results for `query`, best first. Every word of the query must be found. Equal scores keep
/// the index order, so results never shuffle between keystrokes. An empty query lists the
/// commands and the most recent wishes.
pub(in crate::desktop) fn search(items: &[Item], query: &str, limit: usize) -> Vec<Hit> {
    let terms: Vec<&str> = query.split_whitespace().collect();
    if terms.is_empty() {
        let mut wishes = 0;
        return items
            .iter()
            .enumerate()
            .filter(|(_, item)| match item.kind {
                Kind::Command => true,
                Kind::Wish => {
                    wishes += 1;
                    wishes <= RECENT_WISHES
                }
                _ => false,
            })
            .take(limit)
            .map(|(item, _)| Hit { item, score: 0, title_marks: vec![], detail_marks: vec![] })
            .collect();
    }
    let mut hits: Vec<Hit> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| score_item(item, &terms).map(|hit| Hit { item: i, ..hit }))
        .collect();
    hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.item.cmp(&b.item)));
    hits.truncate(limit);
    hits
}
