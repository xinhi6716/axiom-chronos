use super::*;

/// The command a `lint` row records: the engine runs the rules of `axiom lint --code` in process.
const CODE_LINT: &str = "axiom lint --code";

/// The installed rules of `axiom lint --code` (brief_gate::code_lint).
type Lint = fn(&Path, &str, &str, Option<&serde_json::Value>, Option<&std::collections::BTreeSet<String>>) -> Res<Vec<serde_json::Value>>;

/// The project's own build or type check, chosen by the toolchain manifest at the repository
/// root; None when no known toolchain marks the repository.
fn type_check(repo: &Path) -> Res<Option<&'static str>> {
    Ok(repo
        .join("Cargo.toml")
        .try_exists()
        .map_err(io)?
        .then_some("cargo check --locked --offline"))
}

fn lint_tree(snapshot: &str) -> Option<&str> {
    snapshot
        .strip_prefix("tree:")
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// `axiom lint --code` from the attempt's run tree to the VERIFY tree: exit 0 when clean, 1 with
/// findings, 2 when the lint could not run. Comment findings are left to the CommentSicko lane,
/// which the pre-review lint runs before the proof gate. None before the lint is installed.
fn code_lint(repo: &Path, rows: &[Evidence], tree: &str, lint: Option<Lint>) -> Res<Option<(i32, String)>> {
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
    Ok(Some(match lint(repo, base, head, layers, None) {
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

/// The rows a passing VERIFY of `unit` on `tree` records with its own row: the checks the
/// proof gate reads, run now (see `quality_runs`).
pub(in crate::orch) fn quality_rows(store: &Path, unit: &str, repo: &Path, tree: &str) -> Res<Vec<Evidence>> {
    quality_runs(store, unit, repo, tree, &evidence(store, unit)?, &|_| false, crate::orch::brief_gate::code_lint())
}

/// Recovery for a VERIFY row recorded without its quality rows (a finish cut between the two):
/// runs the checks the latest passing VERIFY row on `tree` still lacks and lets `append` store
/// them. Runs already recorded after that row are not repeated.
pub(in crate::orch) fn record_quality(
    store: &Path,
    unit: &str,
    repo: &Path,
    tree: &str,
    append: &dyn Fn(&[Evidence]) -> Res<()>,
) -> Res<()> {
    record_quality_with(store, unit, repo, tree, append, crate::orch::brief_gate::code_lint())
}

fn record_quality_with(
    store: &Path,
    unit: &str,
    repo: &Path,
    tree: &str,
    append: &dyn Fn(&[Evidence]) -> Res<()>,
    lint: Option<Lint>,
) -> Res<()> {
    let rows = evidence(store, unit)?;
    let since = rows
        .iter()
        .rposition(|r| r.kind == "verify" && r.exit_code == 0 && r.commit == tree)
        .ok_or_else(|| invalid(format!("unit {unit} has no passing VERIFY on {tree}")))?;
    let (before, after) = rows.split_at(since + 1);
    let done = |kind: &str| after.iter().any(|r| r.kind == kind && r.commit == tree);
    let found = quality_runs(store, unit, repo, tree, before, &done, lint)?;
    if found.is_empty() {
        return Ok(());
    }
    append(&found)
}

/// The project's build or type check (`types`, in the module's build lane) and `axiom lint
/// --code` from the latest run tree in `before` (`lint`), each skipped when `done`, as rows on
/// `tree`. Each output is kept in the unit's reports; the scope must still be `tree` after a build.
fn quality_runs(
    store: &Path,
    unit: &str,
    repo: &Path,
    tree: &str,
    before: &[Evidence],
    done: &dyn Fn(&str) -> bool,
    lint: Option<Lint>,
) -> Res<Vec<Evidence>> {
    let reports = store.join("reports");
    let mut found = Vec::new();
    if !done("types") {
        if let Some(command) = type_check(repo)? {
            let dir = scratch_dir(store, &[unit, &format!("types-{}", base::unique())]);
            let (result, _) = run_scratch(store, command, repo, &dir, Build::Lane(&unit_module(store, unit)?))?;
            let exit = if result.timed_out && result.exit_code == 0 { 124 } else { result.exit_code };
            base::atomic_write(&reports.join(format!("{unit}.types.txt")), result.output.as_bytes()).map_err(io)?;
            found.push(row("types", command, exit, tree.to_owned()));
        }
    }
    if !done("lint") {
        if let Some((exit, text)) = code_lint(repo, before, tree, lint)? {
            base::atomic_write(&reports.join(format!("{unit}.lint.txt")), text.as_bytes()).map_err(io)?;
            found.push(row("lint", CODE_LINT, exit, tree.to_owned()));
        }
    }
    // The lint reads stored trees; only the build reads the working tree, so only it can see a
    // candidate that moved on.
    if found.iter().any(|r| r.kind == "types") && required_snapshot(repo, &unit_brief(store, unit)?.scope)? != tree {
        return Err(Failure::new("validation_key_stale", "candidate changed during the quality runs"));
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

    fn clean(_: &Path, base: &str, head: &str, _: Option<&Value>, _: Option<&BTreeSet<String>>) -> Res<Vec<Value>> {
        assert_ne!(base, head, "the lint runs from the run tree to the VERIFY tree");
        Ok(Vec::new())
    }

    fn comment_only(_: &Path, _: &str, _: &str, _: Option<&Value>, _: Option<&BTreeSet<String>>) -> Res<Vec<Value>> {
        Ok(vec![json!({"lane":"comment-sicko","for_worker":"comment"})])
    }

    fn slop(_: &Path, _: &str, _: &str, _: Option<&Value>, _: Option<&BTreeSet<String>>) -> Res<Vec<Value>> {
        Ok(vec![json!({"kind":"slop","for_worker":"[RULE S01] at in.txt:1\n"}), json!({"lane":"comment-sicko","for_worker":"comment"})])
    }

    #[test]
    fn quality_runs_once_per_passing_verify_and_again_after_the_next() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("in.txt"), "base\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["-c", "user.name=T", "-c", "user.email=t@t", "commit", "-qm", "seed"]);
        let store = crate::orch::store_for(temp.path(), "demo").unwrap();
        std::fs::create_dir_all(store.join("reports")).unwrap();
        let brief = store.join("one.brief");
        std::fs::write(&brief, "GOAL g\nSCOPE in.txt\nVERIFY echo ok\n").unwrap();
        std::fs::write(
            store.join("units.tsv"),
            format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\none\tm\tpending\t\t\t\t{}\n", brief.display()),
        )
        .unwrap();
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
        let record = |lint: Lint| record_quality_with(&store, "one", &repo, &tree, &append, Some(lint));
        add("run", &run_tree);
        assert_eq!(
            record(clean).map_err(|e| e.kind),
            Err("invalid_argument".into()),
            "quality runs belong to a passing VERIFY on the tree"
        );
        add("verify", &tree);
        record(clean).unwrap();
        let lint = |exit| ("lint".to_owned(), CODE_LINT.to_owned(), exit, tree.clone());
        assert_eq!(*appended.borrow(), vec![lint(0)], "a repository with no known build gets the lint run only, on the VERIFY tree");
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
            record_quality_with(&store, "one", &repo, &tree, &append, None).map(|()| appended.borrow().len()),
            Ok(3),
            "before the lint is installed no lint row is recorded, so the gate keeps refusing"
        );
    }
}
