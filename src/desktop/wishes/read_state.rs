//! Compatibility names for callers migrating to the work facade.
use crate::desktop::model::AppState;
use crate::desktop::model::facade::settings::Store;
use crate::desktop::ux::ReadFilter;
use gpui_kit::Context;

#[allow(unused_imports)]
pub use crate::desktop::model::facade::work::{
    action_label, attention_key, is_archived, is_unread, read_actions, unread_count,
    visible, ReadAction,
};
pub(crate) use crate::desktop::model::facade::work::change_mark;

impl AppState {
    pub fn mark_read(&mut self, session: &str, cx: &mut Context<Self>) { self.apply_read_action(session, ReadAction::MarkRead, cx); }
    pub fn mark_unread(&mut self, session: &str, cx: &mut Context<Self>) { self.apply_read_action(session, ReadAction::MarkUnread, cx); }
    pub fn archive(&mut self, session: &str, cx: &mut Context<Self>) { self.apply_read_action(session, ReadAction::Archive, cx); }
    pub fn unarchive(&mut self, session: &str, cx: &mut Context<Self>) { self.apply_read_action(session, ReadAction::Unarchive, cx); }
    pub fn mark_all_read(&mut self, cx: &mut Context<Self>) {
        Store::edit(cx, |s| for run in &self.runs { if !is_archived(run, &s.ux) { change_mark(run, &mut s.ux, ReadAction::MarkRead); } }); cx.notify();
    }
    pub fn set_read_filter(&mut self, f: ReadFilter, cx: &mut Context<Self>) { Store::edit(cx, |s| s.ux.read_filter = f); cx.notify(); }
    pub fn apply_read_action(&mut self, session: &str, action: ReadAction, cx: &mut Context<Self>) {
        if let Some(run) = self.runs.iter().find(|r| r.session.as_ref() == session) {
            Store::edit(cx, |s| change_mark(run, &mut s.ux, action)); cx.notify();
        }
    }
}
