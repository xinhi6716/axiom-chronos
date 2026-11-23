use super::{close, configured_models, load, start_subject, ArenaSpec, Frame, Run};
use crate::base::{self, arena::MAP_SUBJECT, Failure, Res};
use serde_json::{json, Value};
use std::{fs, path::Path};

const RUBRIC: [&str; 3] = [
    "every saved plan item is served by exactly the modules that deliver it",
    "each module owns disjoint paths behind a stated contract",
    "dependencies are few, acyclic and follow the contracts",
];

pub fn run_map(store: &Path) -> Res<Value> {
    let plan = fs::read_to_string(base::arena::map_input(store)).map_err(io)?;
    let inputs = store.join("astra");
    let task = inputs.join("map-arena-task.json");
    let rubric = inputs.join("map-arena-rubric.json");
    let brief = format!("Draft the module map for this saved plan. SERVES names its plan item IDs.\n\n{plan}");
    write_once(&task, &json!({"brief": brief}))?;
    write_once(&rubric, &json!(RUBRIC))?;
    let spec = ArenaSpec {
        id: MAP_SUBJECT.into(),
        kind: "map".into(),
        task,
        rubric,
        runners: Vec::new(),
        incumbent: None,
        references: None,
    };
    let id = start_subject(store, MAP_SUBJECT, &spec, configured_models(store)?)?;
    let root = store.join("arena").join(&id);
    let frame: Frame = load(&root.join("frame.json"))?.ok_or_else(|| missing("frame"))?;
    let run: Run = load(&root.join("ready.json"))?.ok_or_else(|| missing("run"))?;
    let candidates: Vec<_> = run.candidates.iter().map(|arm| json!({
        "label": arm.label, "status": arm.status,
        "model": arm.seat.as_ref().map(|seat| &seat.model),
        "family": arm.seat.as_ref().map(|seat| &seat.family),
        "artifact": arm.artifact, "rationale": arm.rationale, "red_flags": arm.red_flags,
    })).collect();
    Ok(json!({
        "id": id, "rubric": frame.rubric, "candidates": candidates,
        "judge": {"status": run.judge.status, "model": run.judge.model, "assessment": run.judge.assessment},
        "reframe": run.reframe,
    }))
}

pub fn close_map(store: &Path, repo: &Path, map: &str, synthesis: &Value) -> Res<()> {
    let plan = fs::read_to_string(base::arena::map_input(store)).map_err(io)?;
    let problems = crate::orch::lint_map(map, Some(&plan), Some(repo));
    if let Some(problem) = problems.first() {
        return Err(Failure::new("invalid_map", problem.message.clone()));
    }
    let mut note = synthesis.clone();
    let fields = note.as_object_mut()
        .ok_or_else(|| Failure::new("invalid_decision", "map synthesis must be an object"))?;
    fields.insert("verify".into(), json!({"passed": true, "result": "lint_map found no problems in the synthesized map"}));
    let path = store.join("arena").join(MAP_SUBJECT).join("synthesis.json");
    base::atomic_write(&path, note.to_string().as_bytes()).map_err(io)?;
    close(store, MAP_SUBJECT, &path)
}

fn write_once(path: &Path, value: &Value) -> Res<()> {
    let text = value.to_string();
    match fs::read_to_string(path) {
        Ok(previous) if previous == text => Ok(()),
        Ok(_) => base::atomic_write(path, text.as_bytes()).map_err(io),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            base::atomic_write(path, text.as_bytes()).map_err(io)
        }
        Err(error) => Err(io(error)),
    }
}

fn missing(what: &str) -> Failure {
    Failure::new("arena_inconsistent", format!("map arena has no {what} after it ran"))
}

fn io(error: std::io::Error) -> Failure {
    Failure::new("io", error.to_string())
}
