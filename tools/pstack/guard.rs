use std::path::Path;

pub struct Unit { pub id: String, pub text_hash: String }
pub fn enumerate(_: &Path) -> Result<Vec<Unit>, String> { Err("not_implemented: enumerate".into()) }
pub fn require_root(_: &Path) -> Result<(), String> { Err("not_implemented: require_root".into()) }
pub fn parse_map(_: &str) -> Result<(), String> { Err("not_implemented: parse_map".into()) }
pub fn check_tree(_: &Path, _: &Path, _: &Path) -> Vec<String> { vec!["not_implemented: check_tree".into()] }
pub fn check_release(_: &Path, _: &Path, _: &Path) -> Vec<String> { vec!["not_implemented: check_release".into()] }
pub fn emit_hashes(_: &Path) -> String { "not_implemented".into() }
pub fn upstream_check(_: &str, _: &str) -> Result<String, String> { Err("not_implemented: upstream_check".into()) }