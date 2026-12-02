//! The step journal: one rule for whether a playbook step is resolved, shared by the engine's
//! goal-close gate and the library audit (AM-2026-12-01-250).
use super::{catalog, parse, source, Entry, Playbook, Step};
use crate::base::{self, Failure, Res};
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path};

pub const FILE: &str = "step-journal.json";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Row {
    pub step: String,
    /// `done` or `skip: <reason>`.
    pub state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub evidence: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ts: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub playbook: String,
}

/// What a coordinator records for one step.
pub enum Outcome {
    Done(String),
    Skip(String),
}

pub(super) enum Resolution {
    Done,
    Skipped,
}

fn unresolved(message: impl Into<String>) -> Failure {
    Failure::new("unresolved_step", message)
}

/// The one resolution rule: a row is `done`, or `skip: <reason>` with a reason. Feature
/// `implement` is mandatory in every mode (Pstack feature.md: no skip-with-reason escape).
pub(super) fn resolution(entry: &Entry, step: &Step, row: &Row) -> Res<Resolution> {
    if row.state == "done" {
        return Ok(Resolution::Done);
    }
    if entry.playbook == Playbook::Feature && step.id == "implement" {
        return Err(unresolved("feature implementation cannot be skipped"));
    }
    match row.state.strip_prefix("skip:") {
        Some(reason) if !reason.trim().is_empty() => Ok(Resolution::Skipped),
        _ => Err(unresolved(format!("{} must be done or skip: <reason>", step.id))),
    }
}

/// The catalog entry for a recorded playbook id: None when the id names no playbook, and an
/// explicit error when a known playbook's vendored text does not parse.
pub fn routed(id: &str) -> Res<Option<&'static Entry>> {
    parse(id).map(catalog::entry).transpose()
}

/// The vendored text a coordinator is shown for a step: the step line, and for figure-it-out
/// the body of its section up to the next heading or the Reply contract.
pub fn shown(entry: &Entry, step: &Step) -> String {
    let mut text = step.text.to_owned();
    if entry.playbook == Playbook::FigureItOut {
        let lines: Vec<&str> = source(entry.playbook).1.lines().collect();
        if let Some(at) = lines.iter().position(|line| *line == step.text) {
            let body: Vec<&str> = lines[at + 1..]
                .iter()
                .take_while(|l| !l.starts_with("## ") && !l.starts_with("**Reply:**"))
                .copied()
                .collect();
            let body = body.join("\n");
            if !body.trim().is_empty() {
                text.push('\n');
                text.push_str(body.trim());
            }
        }
    }
    text
}

pub fn read(store: &Path) -> Res<Vec<Row>> {
    let path = store.join(FILE);
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| {
            Failure::new(
                "invalid_playbook_record",
                format!("{} does not parse ({e}); record the steps again with the goal tool steps, which replaces it", path.display()),
            )
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(Failure::new("playbook_io", format!("{}: {e}", path.display()))),
    }
}

/// The steps of `entry` that no row of this playbook resolves, in catalog order.
pub fn unrecorded<'a>(entry: &'a Entry, rows: &[Row]) -> Vec<&'a Step> {
    let id = super::id(entry.playbook);
    entry
        .steps
        .iter()
        .filter(|step| {
            !rows.iter().any(|row| {
                row.playbook == id
                    && row.step == step.id
                    && (row.state != "done" || !row.evidence.trim().is_empty())
                    && resolution(entry, step, row).is_ok()
            })
        })
        .collect()
}

/// Resolution only: every step of the routed entry is done with a pointer or skipped with a
/// reason. The per-step artifact gates stay library-only (3.1).
pub fn check(store: &Path, entry: &Entry, session: &str) -> Res<()> {
    let rows = read(store)?;
    let missing = unrecorded(entry, &rows);
    if missing.is_empty() {
        return Ok(());
    }
    let id = super::id(entry.playbook);
    let mut message = format!("{id}: {} playbook steps are not recorded.", missing.len());
    for step in &missing {
        message.push_str(&format!("\n- {}: {}", step.id, one_line(step.text)));
    }
    let first = missing[0].id;
    message.push_str(&format!(
        "\nRecord each with the bridge goal tool, then close again: {{\"session\":\"{session}\",\"steps\":[{{\"id\":\"{first}\",\"done\":\"<evidence pointer>\"}}]}} or {{\"id\":\"{first}\",\"skip\":\"<reason>\"}}."
    ));
    Err(unresolved(message))
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn find_step<'a>(entry: &'a Entry, id: &str) -> Res<&'a Step> {
    let found = id
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|n| entry.steps.get(n))
        .or_else(|| entry.steps.iter().find(|s| s.id.eq_ignore_ascii_case(id.trim())));
    found.ok_or_else(|| {
        let ids: Vec<_> = entry.steps.iter().map(|s| s.id).collect();
        Failure::new(
            "invalid_argument",
            format!("{}: unknown step {id:?}; the steps are {}", super::id(entry.playbook), ids.join(", ")),
        )
    })
}

/// The rows written by one record call: (step, row) in catalog order.
pub struct Recorded {
    pub rows: Vec<(&'static Step, Row)>,
    /// Where an unparsable journal was moved before this record replaced it.
    pub replaced: Option<String>,
}

/// Validates every item first, then merges by step (last write wins) and writes the journal
/// atomically, one row per recorded step of this playbook in catalog order, after the rows
/// of any playbook the wish was routed to before.
pub fn record(store: &Path, entry: &'static Entry, items: &[(String, Outcome)]) -> Res<Recorded> {
    if items.is_empty() {
        return Err(Failure::new("invalid_argument", "steps needs at least one {id, done|skip} item"));
    }
    let id = super::id(entry.playbook);
    let ts = base::now_iso();
    let mut fresh = Vec::<(&'static Step, Row)>::new();
    for (name, outcome) in items {
        let step = find_step(entry, name)?;
        let (state, evidence) = match outcome {
            Outcome::Done(pointer) => ("done".to_owned(), one_line(pointer)),
            Outcome::Skip(reason) => (format!("skip: {}", one_line(reason)), String::new()),
        };
        if state == "done" && evidence.is_empty() {
            return Err(Failure::new("invalid_argument", format!("{}: done needs an evidence pointer", step.id)));
        }
        let row = Row { step: step.id.into(), state, evidence, ts: ts.clone(), playbook: id.into() };
        if let Err(e) = resolution(entry, step, &row) {
            return Err(Failure::new("invalid_argument", format!("{}: {}", step.id, e.message)));
        }
        fresh.retain(|(s, _)| s.id != step.id);
        fresh.push((step, row));
    }
    let (rows, replaced) = match read(store) {
        Ok(rows) => (rows, None),
        Err(e) if e.kind == "invalid_playbook_record" => {
            let aside = store.join(format!("{FILE}.corrupt-{}", ts.replace([':', '.'], "-")));
            fs::rename(store.join(FILE), &aside)
                .map_err(|e| Failure::new("playbook_io", format!("{}: {e}", aside.display())))?;
            (vec![], Some(aside.display().to_string()))
        }
        Err(e) => return Err(e),
    };
    // Another playbook's rows stay, ahead of this one's, so a re-routed wish keeps its record.
    let earlier = rows.iter().filter(|r| r.playbook != id).cloned();
    let current = entry.steps.iter().filter_map(|step| {
        fresh
            .iter()
            .find(|(s, _)| s.id == step.id)
            .map(|(_, row)| row.clone())
            .or_else(|| rows.iter().find(|r| r.playbook == id && r.step == step.id).cloned())
    });
    let journal: Vec<Row> = earlier.chain(current).collect();
    let bytes = serde_json::to_vec_pretty(&journal)
        .map_err(|e| Failure::new("invalid_playbook_record", e.to_string()))?;
    fs::create_dir_all(store).map_err(|e| Failure::new("playbook_io", e.to_string()))?;
    base::atomic_write(&store.join(FILE), &bytes)
        .map_err(|e| Failure::new("playbook_io", format!("{}: {e}", store.join(FILE).display())))?;
    fresh.sort_by_key(|(s, _)| entry.steps.iter().position(|x| x.id == s.id));
    Ok(Recorded { rows: fresh, replaced })
}
