use crate::base::{arena::ArenaSummary, Failure, Res};
use std::path::Path;

pub fn active(_: &Path, _: &str) -> Res<Option<ArenaSummary>> {
    Err(Failure::new("not_implemented", "active arena"))
}
