//! AM-2026-12-01-250: the playbook step journal on the real path, a wish opened through the
//! UserPromptSubmit hook and recorded and closed through the bridge goal tool.
use super::{common, config, proof_fixture};
use axiom::{
    bridge::{call, Bridge},
    goal, hook, orch,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const FIGURE_IT_OUT: [&str; 6] = [
    "principles_read",
    "phase_a_frame",
    "phase_b_design",
    "phase_c_loop",
    "phase_d_audit_trail",
    "phase_e_verify",
];
const CLOSE_AUDIT_NOTE: &str = "Tried: two runs of the change\nEvidence: reports/attempt.txt";

struct Wish {
    _dir: tempfile::TempDir,
    home: PathBuf,
    repo: PathBuf,
    bridge: Bridge,
    notice: String,
}

fn submit(home: &Path, repo: Option<&Path>, text: &str) -> Value {
    let mut event = json!({"hook_event_name":"UserPromptSubmit","session_id":"s","prompt":format!("/chronos:wish {text}")});
    if let Some(repo) = repo {
        event["cwd"] = json!(repo);
    }
    hook::handle(&event, Some(home), false).expect("the wish hook answers")
}

fn wish(text: &str) -> Wish {
    let dir = common::temp();
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let reply = submit(&home, Some(&repo), text);
    let notice = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_else(|| panic!("the wish opens with a notice: {reply}"))
        .to_owned();
    let bridge = Bridge::new(config(&home));
    Wish { _dir: dir, home, repo, bridge, notice }
}

impl Wish {
    fn goal(&self, mut args: Value) -> Value {
        args["session"] = json!("s");
        call(&self.bridge, "goal", &args)["structuredContent"].clone()
    }
    fn current(&self) -> goal::Goal {
        goal::load(&self.home, "s").unwrap().unwrap()
    }
    fn store(&self) -> PathBuf {
        orch::store_for_goal(&self.home, &self.current()).unwrap()
    }
    fn journal(&self) -> Vec<Value> {
        serde_json::from_slice(&fs::read(self.store().join("step-journal.json")).unwrap()).unwrap()
    }
    fn trail(&self) -> Vec<Vec<String>> {
        fs::read_to_string(self.store().join("decisions.tsv"))
            .unwrap_or_default()
            .lines()
            .skip(1)
            .map(|l| l.split('\t').map(str::to_owned).collect())
            .filter(|row: &Vec<String>| row[1].starts_with("playbook:"))
            .collect()
    }
    fn done(&self) -> Value {
        self.goal(json!({"status":"done"}))
    }
}

fn refused(reply: &Value, kind: &str) -> String {
    assert_eq!(reply["status"], "bridge_error", "expected a refusal: {reply}");
    assert_eq!(reply["error"]["kind"], kind, "{reply}");
    reply["error"]["message"].as_str().unwrap().to_owned()
}

fn completed(reply: &Value) {
    assert_eq!(reply["status"], "completed", "{reply}");
}

fn all_done(ids: &[&str]) -> Value {
    json!(ids.iter().map(|id| json!({"id":id,"done":format!("astra/{id}.md")})).collect::<Vec<_>>())
}

fn vendored(path: &str) -> String {
    fs::read_to_string(common::repo_root().join(path)).unwrap().replace("\r\n", "\n")
}

/// The numbered step lines of a vendored poteto-mode playbook, read independently of the catalog.
fn numbered(name: &str) -> Vec<String> {
    vendored(&format!("third_party/pstack/skills/poteto-mode/playbooks/{name}.md"))
        .lines()
        .filter(|l| l.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .map(str::to_owned)
        .collect()
}

#[test]
fn routed_wish_cannot_close_done_with_an_unrecorded_step() {
    let w = wish("整理 README 的安裝段落");
    assert_eq!(w.current().other["playbook"], "figure-it-out", "an unmatched Chinese wish routes to figure-it-out");
    let message = refused(&w.done(), "unresolved_step");
    assert!(
        message.contains("figure-it-out") && message.contains("- principles_read: "),
        "the refusal names the playbook and each unrecorded step: {message}"
    );
    assert_eq!(w.current().status, "active", "a refused close leaves the goal active");
}

#[test]
fn recorded_steps_close_done_without_playbook_store_artifacts() {
    let w = wish("整理 README 的安裝段落");
    let mut steps = all_done(&FIGURE_IT_OUT);
    steps[3] = json!({"id":"phase_c_loop","skip":"review wish: nothing dispatched"});
    let recorded = w.goal(json!({"steps":steps}));
    completed(&recorded);
    assert_eq!(recorded["steps"]["recorded"], json!(FIGURE_IT_OUT), "{recorded}");
    assert_eq!(recorded["playbook"]["unrecorded"], json!([]), "{recorded}");
    for shadow in ["goal.json", "plan.json", "grounding", "decisions.jsonl", "reply-evidence.json"] {
        assert!(!w.store().join(shadow).exists(), "the close needs no playbook-store {shadow}");
    }
    let closed = w.done();
    completed(&closed);
    assert_eq!(closed["goal"]["status"], "done", "{closed}");
    let journal = w.journal();
    let order: Vec<_> = journal.iter().map(|r| r["step"].as_str().unwrap()).collect();
    assert_eq!(order, FIGURE_IT_OUT, "one row per step, in catalog order");
    assert_eq!(journal[3]["state"], "skip: review wish: nothing dispatched");
    assert_eq!(journal[0]["evidence"], "astra/principles_read.md");
    assert!(journal.iter().all(|r| r["playbook"] == "figure-it-out" && r["ts"].as_str().is_some_and(|t| !t.is_empty())));
    let trail = w.trail();
    let phases: Vec<_> = trail.iter().map(|r| r[1].as_str()).collect();
    let expected: Vec<_> = FIGURE_IT_OUT.iter().map(|id| format!("playbook:figure-it-out/{id}")).collect();
    assert_eq!(phases, expected, "one decisions.tsv row per record, the step id in its key");
    assert!(trail[3][2] == "skip" && trail[3][3] == "review wish: nothing dispatched", "{trail:?}");
}

#[test]
fn refusal_message_is_actionable() {
    let w = wish("整理 README 的安裝段落");
    let message = refused(&w.done(), "unresolved_step");
    let ids: Vec<_> = message
        .lines()
        .filter_map(|l| l.strip_prefix("- ")?.split_once(": ").map(|(id, _)| id.to_owned()))
        .collect();
    assert_eq!(ids, FIGURE_IT_OUT, "the refusal lists every unrecorded step id: {message}");
    let skips: Vec<_> = ids.iter().map(|id| json!({"id":id,"skip":"not needed for a README edit"})).collect();
    completed(&w.goal(json!({"steps":skips})));
    completed(&w.done());
}

#[test]
fn goal_notice_carries_the_playbook_steps_verbatim() {
    let w = wish("整理 README 的安裝段落");
    assert!(
        w.notice.contains("Record each step with the bridge goal tool as it lands, and at the latest before the close step")
            && w.notice.contains("Recording on the close call is only a recovery path."),
        "the notice carries the recording instruction: {}",
        w.notice
    );
    let skill = vendored("third_party/pstack/skills/figure-it-out/SKILL.md");
    let (_, rest) = skill.split_once("\n## Start\n").unwrap();
    let mut sections = 0;
    for section in rest.split("\n## ") {
        let section = section.split("**Reply:**").next().unwrap();
        let mut lines = section.lines();
        let heading = lines.next().unwrap();
        if heading.starts_with("Phase ") {
            sections += 1;
            assert!(w.notice.contains(&format!("## {heading}")), "missing heading {heading}");
        }
        for line in lines.filter(|l| !l.trim().is_empty()) {
            assert!(w.notice.contains(line), "the notice must carry the vendored line verbatim: {line}");
        }
    }
    assert_eq!(sections, 5, "figure-it-out has five phases");
    assert_eq!(w.current().other["playbook_steps"], 1, "the goal is marked where its steps were shown");

    let hinted = wish("fix the off by one in the counter");
    assert_eq!(hinted.current().other["playbook"], "bug-fix");
    let lines = numbered("bug-fix");
    assert_eq!(lines.len(), 6);
    for line in lines {
        assert!(hinted.notice.contains(&line), "missing bug-fix step {line}: {}", hinted.notice);
    }
}

#[test]
fn mode_reply_lists_the_rerouted_playbooks_steps() {
    let w = wish("整理 README 的安裝段落");
    let reply = w.goal(json!({"mode":"answer"}));
    completed(&reply);
    assert_eq!(reply["playbook"]["id"], "investigation", "{reply}");
    let texts: Vec<_> = reply["playbook"]["unrecorded"].as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap().to_owned()).collect();
    assert_eq!(texts, numbered("investigation"), "the mode reply carries the new playbook's steps verbatim");
    let ids: Vec<_> = reply["playbook"]["unrecorded"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
    assert_eq!(ids, [json!("trace"), json!("checkpoint"), json!("answer"), json!("unslop")]);
}

#[test]
fn a_review_wish_never_routes_to_a_change_default_playbook() {
    let w = wish("add a dark mode toggle");
    assert_eq!(w.current().other["playbook"], "feature");
    let reply = w.goal(json!({"mode":"review"}));
    completed(&reply);
    assert_eq!(reply["playbook"]["id"], "investigation", "a review wish cannot run feature's mandatory implement: {reply}");
    assert_eq!(w.current().other["playbook"], "investigation");
    assert_eq!(
        (w.current().mode.as_deref(), reply["goal"]["mode"].as_str()),
        (Some("review"), Some("review")),
        "the re-route changes the playbook only; the declared review mode stays"
    );
    completed(&w.goal(json!({"steps":all_done(&["trace", "checkpoint", "answer", "unslop"])})));
    completed(&w.done());
}

#[test]
fn feature_implement_cannot_be_skipped() {
    let w = wish("add a dark mode toggle");
    completed(&w.goal(json!({"mode":"change"})));
    assert_eq!(w.current().other["playbook"], "feature");
    let message = refused(&w.goal(json!({"steps":[{"id":"implement","skip":"small change"}]})), "invalid_argument");
    assert!(message.contains("implement"), "{message}");
    assert!(!w.store().join("step-journal.json").exists(), "a refused record writes nothing");
    let by_number = w.goal(json!({"steps":[{"id":4,"done":"src/theme.rs"},{"id":"TRACE","done":"astra/plan.json"}]}));
    completed(&by_number);
    assert_eq!(by_number["steps"]["recorded"], json!(["trace", "implement"]), "ids resolve by number or case-insensitively");
    let unknown = refused(&w.goal(json!({"steps":[{"id":"deploy","done":"x"}]})), "invalid_argument");
    assert!(unknown.contains("trace, explore, checkpoint, implement"), "an unknown id lists the valid ones: {unknown}");
}

#[test]
fn steps_recorded_out_of_order_or_twice_resolve_once() {
    let w = wish("整理 README 的安裝段落");
    completed(&w.goal(json!({"steps":[{"id":"phase_e_verify","done":"report"}]})));
    completed(&w.goal(json!({"steps":all_done(&FIGURE_IT_OUT[..5])})));
    completed(&w.goal(json!({"steps":[{"id":"phase_b_design","skip":"mechanical edit"}]})));
    completed(&w.goal(json!({"steps":[{"id":"phase_b_design","skip":"mechanical edit"}]})));
    let order: Vec<_> = w.journal().iter().map(|r| r["step"].as_str().unwrap().to_owned()).collect();
    assert_eq!(order, FIGURE_IT_OUT, "recording order never matters");
    assert_eq!(w.journal()[2]["state"], "skip: mechanical edit", "the last record wins");
    let design: Vec<_> = w.trail().into_iter().filter(|r| r[1] == "playbook:figure-it-out/phase_b_design").map(|r| r[2].clone()).collect();
    assert_eq!(design, ["done", "skip"], "the trail keeps both records and drops the identical repeat");
    completed(&w.done());
}

#[test]
fn a_rerouted_wish_needs_the_new_playbooks_steps() {
    let w = wish("整理 README 的安裝段落");
    completed(&w.goal(json!({"steps":all_done(&FIGURE_IT_OUT)})));
    goal::interject(&w.home, "s", "其實只要回答問題").unwrap();
    completed(&w.goal(json!({"mode":"answer"})));
    let message = refused(&w.done(), "unresolved_step");
    assert!(
        message.starts_with("investigation:") && message.contains("- trace: ") && !message.contains("principles_read"),
        "the refusal lists the routed playbook's steps, not the stale ones: {message}"
    );
    completed(&w.goal(json!({"steps":all_done(&["trace", "checkpoint", "answer", "unslop"]), "status":"done"})));
    assert_eq!(w.current().status, "done", "steps may ride on the close call as a recovery path");
    let kept: Vec<_> = w
        .journal()
        .iter()
        .map(|r| format!("{}/{}", r["playbook"].as_str().unwrap(), r["step"].as_str().unwrap()))
        .collect();
    let expected: Vec<_> = FIGURE_IT_OUT
        .iter()
        .map(|id| format!("figure-it-out/{id}"))
        .chain(["trace", "checkpoint", "answer", "unslop"].map(|id| format!("investigation/{id}")))
        .collect();
    assert_eq!(kept, expected, "the new playbook's records keep the earlier playbook's rows for the report");
}

#[test]
fn the_trail_follows_each_change_of_a_step() {
    let w = wish("整理 README 的安裝段落");
    for step in [
        json!({"id":"phase_b_design","skip":"mechanical edit"}),
        json!({"id":"phase_b_design","skip":"one-line change"}),
        json!({"id":"phase_b_design","done":"astra/plan-final.md"}),
        json!({"id":"phase_b_design","skip":"mechanical edit"}),
        json!({"id":"phase_b_design","skip":"mechanical edit"}),
    ] {
        completed(&w.goal(json!({"steps":[step]})));
    }
    let design: Vec<_> = w
        .trail()
        .into_iter()
        .filter(|r| r[1] == "playbook:figure-it-out/phase_b_design")
        .map(|r| format!("{}: {}", r[2], if r[2] == "skip" { &r[3] } else { &r[4] }))
        .collect();
    assert_eq!(
        design,
        ["skip: mechanical edit", "skip: one-line change", "done: astra/plan-final.md", "skip: mechanical edit"],
        "decisions.tsv gets a row for each changed record and drops only a repeat of the latest, so its last row agrees with the journal"
    );
    assert_eq!(w.journal()[0]["state"], "skip: mechanical edit");
}

#[test]
fn a_resumed_wish_keeps_its_journal() {
    let w = wish("整理 README 的安裝段落");
    completed(&w.goal(json!({"steps":all_done(&FIGURE_IT_OUT[..3])})));
    goal::interrupt(&w.home, "s", "context lost").unwrap();
    goal::reopen(&w.home, "s").unwrap();
    assert_eq!(w.journal().len(), 3, "a resumed wish keeps its journal");
    let message = refused(&w.done(), "unresolved_step");
    assert!(message.contains("3 playbook steps are not recorded"), "{message}");
    completed(&w.goal(json!({"steps":all_done(&FIGURE_IT_OUT[3..])})));
    completed(&w.done());
}

#[test]
fn corrupt_journal_is_replaced_not_a_trap() {
    let w = wish("整理 README 的安裝段落");
    let store = w.store();
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("step-journal.json"), "{").unwrap();
    let message = refused(&w.done(), "invalid_playbook_record");
    assert!(message.contains("record the steps again"), "the refusal names the remedy: {message}");
    let recorded = w.goal(json!({"steps":all_done(&FIGURE_IT_OUT)}));
    completed(&recorded);
    let aside = recorded["steps"]["replaced_journal"].as_str().unwrap();
    assert!(Path::new(aside).is_file() && aside.contains("step-journal.json.corrupt-"), "{recorded}");
    completed(&w.done());
}

#[test]
fn windows_spelled_project_paths_reach_the_same_journal() {
    let dir = common::temp();
    let home = dir.path().join("home");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let spelled = repo.to_string_lossy().into_owned();
    #[cfg(windows)]
    let spelled = {
        let mut s = spelled.replace('/', "\\");
        let first = s[..1].to_owned();
        let flipped = if first == first.to_uppercase() { first.to_lowercase() } else { first.to_uppercase() };
        s.replace_range(..1, &flipped);
        s
    };
    submit(&home, Some(Path::new(&spelled)), "整理 README 的安裝段落");
    let bridge = Bridge::new(config(&home));
    let reply = call(&bridge, "goal", &json!({"session":"s","steps":all_done(&FIGURE_IT_OUT)}))["structuredContent"].clone();
    completed(&reply);
    let g = goal::load(&home, "s").unwrap().unwrap();
    assert!(orch::store_for_goal(&home, &g).unwrap().join("step-journal.json").is_file());
    completed(&call(&bridge, "goal", &json!({"session":"s","status":"done"}))["structuredContent"]);
}

#[test]
fn wishes_without_a_gated_playbook_close_as_before() {
    let dir = common::temp();
    let home = dir.path().join("home");
    let bridge = Bridge::new(config(&home));
    let done = |session: &str| call(&bridge, "goal", &json!({"session":session,"status":"done"}))["structuredContent"].clone();
    fs::create_dir_all(home.join("goals")).unwrap();
    for (session, playbook) in [("legacy", None), ("removed", Some("orchestrate"))] {
        let mut g = json!({"wish":"整理","cwd":dir.path(),"status":"active","amendments":[],"project":"repo",
            "wish_id":"w-0000000000001-00000a","playbook_steps":1});
        if let Some(id) = playbook {
            g["playbook"] = json!(id);
        }
        fs::write(home.join(format!("goals/{session}.json")), g.to_string()).unwrap();
        completed(&done(session));
    }
    let event = json!({"hook_event_name":"UserPromptSubmit","session_id":"bare","prompt":"/chronos:wish 整理"});
    hook::handle(&event, Some(&home), false).unwrap();
    assert!(goal::load(&home, "bare").unwrap().unwrap().other.get("playbook_steps").is_none(), "no store, no gate");
    completed(&done("bare"));
    goal::open(&home, "direct", "整理", dir.path().to_str()).unwrap();
    completed(&done("direct"));
}

#[test]
fn inconclusive_and_blocked_closes_ignore_the_journal() {
    for (status, note) in [
        ("inconclusive", CLOSE_AUDIT_NOTE.to_owned()),
        ("blocked", format!("Reason: credential required\n{CLOSE_AUDIT_NOTE}")),
    ] {
        let w = wish("整理 README 的安裝段落");
        fs::create_dir_all(w.store().join("reports")).unwrap();
        fs::write(w.store().join("reports/attempt.txt"), "two runs disagree").unwrap();
        let closed = goal::set_status(&w.home, "s", status, Some(note.as_str())).unwrap();
        assert_eq!(closed["goal"]["status"], status, "{closed}");
        let stop = json!({"hook_event_name":"Stop","session_id":"s"});
        assert!(hook::handle(&stop, Some(&w.home), false).is_none(), "Stop adds no block for a closed goal");
    }
}

#[test]
fn stop_reason_names_unrecorded_steps_and_adds_no_block_condition() {
    let w = wish("整理 README 的安裝段落");
    completed(&w.goal(json!({"steps":all_done(&FIGURE_IT_OUT[..1])})));
    let reason = hook::stop_reason_in(&w.home, "s", &w.current());
    assert!(
        reason.contains("Unrecorded playbook steps (figure-it-out): phase_a_frame, phase_b_design"),
        "{reason}"
    );
    let stop = json!({"hook_event_name":"Stop","session_id":"s"});
    assert_eq!(hook::handle(&stop, Some(&w.home), false).unwrap()["decision"], "block");
    assert!(
        hook::handle(&stop, Some(&w.home), false).is_none(),
        "unrecorded steps add no block condition: a second Stop on the same work state is allowed while they stay unrecorded"
    );
    completed(&w.goal(json!({"steps":all_done(&FIGURE_IT_OUT[1..])})));
    assert!(
        !hook::stop_reason_in(&w.home, "s", &w.current()).contains("Unrecorded playbook steps"),
        "the advice goes once every step is recorded"
    );
    assert!(
        hook::handle(&stop, Some(&w.home), false).is_none(),
        "recording steps is not work-state progress, so a second Stop on the same work state is allowed"
    );
}

#[test]
fn a_change_wish_needs_verified_units_then_its_recorded_steps() {
    let temp = common::temp();
    let home = temp.path();
    let (store, repo) = proof_fixture::goal_repo(home);
    let shown = submit(home, Some(&repo), "test completion");
    assert!(shown["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("principles_read"));
    let bridge = Bridge::new(config(home));
    let goal_call = |args: Value| call(&bridge, "goal", &args)["structuredContent"].clone();
    let done = || goal_call(json!({"session":"s","status":"done"}));
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::create_dir(store.join("inbox")).unwrap();
    let brief = store.join("unit.brief");
    fs::write(&brief, "GOAL test\nSCOPE unit.txt\nVERIFY git diff --check\n").unwrap();
    fs::write(repo.join("unit.txt"), "review me\n").unwrap();
    let header = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n";
    fs::write(store.join("units.tsv"), format!("{header}unit\tt\tpending\t\t\t\t{}\n", brief.display())).unwrap();
    refused(&done(), "not_done");
    let orch::Begin::Run { attempt_id, .. } = orch::begin_unit(&store, "unit", "sol", &repo, false).unwrap() else {
        panic!("the pending unit must run");
    };
    let worker = json!({"status":"completed","file_changes":[]});
    orch::finish_unit(&store, "unit", &attempt_id, &repo, "sol", "gpt-worker", &worker).unwrap();
    orch::record_review(&store, &["unit".into()], "claude-review", true, &repo).unwrap();
    let mut repeated = orch::evidence(&store, "unit").unwrap().into_iter().map(|r| r.ts).max();
    proof_fixture::full_passes(&store, &repo, || repeated.take().unwrap_or_else(axiom::base::now_iso));
    orch::append_evidence(&store, "_stages", &orch::Evidence {
        kind: "rewrite".into(), command: "model".into(), exit_code: 0,
        commit: String::new(), ts: axiom::base::now_iso(),
    }).unwrap();
    proof_fixture::assert_current_evidence(&store, &repo);
    let message = refused(&done(), "unresolved_step");
    assert!(message.starts_with("figure-it-out: 6 playbook steps"), "verified units alone do not close a routed wish: {message}");
    completed(&goal_call(json!({"session":"s","steps":all_done(&FIGURE_IT_OUT)})));
    completed(&done());
}

#[test]
fn orch_report_prints_each_recorded_step_and_skip_reason() {
    let w = wish("整理 README 的安裝段落");
    let mut steps = all_done(&FIGURE_IT_OUT);
    steps[2] = json!({"id":"phase_b_design","skip":"one-line edit, nothing to design"});
    completed(&w.goal(json!({"steps":steps})));
    let project = w.current().project.unwrap();
    let orch = |args: &[&str]| {
        call(&w.bridge, "orch", &json!({"project":project,"args":args}))["structuredContent"].clone()
    };
    completed(&orch(&["init"]));
    let report = orch(&["report", "--repo", w.repo.to_str().unwrap()]);
    completed(&report);
    let text = report["stdout"].as_str().unwrap();
    let section = text.split("## Playbook steps\n").nth(1).unwrap_or_else(|| panic!("no Playbook steps section: {text}"));
    assert!(section.starts_with("Playbook: figure-it-out\n- principles_read: done: astra/principles_read.md ("), "{section}");
    assert!(section.contains("- phase_b_design: skip: one-line edit, nothing to design ("), "the report shows the skip reason: {section}");
}
