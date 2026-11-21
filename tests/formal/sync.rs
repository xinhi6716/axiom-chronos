//! Covered files, sync commits and re-sync records (SK-36, SK-49). tests/formal/sync.toml
//! holds one record per model; the sync check names each model whose covered files changed
//! after its sync commit, and validate refuses a re-sync record that breaks the outcome-set
//! or edit-scope rules of maintain-formal-verification-skill.

use axiom::base::proc::cmd;
use std::path::Path;

pub const OUTCOMES: [&str; 4] = ["in_sync", "updated", "bug", "blocked"];
pub const VERIFICATION_DIRS: [&str; 2] = ["tests/formal/", "tools/formal/"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub covered: Vec<String>,
    pub sync_commit: String,
    /// The sync commit before this pass, when the pass moved it.
    pub previous_sync: Option<String>,
    /// The commit that carries this re-sync pass.
    pub resync_commit: Option<String>,
    pub outcomes: Vec<String>,
    pub commits_read: Vec<String>,
    /// Property results ("holds" or "breaks") of the run of the check as it was.
    pub as_is: Vec<(String, String)>,
    /// Property results after the update.
    pub rerun: Vec<(String, String)>,
    /// Property results of the broken variant after the update.
    pub broken_rerun: Vec<(String, String)>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Str(String),
    List(Vec<String>),
    Bool(bool),
}

/// One `[[name]]` entry of a TOML file: its keys, and its `[name.sub]` tables in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub fields: Vec<(String, Value)>,
    pub subtables: Vec<(String, Vec<(String, Value)>)>,
}

impl Table {
    pub fn str(&self, key: &str) -> Option<&str> {
        self.fields.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        })
    }

    pub fn list(&self, key: &str) -> Option<&[String]> {
        self.fields.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
            Value::List(l) => Some(l.as_slice()),
            _ => None,
        })
    }
}

/// The `[[name]]` entries of a TOML file, in the subset the formal records use: string,
/// boolean and string-array values on one line, `[[name]]` and `[name.sub]` headers, comments.
pub fn parse_tables(text: &str, name: &str) -> Result<Vec<Table>, String> {
    let mut tables: Vec<Table> = Vec::new();
    let mut section: Option<String> = None;
    let mut inside = false;
    for (n, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim().to_string();
        if line.is_empty() {
            continue;
        }
        let at = |e: String| format!("line {}: {e}", n + 1);
        if let Some(header) = line.strip_prefix("[[").and_then(|l| l.strip_suffix("]]")) {
            inside = header.trim() == name;
            section = None;
            if inside {
                tables.push(Table::default());
            }
        } else if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let sub = header.trim().strip_prefix(name).and_then(|s| s.strip_prefix('.'));
            match (inside, sub) {
                (true, Some(sub)) => {
                    let table = tables.last_mut().ok_or_else(|| at("a subtable before its table".into()))?;
                    table.subtables.push((sub.to_string(), Vec::new()));
                    section = Some(sub.to_string());
                }
                _ => {
                    inside = false;
                    section = None;
                }
            }
        } else if inside {
            let (key, value) = line.split_once('=').ok_or_else(|| at(format!("expected key = value, found {line:?}")))?;
            let key = key.trim().trim_matches('"').to_string();
            let value = parse_value(value.trim()).map_err(at)?;
            let table = tables.last_mut().ok_or_else(|| at("a key before its table".into()))?;
            match (&section, table.subtables.last_mut()) {
                (Some(_), Some((_, fields))) => fields.push((key, value)),
                _ => table.fields.push((key, value)),
            }
        }
    }
    Ok(tables)
}

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            '\\' if quoted && !escaped => {
                escaped = true;
                continue;
            }
            '"' if !escaped => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
        escaped = false;
    }
    line
}

fn parse_string(chars: &mut std::iter::Peekable<std::str::Chars>) -> Result<String, String> {
    if chars.next() != Some('"') {
        return Err("expected a string".into());
    }
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Ok(out),
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                other => return Err(format!("unsupported escape \\{}", other.map(String::from).unwrap_or_default())),
            },
            c => out.push(c),
        }
    }
    Err("unterminated string".into())
}

fn parse_value(text: &str) -> Result<Value, String> {
    match text {
        "true" => return Ok(Value::Bool(true)),
        "false" => return Ok(Value::Bool(false)),
        _ => {}
    }
    let mut chars = text.chars().peekable();
    if text.starts_with('"') {
        let s = parse_string(&mut chars)?;
        return match chars.collect::<String>().trim() {
            "" => Ok(Value::Str(s)),
            rest => Err(format!("unexpected {rest:?} after a string")),
        };
    }
    if chars.next() != Some('[') {
        return Err(format!("unsupported value {text:?}"));
    }
    let mut items = Vec::new();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace() || *c == ',') {
            chars.next();
        }
        match chars.peek() {
            Some(']') => break,
            Some('"') => items.push(parse_string(&mut chars)?),
            _ => return Err(format!("unsupported array {text:?}")),
        }
    }
    Ok(Value::List(items))
}

fn pairs(fields: &[(String, Value)]) -> Vec<(String, String)> {
    fields
        .iter()
        .filter_map(|(k, v)| match v {
            Value::Str(s) => Some((k.clone(), s.clone())),
            _ => None,
        })
        .collect()
}

pub fn parse(text: &str) -> Result<Vec<Record>, String> {
    parse_tables(text, "model")?
        .into_iter()
        .map(|t| {
            let need = |key: &str| t.str(key).map(str::to_string).ok_or_else(|| format!("a model record without {key}"));
            let name = need("name")?;
            let sub = |key: &str| t.subtables.iter().find(|(k, _)| k == key).map(|(_, f)| pairs(f)).unwrap_or_default();
            Ok(Record {
                covered: t.list("covered").map(<[String]>::to_vec).ok_or_else(|| format!("{name} has no covered list"))?,
                sync_commit: need("sync_commit")?,
                previous_sync: t.str("previous_sync").map(str::to_string),
                resync_commit: t.str("resync_commit").map(str::to_string),
                outcomes: t.list("outcomes").map(<[String]>::to_vec).unwrap_or_default(),
                commits_read: t.list("commits_read").map(<[String]>::to_vec).unwrap_or_default(),
                as_is: sub("as_is"),
                rerun: sub("rerun"),
                broken_rerun: sub("broken_rerun"),
                note: t.str("note").map(str::to_string),
                name,
            })
        })
        .collect()
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = cmd("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| format!("git {args:?}: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("git {args:?} did not return UTF-8: {e}"))
}

fn changed(repo: &Path, from: &str, to: &str, covered: &[String]) -> Result<Vec<String>, String> {
    let range = format!("{from}..{to}");
    let mut args = vec!["diff", "--name-only", range.as_str(), "--"];
    args.extend(covered.iter().map(String::as_str));
    Ok(git(repo, &args)?.lines().map(str::to_string).filter(|l| !l.is_empty()).collect())
}

/// Covered files changed between the record's sync commit and HEAD.
pub fn stale(repo: &Path, record: &Record) -> Result<Vec<String>, String> {
    changed(repo, &record.sync_commit, "HEAD", &record.covered)
}

/// Err names every model whose covered files changed after its sync commit.
pub fn check_sync(repo: &Path, records: &[Record]) -> Result<(), String> {
    let mut problems = Vec::new();
    for record in records {
        match stale(repo, record) {
            Ok(files) if files.is_empty() => {}
            Ok(files) => problems.push(format!(
                "{}: covered files changed after sync commit {}: {}; re-sync {} from the code (maintain-formal-verification-skill)",
                record.name,
                record.sync_commit,
                files.join(", "),
                record.name
            )),
            Err(e) => problems.push(format!("{}: {e}", record.name)),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

fn refuse(code: &'static str, message: String) -> Result<(), Refusal> {
    Err(Refusal { code, message })
}

fn result_of<'r>(results: &'r [(String, String)], property: &str) -> Option<&'r str> {
    results.iter().find(|(p, _)| p == property).map(|(_, r)| r.as_str())
}

const LEDGER: &str = "tests/formal/sync.toml";

fn history_error(message: String) -> Refusal { Refusal { code:"sync_history",message } }

fn model_at(repo: &Path, rev: &str, name: &str) -> Result<Option<Record>, Refusal> {
    let entry = git(repo, &["ls-tree", rev, "--", LEDGER]).map_err(history_error)?;
    if entry.is_empty() {
        return Ok(None);
    }
    if !entry.starts_with("100644 blob ") && !entry.starts_with("100755 blob ") {
        return Err(history_error(format!("{rev}:{LEDGER} is not a regular file")));
    }
    let text = git(repo, &["show", &format!("{rev}:{LEDGER}")]).map_err(history_error)?;
    let mut records = parse(&text).map_err(history_error)?.into_iter().filter(|r| r.name == name);
    let model = records.next();
    if records.next().is_some() {
        return Err(history_error(format!("{rev}:{LEDGER} contains multiple records for {name}")));
    }
    Ok(model)
}

/// Follow the parent carrying the sync point through merges. Retain the commit that
/// introduced a new point, even if later ledger edits retained it.
fn previous(repo: &Path, record: &Record) -> Result<Option<(String, Option<String>)>, Refusal> {
    let mut tip = String::from("HEAD");
    let mut advance = None;
    'lineage: loop {
        let revisions = git(repo, &["log", "--first-parent", "--full-history", "--format=%H", &tip, "--", LEDGER])
            .map_err(history_error)?;
        for rev in revisions.lines() {
            let Some(old) = model_at(repo, rev, &record.name)? else { continue };
            if old.sync_commit != record.sync_commit {
                return Ok(Some((old.sync_commit, advance)));
            }
            let lineage = git(repo, &["rev-list", "--parents", "-n", "1", rev]).map_err(history_error)?;
            let parents: Vec<_> = lineage.split_whitespace().skip(1).collect();
            if parents.len() > 1 {
                let mut previous_points = Vec::new();
                for parent in parents {
                    if let Some(incoming) = model_at(repo, parent, &record.name)? {
                        if incoming.sync_commit == old.sync_commit {
                            tip = parent.to_owned();
                            continue 'lineage;
                        }
                        if !previous_points.contains(&incoming.sync_commit) {
                            previous_points.push(incoming.sync_commit);
                        }
                    }
                }
                match previous_points.as_slice() {
                    [point] => return Ok(Some((point.clone(), Some(rev.to_owned())))),
                    [] => {}
                    _ => return Err(history_error(format!("{rev}:{LEDGER} has conflicting sync lineage for {}", record.name))),
                }
            }
            advance = Some(rev.to_owned());
        }
        return Ok(None);
    }
}

fn ancestor(repo: &Path, a: &str, b: &str) -> bool {
    a.len() == 40 && a.bytes().all(|c| c.is_ascii_hexdigit()) && git(repo,&["merge-base","--is-ancestor",a,b]).is_ok()
}

fn complete(results: &[(String,String)], names: &[&str]) -> bool {
    results.len() == names.len() && names.iter().all(|p| matches!(result_of(results,p),Some("holds"|"breaks")))
}

/// SK-36 and SK-49: the outcome set, the edit scope of the re-sync commit, a sync move only
/// with a recorded rerun, updated only with a failing broken-variant rerun, and never a
/// failing property made to pass while no covered product file changed.
pub fn validate(repo: &Path, record: &Record, rules: &[&str]) -> Result<(), Refusal> {
    let name = &record.name;
    if let Some(bad) = record.outcomes.iter().find(|o| !OUTCOMES.contains(&o.as_str())) {
        return refuse("outcome_outside_enum", format!("{name}: outcome {bad:?} is not one of {OUTCOMES:?}"));
    }
    let has = |o: &str| record.outcomes.iter().any(|x| x == o);
    if record.outcomes.is_empty() || ((has("in_sync") || has("blocked")) && record.outcomes.len() > 1) {
        return refuse(
            "outcome_set_invalid",
            format!("{name}: outcomes {:?}; in_sync and blocked stand alone, updated and bug may appear together", record.outcomes),
        );
    }
    if !ancestor(repo, &record.sync_commit,"HEAD") {
        return refuse("sync_commit_unknown", format!("{name}: sync commit {} is not in the repository", record.sync_commit));
    }
    let prior = previous(repo,record)?;
    let base = prior.as_ref().map(|(s,_)| s.as_str());
    if record.previous_sync.as_deref().is_some_and(|p| Some(p) != base) {
        return refuse("previous_sync_mismatch", format!("{name}: previous_sync {:?} disagrees with git history {base:?}", record.previous_sync));
    }
    let advance = prior.as_ref().and_then(|(_,c)| c.as_deref());
    for resync in advance.into_iter().chain(record.resync_commit.as_deref()) {
        if !ancestor(repo,resync,"HEAD") { return refuse("resync_commit_unknown",format!("{name}: re-sync not in history")); }
        let files = git(repo, &["diff", "--name-only", &format!("{resync}^1"), resync]).map_err(|e| Refusal { code: "resync_commit_unknown", message: e })?;
        let outside: Vec<&str> = files
            .lines()
            .filter(|f| !f.is_empty() && !VERIFICATION_DIRS.iter().any(|d| f.starts_with(d)))
            .collect();
        if !outside.is_empty() {
            return refuse(
                "resync_touches_product",
                format!("{name}: re-sync commit {resync} edits {} outside {VERIFICATION_DIRS:?}; a re-sync edits only the verification", outside.join(", ")),
            );
        }
    }
    let broken_fails = complete(&record.broken_rerun,rules) && record.broken_rerun.iter().all(|(_,r)| r == "breaks");
    if !complete(&record.as_is,rules) { return refuse("invalid_as_is", format!("{name}: expected results for {rules:?}")); }
    if base.is_some() && (!complete(&record.rerun,rules) || !broken_fails) {
        return refuse(
            "sync_move_without_rerun",
            format!("{name}: the sync commit moved to {} without a recorded rerun and a failing broken-variant rerun", record.sync_commit),
        );
    }
    if !record.rerun.is_empty() && !complete(&record.rerun,rules) { return refuse("invalid_rerun", format!("{name}: expected results for {rules:?}")); }
    if let Some(base) = base {
        if !ancestor(repo,base,&record.sync_commit) { return refuse("sync_not_descendant",format!("{name}: sync point must advance from {base}")); }
        if has("blocked") { return refuse("blocked_sync_move",format!("{name}: blocked checks cannot advance")); }
        let range = format!("{base}..{}",record.sync_commit);
        let mut args = vec!["rev-list","--full-history",&range,"--"];
        args.extend(record.covered.iter().map(String::as_str));
        let log = git(repo,&args).map_err(history_error)?;
        let mut required: Vec<_> = log.lines().collect();
        let mut supplied: Vec<_> = record.commits_read.iter().map(String::as_str).collect();
        required.sort(); supplied.sort();
        if supplied != required { return refuse("commits_read_mismatch",format!("{name}: covered commits {required:?}, recorded {supplied:?}")); }
    } else if !record.commits_read.is_empty() { return refuse("commits_read_mismatch",format!("{name}: no sync advance in history")); }
    if has("updated") && !has("bug") && !broken_fails {
        return refuse(
            "updated_without_broken_rerun",
            format!("{name}: an updated check must be shown failing on its broken variant again"),
        );
    }
    let weakened: Vec<&str> = record
        .as_is
        .iter()
        .filter(|(p, r)| r == "breaks" && result_of(&record.rerun, p) == Some("holds"))
        .map(|(p, _)| p.as_str())
        .collect();
    if !weakened.is_empty() {
        let base = base.unwrap_or(&record.sync_commit);
        let head = record.resync_commit.as_deref().unwrap_or("HEAD");
        let product = changed(repo, base, head, &record.covered).map_err(|e| Refusal { code: "sync_commit_unknown", message: e })?;
        if product.is_empty() {
            return refuse(
                "property_weakened",
                format!(
                    "{name}: {} failed as it was and passes after the re-sync while no covered product file changed; report the failure, never weaken the check",
                    weakened.join(", ")
                ),
            );
        }
    }
    if !has("blocked") {
        let latest = if record.rerun.is_empty() {
            &record.as_is
        } else {
            &record.rerun
        };
        let failed = latest.iter().any(|(_, result)| result == "breaks");
        if has("bug") != failed {
            return refuse(
                "outcome_result_mismatch",
                format!("{name}: outcomes {:?} disagree with the latest results {latest:?}", record.outcomes),
            );
        }
    }
    Ok(())
}
