use super::{
    intake::motivation,
    parse,
    records::{ensure, nonempty, present, required, under, Goal},
    Playbook,
};
use crate::base::{Failure, Res};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Answer {
    artifact: String,
    format: String,
    finding: String,
    signal: String,
    follow_up: Option<String>,
    entries: Vec<Entry>,
    sections: Vec<Section>,
    recommendation: String,
    tradeoffs: Vec<Tradeoff>,
    verdict: String,
    reasons: String,
    premise_check: String,
    hypotheses: Vec<Hypothesis>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Entry {
    location: String,
    symbols_absent: bool,
    status: String,
    proof: String,
    paired_capture: String,
    fault_injection: String,
}

#[derive(Deserialize)]
struct Section {
    heading: String,
    text: String,
}

#[derive(Deserialize)]
struct Tradeoff {
    alternative: String,
    benefit: String,
    cost: String,
}

#[derive(Deserialize)]
struct Hypothesis {
    claim: String,
    confidence: String,
}

fn line_location(s: &str) -> bool {
    s.rsplit_once(':')
        .is_some_and(|(file, line)| nonempty(file) && line.parse::<usize>().is_ok_and(|n| n > 0))
}

pub(super) fn validate(store: &Path, goal: &Goal, playbook: Playbook) -> Res<Answer> {
    let forensics = matches!(
        playbook,
        Playbook::TraceForensics | Playbook::RuntimeForensics
    );
    let answer: Answer = required(
        store,
        "answer.json",
        if forensics {
            "artifact_required"
        } else {
            "answer_required"
        },
    )?;
    let artifact = if forensics {
        let artifact = under(store, &answer.artifact)
            .filter(|path| present(path))
            .ok_or_else(|| {
                Failure::new(
                    "artifact_required",
                    "a diagnosis must cite an existing artifact in the store",
                )
            })?;
        ensure(
            nonempty(&answer.finding)
                && (playbook != Playbook::TraceForensics || nonempty(&answer.format)),
            "answer_required",
            "record the reduced finding and trace format",
        )?;
        Some(artifact)
    } else {
        super::gates::grounding(store, &[])?;
        if motivation(&goal.wish) {
            super::gates::why(store)?;
        }
        let how = [
            "Overview",
            "Key Concepts",
            "How It Works",
            "Where Things Live",
            "Gotchas",
        ];
        let how_shaped = answer.sections.len() == how.len()
            && answer
                .sections
                .iter()
                .zip(how)
                .all(|(s, h)| s.heading == h && nonempty(&s.text));
        ensure(
            how_shaped || answer.has_comparison(),
            "answer_shape",
            "use the five investigation sections in order or a recommendation with tradeoffs",
        )?;
        ensure(
            [&answer.verdict, &answer.reasons, &answer.premise_check]
                .into_iter()
                .all(|s| nonempty(s)),
            "verdict_required",
            "answer needs a verdict, reasons and a premise check",
        )?;
        ensure(
            !answer.hypotheses.is_empty()
                && answer
                    .hypotheses
                    .iter()
                    .all(|h| nonempty(&h.claim) && nonempty(&h.confidence)),
            "hypotheses_required",
            "record hypotheses with confidence",
        )?;
        None
    };
    ensure(
        !answer.entries.is_empty(),
        "evidence_required",
        "cite the evidence used in the answer",
    )?;
    for entry in &answer.entries {
        ensure(
            nonempty(&entry.proof),
            "proof_required",
            "each finding needs a proof or supporting artifact",
        )?;
        ensure(
            line_location(&entry.location) || entry.symbols_absent,
            "source_location_required",
            "record file:line or explicitly mark symbols absent",
        )?;
        if let Some(original) = &artifact {
            let paired = under(store, &entry.paired_capture)
                .is_some_and(|path| path != *original && present(&path));
            let injection = nonempty(&entry.fault_injection);
            ensure(
                entry.status == "hypothesis"
                    || (entry.status == "confirmed" && (paired || injection)),
                "confirmation_required",
                "unconfirmed findings must be labeled hypothesis",
            )?;
        }
    }
    Ok(answer)
}

pub(super) fn offer(answer: &Answer) -> Res<Option<Playbook>> {
    match answer.follow_up.as_deref().map(parse) {
        None => Ok(None),
        Some(Some(p @ (Playbook::BugFix | Playbook::PerfIssue))) => Ok(Some(p)),
        _ => Err(Failure::new(
            "invalid_follow_up",
            "a diagnosis may offer only bug-fix or perf-issue",
        )),
    }
}

pub fn forensics_follow_up(store: &Path) -> Res<Option<Playbook>> {
    let goal = Goal::load(store)?;
    let p = goal.entry()?.playbook;
    if matches!(p, Playbook::TraceForensics | Playbook::RuntimeForensics) {
        offer(&validate(store, &goal, p)?)
    } else {
        Ok(None)
    }
}

impl Answer {
    fn has_comparison(&self) -> bool {
        nonempty(&self.recommendation)
            && self.tradeoffs.len() >= 2
            && self.tradeoffs.iter().all(|row| {
                [&row.alternative, &row.benefit, &row.cost]
                    .into_iter()
                    .all(|s| nonempty(s))
            })
    }

    pub fn fields(&self, playbook: Playbook) -> Res<BTreeMap<&'static str, String>> {
        if playbook == Playbook::Investigation {
            let text = if self.has_comparison() {
                let rows: Vec<_> = self
                    .tradeoffs
                    .iter()
                    .map(|t| format!("| {} | {} | {} |", t.alternative, t.benefit, t.cost))
                    .collect();
                format!(
                    "{}\n\n| Alternative | Benefit | Cost |\n| --- | --- | --- |\n{}",
                    self.recommendation,
                    rows.join("\n")
                )
            } else {
                self.sections
                    .iter()
                    .map(|s| format!("## {}\n{}", s.heading, s.text))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            };
            return Ok(BTreeMap::from([
                ("answer", text),
                ("verdict", self.verdict.clone()),
                ("reasons", self.reasons.clone()),
                ("premise_check", self.premise_check.clone()),
            ]));
        }
        Ok(BTreeMap::from([
            (
                "artifact_and_format",
                format!("{} ({})", self.artifact, self.format),
            ),
            ("finding", self.finding.clone()),
            ("signal", self.signal.clone()),
            ("artifact_paths", self.artifact.clone()),
            (
                "location",
                self.entries
                    .iter()
                    .map(|e| {
                        if e.symbols_absent && !line_location(&e.location) {
                            "symbols absent"
                        } else {
                            &e.location
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            (
                "status",
                if self.entries.iter().all(|e| e.status == "confirmed") {
                    "confirmed".into()
                } else {
                    "hypothesis".into()
                },
            ),
            (
                "proof",
                self.entries
                    .iter()
                    .map(|e| e.proof.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            (
                "follow_up",
                offer(self)?.map(super::id).unwrap_or("None offered").into(),
            ),
        ]))
    }
}
