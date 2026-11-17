use crate::base::{Failure, Res};
use std::path::Path;
pub fn packet(store: &Path) -> Res<String> {
    let _ = store;
    Err(Failure::new("not_implemented", "not_implemented: packet"))
}

pub fn packet_for_session(store: &Path, session: &str, leaves: &[(&str, &str)]) -> Res<String> {
    let _ = (store, session, leaves);
    Err(Failure::new("not_implemented", "not_implemented: packet manifest"))
}
