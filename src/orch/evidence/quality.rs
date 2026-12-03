use super::*;

/// The command a `lint` row records: the engine runs the rules of `axiom lint --code` in process.
const CODE_LINT: &str = "axiom lint --code";

/// The toolchain manifests `type_check` reads at the repository root.
const MANIFESTS: &str = "Cargo.toml, pyproject.toml, setup.py, setup.cfg, requirements.txt, package.json with a typecheck script, tsconfig.json or go.mod";

/// Paths the Python build check skips: dot directories, virtual environments and installed
/// packages.
const PYTHON_SKIP: &str = r"[\\/](\.|venv[\\/]|node_modules[\\/]|site-packages[\\/])";

const TYPES_SCRATCH: &str = if cfg!(windows) { "%AXIOM_TYPES_SCRATCH%" } else { "$AXIOM_TYPES_SCRATCH" };

pub(in crate::orch) fn type_environment(dir: &Path) -> Vec<(String, String)> {
    [
        ("AXIOM_TYPES_SCRATCH", dir.to_string_lossy().into_owned()),
        ("GOPROXY", "off".into()),
        ("GONOPROXY", "none".into()),
        ("GOSUMDB", "off".into()),
        ("GOTOOLCHAIN", "local".into()),
        ("GOFLAGS", "-mod=readonly".into()),
        ("npm_config_update_notifier", "false".into()),
    ].into_iter().map(|(key, value)| (key.to_owned(), value)).collect()
}

/// The installed rules of `axiom lint --code` (brief_gate::code_lint).
use crate::orch::brief_gate::CandidateLint as Lint;

/// Runs the type check where the VERIFY that produced the tree built, with the type environment.
pub(in crate::orch) type RunTypes<'a> = &'a dyn Fn(&str) -> Res<ShellRun>;

/// The interpreter of the checkout's own `.venv` when it has one, else the one on PATH.
fn python(repo: &Path) -> Res<&'static str> {
    let venv = if cfg!(windows) { r".venv\Scripts\python.exe" } else { ".venv/bin/python" };
    Ok(if repo.join(venv).try_exists().map_err(io)? {
        venv
    } else if cfg!(windows) {
        "python"
    } else {
        "python3"
    })
}

/// The project's own build or type checks, chosen by the toolchain manifests at the repository
/// root and joined into one command; None when no known toolchain marks the repository.
fn type_check(repo: &Path) -> Res<Option<String>> {
    let has = |name: &str| repo.join(name).try_exists().map_err(io);
    let mut checks = Vec::new();
    if has("Cargo.toml")? {
        checks.push("cargo check --locked --offline".to_owned());
    }
    if has("pyproject.toml")? || has("setup.py")? || has("setup.cfg")? || has("requirements.txt")? {
        checks.push(format!("{} -I -X \"pycache_prefix={TYPES_SCRATCH}/pycache\" -m compileall -q -x \"{PYTHON_SKIP}\" .", python(repo)?));
    }
    if has("package.json")? {
        let typecheck = std::fs::read(repo.join("package.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|manifest| manifest["scripts"]["typecheck"].is_string());
        if typecheck {
            checks.push("npm --offline run --silent typecheck".to_owned());
        } else if has("tsconfig.json")? {
            checks.push("npx --offline --no-install tsc --noEmit".to_owned());
        }
    }
    if has("go.mod")? {
        checks.push(format!("go build -o \"{TYPES_SCRATCH}/\" ./..."));
    }
    Ok((!checks.is_empty()).then(|| checks.join(" && ")))
}

fn lint_tree(snapshot: &str) -> Option<&str> {
    snapshot
        .strip_prefix("tree:")
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// `axiom lint --code` from the attempt's run tree to the VERIFY tree: exit 0 when clean, 1 with
/// findings, 2 when the lint could not run. Comment findings are left to the CommentSicko lane,
/// which the pre-review lint runs before the proof gate. None before the lint is installed.
fn code_lint(repo: &Path, rows: &[Evidence], tree: &str, lint: Option<Lint>, scope: &[String]) -> Res<Option<(i32, String)>> {
    let Some(lint) = lint else {
        return Ok(None);
    };
    let base = rows.iter().rfind(|r| r.kind == "run").and_then(|r| lint_tree(&r.commit));
    let (Some(base), Some(head)) = (base, lint_tree(tree)) else {
        return Ok(Some((2, "no run tree and VERIFY tree to lint between".into())));
    };
    let record = match std::fs::read(repo.join("docs/investigation/council/record.json")) {
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(record) => Some(record),
            Err(e) => return Ok(Some((2, format!("invalid council record: {e}")))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(e)),
    };
    let layers = record.as_ref().and_then(|r| r.pointer("/structure/layers"));
    Ok(Some(match lint(repo, base, head, layers, None, &|path| crate::orch::parse::covers(scope, path)) {
        Err(e) => (2, format!("{}: {}", e.kind, e.message)),
        Ok(found) => {
            let blocking: Vec<_> = found.iter().filter(|row| row["lane"] != "comment-sicko").collect();
            let text = blocking
                .iter()
                .map(|row| row["for_worker"].as_str().map_or_else(|| row.to_string(), str::to_owned))
                .collect::<String>();
            (i32::from(!blocking.is_empty()), text)
        }
    }))
}

/// The type check in a numbered pool lane, as `orch verify` runs its VERIFY.
fn pool_types(store: &Path, unit: &str, repo: &Path, command: &str) -> Res<ShellRun> {
    let dir = scratch_dir(store, &[unit, &format!("types-{}", base::unique())]);
    let module = unit_module(store, unit)?;
    run_scratch_with(store, command, repo, &dir, Build::Lane(&module), &type_environment(&dir)).map(|(result, _)| result)
}

pub(in crate::orch) fn pool_quality_rows(store: &Path, unit: &str, repo: &Path, tree: &str) -> Res<Vec<Evidence>> {
    let run = |command: &str| pool_types(store, unit, repo, command);
    quality_rows(store, unit, repo, tree, &run)
}

pub(in crate::orch) fn quality_rows(store: &Path, unit: &str, repo: &Path, tree: &str, run: RunTypes) -> Res<Vec<Evidence>> {
    quality_runs(store, unit, repo, tree, &evidence(store, unit)?, &|_| false, run, crate::orch::brief_gate::code_lint())
}

/// Recovery for a VERIFY row recorded without its quality rows (recorded before they existed,
/// or by a finish cut between the two): runs the checks the latest passing VERIFY row on
/// `tree` still lacks, the type check in a pool lane, and lets `append` store them. Runs
/// already recorded after that row are not repeated.
pub(in crate::orch) fn record_quality(
    store: &Path,
    unit: &str,
    repo: &Path,
    tree: &str,
    append: &dyn Fn(&[Evidence]) -> Res<()>,
) -> Res<()> {
    let run = |command: &str| pool_types(store, unit, repo, command);
    record_quality_with(store, unit, repo, tree, append, &run, crate::orch::brief_gate::code_lint())
}

pub(in crate::orch) fn record_quality_with(
    store: &Path,
    unit: &str,
    repo: &Path,
    tree: &str,
    append: &dyn Fn(&[Evidence]) -> Res<()>,
    run: RunTypes,
    lint: Option<Lint>,
) -> Res<()> {
    let rows = evidence(store, unit)?;
    let since = rows
        .iter()
        .rposition(|r| r.kind == "verify" && r.exit_code == 0 && r.commit == tree)
        .ok_or_else(|| invalid(format!("unit {unit} has no passing VERIFY on {tree}")))?;
    let (before, after) = rows.split_at(since + 1);
    let done = |kind: &str| after.iter().any(|r| r.kind == kind && r.commit == tree);
    let found = quality_runs(store, unit, repo, tree, before, &done, run, lint)?;
    if found.is_empty() {
        return Ok(());
    }
    append(&found)
}

/// For a unit the proof gate holds to the Quality class: the project's build or type check
/// (`types`, through `run`) and `axiom lint --code` from the latest run tree in `before`
/// (`lint`), each skipped when `done`, as rows on `tree`. Each output is kept in the unit's
/// reports; the scope must still be `tree` after a build. When no known toolchain marks the
/// repository, no types row is recorded: the report says why, and the gate keeps refusing for
/// the missing project build. Other classes get no rows: the gate does not read them there.
fn quality_runs(
    store: &Path,
    unit: &str,
    repo: &Path,
    tree: &str,
    before: &[Evidence],
    done: &dyn Fn(&str) -> bool,
    run: RunTypes,
    lint: Option<Lint>,
) -> Res<Vec<Evidence>> {
    if !crate::orch::proof::quality_class(store, unit, repo, tree, before)? {
        return Ok(Vec::new());
    }
    let reports = store.join("reports");
    let mut found = Vec::new();
    if !done("types") {
        let report = reports.join(format!("{unit}.types.txt"));
        match type_check(repo)? {
            Some(command) => {
                let scope = &[".".to_owned()];
                let before_check = required_snapshot(repo, scope)?;
                if required_snapshot(repo, &unit_brief(store, unit)?.scope)? != tree {
                    return Err(Failure::new("validation_key_stale", "candidate changed before the type check"));
                }
                let mut result = run(&command)?;
                let mut exit = if result.timed_out && result.exit_code == 0 { 124 } else { result.exit_code };
                if required_snapshot(repo, scope)? != before_check {
                    exit = 1;
                    result.output.push_str("\nThe working tree changed during the type check.\n");
                }
                base::atomic_write(&report, result.output.as_bytes()).map_err(io)?;
                found.push(row("types", &command, exit, tree.to_owned()));
            }
            None => {
                let why = format!("No build or type check is known for this repository: none of {MANIFESTS} is at its root.\n");
                base::atomic_write(&report, why.as_bytes()).map_err(io)?;
            }
        }
    }
    if !done("lint") && lint.is_some() {
        if let Some((exit, text)) = code_lint(repo, before, tree, lint, &unit_brief(store, unit)?.scope)? {
            base::atomic_write(&reports.join(format!("{unit}.lint.txt")), text.as_bytes()).map_err(io)?;
            found.push(row("lint", CODE_LINT, exit, tree.to_owned()));
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::collections::BTreeSet;

    fn git(repo: &Path, args: &[&str]) {
        let out = base::proc::cmd("git").args(args).current_dir(repo).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    fn clean(_: &Path, base: &str, head: &str, _: Option<&Value>, _: Option<&BTreeSet<String>>, _: &dyn Fn(&str) -> bool) -> Res<Vec<Value>> {
        assert_ne!(base, head, "the lint runs from the run tree to the VERIFY tree");
        Ok(Vec::new())
    }

    fn comment_only(_: &Path, _: &str, _: &str, _: Option<&Value>, _: Option<&BTreeSet<String>>, _: &dyn Fn(&str) -> bool) -> Res<Vec<Value>> {
        Ok(vec![json!({"lane":"comment-sicko","for_worker":"comment"})])
    }

    fn slop(_: &Path, _: &str, _: &str, _: Option<&Value>, _: Option<&BTreeSet<String>>, _: &dyn Fn(&str) -> bool) -> Res<Vec<Value>> {
        Ok(vec![json!({"kind":"slop","for_worker":"[RULE S01] at in.txt:1\n"}), json!({"lane":"comment-sicko","for_worker":"comment"})])
    }

    fn unit_store(root: &Path, track: &str) -> PathBuf {
        let store = crate::orch::store_for(root, "demo").unwrap();
        std::fs::create_dir_all(store.join("reports")).unwrap();
        let brief = store.join("one.brief");
        std::fs::write(&brief, "GOAL g\nSCOPE in.txt\nVERIFY echo ok\n").unwrap();
        std::fs::write(
            store.join("units.tsv"),
            format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\t{track}\tpending\t\t\t\t{}\n", brief.display()),
        )
        .unwrap();
        store
    }

    fn repo(root: &Path) -> PathBuf {
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("in.txt"), "base\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["-c", "user.name=T", "-c", "user.email=t@t", "commit", "-qm", "seed"]);
        repo
    }

    fn never(command: &str) -> Res<ShellRun> {
        panic!("no type check runs here: {command}")
    }

    #[test]
    fn quality_runs_once_per_passing_verify_and_again_after_the_next() {
        let temp = tempfile::tempdir().unwrap();
        let repo = repo(temp.path());
        let store = unit_store(temp.path(), "m");
        let scope = ["in.txt".to_owned()];
        let run_tree = required_snapshot(&repo, &scope).unwrap();
        std::fs::write(repo.join("in.txt"), "changed\n").unwrap();
        let tree = required_snapshot(&repo, &scope).unwrap();
        let add = |kind: &str, commit: &str| {
            crate::orch::append_evidence(&store, "one", &row(kind, "echo ok", 0, commit.into())).unwrap()
        };
        let appended = std::cell::RefCell::new(Vec::new());
        let append = |rows: &[Evidence]| {
            appended.borrow_mut().extend(rows.iter().map(|r| (r.kind.clone(), r.command.clone(), r.exit_code, r.commit.clone())));
            rows.iter().try_for_each(|r| crate::orch::append_evidence(&store, "one", r))
        };
        let record = |lint: Lint| record_quality_with(&store, "one", &repo, &tree, &append, &never, Some(lint));
        add("run", &run_tree);
        assert_eq!(
            record(clean).map_err(|e| e.kind),
            Err("invalid_argument".into()),
            "quality runs belong to a passing VERIFY on the tree"
        );
        add("verify", &tree);
        record(clean).unwrap();
        let lint = |exit| ("lint".to_owned(), CODE_LINT.to_owned(), exit, tree.clone());
        assert_eq!(
            *appended.borrow(),
            vec![lint(0)],
            "a repository with no known build gets the lint run only, on the VERIFY tree"
        );
        let why = std::fs::read_to_string(store.join("reports/one.types.txt")).unwrap();
        assert!(why.contains("Cargo.toml") && why.contains("go.mod"), "the report says why no types row exists: {why}");
        record(slop).unwrap();
        assert_eq!(appended.borrow().len(), 1, "a recovered finish must not repeat recorded runs");
        add("verify", &tree);
        record(comment_only).unwrap();
        assert_eq!(appended.borrow()[1], lint(0), "comment findings are the CommentSicko lane's, not a lint failure");
        add("verify", &tree);
        record(slop).unwrap();
        assert_eq!(appended.borrow()[2], lint(1), "a slop finding fails the lint row of the new VERIFY");
        let text = std::fs::read_to_string(store.join("reports/one.lint.txt")).unwrap();
        assert_eq!(text, "[RULE S01] at in.txt:1\n", "the worker reads the blocking findings only");
        add("verify", &tree);
        assert_eq!(
            record_quality_with(&store, "one", &repo, &tree, &append, &never, None).map(|()| appended.borrow().len()),
            Ok(3),
            "before the lint is installed no lint row is recorded, so the gate keeps refusing"
        );
    }

    #[test]
    fn a_project_build_runs_through_the_verify_runner_and_other_classes_get_no_rows() {
        let temp = tempfile::tempdir().unwrap();
        let repo = repo(temp.path());
        std::fs::write(repo.join("go.mod"), "module demo\n").unwrap();
        let tree = required_snapshot(&repo, &["in.txt".to_owned()]).unwrap();
        let ran = std::cell::RefCell::new(Vec::new());
        let run = |command: &str| {
            ran.borrow_mut().push(command.to_owned());
            Ok(ShellRun { exit_code: 2, output: "build failed\n".into(), timed_out: false })
        };
        let store = unit_store(temp.path(), "m");
        let rows = quality_runs(&store, "one", &repo, &tree, &[], &|_| false, &run, None).unwrap();
        let go = format!("go build -o \"{TYPES_SCRATCH}/\" ./...");
        assert_eq!(*ran.borrow(), [go.clone()], "the type check runs through the VERIFY's runner");
        assert_eq!(
            rows.iter().map(|r| (r.kind.as_str(), r.command.as_str(), r.exit_code)).collect::<Vec<_>>(),
            [("types", go.as_str(), 2)]
        );
        assert_eq!(std::fs::read_to_string(store.join("reports/one.types.txt")).unwrap(), "build failed\n");
        let perf = unit_store(&temp.path().join("perf"), "perf");
        assert_eq!(
            quality_runs(&perf, "one", &repo, &tree, &[], &|_| false, &run, None).unwrap(),
            Vec::<Evidence>::new(),
            "a perf unit is not held to the Quality class's runs"
        );
        assert_eq!(ran.borrow().len(), 1);
    }

    #[test]
    fn the_type_check_follows_the_toolchain_manifests() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        let python = if cfg!(windows) { "python" } else { "python3" };
        let compile = |python: &str| format!("{python} -I -X \"pycache_prefix={TYPES_SCRATCH}/pycache\" -m compileall -q -x \"{PYTHON_SKIP}\" .");
        assert_eq!(type_check(repo).unwrap(), None, "no manifest, no known check");
        std::fs::write(repo.join("package.json"), "{\"scripts\":{\"test\":\"jest\"}}").unwrap();
        assert_eq!(type_check(repo).unwrap(), None, "plain JavaScript has no known type check");
        std::fs::write(repo.join("tsconfig.json"), "{}").unwrap();
        assert_eq!(type_check(repo).unwrap().as_deref(), Some("npx --offline --no-install tsc --noEmit"));
        std::fs::write(repo.join("package.json"), "{\"scripts\":{\"typecheck\":\"tsc -b\"}}").unwrap();
        assert_eq!(type_check(repo).unwrap().as_deref(), Some("npm --offline run --silent typecheck"), "the project's own script wins");
        std::fs::remove_file(repo.join("package.json")).unwrap();
        std::fs::remove_file(repo.join("tsconfig.json")).unwrap();
        for manifest in ["requirements.txt", "setup.cfg", "setup.py", "pyproject.toml"] {
            std::fs::write(repo.join(manifest), "").unwrap();
            assert_eq!(type_check(repo).unwrap(), Some(compile(python)), "{manifest}");
            std::fs::remove_file(repo.join(manifest)).unwrap();
        }
        std::fs::write(repo.join("pyproject.toml"), "").unwrap();
        let venv = if cfg!(windows) { r".venv\Scripts\python.exe" } else { ".venv/bin/python" };
        std::fs::create_dir_all(repo.join(venv).parent().unwrap()).unwrap();
        std::fs::write(repo.join(venv), "").unwrap();
        assert_eq!(type_check(repo).unwrap(), Some(compile(venv)), "the checkout's own interpreter");
        std::fs::write(repo.join("Cargo.toml"), "").unwrap();
        std::fs::write(repo.join("go.mod"), "").unwrap();
        assert_eq!(
            type_check(repo).unwrap(),
            Some(format!("cargo check --locked --offline && {} && go build -o \"{TYPES_SCRATCH}/\" ./...", compile(venv))),
            "every toolchain of a mixed repository is checked"
        );
    }
}
