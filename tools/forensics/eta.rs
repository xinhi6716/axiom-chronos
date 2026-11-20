use super::{event_time, text, Snapshot, MINUTE};
use crate::base::Res;
use crate::orch::forensics::{append, json_lines};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) fn estimate(snapshot: &Snapshot, now: u64) -> (Value, Value) {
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
    let anchor = batches.keys().next_back().copied();
    let finish = match (anchor, low, high) {
        (Some(anchor), Some(low), Some(high)) if samples.len() >= 2 && low < high => {
            let at = |minutes: u128| {
                u64::try_from(minutes)
                    .ok()?
                    .checked_mul(MINUTE)?
                    .checked_add(anchor)
            };
            at(low).zip(at(high))
        }
        _ => None,
    };
    let expired = finish.is_some_and(|(_, latest)| now >= latest);
    let range = match finish {
        Some((earliest, latest)) if !expired => json!({
            "low_min": earliest.saturating_sub(now) / MINUTE,
            "high_min": latest.saturating_sub(now).div_ceil(MINUTE),
        }),
        _ => Value::Null,
    };
    let basis = json!({
        "method":"verified-unit completion cadence", "samples":samples.len(), "remaining":snapshot.remaining_units,
        "window_start_ms":batches.keys().next(), "window_end_ms":anchor, "observed_ms":observed,
        "finish_window_ms":finish.map(|(low,high)| json!({"low":low,"high":high})), "expired":expired,
    });
    (range, basis)
}

fn category(stage: &str) -> Option<usize> {
    match stage {
        "quota" | "quota_wait" => Some(3),
        "review" | "reviewer" | "review_wait" => Some(2),
        "fix" | "rework" => Some(1),
        "codex" | "worker" | "writer" | "build" | "test" | "build_test" | "verify" | "accept" => {
            Some(0)
        }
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

pub(super) fn record(store: &Path, now: u64, eta: &Value, basis: &Value) -> Res<Value> {
    let path = store.join("eta-revisions.jsonl");
    let previous = json_lines(&path)?.pop().unwrap_or(Value::Null);
    if previous["eta"].is_null() == eta.is_null()
        && (eta.is_null() || previous["basis"]["finish_window_ms"] == basis["finish_window_ms"])
    {
        return Ok(previous);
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
        if basis["expired"] == true {
            reasons.push("upper estimate elapsed without a new verified unit");
        } else if eta.is_null() {
            reasons.push("no measured range for the remaining work");
        }
        if reasons.is_empty() {
            reasons.push("verified completion timings revised");
        }
    }
    let revision = json!({"at_ms":now,"previous":previous["eta"],"previous_finish_ms":previous["basis"]["finish_window_ms"],"eta":eta,"basis":basis,"reason":reasons.join(", ")});
    append(&path, &revision)?;
    Ok(revision)
}

fn duration(ms: u64) -> String {
    if ms % MINUTE == 0 {
        format!("{} min", ms / MINUTE)
    } else if ms % 1000 == 0 {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

pub(super) fn summary(eta: &Value, basis: &Value, revision: &Value) -> String {
    let mut out = String::new();
    if !eta.is_null() {
        out.push_str(&format!(
            " Estimated time remaining is {}–{} min, based on {} observed completion intervals.",
            eta["low_min"], eta["high_min"], basis["samples"]
        ));
    } else if basis["expired"] == true {
        out.push_str(
            " The previous finish window has elapsed. A new estimate needs a verified completion.",
        );
    }
    if let Some(times) = basis["observed_ms"].as_object() {
        let parts: Vec<_> = [
            ("work", "work"),
            ("quota", "quota wait"),
            ("rework", "rework"),
            ("review", "review"),
            ("unattributed", "unattributed"),
        ]
        .iter()
        .filter_map(|(key, label)| {
            times
                .get(*key)?
                .as_u64()
                .map(|ms| format!("{label} {}", duration(ms)))
        })
        .collect();
        out.push_str(&format!(
            " The measured window included {}.",
            parts.join(", ")
        ));
    }
    if let (Some(low), Some(high), Some(reason)) = (
        revision["previous"]["low_min"].as_u64(),
        revision["previous"]["high_min"].as_u64(),
        revision["reason"].as_str(),
    ) {
        out.push_str(&format!(
            " The previous estimate was {low}–{high} min. It changed because {reason}."
        ));
    }
    out
}
