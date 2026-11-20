use super::{answers, gates, hillclimb, records::*, Playbook};
use crate::base::{Failure, Res};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

type Fields = BTreeMap<String, String>;

pub fn resolved_reply(store: &Path) -> Res<Vec<(&'static str, String)>> {
    resolve_with_lint(store, crate::prose::against_digest)
}

fn resolve_with_lint(
    store: &Path,
    against_digest: fn(&str, &str) -> Vec<crate::prose::Hit>,
) -> Res<Vec<(&'static str, String)>> {
    let goal = Goal::load(store)?;
    let entry = goal.entry()?;
    if entry.fields.is_empty() {
        return Ok(vec![]);
    }
    let mut evidence: Fields = record(store, "reply-evidence.json")?.unwrap_or_default();
    evidence.retain(|key, _| !engine_only(entry.playbook, key));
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
            if against_digest(&format!("{prior}\n{key}: {text}"), &digest).is_empty() {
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
        Playbook::VisualParity => matches!(key, "components" | "component_diffs" | "baseline_harness"),
        Playbook::Prototype => matches!(key, "scratch_path" | "throwaway"),
        _ => false,
    }
}

#[derive(Deserialize)]
struct AutonomousRun {
    iterations: usize,
    landed: Vec<String>,
    discarded: Vec<String>,
    predicate_state: String,
}

fn changes(items: &[String]) -> String {
    if items.is_empty() {
        "None".into()
    } else {
        items.join("\n")
    }
}

fn derive(store: &Path, goal: &Goal, p: Playbook, fields: &mut Fields) -> Res<()> {
    let mut put = |key: &str, value: String| {
        fields.insert(key.into(), value);
    };
    match p {
        Playbook::BugFix => {
            if let Some(cause) = read(&store.join("grounding/root-cause.md"))? {
                put("root_cause", cause);
            }
            if store.join("evidence.jsonl").is_file() {
                let unit = record(store, "unit.json")?.unwrap_or_default();
                let (red, green) = red_pair(store, &unit)?;
                put("red_output", red.output);
                if let Some(green) = green {
                    put("green_output", green.output);
                }
            }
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
            if let Some(run) = record::<AutonomousRun>(store, "autonomous-run.json")? {
                put("iterations", run.iterations.to_string());
                put("landed", changes(&run.landed));
                put("discarded", changes(&run.discarded));
                put("predicate_state", run.predicate_state);
            }
        }
        Playbook::Hillclimb if store.join("hillclimb.json").is_file() => {
            let summary = hillclimb::audit(store, &Unit::default(), hillclimb::Stage::Close)?;
            for (key, value) in summary.fields() {
                put(key, value);
            }
            if present(&store.join("decision.tsv")) {
                put("decision_log", "decision.tsv".into());
            }
        }
        Playbook::PerfIssue => {
            let pair = if store.join("bench/results.json").is_file() {
                gates::bench(store)?.paired()
            } else {
                None
            };
            let (baseline, after, delta) = pair.ok_or_else(|| Failure::new(
                "missing_reply_field",
                "baseline, post_fix, delta and artifact_path require paired measurements in bench/results.json",
            ))?;
            put("baseline", baseline);
            put("post_fix", after);
            put("delta", delta);
            put("artifact_path", "bench/results.json".into());
        }
        Playbook::Investigation | Playbook::RuntimeForensics | Playbook::TraceForensics
            if store.join("answer.json").is_file() =>
        {
            for (key, value) in answers::validate(store, goal, p)?.fields(p)? {
                put(key, value);
            }
        }
        Playbook::Refactoring => {
            if store.join("refactor-baseline.json").is_file()
                && store.join("evidence.jsonl").is_file()
            {
                let unit = record(store, "unit.json")?.unwrap_or_default();
                let baseline = gates::refactor_baseline(store, &unit)?;
                let proof = gates::parity(store, &unit, true)?;
                put("pin", baseline.pin);
                put("equivalence", format!("{} passed on {}", proof.command, proof.commit));
                put("no_new_behavior", "The characterization pin held.".into());
            }
            if store.join("reader-load.json").is_file() {
                put("reader_load_delta", gates::reader_load(store)?.report());
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn narrator_lint_hit_refuses_the_field_and_clean_text_passes() {
        let s = tempfile::tempdir().unwrap();
        let p = s.path();
        fs::write(p.join("goal.json"), r#"{"playbook":"authoring-a-skill"}"#).unwrap();
        fs::write(
            p.join("reply-evidence.json"),
            r#"{"summary":"built a skill"}"#,
        )
        .unwrap();
        fs::write(p.join("skill-validation.md"), "validated").unwrap();
        fs::write(p.join("reply-digest.md"), "fixture digest").unwrap();
        let narrator = p.join("reply-narrator.json");
        fs::write(&narrator, r#"{"design_decisions":"unsupported claim"}"#).unwrap();
        let lint = |text: &str, digest: &str| {
            assert_eq!(digest, "fixture digest", "lint uses the goal's digest");
            assert!(
                text.starts_with("summary: built a skill\ndesign_decisions: "),
                "lint sees the preceding evidence and current field together"
            );
            if text.ends_with("unsupported claim") {
                vec![crate::prose::Hit {
                    rule: "unsupported".into(),
                    line: 2,
                    excerpt: "unsupported claim".into(),
                }]
            } else {
                Vec::new()
            }
        };
        let reply = resolve_with_lint(p, lint);
        assert_eq!(
            reply.as_ref().err().map(|e| e.kind.as_str()),
            Some("reply_prose_refused"),
            "a lint hit must refuse the narrator field: {reply:?}"
        );
        assert!(reply.unwrap_err().message.contains("design_decisions"));
        fs::write(narrator, r#"{"design_decisions":"use the fixture"}"#).unwrap();
        let reply = resolve_with_lint(p, lint).unwrap();
        assert!(
            reply.contains(&("design_decisions", "use the fixture".into())),
            "a clean narrator field is included in the reply"
        );
    }
}
