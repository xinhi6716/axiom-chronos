use super::evidence::{dir_key, plain_path};
use crate::{
    base::{self, Failure, Res},
    seams::{
        contracts::{PacketLeaf, PacketManifest},
        sha256_hex,
    },
};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
};

pub const VERSION: u32 = 1;

pub struct MemberPack {
    pub prompt: String,
    pub manifest: PacketManifest,
    pub manifest_path: PathBuf,
}

pub fn is_principle_leaf(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    if lower == "readme.md" || lower.starts_with("index.") || lower.contains("index") {
        return false;
    }
    lower == "skill.md"
}

pub fn manifest_path(store: &Path, session: &str) -> PathBuf {
    store.join("packets").join(format!("{session}.json"))
}

fn normalize_path(path: &Path, root: Option<&Path>) -> String {
    let plain = plain_path(path);
    if let Some(base) = root {
        let real_path = path.canonicalize().unwrap_or_else(|_| plain.clone());
        let real_base = base.canonicalize().unwrap_or_else(|_| plain_path(base));
        if let Ok(rel) = real_path.strip_prefix(&real_base) {
            return rel.to_string_lossy().replace('\\', "/");
        }
        if let Ok(rel) = plain.strip_prefix(plain_path(base)) {
            return rel.to_string_lossy().replace('\\', "/");
        }
    }
    plain.to_string_lossy().replace('\\', "/")
}

pub fn discover_leaves(text: &str, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let normalized = text.replace('\\', "/");
    let hay = if cfg!(windows) {
        normalized.to_ascii_lowercase()
    } else {
        normalized.clone()
    };
    for root in roots {
        let needle = dir_key(root);
        if needle.is_empty() {
            continue;
        }
        let mut from = 0;
        while let Some(at) = hay[from..].find(&needle) {
            from += at + needle.len();
            let tail = &normalized[from..];
            let end = tail
                .find(|c: char| c.is_whitespace() || "\"'`<>|*?,;()[]{}".contains(c))
                .unwrap_or(tail.len());
            let rest = tail[..end].trim_end_matches(['.', ':']);
            if !rest.starts_with('/') {
                continue;
            }
            let parts: Vec<&str> = rest
                .split('/')
                .filter(|p| !p.is_empty() && *p != ".")
                .collect();
            if parts.is_empty()
                || parts.iter().any(|p| {
                    !matches!(Path::new(p).components().next(), Some(Component::Normal(_)))
                        || p.contains(':')
                })
            {
                continue;
            }
            let candidate = parts
                .iter()
                .fold(root.to_path_buf(), |acc, part| acc.join(part));
            if is_principle_leaf(&candidate) && seen.insert(dir_key(&candidate)) {
                found.push(candidate);
            }
        }
    }
    found
}

pub fn build_member_pack(
    store: &Path,
    session: &str,
    base_prompt: &str,
    inline_paths: &[PathBuf],
    root: Option<&Path>,
) -> Res<MemberPack> {
    base::require_slug("session", session)?;
    let mut leaves = Vec::new();
    let mut seen = HashSet::new();
    let mut prompt = base_prompt.to_owned();
    for path in inline_paths {
        if !is_principle_leaf(path) {
            continue;
        }
        let key = normalize_path(path, root);
        if !seen.insert(key.clone()) {
            continue;
        }
        let bytes = fs::read(path).map_err(|e| Failure::new("io", format!("{}: {e}", path.display())))?;
        let sha256 = sha256_hex(&bytes);
        if let Ok(content) = std::str::from_utf8(&bytes) {
            prompt.push_str(&format!("\n\n--- INLINED LEAF: {key} ---\n{content}"));
        }
        leaves.push(PacketLeaf { path: key, sha256 });
    }
    let manifest = PacketManifest {
        version: VERSION,
        session: session.to_owned(),
        leaves,
    };
    let path = manifest_path(store, session);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| Failure::new("io", e.to_string()))?;
    }
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| Failure::new("io", e.to_string()))?;
    base::atomic_write(&path, &bytes).map_err(|e| Failure::new("io", e.to_string()))?;
    Ok(MemberPack {
        prompt,
        manifest,
        manifest_path: path,
    })
}

pub fn write_member_manifest(
    store: &Path,
    session: &str,
    text: &str,
    roots: &[PathBuf],
    root: Option<&Path>,
) -> Res<MemberPack> {
    let leaves = discover_leaves(text, roots);
    build_member_pack(store, session, text, &leaves, root)
}
