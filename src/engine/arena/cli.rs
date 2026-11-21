use super::{
    close, configured_models, invalid, load, record, start_subject, ArenaSpec, Frame, Run,
};
use crate::base::{self, Res};
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

fn command_store() -> Res<PathBuf> {
    let mut store = std::env::var_os("ORCH_STORE")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mut argv = std::env::args_os().skip(1);
    if argv.next().as_deref() == Some(std::ffi::OsStr::new("orch")) {
        while let Some(arg) = argv.next() {
            match arg.to_str() {
                Some("--store") => store = argv.next().map(PathBuf::from),
                Some("--json" | "--force") => {}
                _ => break,
            }
        }
    }
    store.ok_or_else(|| invalid("orch arena requires --store or ORCH_STORE"))
}
pub(super) fn run_command(args: &[String]) -> Res<()> {
    let Some((action, tail)) = args.split_first() else {
        return Err(invalid("expected arena start or close"));
    };
    let allowed: &[&str] = match action.as_str() {
        "start" => &[
            "--id",
            "--scope",
            "--kind",
            "--task",
            "--rubric",
            "--runners",
            "--incumbent",
            "--references",
        ],
        "close" => &["--id", "--synthesis"],
        _ => return Err(invalid("expected arena start or close")),
    };
    let mut options = BTreeMap::new();
    for pair in tail.chunks(2) {
        let flag = pair[0].as_str();
        if !allowed.contains(&flag) {
            return Err(invalid(format!("unknown arena option {flag}")));
        }
        let value = pair
            .get(1)
            .filter(|v| !v.starts_with("--"))
            .ok_or_else(|| invalid(format!("{flag} requires a value")))?;
        if options.insert(flag, value.as_str()).is_some() {
            return Err(invalid(format!("duplicate {flag}")));
        }
    }
    let required = |flag: &str| {
        options
            .get(flag)
            .copied()
            .ok_or_else(|| invalid(format!("missing {flag}")))
    };
    let store = command_store()?;
    if action == "start" {
        let kind = options.get("--kind").copied().unwrap_or("design");
        let id = options
            .get("--id")
            .copied()
            .or_else(|| (kind == "map").then_some(base::arena::MAP_SUBJECT))
            .map_or_else(base::unique, str::to_owned);
        let spec = ArenaSpec {
            id,
            kind: kind.into(),
            task: required("--task")?.into(),
            rubric: required("--rubric")?.into(),
            runners: options.get("--runners").map_or_else(Vec::new, |v| {
                v.split(',').map(str::trim).map(str::to_owned).collect()
            }),
            incumbent: options.get("--incumbent").map(PathBuf::from),
            references: options.get("--references").map(PathBuf::from),
        };
        let subject = options.get("--scope").copied().unwrap_or(&spec.id);
        let id = start_subject(&store, subject, &spec, configured_models(&store)?)?;
        let run: Run = load(&store.join("arena").join(&id).join("ready.json"))?
            .ok_or_else(|| invalid("missing arena result"))?;
        let mut result = json!({"id":id,"judge":run.judge.status,"reframe":run.reframe});
        if spec.kind == "prototype" {
            let frame: Frame = load(&store.join("arena").join(&id).join("frame.json"))?
                .ok_or_else(|| invalid("missing prototype frame"))?;
            result["scratch"] = json!(frame.scratch);
        }
        println!("{result}");
    } else {
        let id = required("--id")?;
        close(&store, id, Path::new(required("--synthesis")?))?;
        let value = record(&store, id)?.ok_or_else(|| invalid("missing closed arena record"))?;
        println!("{value}");
    }
    Ok(())
}
