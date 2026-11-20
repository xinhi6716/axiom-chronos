use super::{Filter, MenuAction, MenuTarget, PanelState, Run, RunGroup, RunStatus};
use gpui_kit::SharedString;
use std::path::PathBuf;

/// Stable sessions keep popup state across reorders. Repeated fixture sessions
/// still need distinct views so one card cannot overwrite another's index.
pub fn row_keys(rows: &[super::LedgerRow], runs: &[Run]) -> Vec<SharedString> {
    let mut occurrences = std::collections::HashMap::new();
    rows.iter().map(|row| match row {
        super::LedgerRow::Divider { status, .. } => format!("divider:{}", status.label()).into(),
        super::LedgerRow::Card(index) => {
            let session = &runs[*index].session;
            let occurrence = occurrences.entry(session).or_insert(0);
            let key = format!("wish:{occurrence}:{session}").into();
            *occurrence += 1;
            key
        }
    }).collect()
}

/// Read metadata follows the loaded snapshot, never an ever-growing session history.
pub fn retain_read_marks(
    prefs: &mut crate::desktop::model::facade::settings::UxPrefs,
    sessions: &std::collections::HashSet<SharedString>,
) {
    prefs.read.retain(|session, _| sessions.contains(session.as_str()));
}

impl Filter {
    pub fn to_key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Running => "active",
            Self::NeedsYou => "review",
            Self::Done => "failed",
        }
    }
    pub fn from_key(key: &str) -> Self {
        match key {
            "active" => Self::Running,
            "review" => Self::NeedsYou,
            "failed" => Self::Done,
            _ => Self::All,
        }
    }
}
pub fn encode(filter: Filter, query: &str) -> String {
    format!(
        "{}|{}",
        filter.to_key(),
        query.chars().take(120).collect::<String>()
    )
}
pub fn decode(value: Option<&str>) -> (Filter, String) {
    let (key, query) = value
        .unwrap_or("")
        .split_once('|')
        .unwrap_or((value.unwrap_or(""), ""));
    (Filter::from_key(key), query.chars().take(120).collect())
}
pub fn scroll(value: f32) -> f32 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

/// Restore a fractional pixel offset without building any off-screen rows.
pub fn restored_list(heights: Vec<f32>, offset: f32) -> crate::desktop::components::VirtualListHandle {
    let mut handle = crate::desktop::components::VirtualListHandle::variable(heights.clone());
    let offset = scroll(offset).min((heights.iter().sum::<f32>() - 1.).max(0.));
    let mut bottom = 0.;
    for (index, height) in heights.into_iter().enumerate() {
        bottom += height;
        if bottom > offset {
            handle.scroll_to(index, bottom - offset);
            break;
        }
    }
    handle
}

pub fn selected_index(groups: &[RunGroup], runs: &[Run], session: Option<&SharedString>) -> Option<usize> {
    let indices = groups.iter().flat_map(|group| group.runs.iter().copied());
    session.and_then(|session| indices.clone().find(|&i| runs[i].session == *session))
        .or_else(|| indices.into_iter().next())
}

pub fn cancels_restore(old_filter: Filter, new_filter: Filter, old_query: &str, new_query: &str) -> bool {
    old_filter != new_filter || old_query != new_query
}

pub fn row_meta(run: &Run) -> String {
    run.cwd.as_ref().map_or_else(|| "—".to_string(), |cwd| cwd.display().to_string())
}

#[derive(Debug, PartialEq)]
pub enum RowEffect {
    Open(usize),
    Resume(usize),
    Folder(PathBuf),
    Copy(String),
}
pub fn resolve(runs: &[Run], target: &MenuTarget, action: MenuAction) -> Option<RowEffect> {
    let MenuTarget::Run(session) = target else {
        return None;
    };
    let index = runs.iter().position(|run| &run.session == session)?;
    let run = &runs[index];
    match action {
        MenuAction::OpenRun => Some(RowEffect::Open(index)),
        MenuAction::Resume
            if matches!(
                run.status,
                RunStatus::Blocked | RunStatus::Waiting | RunStatus::Interrupted
            ) =>
        {
            Some(RowEffect::Resume(index))
        }
        MenuAction::OpenFolder => run.cwd.clone().map(RowEffect::Folder),
        MenuAction::CopySessionId => Some(RowEffect::Copy(session.to_string())),
        _ => None,
    }
}
#[derive(Debug, PartialEq)]
pub enum ScreenState {
    Loading,
    Empty,
    Ready,
    Failed,
    Stale,
}
pub fn screen_state(panel: &PanelState) -> ScreenState {
    match panel {
        PanelState::Loading => ScreenState::Loading,
        PanelState::Empty => ScreenState::Empty,
        PanelState::Ready => ScreenState::Ready,
        PanelState::Failed(_) => ScreenState::Failed,
        PanelState::Stale(_) => ScreenState::Stale,
    }
}

/// Keep an injected failure visible until the user retries, even after the
/// fault plan is cleared. The ordinary empty/stale screens keep their own copy.
#[derive(Default)]
pub struct PanelGuard {
    held: Option<crate::desktop::components::panel::PanelState>,
    panicked: bool,
}
impl PanelGuard {
    pub fn state(
        &mut self,
        panel: &PanelState,
        fault: Option<&crate::desktop::data::faults::Fault>,
        slow_elapsed: bool,
        now_ms: i64,
    ) -> crate::desktop::components::panel::PanelState {
        use crate::desktop::{components::panel::PanelState as State, data::faults::Fault};
        let base = match panel {
            PanelState::Loading => State::Loading,
            PanelState::Failed(reason) => State::Failed { reason: reason.to_string() },
            PanelState::Empty | PanelState::Ready | PanelState::Stale(_) => State::Ready,
        };
        let injected = match fault {
            Some(Fault::Slow { .. }) if !slow_elapsed => Some(State::Loading),
            Some(Fault::Corrupt) => Some(State::Corrupt { reason: "injected corrupt".into() }),
            Some(Fault::Missing) => Some(State::Empty),
            Some(Fault::Stale { age_ms }) => Some(State::Stale { since_ms: now_ms.saturating_sub(*age_ms) }),
            Some(Fault::Offline) => Some(State::Offline { reason: "injected offline".into() }),
            Some(Fault::Panic) => {
                self.held = None;
                self.panicked |= base == State::Ready;
                None
            }
            Some(Fault::Slow { .. }) => { self.held = None; None }
            None => None,
        };
        if let Some(state) = injected { self.held = Some(state); }
        if self.panicked && fault != Some(&Fault::Panic) {
            State::Failed { reason: "panel rendering failed".into() }
        } else {
            self.held.clone().unwrap_or(base)
        }
    }
    pub fn retry(&mut self) { *self = Self::default(); }
}
#[derive(Default)]
pub struct Restore {
    done: bool,
}
impl Restore {
    pub fn take(&mut self, panel: &PanelState) -> bool {
        if !self.done && matches!(panel, PanelState::Ready | PanelState::Stale(_)) {
            self.done = true;
            true
        } else {
            false
        }
    }
    pub fn cancel(&mut self) {
        self.done = true;
    }
    pub fn done(&self) -> bool {
        self.done
    }
}
pub fn levels(
    selected: bool,
    hovered: bool,
    focused: bool,
    lift: f32,
    glow: f32,
    reduce: bool,
) -> (f32, f32, bool) {
    (
        if reduce { hovered as u8 as f32 } else { lift },
        if reduce { selected as u8 as f32 } else { glow },
        selected && focused,
    )
}
