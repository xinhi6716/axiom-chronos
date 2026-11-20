use crate::base::{Failure, Res};
use std::path::Path;
pub fn packet(store: &Path) -> Res<String> {
    let _ = store;
    Err(Failure::new("not_implemented", "not_implemented: packet"))
}
