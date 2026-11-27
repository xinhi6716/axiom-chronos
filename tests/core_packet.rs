use axiom::base::Res;
use axiom::orch::hooks::SupervisorCtl;
use axiom::session::decision::{run_pending, CoreSession, Signal};
use axiom::{goal, orch};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{cell::Cell, collections::VecDeque, path::Path};
use std::{fs, path::PathBuf};

mod common;

fn fixture(wish: &str) -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("demo");
    fs::create_dir(&repo).unwrap();
    let goal = goal::open(home.path(), "core", wish, repo.to_str()).unwrap();
    let store = orch::store_for_goal(home.path(), &goal).unwrap();
    fs::create_dir_all(&store).unwrap();
    fs::write(
        store.join("status.json"),
        json!({"version": 1, "wish": goal.wish_id, "generated_ms": 1,
               "running": [], "stuck": [], "remaining": {"units": 0, "modules": 0},
               "eta": null, "alerts": [], "summary": "all verification complete"})
        .to_string(),
    )
    .unwrap();
    (home, store)
}

#[test]
fn packet_opens_with_wish_verbatim() {
    let wish = "  Deliver the smallest verified change.\nKeep this exact.  ";
    let (_home, store) = fixture(wish);
    let packet = orch::packet::packet(&store).unwrap_or_default();
    assert!(
        packet.starts_with(&format!("WISH, verbatim:\n{wish}")),
        "packet opens with the exact wish"
    );
}

#[test]
fn packet_at_most_4000_tokens_on_150_unit_store() {
    let (_home, store) = fixture(&"界".repeat(20_000));
    let mut units = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
    for n in 0..150 {
        units.push_str(&format!("u{n}\tm{n}\tpending\t\t\t\t\n"));
    }
    fs::write(store.join("units.tsv"), units).unwrap();
    let packet = orch::packet::packet(&store).unwrap_or_default();
    assert!(
        packet.starts_with("WISH, file reference:"),
        "an oversize wish is referenced, not clipped"
    );
    assert!(
        axiom::base::estimate_context_tokens(&packet) <= 4000,
        "packet stays within the registry context-token budget"
    );
    assert!(
        packet.contains("m149"),
        "150-unit fixture retains the entire thread list"
    );
}

#[test]
fn packet_deterministic_for_store_state() {
    let (_home, store) = fixture("Track persisted progress");
    let first = orch::packet::packet(&store);
    assert!(first.is_ok(), "a valid store yields a packet");
    assert_eq!(
        first.unwrap(),
        orch::packet::packet(&store).unwrap(),
        "unchanged store yields identical bytes"
    );
}

#[test]
fn packet_uses_the_shipped_registry_budget() {
    let (_home, store) = fixture("Keep the packet small");
    let packet = orch::packet::packet(&store).unwrap();
    assert!(
        packet.contains("PACKET BUDGET: budget.core-packet (4000 estimated tokens)"),
        "the packet reports the bound selected from the shipped registry"
    );
}

#[test]
fn packet_names_a_live_supervisor_ticket() {
    let (_home, store) = fixture("Pick a direction");
    let events = [
        ("core_decision_pending", json!({"id":"prior","role":"core"})),
        ("decision_resolved", json!({"id":"prior","role":"core"})),
        ("core_decision_pending", json!({"id":"current","role":"core"})),
    ];
    for (kind, data) in events {
        orch::events::append_event(&store, kind, None, None, data).unwrap();
    }
    let packet = orch::packet::packet(&store).unwrap();
    assert!(
        packet.contains("PENDING DECISION: current (core)"),
        "the packet identifies the live supervisor ticket after skipping the resolved ticket"
    );
}

#[test]
fn supervised_result_is_applied_once() {
    let (_home, store) = fixture("Record the proposed direction");
    let row = json!({
        "id":"plan/core", "role":"core", "unit":null,
        "answer":{"decision":"retain the interface","reason":"compatibility"}
    });
    let record = |status, detail| {
        orch::events::append_event(
            &store, "supervisor_decision", None, None,
            json!({"id":"plan/core","role":"core","status":status,"detail":detail}),
        ).unwrap()
    };
    assert!(orch::decide::decide(&store, &row).is_err(), "an unrecorded answer cannot apply");
    orch::events::append_event(
        &store, "core_decision_pending", None, None, json!({"id":"plan/core","role":"core"}),
    ).unwrap();
    record("STARTED", json!(null));
    let result = record("RESULT", json!({"row":row}));

    std::thread::scope(|scope| {
        let one = scope.spawn(|| orch::decide::decide(&store, &row));
        let two = scope.spawn(|| orch::decide::decide(&store, &row));
        for attempt in [one, two] {
            let applied = attempt.join().unwrap();
            assert!(applied.is_ok(), "the persisted supervisor answer applies through the real decide entry: {applied:?}");
        }
    });

    let log = fs::read_to_string(store.join("decisions.tsv")).unwrap();
    assert_eq!(log.lines().count(), 2, "concurrent replay writes one TSV row");
    assert!(log.contains(&format!("events.jsonl#{}", result.seq)), "the row points to its persisted result");
    let resolved = orch::events::read_events(&store, 0).unwrap().into_iter()
        .filter(|event| event.kind == "decision_resolved").collect::<Vec<_>>();
    assert_eq!(resolved.len(), 1, "concurrent replay records one resolution");
    assert_eq!(resolved[0].data["id"], "plan/core");
    let mut different = row;
    different["answer"]["decision"] = json!("replace the interface");
    assert!(orch::decide::decide(&store, &different).is_err(), "an ID cannot apply a different answer");
    assert_eq!(fs::read_to_string(store.join("decisions.tsv")).unwrap(), log);
}

#[test]
fn cli_packet_inlines_a_wish_that_fits_with_the_decision() {
    let wish = "exact wish line\n".repeat(143);
    let (home, store) = fixture(&wish);
    let output = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"))
        .env("AXIOM_HOME", home.path()).env("AXIOM_DATA_HOME", home.path())
        .args(["orch", "--store", store.to_str().unwrap(), "packet"]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let packet = String::from_utf8(output.stdout).unwrap();
    assert!(packet.starts_with(&format!("WISH, verbatim:\n{wish}\n")), "a wish that fits alongside its decision stays verbatim at the CLI");
    assert!(packet.contains("PENDING DECISION:") && axiom::base::estimate_context_tokens(&packet) <= 4000);
}

fn cli_packet(home: &Path, store: &Path) -> String {
    let output = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"))
        .current_dir(home)
        .env("AXIOM_HOME", home)
        .env_remove("AXIOM_DATA_HOME")
        .env("CLAUDE_PLUGIN_DATA", home)
        .args(["orch", "--store", store.to_str().unwrap(), "packet"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn cli_packet_reserves_open_gates_and_rulings_before_inlining_wish() {
    let wish = "long wish line\n".repeat(950);
    let (home, store) = fixture(&wish);
    fs::write(store.join("adjudication.pending"), "Choose a migration boundary\n").unwrap();
    fs::write(
        store.join("gates.md"),
        format!("# Gates\n\n## boundary\n- Question: Which boundary retains verified evidence? {}\n- Options: keep, move\n- Default: keep\n- Status: open\n", "detail ".repeat(44)),
    )
    .unwrap();
    fs::create_dir(store.join("astra")).unwrap();
    let ruling = "Keep the current verification boundary. ".repeat(9);
    fs::write(store.join("astra/ruling.md"), &ruling).unwrap();
    let text = cli_packet(home.path(), &store);
    assert!(
        text.contains("- open gate ") && text.contains(ruling.trim_end()),
        "a long wish cannot crowd out an open gate or a current ruling\n{text}"
    );
    assert!(text.starts_with("WISH, file reference:"));
    assert!(text.contains("PENDING DECISION: Choose a migration boundary"));
    assert!(axiom::base::estimate_context_tokens(&text) <= 4000);
}

#[test]
fn packet_reads_the_current_ruling() {
    let (_home, store) = fixture("apply the current ruling");
    fs::create_dir(store.join("astra")).unwrap();
    fs::write(store.join("astra/ruling.md"), "Keep the existing public interface.").unwrap();
    assert!(orch::packet::packet(&store).unwrap().contains("Keep the existing public interface."),
        "the decision reads the current short ruling from the wish store");
}

#[test]
fn unreadable_claims_never_fall_back_to_watch() {
    let (_home, store) = fixture("recover the claim");
    fs::create_dir(store.join("claims.tsv")).unwrap();
    assert!(orch::packet::packet(&store).is_err(), "an unreadable claims journal cannot certify an idle or running unit");
}

#[test]
fn resumed_sources_stay_under_800_lines() {
    for (path, source) in [("goal/mod.rs", include_str!("../src/goal/mod.rs")), ("session/run.rs", include_str!("../src/session/run.rs"))] {
        assert!(source.lines().count() < 800, "resume round size target exceeded in {path}");
    }
}

#[test]
fn packet_threads_have_exactly_one_engine_tag() {
    let (_home, store) = fixture("Recall progress");
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tm1\tpending\t\t\t\t\nu2\tm1\tpending\t\t\t\t\n").unwrap();
    let packet = orch::packet::packet(&store).unwrap_or_default();
    let threads: Vec<_> = packet
        .lines()
        .filter(|line| line.starts_with("- m1 ["))
        .collect();
    assert_eq!(
        threads,
        ["- m1 [planned]"],
        "one engine-derived tag for each module"
    );
}

#[test]
fn run_is_split_at_1000_lines() {
    assert!(
        include_str!("../src/session/run.rs").lines().count() <= 1000,
        "session runner is split at 1,000 lines"
    );
}

#[test]
fn packet_names_pending_decision() {
    let (_home, store) = fixture("Prepare the change");
    fs::write(store.join("adjudication.pending"), "change-scope\n").unwrap();
    let packet = orch::packet::packet(&store).unwrap_or_default();
    assert!(
        packet.contains("PENDING DECISION: change-scope"),
        "pending adjudication is named from the durable store"
    );
    assert!(
        packet.contains("all verification complete"),
        "status is read from watch's status file"
    );
}

#[test]
fn packet_manifest_lists_inlined_principles() {
    use sha2::{Digest, Sha256};
    let (_home, store) = fixture("Recall the previous decision");
    let text = "Read the real artifact first.";
    let oversized = "x".repeat(20_000);
    let packet = orch::packet::packet_for_session(
        &store,
        "fresh-core",
        &[
            ("principle-prove-it-works", text),
            ("principle-oversize", &oversized),
        ],
    );
    assert!(
        packet.is_ok(),
        "building the decision packet writes a session manifest"
    );
    assert!(
        packet.unwrap().contains(text),
        "manifested leaf is in the packet"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(store.join("packets/fresh-core.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["leaves"],
        json!([{"path": "skills/principle-prove-it-works/SKILL.md", "sha256": format!("{:x}", Sha256::digest(text))}]),
        "SA-10 hashes only complete inlined leaf paths"
    );
}

#[test]
fn resume_records_verdict() {
    let (home, store) = fixture("resume work");
    goal::set_other(home.path(), "core", "playbook", json!("bug-fix")).unwrap();
    let packet = orch::packet::packet(&store).unwrap();
    assert!(
        packet.contains("PLAYBOOK: bug-fix\nVERDICT: continue"),
        "resume records the routed playbook and verdict"
    );
}

#[test]
fn waiting_tags_follow_live_dependencies_and_claims() {
    let (_home, store) = fixture("finish client");
    fs::write(store.join("modules.md"), "## api\nPURPOSE api\nPATHS api/\nDEPENDS none\nCONTRACT api\nACCEPT test `ok`\n\n## client\nPURPOSE client\nPATHS ui/\nDEPENDS api\nCONTRACT ui\nACCEPT test `ok`\n").unwrap();
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tapi\tpending\t\t\t\t\nc\tclient\tpending\t\t\t\t\n").unwrap();
    fs::write(
        store.join("claims.tsv"),
        "unit\tattempt\tscope\tstarted\na\t1\tapi/\t1\n",
    )
    .unwrap();
    let packet = orch::packet::packet(&store).unwrap();
    assert!(
        packet.contains("- client [waiting api]") && packet.contains("- api [running a]"),
        "read dependency and running tags from the map and claims"
    );
}

#[test]
fn packet_cross_checks_latest_evidence() {
    let (_home, store) = fixture("check module");
    fs::write(
        store.join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tapi\tverified\t\t\t\t\n",
    )
    .unwrap();
    fs::create_dir(store.join("reports")).unwrap();
    fs::write(store.join("reports/a.evidence.tsv"), "kind\tcommand\texit_code\tcommit\tts\nrun\tworker\t0\ttree:a\t1\nverify\tcheck\t0\ttree:a\t2\naccept\tcheck\t1\ttree:a\t3\n").unwrap();
    assert!(
        orch::packet::packet(&store)
            .unwrap()
            .contains("- api [accept-failed]"),
        "red evidence supersedes a stale verified label"
    );
}

#[test]
fn mapped_module_without_accept_keeps_dependents_waiting() {
    let (_home, store, tree) = inherited_review_fixture("finish client", "verified");
    let evidence = store.join("reports/a.evidence.tsv");
    let checks = format!("kind\tcommand\texit_code\tcommit\tts\nrun\tclaude-sonnet\t0\t{tree}\t1\nverify\tcheck\t0\t{tree}\t2\n");
    let review = format!("review\tgpt-review\t0\t{tree}\t4\n");
    fs::write(&evidence, format!("{checks}{review}")).unwrap();
    let pending = orch::packet::packet(&store).unwrap();
    assert!(
        pending.contains("- client [waiting api]") && !pending.contains("- api [verified]"),
        "mapped module without ACCEPT keeps dependent work waiting\n{pending}"
    );
    fs::write(&evidence, format!("{checks}accept\tcheck\t0\t{tree}\t3\n{review}")).unwrap();
    let ready = orch::packet::packet(&store).unwrap();
    assert!(
        ready.contains("- api [verified]") && !ready.contains("- client [waiting api]"),
        "passing ACCEPT releases the dependent work\n{ready}"
    );
}

fn decision_text(store: &Path, repo: &Path) -> String {
    let done = Cell::new(false);
    let live = Cell::new(false);
    let mut text = String::new();
    run_pending(
        &FakeSupervisor::default(),
        store,
        repo,
        || Ok(!done.get()),
        |_, p| {
            text = p.into();
            Ok(FakeSession {
                signals: [Signal::Recorded].into(),
                completed: &done,
                live: &live,
                consumed: None,
            })
        },
    )
    .unwrap();
    text
}

fn inherited_review_fixture(wish: &str, state: &str) -> (tempfile::TempDir, PathBuf, String) {
    let (home, store) = fixture(wish);
    let repo = home.path().join("demo");
    let git = |args: &[&str]| {
        let out = axiom::base::proc::cmd("git").current_dir(&repo).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q"]);
    fs::create_dir(repo.join("api")).unwrap();
    fs::write(repo.join("api/item"), "verified revision").unwrap();
    git(&["add", "api/item"]);
    git(&["-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "verified"]);
    fs::write(store.join("modules.md"), "## api\nPURPOSE api\nPATHS api/\nDEPENDS none\nCONTRACT api\nACCEPT test `check`\n\n## client\nPURPOSE client\nPATHS ui/\nDEPENDS api\nCONTRACT ui\nACCEPT test `check`\n").unwrap();
    fs::create_dir(store.join("briefs")).unwrap();
    let brief = store.join("briefs/a.md");
    fs::write(&brief, "GOAL fix api\nSCOPE api/\nVERIFY check\n").unwrap();
    fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tapi\t{state}\t\t\t\t{}\nc\tclient\tpending\t\t\t\t\n", brief.display())).unwrap();
    assert_eq!(orch::unit_brief(&store, "a").unwrap().scope, ["api/"]);
    let tree = orch::snapshot(&repo, &["api/".into()]);
    assert!(!tree.is_empty());
    fs::create_dir(store.join("reports")).unwrap();
    (home, store, tree)
}

#[test]
fn packet_rechecks_durable_review_when_unit_write_was_interrupted() {
    let (home, store, tree) = inherited_review_fixture("finish the remaining work", "built");
    let repo = home.path().join("demo");
    fs::write(store.join("reports/a.evidence.tsv"), format!("kind\tcommand\texit_code\tcommit\tts\nrun\tclaude-sonnet\t0\t{tree}\t1\nverify\tcheck\t0\t{tree}\t2\naccept\tcheck\t0\t{tree}\t3\nreview\tgpt-review\t0\t{tree}\t4\n")).unwrap();
    let recovered = decision_text(&store, &repo);
    assert!(recovered.contains("- api [verified]"), "current evidence recovers the interrupted unit state\n{recovered}");
    fs::write(repo.join("api/item"), "changed after review").unwrap();
    let stale = decision_text(&store, &repo);
    assert!(
        stale.contains("- client [waiting api]") && !stale.contains("- api [verified]"),
        "an interrupted state write cannot promote review evidence for changed files\n{stale}"
    );
}

#[test]
fn cli_packet_rechecks_verified_evidence_in_the_wish_checkout() {
    let (home, store, tree) = inherited_review_fixture("finish the remaining work", "verified");
    fs::write(store.join("reports/a.evidence.tsv"), format!("kind\tcommand\texit_code\tcommit\tts\nrun\tclaude-sonnet\t0\t{tree}\t1\nverify\tcheck\t0\t{tree}\t2\naccept\tcheck\t0\t{tree}\t3\nreview\tgpt-review\t0\t{tree}\t4\n")).unwrap();
    let current = cli_packet(home.path(), &store);
    assert!(current.contains("- api [verified]") && !current.contains("- client [waiting api]"));
    fs::write(home.path().join("demo/api/item"), "changed after review").unwrap();
    let stale = cli_packet(home.path(), &store);
    assert!(
        stale.contains("- client [waiting api]") && !stale.contains("- api [verified]"),
        "the public packet keeps dependents waiting after the wish checkout changes\n{stale}"
    );
}

#[test]
fn figure_it_out_packet_inlines_principles_before_phases() {
    let (home, store) = fixture("unmatched task");
    let packet = axiom::session::decision::prepare_packet(
        &store,
        &home.path().join("demo"),
        "design",
        |_| vec![],
        |id| {
            Ok(match id {
        "poteto-mode" => "# Ignore\n## Principles\nCheck reality.\n## Unrelated\nIndex is not a leaf.",
        "figure-it-out" => "## Phase A: Frame\n## Phase B: Design\n## Phase C: Run\n## Phase D: Keep\n## Phase E: Verify\n", _ => ""
    }.into())
        },
    );
    let text = packet.unwrap_or_default();
    assert!(
        text.contains("## Principles\nCheck reality.")
            && text.find("Check reality.") < text.find("## Phase A"),
        "FigureItOut loads just Principles ahead of the phase list"
    );
    assert!(text.contains("## Phase E") && !text.contains("Unrelated"));
    let m: axiom::seams::contracts::PacketManifest =
        serde_json::from_slice(&fs::read(store.join("packets/design.json")).unwrap()).unwrap();
    assert!(
        m.leaves.is_empty(),
        "partial sections never attest to reading a leaf"
    );
}

#[test]
fn applied_principle_loads_leaf_in_decision_packet() {
    let (home, store) = fixture("fix the failing test");
    orch::events::append_event(&store, "interjection_applied", None, None, json!({"id":"ij-1", "principles":["principle-prove-it-works"],"decision_changed":"require proof"})).unwrap();
    let packet = axiom::session::decision::prepare_packet(
        &store,
        &home.path().join("demo"),
        "steered",
        |_| vec![],
        |id| {
            if id == "principle-prove-it-works" {
                Ok("Inspect a real artifact.".into())
            } else {
                Err(axiom::base::Failure::new("unknown_skill", id))
            }
        },
    );
    assert!(
        packet
            .unwrap_or_default()
            .contains("Inspect a real artifact."),
        "an applied steering event loads its named leaf for the next decision"
    );
    let m: axiom::seams::contracts::PacketManifest =
        serde_json::from_slice(&fs::read(store.join("packets/steered.json")).unwrap()).unwrap();
    assert_eq!(m.leaves[0].path, "skills/principle-prove-it-works/SKILL.md");
}

#[test]
fn pending_unit_selects_its_shipped_risk_skill() {
    use axiom::{engine::pstack, seams::contracts::PacketManifest, session::decision::prepare_packet};
    let (home, store) = fixture("fix the bug");
    let brief = store.join("machine.md");
    fs::write(&brief, "GOAL fix the transitions\nRISK state_machine\nSCOPE src/steps.rs\nVERIFY echo ok\n").unwrap();
    fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tcore\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    fs::write(store.join("adjudication.pending"), "fix_rounds u1\n").unwrap();
    let packet = prepare_packet(&store, &home.path().join("demo"), "scoped", pstack::select, pstack::skill).unwrap();
    let leaf = include_str!("../third_party/pstack/skills/principle-model-the-domain/SKILL.md");
    assert!(packet.contains(leaf), "the pending unit's state-machine risk selects the shipped model-the-domain leaf\n{packet}");
    let m: PacketManifest = serde_json::from_slice(&fs::read(store.join("packets/scoped.json")).unwrap()).unwrap();
    assert!(m.leaves.iter().any(|row| row.path == "skills/principle-model-the-domain/SKILL.md" && row.sha256 == axiom::seams::sha256_hex(leaf.as_bytes())));
}

#[test]
fn oversized_selected_skill_has_a_reference_without_read_credit() {
    let (_home, store) = fixture("select a skill");
    let large = "x".repeat(20_000);
    let packet = orch::packet::packet_for_session(&store, "bounded", &[("architect", &large)]).unwrap();
    assert!(packet.contains("skills/architect/SKILL.md"), "a selected leaf too large to inline keeps its exact file reference");
    let m: axiom::seams::contracts::PacketManifest = serde_json::from_slice(&fs::read(store.join("packets/bounded.json")).unwrap()).unwrap();
    assert!(m.leaves.is_empty() && !packet.contains(&large));
}

#[test]
fn problems_include_superseded_and_reverted() {
    let (_home, store) = fixture("fix earlier failure");
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::write(
        store.join("reports/_full.evidence.tsv"),
        "kind\tcommand\texit_code\tcommit\tts\nfull\trun-all\t1\ttree:a\t4\n",
    )
    .unwrap();
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tapi\tsuperseded:b\t\t\t\t\nb\tapi\treverted\t\t\t\t\n").unwrap();
    let text = orch::packet::packet(&store).unwrap();
    assert!(
        text.contains("problem full test")
            && text.contains("superseded:b")
            && text.contains("reverted"),
        "red full tests, superseded units and reverted fixes survive recall"
    );
}

#[test]
fn packet_includes_project_digest() {
    axiom::cli::compose::compose();
    let (home, store) = fixture("investigate demo");
    let project = store
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    axiom::memory::Memory::open(home.path())
        .unwrap()
        .digest(project, Some("Use the verified local fixture"))
        .unwrap();
    assert!(
        decision_text(&store, &home.path().join("demo")).contains("Use the verified local fixture"),
        "session packet includes its own project digest"
    );
}

#[test]
fn named_target_packet_runs_source_sweep_and_lists_skips() {
    let (home, store) = fixture("investigate src/missing.rs");
    if std::env::var_os("CORE_SESSION_TEST_SOURCE_SCENARIO").is_none() {
        source_case(home.path(), "named_target_packet_runs_source_sweep_and_lists_skips", "unavailable");
        return;
    }
    let repo = home.path().join("demo");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap()
    };
    assert!(git(&["init", "-q"]).status.success());
    assert!(git(&[
        "-c",
        "user.name=fixture",
        "-c",
        "user.email=fixture@example.test",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "baseline"
    ])
    .status
    .success());
    let head = String::from_utf8(git(&["rev-parse", "HEAD"]).stdout).unwrap();
    let text = decision_text(&store, &repo);
    assert!(
        text.contains(head.trim())
            && text.contains("git: null result")
            && text.contains("github: skipped (no connector)")
            && text.contains("sentry: skipped (no connector)"),
        "read live git, retaining empty results and unavailable sources"
    );
}

#[test]
fn named_target_uses_shipped_roster_and_probes_github() {
    let (home, store) = fixture("investigate file src/missing.rs");
    if let Ok(scenario) = std::env::var("CORE_SESSION_TEST_SOURCE_SCENARIO") {
        let repo = home.path().join("demo");
        fs::write(repo.join(".mcp.json"), r#"{"mcpServers":{"incident":{}}}"#).unwrap();
        let packet = decision_text(&store, &repo);
        let expected = match scenario.as_str() {
            "hit" => "SOURCE github: #7 Still reproducible",
            "empty" => "SOURCE github: null result",
            "unavailable" => "SOURCE github: skipped (no connector)",
            _ => "SOURCE github: skipped (query failed)",
        };
        assert!(packet.contains(expected), "the GitHub roster probe preserves its {scenario} outcome\n{packet}");
        assert!(packet.contains("SOURCE incident: skipped (connector not queried)") && !packet.contains("SOURCE incidents:"), "use the configured server ID in the shipped roster");
        return;
    }
    for scenario in ["hit", "empty", "unavailable", "failed"] {
        source_case(home.path(), "named_target_uses_shipped_roster_and_probes_github", scenario);
    }
}

fn source_case(home: &Path, test: &str, scenario: &str) {
    let script = home.join("fake_gh.py");
    let config = home.join(format!("gh-{scenario}"));
    fs::create_dir(&config).unwrap();
    fs::write(&script, r#"import json, os, pathlib, sys
args = sys.argv[1:]
case = os.environ["CORE_SESSION_TEST_SOURCE_SCENARIO"]
with (pathlib.Path(os.environ["GH_CONFIG_DIR"]) / "calls").open("a") as calls:
    calls.write(" ".join(args[:2]) + "\n")
assert all(key not in os.environ for key in ("GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"))
if args == ["auth", "status"]:
    sys.exit(1 if case == "unavailable" else 0)
if args[:2] != ["issue", "list"] or "src/missing.rs" not in args or case in ("unavailable", "failed"):
    sys.exit(2)
print(json.dumps([] if case == "empty" else [{"number": 7, "title": "Still reproducible", "url": "https://example.invalid/7"}]))
"#).unwrap();
    let output = axiom::base::proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env("CORE_SESSION_TEST_SOURCE_SCENARIO", scenario)
        .env("AXIOM_GH_CMD", json!([common::python(), script]).to_string())
        .env("GH_CONFIG_DIR", &config)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_ENTERPRISE_TOKEN")
        .env_remove("GITHUB_ENTERPRISE_TOKEN")
        .output()
        .unwrap();
    assert!(output.status.success(), "query the shared roster with the scoped fake GitHub CLI for {scenario}\n{}", String::from_utf8_lossy(&output.stderr));
    let calls = fs::read_to_string(config.join("calls")).unwrap_or_default();
    let expected = if scenario == "unavailable" {
        "auth status"
    } else {
        "auth status\nissue list"
    };
    assert_eq!(calls.replace("\r\n", "\n").trim_end(), expected, "the source sweep invokes only its isolated fake GitHub CLI");
}

#[test]
fn core_session_map_has_owned_rows() {
    let maps = Path::new(env!("CARGO_MANIFEST_DIR")).join("engine/pstack-map");
    let core_session = [
        "PL-093", "PL-050", "PL-089", "PL-112", "PL-114", "PR-18", "GD-13", "GD-59", "PL-113",
    ];
    for (owner, ids) in [
        ("core-session", core_session.as_slice()),
        ("core-session-3-1", ["PL-110", "PR-12", "SK-26", "GD-22", "GD-73", "PM-24", "GD-82"].as_slice()),
        ("supervise-3-1", ["PM-30", "GD-21"].as_slice()),
    ] {
        let map = fs::read_to_string(maps.join(format!("{owner}.toml"))).unwrap();
        for id in ids {
            assert!(
                map.contains(&format!("id = \"{id}\"")),
                "record the adoption state of {id} in {owner}"
            );
        }
    }
}

#[derive(Default)]
struct FakeSupervisor(AtomicUsize);

impl SupervisorCtl for FakeSupervisor {
    fn start(&self, _: &Path, _: &Path) -> Res<u32> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(123)
    }

    fn status(&self, _: &Path) -> Res<serde_json::Value> {
        Ok(json!({"running": [{"unit": "u1"}]}))
    }

    fn stop(&self, _: &Path) -> Res<()> {
        panic!("a core decision must not stop the supervisor")
    }
}

struct FakeSession<'a> {
    signals: VecDeque<Signal>,
    completed: &'a Cell<bool>,
    live: &'a Cell<bool>,
    consumed: Option<&'a Cell<usize>>,
}

impl CoreSession for FakeSession<'_> {
    fn next(&mut self) -> Res<Signal> {
        let signal = self.signals.pop_front().unwrap_or(Signal::Exited);
        if let Some(consumed) = self.consumed {
            consumed.set(consumed.get() + 1);
        }
        if signal == Signal::Recorded {
            self.completed.set(true);
        }
        Ok(signal)
    }

    fn close(self) -> Res<()> {
        self.live.set(false);
        Ok(())
    }
}

#[test]
fn no_session_is_open_while_no_decision_is_pending() {
    let (_home, store) = fixture("Keep verified work");
    let ctl = FakeSupervisor::default();
    let result = run_pending::<FakeSession>(
        &ctl,
        &store,
        &store,
        || Ok(false),
        |_, _| panic!("no pending decision means there must be no model launch"),
    );
    assert!(
        result.is_ok(),
        "idle work leaves only the supervisor running"
    );
    assert_eq!(
        ctl.0.load(Ordering::Relaxed),
        1,
        "start the supervisor even without a core decision"
    );
}

#[test]
fn three_triggers_start_fresh_session_with_packet() {
    use Signal::*;
    for trigger in [
        vec![MalformedCall, ValidCall, MalformedCall, MalformedCall],
        vec![McpTimeout],
        vec![Context(150_000), Context(150_001)],
    ] {
        let (_home, store) = fixture("Keep verified work");
        let ctl = FakeSupervisor::default();
        let completed = Cell::new(false);
        let live = Cell::new(false);
        let mut launches = Vec::new();
        let consumed = Cell::new(0);
        let trigger_at = trigger.len();
        let mut script = VecDeque::from([trigger, vec![Recorded]]);
        let result = run_pending(
            &ctl,
            &store,
            &store,
            || Ok(!completed.get()),
            |id, packet| {
                assert!(
                    !live.replace(true),
                    "close the old session before opening its replacement"
                );
                assert!(packet.starts_with("WISH, verbatim:\nKeep verified work"));
                if !launches.is_empty() {
                    assert_eq!(
                        consumed.get(), trigger_at,
                        "replacement waits for the final qualifying signal"
                    );
                }
                launches.push(id.to_owned());
                Ok(FakeSession {
                    signals: script.pop_front().unwrap().into(),
                    completed: &completed,
                    live: &live,
                    consumed: Some(&consumed),
                })
            },
        );
        assert!(result.is_ok(), "the three recovery triggers are handled");
        assert_eq!(
            launches.len(),
            2,
            "each trigger launches exactly one replacement"
        );
        assert_ne!(
            launches[0], launches[1],
            "the replacement is a fresh session"
        );
        assert!(!live.get(), "recording the decision closes its session");
        assert_eq!(
            ctl.0.load(Ordering::Relaxed),
            1,
            "replacement does not restart the supervisor"
        );
    }
}

#[test]
fn session_no_longer_uses_external_codegraph() {
    fn check(dir: &Path) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check(&path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                assert!(
                    !fs::read_to_string(&path).unwrap().contains("codegraph"),
                    "{} uses the native graph bridge instead of codegraph",
                    path.display()
                );
            }
        }
    }
    check(&common::repo_root().join("src/session"));
}

#[test]
fn kill_at_three_points_resumes_without_repeating_runs() {
    use std::sync::atomic::AtomicBool;
    struct Journal {
        killed_at: usize,
        recovered: AtomicBool,
        clock: AtomicUsize,
    }
    impl SupervisorCtl for Journal {
        fn start(&self, store: &Path, _: &Path) -> Res<u32> {
            let file = store.join("fake-steps");
            let mut completed = fs::read_to_string(&file).unwrap_or_default();
            for (n, step) in ["claim", "run", "accept"].iter().enumerate() {
                if !self.recovered.load(Ordering::Relaxed) && n == self.killed_at {
                    break;
                }
                if completed.lines().any(|s| s == *step) {
                    continue;
                }
                self.clock.fetch_add(10, Ordering::Relaxed);
                completed.push_str(&format!("{step}\n"));
                fs::write(&file, &completed).unwrap();
                if *step == "claim" || *step == "accept" {
                    let rows = if *step == "claim" {
                        "u1\t1\tlib\t0\n"
                    } else {
                        ""
                    };
                    fs::write(
                        store.join("claims.tsv"),
                        format!("unit\tattempt\tscope\tstarted\n{rows}"),
                    )
                    .unwrap();
                }
            }
            Ok(1)
        }
        fn status(&self, _: &Path) -> Res<serde_json::Value> {
            Ok(json!({}))
        }
        fn stop(&self, _: &Path) -> Res<()> {
            panic!("core exit stopped the supervisor")
        }
    }
    for point in [0, 1, 3] {
        let (home, store) = fixture("finish the review");
        fs::write(
            store.join("units.tsv"),
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tmod1\tbuilt\t\t\t\t\n",
        )
        .unwrap();
        let mut watch: serde_json::Value =
            serde_json::from_slice(&fs::read(store.join("status.json")).unwrap()).unwrap();
        watch["running"] = json!([{"unit":"u1"}]);
        fs::write(store.join("status.json"), watch.to_string()).unwrap();
        fs::write(store.join("adjudication.pending"), "review u1").unwrap();
        let ctl = Journal {
            killed_at: point,
            recovered: AtomicBool::new(false),
            clock: AtomicUsize::new(0),
        };
        let done = Cell::new(false);
        let live = Cell::new(false);
        let repo = home.path().join("demo");
        let killed = run_pending(
            &ctl,
            &store,
            &repo,
            || Ok(!done.get()),
            |_, _| {
                Ok(FakeSession {
                    signals: [Signal::Exited].into(),
                    completed: &done,
                    live: &live,
                    consumed: None,
                })
            },
        );
        assert_eq!(killed.unwrap_err().kind, "decision_interrupted");
        let start = ctl.clock.fetch_add(10, Ordering::Relaxed);
        ctl.recovered.store(true, Ordering::Relaxed);
        run_pending(
            &ctl,
            &store,
            &repo,
            || Ok(!done.get()),
            |_, packet| {
                assert!(
                    packet.contains("PENDING DECISION: review u1")
                        && !packet.contains("[running u1]"),
                    "recovery trusts the settled claim journal over stale running status"
                );
                Ok(FakeSession {
                    signals: [Signal::Recorded].into(),
                    completed: &done,
                    live: &live,
                    consumed: None,
                })
            },
        )
        .unwrap();
        assert!(done.get() && ctl.clock.load(Ordering::Relaxed) - start <= 60);
        assert_eq!(
            fs::read_to_string(store.join("fake-steps")).unwrap(),
            "claim\nrun\naccept\n"
        );
    }
}

#[test]
fn figure_it_out_packet_includes_the_complete_vendored_principles_section() {
    let (home, store) = fixture("unmatched task");
    let poteto = include_str!("../third_party/pstack/skills/poteto-mode/SKILL.md").replace("\r\n", "\n");
    let section = poteto.split_once("## Principles\n").unwrap().1.split_once("\n## Autonomy").unwrap().0.trim_end();
    let expected = format!("## Principles\n{section}\n");
    let packet = axiom::session::decision::prepare_packet(
        &store, &home.path().join("demo"), "vendor-design",
        |_| Vec::new(), axiom::engine::pstack::skill,
    ).unwrap();
    assert!(
        packet.contains(&expected) && packet.contains(&format!(
            "principles_read: {}", axiom::seams::sha256_hex(expected.as_bytes())
        )),
        "the packet must carry the entire vendored FigureItOut principles section"
    );
    assert!(packet.find(&expected) < packet.find("## Phase A"));
    let manifest: axiom::seams::contracts::PacketManifest =
        serde_json::from_slice(&fs::read(store.join("packets/vendor-design.json")).unwrap()).unwrap();
    assert!(manifest.leaves.iter().all(|leaf| !matches!(
        leaf.path.as_str(), "skills/poteto-mode/SKILL.md" | "skills/figure-it-out/SKILL.md"
    )), "a section and phase headings never attest to reading a full skill");
}
