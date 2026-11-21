use super::*;

fn fix_crash_point(step: &str) {
    if cfg!(debug_assertions)
        && std::env::var("AXIOM_TEST_CRASH_AT").as_deref() == Ok(step)
    {
        std::process::exit(86);
    }
}

fn amend_map(store: &Path, repo: Option<&Path>, module: &str, amendment: &str) -> Res<()> {
    let text = read_file(store, "modules.md")?;
    let marker = format!("## {module}");
    let mut offset = 0;
    let mut in_module = false;
    for line in text.split_inclusive('\n') {
        if line.starts_with("## ") {
            if in_module {
                break;
            }
            in_module = line.trim_end() == marker;
        }
        offset += line.len();
    }
    if !in_module {
        return Err(Failure::new("not_found", format!("module {module} not found")));
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut draft = text[..offset].trim_end_matches(['\r', '\n']).to_owned();
    let mut lines = amendment.trim().lines();
    draft.push_str(newline);
    draft.push_str("AMENDMENT ");
    draft.push_str(lines.next().unwrap_or_default().trim());
    draft.push_str(newline);
    for line in lines {
        draft.push_str("  ");
        draft.push_str(line.trim());
        draft.push_str(newline);
    }
    if offset != text.len() {
        draft.push_str(newline);
        draft.push_str(&text[offset..]);
    }
    let plan = match std::fs::read_to_string(store.join("astra/plan-final.md")) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    let problems = crate::orch::lint_map(&draft, plan.as_deref(), repo);
    if !problems.is_empty() {
        return Err(fail(format!("modules.md has problems: {}", problems.into_iter().map(|p| p.message).collect::<Vec<_>>().join("; "))));
    }
    let map = crate::orch::parse_map(&draft).map_err(fail)?;
    let amended = map.modules.iter().find(|entry| entry.id == module)
        .ok_or_else(|| Failure::new("not_found", format!("module {module} not found")))?;
    let paths: Vec<_> = amended.paths.iter().chain(&amended.new_paths)
        .map(|path| path.strip_suffix('/').map_or_else(|| path.clone(), |dir| format!("{dir}/**")))
        .collect();
    let cwd = std::env::current_dir().map_err(io)?;
    crate::orch::hooks::on_registry_change(
        repo.unwrap_or(&cwd),
        &serde_json::json!({"op":"module_paths", "paths":paths}),
    )?;
    write(store, "modules.md", &draft)
}

fn preview(store: &Path, args: &[String], json: bool) -> Res<String> {
    let argv: Vec<_> = args.iter().map(String::as_str).filter(|s| *s != "--dry-run").collect();
    let effects: &[&str] = match argv.as_slice() {
        ["unit", "set", _, ..] => &["change the unit state in units.tsv"],
        ["unit", "supersede", _, ..] => &["replace the standing unit in units.tsv", "record cross-track supersession if applicable"],
        ["unit", "add", _, ..] if argv.contains(&"--fixes") => &["register the fix and supersede its parent", "write routing and fix evidence"],
        ["inbox", "drain", ..] => &["read and remove the pending inbox pointers"],
        ["release", _, ..] => &["release the matching attempt in claims.tsv", "retire its checkpoint and settle the attempt"],
        ["gate", "resolve", _, ..] => &["record the answer and resolve the parked gate"],
        ["waive", _, _, ..] => &["record the waiver and recompute unit review state"],
        ["map", "amend", _, ..] => &["lint and append an AMENDMENT to the named module in modules.md"],
        ["schedule", "release", _, ..] => &["release the module for rescheduling"],
        _ => return Err(Failure::new("invalid_argument", "no dry-run plan for this command")),
    };
    let text = format!("Plan for {} at {}:\n{}", argv.join(" "), store.display(), effects.join("\n"));
    Ok(emit(serde_json::json!({"dry_run":true,"store":store,"argv":argv,"effects":effects}),text,json))
}

pub fn run(store: &Path, args: &[String], json: bool, force: bool) -> Output {
    let _call = call_scope(&format!("orch {}", args.join(" ")));
    let mut note = String::new();
    let mut ledger_missing = false;
    let mut extra_output = None;
    let result: Res<String> = (|| {
        if args.iter().any(|s| s == "--dry-run") { return preview(store,args,json); }
        let cmd = arg(args, 0)?;
        let sub = args.get(1).map(String::as_str).unwrap_or("");
        match (cmd, sub) {
            ("init", _) => {
                let (home, owner) = storage_context(store)?;
                crate::storage::ensure_dir(&home, store, crate::storage::Class::UnitStore, &owner)?;
                for name in ["reports", "receipts"] {
                    crate::storage::ensure_dir(
                        &home,
                        &store.join(name),
                        crate::storage::Class::Evidence,
                        &owner,
                    )?;
                }
                locked(store, force, &mut note, || {
                    std::fs::create_dir_all(store.join("inbox")).map_err(io)?;
                    for (name, content) in [
                        ("units.tsv", format!("{HEADER}\n")),
                        (
                            "ledger.tsv",
                            "pr\tsha\tverdict\tevidence\tverifier\tts\n".into(),
                        ),
                        ("gates.md", String::new()),
                        ("preferences.md", String::new()),
                        ("frontier.json", "{}\n".into()),
                    ] {
                        if !store.join(name).exists() {
                            write(store, name, &content)?;
                        }
                    }
                    Ok(())
                })?;
                let path = store.to_string_lossy().to_string();
                Ok(emit(
                    serde_json::json!({"store":path}),
                    format!("initialized {path}"),
                    json,
                ))
            }
            ("unit", "add") => {
                let id = required(arg(args, 2)?, "unit id")?;
                base::require_slug("unit id", &id)?;
                let track = required(
                    option(args, "--track")?.ok_or_else(|| fail("--track is required"))?,
                    "track",
                )?;
                let brief = option(args, "--brief")?
                    .map(|s| required(s, "brief"))
                    .transpose()?
                    .unwrap_or_default();
                let fixes = option(args, "--fixes")?
                    .map(|s| required(s, "fixes"))
                    .transpose()?;
                let routing_arg = option(args, "--routing").map_err(|e| {
                    Failure::new(
                        "invalid_argument",
                        format!("invalid_argument: {}", e.message),
                    )
                })?;
                let reason_arg = option(args, "--reason").map_err(|e| {
                    Failure::new(
                        "invalid_argument",
                        format!("invalid_argument: {}", e.message),
                    )
                })?;
                if routing_arg.is_some() != reason_arg.is_some()
                    || (routing_arg.is_some() && fixes.is_none())
                    || reason_arg.is_some_and(|s| s.trim().is_empty())
                {
                    return Err(Failure::new("invalid_argument", "invalid_argument: --routing and non-empty --reason require each other and --fixes"));
                }
                let explicit = routing_arg
                    .map(|s| -> Res<_> {
                        let (tier, effort) = s.split_once('/').ok_or_else(|| {
                            Failure::new(
                                "invalid_argument",
                                "invalid_argument: routing must be tier/effort",
                            )
                        })?;
                        let tier = crate::codex::routing::parse_tier(tier).map_err(|e| {
                            Failure::new("invalid_argument", format!("invalid_argument: {e}"))
                        })?;
                        if tier == crate::codex::routing::Tier::Luna {
                            return Err(Failure::new(
                                "invalid_argument",
                                "invalid_argument: luna is not valid for an exception",
                            ));
                        }
                        let effort = crate::codex::routing::parse_effort(effort).map_err(|e| {
                            Failure::new("invalid_argument", format!("invalid_argument: {e}"))
                        })?;
                        Ok((tier, effort))
                    })
                    .transpose()?;
                if fixes.is_some() && brief.is_empty() {
                    return Err(fail("--fixes requires --brief"));
                }
                let row = Unit {
                    id,
                    track,
                    state: "pending".into(),
                    branch: String::new(),
                    pr: String::new(),
                    sha: String::new(),
                    brief,
                };
                if fixes.is_none() {
                    validate_add_brief(store, &row)?;
                }
                // The readiness scan of `--fixes` reads the evidence of every unit, so it runs
                // before the lock, on a plan that is then made again under the lock from the units
                // as they are by then. A plan that fails here is left to the lock to refuse.
                let mut scanned = false;
                let mut route_inputs = None;
                if let Some(old) = &fixes {
                    base::require_slug("unit id", old)?;
                    let inputs = changes::RouteInputs::read(store,old,&read_units(store)?)?;
                    inputs.check_route(store,old)?;
                    route_inputs = Some(inputs);
                    let planned = validate_add_brief(store, &row)
                        .and_then(|_| read_units(store))
                        .and_then(|rows| plan_fix(store, rows, &row, old, explicit, reason_arg));
                    if let Ok(FixPlan::Write { .. }) = planned {
                        fix_readiness_scan(store, &row.id)?;
                        scanned = true;
                    }
                }
                crate::orch::hooks::add_brief(store, &row)?;
                let fix_routing = loop {
                    let added = locked(store, force, &mut note, || {
                        if fixes.is_some() {
                            validate_add_brief(store, &row)?;
                        }
                        let mut rows = read_units(store)?;
                        let Some(old) = &fixes else {
                            if rows.iter().any(|u| u.id == row.id) {
                                return Err(fail(format!("unit {} already exists", row.id)));
                            }
                            rows.push(row.clone());
                            save_units(store, &rows)?;
                            return Ok(Some(None));
                        };
                        let (rows, record, brief_text, updated) =
                            match {
                                if Some(&changes::RouteInputs::read(store,old,&rows)?) != route_inputs.as_ref() {
                                    return Err(Failure::new("conflict", "parent findings or fix round changed during routing"));
                                }
                                plan_fix(store, rows, &row, old, explicit, reason_arg)?
                            } {
                                FixPlan::Rounds(error) => {
                                    add_adjudication_locked(store, "fix_rounds", old)?;
                                    return Err(error);
                                }
                                FixPlan::Write {
                                    rows,
                                    record,
                                    brief_text,
                                    updated,
                                } => (rows, record, brief_text, updated),
                            };
                        if !scanned {
                            // The plan before the lock failed but this one passes: scan, unlocked.
                            return Ok(None);
                        }
                        use crate::codex::routing;
                        // Validate existing evidence before either write.
                        crate::orch::evidence(store, &row.id)?;
                        let original_units = std::fs::read(store.join("units.tsv")).map_err(io)?;
                        let evidence_path = store
                            .join("reports")
                            .join(format!("{}.evidence.tsv", row.id));
                        let original_evidence = match std::fs::read(&evidence_path) {
                            Ok(v) => Some(v),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                            Err(e) => return Err(io(e)),
                        };
                        let fix_path = routing::fix_record_path(store, &row.id);
                        let original_fix = match std::fs::read(&fix_path) {
                            Ok(v) => Some(v),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                            Err(e) => return Err(io(e)),
                        };
                        fix_crash_point("fix_prepared");
                        save_units(store, &rows)?;
                        fix_crash_point("fix_units");
                        let appended = crate::orch::append_evidence_locked(
                            store,
                            &row.id,
                            &crate::orch::Evidence {
                                kind: crate::orch::FIXES_KIND.into(),
                                command: old.clone(),
                                exit_code: 0,
                                commit: String::new(),
                                ts: base::now_iso(),
                            },
                        );
                        let result = appended
                            .and_then(|_| {
                                fix_crash_point("fix_evidence");
                                routing::write_fix(store, &record)
                            })
                            .and_then(|_| {
                                fix_crash_point("fix_routing");
                                if updated != brief_text {
                                    // Test-only final-write failure, gated like crash_point.
                                    if cfg!(debug_assertions)
                                        && std::env::var("AXIOM_TEST_FAIL_FIX_BRIEF_WRITE")
                                            .ok().as_deref() == Some("1")
                                    {
                                        return Err(io(std::io::Error::new(
                                            std::io::ErrorKind::PermissionDenied,
                                            "injected fix brief write failure",
                                        )));
                                    }
                                    base::atomic_write(Path::new(&row.brief), updated.as_bytes())
                                        .map_err(io)?;
                                }
                                fix_crash_point("fix_brief");
                                Ok(())
                            });
                        if let Err(error) = result {
                            base::atomic_write(&store.join("units.tsv"), &original_units)
                                .map_err(io)?;
                            for (path, original) in [
                                (&evidence_path, original_evidence),
                                (&fix_path, original_fix),
                            ] {
                                if let Some(bytes) = original {
                                    base::atomic_write(path, &bytes).map_err(io)?;
                                } else if let Err(e) = std::fs::remove_file(path) {
                                    if e.kind() != std::io::ErrorKind::NotFound {
                                        return Err(io(e));
                                    }
                                }
                            }
                            return Err(error);
                        }
                        Ok(Some(Some(record)))
                    })?;
                    match added {
                        Some(record) => break record,
                        None => {
                            fix_readiness_scan(store, &row.id)?;
                            scanned = true;
                        }
                    }
                };
                let next = crate::orch::next_step_for(store, &row.id)?;
                let mut value = serde_json::to_value(&row).unwrap();
                value["next"] = serde_json::json!(next);
                if let Some(old) = fixes {
                    value["fixes"] = serde_json::json!(old);
                }
                let mut text = format!("{}\n{next}", unit_line(&row));
                if let Some(r) = fix_routing {
                    let rule = serde_json::to_value(r.rule).unwrap();
                    let tier = serde_json::to_value(r.tier).unwrap();
                    let effort = serde_json::to_value(r.effort).unwrap();
                    text.push_str(&format!(
                        "\nrouting {}/{} {}",
                        tier.as_str().unwrap(),
                        effort.as_str().unwrap(),
                        rule.as_str().unwrap()
                    ));
                    value["routing"] = serde_json::json!({"tier": tier, "effort": effort, "rule": rule, "reason": r.reason, "parent": {"tier": r.parent_tier, "effort": r.parent_effort}});
                }
                Ok(emit(value, text, json))
            }
            ("unit", "set") => {
                let id = required(arg(args, 2)?, "unit id")?;
                let state = required(
                    option(args, "--state")?.ok_or_else(|| fail("--state is required"))?,
                    "state",
                )?;
                if state == "built" || state == "verified" {
                    return Err(fail(format!(
                        "state {state} is derived from evidence; it cannot be set"
                    )));
                }
                if state.starts_with(SUPERSEDED) {
                    return Err(fail(
                        "state superseded is recorded by orch unit supersede <unit> --by <unit>",
                    ));
                }
                let row = locked(store, force, &mut note, || {
                    let mut rows = read_units(store)?;
                    let u = rows
                        .iter_mut()
                        .find(|u| u.id == id)
                        .ok_or_else(|| Failure::new("not_found", format!("unit {id} not found")))?;
                    u.refuse_superseded()?;
                    if u.state == "verified" {
                        return Err(fail(format!(
                            "unit {id} is verified; its state follows its evidence and cannot be set"
                        )));
                    }
                    u.state = state;
                    if let Some(v) = option(args, "--branch")? {
                        u.branch = required(v, "branch")?;
                    }
                    if let Some(v) = option(args, "--sha")? {
                        u.sha = required(v, "SHA")?;
                    }
                    if let Some(v) = option(args, "--pr")? {
                        if v.parse::<u64>().ok().filter(|n| *n > 0).is_none() {
                            return Err(fail("PR must be a positive integer"));
                        }
                        u.pr = v.into();
                    }
                    let out = u.clone();
                    save_units(store, &rows)?;
                    Ok(out)
                })?;
                Ok(emit(
                    serde_json::to_value(&row).unwrap(),
                    unit_line(&row),
                    json,
                ))
            }
            ("unit", "supersede") => {
                let id = required(arg(args, 2)?, "unit id")?;
                let by = required(&required_option(args, "--by")?, "--by")?;
                let (row, scan) = locked(store, force, &mut note, || supersede(store, &id, &by))?;
                let next = scan.next_step(&by)?;
                let mut value = serde_json::to_value(&row).unwrap();
                value["next"] = serde_json::json!(next);
                Ok(emit(value, format!("{}\n{next}", unit_line(&row)), json))
            }
            ("unit", "get") => {
                let id = required(arg(args, 2)?, "unit id")?;
                let row = read_units(store)?
                    .into_iter()
                    .find(|u| u.id == id)
                    .ok_or_else(|| Failure::new("not_found", format!("unit {id} not found")))?;
                Ok(emit(
                    serde_json::to_value(&row).unwrap(),
                    unit_line(&row),
                    json,
                ))
            }
            ("unit", "list") => {
                let state = option(args, "--state")?;
                let track = option(args, "--track")?;
                let rows: Vec<_> = read_units(store)?
                    .into_iter()
                    .filter(|u| {
                        state.is_none_or(|s| u.state == s || u.state_name() == s)
                            && track.is_none_or(|s| u.track == s)
                    })
                    .collect();
                let mut lines: Vec<_> = rows.iter().take(4).map(unit_line).collect();
                if rows.len() > 4 {
                    lines.push(format!("... {} more; use --json", rows.len() - 4));
                }
                let compact = if lines.is_empty() {
                    "(no units)".into()
                } else {
                    lines.join("\n")
                };
                Ok(emit(serde_json::to_value(rows).unwrap(), compact, json))
            }
            ("unit", "counts") => {
                let mut counts = std::collections::BTreeMap::<String, usize>::new();
                for u in read_units(store)? {
                    *counts.entry(u.state_name().to_string()).or_default() += 1;
                }
                let compact = if counts.is_empty() {
                    "none".into()
                } else {
                    counts
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                Ok(emit(serde_json::to_value(counts).unwrap(), compact, json))
            }
            ("inbox", "push") => {
                let (v, name) = locked(store, force, &mut note, || {
                    push(
                        store,
                        arg(args, 2)?,
                        arg(args, 3)?,
                        arg(args, 4)?,
                        option(args, "--report")?,
                    )
                })?;
                Ok(emit(
                    v.clone(),
                    format!(
                        "{}\t{}\t{name}",
                        v["unit"].as_str().unwrap_or(""),
                        v["status"].as_str().unwrap_or("")
                    ),
                    json,
                ))
            }

            ("ledger", "record") => {
                let pr = pr(arg(args, 2)?)?;
                let sha = required(arg(args, 3)?, "SHA")?;
                let verdict = arg(args, 4)?;
                if !VERDICTS.contains(&verdict) {
                    return Err(fail("verdict must be live-ui-verified, unit-test-verified, type-check-only, verifier-blocked, or verifier-failed"));
                }
                let evidence = required(&required_option(args, "--evidence")?, "evidence")?;
                let verifier = option(args, "--verifier")?
                    .map(|s| required(s, "verifier"))
                    .transpose()?
                    .unwrap_or_default();
                let row = serde_json::json!({"pr":pr,"sha":sha,"verdict":verdict,"evidence":evidence,"verifier":verifier,"ts":base::now_iso()});
                locked(store, force, &mut note, || {
                    let mut rows = ledger(store)?;
                    if let Some(i) = rows
                        .iter()
                        .position(|r| r["pr"] == row["pr"] && r["sha"] == row["sha"])
                    {
                        rows[i] = row.clone()
                    } else {
                        rows.push(row.clone())
                    }
                    save_ledger(store, &rows)
                })?;
                Ok(emit(
                    row.clone(),
                    format!(
                        "{}\t{}\t{}",
                        cell(&row, "pr"),
                        cell(&row, "sha"),
                        cell(&row, "verdict")
                    ),
                    json,
                ))
            }
            ("ledger", "check") => {
                let pr = pr(arg(args, 2)?)?;
                let sha = required(arg(args, 3)?, "SHA")?;
                let row = ledger(store)?
                    .into_iter()
                    .find(|r| cell(r, "pr") == pr && cell(r, "sha") == sha);
                match row {
                    Some(r) => Ok(emit(r.clone(), cell(&r, "verdict"), json)),
                    None => {
                        ledger_missing = true;
                        return Ok(emit(
                            serde_json::json!({"pr":pr,"sha":sha,"verdict":"NOT-VERIFIED"}),
                            "NOT-VERIFIED".into(),
                            json,
                        ));
                    }
                }
            }
            ("ledger", "summary") => {
                let v = counts(ledger(store)?.iter().map(|r| cell(r, "verdict")));
                Ok(emit(v.clone(), count_line(&v), json))
            }
            ("inbox", "count") => {
                let n = pointers(store)?.len();
                Ok(emit(serde_json::json!({"count":n}), n.to_string(), json))
            }
            ("inbox", "drain") => {
                let peek = args.iter().any(|a| a == "--peek");
                let read = || -> Res<Vec<serde_json::Value>> {
                    let mut rows = Vec::new();
                    for (path, row) in pointer_files(store)? {
                        if !peek {
                            remove_pointer(&path)?;
                        }
                        rows.push(row);
                    }
                    Ok(rows)
                };
                let rows = if peek {
                    read()?
                } else {
                    locked(store, force, &mut note, read)?
                };
                let compact = rows_display(
                    &rows,
                    |r| {
                        ["ts", "agent", "unit", "status", "report"]
                            .iter()
                            .map(|k| cell(r, k))
                            .collect::<Vec<_>>()
                            .join("\t")
                    },
                    "(empty)",
                    None,
                );
                Ok(emit(serde_json::json!(rows), compact, json))
            }
            ("gate", "park") => {
                let id = line(arg(args, 2)?, "gate id")?;
                let q = line(&required_option(args, "--question")?, "question")?;
                let o = line(&required_option(args, "--options")?, "options")?;
                let d = line(&required_option(args, "--default")?, "default")?;
                let row = serde_json::json!({"kind":"open","id":id,"question":q,"options":o,"defaultAnswer":d});
                crate::orch::hooks::registry_change(args, "gate_park", row.clone())?;
                locked(store, force, &mut note, || {
                    let mut rows = gates(store)?;
                    if let Some(i) = rows.iter().position(|r| r["id"] == row["id"]) {
                        rows[i] = row.clone()
                    } else {
                        rows.push(row.clone())
                    }
                    save_gates(store, &rows)
                })?;
                Ok(emit(
                    row.clone(),
                    format!("{}\topen", cell(&row, "id")),
                    json,
                ))
            }
            ("gate", "resolve") => {
                let id = line(arg(args, 2)?, "gate id")?;
                let answer = line(&required_option(args, "--answer")?, "answer")?;
                crate::orch::hooks::registry_change(args, "gate_resolve", serde_json::json!({"id":id,"answer":answer}))?;
                let row = locked(store, force, &mut note, || {
                    let mut rows = gates(store)?;
                    let r = rows
                        .iter_mut()
                        .find(|r| cell(r, "id") == id)
                        .ok_or_else(|| Failure::new("not_found", format!("gate {id} not found")))?;
                    r["kind"] = serde_json::json!("resolved");
                    r["answer"] = serde_json::json!(answer);
                    let out = r.clone();
                    save_gates(store, &rows)?;
                    Ok(out)
                })?;
                Ok(emit(
                    row.clone(),
                    format!("{}\tresolved\t{}", id, cell(&row, "answer")),
                    json,
                ))
            }
            ("gate", "list") => {
                let rows: Vec<_> = gates(store)?
                    .into_iter()
                    .filter(|r| cell(r, "kind") == "open")
                    .collect();
                let compact = rows_display(
                    &rows,
                    |r| {
                        ["id", "question", "options", "defaultAnswer"]
                            .iter()
                            .map(|k| cell(r, k))
                            .collect::<Vec<_>>()
                            .join("\t")
                    },
                    "(no open gates)",
                    Some(4),
                );
                Ok(emit(serde_json::json!(rows), compact, json))
            }
            ("standing", "show") => {
                let rows = standing(store)?;
                let compact = rows_display(
                    &rows,
                    |r| format!("{}. {}", r["number"], cell(r, "line")),
                    "(no standing orders)",
                    Some(4),
                );
                Ok(emit(serde_json::json!(rows), compact, json))
            }
            ("standing", "add") => {
                let value = line(arg(args, 2)?, "standing order")?;
                crate::orch::hooks::registry_change(args, "standing_add", serde_json::json!({"line":value}))?;
                let row = locked(store, force, &mut note, || {
                    let mut rows = standing(store)?;
                    let row = serde_json::json!({"number":rows.len()+1,"line":value});
                    rows.push(row.clone());
                    let text = rows
                        .iter()
                        .map(|r| format!("{}. {}\n", r["number"], cell(r, "line")))
                        .collect::<String>();
                    write(store, "preferences.md", &text)?;
                    Ok(row)
                })?;
                Ok(emit(
                    row.clone(),
                    format!("{}. {}", row["number"], cell(&row, "line")),
                    json,
                ))
            }
            ("frontier", "show") => {
                let v = frontier(store)?;
                let prs = v["prs"].as_array().unwrap();
                let list = if prs.is_empty() {
                    "none".into()
                } else {
                    prs.iter()
                        .map(|r| {
                            format!(
                                "{}#{}@{}:{}",
                                cell(r, "branches"),
                                r["pr"],
                                cell(r, "sha"),
                                cell(r, "state")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                };
                let lowest = if v["lowestUnmerged"].is_null() {
                    "none".into()
                } else {
                    v["lowestUnmerged"].to_string()
                };
                Ok(emit(
                    v.clone(),
                    format!(
                        "generation={} prs={} lowest-unmerged={}",
                        v["generation"], list, lowest
                    ),
                    json,
                ))
            }
            ("status", _) => {
                let (v, compact) = locked(store, force, &mut note, || status(store))?;
                Ok(emit(v, compact, json))
            }
            ("frontier", "set") => Err(fail("frontier set is not supported")),
            ("map", "amend") => {
                let module = arg(args, 2)?;
                base::require_slug("module", module)?;
                let amendment = std::fs::read_to_string(required_option(args, "--text")?).map_err(io)?;
                if amendment.trim().is_empty() {
                    return Err(fail("amendment text must not be empty"));
                }
                let repo = option(args, "--repo")?.map(Path::new);
                locked(store, force, &mut note, || amend_map(store, repo, module, &amendment))?;
                Ok(emit(serde_json::json!({"module":module,"amended":true}), format!("amended {module}"), json))
            }
            ("map", _) => {
                let map_path = store.join("modules.md");
                #[cfg(test)]
                crate::orch::evidence::read_count::map();
                let text = std::fs::read_to_string(&map_path).map_err(|e| {
                    Failure::new("io", format!("cannot read {}: {e}", map_path.display()))
                })?;
                let plan_path = store.join("astra").join("plan-final.md");
                let plan = match std::fs::read_to_string(&plan_path) {
                    Ok(text) => Some(text),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => {
                        return Err(Failure::new(
                            "io",
                            format!("cannot read {}: {e}", plan_path.display()),
                        ))
                    }
                };
                let repo = option(args, "--repo")?.map(Path::new);
                if repo.is_some_and(|p| !p.is_dir()) {
                    return Err(fail("--repo must be an existing directory"));
                }
                let problems = crate::orch::lint_map(&text, plan.as_deref(), repo);
                if !problems.is_empty() {
                    let mut message = format!(
                        "modules.md has {} problems; fix them all, then run orch map again:",
                        problems.len()
                    );
                    for p in problems {
                        message.push_str(&format!(
                            "\n- {}{}: {}",
                            p.module.map(|m| format!("{m}: ")).unwrap_or_default(),
                            p.kind,
                            p.message
                        ));
                    }
                    return Err(fail(message));
                }
                if repo.is_none() {
                    note.push_str("paths not checked: pass --repo <dir>\n");
                }
                let map = crate::orch::parse_map(&text).map_err(fail)?;
                let mut map_json = serde_json::to_value(&map).unwrap();
                for module in map_json["modules"].as_array_mut().unwrap() {
                    let module = module.as_object_mut().unwrap();
                    module.remove("new_paths");
                    module.remove("shared_owner");
                }
                Ok(emit(
                    map_json,
                    map.modules
                        .iter()
                        .map(|m| {
                            format!("{}\t{}\t{}", m.id, m.depends.join(","), m.paths.join(","))
                        })
                        .collect::<Vec<_>>()
                        .join("\n"),
                    json,
                ))
            }
            ("module-context", _) => {
                let module = arg(args, 1)?;
                let repo = option(args, "--repo")?.ok_or_else(|| fail("--repo is required"))?;
                let context = crate::orch::module_context(store, module, Path::new(repo))?;
                Ok(emit(
                    serde_json::to_value(&context).unwrap(),
                    crate::orch::render_module_context(&context),
                    json || args.iter().any(|arg| arg == "--json"),
                ))
            }
            _ => {
                if let Some(out) = crate::orch::commands::run_extra(store, args, json) {
                    extra_output = Some(out);
                    return Ok(String::new());
                }
                Err(fail(format!(
                    "unknown command {}; commands: {COMMANDS}",
                    args.iter().take(2).cloned().collect::<Vec<_>>().join(" ")
                )))
            }
        }
    })();
    if let Some(out) = extra_output {
        return out;
    }
    match result {
        Ok(stdout) => Output {
            exit_code: if ledger_missing { 2 } else { 0 },
            stdout,
            stderr: note,
        },
        Err(e) => Output {
            exit_code: if e.kind == "not_found" { 2 } else { 1 },
            stdout: String::new(),
            stderr: format!("{note}error: {}\n", e.message),
        },
    }
}
