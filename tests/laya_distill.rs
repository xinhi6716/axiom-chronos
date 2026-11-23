use axiom::laya::{curate, infer, ort, router, shadow};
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

const NO_CAUSE: &str = "~none";

fn pair(unit: &str, wish: &str, chain: &str, high: &str, cause: Option<&str>) -> Vec<Value> {
    let cause = match cause {
        Some(NO_CAUSE) => None,
        other => Some(other.unwrap_or("capability")),
    };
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

fn laya_command(home: &Path) -> Command {
    let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    if std::env::var("AXIOM_TEST_FORBID_DEFAULT_HOME").as_deref() != Ok("1") {
        cmd.env("AXIOM_DATA_HOME", home);
    }
    cmd.env("AXIOM_HOME", home)
        .env("CLAUDE_PLUGIN_DATA", home)
        .env("AXIOM_CLAUDE_CMD", "unused-claude-fake")
        .env("AXIOM_AGY_CMD", "unused-agy-fake")
        .env("AXIOM_CODEX_CMD", "unused-codex-fake")
        .arg("laya");
    cmd
}

fn distill_command(home: &Path, out: &Path, stores: &[&Path], apply: bool) -> Command {
    let mut cmd = laya_command(home);
    cmd.arg("distill");
    for store in stores {
        cmd.arg("--receipts").arg(store);
    }
    cmd.arg("--out").arg(out);
    if apply {
        cmd.arg("--apply");
    }
    cmd
}

fn run(home: &Path, out: &Path, stores: &[&Path], apply: bool) -> Output {
    distill_command(home, out, stores, apply).output().unwrap()
}

fn artifact(out: &Path, name: &str) -> String {
    fs::read_to_string(out.join(name)).unwrap_or_default()
}

fn report(out: &Path) -> Value {
    serde_json::from_str(&artifact(out, "calibration.json")).unwrap_or(Value::Null)
}

fn dataset_path(out: &Path) -> PathBuf {
    out.join(report(out)["dataset_path"].as_str().unwrap())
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
    let old_runs = old.join("receipts/runs.jsonl");
    axiom::storage::archive::compress(&old_runs).unwrap();
    assert!(!old_runs.exists() && axiom::storage::archive::archived_path(&old_runs).is_file());
    let result = run(&home, &out, &[&store, &old], false);
    let dataset = fs::read_to_string(dataset_path(&out)).unwrap();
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
    assert_eq!(dataset, fs::read_to_string(dataset_path(&again)).unwrap());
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
    assert_eq!(fs::read_to_string(dataset_path(&out)).unwrap().lines().count(), 1);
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

const CAL_WISHES: [&str; 3] = ["w2", "w4", "w7"];
const HELD_WISHES: [&str; 2] = ["w0", "w1"];

fn interior(store: &Path, held: [&str; 2], edit: impl Fn(&mut [Vec<Value>])) {
    let mut units: Vec<Vec<Value>> = CAL_WISHES
        .iter()
        .zip(["sol", "sol", "astra"])
        .chain(HELD_WISHES.iter().zip(held))
        .map(|(wish, high)| {
            pair(
                &format!("unit-{wish}"),
                wish,
                &format!("chain-{wish}"),
                high,
                None,
            )
        })
        .collect();
    edit(&mut units);
    attempts(store, &units.concat());
}

fn improving(store: &Path) {
    interior(store, ["sol", "astra"], |_| ());
}

fn worsening(store: &Path) {
    interior(store, ["sol", "sol"], |_| ());
}

fn write_calibration(home: &Path, version: &str, temperature: f64, abstain: f64) -> PathBuf {
    let row = |t: f64, a: f64, labels: &[&str]| json!({"labels":labels,"temperature":t,"abstain_below":a,"fitted_on":"dev"});
    let path = home.join("installed.json");
    let cal = json!({"format":1,"model_version":version,"types":{
        "routing": row(temperature, abstain, &["terra","sol","astra"]),
        "triage": row(1.7, 0.25, &["blocker","major","minor"]),
    }});
    fs::write(&path, cal.to_string()).unwrap();
    let mut config = router::load_config(home).unwrap();
    config.calibration = Some(path.clone());
    router::save_config(home, &config).unwrap();
    path
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn apply_refuses_when_ece_worsens() {
    let (_temp, home, store, out) = dirs();
    let config = setup_model(&home);
    worsening(&store);
    let result = run(&home, &out, &[&store], true);
    let cal = report(&out);
    let stderr = stderr(&result);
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
    improving(&store);
    let accepted = run(&home, &out, &[&store], true);
    assert!(
        accepted.status.success(),
        "improved test ECE applies calibration: {}",
        stderr(&accepted)
    );
    let cal = report(&out);
    let expected = 2.0_f64.exp() / (2.0_f64.exp() + 2.0) - 0.5;
    assert!((cal["ece_before"].as_f64().unwrap() - expected).abs() < 1e-12);
    assert!(cal["ece_after"].as_f64().unwrap() < expected);
    assert_eq!(cal["temperature_at_grid_edge"], false);
    assert_eq!(cal["calibration_pairs"], 3);
    assert_eq!(cal["heldout_pairs"], 2);
    let settings = router::load_config(&home).unwrap();
    assert_eq!(settings.mode, config.mode);
    assert_eq!(settings.model_dir, config.model_dir);
    let loaded = infer::load_calibration(settings.calibration.as_deref().unwrap()).unwrap();
    assert_eq!(
        loaded.types["routing"].temperature,
        cal["temperature"].as_f64().unwrap()
    );
    let changed = temp.path().join("changed");
    worsening(&store);
    assert!(!run(&home, &changed, &[&store], true).status.success());
    let changed = report(&changed);
    assert_eq!(changed["assignment_sha256"], cal["assignment_sha256"]);
    assert_eq!(changed["temperature"], cal["temperature"]);
    assert!(changed["ece_after"].as_f64().unwrap() > changed["ece_before"].as_f64().unwrap());
    assert_eq!(router::load_config(&home).unwrap(), settings);
}

#[test]
fn apply_refuses_a_temperature_on_the_fit_grid_edge() {
    let (_temp, home, store, out) = dirs();
    let config = setup_model(&home);
    ece_fixture(&store, "sol");
    let result = run(&home, &out, &[&store], true);
    assert_eq!(
        report(&out)["temperature_at_grid_edge"],
        true,
        "a single-pair fit sits on the grid edge and says so"
    );
    let stderr = stderr(&result);
    assert!(
        stderr.contains("laya_distill_refused") && stderr.contains("grid edge"),
        "edge temperature is refused by name: {stderr}"
    );
    assert_eq!(router::load_config(&home).unwrap(), config);
}

#[test]
fn apply_must_beat_the_installed_temperature() {
    let (_temp, home, store, out) = dirs();
    setup_model(&home);
    write_calibration(&home, "distill-v1", 2.8, 0.4);
    improving(&store);
    let before = router::load_config(&home).unwrap();
    let result = run(&home, &out, &[&store], true);
    let stderr = stderr(&result);
    assert!(
        stderr.contains("did not improve over installed ECE"),
        "a candidate no better than the installed temperature is refused: {stderr}"
    );
    let cal = report(&out);
    assert!(cal["ece_after"].as_f64().unwrap() < cal["ece_before"].as_f64().unwrap());
    assert_eq!(router::load_config(&home).unwrap(), before);
}

#[test]
fn apply_keeps_installed_abstain_and_other_decision_rows() {
    let (_temp, home, store, out) = dirs();
    setup_model(&home);
    write_calibration(&home, "distill-v1", 1.0, 0.4);
    improving(&store);
    let result = run(&home, &out, &[&store], true);
    assert!(result.status.success(), "{}", stderr(&result));
    let settings = router::load_config(&home).unwrap();
    let loaded = infer::load_calibration(settings.calibration.as_deref().unwrap()).unwrap();
    assert_eq!(
        loaded.types["routing"].temperature,
        report(&out)["temperature"].as_f64().unwrap()
    );
    assert_eq!(
        loaded.types["routing"].abstain_below, 0.4,
        "the installed abstain threshold survives the new temperature"
    );
    assert_eq!(loaded.types["triage"].temperature, 1.7);
    assert_eq!(loaded.types["triage"].abstain_below, 0.25);
}

#[test]
fn apply_refuses_model_version_mismatches() {
    let (_temp, home, store, out) = dirs();
    setup_model(&home);
    let config = router::load_config(&home).unwrap();
    interior(&store, ["sol", "astra"], |units| {
        for unit in units {
            unit[0]["prediction"]["model_version"] = json!("distill-v0");
        }
    });
    let text = stderr(&run(&home, &out, &[&store], true));
    assert!(
        text.contains("differs from the local model"),
        "predictions from another model version are refused: {text}"
    );
    assert_eq!(router::load_config(&home).unwrap(), config);

    improving(&store);
    write_calibration(&home, "distill-v0", 1.0, 0.4);
    let before = router::load_config(&home).unwrap();
    let text = stderr(&run(&home, &out, &[&store], true));
    assert!(
        text.contains("current calibration belongs to a different model version"),
        "an installed calibration of another model version is refused: {text}"
    );
    assert_eq!(router::load_config(&home).unwrap(), before);
}

#[test]
fn mixed_model_versions_cannot_authorize_apply() {
    for side in ["calibration", "test"] {
        let (_temp, home, store, out) = dirs();
        setup_model(&home);
        let config = router::load_config(&home).unwrap();
        let victim = if side == "calibration" { 0 } else { 3 };
        interior(&store, ["sol", "astra"], |units| {
            units[victim][0]["prediction"]["model_version"] = json!("distill-v2");
        });
        let text = stderr(&run(&home, &out, &[&store], true));
        assert!(
            text.contains("one model version"),
            "mixed versions on the {side} side block apply: {text}"
        );
        assert_eq!(router::load_config(&home).unwrap(), config);
    }
}

#[test]
fn output_may_not_overwrite_a_router_calibration() {
    let (_temp, home, store, _out) = dirs();
    let config = setup_model(&home);
    improving(&store);
    let model = config.model_dir.clone().unwrap();
    let result = run(&home, &model, &[&store], false);
    assert!(
        stderr(&result).contains("must not overwrite a router calibration"),
        "report into the model directory is refused: {}",
        stderr(&result)
    );
    assert!(!model.join("calibration.json").exists());
    let elsewhere = home.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let configured = elsewhere.join("calibration.json");
    let installed = write_calibration(&home, "distill-v1", 1.0, 0.4);
    fs::copy(&installed, &configured).unwrap();
    let mut config = router::load_config(&home).unwrap();
    config.calibration = Some(configured.clone());
    router::save_config(&home, &config).unwrap();
    let before = fs::read(&configured).unwrap();
    let result = run(&home, &elsewhere, &[&store], false);
    assert!(
        stderr(&result).contains("must not overwrite a router calibration"),
        "report onto the configured calibration is refused: {}",
        stderr(&result)
    );
    assert_eq!(fs::read(&configured).unwrap(), before);
}

#[test]
fn failed_settle_without_a_cause_is_not_a_capability_label() {
    let (_temp, home, store, out) = dirs();
    let mut rows = pair("control", "w2", "control-chain", "sol", None);
    rows.extend(pair(
        "uncaused",
        "w4",
        "uncaused-chain",
        "sol",
        Some(NO_CAUSE),
    ));
    assert_eq!(rows[5]["outcome"], "failed");
    assert!(rows[5]["cause"].is_null());
    attempts(&store, &rows);
    let result = run(&home, &out, &[&store], false);
    assert!(result.status.success());
    assert_eq!(
        report(&out)["pairs_total"],
        1,
        "a failed settle with no classified cause is excluded"
    );
}

#[test]
fn chain_only_bridge_and_wish_links_each_decide_the_split() {
    let (_temp, home, store, out) = dirs();
    let mut rows = pair("u0", "w1", "c0", "sol", None);
    rows.extend(pair("u1", "w1", "bridge", "sol", None));
    rows.extend(pair("u2", "w2", "bridge", "sol", None));
    rows.extend(pair("u4", "w4", "c4", "sol", None));
    attempts(&store, &rows);
    assert!(run(&home, &out, &[&store], false).status.success());
    let cal = report(&out);
    assert_eq!(
        cal["heldout_pairs"], 3,
        "the wish link and the chain-only bridge both carry the held-out side"
    );
    assert_eq!(cal["calibration_pairs"], 1);
}

#[test]
fn legacy_fix_records_link_units_of_different_wishes() {
    let (_temp, home, store, out) = dirs();
    let runs = [
        ("x", "x-lo", 1, 3, "rejected"),
        ("x", "x-hi", 4, 5, "verified"),
        ("y", "y-lo", 1, 3, "rejected"),
        ("y", "y-hi", 4, 5, "verified"),
    ]
    .map(|(u, a, s, e, st)| json!({"unit":u,"attempt":a,"started_ms":s,"ended_ms":e,"status":st}));
    let routes = [
        ("x", "x-lo", "terra", "w1"),
        ("x", "x-hi", "astra", "w1"),
        ("y", "y-lo", "terra", "w2"),
        ("y", "y-hi", "astra", "w2"),
    ]
    .map(|(u, a, t, w)| json!({"unit":u,"attempt":a,"tier":t,"wish_id":w}));
    let lines = |v: &[Value]| {
        v.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    };
    receipt(&store, "runs.jsonl", &lines(&runs));
    receipt(&store, "routing.jsonl", &lines(&routes));
    let routing = store.join("routing");
    fs::create_dir_all(&routing).unwrap();
    let fix = json!({"unit":"x","parent":"y","parent_tier":"terra","parent_effort":"high",
        "tier":"astra","effort":"high","rule":"fix_escalation","reason":"private prompt"});
    fs::write(routing.join("x.fix.json"), fix.to_string()).unwrap();
    assert!(run(&home, &out, &[&store], false).status.success());
    let cal = report(&out);
    assert_eq!(
        cal["heldout_pairs"], 2,
        "a legacy fix parent link joins wishes w1 and w2 into one held-out component"
    );
    assert_eq!(cal["calibration_pairs"], 0);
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

fn acceptance_path(home: &Path, config: &router::RouterConfig) -> (String, PathBuf) {
    let hash = ort::sha256_file(&config.model_dir.as_ref().unwrap().join("axiom-laya.json")).unwrap();
    let path = home.join("laya/eval").join(format!("{hash}-acceptance.json"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    (hash, path)
}

fn acceptance_report(hash: &str) -> shadow::EvalReport {
    let kind = router::DecisionKind::Routing;
    shadow::EvalReport {
        model_hash: hash.into(),
        split: "acceptance".into(),
        thresholds_sha256: shadow::load_thresholds(None).unwrap().1,
        metrics: [(kind, shadow::TypeMetrics {
            kind,
            samples: 200,
            agreement: Some(1.0),
            verified_samples: 200,
            verified_accuracy: Some(1.0),
            ece: Some(0.02),
            abstain_rate: Some(0.0),
        })].into(),
        ts_ms: 1,
    }
}

fn save_comparison(path: &Path, hash: &str, matched: u64) {
    let mut report = serde_json::to_value(acceptance_report(hash)).unwrap();
    report["routing_comparison"] = json!({
        "samples": 3, "laya_matches": matched, "current_matches": 2
    });
    fs::write(path, report.to_string()).unwrap();
}

#[test]
fn active_mode_refused_without_evidence() {
    let (_temp, home, store, _) = dirs();
    let config_path = home.join("laya/router.json");
    let active_value = |config: &router::RouterConfig| {
        let mut active = serde_json::to_value(config).unwrap();
        active["mode"] = json!("active");
        active.to_string()
    };
    let check = |config: &router::RouterConfig, missing_calibration, missing_comparison| {
        let active = active_value(config);
        fs::write(&config_path, &active).unwrap();
        let result = laya_command(&home).arg("status").output().unwrap();
        let msg = stderr(&result);
        assert!(!result.status.success() && msg.contains("laya_pd3_refused"),
            "active config must fail with the PD3 refusal: {msg}");
        assert_eq!(msg.contains("calibration.json"), missing_calibration,
            "active refusal names the missing calibration exactly when needed: {msg}");
        assert_eq!(msg.contains("held-out routing comparison"), missing_comparison,
            "active refusal names the missing comparison exactly when needed: {msg}");
        assert_eq!(fs::read_to_string(&config_path).unwrap(), active);
        router::save_config(&home, config).unwrap();
    };
    check(&setup_model(&home), true, true);
    let (config, report_path, good) = installed_candidate(&home, &store);
    let comparison = candidate_acceptance_path(&home, &config, &good);
    seed_candidate_comparison(&home, &config, &good, 2);
    for (field, value) in [
        ("ece_after", good["ece_before"].clone()),
        ("ece_before", json!(1.1)),
        ("heldout_scored", json!(0)),
        ("model_version_sha256", json!("stale")),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        fs::write(&report_path, bad.to_string()).unwrap();
        check(&config, true, false);
    }
    fs::write(&report_path, good.to_string()).unwrap();
    seed_candidate_comparison(&home, &config, &good, 1);
    check(&config, false, true);
    save_comparison(&comparison, "stale", 3);
    check(&config, false, true);
    seed_candidate_comparison(&home, &config, &good, 4);
    check(&config, false, true);
    seed_candidate_comparison(&home, &config, &good, 2);
    let active = active_value(&config);
    fs::write(&config_path, &active).unwrap();
    let result = laya_command(&home).arg("status").output().unwrap();
    assert!(result.status.success(), "equal held-out routing quality authorizes the user setting: {}", stderr(&result));
    assert!(String::from_utf8_lossy(&result.stdout).starts_with("mode: shadow\n"),
        "authorized setting still reports effective shadow mode");
    let config = router::load_config(&home).unwrap();
    fs::write(&report_path, "{").unwrap();
    let error = router::save_config(&home, &config).unwrap_err();
    assert_eq!(error.kind, "laya_pd3_refused", "saving active mode rechecks current evidence");
    assert_eq!(fs::read_to_string(&config_path).unwrap(), active);
    let recovery = laya_command(&home).args(["shadow", "off"]).output().unwrap();
    assert!(recovery.status.success(), "a stale active setting can always be switched off: {}", stderr(&recovery));
    assert_eq!(router::load_config(&home).unwrap().mode, router::Mode::Off);
}

#[test]
fn promote_requires_pd3_at_both_entry_points_and_reports_shadow_status() {
    let (temp, home, store, _) = dirs();
    let config = setup_model(&home);
    let (hash, path) = acceptance_path(&home, &config);
    let acceptance = acceptance_report(&hash);
    fs::write(&path, serde_json::to_vec(&acceptance).unwrap()).unwrap();
    let repo = temp.path().join("unused-repo");
    let promote = || laya_command(&home)
        .args(["promote", "routing", "--confirm", "routing", "--repo"])
        .arg(&repo)
        .output().unwrap();
    let result = promote();
    let msg = stderr(&result);
    assert!(!result.status.success() && msg.contains("laya_pd3_refused")
        && msg.contains("calibration.json") && msg.contains("held-out routing comparison"),
        "CLI promote must name both missing PD3 artifacts before Git: {msg}");
    let kind = router::DecisionKind::Routing;
    let confirmation = shadow::Confirmation { kind, model_hash: hash.clone() };
    let error = shadow::promote(&home, &repo, &[kind], &acceptance,
        &shadow::load_thresholds(None).unwrap().0, Some(&confirmation), "2026-11-21")
        .unwrap_err();
    assert_eq!(error.kind, "laya_pd3_refused", "library promotion cannot bypass PD3");
    assert!(!home.join("laya/promotion.json").exists());

    let (config, _, evidence) = installed_candidate(&home, &store);
    seed_candidate_comparison(&home, &config, &evidence, 2);
    let result = promote();
    assert!(!result.status.success() && stderr(&result).contains("not_git_repo"),
        "both valid artifacts allow promotion to reach ordinary repo validation: {}", stderr(&result));
    assert!(!home.join("laya/promotion.json").exists());

    fs::write(home.join("laya/promotion.json"), json!({"types": {"routing": {
        "decider": "laya", "model_hash": hash, "agreement_at_promotion": 1.0,
        "history": [], "since_ms": 1
    }}}).to_string()).unwrap();
    let result = laya_command(&home).arg("status").output().unwrap();
    let status = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success() && status.contains("promotion routing: shadow candidate"),
        "status must describe the recorded promotion without advertising an active decider: {status}");
}

#[test]
fn acceptance_eval_records_a_paired_comparison_against_verified_outcomes() {
    let (_temp, home, _, _) = dirs();
    let config = setup_model(&home);
    let (_, path) = acceptance_path(&home, &config);
    for (index, (wish, baseline, version, abstain)) in [
        ("wish-6", "terra", "distill-v1", infer::Abstain::Answer),
        ("wish-13", "sol", "distill-v1", infer::Abstain::Abstain),
        ("wish-14", "terra", "stale", infer::Abstain::Answer),
        ("wish-16", "terra", "distill-v1", infer::Abstain::Answer),
    ].into_iter().enumerate() {
        let id = format!("routing-{wish}");
        let record = router::DecisionRecord {
            schema: 1, id: id.clone(), ts_ms: index as i64,
            kind: router::DecisionKind::Routing, wish_id: Some(wish.into()),
            subject: id.clone(), context: format!("distinct route {wish}"),
            claude: baseline.into(), policy_version: "test".into(),
            mode: "shadow".into(), executed: "claude".into(), laya_error: None,
            laya: Some(router::LayaSide {
                model_version: version.into(),
                prediction: infer::Prediction {
                    labels: vec!["terra".into(), "sol".into(), "astra".into()],
                    probs: vec![0.1, 0.8, 0.1], top: 1, confidence: 0.8, tokens: 1, abstain,
                },
            }),
        };
        router::append_record(&home, &record).unwrap();
        curate::record_outcome(&home, &curate::Outcome {
            record_id: id, label: "sol".into(), verified_by: "adjudicated".into(),
            ts_ms: index as i64,
        }).unwrap();
    }
    let result = laya_command(&home).args(["eval", "--split", "acceptance"]).output().unwrap();
    assert!(result.status.success(), "acceptance evaluation must run: {}", stderr(&result));
    let bytes = fs::read(&path).unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["routing_comparison"], json!({"samples": 3, "laya_matches": 1, "current_matches": 1}),
        "comparison scores both routers on the same realized outcomes, counting a stale prediction and an abstention as unmatched");
    let retry = laya_command(&home).args(["eval", "--split", "acceptance"]).output().unwrap();
    assert!(!retry.status.success() && stderr(&retry).contains("acceptance_already_scored"));
    assert_eq!(fs::read(path).unwrap(), bytes, "retry leaves frozen acceptance evidence intact");
}

#[test]
fn acceptance_report_case_alias_cannot_replace_frozen_evidence() {
    let (_temp, home, _, _) = dirs();
    let config = setup_model(&home);
    let (hash, path) = acceptance_path(&home, &config);
    let report = acceptance_report(&hash);
    shadow::save_report(&home, &report).unwrap();
    let frozen = fs::read(&path).unwrap();
    let alias = shadow::EvalReport {
        split: "Acceptance".into(),
        ts_ms: 2,
        ..report
    };
    let attempt = shadow::save_report(&home, &alias);
    assert!(
        attempt.is_err() && fs::read(&path).unwrap() == frozen,
        "a differently cased split must be rejected without replacing frozen evidence: {attempt:?}"
    );
}

#[test]
fn calibration_evidence_does_not_echo_receipt_model_version() {
    let (_temp, home, store, out) = dirs();
    let private = "E:/private/Avery/model/secret XYZ";
    interior(&store, ["sol", "astra"], |units| {
        for unit in units {
            unit[0]["prediction"]["model_version"] = json!(private);
        }
    });
    let result = run(&home, &out, &[&store], false);
    assert!(result.status.success(), "same-version receipts can be evaluated: {}", stderr(&result));
    assert!(
        report(&out)["ece_after"].is_number() && !artifact(&out, "calibration.json").contains(private),
        "calibration evidence must score the fixtures without echoing a receipt's private model-version string"
    );
}

fn eval_acceptance(home: &Path) -> Output {
    laya_command(home).args(["eval", "--split", "acceptance"]).output().unwrap()
}

fn installed_candidate(home: &Path, store: &Path) -> (router::RouterConfig, PathBuf, Value) {
    let config = setup_model(home);
    let (model_hash, _) = acceptance_path(home, &config);
    interior(store, ["sol", "astra"], |units| {
        for unit in units {
            unit[0]["prediction"]["model_hash"] = json!(model_hash);
        }
    });
    let out = home.join("laya/distill");
    let result = run(home, &out, &[store], true);
    assert!(result.status.success(), "fixture must install a candidate: {}", stderr(&result));
    let evidence = report(&out);
    let candidate = &evidence["candidate"];
    let model = candidate["model_hash"].as_str().unwrap();
    let calibration = candidate["calibration_sha256"].as_str().unwrap();
    let installed = out.join(format!("{model}-{calibration}.calibration.json"));
    (router::load_config(home).unwrap(), installed, evidence)
}

fn candidate_acceptance_path(home: &Path, config: &router::RouterConfig, evidence: &Value) -> PathBuf {
    let (model_hash, legacy) = acceptance_path(home, config);
    match evidence["candidate"]["calibration_sha256"].as_str() {
        Some(calibration) => home.join("laya/eval/candidates").join(format!("{model_hash}-{calibration}-acceptance.json")),
        None => legacy,
    }
}

fn seed_candidate_comparison(home: &Path, config: &router::RouterConfig, evidence: &Value, matched: u64) {
    let (hash, _) = acceptance_path(home, config);
    let path = candidate_acceptance_path(home, config, evidence);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    save_comparison(&path, &hash, matched);
    if let Some(candidate) = evidence.get("candidate").filter(|value| value.is_object()) {
        let mut row: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        row["candidate"] = candidate.clone();
        fs::write(path, row.to_string()).unwrap();
    }
}

fn append_candidate_route(home: &Path, candidate: &Value, wish: &str) {
    let id = format!("candidate-{wish}");
    let record = router::DecisionRecord {
        schema: 1, id: id.clone(), ts_ms: 1, kind: router::DecisionKind::Routing,
        wish_id: Some(wish.into()), subject: id.clone(), context: format!("candidate route {wish}"),
        claude: "terra".into(), policy_version: "test".into(),
        mode: "shadow".into(), executed: "claude".into(), laya_error: None,
        laya: Some(router::LayaSide {
            model_version: "distill-v1".into(),
            prediction: infer::Prediction {
                labels: vec!["terra".into(), "sol".into(), "astra".into()],
                probs: vec![0.1, 0.8, 0.1], top: 1, confidence: 0.8, tokens: 1,
                abstain: infer::Abstain::Answer,
            },
        }),
    };
    let mut row = serde_json::to_value(&record).unwrap();
    if candidate.is_object() {
        row["candidate"] = candidate.clone();
    }
    let dir = home.join("laya");
    use std::io::Write;
    writeln!(fs::OpenOptions::new().create(true).append(true).open(dir.join("decisions.jsonl")).unwrap(), "{row}").unwrap();
    curate::record_outcome(home, &curate::Outcome {
        record_id: id, label: "sol".into(), verified_by: "adjudicated".into(), ts_ms: 1,
    }).unwrap();
}

#[test]
fn changing_calibration_invalidates_active_and_promotion_evidence() {
    let (temp, home, store, _) = dirs();
    let (config, _, evidence) = installed_candidate(&home, &store);
    seed_candidate_comparison(&home, &config, &evidence, 2);
    let mut active = config.clone();
    active.mode = router::Mode::Active;
    assert!(router::save_config(&home, &active).is_ok(), "matching candidate evidence authorizes active");

    router::save_config(&home, &config).unwrap();
    write_calibration(&home, "distill-v1", 2.5, 0.1);
    let mut changed = router::load_config(&home).unwrap();
    changed.mode = router::Mode::Active;
    let active_result = router::save_config(&home, &changed);
    let (hash, _) = acceptance_path(&home, &config);
    let kind = router::DecisionKind::Routing;
    let repo = temp.path().join("unused-repo");
    let library = shadow::promote(&home, &repo, &[kind], &acceptance_report(&hash),
        &shadow::load_thresholds(None).unwrap().0,
        Some(&shadow::Confirmation { kind, model_hash: hash.clone() }), "2026-11-21");
    let cli = laya_command(&home).args(["promote", "routing", "--confirm", "routing", "--repo"])
        .arg(repo).output().unwrap();
    assert!(
        active_result.is_err_and(|e| e.kind == "laya_pd3_refused")
            && library.is_err_and(|e| e.kind == "laya_pd3_refused")
            && stderr(&cli).contains("laya_pd3_refused"),
        "a changed calibration must invalidate both gates even on the same model manifest"
    );
}

#[test]
fn routing_acceptance_wish_reserves_its_full_fix_component_before_fit() {
    let (_temp, home, store, out) = dirs();
    let reserved = "w-1795250000000-000022";
    let mut rows = pair("root", reserved, "root-chain", "sol", None);
    rows.extend(pair("bridge", reserved, "bridge-chain", "sol", None));
    rows.extend(pair("transitive", "w2", "bridge-chain", "astra", None));
    rows.extend(pair("independent", "w4", "independent-chain", "sol", None));
    attempts(&store, &rows);
    let result = run(&home, &out, &[&store], false);
    assert!(result.status.success(), "distillation must read the split fixture: {}", stderr(&result));
    let evidence = report(&out);
    assert_eq!(
        (evidence["calibration_scored"].as_u64(), evidence["heldout_scored"].as_u64(),
         evidence["routing_acceptance_pairs"].as_u64()),
        (Some(1), Some(0), Some(3)),
        "the routing acceptance wish and all linked fix attempts must be excluded from fit and ECE"
    );
}

#[test]
fn unlisted_model_inputs_invalidate_pd3_and_are_rejected_by_inference() {
    let (_temp, home, store, _) = dirs();
    let config = setup_model(&home);
    let model = config.model_dir.clone().unwrap();
    fs::remove_file(model.join("model.onnx")).unwrap();
    for name in ["encoder.onnx", "head.onnx", "tokenizer.json", "rl_agent_config.json"] {
        fs::write(model.join(name), b"verified fixture input").unwrap();
    }
    ort::write_manifest(&model, "distill-v1", "split", "fixture", "fixture").unwrap();
    let (hash, _) = acceptance_path(&home, &config);
    interior(&store, ["sol", "astra"], |units| {
        for unit in units {
            unit[0]["prediction"]["model_hash"] = json!(hash);
        }
    });
    let out = home.join("laya/distill");
    assert!(run(&home, &out, &[&store], true).status.success());
    let mut active = router::load_config(&home).unwrap();
    seed_candidate_comparison(&home, &active, &report(&out), 2);
    active.mode = router::Mode::Active;
    assert!(router::save_config(&home, &active).is_ok());

    for name in ["model.onnx", "tokenizer/tokenizer.json"] {
        let path = model.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"unlisted replacement").unwrap();
        let gate = router::save_config(&home, &active);
        let load = infer::Laya::load(&infer::LoadSpec {
            model_dir: model.clone(),
            calibration: active.calibration.clone(),
            runtime: home.join("unused-runtime"),
            intra_threads: 1,
        });
        assert!(gate.is_err_and(|e| e.kind == "laya_pd3_refused")
            && load.is_err_and(|e| e.kind == "laya_manifest_invalid" && e.message.contains(name)),
            "unlisted model input {name} must invalidate PD3 and be refused before loading");
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn routing_acceptance_never_selects_the_calibration() {
    let (temp, home, store, out) = dirs();
    setup_model(&home);
    improving(&store);
    assert!(run(&home, &out, &[&store], false).status.success());
    let baseline = report(&out);

    let reserved = temp.path().join("routing");
    let acceptance_wish = "w-1795250000000-000022";
    let mut rows = pair("acceptance", acceptance_wish, "link", "sol", None);
    for i in 0..4 {
        rows.extend(pair(&format!("fix-{i}"), "w9", "link", "sol", None));
    }
    attempts(&reserved, &rows);
    let result = run(&home, &out, &[&store, &reserved], true);
    let tested = report(&out);
    assert!(
        result.status.success()
            && tested["routing_acceptance_pairs"] == 5
            && tested["heldout_scored"] == baseline["heldout_scored"]
            && tested["ece_before"] == baseline["ece_before"]
            && tested["ece_after"] == baseline["ece_after"],
        "routing acceptance receipts and their fixes cannot enter ECE or change --apply: {}", stderr(&result)
    );
}

#[test]
fn pd3_checks_the_dataset_rows_and_assignment_in_the_installed_batch() {
    let (_temp, home, store, _) = dirs();
    let (mut active, path, good) = installed_candidate(&home, &store);
    seed_candidate_comparison(&home, &active, &good, 2);
    active.mode = router::Mode::Active;
    assert!(router::save_config(&home, &active).is_ok());
    let original = good["dataset_path"].as_str().unwrap();
    let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let target = original.replace(good["dataset_sha256"].as_str().unwrap(), empty);
    let mut bad = good.clone();
    bad["dataset_path"] = json!(target);
    bad["dataset_sha256"] = json!(empty);
    let batch_digest = |row: &Value| {
        use sha2::{Digest, Sha256};
        let input = serde_json::to_vec(&(&row["dataset_sha256"], &row["assignment_sha256"])).unwrap();
        json!(format!("{:x}", Sha256::digest(input)))
    };
    bad["batch_sha256"] = batch_digest(&bad);
    let empty_path = path.parent().unwrap().join(target);
    fs::create_dir_all(empty_path.parent().unwrap()).unwrap();
    fs::write(empty_path, []).unwrap();
    fs::write(&path, bad.to_string()).unwrap();
    assert!(
        router::save_config(&home, &active).is_err_and(|e| e.kind == "laya_pd3_refused"),
        "a correct digest of an empty dataset cannot substantiate positive pair counts"
    );
    let mut bad = good;
    bad["assignment_sha256"] = json!("0".repeat(64));
    bad["batch_sha256"] = batch_digest(&bad);
    fs::write(path, bad.to_string()).unwrap();
    assert!(
        router::save_config(&home, &active).is_err_and(|e| e.kind == "laya_pd3_refused"),
        "PD3 must verify the assignment hash against the published pair assignments"
    );
}

#[test]
fn preview_cannot_invalidate_installed_pd3_evidence() {
    let (temp, home, store, _) = dirs();
    let (mut active, _, evidence) = installed_candidate(&home, &store);
    let wish = "w-1795250000000-000022";
    append_candidate_route(&home, &evidence["candidate"], wish);
    assert!(eval_acceptance(&home).status.success());
    active.mode = router::Mode::Active;
    router::save_config(&home, &active).unwrap();

    let preview = temp.path().join("preview");
    attempts(&preview, &[]);
    let out = home.join("laya/distill");
    let result = run(&home, &out, &[&preview], false);
    assert!(
        result.status.success() && report(&out)["pairs_total"] == 0
            && router::load_config(&home).is_ok_and(|config| config == active),
        "publishing a preview at the default output cannot invalidate installed PD3 evidence"
    );
}

#[test]
fn pd3_refuses_incomplete_and_inconsistent_fit_evidence() {
    let (_temp, home, store, _) = dirs();
    let (mut config, path, good) = installed_candidate(&home, &store);
    seed_candidate_comparison(&home, &config, &good, 2);
    config.mode = router::Mode::Active;
    for (field, value) in [
        ("calibration_scored", json!(0)),
        ("calibration_scored", json!(u64::MAX)),
        ("heldout_scored", json!(u64::MAX)),
        ("pairs_total", json!(u64::MAX)),
        ("temperature", Value::Null),
        ("temperature", json!(2.5)),
        ("assignment_sha256", json!("not an assignment digest")),
        ("dataset_path", json!("../dataset.jsonl")),
        ("dataset_sha256", json!("0".repeat(64))),
        ("ece_bins", json!(0)),
        ("seed", json!(7)),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        fs::write(&path, bad.to_string()).unwrap();
        let result = router::save_config(&home, &config);
        assert!(result.is_err_and(|e| e.kind == "laya_pd3_refused" && e.message.contains("calibration.json")),
            "PD3 must reject incomplete or inconsistent calibration field {field}");
    }
}

#[test]
fn pd3_requires_artifact_identity_for_every_scored_receipt() {
    let (_temp, home, store, _) = dirs();
    setup_model(&home);
    improving(&store);
    let out = home.join("laya/distill");
    let result = run(&home, &out, &[&store], true);
    assert!(result.status.success(), "version-only legacy logits can still calibrate shadow mode: {}", stderr(&result));
    let config = router::load_config(&home).unwrap();
    seed_candidate_comparison(&home, &config, &report(&out), 2);
    let mut active = config;
    active.mode = router::Mode::Active;
    assert!(router::save_config(&home, &active).is_err_and(|e| e.kind == "laya_pd3_refused"),
        "model version alone cannot authorize PD3 for unproven calibration logits");
}

#[test]
fn legacy_and_empty_evaluations_do_not_consume_candidate_acceptance() {
    let (_temp, home, store, _) = dirs();
    let (config, _, evidence) = installed_candidate(&home, &store);
    let (hash, legacy) = acceptance_path(&home, &config);
    shadow::save_report(&home, &acceptance_report(&hash)).unwrap();
    let before = fs::read(&legacy).unwrap();
    let _ = eval_acceptance(&home);
    let candidate_path = candidate_acceptance_path(&home, &config, &evidence);
    append_candidate_route(&home, &Value::Null, "wish-6");
    append_candidate_route(&home, &evidence["candidate"], "w-1795250000000-000022");
    let result = eval_acceptance(&home);
    assert!(result.status.success(), "a legacy or empty report cannot occupy the first paired evidence slot: {}", stderr(&result));
    let frozen = fs::read(&candidate_path).unwrap();
    let saved: Value = serde_json::from_slice(&frozen).unwrap();
    assert_eq!(saved["routing_comparison"]["samples"], 1);
    assert_eq!(saved["candidate"], evidence["candidate"]);
    let mut active = config.clone();
    active.mode = router::Mode::Active;
    assert!(router::save_config(&home, &active).is_ok(), "production CLI evaluation supplies matching PD3 evidence");
    assert_eq!(fs::read(legacy).unwrap(), before);
    let retry = eval_acceptance(&home);
    assert!(stderr(&retry).contains("acceptance_already_scored"));
    assert_eq!(fs::read(candidate_path).unwrap(), frozen);
}

#[test]
fn acceptance_rejects_corrupt_complete_receipts() {
    for bad_file in ["decisions.jsonl", "outcomes.jsonl"] {
        let (_temp, home, store, _) = dirs();
        let (config, _, evidence) = installed_candidate(&home, &store);
        let path = home.join("laya").join(bad_file);
        fs::write(path, b"{broken receipt}\r\n").unwrap();
        append_candidate_route(&home, &evidence["candidate"], "w-1795250000000-000022");
        let result = eval_acceptance(&home);
        assert!(!result.status.success() && stderr(&result).contains(bad_file)
            && !candidate_acceptance_path(&home, &config, &evidence).exists(),
            "a corrupt complete {bad_file} must fail the acceptance snapshot closed: {}", stderr(&result));
    }
}

#[test]
fn acceptance_rejects_a_label_from_a_different_decision_kind() {
    let (_temp, home, store, _) = dirs();
    let (config, _, evidence) = installed_candidate(&home, &store);
    let wrong = "w-1795250000000-000022";
    append_candidate_route(&home, &evidence["candidate"], wrong);
    append_candidate_route(&home, &evidence["candidate"], "wish-13");
    curate::record_outcome(&home, &curate::Outcome {
        record_id: format!("candidate-{wrong}"),
        label: "blocker".into(),
        verified_by: "adjudicated".into(),
        ts_ms: 2,
    }).unwrap();
    let result = eval_acceptance(&home);
    assert!(
        !result.status.success() && stderr(&result).contains("outcomes.jsonl")
            && !candidate_acceptance_path(&home, &config, &evidence).exists(),
        "a later label from a different decision kind must not erase a scored routing receipt"
    );
}

#[test]
fn shadow_off_waits_for_the_router_update_lock() {
    let (_temp, home, _, _) = dirs();
    setup_model(&home);
    let lock = axiom::orch::store::lock_store(&home.join("laya")).unwrap();
    let mut child = laya_command(&home).args(["shadow", "off"]).spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(2));
    let early = child.try_wait().unwrap();
    drop(lock);
    let finished = child.wait().unwrap();
    assert!(early.is_none() && finished.success(), "shadow off must wait for the same lock as calibration installation");
    assert_eq!(router::load_config(&home).unwrap().mode, router::Mode::Off);
}

#[test]
fn concurrent_apply_rechecks_the_calibration_installed_by_the_first_writer() {
    let (temp, home, store, out) = dirs();
    improving(&store);
    setup_model(&home);
    let other_out = temp.path().join("other-out");
    let results = std::thread::scope(|scope| {
        let a = scope.spawn(|| run(&home, &out, &[&store], true));
        let b = scope.spawn(|| run(&home, &other_out, &[&store], true));
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|result| result.status.success()).count(), 1,
        "only one equal calibration may apply");
    assert!(results.iter().filter(|result| !result.status.success())
        .all(|result| stderr(result).contains("did not improve over installed ECE")));
    assert_eq!(router::load_config(&home).unwrap().mode, router::Mode::Shadow);
}

#[test]
fn failed_and_concurrent_publication_preserve_a_coherent_batch() {
    let (temp, home, store, out) = dirs();
    improving(&store);
    assert!(run(&home, &out, &[&store], false).status.success());
    let previous_path = dataset_path(&out);
    let previous = fs::read(&previous_path).unwrap();
    let other = temp.path().join("other");
    attempts(&other, &pair("short", "w1", "short", "astra", None));
    let report_file = out.join("calibration.json");
    let backup = out.join("previous-report.json");
    fs::rename(&report_file, &backup).unwrap();
    fs::create_dir(&report_file).unwrap();
    let blocked = run(&home, &out, &[&other], false);
    assert!(!blocked.status.success() && fs::read(&previous_path).unwrap() == previous,
        "a failed report publication must preserve the previous dataset");
    fs::remove_dir(&report_file).unwrap();
    fs::rename(&backup, &report_file).unwrap();
    let other_home = temp.path().join("other-home");
    std::thread::scope(|scope| {
        let a = scope.spawn(|| run(&home, &out, &[&store], false));
        let b = scope.spawn(|| run(&other_home, &out, &[&other], false));
        assert!(a.join().unwrap().status.success());
        assert!(b.join().unwrap().status.success());
    });
    let row = report(&out);
    let dataset = dataset_path(&out);
    assert_eq!(row["dataset_sha256"], ort::sha256_file(&dataset).unwrap());
    assert_eq!(fs::read_to_string(dataset).unwrap().lines().count() as u64, row["pairs_total"].as_u64().unwrap());
}

#[cfg(windows)]
#[test]
fn interrupted_export_keeps_a_complete_committed_batch_and_retry_repairs_it() {
    use std::{
        os::windows::fs::OpenOptionsExt,
        process::Stdio,
        time::{Duration, Instant},
    };

    let (temp, home, store, out) = dirs();
    improving(&store);
    assert!(run(&home, &out, &[&store], false).status.success());
    let previous = report(&out);
    let handle = fs::OpenOptions::new().read(true).share_mode(1).open(out.join("calibration.json")).unwrap();
    let other = temp.path().join("other");
    attempts(&other, &pair("one", "w1", "same", "sol", None));
    let mut worker = distill_command(&home, &out, &[&other], false)
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let datasets = out.join("datasets");
    let staged = loop {
        let ready = fs::read_dir(&datasets).unwrap().flatten()
            .filter(|entry| entry.path().join("dataset.jsonl").is_file()).count();
        if ready == 2 || worker.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            break ready == 2;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let committed = report(&out);
    let interrupted = worker.kill().is_ok() && !worker.wait().unwrap().success();
    drop(handle);
    assert!(interrupted && staged,
        "test must interrupt the producer after it has staged the next dataset");
    assert_eq!(committed, previous, "staging a new dataset must leave the complete previous public batch visible until commit");
    let canonical = out.join(committed["dataset_path"].as_str().unwrap());
    assert_eq!(committed["dataset_sha256"], ort::sha256_file(&canonical).unwrap(),
        "a process interruption must leave the report's committed dataset intact");
    let result = run(&home, &out, &[&other], false);
    assert!(result.status.success(), "retry must publish the entire next batch: {}", stderr(&result));
    let next = report(&out);
    assert_eq!(next["pairs_total"], 1);
    let dataset = out.join(next["dataset_path"].as_str().unwrap());
    assert_eq!(next["dataset_sha256"], ort::sha256_file(&dataset).unwrap());
    assert_eq!(dataset.file_name().unwrap(), "dataset.jsonl");
    assert_eq!(previous["dataset_sha256"], ort::sha256_file(&canonical).unwrap());
}

#[test]
fn weight_training_handoff_opens_once_at_one_hundred_heldout_pairs() {
    let (_temp, home, store, out) = dirs();
    let seed = |n| attempts(&store, &(0..n).flat_map(|i| pair(
        &format!("unit-{i}"), "w1", "chain", "sol", None
    )).collect::<Vec<_>>());
    let events = || axiom::base::events::read_events(&home.join("laya"), 0).unwrap();
    seed(99);
    assert!(run(&home, &out, &[&store], false).status.success());
    assert_eq!(report(&out)["heldout_pairs"], 99);
    assert!(!events().iter().any(|e| e.kind == "tool_gap"));
    seed(100);
    std::thread::scope(|scope| {
        let a = scope.spawn(|| run(&home, &out, &[&store], false));
        let b = scope.spawn(|| run(&home, &out, &[&store], false));
        assert!(a.join().unwrap().status.success());
        assert!(b.join().unwrap().status.success());
    });
    assert_eq!(report(&out)["weight_training"]["status"], "NOT_RUN");
    let gaps: Vec<_> = events().into_iter().filter(|event| event.kind == "tool_gap").collect();
    assert_eq!(gaps.len(), 1, "exactly one owner handoff must be recorded at 100 held-out pairs");
    assert_eq!(gaps[0].data["heldout_pairs"], 100);
}

#[test]
fn active_observer_records_without_reproving_pd3_evidence() {
    let (_temp, home, store, _) = dirs();
    let (mut config, _, evidence) = installed_candidate(&home, &store);
    seed_candidate_comparison(&home, &config, &evidence, 2);
    config.mode = router::Mode::Active;
    router::save_config(&home, &config).unwrap();
    let dataset = dataset_path(&home.join("laya/distill"));
    let mut rows = fs::read(&dataset).unwrap();
    rows.extend_from_slice(b"\n");
    fs::write(&dataset, rows).unwrap();
    assert_eq!(router::save_config(&home, &config).unwrap_err().kind, "laya_pd3_refused",
        "the fixture must change evidence that only the PD3 proof reads");
    router::observer(&home).observe(&router::Decision {
        kind: router::DecisionKind::Routing,
        wish_id: None,
        subject: "unit".into(),
        context: "route this".into(),
        claude: "sol".into(),
    });
    assert_eq!(router::read_records(&home).unwrap().0.len(), 1,
        "an active observer must record the decision without re-proving PD3 on the decision path");
}
