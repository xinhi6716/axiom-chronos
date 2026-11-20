use super::*;

fn matrix_tree(repo: &Path, brief: &Brief) -> String {
    snapshot(repo, &brief.test_matrix.iter().map(|r| r.file.clone()).collect::<Vec<_>>())
}
fn matrix_cp(store: &Path, unit: &str, attempt: &str) -> Res<Checkpoint> {
    let path = checkpoint_path(store, unit);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::read(store.join("reports").join(format!("{unit}.{attempt}.red.json")))
            .map_err(|e| Failure::new("red_invalid", format!("matrix row has no engine RED receipt: {e}")))?,
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let cp: Checkpoint = serde_json::from_slice(&bytes)
        .map_err(|e| Failure::new("io", e.to_string()))?;
    if cp.attempt_id != attempt { return Err(Failure::new("red_invalid", "RED attempt mismatch")); }
    Ok(cp)
}
fn matrix_command(store: &Path, unit: &str, attempt: &str, row: &crate::orch::parse::MatrixRow, repo: &Path, kind: &str) -> Res<base::proc::ShellRun> {
    let (home, owner) = crate::orch::store::storage_context(store);
    let scratch = scratch_dir(store, &[unit, attempt, kind, &row.id]);
    crate::storage::ensure_dir(&home, &scratch, crate::storage::Class::Scratch, &owner)?;
    let mut env = base::proc::scratch_env(&scratch).map_err(|e| Failure::new("io", e.to_string()))?;
    let lane = crate::orch::evidence::unit_lane(store, unit, repo)?;
    env.extend(lane.iter().flat_map(|l| l.env()));
    let lease = crate::storage::Ledger::open(&home)?.lease(&scratch)?;
    let result = base::proc::run_shell_env(&row.command, repo, Duration::from_secs(1800), &env);
    drop(lease);
    drop(lane);
    let _ = crate::storage::retention::remove_scratch(&home, &scratch, &owner, "unit_ended", false);
    let result = result?;
    let dir = store.join("reports");
    crate::storage::ensure_dir(&home, &dir, crate::storage::Class::Evidence, &owner)?;
    base::atomic_write(&dir.join(format!("{unit}.{attempt}.{kind}.{}.txt", row.id)), result.output.as_bytes())
        .map_err(|e| Failure::new("io", e.to_string()))?;
    Ok(result)
}
pub(super) fn compile_or_missing(output: &str, code: i32, case: &str) -> bool {
    let o = output.to_lowercase();
    [127,9009].contains(&code) || ["could not compile", "error[e", "syntaxerror", "compilation failed", "not recognized"].iter().any(|s|o.contains(s)) ||
        (!failing_case(output,case) && (o.contains("not found") || o.lines().any(|l|l.trim_start().starts_with("error:"))))
}
pub(super) fn failing_case(output: &str, case: &str) -> bool {
    output.lines().any(|line| {
        let l=line.trim(); let lower=l.to_lowercase();
        l.contains(case) && (lower.starts_with("fail:") || lower.starts_with("failed ") || lower.split_whitespace().any(|s|s=="failed") || lower.ends_with("... fail") || lower.ends_with("... failed") || (lower.starts_with("test ") && lower.ends_with(" failed")))
    })
}
fn passing_tests(output: &str) -> bool {
    output.lines().any(|line| {
        let l=line.trim().to_lowercase();
        (l.starts_with("test ") && l.ends_with(" ... ok")) || l.ends_with(" ... ok") ||
        l.split_whitespace().collect::<Vec<_>>().windows(2).any(|w| w[0].parse::<usize>().is_ok_and(|n|n>0) && matches!(w[1], "passed" | "passed;"))
    }) || (output.lines().any(|l|l.trim()=="OK") && output.lines().any(|l| {
        let words:Vec<_>=l.split_whitespace().collect(); words.len()>=3 && words[0]=="Ran" && words[1].parse::<usize>().is_ok_and(|n|n>0) && words[2].starts_with("test")
    }))
}
/// Only engine-observed RED rows belonging to this checkpoint and test-file tree count.
pub fn validate_red(store: &Path, unit: &str, attempt: &str, repo: &Path) -> Res<bool> {
    let brief=unit_brief(store,unit)?;
    if brief.test_matrix.is_empty() { return Ok(true); }
    let cp=matrix_cp(store,unit,attempt)?;
    let Some(tree)=cp.red_tree else { return Ok(false); };
    if tree.is_empty() || tree!=matrix_tree(repo,&brief) {
        return Err(Failure::new("red_tampered", format!("matrix row {} test files changed after RED", brief.test_matrix[0].id)));
    }
    let rows=evidence(store,unit)?;
    for entry in &brief.test_matrix {
        let command=format!("{attempt}|{}|{}",entry.id,entry.command);
        let output=std::fs::read_to_string(store.join("reports").join(format!("{unit}.{attempt}.red.{}.txt",entry.id))).unwrap_or_default();
        if !rows.iter().skip(cp.evidence_start).any(|r|r.kind=="red" && r.command==command && r.commit==tree && r.exit_code!=0 && !compile_or_missing(&output,r.exit_code,&entry.case) && failing_case(&output,&entry.case)) {
            return Err(Failure::new("red_invalid",format!("matrix row {} has no valid RED for this attempt and tree",entry.id)));
        }
    }
    Ok(true)
}
pub fn record_red(store: &Path, unit: &str, attempt: &str, repo: &Path) -> Res<()> {
    let brief=unit_brief(store,unit)?;
    let tree=matrix_tree(repo,&brief);
    let mut invalid = None;
    for entry in &brief.test_matrix {
        if !repo.join(&entry.file).is_file() {
            return Err(Failure::new("red_invalid",format!("matrix row {} test file is missing",entry.id)));
        }
        let result=matrix_command(store,unit,attempt,entry,repo,"red")?;
        crate::orch::evidence::append_evidence(store,unit,&Evidence{kind:"red".into(),command:format!("{attempt}|{}|{}",entry.id,entry.command),exit_code:result.exit_code,commit:tree.clone(),ts:base::now_iso()})?;
        if result.exit_code==0 || compile_or_missing(&result.output,result.exit_code,&entry.case) || !failing_case(&result.output,&entry.case) {
            if invalid.is_none() { invalid = Some(Failure::new("red_invalid",format!("matrix row {} did not fail a named assertion test",entry.id))); }
        }
    }
    if let Some(error) = invalid { return Err(error); }
    if tree.is_empty() || matrix_tree(repo,&brief)!=tree { return Err(Failure::new("red_invalid","matrix row files changed during RED")); }
    with_lock(store,false,|| {
        let mut cp=matrix_cp(store,unit,attempt)?;
        cp.red_tree=Some(tree);
        let bytes=serde_json::to_vec(&cp).map_err(|e|Failure::new("io",e.to_string()))?;
        base::atomic_write(&store.join("reports").join(format!("{unit}.{attempt}.red.json")),&bytes)
            .map_err(|e|Failure::new("io",e.to_string()))?;
        write_checkpoint(store,&cp)
    })
}
pub fn final_matrix(store: &Path, unit: &str, repo: &Path, attempt: &str) -> Res<()> {
    let brief=unit_brief(store,unit)?;
    if brief.test_matrix.is_empty() { return Ok(()); }
    if !validate_red(store,unit,attempt,repo)? { return Err(Failure::new("red_invalid","matrix row has no engine RED")); }
    let mut failed = None;
    for entry in &brief.test_matrix {
        let result=matrix_command(store,unit,attempt,entry,repo,"matrix")?;
        crate::orch::evidence::append_evidence(store,unit,&Evidence{kind:"matrix".into(),command:format!("{attempt}|{}|{}",entry.id,entry.command),exit_code:result.exit_code,commit:snapshot(repo,&brief.scope),ts:base::now_iso()})?;
        let kind=if result.exit_code!=0 { Some("matrix_failed") } else if !passing_tests(&result.output) { Some("matrix_not_run") } else { None };
        if failed.is_none() { if let Some(kind)=kind { failed=Some(Failure::new(kind,format!("matrix row {} did not pass tests",entry.id))); } }
    }
    validate_red(store,unit,attempt,repo)?;
    if let Some(error) = failed { return Err(error); }
    proof_inputs::record(store,unit)?;
    hooks::reviewer_start(store,&hooks::UnitId::new(unit),repo)?;
    Ok(())
}
