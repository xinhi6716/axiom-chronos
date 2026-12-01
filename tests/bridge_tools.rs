mod common;
#[allow(dead_code)]
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;
#[path = "bridge_tools/playbook_steps.rs"]
mod playbook_steps;

use axiom::{
    bridge::{call, tools, Bridge, Config},
    orch,
};
use serde_json::json;
use std::fs;

fn config(home: &std::path::Path) -> Config {
    Config {
        data_home: Some(home.into()),
        codex: Ok(common::fake("fake_codex")),
        wsl: None,
        on_windows: false,
    }
}

#[test]
fn tool_contract_and_rewrite_evidence() {
    let temp = common::temp();
    let marker = temp.path().join("started");
    let wrapper = temp.path().join("marker.py");
    fs::write(&wrapper, "import pathlib,runpy,sys\npathlib.Path(sys.argv[1]).write_text('started')\nsys.argv=sys.argv[2:]\nrunpy.run_path(sys.argv[0],run_name='__main__')\n").unwrap();
    let mut cfg = config(temp.path());
    cfg.codex = Ok(vec![
        common::python(),
        wrapper.to_string_lossy().into_owned(),
        marker.to_string_lossy().into_owned(),
        common::repo_root().join("tests/fakes/fake_codex.py").to_string_lossy().into_owned(),
    ]);
    let b = Bridge::new(cfg);
    let descriptors = tools();
    let list = descriptors.as_array().unwrap();
    let names: Vec<_> = list.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "codex_run",
            "orch",
            "run_on_linux",
            "memory_record",
            "memory_search",
            "memory_get",
            "memory_digest",
            "graph_explore",
            "goal",
            "bridge_status",
            "approval"
        ]
    );
    assert!(!names.contains(&"review_code"));
    assert!(!names.contains(&"gemini_preview"));
    assert_eq!(
        list.iter().find(|t| t["name"] == "bridge_status").unwrap()["description"],
        "Report the Codex executable and app-server status."
    );
    let description = list.iter().find(|t| t["name"] == "codex_run").unwrap()["description"]
        .as_str()
        .unwrap();
    let phrase = "Unit mode: pass exactly `project`, `unit`, `role` (terra or sol) and `cwd`, plus `track` and `brief_file` (the brief's path in the store) to register a new unit in the same call; the bridge reads the registered brief, runs its VERIFY (cmd on Windows, sh on Linux) and, when every unit of the module has passed VERIFY, runs the module ACCEPT and returns it as `accept`. Brief mode is for role astra: pass `brief`, `cwd`, `project` and `save_to`.";
    assert!(description.contains(phrase));
    let stripped = description.replace(phrase, "");
    assert!(!stripped.contains(phrase));
    assert!(description.contains("A registered brief can set EFFORT and TIER; unit mode takes no argument for them."));
    let clean = |text: &str| {
        let lower = text.to_lowercase();
        !lower.contains("gemini") && !lower.contains("rewrite")
            && !lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|word| word == "agy")
    };
    let serialized = descriptors.to_string();
    assert!(clean(&serialized));
    assert!(!clean(&(serialized + "gemini")));
    let path = temp.path().join("orchestrate/demo/reports/_stages.evidence.tsv");
    for (name, args) in [
        ("gemini_preview", json!({"prompt":"hello","project":"demo","stage":"rewrite"})),
        ("review_code", json!({})),
    ] {
        let removed = call(&b, name, &args);
        assert_eq!(removed["structuredContent"]["status"], "bridge_error");
        assert_eq!(removed["structuredContent"]["error"]["kind"], "unknown_tool");
        assert!(!path.exists());
        assert!(!marker.exists());
    }
    let status = call(&b, "bridge_status", &json!({}));
    assert_eq!(status["structuredContent"]["status"], "completed");
    assert!(status["structuredContent"].get("codex").is_some());
    assert!(status["structuredContent"].get("agy").is_none());
    assert!(marker.exists());
}

#[test]
fn legacy_second_review_evidence_remains_readable() {
    proof_fixture::compose();
    let temp = common::temp();
    let store = temp.path();
    fs::create_dir_all(store.join("reports")).unwrap();
    fs::write(
        store.join("reports/_stages.evidence.tsv"),
        "kind\tcommand\texit_code\tcommit\tts\nsecond_review\tclaude-critic\t0\t\t1\n",
    )
    .unwrap();
    assert!(orch::astra_gate(store).is_err());
    orch::record_stage(store, "astra", "gpt-6-astra", true).unwrap();
    fs::create_dir_all(store.join("astra")).unwrap();
    for name in ["plan.json", "review.json", "ruling.md", "plan-final.md"] {
        fs::write(store.join("astra").join(name), "content").unwrap();
    }
    assert!(orch::astra_gate(store).is_ok());
    let rows = fs::read_to_string(store.join("reports/_stages.evidence.tsv")).unwrap();
    assert!(rows
        .lines()
        .any(|line| line.starts_with("second_review\tclaude-critic\t0\t")));
}

#[test]
fn goal_tool_closes_inconclusive_only_with_a_note() {
    let temp = common::temp();
    let bridge = Bridge::new(config(temp.path()));
    let descriptors = tools();
    let goal = descriptors.as_array().unwrap().iter().find(|t| t["name"] == "goal").unwrap();
    assert_eq!(
        goal["inputSchema"]["properties"]["status"]["enum"],
        json!(["done", "blocked", "waiting", "inconclusive"]),
        "the goal tool must offer the inconclusive close goal::transition accepts"
    );
    let description = goal["description"].as_str().unwrap();
    assert!(
        description.contains("inconclusive with a note"),
        "the goal tool description names the inconclusive close and its note: {description}"
    );
    axiom::goal::open(temp.path(), "s", "find out whether the cache change helps", None).unwrap();
    let close = |args: serde_json::Value| call(&bridge, "goal", &args)["structuredContent"].clone();
    for note in [None, Some("  ")] {
        let mut args = json!({"session":"s","status":"inconclusive"});
        if let Some(note) = note {
            args["note"] = json!(note);
        }
        let refused = close(args);
        assert_eq!(
            refused["error"]["kind"], "invalid_argument",
            "an inconclusive close without a note must be refused: {refused}"
        );
        assert_eq!(axiom::goal::load(temp.path(), "s").unwrap().unwrap().status, "active");
    }
    let closed = close(json!({"session":"s","status":"inconclusive","note":"two runs disagree; the effect is within noise"}));
    assert_eq!(closed["status"], "completed", "{closed}");
    assert_eq!(closed["goal"]["status"], "inconclusive", "{closed}");
    let stored = axiom::goal::load(temp.path(), "s").unwrap().unwrap();
    assert_eq!(
        (stored.status.as_str(), stored.note.as_deref()),
        ("inconclusive", Some("two runs disagree; the effect is within noise"))
    );
}
