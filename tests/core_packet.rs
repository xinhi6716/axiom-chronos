use axiom::{goal, orch};
use serde_json::json;
use std::{fs, path::PathBuf};
use axiom::base::Res;
use axiom::orch::hooks::SupervisorCtl;
use axiom::session::decision::{run_pending, CoreSession, Signal};
use std::{cell::Cell, collections::VecDeque, path::Path};
use std::sync::atomic::{AtomicUsize, Ordering};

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
    assert!(packet.starts_with(&format!("WISH, verbatim:\n{wish}")), "packet opens with the exact wish");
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
    assert!(packet.starts_with("WISH, file reference:"), "an oversize wish is referenced, not clipped");
    assert!(packet.len() <= 4000, "packet stays below the conservative byte budget");
    assert!(packet.contains("m149"), "150-unit fixture retains the entire thread list");
}

#[test]
fn packet_deterministic_for_store_state() {
    let (_home, store) = fixture("Track persisted progress");
    let first = orch::packet::packet(&store);
    assert!(first.is_ok(), "a valid store yields a packet");
    assert_eq!(first.unwrap(), orch::packet::packet(&store).unwrap(), "unchanged store yields identical bytes");
}

#[test]
fn packet_threads_have_exactly_one_engine_tag() {
    let (_home, store) = fixture("Recall progress");
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu1\tm1\tpending\t\t\t\t\nu2\tm1\tpending\t\t\t\t\n").unwrap();
    let packet = orch::packet::packet(&store).unwrap_or_default();
    let threads: Vec<_> = packet.lines().filter(|line| line.starts_with("- m1 [")).collect();
    assert_eq!(threads, ["- m1 [planned]"], "one engine-derived tag for each module");
}

#[test]
fn run_is_split_at_1000_lines() {
    assert!(include_str!("../src/session/run.rs").lines().count() <= 1000, "session runner is split at 1,000 lines");
}

#[test]
fn packet_names_pending_decision() {
    let (_home, store) = fixture("Prepare the change");
    fs::write(store.join("adjudication.pending"), "change-scope\n").unwrap();
    let packet = orch::packet::packet(&store).unwrap_or_default();
    assert!(packet.contains("PENDING DECISION: change-scope"), "pending adjudication is named from the durable store");
    assert!(packet.contains("all verification complete"), "status is read from watch's status file");
}

#[test]
fn packet_manifest_lists_inlined_principles() {
    use sha2::{Digest, Sha256};
    let (_home, store) = fixture("Recall the previous decision");
    let text = "Read the real artifact first.";
    let oversized = "x".repeat(5000);
    let packet = orch::packet::packet_for_session(&store, "fresh-core", &[
        ("principle-prove-it-works", text),
        ("principle-oversize", &oversized),
    ]);
    assert!(packet.is_ok(), "building the decision packet writes a session manifest");
    assert!(packet.unwrap().contains(text), "manifested leaf is in the packet");
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(store.join("packets/fresh-core.json")).unwrap()).unwrap();
    assert_eq!(manifest["leaves"], json!([{"id": "principle-prove-it-works", "sha256": format!("{:x}", Sha256::digest(text))}]), "manifest hashes only complete inlined leaves");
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
}

impl CoreSession for FakeSession<'_> {
    fn next(&mut self) -> Res<Signal> {
        let signal = self.signals.pop_front().unwrap_or(Signal::Exited);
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
    let result = run_pending::<FakeSession>(&ctl, &store, &store, || Ok(false), |_, _| {
        panic!("no pending decision means there must be no model launch")
    });
    assert!(result.is_ok(), "idle work leaves only the supervisor running");
    assert_eq!(ctl.0.load(Ordering::Relaxed), 1, "start the supervisor even without a core decision");
}

#[test]
fn three_triggers_start_fresh_session_with_packet() {
    use Signal::*;
    for trigger in [vec![MalformedCall, ValidCall, MalformedCall, MalformedCall],
                    vec![McpTimeout], vec![Context(150_000), Context(150_001)]] {
        let (_home, store) = fixture("Keep verified work");
        let ctl = FakeSupervisor::default();
        let completed = Cell::new(false);
        let live = Cell::new(false);
        let mut launches = Vec::new();
        let mut script = VecDeque::from([trigger, vec![Recorded]]);
        let result = run_pending(&ctl, &store, &store, || Ok(!completed.get()), |id, packet| {
            assert!(!live.replace(true), "close the old session before opening its replacement");
            assert!(packet.starts_with("WISH, verbatim:\nKeep verified work"));
            launches.push(id.to_owned());
            Ok(FakeSession { signals: script.pop_front().unwrap().into(), completed: &completed, live: &live })
        });
        assert!(result.is_ok(), "the three recovery triggers are handled");
        assert_eq!(launches.len(), 2, "each trigger launches exactly one replacement");
        assert_ne!(launches[0], launches[1], "the replacement is a fresh session");
        assert!(!live.get(), "recording the decision closes its session");
        assert_eq!(ctl.0.load(Ordering::Relaxed), 1, "replacement does not restart the supervisor");
    }
}

#[test]
fn session_no_longer_uses_external_codegraph() {
    for source in [include_str!("../src/session/run.rs"), include_str!("../src/session/render.rs")] {
        assert!(!source.contains("codegraph::"), "session uses the native graph bridge instead of codegraph");
    }
}
