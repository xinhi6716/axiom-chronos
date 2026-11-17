use axiom::laya::{infer, ort, router};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::TempDir;

fn receipt(store: &Path, name: &str, data: &str) {
    let dir = store.join("receipts");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(name), data).unwrap();
}

fn attempts(store: &Path, rows: &[Value]) {
    let mut bytes = rows
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    bytes.push('\n');
    receipt(store, "attempts.jsonl", &bytes);
}

fn pair(unit: &str, wish: &str, chain: &str, high: &str, cause: Option<&str>) -> Vec<Value> {
    let open = |id: &str, tier: &str, at: u64| {
        json!({
            "v":1,"kind":"open","unit":unit,"attempt_id":format!("{unit}-{id}"),"module":null,
            "stage":"codex","role":tier,"model":format!("gpt-{tier}"),"effort":"high",
            "reason":"private prompt with secret XYZ","claimed_ms":at,"ended_ms":null,"end":null,
            "usage":null,"tier":tier,"wish_id":wish,"fix_chain":chain,
        })
    };
    let settle = |id: &str,
                  began: u64,
                  ended: u64,
                  end: &str,
                  outcome: &str,
                  cause: Option<&str>| {
        json!({
            "v":1,"kind":"settle","unit":unit,"attempt_id":format!("{unit}-{id}"),"module":null,
            "stage":"codex","role":"worker","model":"gpt","effort":"high","reason":"private prompt",
            "claimed_ms":began,"ended_ms":ended,"end":end,"usage":null,"outcome":outcome,"cause":cause,
        })
    };
    let mut low = open("lo", "terra", 1);
    low["features"] = json!({"brief_tokens":47,"risk":"standard","area":"parser","scope_size":2,
        "path":"E:/private", "owner":"Avery"});
    low["prediction"] = json!({"model_version":"distill-v1", "logits":[0.0, 2.0, 0.0]});
    vec![
        low,
        settle("lo", 1, 2, "failed", "failed", cause),
        open("hi", high, 3),
        settle("hi", 3, 4, "completed", "verified", None),
    ]
}

fn run(home: &Path, out: &Path, stores: &[&Path], apply: bool) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_axiom"));
    cmd.env("AXIOM_HOME", home)
        .env("AXIOM_DATA_HOME", home)
        .env("CLAUDE_PLUGIN_DATA", home)
        .env("AXIOM_CLAUDE_CMD", "unused-claude-fake")
        .env("AXIOM_AGY_CMD", "unused-agy-fake")
        .env("AXIOM_CODEX_CMD", "unused-codex-fake")
        .args(["laya", "distill"]);
    for store in stores {
        cmd.arg("--receipts").arg(store);
    }
    cmd.arg("--out").arg(out);
    if apply {
        cmd.arg("--apply");
    }
    cmd.output().unwrap()
}

fn artifact(out: &Path, name: &str) -> String {
    fs::read_to_string(out.join(name)).unwrap_or_default()
}

fn report(out: &Path) -> Value {
    serde_json::from_str(&artifact(out, "calibration.json")).unwrap_or(Value::Null)
}

fn dirs() -> (TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    let out = temp.path().join("out");
    (temp, home, store, out)
}

#[test]
fn known_pairs_exclude_unverified_and_export_only_safe_features() {
    let (temp, home, store, out) = dirs();
    let old = temp.path().join("old");
    let mut rows = pair("new", "alpha", "new-chain", "sol", None);
    let orphan = pair("orphan", "alpha", "orphan-chain", "sol", None);
    rows.extend_from_slice(&orphan[..3]);
    let mut unsafe_area = pair("unsafe-area", "beta", "other-chain", "sol", None);
    unsafe_area[0]["features"]["area"] = json!("E:/private/Avery");
    unsafe_area[0]["features"]["risk"] = json!("secret XYZ");
    rows.extend(unsafe_area);
    attempts(&store, &rows);
    receipt(
        &old,
        "runs.jsonl",
        include_str!("fixtures/laya_distill/runs.jsonl"),
    );
    receipt(
        &old,
        "routing.jsonl",
        include_str!("fixtures/laya_distill/routing.jsonl"),
    );
    let result = run(&home, &out, &[&store, &old], false);
    let dataset = artifact(&out, "dataset.jsonl");
    let rows: Vec<Value> = dataset
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 3, "known pair and verification evidence count");
    assert!(result.status.success());
    assert!(rows.contains(
        &json!({"features":{"brief_tokens":47,"risk":"standard","area":"parser","scope_size":2},
        "low_tier":"terra","high_tier":"sol","outcome":"verified"})
    ));
    assert!(rows
        .iter()
        .any(|r| r["high_tier"] == "astra" && r["features"]["brief_tokens"].is_null()));
    for private in [
        "Avery",
        "E:/private",
        "private prompt",
        "secret XYZ",
        "new-chain",
        "old-low",
    ] {
        assert!(!dataset.contains(private), "dataset leaked {private}");
    }
    let again = temp.path().join("again");
    assert!(run(&home, &again, &[&old, &store, &store], false)
        .status
        .success());
    assert_eq!(dataset, artifact(&again, "dataset.jsonl"));
    assert_eq!(
        artifact(&out, "calibration.json"),
        artifact(&again, "calibration.json")
    );
}

#[test]
fn engine_and_environment_failures_are_not_capability_labels() {
    let (_temp, home, store, out) = dirs();
    let causes: Vec<String> =
        serde_json::from_str(include_str!("fixtures/laya_distill/causes.json")).unwrap();
    let mut rows = pair("control", "alpha", "control-chain", "sol", None);
    for (i, cause) in causes.iter().enumerate() {
        rows.extend(pair(
            &format!("excluded-{i}"),
            "alpha",
            "chain",
            "sol",
            Some(cause),
        ));
    }
    let mut raw_failure = pair("raw-failed", "beta", "raw", "astra", None);
    raw_failure[1].as_object_mut().unwrap().remove("outcome");
    rows.extend(raw_failure);
    attempts(&store, &rows);
    let result = run(&home, &out, &[&store], false);
    assert_eq!(
        report(&out)["pairs_total"],
        1,
        "only the capability control becomes a pair"
    );
    assert!(result.status.success());
    assert_eq!(artifact(&out, "dataset.jsonl").lines().count(), 1);
}

#[test]
fn wish_and_fix_chain_links_close_transitively_before_fit() {
    let (temp, home, store, out) = dirs();
    let fixture: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/laya_distill/leak.json")).unwrap();
    let alternate_store = temp.path().join("other-store");
    let mut rows = Vec::new();
    for row in &fixture {
        let s = |k: &str| row[k].as_str().unwrap();
        let receipt_rows = pair(s("unit"), s("wish"), s("chain"), "sol", None);
        if s("unit") == "same-chain" {
            attempts(&alternate_store, &receipt_rows);
        } else {
            rows.extend(receipt_rows);
        }
    }
    attempts(&store, &rows);
    let result = run(&home, &out, &[&store, &alternate_store], false);
    let cal = report(&out);
    assert_eq!(
        cal["heldout_pairs"], 3,
        "wish and chain links keep three paired units in the same held-out component"
    );
    assert_eq!(cal["calibration_pairs"], 1);
    assert_eq!(cal["seed"], 42);
    assert!(cal["assignment_sha256"]
        .as_str()
        .is_some_and(|v| v.len() == 64));
    assert!(result.status.success());
    rows.reverse();
    attempts(&store, &rows);
    let reordered = temp.path().join("reordered");
    assert!(run(&home, &reordered, &[&alternate_store, &store], false)
        .status
        .success());
    assert_eq!(cal, report(&reordered));
}

fn setup_model(home: &Path) -> router::RouterConfig {
    let model = home.join("test-model");
    fs::create_dir_all(&model).unwrap();
    fs::write(model.join("model.onnx"), b"placeholder model artifact").unwrap();
    ort::write_manifest(&model, "distill-v1", "fused", "fixture", "fixture").unwrap();
    let config = router::RouterConfig {
        mode: router::Mode::Shadow,
        model_dir: Some(model),
        ..Default::default()
    };
    router::save_config(home, &config).unwrap();
    config
}

fn ece_fixture(store: &Path, test_label: &str) {
    let mut rows = pair("fit", "beta", "fit-chain", "sol", None);
    rows.extend(pair("holdout", "alpha", "test-chain", test_label, None));
    attempts(store, &rows);
}

#[test]
fn apply_refuses_when_ece_worsens() {
    let (_temp, home, store, out) = dirs();
    let config = setup_model(&home);
    ece_fixture(&store, "astra");
    let result = run(&home, &out, &[&store], true);
    let cal = report(&out);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("laya_distill_refused"),
        "worse test ECE produces a named refusal: {stderr}"
    );
    assert!(!result.status.success());
    assert!(cal["ece_after"].as_f64().unwrap() > cal["ece_before"].as_f64().unwrap());
    assert!(stderr.contains("ECE before="));
    assert_eq!(router::load_config(&home).unwrap(), config);
}

#[test]
fn apply_uses_test_ece_only_and_keeps_routing_mode() {
    let (temp, home, store, out) = dirs();
    let config = setup_model(&home);
    ece_fixture(&store, "sol");
    let accepted = run(&home, &out, &[&store], true);
    assert!(
        accepted.status.success(),
        "improved test ECE applies calibration: {}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    let cal = report(&out);
    let expected = 2.0 / (2.0 + 2.0_f64.exp());
    assert!((cal["ece_before"].as_f64().unwrap() - expected).abs() < 1e-12);
    assert!(cal["ece_after"].as_f64().unwrap() < expected);
    let settings = router::load_config(&home).unwrap();
    assert_eq!(settings.mode, config.mode);
    assert_eq!(settings.model_dir, config.model_dir);
    let loaded = infer::load_calibration(settings.calibration.as_deref().unwrap()).unwrap();
    assert_eq!(
        loaded.types["routing"].temperature,
        cal["temperature"].as_f64().unwrap()
    );
    let changed = temp.path().join("changed");
    ece_fixture(&store, "astra");
    assert!(!run(&home, &changed, &[&store], true).status.success());
    let changed = report(&changed);
    assert_eq!(changed["assignment_sha256"], cal["assignment_sha256"]);
    assert_eq!(changed["temperature"], cal["temperature"]);
    assert!(changed["ece_after"].as_f64().unwrap() > changed["ece_before"].as_f64().unwrap());
    assert_eq!(router::load_config(&home).unwrap(), settings);
}

#[test]
fn weight_training_not_run_names_pair_counts() {
    let (_temp, home, store, out) = dirs();
    ece_fixture(&store, "sol");
    let result = run(&home, &out, &[&store], false);
    let cal = report(&out);
    assert_eq!(
        cal["weight_training"]["status"], "NOT_RUN",
        "weight training has an explicit NOT_RUN status"
    );
    assert_eq!(cal["pairs_total"], 2);
    assert_eq!(cal["heldout_pairs"], 1);
    let reason = cal["weight_training"]["reason"].as_str().unwrap();
    for part in [
        "pairs_total=2",
        "heldout_pairs=1",
        "100",
        "owner",
        "10 bins",
    ] {
        assert!(reason.contains(part), "weight training reason lacks {part}");
    }
    assert!(result.status.success());
    assert!(!home.exists(), "preview must not write Laya settings");
}
