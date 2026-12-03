use crate::{
    base::{self, Failure, Res},
    orch::{report::git, validation, MatrixRow},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[path = "rewrites.rs"]
mod rewrites;

struct Sandbox(PathBuf);
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn invalid(s: impl ToString) -> Failure {
    Failure::new("mutation_probe", s.to_string())
}
fn oid(tree: &str) -> Res<&str> {
    tree.strip_prefix("tree:")
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| invalid("missing mutation snapshot"))
}
fn checkout(repo: &Path, tree: &str, dir: &Path) -> Res<()> {
    fs::create_dir(dir).map_err(super::io)?;
    let index = dir.with_extension("index");
    for args in [
        vec!["read-tree".into(), tree.to_owned()],
        vec![
            "checkout-index".into(),
            "--all".into(),
            format!("--prefix={}/", dir.display()),
        ],
    ] {
        let r = base::proc::cmd("git")
            .current_dir(repo)
            .env("GIT_INDEX_FILE", &index)
            .args(args)
            .output()
            .map_err(super::io)?;
        if !r.status.success() {
            return Err(invalid(String::from_utf8_lossy(&r.stderr)));
        }
    }
    Ok(())
}
fn not_run(leg: &str, reason: impl ToString) -> Value {
    json!({"rewrite":leg,"status":"NOT_RUN","reason":reason.to_string()})
}

pub fn probe(
    store: &Path,
    unit: &str,
    repo: &Path,
    before: &str,
    after: &str,
    rows: &[MatrixRow],
) -> Res<Vec<Value>> {
    base::require_slug("unit", unit)?;
    let before = oid(before)?;
    let after = oid(after)?;
    let files = git(
        repo,
        &[
            "diff-tree",
            "-r",
            "--diff-filter=AM",
            "--name-only",
            "-z",
            before,
            after,
        ],
    )?;
    let prefix = crate::orch::report::project_prefix(repo)?;
    let mut plans = vec![];
    let mut results = vec![];
    for path in std::str::from_utf8(&files)
        .map_err(invalid)?
        .split('\0')
        .filter(|p| p.ends_with(".rs"))
    {
        let Some(rel) = path.strip_prefix(&prefix) else {
            continue;
        };
        if rel.starts_with("tests/") || rel.contains("/tests/") {
            continue;
        }
        let new = String::from_utf8(git(repo, &["show", &format!("{after}:{path}")])?)
            .map_err(invalid)?;
        let prior = git(repo, &["ls-tree", "-z", before, "--", path])?;
        let old = if prior.is_empty() {
            String::new()
        } else {
            String::from_utf8(git(repo, &["show", &format!("{before}:{path}")])?)
                .map_err(invalid)?
        };
        match rewrites::variants(&old, &new) {
            Ok(v) => plans.extend(v.into_iter().map(|v| (rel.to_owned(), v))),
            Err(e) => results.push(not_run("parse", format!("{rel}: {e}"))),
        }
    }
    if !plans.is_empty() && !rows.is_empty() {
        let scratch = store.join("scratch/mutations");
        validation::check_build_space(&scratch)?;
        let full = crate::orch::snapshot(repo, &[".".into()]);
        let full = oid(&full)?;
        let entries = git(repo, &["ls-tree", "-r", "-z", full])?;
        if entries
            .split(|b| *b == 0)
            .any(|e| e.starts_with(b"120000 ") || e.starts_with(b"160000 "))
        {
            return Ok(vec![not_run(
                "checkout",
                "symlink or submodule cannot be isolated",
            )]);
        }
        fs::create_dir_all(&scratch).map_err(super::io)?;
        let root = scratch.join(base::unique());
        fs::create_dir(&root).map_err(super::io)?;
        let root = Sandbox(std::path::absolute(root).map_err(super::io)?);
        let commands = rows
            .iter()
            .map(|r| validation::parse_portable(&r.command))
            .collect::<Res<Vec<_>>>()?;
        let run = |dir: &Path, text: &str| -> Res<base::proc::ShellRun> {
            let target = dir.with_extension("target");
            validation::check_build_space(&target)?;
            let home = dir.with_extension("home");
            let (mut env, _) = validation::scratch_environment(
                &home,
                dir,
                &crate::orch::store::storage_context(store)?.0,
                std::env::var_os("AXIOM_LAYA_ORT_LIB"),
            )?;
            let target = target.to_string_lossy().into_owned();
            env.extend([
                ("CARGO_TARGET_DIR".into(), target.clone()),
                ("CARGO_BUILD_BUILD_DIR".into(), format!("{target}/build")),
                ("CARGO_NET_OFFLINE".into(), "true".into()),
            ]);
            validation::run_portable(
                &validation::parse_portable(text)?,
                dir,
                Duration::from_secs(1800),
                &env,
            )
        };
        let baseline = root.0.join("control");
        checkout(repo, full, &baseline)?;
        let cwd = baseline.join(&prefix);
        for (row, cmd) in rows.iter().zip(&commands) {
            let r = run(&cwd, &cmd.text)?;
            if r.timed_out
                || r.exit_code != 0
                || !r
                    .output
                    .lines()
                    .any(|line| line.contains(&row.case) && line.ends_with(" ... ok"))
            {
                return Ok(vec![not_run(
                    "control",
                    format!("{}: {}", cmd.text, r.output),
                )]);
            }
        }
        for (i, (rel, v)) in plans.into_iter().enumerate() {
            let dir = root.0.join(format!("leg-{i}"));
            checkout(repo, full, &dir)?;
            let cwd = dir.join(&prefix);
            let path = cwd.join(&rel);
            let expected = git(repo, &["show", &format!("{after}:{prefix}{rel}")])?;
            if fs::read_to_string(&path)
                .map_err(super::io)?
                .replace("\r\n", "\n")
                != String::from_utf8(expected)
                    .map_err(invalid)?
                    .replace("\r\n", "\n")
            {
                return Err(Failure::new(
                    "validation_key_stale",
                    "source changed before mutation",
                ));
            }
            fs::write(&path, v.source).map_err(super::io)?;
            let build = run(&cwd, "cargo check --locked --offline --lib")?;
            if build.timed_out || build.exit_code != 0 {
                results.push(not_run(
                    v.kind,
                    format!("library compile {rel}: {}", build.output),
                ));
                continue;
            }
            let mut caught = false;
            let mut unknown = false;
            for (row, cmd) in rows.iter().zip(&commands) {
                let r = run(&cwd, &cmd.text)?;
                if r.exit_code == 0 && !r.timed_out {
                    if !r
                        .output
                        .lines()
                        .any(|line| line.contains(&row.case) && line.ends_with(" ... ok"))
                    {
                        unknown = true;
                        results.push(not_run(
                            v.kind,
                            format!("case {} did not execute", row.case),
                        ));
                    }
                    continue;
                }
                let behavior = r.output.lines().any(|l| {
                    l.contains(&row.case) && (l.contains("FAILED") || l.contains("panicked"))
                });
                let private_compile = v.kind != "revert"
                    && r.output.contains("error[E")
                    && r.output.contains(&format!("`{}`", v.subject));
                if !r.timed_out && (behavior || private_compile) {
                    caught = true;
                    results.push(json!({"status":if v.kind=="revert"{"PASS"}else{"FAIL"},"finding":if v.kind=="revert"{Value::Null}else{json!("implementation_pinned")},"rewrite":v.kind,"case":row.case,"subject":v.subject,"path":rel,"command":cmd.text,"output":r.output}));
                } else {
                    unknown = true;
                    results.push(not_run(
                        v.kind,
                        format!("{}: unclassified test failure: {}", cmd.text, r.output),
                    ));
                }
            }
            if !caught && !unknown {
                let vacuous = v.kind == "revert";
                results.push(json!({"status":if vacuous{"FAIL"}else{"PASS"},"rewrite":v.kind,"subject":v.subject,"path":rel,"finding":if vacuous{json!("vacuous_check")}else{Value::Null}}));
            }
        }
    }
    for kind in ["revert", "rename", "inline", "reorder"] {
        if !results.iter().any(|r| r["rewrite"] == kind) {
            results.push(not_run(kind, "no eligible changed item or behavior row"));
        }
    }
    Ok(results)
}
