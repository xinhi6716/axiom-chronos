use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path};

#[path = "enumerate.rs"]
mod enumeration;
#[path = "map.rs"]
mod map;
#[path = "potato.rs"]
mod potato;
#[path = "release_scope.rs"]
mod release_scope;
#[path = "test_ref.rs"]
mod test_ref;
#[path = "validate.rs"]
mod validate;
pub use enumeration::enumerate;
pub use map::{Mapping, parse_map};
#[cfg(test)]
pub(crate) use potato::read_rows as read_potato_rows;
pub use validate::{check_release, check_tree};

#[derive(Debug)]
pub struct Unit {
    pub id: String,
    pub text_hash: String,
}

pub fn require_root(root: &Path) -> Result<(), String> {
    if root.is_dir() {
        Ok(())
    } else {
        Err(format!("missing Pstack tree {}", root.display()))
    }
}

pub fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn normalized_bytes(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            if *b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                None
            } else {
                Some(*b)
            }
        })
        .collect()
}

fn text_hash(text: &str) -> String {
    sha(text
        .replace("\r\n", "\n")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .as_bytes())
}

fn files(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> Result<(), String> {
        for item in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let item = item.map_err(|e| e.to_string())?;
            let kind = item.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                return Err(format!("symlink refused: {}", item.path().display()));
            }
            if kind.is_dir() {
                visit(root, &item.path(), out)?;
            } else if kind.is_file() {
                let path = item.path();
                out.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                    fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?,
                );
            }
        }
        Ok(())
    }
    require_root(root)?;
    let mut out = BTreeMap::new();
    visit(root, root, &mut out)?;
    Ok(out)
}

pub fn emit_hashes(root: &Path) -> String {
    match enumerate(root) {
        Ok(units) => units
            .iter()
            .map(|u| format!("{}\t{}\n", u.id, u.text_hash))
            .collect(),
        Err(e) => format!("error\t{e}\n"),
    }
}

/// The upstream check for the drift guard's mapped Pstack version (`pstack_version`). A newer
/// upstream stays red unless `upstream_pin = { version, ruling }` names exactly that upstream
/// version and a ruling listed in the config's `rulings`; then it reports the pin.
pub fn upstream_status(
    metadata: &serde_json::Map<String, serde_json::Value>,
    payload: &str,
) -> Result<String, String> {
    let local = metadata
        .get("pstack_version")
        .and_then(|v| v.as_str())
        .ok_or("drift-guard config has no pstack_version")?;
    let Some(pin) = metadata.get("upstream_pin") else {
        return upstream_check(local, payload);
    };
    let text = |key: &str| pin.get(key).and_then(|v| v.as_str()).unwrap_or("").trim();
    let (version, ruling) = (text("version"), text("ruling"));
    if version_parts(version)? <= version_parts(local)? {
        return Err(format!(
            "stale upstream_pin {version}: it is not ahead of the vendored Pstack {local}; remove it"
        ));
    }
    let named = metadata
        .get("rulings")
        .and_then(|v| v.as_array())
        .is_some_and(|rulings| rulings.iter().any(|r| r.as_str() == Some(ruling)));
    match upstream_check(local, payload) {
        Err(_) if !ruling.is_empty() && named && upstream_version(payload)? == version => Ok(
            format!("Pstack {local} pinned behind upstream {version} by ruling {ruling}"),
        ),
        result => result,
    }
}

fn version_parts(text: &str) -> Result<Vec<u64>, String> {
    let parts: Vec<_> = text.split('.').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err(format!("invalid version {text:?}: expected x.y.z"));
    }
    parts
        .iter()
        .map(|p| p.parse().map_err(|_| format!("invalid version {text}")))
        .collect()
}

fn upstream_version(payload: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(payload).map_err(|e| format!("invalid upstream JSON: {e}"))?;
    value
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or_else(|| "upstream version missing".to_owned())
}

pub fn upstream_check(local: &str, payload: &str) -> Result<String, String> {
    let current = version_parts(local)?;
    let upstream = upstream_version(payload)?;
    if version_parts(&upstream)? > current {
        Err(format!("Pstack {upstream} released: re-vendor and re-map"))
    } else {
        Ok(format!(
            "Pstack {local} is up to date (upstream {upstream})"
        ))
    }
}
