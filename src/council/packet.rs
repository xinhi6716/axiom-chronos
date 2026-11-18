use crate::base::{Failure, Res};
use crate::seams::contracts::PacketManifest;
use std::path::{Path, PathBuf};

pub const VERSION: u32 = 1;

pub struct MemberPack {
    pub prompt: String,
    pub manifest: PacketManifest,
    pub manifest_path: PathBuf,
}

pub fn is_principle_leaf(_path: &Path) -> bool {
    false
}

pub fn manifest_path(store: &Path, session: &str) -> PathBuf {
    store.join("packets").join(format!("{session}.json"))
}

pub fn build_member_pack(
    _store: &Path,
    _session: &str,
    _base_prompt: &str,
    _inline_paths: &[PathBuf],
    _root: Option<&Path>,
) -> Res<MemberPack> {
    Err(Failure::new("not_implemented", "not_implemented: member_pack"))
}
