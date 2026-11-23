use super::{
    ast::{self, Delay},
    git::{error, io, Change, Git},
    rules::S05,
};
use crate::base::{atomic_write, Res};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    path::Path,
};

pub(super) const INVENTORY: &str = "engine/slop/s05-inventory.json";

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    file: String,
    line: usize,
    snippet: String,
    class: Class,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum Class {
    EventPoll,
    RetryBackoff,
    TestOnly,
}

fn decode(text: &str) -> Res<Vec<Entry>> {
    let rows: Vec<Entry> = serde_json::from_str(text)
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

fn at(git: &Git<'_>, rev: &str) -> Res<Option<Vec<Entry>>> {
    git.optional_blob(rev, INVENTORY)?
        .map(|text| decode(&text))
        .transpose()
}

fn tracked(rows: &[Entry]) -> Vec<(&str, &str, Class)> {
    let mut tracked: Vec<_> = rows
        .iter()
        .map(|row| (row.file.as_str(), row.snippet.as_str(), row.class))
        .collect();
    tracked.sort_unstable();
    tracked
}

pub(super) fn check(
    git: &Git<'_>,
    base: &str,
    head: &str,
    changes: &[Change],
    scanned: BTreeMap<String, Vec<Delay>>,
) -> Res<Vec<Delay>> {
    let edited = base != head
        && !git
            .text(&[
                "diff",
                "--name-only",
                "--no-renames",
                base,
                head,
                "--",
                INVENTORY,
            ])?
            .is_empty();
    let added_wait = changes.iter().any(|change| {
        change
            .after
            .as_ref()
            .and_then(|file| scanned.get(file))
            .is_some_and(|sites| {
                sites
                    .iter()
                    .any(|site| change.intersects(site.line, site.last))
            })
    });
    if !edited && !added_wait {
        return Ok(Vec::new());
    }
    let next = if edited {
        let rows = at(git, head)?.ok_or_else(|| {
            error(
                "slop_inventory",
                format!("{INVENTORY}: retain an empty inventory when all sites are removed"),
            )
        })?;
        Some(rows)
    } else {
        None
    };
    let baseline = at(git, base)?;
    let initial = baseline.is_none();
    let previous = baseline.or_else(|| next.clone()).unwrap_or_default();
    let (kept, added) = project(git, base, head, changes, previous, scanned, edited)?;
    if let Some(mut next) = next {
        let valid = if initial {
            next.sort_unstable();
            next == kept
        } else {
            tracked(&next) == tracked(&kept)
        };
        if !valid {
            return Err(error(
                "slop_inventory",
                format!(
                    "{INVENTORY}: inventory must match surviving waits; retired entries must be absent at head"
                ),
            ));
        }
    }
    Ok(added)
}

fn sites(git: &Git<'_>, rev: &str, file: &str) -> Res<Vec<Delay>> {
    if S05.exempts(file) {
        return Ok(Vec::new());
    }
    let source = git.blob(rev, file)?;
    let parsed = ast::parse(file, &source)?;
    Ok(ast::scan(file, &source, &parsed, None)?.delays)
}

fn take_match(rows: &mut Vec<Entry>, site: &Delay) -> Option<Entry> {
    let same = |row: &Entry| row.snippet == site.snippet;
    let index = rows
        .iter()
        .position(|row| same(row) && row.line == site.line)
        .or_else(|| rows.iter().position(same))?;
    Some(rows.remove(index))
}

fn locate(mut row: Entry, site: Delay) -> Entry {
    row.file = site.file;
    row.line = site.line;
    row
}

fn project(
    git: &Git<'_>,
    base: &str,
    head: &str,
    changes: &[Change],
    previous: Vec<Entry>,
    mut scanned: BTreeMap<String, Vec<Delay>>,
    verify_all: bool,
) -> Res<(Vec<Entry>, Vec<Delay>)> {
    let changed: BTreeSet<_> = changes.iter().filter_map(|c| c.before.as_deref()).collect();
    let present = if verify_all {
        git.paths(base, "")?.into_iter().collect()
    } else {
        BTreeSet::new()
    };
    let mut by_file = BTreeMap::<String, Vec<Entry>>::new();
    for row in previous {
        by_file.entry(row.file.clone()).or_default().push(row);
    }
    let mut kept = Vec::new();
    let mut active = BTreeMap::<_, Vec<_>>::new();
    for (file, mut rows) in by_file {
        if changed.contains(file.as_str()) || (verify_all && present.contains(&file)) {
            let matches = sites(git, base, &file)?
                .into_iter()
                .filter_map(|site| take_match(&mut rows, &site).map(|row| locate(row, site)));
            if changed.contains(file.as_str()) {
                active.insert(file, matches.collect());
            } else {
                kept.extend(matches);
            }
        }
    }

    let mut pending = Vec::new();
    let mut moved = Vec::new();
    for change in changes {
        let Some(file) = &change.after else {
            continue;
        };
        let mut local = change
            .before
            .as_ref()
            .and_then(|before| active.remove(before))
            .unwrap_or_default();
        if S05.exempts(file) || (local.is_empty() && change.added.is_empty()) {
            moved.extend(local);
            continue;
        }
        let mut current = match scanned.remove(file) {
            Some(sites) => sites,
            None => sites(git, head, file)?,
        };
        current.sort_by_key(|site| change.intersects(site.line, site.last));
        for site in current {
            let added = change.intersects(site.line, site.last);
            if let Some(row) = take_match(&mut local, &site) {
                kept.push(locate(row, site));
            } else if added {
                pending.push(site);
            }
        }
        moved.extend(local);
    }
    moved.extend(active.into_values().flatten());
    moved.sort_unstable();
    let mut added = Vec::new();
    for site in pending {
        if let Some(index) = moved.iter().position(|row| row.snippet == site.snippet) {
            kept.push(locate(moved.remove(index), site));
        } else {
            added.push(site);
        }
    }
    kept.sort_unstable();
    Ok((kept, added))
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

    if git.revision("HEAD")? != head {
        return Err(error(
            "slop_inventory",
            "--ratchet requires the checked-out HEAD",
        ));
    }
    let baseline = at(git, base)?.ok_or_else(|| {
        error(
            "slop_inventory",
            format!("{INVENTORY}: missing trusted inventory"),
        )
    })?;
    let path = git.0.join(INVENTORY);
    let mut working = decode(&fs::read_to_string(&path).map_err(|e| io(&path, e))?)?;
    let same_wait = |a: &Entry, b: &Entry| a.snippet == b.snippet && a.class == b.class;
    let mut trusted = baseline.clone();
    for row in &working {
        let Some(index) = trusted.iter().position(|old| same_wait(old, row)) else {
            return Err(error("slop_inventory", "inventory cannot grow"));
        };
        trusted.swap_remove(index);
    }
    let changes = git.changes(base, head)?;
    let (rows, _) = project(git, base, head, &changes, baseline, BTreeMap::new(), true)?;
    for row in &rows {
        let Some(index) = working.iter().position(|old| same_wait(old, row)) else {
            return Err(error(
                "slop_inventory",
                format!("{}:{}: retired fixed delay has returned", row.file, row.line),
            ));
        };
        working.swap_remove(index);
    }
    let mut bytes =
        serde_json::to_vec_pretty(&rows).map_err(|e| error("slop_inventory", e.to_string()))?;
    bytes.push(b'\n');
    atomic_write(&path, &bytes).map_err(|e| io(&path, e))
}
