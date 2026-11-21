mod common;

use serde::Deserialize;
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    process::Command,
    sync::OnceLock,
};

#[derive(Deserialize)]
struct Use {
    from: String,
    to: String,
    file: String,
    line: usize,
    symbol: String,
}

#[derive(Deserialize)]
struct Metrics {
    uses: Vec<Use>,
}

#[derive(Deserialize)]
struct Layer {
    layer: usize,
    modules: Vec<String>,
}

#[derive(Deserialize)]
struct Rules {
    layers: Vec<Layer>,
}

fn uses() -> &'static [Use] {
    static METRICS: OnceLock<Metrics> = OnceLock::new();
    let metrics = METRICS.get_or_init(|| {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        let python = std::env::var_os("AXIOM_TEST_PYTHON")
            .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
        let output = Command::new(python)
            .arg("-B")
            .arg(repo.join("tools/arch/measure.py"))
            .arg("--repo")
            .arg(repo)
            .output()
            .expect("launch E2 measure.py");
        assert!(
            output.status.success(),
            "E2 measure.py failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).expect("decode E2 use occurrences")
    });
    &metrics.uses
}

const RULED: [(&str, &str, &str); 4] = [
    ("src/storage/preflight.rs", "storage", "orch"),
    ("src/usage/review_stats.rs", "usage", "orch"),
    ("src/engine/calls.rs", "engine", "council"),
    ("src/laya/shadow/", "laya", "evolve"),
];

const OWNED: &[&str] = &[
    "src/provenance/mod.rs",
    "src/storage/preflight.rs",
    "src/usage/review_stats.rs",
    "src/usage/laya.rs",
    "src/engine/calls.rs",
    "src/graph/feedback.rs",
    "src/graph/launch.rs",
    "src/graph/measure.rs",
    "src/graph/ingest/orch.rs",
    "src/graph/ingest/research.rs",
    "src/laya/curate/",
    "src/laya/router/",
    "src/laya/pipeline.rs",
    "src/laya/shadow/",
    "src/review/roles.rs",
    "src/modes/runners.rs",
    "src/evolve/repo.rs",
    "src/bridge/tools.rs",
    "src/cli/compose.rs",
];

fn in_scope(file: &str, scope: &str) -> bool {
    file == scope || (scope.ends_with('/') && file.starts_with(scope))
}

fn matches_rule(u: &Use, (scope, from, to): (&str, &str, &str)) -> bool {
    in_scope(&u.file, scope) && u.from == from && u.to == to
}

fn assert_no_uses<'a>(rule: &str, violations: impl Iterator<Item = &'a Use>) {
    let locations: Vec<_> = violations
        .map(|u| format!("{}:{}: {} -> {} ({})", u.file, u.line, u.from, u.to, u.symbol))
        .collect();
    assert!(locations.is_empty(), "{rule}\n{}", locations.join("\n"));
}

fn layer_ranks() -> HashMap<String, usize> {
    let rules: Rules = serde_json::from_str(include_str!("../tools/arch/ruled_r2.json"))
        .expect("decode the ruled R2 layers");
    rules
        .layers
        .into_iter()
        .flat_map(|layer| {
            let rank = layer.layer;
            layer.modules.into_iter().map(move |m| (m, rank))
        })
        .collect()
}

fn unexpected_upward_uses<'a>(all: &'a [Use], ranks: &HashMap<String, usize>) -> Vec<&'a Use> {
    all.iter()
        .filter(|u| OWNED.iter().any(|scope| in_scope(&u.file, scope)))
        .filter(|u| {
            let rank = |module: &str| {
                ranks.get(module).unwrap_or_else(|| {
                    panic!("ruled_r2.json has no layer for {module} at {}:{}", u.file, u.line)
                })
            };
            rank(&u.from) < rank(&u.to) && !RULED.iter().any(|rule| matches_rule(u, *rule))
        })
        .collect()
}

#[test]
fn preflight_does_not_name_orch() {
    assert_no_uses(
        "R2-3 #3: storage preflight must not depend on orch",
        uses().iter().filter(|u| matches_rule(u, RULED[0])),
    );
}

#[test]
fn review_stats_does_not_name_orch() {
    assert_no_uses(
        "R2-3 #6: review statistics must not depend on orch",
        uses().iter().filter(|u| matches_rule(u, RULED[1])),
    );
}

#[test]
fn laya_usage_appends_under_the_callers_store_lock() {
    use axiom::{
        base::laya_dir,
        orch::store::lock_store,
        usage::laya::{record, UsageEvent},
    };

    let home = common::temp();
    let dir = laya_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    let event = UsageEvent {
        id: "one-inference".into(),
        ts_ms: 1,
        model_version: "test".into(),
        kind: "inference".into(),
        backend: "cpu".into(),
        tokens: Some(7),
        gpu_hours: None,
        compute_units: None,
    };

    let guard = lock_store(&dir).unwrap();
    let result = record(home.path(), &event);
    assert!(
        result.is_ok(),
        "R2-3 #6: the Laya usage append must succeed under the caller's store lock without re-entry: {result:?}"
    );
    let bytes = std::fs::read(dir.join("usage.jsonl")).unwrap();
    assert_eq!(serde_json::from_slice::<UsageEvent>(&bytes).unwrap(), event);
    assert!(dir.join(".orch.lock").is_file(), "the append must leave the caller's guard held");
    drop(guard);
    assert!(!dir.join(".orch.lock").exists());
}

#[test]
fn shadow_observer_runs_inference_before_locking_the_usage_append() {
    use axiom::{
        base::{laya_dir, Res},
        laya::{
            infer::{Abstain, Classifier, Prediction},
            router::{read_records, Decision, DecisionKind, DecisionObserver, ShadowObserver},
        },
        orch::store::lock_store,
        usage::laya::summarize,
    };
    use std::{
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    struct Probe {
        dir: PathBuf,
        lock_available: Mutex<Vec<bool>>,
    }
    impl Classifier for Probe {
        fn model_version(&self) -> String {
            "lock-probe".into()
        }
        fn predict(&self, _: &str, _: &str, labels: &[String], _: &str) -> Res<Prediction> {
            let available = lock_store(&self.dir).is_ok();
            self.lock_available.lock().unwrap().push(available);
            Ok(Prediction {
                labels: labels.to_vec(),
                probs: vec![1.0, 0.0, 0.0],
                top: 0,
                confidence: 1.0,
                tokens: 7,
                abstain: Abstain::Answer,
            })
        }
    }

    if !common::in_isolated_member_home() {
        return;
    }
    std::env::remove_var("AXIOM_LAYA_KILL");
    let home = common::temp();
    let dir = laya_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    let probe = Arc::new(Probe {
        dir: dir.clone(),
        lock_available: Mutex::default(),
    });
    let observer = ShadowObserver::new(home.path().to_owned(), Some(probe.clone()), None);
    let decision = Decision {
        kind: DecisionKind::Routing,
        wish_id: None,
        subject: "unit".into(),
        context: "route".into(),
        claude: "terra".into(),
    };
    let held = lock_store(&dir).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            axiom::base::locks::with_test_tick(std::time::Duration::from_millis(1), || {
                observer.observe(&decision);
            });
        }).join().unwrap();
    });
    assert!(
        summarize(home.path()).unwrap().models.is_empty(),
        "a held store must exclude the observer's usage write"
    );
    drop(held);
    observer.observe(&decision);

    assert_eq!(
        *probe.lock_available.lock().unwrap(), [false, true],
        "inference must precede the observer's store lock"
    );
    let models = summarize(home.path()).unwrap().models;
    assert_eq!(
        models.len(), 1,
        "an uncontended observer must persist its measured usage without re-entering the store"
    );
    assert_eq!((models[0].events, models[0].tokens), (1, 7));
    let (decisions, skipped) = read_records(home.path()).unwrap();
    assert_eq!(
        (decisions.len(), skipped), (1, 0),
        "the usage lock must be released before appending the decision"
    );
}

#[test]
fn engine_calls_do_not_name_council() {
    assert_no_uses(
        "R2-3 #19: engine calls must not depend on council",
        uses().iter().filter(|u| matches_rule(u, RULED[2])),
    );
}

#[test]
fn claude_adapter_belongs_to_the_council_member_module() {
    assert!(
        uses().iter().any(|u| u.from == "council" && u.to == "seams"
            && in_scope(&u.file, "src/council/member/") && u.symbol.contains("ClaudeCall")),
        "R2-3 #19: the council member module must implement the ClaudeCall seam"
    );
}

fn claude_stream_usage(
    home: &Path,
    model: &str,
    messages: &[(&str, serde_json::Value)],
    closing: serde_json::Value,
) -> axiom::seams::CallUsage {
    use serde_json::json;

    axiom::cli::compose::compose();
    let mut events: Vec<_> = messages.iter().map(|(id, usage)| {
        json!({"type": "assistant", "message": {"id": id, "usage": usage}})
    }).collect();
    events.push(json!({"type": "result", "is_error": false, "result": "{\"ok\":true}", "usage": closing}));
    let stream = events.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n");
    let request = axiom::seams::ClaudeRequest {
        command: vec![common::python(), "-I".into(), "-c".into(),
            "import sys; sys.stdin.read(); print(sys.argv[1])".into(), stream],
        model: model.into(),
        prompt: "test".into(),
        cwd: home.into(),
        config_home: home.into(),
        data_home: home.into(),
        schema: json!({"type": "object", "required": ["ok"]}),
        timeout: std::time::Duration::from_secs(15),
    };
    let (answer, usage) = axiom::seams::claude_call().unwrap().call(&request).unwrap();
    assert_eq!(answer, json!({"ok": true}));
    usage
}

#[test]
fn claude_stream_deduplicates_cache_and_settles_reported_output() {
    use serde_json::json;

    if !common::in_isolated_member_home() {
        return;
    }
    let home = common::temp();
    let invoke = |closing_output: u64| {
        let usage = claude_stream_usage(
            home.path(), "claude-experimental-x", &[
                ("a", json!({"input_tokens": 10, "cache_read_input_tokens": 4})),
                ("a", json!({"input_tokens": 10, "cache_creation_input_tokens": 3})),
                ("b", json!({"input_tokens": 2})),
            ],
            json!({"input_tokens": 19, "output_tokens": closing_output}),
        );
        (usage.input_tokens, usage.output_tokens)
    };
    assert_eq!(invoke(7), (Some(19), Some(7)), "deduplicated input includes cache reads and writes");
    assert_eq!(
        invoke(0), (Some(19), Some(0)),
        "a closing result reporting zero output must settle that field even when every assistant omitted it"
    );
}

#[test]
fn claude_stream_preserves_partial_message_usage_until_settled() {
    use axiom::{council::FABLE_MODEL, usage::price};
    use serde_json::{json, Value};

    if !common::in_isolated_member_home() {
        return;
    }
    let home = common::temp();
    let counts = |messages: &[(&str, Value)], closing| {
        let usage = claude_stream_usage(home.path(), FABLE_MODEL, messages, closing);
        (usage.input_tokens, usage.output_tokens, usage.usd)
    };
    let split = [("a", json!({"cache_read_input_tokens": 0})), ("a", json!({"output_tokens": 0}))];
    assert_eq!(
        counts(&split, Value::Null), (Some(0), Some(0), Some(0.0)),
        "separate blocks of one message must retain each explicitly reported zero"
    );
    let partial = [
        ("a", json!({"input_tokens": 10, "output_tokens": 3})),
        ("b", json!({"output_tokens": 1})),
    ];
    assert_eq!(
        counts(&partial, Value::Null), (None, Some(4), None),
        "a missing message input must leave the input total and price unknown"
    );
    let unreported = [("a", json!({"input_tokens": 9, "output_tokens": 2})), ("b", Value::Null)];
    assert_eq!(
        counts(&unreported, Value::Null), (None, None, None),
        "an unreported message must not turn partial sums into a complete call"
    );
    let settled = counts(&partial, json!({"input_tokens": 15}));
    assert_eq!(
        (settled.0, settled.1), (Some(15), Some(4)),
        "closing input must settle missing message input without double counting"
    );
    let expected = price::usd(FABLE_MODEL, &price::CallUsage { input: 15, output: 4, ..Default::default() }).unwrap();
    assert!(settled.2.is_some_and(|usd| (usd - expected).abs() < 1e-12), "price must use the settled input once");
}

#[test]
fn laya_shadow_does_not_name_evolve() {
    assert_no_uses(
        "R2-3 #23: Laya shadow must not depend on evolve",
        uses().iter().filter(|u| matches_rule(u, RULED[3])),
    );
}

#[test]
fn no_new_upward_edges_in_owned_files() {
    let ranks = layer_ranks();
    assert_no_uses(
        "R2-1: no new upward dependency in arch-layers files",
        unexpected_upward_uses(uses(), &ranks).into_iter(),
    );
}

#[test]
fn upward_edge_filter_flags_seeded_violations_across_owned_files() {
    let ranks = layer_ranks();
    let seeded_upward = vec![
        Use { from: "provenance".into(), to: "cli".into(), file: "src/provenance/mod.rs".into(), line: 1, symbol: "cli".into() },
        Use { from: "graph".into(), to: "modes".into(), file: "src/graph/feedback.rs".into(), line: 1, symbol: "modes".into() },
        Use { from: "graph".into(), to: "modes".into(), file: "src/graph/launch.rs".into(), line: 1, symbol: "modes".into() },
        Use { from: "graph".into(), to: "modes".into(), file: "src/graph/measure.rs".into(), line: 1, symbol: "modes".into() },
        Use { from: "graph".into(), to: "modes".into(), file: "src/graph/ingest/orch.rs".into(), line: 1, symbol: "modes".into() },
        Use { from: "graph".into(), to: "modes".into(), file: "src/graph/ingest/research.rs".into(), line: 1, symbol: "modes".into() },
        Use { from: "laya".into(), to: "cli".into(), file: "src/laya/curate/mod.rs".into(), line: 1, symbol: "cli".into() },
        Use { from: "laya".into(), to: "cli".into(), file: "src/laya/router/observer.rs".into(), line: 1, symbol: "cli".into() },
        Use { from: "review".into(), to: "cli".into(), file: "src/review/roles.rs".into(), line: 1, symbol: "cli".into() },
        Use { from: "modes".into(), to: "cli".into(), file: "src/modes/runners.rs".into(), line: 1, symbol: "cli".into() },
        Use { from: "modes".into(), to: "base".into(), file: "src/modes/runners.rs".into(), line: 2, symbol: "base".into() },
        Use { from: "graph".into(), to: "modes".into(), file: "src/graph/unowned.rs".into(), line: 1, symbol: "modes".into() },
    ];
    let flagged = unexpected_upward_uses(&seeded_upward, &ranks);
    let locations: BTreeSet<_> = flagged.iter().map(|u| (u.file.as_str(), u.line)).collect();
    assert_eq!(
        locations,
        BTreeSet::from([
            ("src/provenance/mod.rs", 1),
            ("src/graph/feedback.rs", 1),
            ("src/graph/launch.rs", 1),
            ("src/graph/measure.rs", 1),
            ("src/graph/ingest/orch.rs", 1),
            ("src/graph/ingest/research.rs", 1),
            ("src/laya/curate/mod.rs", 1),
            ("src/laya/router/observer.rs", 1),
            ("src/review/roles.rs", 1),
            ("src/modes/runners.rs", 1),
        ]),
        "the filter must report exactly the seeded upward locations in owned files"
    );
}

#[test]
#[should_panic(expected = "ruled_r2.json has no layer for unruled at src/graph/feedback.rs:17")]
fn upward_edge_filter_identifies_the_unruled_module_and_file() {
    let edge = Use {
        from: "graph".into(),
        to: "unruled".into(),
        file: "src/graph/feedback.rs".into(),
        line: 17,
        symbol: "unruled".into(),
    };
    unexpected_upward_uses(&[edge], &layer_ranks());
}

#[test]
fn claude_and_review_stats_fail_closed_in_a_process_that_never_composes() {
    use axiom::{
        engine::{budgets::Role, calls::{claude_quick, EngineCall}},
        usage::review_stats,
    };
    use serde_json::json;

    let home = common::temp();
    let run = std::thread::current();
    let name = run.name().unwrap();
    if std::env::var("AXIOM_UNCOMPOSED_TEST").as_deref() != Ok(name) {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("AXIOM_UNCOMPOSED_TEST", name)
            .env("AXIOM_HOME", home.path())
            .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
            .env("AXIOM_CLAUDE_CMD", json!(common::fake("fake_member")).to_string())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "isolated uncomposed checks failed: {stdout}{stderr}"
        );
        assert!(
            stderr.lines().any(|line|
                line.contains("Astra review summary") && line.contains("seam_not_installed")
            ),
            "the missing review store must produce an Astra review summary diagnostic on stderr: {stderr}"
        );
        return;
    }

    let store = home.path().to_path_buf();
    let call = EngineCall {
        role: Role::Reviewer,
        case: "uncomposed",
        pack: String::new(),
        cwd: &store,
        schema: json!({"type": "object"}),
        timeout_s: 10,
    };
    let claude = claude_quick(&store, &call, "claude-experimental-x");
    assert_eq!(
        claude.as_ref().err().map(|error| error.kind.as_str()),
        Some("seam_not_installed"),
        "uncomposed Claude call must fail closed, got {claude:?}"
    );
    let stores = std::slice::from_ref(&store);
    let reviews = review_stats::collect(stores);
    assert_eq!(
        reviews.as_ref().err().map(|error| error.kind.as_str()),
        Some("seam_not_installed"),
        "uncomposed review collection must fail closed, got {reviews:?}"
    );
    let first_pass = review_stats::collect_first_pass(stores);
    assert_eq!(
        first_pass.as_ref().err().map(|error| error.kind.as_str()),
        Some("seam_not_installed"),
        "uncomposed first-pass collection must fail closed, got {first_pass:?}"
    );
    assert_eq!(review_stats::command(&store, &["--json".into()]), 1, "uncomposed review command");
    assert_eq!(review_stats::command(&store, &["--bad".into()]), 2);
    assert!(
        review_stats::astra_summary(&store, "project").is_empty(),
        "adapter errors must stay out of the Astra brief"
    );
}

#[test]
fn compose_preserves_a_preinstalled_adapter_and_installs_the_others() {
    use axiom::{base::{Failure, Res}, cli::compose::compose, seams, usage::review_stats};

    if !common::in_isolated_member_home() {
        return;
    }
    struct Preset;
    impl seams::ClaudeCall for Preset {
        fn call(&self, _: &seams::ClaudeRequest) -> Res<(serde_json::Value, seams::CallUsage)> {
            Err(Failure::new("preset", "preinstalled test adapter"))
        }
    }
    seams::install_claude_call(Box::new(Preset)).unwrap();
    let preset = seams::claude_call().unwrap();
    assert!(
        std::panic::catch_unwind(compose).is_ok(),
        "compose must accept a preinstalled Claude adapter and finish installing the other defaults"
    );
    compose();
    assert!(std::ptr::eq(preset, seams::claude_call().unwrap()));
    assert!(seams::repo_ops().is_ok());
    assert!(review_stats::collect(&[]).unwrap().is_empty());
}

#[test]
fn composed_claude_quick_invokes_real_adapter_and_keeps_unknown_usage_null() {
    if !common::in_isolated_member_home() { return; }
    use axiom::{
        base::events,
        engine::{
            budgets::Role,
            calls::{claude_quick, EngineCall},
            kinds, policy,
        },
    };
    use serde_json::{json, Value};

    axiom::cli::compose::compose();
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    let script = store.join("script.json");
    let log = store.join("log.jsonl");
    std::fs::write(
        &script,
        json!([{"match":"AXIOM-ENGINE reviewer compose-check","reply":{"answer":"ok"}}]).to_string(),
    )
    .unwrap();
    let python = std::env::var("AXIOM_TEST_PYTHON")
        .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into());
    let fake_member = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fakes/fake_member.py")
        .to_string_lossy()
        .into_owned();
    let base_cmd = vec![
        python.clone(),
        "-I".into(),
        fake_member,
        format!("--fake-script={}", script.display()),
        format!("--fake-log={}", log.display()),
    ];
    let call = EngineCall {
        role: Role::Reviewer,
        case: "compose-check",
        pack: "evidence".into(),
        cwd: store,
        schema: json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}}),
        timeout_s: 15,
    };
    policy::set(store, "budget.reviewer", "0").unwrap();
    let previous = std::env::var_os("AXIOM_CLAUDE_CMD");
    let invoke = |command: &[String]| {
        std::env::set_var("AXIOM_CLAUDE_CMD", serde_json::to_string(command).unwrap());
        claude_quick(store, &call, "claude-experimental-x")
    };
    let first = invoke(&base_cmd);

    let mut no_usage_cmd = base_cmd;
    no_usage_cmd.push("--fake-scenario=no-usage".into());
    let second = invoke(&no_usage_cmd);

    let answer = json!({"answer":"ok"});
    let invoke_usage = |usage: Value| {
        let reply = json!({
            "type": "result", "is_error": false, "result": answer.to_string(), "usage": usage,
        });
        invoke(&[
            python.clone(), "-I".into(), "-c".into(),
            "import sys; sys.stdin.read(); print(sys.argv[1])".into(), reply.to_string(),
        ])
    };
    let third = invoke_usage(json!({"input_tokens": 7000}));
    let cases = [
        (json!({"output_tokens": 500}), json!([null, 500, true])),
        (json!({"input_tokens": 0, "output_tokens": 500}), json!([0, 500, false])),
        (json!({"input_tokens": 7000, "output_tokens": 0}), json!([7000, 0, false])),
        (json!({"input_tokens": 0, "output_tokens": 0}), json!([0, 0, false])),
        (json!({"input_tokens": 0}), json!([0, null, true])),
        (json!({"output_tokens": 0}), json!([null, 0, true])),
    ];
    let replies: Vec<_> = cases.iter().map(|(usage, _)| invoke_usage(usage.clone())).collect();

    match previous {
        Some(v) => std::env::set_var("AXIOM_CLAUDE_CMD", v),
        None => std::env::remove_var("AXIOM_CLAUDE_CMD"),
    }

    assert_eq!(
        first.as_ref().ok(),
        Some(&json!({"answer":"ok"})),
        "compose() must install a working ClaudeCall adapter for claude_quick, got {first:?}"
    );
    assert_eq!(
        second.as_ref().ok(),
        Some(&json!({"answer":"ok"})),
        "compose() ClaudeCall adapter must succeed when usage is unobserved, got {second:?}"
    );
    assert_eq!(
        third.as_ref().ok(),
        Some(&answer),
        "compose() ClaudeCall adapter must succeed with only input usage, got {third:?}"
    );
    let logged: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(logged.len(), 2, "real adapter must invoke fake_member twice");
    assert_eq!(logged[0]["prompt"], "AXIOM-ENGINE reviewer compose-check\nevidence");
    let spends: Vec<_> = events::read_events(store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == kinds::ROLE_SPEND)
        .collect();
    assert_eq!(spends.len(), 3 + cases.len());
    assert!(spends[0].data["usd"].is_null());
    assert_eq!(spends[0].data["input_tokens"], 7000);
    assert_eq!(spends[0].data["output_tokens"], 500);
    let receipt = &spends[1].data;
    assert_eq!(receipt["usage_unknown"], true, "unobserved Claude usage must mark role_spend as unknown");
    for key in ["usd", "input_tokens", "cached_input_tokens", "uncached_input_tokens", "output_tokens", "unpriced_tokens"] {
        assert_eq!(
            receipt.get(key), Some(&Value::Null),
            "unknown {key} must be explicitly null, never 0"
        );
    }
    assert_eq!(receipt["model"], "claude-experimental-x");
    assert_eq!(receipt["role"], "reviewer");
    assert_eq!(receipt["call"], "compose-check");
    let receipt = &spends[2].data;
    assert_eq!(
        receipt.get("output_tokens"),
        Some(&Value::Null),
        "the composed Claude receipt must keep an omitted output token count null"
    );
    assert_eq!(receipt["usage_unknown"], true);
    assert_eq!(receipt["input_tokens"], 7000);
    for reply in replies {
        assert_eq!(reply.unwrap(), answer);
    }
    let recorded: Vec<_> = spends[3..].iter().map(|event| {
        let data = &event.data;
        json!([
            data.get("input_tokens").expect("receipt input field"),
            data.get("output_tokens").expect("receipt output field"),
            data["usage_unknown"] == true,
        ])
    }).collect();
    assert_eq!(
        recorded, cases.map(|(_, expected)| expected),
        "Claude role_spend must preserve explicitly reported zero and missing tokens independently"
    );
}
