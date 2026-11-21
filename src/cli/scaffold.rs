use super::value;
use crate::{base, orch};
use std::path::PathBuf;

pub(super) fn command(cmd: &str, args: &[String]) -> i32 {
    let result = (|| -> base::Res<serde_json::Value> {
        let invalid = |s: &str| base::Failure::new("invalid_argument", s);
        let mut store = std::env::var_os("ORCH_STORE")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut repo = None;
        let mut i = 0;
        if cmd == "forensics" {
            if args.first().map(String::as_str) != Some("capture") {
                return Err(invalid("expected forensics capture"));
            }
            i = 1;
        }
        while i < args.len() {
            let flag = args[i].as_str();
            match flag {
                "--store" | "--repo" => {
                    let v = value(args, &mut i, flag).map_err(|e| invalid(&e))?;
                    if flag == "--store" {
                        store = Some(PathBuf::from(v));
                    } else {
                        repo = Some(PathBuf::from(v));
                    }
                }
                _ => return Err(invalid(&format!("unrecognized option: {flag}"))),
            }
            i += 1;
        }
        let store = store.ok_or_else(|| invalid("--store or ORCH_STORE is required"))?;
        match cmd {
            "supervise" => {
                let repo = repo.ok_or_else(|| invalid("--repo is required"))?;
                orch::supervise::run(&store, &repo)?;
                Ok(serde_json::Value::Null)
            }
            "forensics" => Ok(serde_json::json!(orch::forensics::capture(&store)?)),
            "pause" => orch::pause::pause(&store),
            "resume" => orch::pause::resume(&store),
            _ => Err(invalid("unknown scaffold command")),
        }
    })();
    match result {
        Ok(value) => {
            println!("{value}");
            0
        }
        Err(e) => {
            eprintln!("axiom: {}", e.message);
            1
        }
    }
}
