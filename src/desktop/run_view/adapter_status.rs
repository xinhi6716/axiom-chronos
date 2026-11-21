use crate::{base::{Failure, Res}, desktop::data::{Cursor, Delta, Source}, orch::store::{wish_of_store, wish_store}};
use serde_json::Value;
use std::path::PathBuf;
use super::status::decode;
pub(super) fn selected_store(state: &crate::desktop::model::AppState) -> Option<PathBuf> {
    let run = state.run()?;
    let wish = state.ux.wish_ids.get(&run.session)?;
    let home = crate::desktop::model::facade::settings::axiom_home().ok()?;
    wish_store(&home, &run.project, Some(wish)).ok()
}
pub(super) struct StatusSource { store: PathBuf }
impl StatusSource {
    pub(super) fn new(store: PathBuf) -> Self { Self { store } }
}
impl Source<Value> for StatusSource {
    fn poll(&mut self, cursor: Cursor) -> Res<(Delta<Value>, Cursor)> {
        let unavailable = || Failure::new("corrupt", "status not available");
        let bytes = std::fs::read(self.store.join("status.json")).map_err(|_| unavailable())?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
        let status = decode(&value).ok_or_else(unavailable)?;
        if status.wish != wish_of_store(&self.store) { return Err(unavailable()); }
        Ok((Delta::Replace(value), Cursor(cursor.0.saturating_add(1))))
    }
    fn missing_is_empty(&self) -> bool { false }
}
