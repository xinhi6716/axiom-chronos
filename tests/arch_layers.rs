use serde::Deserialize;
use std::{collections::HashMap, path::Path, process::Command, sync::OnceLock};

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
    "src/engine/calls.rs",
    "src/graph/feedback.rs",
    "src/graph/launch.rs",
    "src/graph/measure.rs",
    "src/graph/ingest/orch.rs",
    "src/graph/ingest/research.rs",
    "src/laya/curate/",
    "src/laya/router/",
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
        .filter(|u| {
            OWNED.iter().any(|scope| in_scope(&u.file, scope))
                && ranks[u.from.as_str()] < ranks[u.to.as_str()]
                && !RULED.iter().any(|rule| matches_rule(u, *rule))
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
fn engine_calls_do_not_name_council() {
    assert_no_uses(
        "R2-3 #19: engine calls must not depend on council",
        uses().iter().filter(|u| matches_rule(u, RULED[2])),
    );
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
    ];
    let flagged = unexpected_upward_uses(&seeded_upward, &ranks);
    assert_eq!(
        flagged.len(),
        10,
        "seeded upward uses across every non-ruled owned area must be caught while downward base use is allowed"
    );
}

#[test]
fn composed_claude_quick_invokes_real_adapter_and_keeps_unknown_usage_null() {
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
        fake_member.clone(),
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
    std::env::set_var("AXIOM_CLAUDE_CMD", serde_json::to_string(&base_cmd).unwrap());
    let first = claude_quick(store, &call, "claude-experimental-x");

    let mut no_usage_cmd = base_cmd.clone();
    no_usage_cmd.push("--fake-scenario=no-usage".into());
    std::env::set_var("AXIOM_CLAUDE_CMD", serde_json::to_string(&no_usage_cmd).unwrap());
    let second = claude_quick(store, &call, "claude-experimental-x");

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
    assert_eq!(spends.len(), 2);
    assert!(spends[0].data["usd"].is_null());
    assert_eq!(spends[0].data["input_tokens"], 7000);
    assert_eq!(spends[0].data["output_tokens"], 500);
    assert!(spends[1].data["usd"].is_null(), "unknown usd must remain null");
    assert!(spends[1].data["input_tokens"].is_null(), "unknown input_tokens must be null, never 0");
    assert!(spends[1].data["output_tokens"].is_null(), "unknown output_tokens must be null, never 0");
}
