use super::{event_time, stage_site, text, Snapshot, MINUTE};
use crate::base::Res;
use crate::orch::forensics::{append, json_lines};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) fn estimate(snapshot: &Snapshot) -> (Value, Value) {
    let verified: BTreeSet<_> = snapshot
        .units
        .iter()
        .filter(|u| u.state == "verified")
        .map(|u| u.id.as_str())
        .collect();
    let mut completions = BTreeMap::new();
    for e in &snapshot.events {
        let Some(unit) = e.unit.as_deref().filter(|u| verified.contains(u)) else {
            continue;
        };
        if e.kind != crate::base::events::UNIT_STATE {
            continue;
        }
        match text(&e.data, "state") {
            Some("verified") => {
                completions.entry(unit).or_insert(event_time(e));
            }
            Some(_) => {
                completions.remove(unit);
            }
            None => {}
        }
    }
    let mut batches = BTreeMap::<u64, u64>::new();
    for time in completions.into_values() {
        *batches.entry(time).or_default() += 1;
    }
    let mut samples = Vec::new();
    let mut previous = None;
    for (&end, &count) in &batches {
        if let Some(start) = previous {
            samples.push((end - start, count));
        }
        previous = Some(end);
    }
    let observed = batches
        .first_key_value()
        .zip(batches.last_key_value())
        .filter(|((start, _), (end, _))| start < end)
        .map(|((&start, _), (&end, _))| observed_time(snapshot, start, end));
    let remaining = snapshot.remaining_units as u128;
    let low = samples
        .iter()
        .map(|&(ms, units)| u128::from(ms) * remaining / (u128::from(units) * u128::from(MINUTE)))
        .min();
    let high = samples
        .iter()
        .map(|&(ms, units)| {
            (u128::from(ms) * remaining).div_ceil(u128::from(units) * u128::from(MINUTE))
        })
        .max();
    let range = match (low, high) {
        (Some(low), Some(high)) if samples.len() >= 2 && low < high => {
            match (u64::try_from(low), u64::try_from(high)) {
                (Ok(low), Ok(high)) => json!({"low_min":low, "high_min":high}),
                _ => Value::Null,
            }
        }
        _ => Value::Null,
    };
    let basis = json!({"method":"verified-unit completion cadence","samples":samples.len(),"remaining":snapshot.remaining_units,
        "window_start_ms":batches.keys().next(),"window_end_ms":batches.keys().next_back(),"observed_ms":observed});
    (range, basis)
}

fn category(stage: &str) -> Option<usize> {
    match stage {
        "quota" | "quota_wait" => Some(3),
        "review" | "reviewer" | "review_wait" => Some(2),
        "fix" | "rework" => Some(1),
        "worker" | "writer" | "build" | "test" => Some(0),
        other if stage_site(other).is_some() => Some(0),
        _ => None,
    }
}

fn observed_time(snapshot: &Snapshot, start: u64, end: u64) -> Value {
    let mut changes = BTreeMap::<u64, [i64; 4]>::new();
    let mut interval = |from: u64, to: u64, category: usize| {
        let (from, to) = (from.max(start), to.min(end));
        if from < to {
            changes.entry(from).or_default()[category] += 1;
            changes.entry(to).or_default()[category] -= 1;
        }
    };
    let mut waits = BTreeMap::new();
    for e in &snapshot.events {
        let (Some(id), Some(attempt)) = (text(&e.data, "id"), text(&e.data, "attempt")) else {
            continue;
        };
        let key = (&e.unit, id, attempt);
        match e.kind.as_str() {
            "wait_started" => {
                if let Some(cat) = text(&e.data, "reason")
                    .and_then(category)
                    .or_else(|| text(&e.data, "site").and_then(category))
                {
                    waits.entry(key).or_insert((event_time(e), cat));
                }
            }
            "wait_exit" | "wait_finished" => {
                if let Some((from, cat)) = waits.remove(&key) {
                    interval(from, event_time(e), cat);
                }
            }
            _ => {}
        }
    }
    for (from, cat) in waits.into_values() {
        interval(from, end, cat);
    }
    for row in &snapshot.receipts {
        if row["v"] != 1 || row["kind"] != "open" {
            continue;
        }
        let (Some(attempt), Some(from), Some(cat)) = (
            text(row, "attempt_id"),
            row["claimed_ms"].as_u64(),
            text(row, "role")
                .and_then(category)
                .filter(|c| *c != 0)
                .or_else(|| text(row, "stage").and_then(category)),
        ) else {
            continue;
        };
        let to = snapshot
            .settled
            .get(attempt)
            .and_then(|r| r["ended_ms"].as_u64())
            .unwrap_or(end);
        interval(from, to, cat);
    }
    changes.entry(end).or_default();
    let mut active = [0_i64; 4];
    let mut totals = [0_u64; 5];
    let mut previous = start;
    for (at, delta) in changes {
        let cat = active.iter().position(|n| *n > 0).unwrap_or(4);
        totals[cat] += at - previous;
        for (n, change) in active.iter_mut().zip(delta) {
            *n += change;
        }
        previous = at;
    }
    let [work, rework, review, quota, unattributed] = totals;
    json!({ "work":work, "quota":quota, "rework":rework, "review":review, "unattributed":unattributed })
}

pub(super) fn record(store: &Path, now: u64, eta: &Value, basis: &Value) -> Res<()> {
    let path = store.join("eta-revisions.jsonl");
    let previous = json_lines(&path)?.pop().unwrap_or(Value::Null);
    if previous["eta"] == *eta {
        return Ok(());
    }
    let mut reasons = Vec::new();
    if previous.is_null() {
        reasons.push("first measured completion cadence");
    } else {
        if previous["basis"]["remaining"] != basis["remaining"] {
            reasons.push("remaining unit count changed");
        }
        if previous["basis"]["samples"] != basis["samples"]
            || previous["basis"]["window_end_ms"] != basis["window_end_ms"]
        {
            reasons.push("observed completion cadence changed");
        }
        if reasons.is_empty() {
            reasons.push("verified completion timings revised");
        }
        if eta.is_null() {
            reasons.push("insufficient range of completion timings or no remaining work");
        }
    }
    append(
        &path,
        &json!({"at_ms":now,"previous":previous["eta"],"eta":eta,"basis":basis,"reason":reasons.join(", ")}),
    )
}
