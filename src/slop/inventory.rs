use super::{
    ast::{self, Delay},
    git::{error, io, Change, Git},
    rules::S05,
};
use crate::base::{atomic_write, Res};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::Path,
};

const INVENTORY: &str = "engine/slop/s05-inventory.json";
const INITIAL_REVISION: &str = "8322aab3a865d4c3bc61103a429b7a81d1e6f445";

fn decode(text: &str) -> Res<Vec<Delay>> {
    let rows: Vec<Delay> = serde_json::from_str(text)
        .map_err(|e| error("slop_inventory", format!("{INVENTORY}: {e}")))?;
    if rows.iter().any(|row| {
        !row.file.ends_with(".rs")
            || row.line == 0
            || row
                .file
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
            || row.file.contains(['\\', ':', '\0'])
            || row.snippet.trim().is_empty()
    }) {
        return Err(error(
            "slop_inventory",
            format!("{INVENTORY}: invalid site"),
        ));
    }
    Ok(rows)
}

pub(super) fn at(git: &Git<'_>, rev: &str) -> Res<Option<Vec<Delay>>> {
    git.optional_blob(rev, INVENTORY)?
        .map(|text| decode(&text))
        .transpose()
}

pub(super) fn added<'a>(current: &'a [Delay], old: &[Delay], change: &Change) -> Vec<&'a Delay> {
    let mut available = BTreeMap::<&str, usize>::new();
    for row in old.iter().filter(|row| row.file == change.path) {
        *available.entry(&row.snippet).or_default() += 1;
    }
    let mut ordered: Vec<_> = current.iter().collect();
    ordered.sort_by_key(|row| change.intersects(row.line, row.last));
    let mut added = Vec::new();
    for row in ordered {
        let remaining = available.entry(&row.snippet).or_default();
        if let Some(left) = remaining.checked_sub(1) {
            *remaining = left;
        } else if change.intersects(row.line, row.last) {
            added.push(row);
        }
    }
    added
}

fn sites(git: &Git<'_>, rev: &str, file: &str) -> Res<Vec<Delay>> {
    if S05.exempts(file) {
        return Ok(Vec::new());
    }
    let source = git.blob(rev, file)?;
    let parsed = ast::parse(file, &source)?;
    Ok(ast::scan(file, &source, &parsed, None)?.delays)
}

fn preserve(current: Vec<Delay>, mut old: Vec<Delay>) -> Vec<Delay> {
    let mut kept = Vec::new();
    for site in current {
        if let Some(index) = old
            .iter()
            .position(|row| row.file == site.file && row.snippet == site.snippet)
        {
            let mut row = old.swap_remove(index);
            row.line = site.line;
            kept.push(row);
        }
    }
    kept
}

fn same_site(a: &Delay, b: &Delay) -> bool {
    a.file == b.file && a.snippet == b.snippet && a.class == b.class
}

pub(super) fn ratchet(git: &Git<'_>, base: &str, head: &str) -> Res<()> {
    let lock_path = git.text(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "slop-inventory.lock",
    ])?;
    let lock_path = Path::new(lock_path.trim_end_matches(['\r', '\n']));
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(|e| io(lock_path, e))?;
    lock.lock().map_err(|e| io(lock_path, e))?;

    let path = git.0.join(INVENTORY);
    let baseline = at(git, base)?;
    let working = match fs::read_to_string(&path) {
        Ok(text) => Some(decode(&text)?),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(io(&path, e)),
    };
    let mut rows = match (baseline, working) {
        (None, None) if base == INITIAL_REVISION && head == INITIAL_REVISION => {
            let mut all = Vec::new();
            for file in git
                .paths(head, "src")?
                .into_iter()
                .filter(|p| p.ends_with(".rs"))
            {
                all.extend(sites(git, head, &file)?);
            }
            all
        }
        (Some(mut baseline), Some(working)) => {
            if git.revision("HEAD")? != head {
                return Err(error(
                    "slop_inventory",
                    "--ratchet requires the checked-out HEAD",
                ));
            }
            for row in &working {
                let Some(index) = baseline.iter().position(|old| same_site(old, row)) else {
                    return Err(error(
                        "slop_inventory",
                        format!("{INVENTORY}: inventory cannot grow"),
                    ));
                };
                baseline.swap_remove(index);
            }
            let present: BTreeSet<_> = git.paths(head, "")?.into_iter().collect();
            let paths: BTreeSet<_> = working.iter().map(|row| row.file.as_str()).collect();
            let mut all = Vec::new();
            for file in paths.into_iter().filter(|file| present.contains(*file)) {
                all.extend(sites(git, head, file)?);
            }
            preserve(all, working)
        }
        _ => {
            return Err(error(
                "slop_inventory",
                format!("{INVENTORY}: missing trusted inventory"),
            ))
        }
    };
    rows.sort_by(|a, b| (&a.file, a.line, &a.snippet).cmp(&(&b.file, b.line, &b.snippet)));
    let mut bytes =
        serde_json::to_vec_pretty(&rows).map_err(|e| error("slop_inventory", e.to_string()))?;
    bytes.push(b'\n');
    fs::create_dir_all(git.0.join("engine/slop")).map_err(|e| io(&path, e))?;
    atomic_write(&path, &bytes).map_err(|e| io(&path, e))
}
