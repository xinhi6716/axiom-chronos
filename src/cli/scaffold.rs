use super::value;
use crate::base::{Failure, Res};
use std::path::PathBuf;

pub(super) fn parse(cmd: &str, args: &[String]) -> Res<(PathBuf, Option<PathBuf>)> {
    let invalid = |s: &str| Failure::new("invalid_argument", s);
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
            "--store" => store = Some(PathBuf::from(value(args, &mut i, flag).map_err(|e| invalid(&e))?)),
            "--repo" => repo = Some(PathBuf::from(value(args, &mut i, flag).map_err(|e| invalid(&e))?)),
            _ => return Err(invalid(&format!("unrecognized option: {flag}"))),
        }
        i += 1;
    }
    Ok((store.ok_or_else(|| invalid("--store or ORCH_STORE is required"))?, repo))
}
