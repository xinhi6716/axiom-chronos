use super::{
    canonical, dir_under, existing_dir, io_error, load, lock_path, save, ArenaRecord, Frame, Judge,
    Run, Synthesis,
};
use crate::{
    base::{
        self,
        arena::{
            self, ArenaArm, ArenaGraft, ArenaKind, ArenaSummary, ArmStatus, ArmVerify,
            JudgeFailure, JudgeOutcome, PrototypeDecision,
        },
        Failure, Res,
    },
    seams::arena_record::ArenaRecords,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, io, path::Path};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivePointer {
    subject: String,
    id: String,
    input_revision: Option<String>,
}

pub struct Records;

impl ArenaRecords for Records {
    fn active(&self, store: &Path, subject: &str) -> Res<Option<ArenaSummary>> {
        active(store, subject)
    }
}

fn absent(path: &Path) -> Res<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(io_error(path, error)),
    }
}

pub(super) fn input_revision(store: &Path, subject: &str) -> Res<Option<String>> {
    let path = if subject == arena::MAP_SUBJECT {
        arena::map_input(store)
    } else {
        if absent(&store.join("units.tsv"))? {
            return Ok(None);
        }
        let units = crate::orch::read_units(store)?;
        let mut matching = units.iter().filter(|unit| unit.id == subject);
        let Some(unit) = matching.next() else {
            return Ok(None);
        };
        if matching.next().is_some() {
            return Err(inconsistent(
                subject,
                "units.tsv has multiple rows for this subject",
            ));
        }
        if unit.brief.is_empty() {
            return Ok(None);
        }
        unit.brief.clone().into()
    };
    match fs::read(&path) {
        Ok(bytes) => Ok(Some(arena::revision_of(&bytes))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(&path, error)),
    }
}

pub(super) fn publish(store: &Path, frame: &Frame) -> Res<()> {
    let root = dir_under(store, Path::new("arena/.active"))?;
    let _lock = lock_path(&root.join(format!("{}.lock", frame.subject)))?;
    save(
        &root.join(format!("{}.json", frame.subject)),
        &ActivePointer {
            subject: frame.subject.clone(),
            id: frame.id.clone(),
            input_revision: frame.input_revision.clone(),
        },
    )
}

fn inconsistent(subject: &str, reason: &str) -> Failure {
    Failure::new(
        "arena_inconsistent",
        format!("arena for {subject}: {reason}"),
    )
}

pub(super) fn valid_scope(subject: &str, id: &str, kind: &str) -> bool {
    (subject == arena::MAP_SUBJECT) == (kind == "map")
        && (id == subject
            || id
                .strip_prefix(subject)
                .and_then(|rest| rest.strip_prefix('-'))
                .is_some_and(|slug| base::require_slug("arena reframe suffix", slug).is_ok()))
}

fn judge_outcome(judge: &Judge, subject: &str) -> Res<JudgeOutcome> {
    let failures = judge
        .failures
        .iter()
        .map(|failure| {
            let model = failure["model"]
                .as_str()
                .filter(|model| !model.trim().is_empty())
                .ok_or_else(|| inconsistent(subject, "judge failure has no model"))?;
            let error = &failure["error"];
            let reason = [&error["message"], &error["kind"]]
                .into_iter()
                .find_map(super::nonempty)
                .map_or_else(|| error.to_string(), str::to_owned);
            Ok(JudgeFailure {
                model: model.into(),
                reason,
            })
        })
        .collect::<Res<Vec<_>>>()?;
    match (&*judge.status, &judge.model, &judge.assessment) {
        ("completed", Some(model), Some(assessment)) => Ok(JudgeOutcome::Completed {
            model: model.clone(),
            base: assessment.base.clone(),
            failures,
        }),
        ("skipped", None, None) => Ok(JudgeOutcome::Skipped { failures }),
        _ => Err(inconsistent(
            subject,
            "judge status does not match its assessment",
        )),
    }
}

pub(super) fn arm_verify(value: &Value) -> Option<ArmVerify> {
    Some(ArmVerify {
        passed: value["passed"].as_bool()?,
        result: super::nonempty(&value["result"])?.into(),
    })
}

fn prototype_decision(synthesis: &Synthesis, subject: &str) -> Res<PrototypeDecision> {
    let proof = synthesis
        .evidence
        .get("prototype")
        .ok_or_else(|| inconsistent(subject, "missing recorded prototype decision"))?;
    let decision = &proof["decision"];
    let error = || inconsistent(subject, "invalid recorded prototype decision");
    let text = super::nonempty(&decision["text"]).ok_or_else(error)?;
    let artifact = decision["artifact"].as_str().ok_or_else(error)?;
    let artifact_hashes: std::collections::BTreeMap<String, String> =
        serde_json::from_value(proof["artifact_hashes"].clone()).map_err(|_| error())?;
    if !artifact_hashes.get(artifact).is_some_and(|hash| {
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) {
        return Err(error());
    }
    Ok(PrototypeDecision {
        text: text.into(),
        artifact: artifact.into(),
        artifact_hashes,
    })
}

pub fn active(store: &Path, subject: &str) -> Res<Option<ArenaSummary>> {
    base::require_slug("arena subject", subject)?;
    let store = canonical(store)?;
    let arena_root = store.join("arena");
    let directory = arena_root.join(".active");
    if !existing_dir(&arena_root)? || !existing_dir(&directory)? {
        return Ok(None);
    }
    let Some(pointer) = load::<ActivePointer>(&directory.join(format!("{subject}.json")))? else {
        return Ok(None);
    };
    if pointer.subject != subject || base::require_slug("arena id", &pointer.id).is_err() {
        return Err(inconsistent(
            subject,
            "active pointer has an invalid subject or id",
        ));
    }
    let root = arena_root.join(&pointer.id);
    if !existing_dir(&root)? {
        return Err(inconsistent(
            subject,
            "active pointer refers to a missing arena",
        ));
    }
    let frame: Frame = load(&root.join("frame.json"))?
        .ok_or_else(|| inconsistent(subject, "active pointer refers to a missing frame"))?;
    if frame.id != pointer.id
        || frame.subject != subject
        || frame.input_revision != pointer.input_revision
        || !valid_scope(subject, &frame.id, &frame.kind)
    {
        return Err(inconsistent(
            subject,
            "active pointer does not match the frame",
        ));
    }
    let kind = match frame.kind.as_str() {
        "design" => ArenaKind::Design,
        "map" => ArenaKind::Map,
        "prototype" => ArenaKind::Prototype,
        _ => return Err(inconsistent(subject, "frame has an unknown arena kind")),
    };
    let closed: Option<ArenaRecord> = load(&root.join("closed.json"))?;
    let ready: Option<Run> = load(&root.join("ready.json"))?;
    let merge_eligible = kind != ArenaKind::Prototype;
    if closed.as_ref().is_some_and(|record| {
        record.id != frame.id
            || record.kind != frame.kind
            || record.merge_eligible != merge_eligible
            || ready.as_ref() != Some(&record.run)
    }) {
        return Err(inconsistent(
            subject,
            "closed record does not match the frame and ready run",
        ));
    }
    let mut result = ArenaSummary {
        id: frame.id,
        subject: frame.subject,
        kind,
        input_revision: frame.input_revision,
        current_revision: input_revision(&store, subject)?,
        closed: closed.is_some(),
        reframe: false,
        one_way_door: frame.task.one_way_door,
        merge_eligible,
        arms: Vec::new(),
        judge: JudgeOutcome::Skipped {
            failures: Vec::new(),
        },
        base: None,
        base_artifact: None,
        grafts: Vec::new(),
        scratch: frame.scratch,
        prototype: None,
    };
    let Some(run) = ready else {
        return Ok(Some(result));
    };
    let synthesis = closed.as_ref().map(|record| &record.synthesis);
    let verification = synthesis.and_then(|note| note.evidence.get("arm_verify"));
    result.reframe = run.reframe;
    result.judge = judge_outcome(&run.judge, subject)?;
    for candidate in &run.candidates {
        let status = match candidate.status.as_str() {
            "submitted" => ArmStatus::Submitted,
            "dropout" => ArmStatus::Dropout,
            "incumbent" => ArmStatus::Incumbent,
            _ => return Err(inconsistent(subject, "unknown candidate status")),
        };
        result.arms.push(ArenaArm {
            label: candidate.label.clone(),
            status,
            model: candidate.seat.as_ref().map(|seat| seat.model.clone()),
            family: candidate.seat.as_ref().map(|seat| seat.family.clone()),
            artifact_sha256: candidate
                .artifact
                .as_ref()
                .map(|text| arena::revision_of(text.as_bytes())),
            verify: verification
                .and_then(|rows| rows.get(&candidate.label))
                .and_then(arm_verify),
        });
    }
    if let Some(synthesis) = synthesis {
        let artifact = run
            .candidates
            .iter()
            .find(|arm| arm.label == synthesis.base)
            .filter(|arm| matches!(arm.status.as_str(), "submitted" | "incumbent"))
            .and_then(|arm| arm.artifact.clone())
            .ok_or_else(|| inconsistent(subject, "closed record has no usable base artifact"))?;
        result.base = Some(synthesis.base.clone());
        result.base_artifact = Some(artifact);
        result.grafts = synthesis
            .grafts
            .iter()
            .map(|graft| ArenaGraft {
                source: graft.source.clone(),
                change: graft.change.clone(),
            })
            .collect();
        if kind == ArenaKind::Prototype {
            result.prototype = Some(prototype_decision(synthesis, subject)?);
        }
    }
    Ok(Some(result))
}
