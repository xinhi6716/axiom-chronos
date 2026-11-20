use axiom::orch;
use std::{fs, path::Path, sync::Barrier};

fn call(store: &Path, args: &[&str]) -> orch::Output {
    orch::run(store, &args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>(), false, true)
}

const MAP: &str = "## first\nPURPOSE x\nPATHS src/a\nDEPENDS none\nCONTRACT x\nACCEPT test `echo ok`\n\n## second\nPURPOSE y\nPATHS src/b\nDEPENDS first\nCONTRACT y\nACCEPT test `echo ok`\n";

fn unit_fixture(root: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let store = root.join("orchestrate/demo");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let init = std::process::Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap();
    assert!(init.success());
    assert_eq!(call(&store, &["init"]).exit_code, 0);
    let brief = store.join("a.brief");
    fs::write(&brief, "GOAL test\nSCOPE a.txt\nVERIFY echo verified\n").unwrap();
    fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    (store, repo)
}

#[test]
fn fresh_begin_refuses_failed_git_status() {
    let root = tempfile::tempdir().unwrap();
    let (store, repo) = unit_fixture(root.path());
    fs::write(repo.join(".git/index"), b"corrupt index").unwrap();
    let begun = orch::begin_unit(&store, "a", "sol", &repo, false);
    assert_eq!(begun.err().map(|err| err.kind).as_deref(), Some("dirty_baseline"),
        "fresh begin must reject a failed git status before publishing a worker claim");
    assert!(!store.join("checkpoints/a.json").exists());
    assert!(!store.join("receipts/attempts.jsonl").exists());
    assert_eq!(fs::read_to_string(store.join("claims.tsv")).unwrap().lines().count(), 1);
}

#[test]
fn finish_refuses_failed_git_status_and_can_retry_scope_check() {
    let root = tempfile::tempdir().unwrap();
    let (store, repo) = unit_fixture(root.path());
    let orch::Begin::Run { attempt_id, .. } = orch::begin_unit(&store, "a", "sol", &repo, false).unwrap()
        else { panic!("fixture needs a live attempt") };
    let index = repo.join(".git/index");
    let original_index = fs::read(&index).ok();
    let claim = fs::read(store.join("claims.tsv")).unwrap();
    let checkpoint = fs::read(store.join("checkpoints/a.json")).unwrap();
    fs::write(repo.join("outside.txt"), "worker edit").unwrap();
    fs::write(&index, b"corrupt index").unwrap();
    let finish = || orch::finish_unit(&store, "a", &attempt_id, &repo, "sol", "fake", &serde_json::json!({"status":"completed"}));
    assert_eq!(finish().err().map(|err| err.kind).as_deref(), Some("dirty_baseline"),
        "finish must refuse a failed git status before recording scope or verification");
    assert_eq!(fs::read(store.join("claims.tsv")).unwrap(), claim);
    assert_eq!(fs::read(store.join("checkpoints/a.json")).unwrap(), checkpoint);
    assert!(orch::evidence(&store, "a").unwrap().is_empty());
    if let Some(bytes) = original_index { fs::write(&index, bytes).unwrap(); } else { fs::remove_file(&index).unwrap(); }
    let finished = finish().unwrap();
    assert_eq!(finished.outside_scope, ["outside.txt"]);
    assert_eq!(finished.verify_exit, None);
}

#[test]
fn map_amend_inserts_into_target_module() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    fs::write(store.join("modules.md"), MAP).unwrap();
    let amendment = store.join("amendment");
    fs::write(&amendment, "Refine the contract.\n  Preserve the prior clause.").unwrap();
    let out = call(store, &["map", "amend", "first", "--text", amendment.to_str().unwrap()]);
    assert_eq!(out.exit_code, 0, "map amendment must succeed: {}", out.stderr);
    let actual = fs::read_to_string(store.join("modules.md")).unwrap();
    assert!(actual.contains("\nAMENDMENT Refine the contract.\n  Preserve the prior clause.\n\n## second\n"), "amendment must be in the first module: {actual}");
}

#[test]
fn map_amend_refuses_invalid_map_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    let broken = MAP.replace("DEPENDS first", "DEPENDS nonexistent");
    fs::write(store.join("modules.md"), &broken).unwrap();
    let amendment = store.join("amendment");
    fs::write(&amendment, "Clarify the check.").unwrap();
    let out = call(store, &["map", "amend", "first", "--text", amendment.to_str().unwrap()]);
    assert!(out.exit_code != 0 && format!("{}{}", out.stdout, out.stderr).contains("nonexistent"), "map lint must name the missing dependency: {out:?}");
    assert_eq!(fs::read_to_string(store.join("modules.md")).unwrap(), broken);
}

#[test]
fn shared_store_sources_fit_the_size_limit() {
    for (file, text) in [("store.rs", include_str!("../src/orch/store.rs")), ("lifecycle.rs", include_str!("../src/orch/lifecycle.rs"))] {
        assert!(text.lines().count() <= 1000, "{file} must have at most 1,000 lines");
    }
}

#[test]
fn sixteen_thread_appends_lose_no_event() {
    let dir = tempfile::tempdir().unwrap();
    let barrier = Barrier::new(16);
    std::thread::scope(|s| {
        for n in 0..16 {
            let dir = &dir;
            let barrier = &barrier;
            s.spawn(move || {
                barrier.wait();
                axiom::base::events::append_event(dir.path(), "test", None, None, serde_json::json!(n)).unwrap();
            });
        }
    });
    let rows = axiom::base::events::read_events(dir.path(), 0).unwrap();
    assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), (1..=16).collect::<Vec<_>>());
    let mut payloads = rows.iter().map(|r| r.data.as_u64().unwrap()).collect::<Vec<_>>();
    payloads.sort_unstable();
    assert_eq!(payloads, (0..16).collect::<Vec<_>>());
}

#[test]
fn orch_does_not_import_bridge_or_goal() {
    let summary = include_str!("../src/orch/summary.rs");
    let store = include_str!("../src/orch/store.rs");
    assert!(!summary.contains("crate::bridge") && !store.contains("crate::goal"), "bridge tests and Goal data belong outside the orch upward edges");
}

#[test]
fn orch_dispatch_has_no_upper_layer_dependencies() {
    let commands = include_str!("../src/orch/commands.rs");
    for edge in ["crate::laya", "crate::engine::policy", "crate::setup"] {
        assert!(!commands.contains(edge), "CLI composition owns {edge}");
    }
}

#[test]
fn pb46_engine_commands_are_installed_by_cli_composition() {
    let ext = include_str!("../src/orch/ext.rs");
    let compose = include_str!("../src/cli/compose.rs");
    for handler in ["arena::command", "pstack::help_command", "pstack::sharpen_command"] {
        assert!(!ext.contains(handler) && compose.contains(handler),
            "PB-46 requires CLI composition to supply {handler} to orch");
    }
}

#[test]
fn progress_is_a_replayable_attempt_event() {
    use axiom::base::events::*;
    let t = tempfile::tempdir().unwrap();
    let p = Progress { kind: ProgressKind::MatrixEnd, unit:"a".into(), attempt:Some("a-1".into()), detail:serde_json::json!({"case":"finished"}) };
    append_progress(t.path(), &p).unwrap();
    let rows = read_events(t.path(), 0).unwrap();
    assert_eq!(rows.len(), 1, "progress must append an event readable by watch");
    let row = &rows[0];
    assert_eq!(row.unit.as_deref(), Some("a"));
    assert_eq!(row.kind, MATRIX_END);
    assert_eq!(row.data["attempt"], "a-1");
    assert_eq!(row.data["detail"], p.detail);
}

#[test]
#[cfg(debug_assertions)]
fn recursive_store_rank_panics_before_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let first = orch::lock_store(dir.path()).unwrap();
    assert!(std::panic::catch_unwind(|| orch::lock_store(dir.path()).is_err()).is_err(), "a recursive store acquisition must trip the debug rank guard");
    drop(first);
    assert!(orch::lock_store(dir.path()).is_ok());
}

#[test]
fn child_refusal_has_the_rank_error_kind() {
    let dir = tempfile::tempdir().unwrap();
    let err = orch::with_lock(dir.path(),false,|| axiom::base::proc::run_shell("echo should-not-run", dir.path(), std::time::Duration::from_secs(1))).err();
    assert_eq!(err.map(|e| e.kind),Some("child_under_lock".into()));
}

#[test]
fn production_review_packs_pass_through_proof_gate() {
    for file in [include_str!("../src/orch/commands.rs"),include_str!("../src/orch/lifecycle.rs"),include_str!("../src/orch/lifecycle/core/matrix.rs")] {
        assert!(!file.contains("review_pack("), "owned review-pack paths must use the gated reviewer_start hook");
    }
}

#[test]
fn default_fulltest_uses_platform_runner() {
    let dir = tempfile::tempdir().unwrap();
    let args = ["fulltest", "--repo", dir.path().to_str().unwrap()];
    let explicit = call(dir.path(), &[args[0],args[1],args[2],"--platform",std::env::consts::OS]);
    let implicit = call(dir.path(), &args);
    assert_eq!((implicit.exit_code,implicit.stderr),(explicit.exit_code,explicit.stderr), "implicit platform must reach the same validation runner");
}

#[test]
#[cfg(debug_assertions)]
fn rank_guard_catches_reversed_orders_and_spawn_guard_blocks_children() {
    use axiom::base::locks::{child_allowed, Held, Rank};
    use std::time::{Duration, Instant};

    let pairs = [
        (Rank::Events, Rank::Store),
        (Rank::Runs, Rank::Events),
        (Rank::Routing, Rank::Runs),
        (Rank::Claims, Rank::Store),
        (Rank::Claims, Rank::Events),
        (Rank::Claims, Rank::Runs),
        (Rank::Claims, Rank::Routing),
        (Rank::Events, Rank::Events),
        (Rank::Claims, Rank::Claims),
    ];
    for (outer, inner) in pairs {
        let deadline = Instant::now() + Duration::from_secs(1);
        let guard = Held::enter(outer, deadline).unwrap();
        let reversed = std::panic::catch_unwind(|| Held::enter(inner, deadline).is_ok());
        assert!(
            reversed.is_err(),
            "acquiring {inner:?} while holding {outer:?} must trip the debug rank guard"
        );
        drop(guard);
        assert!(
            child_allowed().is_ok(),
            "rank stack must be clean after dropping {outer:?}"
        );
    }

    let dir = tempfile::tempdir().unwrap();
    for rank in [Rank::Store, Rank::Events, Rank::Runs, Rank::Routing, Rank::Claims] {
        let guard = Held::enter(rank, Instant::now() + Duration::from_secs(1)).unwrap();
        let checked = axiom::base::proc::checked_cmd("git").err();
        assert_eq!(
            checked.as_ref().map(|e| e.kind.as_str()),
            Some("child_under_lock"),
            "checked_cmd under {rank:?} must return child_under_lock: {checked:?}"
        );
        let shell = axiom::base::proc::run_shell("echo blocked", dir.path(), Duration::from_secs(1)).err();
        assert_eq!(
            shell.as_ref().map(|e| e.kind.as_str()),
            Some("child_under_lock"),
            "run_shell under {rank:?} must return child_under_lock: {shell:?}"
        );
        drop(guard);
    }
    let allowed = axiom::base::proc::checked_cmd("git");
    assert!(
        allowed.is_ok(),
        "checked_cmd with no rank held must succeed: {:?}",
        allowed.err()
    );
    assert!(
        !include_str!("../src/orch/lifecycle.rs").contains("base::proc::cmd(\"git\")"),
        "lifecycle git calls must go through checked_cmd so moving dirty under store fails T9"
    );
    let store = dir.path().join("home/orchestrate/ranks");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&store).unwrap();
    fs::create_dir(&repo).unwrap();
    assert!(std::process::Command::new("git").current_dir(&repo).args(["init", "-q"]).status().unwrap().success());
    let brief = store.join("u0.brief");
    fs::write(&brief, "GOAL g\nSCOPE file\nVERIFY echo ok\n").unwrap();
    fs::write(repo.join("file"), "already dirty").unwrap();
    fs::write(store.join("units.tsv"), format!(
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu0\tm\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    let result = orch::begin_unit(&store, "u0", "sol", &repo, false);
    assert!(matches!(&result, Ok(orch::Begin::Run { .. })),
        "T9 begin must acquire its dirty baseline outside the store guard: {:?}", result.as_ref().err());
    if let Ok(orch::Begin::Run { attempt_id, .. }) = result {
        orch::release_claim(&store, "u0", &attempt_id).unwrap();
    }
}


#[test]
fn departure8_store_single_writer_pins_cross_unit_scope_disjointness() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let repo = dir.path().join("repo");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    let b1 = store.join("u1.brief");
    let b2 = store.join("u2.brief");
    fs::write(&b1, "GOAL g\nSCOPE shared.rs\nVERIFY echo ok\n").unwrap();
    fs::write(&b2, "GOAL g\nSCOPE shared.rs\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tm\tpending\t\t\t\t{}\nu2\tm\tpending\t\t\t\t{}\n",
            b1.display(),
            b2.display()
        ),
    )
    .unwrap();
    let barrier = Barrier::new(8);
    let results: Vec<_> = std::thread::scope(|s| {
        (0..8)
            .map(|i| {
                let unit = if i % 2 == 0 { "u1" } else { "u2" };
                let store = &store;
                let repo = &repo;
                let barrier = &barrier;
                s.spawn(move || {
                    barrier.wait();
                    (unit, orch::begin_unit(store, unit, "sol", repo, false))
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });
    let winners: Vec<_> = results
        .into_iter()
        .filter_map(|(u, r)| match r {
            Ok(orch::Begin::Run { attempt_id, .. }) => Some((u, attempt_id)),
            _ => None,
        })
        .collect();
    assert_eq!(
        winners.len(),
        1,
        "store single writer must allow at most one overlapping scope claim: {winners:?}"
    );
    let claim_lines: Vec<_> = fs::read_to_string(store.join("claims.tsv"))
        .unwrap()
        .lines()
        .skip(1)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    assert_eq!(claim_lines.len(), 1, "claims.tsv must hold one overlapping owner");
    orch::release_claim(&store, winners[0].0, &winners[0].1).unwrap();
}

#[test]
fn departure8_events_single_writer_pins_total_seq_order_and_dedup() {
    use axiom::base::events::{append_event, append_if, read_events, MODULE_VERIFIED};
    let dir = tempfile::tempdir().unwrap();
    let barrier = Barrier::new(16);
    std::thread::scope(|s| {
        for n in 0..16 {
            let store = dir.path();
            let barrier = &barrier;
            s.spawn(move || {
                barrier.wait();
                if n < 12 {
                    append_event(store, "note", Some("m"), None, serde_json::json!({"n": n}))
                        .unwrap();
                } else {
                    let _ = append_if(
                        store,
                        MODULE_VERIFIED,
                        Some("m"),
                        None,
                        serde_json::json!({"attempt": "a-1"}),
                        |rows| {
                            if rows.iter().any(|e| {
                                e.kind == MODULE_VERIFIED
                                    && e.module.as_deref() == Some("m")
                                    && e.data["attempt"] == "a-1"
                            }) {
                                Err(axiom::base::Failure::new("duplicate", "already emitted"))
                            } else {
                                Ok(())
                            }
                        },
                    );
                }
            });
        }
    });
    let rows = read_events(dir.path(), 0).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.seq).collect::<Vec<_>>(),
        (1..=13).collect::<Vec<_>>(),
        "events.jsonl must maintain gap-free total seq order"
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r.kind == MODULE_VERIFIED && r.data["attempt"] == "a-1")
            .count(),
        1,
        "compare-and-append deduplication must emit MODULE_VERIFIED exactly once"
    );
    for cursor in 0..=13u64 {
        let tail = read_events(dir.path(), cursor).unwrap();
        assert_eq!(
            tail.iter().map(|r| r.seq).collect::<Vec<_>>(),
            ((cursor + 1)..=13).collect::<Vec<_>>(),
            "cursor replay from seq {cursor} must yield the exact monotonic suffix"
        );
    }
}

#[test]
fn departure8_claims_single_writer_pins_accept_single_flight() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let repo = dir.path().join("repo");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir_all(store.join("inbox")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap()
        .success());
    let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| "python".into());
    let script = dir.path().join("slow_accept.py");
    fs::write(&script, "import time\ntime.sleep(0.25)\nprint('ok')\n").unwrap();
    fs::write(
        store.join("modules.md"),
        format!(
            "## m\nPURPOSE p\nPATHS a.txt\nDEPENDS none\nCONTRACT c\nACCEPT test `\"{python}\" \"{}\"`\n",
            script.display()
        ),
    )
    .unwrap();
    let brief = store.join("a.brief");
    fs::write(&brief, "GOAL g\nSCOPE a.txt\nVERIFY echo ok\n").unwrap();
    fs::write(
        store.join("units.tsv"),
        format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tpending\t\t\t\t{}\n", brief.display()),
    )
    .unwrap();
    let orch::Begin::Run { attempt_id, .. } =
        orch::begin_unit(&store, "a", "sol", &repo, false).unwrap()
    else {
        panic!()
    };
    orch::finish_unit(
        &store,
        "a",
        &attempt_id,
        &repo,
        "sol",
        "fake",
        &serde_json::json!({"status": "completed"}),
    )
    .unwrap();
    let barrier = Barrier::new(6);
    let outcomes: Vec<_> = std::thread::scope(|s| {
        (0..6)
            .map(|_| {
                let store = &store;
                let repo = &repo;
                let barrier = &barrier;
                s.spawn(move || {
                    barrier.wait();
                    orch::accept_if_ready(store, "a", repo).unwrap()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });
    let ran = outcomes
        .iter()
        .filter(|r| matches!(r, orch::AutoAccept::Ran { exit_code: 0, .. }))
        .count();
    let skipped = outcomes
        .iter()
        .filter(|r| {
            matches!(
                r,
                orch::AutoAccept::Skipped { reason, .. }
                    if matches!(reason.as_str(), "accept_running" | "already_accepted")
            )
        })
        .count();
    assert_eq!(ran, 1, "claims single-flight must admit exactly one ACCEPT runner: {outcomes:?}");
    assert_eq!(skipped, 5, "all concurrent callers must receive immediate Skipped: {outcomes:?}");
}

#[test]
fn departure8_runs_and_routing_locks_pin_shared_jsonl_framing() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    fs::create_dir_all(store.join("receipts")).unwrap();
    let runs_path = store.join("receipts/runs.jsonl");
    let routing_path = store.join("receipts/routing.jsonl");
    // Seed a torn partial trailing line to verify serialized repair + append under runs.lock.
    fs::write(&runs_path, "{\"unit\":\"torn\"").unwrap();
    let barrier = Barrier::new(12);
    std::thread::scope(|s| {
        for i in 0..12usize {
            let barrier = &barrier;
            let runs_path = &runs_path;
            let routing_path = &routing_path;
            s.spawn(move || {
                barrier.wait();
                {
                    let _g = axiom::base::locks::lock_runs(store, "append_run").unwrap();
                    let raw = fs::read(runs_path).unwrap_or_default();
                    let valid_end = raw
                        .split_inclusive(|b| *b == b'\n')
                        .take_while(|line| serde_json::from_slice::<serde_json::Value>(line).is_ok())
                        .map(|line| line.len())
                        .sum::<usize>();
                    let mut f = fs::OpenOptions::new()
                        .write(true)
                        .create(true)
                        .open(runs_path)
                        .unwrap();
                    f.set_len(valid_end as u64).unwrap();
                    let mut line = serde_json::to_vec(&serde_json::json!({"unit": format!("u{i}"), "pad": "x".repeat(512)})).unwrap();
                    line.push(b'\n');
                    std::io::Seek::seek(&mut f, std::io::SeekFrom::End(0)).unwrap();
                    f.write_all(&line).unwrap();
                }
                {
                    let _g = axiom::base::locks::lock_routing(store, "append_routing").unwrap();
                    let mut f = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(routing_path)
                        .unwrap();
                    let mut line = serde_json::to_vec(&serde_json::json!({"unit": format!("u{i}"), "pad": "y".repeat(512)})).unwrap();
                    line.push(b'\n');
                    f.write_all(&line).unwrap();
                }
            });
        }
    });
    for (label, path) in [("runs", &runs_path), ("routing", &routing_path)] {
        let text = fs::read_to_string(path).unwrap();
        let rows: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{label} corrupt line {l:?}: {e}")))
            .collect();
        assert_eq!(rows.len(), 12, "{label}.jsonl must contain all 12 uncorrupted rows");
    }
}


#[test]
fn pb40_open_before_dispatch_and_settle_before_remove_order() {
    let claims = include_str!("../src/orch/lifecycle/core/claims_impl.rs");
    let finish = include_str!("../src/orch/lifecycle/core/finish_impl.rs");

    let begin_section = claims
        .split("fn begin_inner(")
        .nth(1)
        .expect("begin_inner must exist")
        .split("pub fn resume_built(")
        .next()
        .unwrap();
    let on_claim_pos = begin_section
        .find("open_attempt_receipt(")
        .or_else(|| begin_section.find("hooks::on_claim("))
        .expect("begin_inner must open attempt receipt");
    let write_cp_pos = begin_section
        .rfind("write_checkpoint(store, &cp)")
        .expect("begin_inner must write checkpoint");
    let save_claims_pos = begin_section
        .rfind("save_claims(store, &disk)")
        .expect("begin_inner must save claims");
    assert!(
        on_claim_pos < write_cp_pos && on_claim_pos < save_claims_pos,
        "PB-41: attempt receipt must open BEFORE checkpoint and claims.tsv are persisted (on_claim={on_claim_pos}, write_cp={write_cp_pos}, save_claims={save_claims_pos})"
    );

    let clear_section = claims
        .split("fn clear_claim(")
        .nth(1)
        .expect("clear_claim must exist")
        .split("fn complete_release(")
        .next()
        .unwrap();
    let clear_settle_pos = clear_section
        .find("settle_attempt_receipt(")
        .or_else(|| clear_section.find("hooks::on_settle("));
    let clear_save_pos = clear_section
        .find("save_claims(store, &disk)")
        .expect("clear_claim must save claims");
    assert!(
        clear_settle_pos.is_some_and(|p| p < clear_save_pos),
        "PB-40: clear_claim must settle the attempt BEFORE removing it from claims.tsv (settle={clear_settle_pos:?}, save_claims={clear_save_pos})"
    );

    let finish_tail = finish
        .split("let finished = Finished {")
        .nth(1)
        .expect("finish_body commit section must exist");
    let fin_settle_pos = finish_tail
        .find("settle_attempt_receipt(")
        .or_else(|| finish_tail.find("hooks::on_settle("))
        .expect("finish_body must settle attempt");
    let fin_cp_pos = finish_tail
        .find("write_checkpoint(store, &cp)")
        .expect("finish_body must write checkpoint");
    assert!(
        fin_settle_pos < fin_cp_pos,
        "PB-40: finish must settle the attempt BEFORE persisting cp.finished to the checkpoint (settle={fin_settle_pos}, write_cp={fin_cp_pos})"
    );
}
