use super::{git, io, project_prefix};
use crate::base::{self, Failure, Res};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    tree: String,
    pack_sha256: String,
    files: Vec<String>,
}

pub(crate) fn manifest_path(store: &Path, unit: &str) -> PathBuf {
    store
        .join("reports")
        .join(format!("{unit}.review.files.json"))
}

fn pack_error(message: impl Into<String>) -> Failure {
    Failure::new("no_review_pack", message)
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn relative_file(path: &str) -> bool {
    path.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.eq_ignore_ascii_case(".git")
            && !part.contains(['\\', ':', '\0'])
    })
}

pub(crate) fn verified_files(repo: &Path, tree: &str) -> Res<BTreeMap<String, String>> {
    let tree = tree
        .strip_prefix("tree:")
        .filter(|tree| oid(tree))
        .ok_or_else(|| pack_error("review files require a verified tree ID"))?;
    let prefix = project_prefix(repo)?;
    let rows = git(repo, &["ls-tree", "-r", "-z", "--full-tree", tree])?;
    let mut files = BTreeMap::new();
    for entry in rows
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
    {
        let entry = std::str::from_utf8(entry).map_err(|_| pack_error("non-UTF-8 tree entry"))?;
        let (metadata, name) = entry
            .split_once('\t')
            .ok_or_else(|| pack_error("invalid tree entry"))?;
        let Some(name) = name.strip_prefix(&prefix) else {
            continue;
        };
        let mut parts = metadata.split(' ');
        if !matches!(parts.next(), Some("100644" | "100755")) || parts.next() != Some("blob") {
            continue;
        }
        let blob = parts
            .next()
            .filter(|blob| oid(blob))
            .ok_or_else(|| pack_error("invalid blob ID"))?;
        if !relative_file(name) {
            return Err(pack_error("unsafe path in the verified file list"));
        }
        files.insert(name.to_owned(), blob.to_owned());
    }
    Ok(files)
}

fn digest(pack: &str) -> String {
    format!("{:x}", Sha256::digest(pack.as_bytes()))
}

pub(super) fn write_manifest(
    store: &Path,
    unit: &str,
    repo: &Path,
    tree: &str,
    pack: &str,
    filter: Option<&BTreeSet<String>>,
) -> Res<()> {
    let files = verified_files(repo, tree)?
        .into_keys()
        .filter(|path| filter.is_none_or(|filter| filter.contains(path)))
        .collect();
    let manifest = Manifest {
        tree: tree.into(),
        pack_sha256: digest(pack),
        files,
    };
    let bytes = serde_json::to_vec(&manifest).map_err(|err| pack_error(err.to_string()))?;
    base::atomic_write(&manifest_path(store, unit), &bytes).map_err(io)
}

pub(crate) fn manifest_files(
    store: &Path,
    unit: &str,
    repo: &Path,
    tree: &str,
    pack: &str,
) -> Res<BTreeMap<String, String>> {
    let bytes = fs::read(manifest_path(store, unit))
        .map_err(|err| pack_error(format!("review file manifest: {err}")))?;
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|err| pack_error(format!("review file manifest: {err}")))?;
    if manifest.tree != tree
        || manifest.pack_sha256 != digest(pack)
        || !manifest.files.windows(2).all(|pair| pair[0] < pair[1])
    {
        return Err(pack_error("review file manifest does not match the pack"));
    }
    let mut files = verified_files(repo, tree)?;
    manifest
        .files
        .into_iter()
        .map(|path| {
            let blob = files
                .remove(&path)
                .ok_or_else(|| pack_error("review file is outside the verified tree"))?;
            Ok((path, blob))
        })
        .collect()
}
