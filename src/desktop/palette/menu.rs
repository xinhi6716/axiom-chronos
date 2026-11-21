pub(in crate::desktop) use crate::desktop::model::facade::keys::context_menu;
#[allow(unused_imports)]
pub(in crate::desktop) use crate::desktop::model::facade::keys::append_read_actions;

#[cfg(test)]
pub(in crate::desktop) use crate::desktop::model::facade::keys::action_label;
#[cfg(test)]
pub(super) use crate::desktop::model::facade::keys::MENU_LABELS as T;

#[cfg(test)]
use crate::desktop::model::{AppState, MenuAction, MenuTarget};

#[cfg(test)]
pub(super) fn entries_for(state: &AppState, target: &MenuTarget) -> Vec<(MenuAction, bool)> {
    crate::desktop::model::facade::keys::menu_items(state, target)
        .into_iter()
        .map(|item| (item.action, item.enabled))
        .collect()
}

#[cfg(test)]
pub(super) fn click_runs(state: &AppState, target: &MenuTarget, action: MenuAction) -> bool {
    state.menu_allowed(target, action)
}
