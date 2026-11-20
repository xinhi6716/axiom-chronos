use super::{
    ast::{self, Class, Delay, Index},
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
const INITIAL_BACKOFFS: &[(&str, usize)] = &[
    ("src/base/mod.rs", 252),
    ("src/desktop/data/outbox.rs", 81),
    ("src/orch/store.rs", 666),
    ("src/orch/store.rs", 1255),
    ("src/orch/store.rs", 1268),
    ("src/paper/http.rs", 191),
    ("src/setup/mod.rs", 216),
    ("src/setup/mod.rs", 563),
    ("src/storage/archive.rs", 143),
    ("src/storage/ledger.rs", 248),
    ("src/storage/preflight.rs", 384),
];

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

pub(super) fn validate_change(git: &Git<'_>, base: &str, head: &str) -> Res<()> {
    if base == head
        || git
            .text(&[
                "diff",
                "--name-only",
                "--no-renames",
                base,
                head,
                "--",
                INVENTORY,
            ])?
            .is_empty()
    {
        return Ok(());
    }
    let next = at(git, head)?.ok_or_else(|| {
        error(
            "slop_inventory",
            format!("{INVENTORY}: retain an empty inventory when all sites are removed"),
        )
    })?;
    let previous = match at(git, base)? {
        Some(rows) => rows,
        None if base == INITIAL_REVISION => initial_sites(git, base)?,
        None => {
            return Err(error(
                "slop_inventory",
                format!("{INVENTORY}: missing trusted inventory"),
            ))
        }
    };
    retired(previous, &next).map(|_| ())
}

pub(super) fn added<'a>(
    current: &'a [Delay],
    old: &[Delay],
    change: &Change,
) -> Res<Vec<&'a Delay>> {
    let mut available = BTreeMap::<&str, usize>::new();
    for row in old.iter().filter(|row| row.file == change.path) {
        let count = available.entry(&row.snippet).or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| error("slop_inventory", "inventory count overflow"))?;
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

fn preserve(current: Vec<Delay>, mut old: Vec<Delay>, retired: &[Delay]) -> Res<Vec<Delay>> {
    let mut kept = Vec::new();
    for site in current {
        if let Some(index) = old
            .iter()
            .position(|row| row.file == site.file && row.snippet == site.snippet)
        {
            let mut row = old.swap_remove(index);
            row.line = site.line;
            kept.push(row);
        } else if retired
            .iter()
            .any(|row| row.file == site.file && row.snippet == site.snippet)
        {
            return Err(error(
                "slop_inventory",
                format!(
                    "{}:{}: retired fixed delay has returned",
                    site.file, site.line
                ),
            ));
        }
    }
    Ok(kept)
}

fn same_site(a: &Delay, b: &Delay) -> bool {
    a.file == b.file && a.snippet == b.snippet && a.class == b.class
}

fn retired(mut previous: Vec<Delay>, next: &[Delay]) -> Res<Vec<Delay>> {
    for row in next {
        let Some(index) = previous.iter().position(|old| same_site(old, row)) else {
            return Err(error(
                "slop_inventory",
                format!("{INVENTORY}: inventory cannot grow"),
            ));
        };
        previous.swap_remove(index);
    }
    Ok(previous)
}

fn initial_sites(git: &Git<'_>, rev: &str) -> Res<Vec<Delay>> {
    let mut sources = BTreeMap::new();
    let mut parsed = BTreeMap::new();
    for file in git
        .paths(rev, "src")?
        .into_iter()
        .filter(|p| p.ends_with(".rs"))
    {
        let source = git.blob(rev, &file)?;
        parsed.insert(file.clone(), ast::parse(&file, &source)?);
        sources.insert(file, source);
    }
    let mut index = Index::new(parsed.keys().map(String::as_str), parsed.get("src/lib.rs"));
    index.resolve_files(&parsed);
    let mut rows = Vec::new();
    for (file, ast) in &parsed {
        if S05.exempts(file) {
            continue;
        }
        let mut delays = ast::scan(file, &sources[file], ast, None)?.delays;
        for site in &mut delays {
            if index.is_test_file(file) {
                site.class = Class::TestOnly;
            } else if INITIAL_BACKOFFS.contains(&(file.as_str(), site.line)) {
                site.class = Class::RetryBackoff;
            }
        }
        rows.extend(delays);
    }
    Ok(rows)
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
            initial_sites(git, head)?
        }
        (Some(baseline), Some(working)) => {
            if git.revision("HEAD")? != head {
                return Err(error(
                    "slop_inventory",
                    "--ratchet requires the checked-out HEAD",
                ));
            }
            let retired = retired(baseline, &working)?;
            let present: BTreeSet<_> = git.paths(head, "")?.into_iter().collect();
            let paths: BTreeSet<_> = working
                .iter()
                .chain(&retired)
                .map(|row| row.file.as_str())
                .collect();
            let mut all = Vec::new();
            for file in paths.into_iter().filter(|file| present.contains(*file)) {
                all.extend(sites(git, head, file)?);
            }
            preserve(all, working, &retired)?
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
