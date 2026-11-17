use super::*;
use crate::base::{self, Failure, Res};
use std::collections::BTreeSet;
use std::path::Path;

fn check_text(summary: &serde_json::Value) -> String {
    let tests = match summary["tests"].as_object() {
        Some(t) => format!(
            "tests passed={} failed={} ignored={}",
            t["passed"], t["failed"], t["ignored"]
        ),
        None => "tests unknown".to_string(),
    };
    let mut lines = vec![tests];
    lines.extend(
        summary["failing"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .map(str::to_owned),
    );
    lines.push(format!(
        "output={}",
        summary["output_file"].as_str().unwrap_or("")
    ));
    lines.join("\n")
}

fn cut(text: &str) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(240).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

pub fn run_extra(store: &Path, args: &[String], json: bool) -> Option<Output> {
    let cmd = args.first()?.as_str();
    if ![
        "supervise", "packet", "decide", "premise", "defect",
        "policy",
        "ready",
        "verify",
        "accept",
        "fulltest",
        "review",
        "evidence",
        "release",
        "report",
        "review-pack",
        "handoff",
        "resume",
        "waive",
        "schedule",
        "activity",
        "setup",
        "selfcheck",
    ]
    .contains(&cmd)
    {
        return crate::orch::ext::orch(cmd, &args[1..]).map(|exit_code| Output { exit_code, stdout: String::new(), stderr: String::new() });
    }
    let result = (|| -> Res<(i32, String, serde_json::Value)> {
        let invalid = |s: &str| Failure::new("invalid_argument", s);
        let option = |name: &str| -> Res<&str> {
            let i = args
                .iter()
                .position(|x| x == name)
                .ok_or_else(|| invalid(&format!("missing {name}")))?;
            args.get(i + 1)
                .filter(|v| !v.starts_with("--"))
                .map(String::as_str)
                .ok_or_else(|| invalid(&format!("{name} requires a value")))
        };
        let has = |name: &str| args.iter().any(|s| s == name);
        match cmd {
            "supervise" => {
                let value = match args.get(1).map(String::as_str) {
                    Some("start") => serde_json::json!(super::supervise::start(store, Path::new(option("--repo")?))?),
                    Some("run") => { super::supervise::run(store, Path::new(option("--repo")?))?; serde_json::Value::Null },
                    Some("status") => super::supervise::status(store)?,
                    Some("stop") => { super::supervise::stop(store)?; serde_json::Value::Null },
                    _ => return Err(invalid("expected supervise start, run, status or stop")),
                };
                Ok((0, value.to_string(), value))
            }
            "packet" => {
                let text = super::packet::packet(store)?;
                Ok((0, text.clone(), serde_json::json!(text)))
            }
            "decide" => {
                let row = match args {
                    [_, phase, decision, why, evidence, result] if !phase.starts_with("--") =>
                        serde_json::json!({"phase":phase, "decision":decision, "why":why, "evidence":evidence, "result":result}),
                    [_, input] => serde_json::from_str(input).map_err(|e| invalid(&format!("invalid JSON: {e}")))?,
                    [_, first, ..] if first.starts_with("--") =>
                        serde_json::json!({"phase":option("--phase")?, "decision":option("--decision")?, "why":option("--reason")?, "evidence":option("--evidence")?, "result":option("--result")?}),
                    _ => return Err(invalid("expected decide <phase> <decision> <why> <evidence> <result>, named flags, or a JSON row")),
                };
                super::decide::decide(store, &row)?;
                Ok((0, String::new(), serde_json::Value::Null))
            }
            "premise" => {
                let unit = args.get(1).filter(|s| !s.starts_with("--")).ok_or_else(|| invalid("missing unit"))?;
                let value = super::premise::record(store, unit, option("--premise")?, option("--check")?)?;
                Ok((0, value.to_string(), value))
            }
            "defect" => {
                if args.get(1).map(String::as_str) != Some("add") { return Err(invalid("expected defect add")); }
                let code = args.get(2).filter(|s| !s.starts_with("--")).ok_or_else(|| invalid("missing code"))?;
                super::defect::add(store, code, option("--evidence")?)?;
                Ok((0, String::new(), serde_json::Value::Null))
            }
            "selfcheck" => Err(invalid(
                "selfcheck runs a Codex self-check: call it through the bridge orch tool, orch [\"selfcheck\", <unit>, \"--repo\", <dir>]",
            )),
            "policy" => {
                let policy = match args {
                    [_, sub] if sub == "show" => crate::engine::policy::load(store)?,
                    [_, sub, key, value] if sub == "set" => crate::engine::policy::set(store, key, value)?,
                    _ => return Err(invalid("expected policy show or policy set <key> <value>")),
                };
                let value = serde_json::to_value(policy).expect("policy serializes");
                Ok((0, serde_json::to_string_pretty(&value).unwrap(), value))
            }
            "schedule" => {
                use super::lifecycle::scheduler;
                let sub = args.get(1).map(String::as_str).unwrap_or("");
                let value = match sub {
                    "next" => {
                        let cursor = if has("--cursor") {
                            Some(
                                option("--cursor")?
                                    .parse::<u64>()
                                    .map_err(|_| invalid("invalid cursor"))?,
                            )
                        } else {
                            None
                        };
                        let seconds = if has("--timeout") {
                            option("--timeout")?
                                .parse::<u64>()
                                .map_err(|_| invalid("invalid timeout"))?
                        } else {
                            300
                        };
                        if seconds > 1800 {
                            return Err(invalid("timeout must be at most 1800 seconds"));
                        }
                        serde_json::to_value(scheduler::next(
                            store,
                            cursor,
                            std::time::Duration::from_secs(seconds),
                        )?)
                        .unwrap()
                    }
                    "claim" => {
                        let module = args
                            .get(2)
                            .filter(|s| !s.starts_with("--"))
                            .ok_or_else(|| invalid("missing module"))?;
                        scheduler::claim(store, module)?;
                        clear_adjudication(store, module, true)?;
                        serde_json::json!({"claimed":module})
                    }
                    "release" => {
                        let module = args
                            .get(2)
                            .filter(|s| !s.starts_with("--"))
                            .ok_or_else(|| invalid("missing module"))?;
                        scheduler::release(store, module, option("--reason")?)?;
                        serde_json::json!({"released":module})
                    }
                    _ => return Err(invalid("expected schedule next, claim or release")),
                };
                Ok((0, value.to_string(), value))
            }
            "activity" => {
                let module = option("--module")?;
                let actor = option("--actor")?;
                let phase = option("--phase")?;
                let value = match args.get(1).map(String::as_str) {
                    Some("start") => {
                        let e = super::events::activity_start(store, module, actor, phase)?;
                        serde_json::json!({"id":e.data["activity"]})
                    }
                    Some("finish") => {
                        let id = if has("--id") {
                            Some(option("--id")?)
                        } else {
                            None
                        };
                        let outcome = if has("--outcome") {
                            option("--outcome")?
                        } else {
                            "finished"
                        };
                        if !["finished", "cancelled", "failed"].contains(&outcome) {
                            return Err(invalid("invalid outcome"));
                        }
                        serde_json::json!({"event":super::events::activity_finish(store, module, actor, phase, id, outcome)?})
                    }
                    _ => return Err(invalid("expected activity start or finish")),
                };
                let text = value
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                Ok((0, text, value))
            }
            "setup" => {
                let ids: Vec<String> = args.iter().skip(2).cloned().collect();
                let statuses = match args.get(1).map(String::as_str) {
                    Some("start") => crate::setup::start(store, Path::new(option("--repo")?))?,
                    Some("status") => crate::setup::status(store)?,
                    Some("keep") if !ids.is_empty() => crate::setup::keep(store, &ids)?,
                    Some("cancel") => crate::setup::cancel(
                        store,
                        if ids.is_empty() { None } else { Some(&ids) },
                        "cancelled by core",
                    )?,
                    _ => return Err(invalid("expected setup start, status, keep or cancel")),
                };
                let value = serde_json::to_value(statuses).unwrap();
                Ok((0, value.to_string(), value))
            }
            "report" => {
                let repo = Path::new(option("--repo")?);
                let module = if args.iter().any(|s| s == "--module") {
                    Some(option("--module")?)
                } else {
                    None
                };
                let text = digest(store, repo, module)?;
                Ok((0, text.clone(), serde_json::json!({"digest":text})))
            }
            "handoff" => {
                let note = record_handoff(store, args)?;
                Ok((
                    0,
                    format!(
                        "handoff recorded for {}; return your report now",
                        note.module.as_deref().unwrap_or("the whole wish")
                    ),
                    serde_json::to_value(&note).unwrap(),
                ))
            }
            "resume" => {
                let module = if has("--module") {
                    Some(option("--module")?)
                } else {
                    None
                };
                let repo = if has("--repo") {
                    Some(Path::new(option("--repo")?))
                } else {
                    None
                };
                let text = resume_text(store, repo, module)?;
                Ok((0, text.clone(), serde_json::json!({"resume":text})))
            }
            "review-pack" => {
                let repo = Path::new(option("--repo")?);
                let unit = args
                    .get(1)
                    .filter(|s| !s.starts_with("--"))
                    .ok_or_else(|| invalid("missing unit"))?;
                let pack = hooks::reviewer_start(store, &hooks::UnitId::new(unit.as_str()), repo)?;
                let text = format!(
                    "{}\tfiles={}\tread-directly={}\tbytes={}",
                    pack.path.display(),
                    pack.files,
                    pack.omitted.len(),
                    pack.bytes
                );
                Ok((
                    0,
                    text,
                    serde_json::json!({"pack":pack.path,"tree":pack.tree,"files":pack.files,"read_directly":pack.omitted,"bytes":pack.bytes}),
                ))
            }
            "release" => {
                let unit = args
                    .get(1)
                    .filter(|s| !s.starts_with("--"))
                    .ok_or_else(|| invalid("missing unit"))?;
                release_claim(store, unit, option("--attempt")?)?;
                Ok((
                    0,
                    format!("released {unit}"),
                    serde_json::json!({"released":unit}),
                ))
            }
            "ready" => {
                let ids = ready_units(store)?;
                let waiting = waiting_units(store)?;
                let mut text: String = if ids.is_empty() {
                    "(none ready)".into()
                } else {
                    ids.join("\n")
                };
                for w in &waiting {
                    text.push_str(&format!("\n{}\t{}\t{}", w.unit, w.state, w.next));
                }
                Ok((
                    0,
                    text,
                    serde_json::json!({"ready": ids, "waiting": waiting}),
                ))
            }
            "verify" => {
                let repo = Path::new(option("--repo")?);
                let unit = args
                    .get(1)
                    .filter(|s| !s.starts_with("--"))
                    .ok_or_else(|| invalid("missing unit"))?;
                if !read_units(store)?.iter().any(|u| u.id == *unit) {
                    return Err(Failure::new("not_found", format!("unit {unit} not found")));
                }
                let result = record_verify(store, unit, repo)?;
                let (pack, pack_error) = if result.exit_code == 0 {
                    match review_pack(store, unit, repo) {
                        Ok(info) => (Some(info.path), None),
                        Err(err) => (None, Some(err.message)),
                    }
                } else {
                    (None, None)
                };
                let next = next_step_for(store, unit)?;
                let state = derive_state(&evidence(store, unit)?, needs_accept(store, unit)?);
                let output_file = store.join("reports").join(format!("{unit}.verify.txt"));
                let mut value = summary::summary(
                    Some(result.exit_code),
                    &result.output,
                    Some(&output_file),
                    None,
                );
                let pack_text = pack
                    .as_ref()
                    .map(|p| format!("\tpack={}", p.display()))
                    .unwrap_or_default();
                value["state"] = serde_json::json!(state);
                value["next"] = serde_json::json!(next);
                value["pack"] = serde_json::json!(pack);
                if let Some(error) = pack_error {
                    value["pack_error"] = serde_json::json!(error);
                }
                Ok((
                    if result.exit_code == 0 { 0 } else { 1 },
                    format!(
                        "{unit}\texit={}\t{state}\t{next}{pack_text}\n{}",
                        result.exit_code,
                        check_text(&value)
                    ),
                    value,
                ))
            }
            "accept" | "fulltest" => {
                let repo = Path::new(option("--repo")?);
                if cmd == "fulltest" && has("--platform") {
                    let platform = option("--platform")?;
                    if !["windows", "linux"].contains(&platform) { return Err(invalid("--platform must be windows or linux")); }
                    let value = super::validation::fulltest(store, repo, Some(platform))?;
                    return Ok((0, value.to_string(), value));
                }
                let (name, result) = if cmd == "accept" {
                    let name = args
                        .get(1)
                        .filter(|s| !s.starts_with("--"))
                        .ok_or_else(|| invalid("missing module"))?;
                    for unit in read_units(store)?
                        .iter()
                        .filter(|u| u.track == *name && u.superseded_by().is_none())
                    {
                        hooks::refuse_lint(hooks::before_review(store, &unit.id, repo)?)?;
                    }
                    (name.as_str(), hooks::accept_run(store, name, repo)?)
                } else if has("--external") {
                    if has("--command") {
                        return Err(invalid("--external cannot be combined with --command"));
                    }
                    let exit_code = option("--exit")?
                        .parse::<i32>()
                        .map_err(|_| invalid("--exit must be an integer"))?;
                    let log = Path::new(option("--log")?);
                    let label = option("--external")?;
                    (
                        "fulltest",
                        record_external_full(store, repo, label, exit_code, log)?,
                    )
                } else if has("--exit") || has("--log") {
                    return Err(invalid("--exit and --log require --external"));
                } else {
                    let command = if has("--command") {
                        Some(option("--command")?)
                    } else {
                        None
                    };
                    ("fulltest", record_full(store, repo, command)?)
                };
                if cmd == "accept" {
                    let output_file = accept_output_path(store, name);
                    let value = summary::summary(
                        Some(result.exit_code),
                        &result.output,
                        Some(&output_file),
                        None,
                    );
                    let text = format!("{name}\texit={}\n{}", result.exit_code, check_text(&value));
                    return Ok((if result.exit_code == 0 { 0 } else { 1 }, text, value));
                }
                let tail: String = result
                    .output
                    .chars()
                    .rev()
                    .take(2000)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                let text = format!("{name}\texit={}\n{}", result.exit_code, tail.trim_end());
                Ok((
                    if result.exit_code == 0 { 0 } else { 1 },
                    text,
                    serde_json::json!({"exit_code":result.exit_code,"output":tail}),
                ))
            }
            "review" => {
                let repo = Path::new(option("--repo")?);
                let reviewer = option("--reviewer")?;
                if reviewer != "chronos:reviewer" {
                    return Err(invalid("reviewer must be chronos:reviewer"));
                }
                let mut units = Vec::new();
                let mut i = 1;
                while i < args.len() {
                    if ["--repo", "--reviewer", "--verdict-file"].contains(&args[i].as_str()) {
                        i += 2;
                    } else {
                        if !args[i].starts_with("--") {
                            units.push(args[i].clone());
                        }
                        i += 1;
                    }
                }
                if units.is_empty() {
                    return Err(invalid("missing units"));
                }
                if units.len() > 1 {
                    return Err(invalid("review takes one unit per verdict file"));
                }
                if !read_units(store)?.iter().any(|u| u.id == units[0]) {
                    return Err(Failure::new(
                        "not_found",
                        format!("unit {} not found", units[0]),
                    ));
                }
                let default_path = verdict_path(store, &units[0]);
                let path = if has("--verdict-file") {
                    Path::new(option("--verdict-file")?)
                } else {
                    &default_path
                };
                let data = std::fs::read_to_string(path).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        invalid(&format!(
                            "verdict file {} does not exist; save the reviewer's verdict there, then review", path.display()
                        ))
                    } else {
                        Failure::new("io", e.to_string())
                    }
                })?;
                let v = parse_verdict(&data)?;
                crate::laya::router::observe_verdict(store, &v); // laya-shadow
                let reviewed_unit = &v.unit;
                if *reviewed_unit != units[0] {
                    return Err(invalid(&format!(
                        "review is for unit {reviewed_unit}, not {}",
                        units[0]
                    )));
                }
                let reviewed_tree = &v.tree;
                let pass = passes(&v, &BTreeSet::new());
                let verified = evidence(store, &units[0])?
                    .into_iter()
                    .rev()
                    .find(|r| r.kind == "verify")
                    .map(|r| r.commit)
                    .unwrap_or_default();
                let pack = std::fs::read_to_string(pack_path(store, &units[0])).unwrap_or_default();
                if !verified.is_empty() && !pack.contains(&verified) {
                    return Err(Failure::new(
                        "no_review_pack",
                        format!(
                            "the review pack of {} is missing or older than its VERIFY; run orch review-pack first",
                            units[0]
                        ),
                    ));
                }
                if !verified.is_empty() && *reviewed_tree != verified {
                    return Err(Failure::new(
                        "stale_verdict",
                        format!(
                            "the verdict reviewed {reviewed_tree}, but the last VERIFY of {} is {verified}; have chronos:reviewer review its current pack",
                            units[0]
                        ),
                    ));
                }
                hooks::refuse_lint(hooks::before_review(store, &units[0], repo)?)?;
                let rows = super::evidence::record_review_with_verdict(store, &units, reviewer, pass, repo, Some(&v))?;
                if path != default_path {
                    base::atomic_write(&default_path, data.as_bytes())
                        .map_err(|e| Failure::new("io", e.to_string()))?;
                }
                let ids = ready_units(store)?;
                let waiting = waiting_units(store)?;
                let mut ready_text = if ids.is_empty() {
                    "(none ready)".into()
                } else {
                    ids.join("\n")
                };
                for w in &waiting {
                    ready_text.push_str(&format!("\n{}\t{}\t{}", w.unit, w.state, w.next));
                }
                let mut text = format!("{}\t{}\n{ready_text}", rows[0].0, rows[0].1);
                let serious: Vec<_> = v.findings.iter().filter(|f| f.is_serious()).collect();
                if !serious.is_empty() {
                    text.push_str("\nblocker and major findings:");
                }
                let findings: Vec<_> = serious.into_iter().map(|f| {
                    let severity = match f.severity { Severity::Blocker => "blocker", Severity::Major => "major", Severity::Minor => unreachable!() };
                    text.push_str(&format!("\n  {}", cut(&format!("#{} {severity} {} {}: {}", f.number, f.check, f.location, f.evidence))));
                    serde_json::json!({"number":f.number,"severity":severity,"check":f.check,"location":f.location,"evidence":cut(&f.evidence)})
                }).collect();
                Ok((
                    0,
                    text,
                    serde_json::json!({"states": rows, "ready": ids, "waiting": waiting, "findings":findings}),
                ))
            }
            "waive" => {
                let unit = args
                    .get(1)
                    .filter(|s| !s.starts_with("--"))
                    .ok_or_else(|| invalid("missing unit"))?;
                if !read_units(store)?.iter().any(|u| u.id == *unit) {
                    return Err(Failure::new("not_found", format!("unit {unit} not found")));
                }
                let rows = evidence(store, unit)?;
                let review = rows
                    .iter()
                    .rfind(|r| r.kind == "review")
                    .ok_or_else(|| invalid("no review to waive"))?;
                let verdict = read_verdict(store, unit)?
                    .ok_or_else(|| invalid("no verdict file to waive"))?;
                let number = args
                    .get(2)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&n| {
                        verdict
                            .findings
                            .iter()
                            .any(|f| f.number == n && f.is_serious())
                    })
                    .ok_or_else(|| invalid("number must identify a blocker or major finding"))?;
                let reason = args
                    .iter()
                    .position(|s| s == "--reason")
                    .and_then(|i| args.get(i + 1))
                    .filter(|s| !s.starts_with("--"))
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| invalid("reason must not be empty"))?;
                let mut waived: BTreeSet<_> =
                    waivers(&rows).into_iter().map(|w| w.number).collect();
                if !waived.insert(number) {
                    return Err(invalid("finding already waived for this review"));
                }
                let remaining = verdict
                    .findings
                    .iter()
                    .filter(|f| f.fails() && !waived.contains(&f.number))
                    .count();
                append_evidence(
                    store,
                    unit,
                    &waive_row(number, reason, &review.commit, remaining == 0),
                )?;
                let state = update_unit_state(store, unit)?;
                if remaining == 0 {
                    clear_adjudication(store, unit, false)?;
                }
                Ok((
                    0,
                    format!("{unit}\twaived #{number}\t{state}\tremaining={remaining}"),
                    serde_json::json!({"unit":unit,"number":number,"state":state,"remaining":remaining}),
                ))
            }
            _ => {
                let unit = args.get(1).ok_or_else(|| invalid("missing unit"))?;
                if !read_units(store)?.iter().any(|u| u.id == *unit) {
                    return Err(Failure::new("not_found", format!("unit {unit} not found")));
                }
                let rows = evidence(store, unit)?;
                let text = rows
                    .iter()
                    .map(|r| {
                        format!(
                            "{}\t{}\t{}\t{}\t{}",
                            r.kind, r.command, r.exit_code, r.commit, r.ts
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok((0, text, serde_json::json!(rows)))
            }
        }
    })();
    Some(match result {
        Ok((exit_code, text, value)) => Output {
            exit_code,
            stdout: format!("{}\n", if json { value.to_string() } else { text }),
            stderr: String::new(),
        },
        Err(e) => Output {
            exit_code: if e.kind == "not_found" { 2 } else { 1 },
            stdout: String::new(),
            stderr: if cmd == "schedule" {
                format!("error: {e}\n")
            } else {
                format!("error: {}\n", e.message)
            },
        },
    })
}
