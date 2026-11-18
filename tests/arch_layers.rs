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

fn assert_no_uses(rule: &str, violations: impl Iterator<Item = &'static Use>) {
    let locations: Vec<_> = violations
        .map(|u| format!("{}:{}: {} -> {} ({})", u.file, u.line, u.from, u.to, u.symbol))
        .collect();
    assert!(locations.is_empty(), "{rule}\n{}", locations.join("\n"));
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
    let rules: Rules = serde_json::from_str(include_str!("../tools/arch/ruled_r2.json"))
        .expect("decode the ruled R2 layers");
    let ranks: HashMap<_, _> = rules
        .layers
        .iter()
        .flat_map(|layer| layer.modules.iter().map(|m| (m.as_str(), layer.layer)))
        .collect();
    assert_no_uses(
        "R2-1: no new upward dependency in arch-layers files",
        uses().iter().filter(|u| {
            OWNED.iter().any(|scope| in_scope(&u.file, scope))
                && ranks[u.from.as_str()] < ranks[u.to.as_str()]
                && !RULED.iter().any(|rule| matches_rule(u, *rule))
        }),
    );
}
