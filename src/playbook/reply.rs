use super::{answers, gates, hillclimb, records::*, Playbook};
use crate::base::{Failure, Res};
use std::{collections::BTreeMap, path::Path};

type Fields = BTreeMap<String, String>;

pub fn check_reply(store: &Path) -> Res<()> {
    resolved_reply(store).map(|_| ())
}

pub fn resolved_reply(store: &Path) -> Res<Vec<(&'static str, String)>> {
    let goal = Goal::load(store)?;
    let entry = goal.entry()?;
    if entry.fields.is_empty() {
        return Ok(vec![]);
    }
    let mut evidence: Fields = record(store, "reply-evidence.json")?.unwrap_or_default();
    derive(store, &goal, entry.playbook, &mut evidence)?;
    let narrator: Fields = record(store, "reply-narrator.json")?.unwrap_or_default();
    let digest = read(&store.join("reply-digest.md"))?.unwrap_or_default();
    let mut result = Vec::new();
    for &key in &entry.fields {
        if let Some(text) = evidence.remove(key).filter(|s| nonempty(s)) {
            result.push((key, text));
        } else if let Some(text) = narrator
            .get(key)
            .filter(|s| nonempty(s) && nonempty(&digest) && !engine_only(entry.playbook, key))
        {
            let prior = result
                .iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join("\n");
            if crate::prose::against_digest(&format!("{prior}\n{key}: {text}"), &digest).is_empty()
            {
                result.push((key, text.clone()));
            } else {
                return Err(Failure::new(
                    "reply_prose_refused",
                    format!("narrator field {key} failed prose lint against the digest"),
                ));
            }
        } else {
            return Err(Failure::new(
                "missing_reply_field",
                format!("{}: missing {key}", super::id(entry.playbook)),
            ));
        }
    }
    Ok(result)
}

fn engine_only(p: Playbook, key: &str) -> bool {
    match p {
        Playbook::Investigation
        | Playbook::RuntimeForensics
        | Playbook::TraceForensics
        | Playbook::PerfIssue => true,
        Playbook::AuthoringASkill => key == "validation_notes",
        Playbook::BugFix => matches!(key, "root_cause" | "red_output" | "green_output"),
        Playbook::Hillclimb => key != "next_idea",
        Playbook::AutonomousRun => matches!(
            key,
            "exit_condition" | "iterations" | "landed" | "discarded" | "predicate_state"
        ),
        Playbook::Refactoring => matches!(
            key,
            "pin" | "equivalence" | "reader_load_delta" | "no_new_behavior"
        ),
        Playbook::VisualParity => matches!(key, "component_diffs" | "baseline_harness"),
        Playbook::Prototype => matches!(key, "scratch_path" | "throwaway"),
        _ => false,
    }
}

fn derive(store: &Path, goal: &Goal, p: Playbook, fields: &mut Fields) -> Res<()> {
    let mut put = |key: &str, value: String| {
        fields.insert(key.into(), value);
    };
    match p {
        Playbook::BugFix if store.join("evidence.jsonl").is_file() => {
            let unit = record(store, "unit.json")?.unwrap_or_default();
            let (red, green) = red_pair(store, &unit)?;
            put("red_output", red.output);
            put("green_output", green.map(|e| e.output).unwrap_or_default());
        }
        Playbook::AuthoringASkill => {
            if let Some(validation) = read(&store.join("skill-validation.md"))? {
                put("validation_notes", validation);
            }
        }
        Playbook::AutonomousRun => {
            if let Some(done) = super::intake::intake(&goal.wish).done {
                put("exit_condition", done);
            }
        }
        Playbook::Hillclimb if store.join("hillclimb.json").is_file() => {
            let summary = hillclimb::audit(store, &Unit::default(), false, true)?;
            for (key, value) in summary.fields() {
                put(key, value);
            }
            if store.join("decision.tsv").is_file() {
                put("decision_log", "decision.tsv".into());
            }
        }
        Playbook::PerfIssue if store.join("bench/results.json").is_file() => {
            if let Some((baseline, after, delta)) = gates::bench(store)?.paired() {
                put("baseline", baseline);
                put("post_fix", after);
                put("delta", delta);
                put("artifact_path", "bench/results.json".into());
            }
        }
        Playbook::Investigation | Playbook::RuntimeForensics | Playbook::TraceForensics
            if store.join("answer.json").is_file() =>
        {
            for (key, value) in answers::validate(store, goal, p)?.fields(p)? {
                put(key, value);
            }
        }
        Playbook::Refactoring if store.join("reader-load.json").is_file() => {
            put("reader_load_delta", gates::reader_load(store)?.report());
        }
        Playbook::VisualParity if store.join("visual-parity.json").is_file() => {
            let record = gates::visual_diff(store)?;
            let diffs = record
                .components
                .iter()
                .map(|(component, row)| {
                    format!("{component}: {} px", row.pixel_diff.unwrap_or_default())
                })
                .collect::<Vec<_>>();
            put(
                "components",
                record
                    .components
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            put("component_diffs", diffs.join("\n"));
            put("baseline_harness", record.harness);
        }
        Playbook::Prototype if store.join("prototype.json").is_file() => {
            put("scratch_path", gates::scratch(store)?.scratch_path);
            put(
                "throwaway",
                "The prototype is throwaway; it is not production code.".into(),
            );
        }
        _ => {}
    }
    Ok(())
}
