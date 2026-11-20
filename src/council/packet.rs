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
    path.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("SKILL.md"))
        && path.is_file()
}

pub fn manifest_path(store: &Path, session: &str) -> PathBuf {
    store.join("packets").join(format!("{session}.json"))
}

pub(super) struct Leaves {
    pub(super) content: String,
    entries: Vec<PacketLeaf>,
}

impl Leaves {
    fn read(paths: &[PathBuf], root: Option<&Path>) -> Res<Self> {
        let root = root
            .filter(|p| p.is_dir())
            .map(fs::canonicalize)
            .transpose()
            .map_err(super::io)?;
        let mut entries = Vec::new();
        let mut content = String::new();
        let mut seen = HashSet::new();
        for path in paths {
            if !path
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("SKILL.md"))
            {
                continue;
            }
            let actual = path.canonicalize().map_err(super::io)?;
            if !seen.insert(dir_key(&actual)) {
                continue;
            }
            let plain = plain_path(&actual);
            let key = root
                .as_ref()
                .and_then(|r| actual.strip_prefix(r).ok())
                .unwrap_or(&plain)
                .to_string_lossy()
                .replace('\\', "/");
            let text = fs::read_to_string(&actual)
                .map_err(|e| Failure::new("packet_leaf", format!("{}: {e}", path.display())))?;
            content.push_str(&format!("\n\n--- INLINED LEAF: {key} ---\n{text}"));
            entries.push(PacketLeaf {
                path: key,
                sha256: sha256_hex(text.as_bytes()),
            });
        }
        Ok(Self { content, entries })
    }

    pub(super) fn write(&self, store: &Path, session: &str) -> Res<PacketManifest> {
        base::require_slug("session", session)?;
        let manifest = PacketManifest {
            version: VERSION,
            session: session.into(),
            leaves: self.entries.clone(),
        };
        fs::create_dir_all(store.join("packets")).map_err(super::io)?;
        let path = manifest_path(store, session);
        crate::orch::store::with_lock(store, false, || match fs::read(&path) {
            Ok(bytes) => {
                let saved: PacketManifest = serde_json::from_slice(&bytes).map_err(super::io)?;
                if saved == manifest {
                    Ok(())
                } else {
                    Err(Failure::new("packet_manifest_conflict", session))
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let bytes = serde_json::to_vec_pretty(&manifest).map_err(super::io)?;
                base::atomic_write(&path, &bytes).map_err(super::io)
            }
            Err(e) => Err(super::io(e)),
        })?;
        Ok(manifest)
    }

    pub(super) fn member_session(&self, store: &Path, member: &str, key: &str) -> Res<String> {
        let name = format!("council-{member}");
        let record = match self.write(store, &name) {
            Err(e) if e.kind == "packet_manifest_conflict" => {
                let available = 64 - name.len() - 1;
                self.write(store, &format!("{name}-{}", &key[..available]))?
            }
            other => other?,
        };
        Ok(record.session)
    }
}

pub fn build_member_pack(
    store: &Path,
    session: &str,
    base_prompt: &str,
    inline_paths: &[PathBuf],
    root: Option<&Path>,
) -> Res<MemberPack> {
    base::require_slug("session", session)?;
    let leaves = Leaves::read(inline_paths, root)?;
    let manifest = leaves.write(store, session)?;
    Ok(MemberPack {
        prompt: format!("{base_prompt}{}", leaves.content),
        manifest,
        manifest_path: manifest_path(store, session),
    })
}

pub(super) fn referenced(
    brief: &str,
    roots: &[PathBuf],
    home: &Path,
    private: &[PathBuf],
) -> Res<Leaves> {
    let text = brief.replace('\\', "/");
    let hay = if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text.clone()
    };
    let real_roots: Vec<_> = roots
        .iter()
        .map(fs::canonicalize)
        .collect::<Result<_, _>>()
        .map_err(super::io)?;
    let denied: Vec<_> = private
        .iter()
        .filter(|p| p.exists())
        .map(fs::canonicalize)
        .collect::<Result<_, _>>()
        .map_err(super::io)?;
    let mut paths = Vec::new();
    for (root, actual_root) in roots.iter().zip(&real_roots) {
        let prefix = format!("{}/", dir_key(root));
        for (start, _) in hay.match_indices(&prefix) {
            let prev = text[..start].chars().next_back();
            if prev.is_some_and(|c| c.is_alphanumeric() || "/_-.".contains(c)) {
                continue;
            }
            let tail = &text[start + prefix.len()..];
            let end = if let Some(quote @ ('"' | '\'' | '\x60')) = prev {
                tail.find(quote).unwrap_or(tail.len())
            } else {
                tail.find(|c: char| c.is_whitespace() || "\"'\x60<>|*?,;()[]{}".contains(c))
                    .unwrap_or(tail.len())
            };
            let relative = Path::new(tail[..end].trim_end_matches(['.', ':']));
            if !relative
                .components()
                .all(|p| matches!(p, Component::Normal(_)))
            {
                continue;
            }
            let candidate = root.join(relative);
            if !candidate
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("SKILL.md"))
            {
                continue;
            }
            let actual = candidate.canonicalize().map_err(super::io)?;
            if actual.starts_with(actual_root) && !denied.iter().any(|p| actual.starts_with(p)) {
                paths.push(actual);
            }
        }
    }
    Leaves::read(&paths, Some(home))
}
