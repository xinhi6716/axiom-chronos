use super::{theme, AppState, PanelState, SettingPrior, Undoable};
use crate::desktop::model::{facade::settings::WindowMode, Screen};
use gpui_kit::{Pixels, SharedString};

/// Settings is drawn: its screen is current, no page covers it, and the window `mode` draws the
/// current screen (Focus draws Run whatever is current, AM-2026-12-01-248 G2).
pub(super) fn settings_shown(state: &AppState, mode: WindowMode) -> bool {
    !mode.forces_run() && state.view == Screen::Doctor && state.ux.page.is_none()
}

pub(super) fn is_change(prior: SettingPrior, now: SettingPrior) -> bool { prior != now }
pub(super) fn record_if_changed(current: SettingPrior, choice: SettingPrior, setter: impl FnOnce() -> SettingPrior) -> Option<Undoable> {
    is_change(current, choice).then(|| Undoable::Setting(setter()))
}
pub(super) fn settings_columns(width: Pixels) -> usize { theme::columns_for(width) }
/// The rounds slot in the existing settings facade's BudgetInputs.
pub(super) const ROUNDS_INDEX: usize = 3;
pub(super) fn valid_rounds(value: &str) -> bool {
    value.parse::<u64>().is_ok_and(|rounds| rounds > 0)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Card { Environment, Versions, Preferences, Budgets }
pub(super) fn split(columns: usize) -> Vec<Vec<Card>> {
    if columns < 2 { vec![vec![Card::Environment, Card::Versions, Card::Budgets, Card::Preferences]] }
    else { vec![vec![Card::Budgets, Card::Environment, Card::Versions], vec![Card::Preferences]] }
}
#[derive(Debug, PartialEq)]
pub(super) enum ChecksView { Loading, Empty, Ready, Failed(SharedString), Stale(SharedString) }
pub(super) fn checks_view(panel: &PanelState) -> ChecksView {
    match panel {
        PanelState::Loading => ChecksView::Loading,
        PanelState::Empty => ChecksView::Empty,
        PanelState::Ready => ChecksView::Ready,
        PanelState::Failed(message) => ChecksView::Failed(message.clone()),
        PanelState::Stale(message) => ChecksView::Stale(message.clone()),
    }
}
