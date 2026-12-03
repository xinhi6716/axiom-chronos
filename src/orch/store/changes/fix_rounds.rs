use super::*;
use crate::{
    base::events,
    orch::{evidence, FIXES_KIND},
};

pub(super) const MAX_FIX_ROUNDS: usize = 2;

pub(super) fn rounds(store: &Path, old: &str, rows: &[Unit]) -> Res<(Vec<String>, Option<String>)> {
    let mut log = None;
    let mut rounds = Vec::new();
    for unit in rows.iter().filter(|u| standing_unit(rows, u).is_some_and(|end| end.id == old)) {
        let records = evidence(store, &unit.id)?;
        if !records.iter().any(|row| row.kind == FIXES_KIND) {
            continue;
        }
        let implemented = if records.iter().any(|row| row.kind == "run") {
            true
        } else {
            let log = event_log(store, &mut log)?;
            let mut starts = log.iter().filter(|event| {
                event.kind == events::WORKER_STARTED && event.unit.as_deref() == Some(&unit.id)
            }).filter_map(|event| event.data["attempt"].as_str()).peekable();
            if starts.peek().is_none() {
                false
            } else {
                // Older bridges could start a check-only worker before detecting missing RED.
                // A matrix unit only reached implementation with its own original-base evidence.
                let matrix = crate::orch::brief_gate::matrix_rows(&brief_for_row(unit)?);
                starts.any(|attempt| matrix.iter().all(|entry| {
                    let kind = if entry.kind.needs_red() { "red" } else { entry.kind.as_str() };
                    let command = format!("{attempt}|{}|{}", entry.id, entry.command);
                    records.iter().any(|record| record.kind == kind && record.command == command)
                }))
            }
        };
        if implemented {
            rounds.push(unit.id.clone());
        }
    }
    let grant = if rounds.len() >= MAX_FIX_ROUNDS {
        grant_for(store, old, event_log(store, &mut log)?)?
    } else {
        None
    };
    Ok((rounds, grant))
}

fn event_log<'a>(store: &Path, log: &'a mut Option<Vec<events::Event>>) -> Res<&'a [events::Event]> {
    if log.is_none() {
        *log = Some(events::read_events(store, 0)?);
    }
    Ok(log.as_deref().unwrap())
}

fn grant_for(store: &Path, unit: &str, log: &[events::Event]) -> Res<Option<String>> {
    let automated = log.iter().rfind(|event| {
        event.kind == "adjudication" && event.data["case"] == "fix_rounds"
            && event.data["subject"] == unit && event.data.get("selfcheck_sha256").is_none()
    });
    let premise = match crate::orch::premise::standing_receipt(store, unit) {
        Ok(receipt) if receipt.unit == unit => receipt.binding(),
        Ok(_) => return Ok(None),
        Err(error) if matches!(error.kind.as_str(), "premise_check" | "not_found") => return Ok(None),
        Err(error) => return Err(error),
    };
    let ruling = events::fix_rounds_request(log, unit, &premise).or(automated);
    let Some(ruling) = ruling.filter(|event| event.data["decision"] == "grant_fix"
        && event.data["premise"] == premise) else { return Ok(None) };
    let id = &ruling.data["id"];
    if log.iter().any(|event| event.kind == "adjudication_overturned" && event.data["id"] == *id) {
        return Ok(None);
    }
    Ok(id.as_str().map(str::to_owned))
}
