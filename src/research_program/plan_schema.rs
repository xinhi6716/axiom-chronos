use crate::base::{Failure, Res};
use serde_json::Value;
use std::path::Path;

pub struct PacketContext<'a> {
    pub store: &'a Path,
    pub session: &'a str,
    pub vendored_root: &'a Path,
}

pub fn validate_audit(_plan: &Value, _project: &Path, _packet: Option<PacketContext<'_>>) -> Res<()> {
    Err(Failure::new("not_implemented", "audit contract"))
}
