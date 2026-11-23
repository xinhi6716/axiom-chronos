use axiom::laya::{ort, router, shadow::EvalReport};
use serde_json::{json, Value};
use std::{fs, path::Path};

const VERSION: &str = "distill-v1";
const CAL_WISHES: [(&str, &str); 3] = [("w2", "sol"), ("w4", "sol"), ("w7", "astra")];
const HELD_WISHES: [(&str, &str); 2] = [("w0", "sol"), ("w1", "astra")];

fn pair(wish: &str, high: &str, model_hash: &str) -> Vec<Value> {
    let unit = format!("unit-{wish}");
    let open = |id: &str, tier: &str, at: u64| {
        json!({
            "v":1,"kind":"open","unit":unit,"attempt_id":format!("{unit}-{id}"),"module":null,
            "stage":"codex","role":tier,"model":format!("gpt-{tier}"),"effort":"high",
            "reason":"fixture","claimed_ms":at,"ended_ms":null,"end":null,
            "usage":null,"tier":tier,"wish_id":wish,"fix_chain":format!("chain-{wish}"),
        })
    };
    let settle = |id: &str, began: u64, end: &str, outcome: &str, cause: Option<&str>| {
        json!({
            "v":1,"kind":"settle","unit":unit,"attempt_id":format!("{unit}-{id}"),"module":null,
            "stage":"codex","role":"worker","model":"gpt","effort":"high","reason":"fixture",
            "claimed_ms":began,"ended_ms":began + 1,"end":end,"usage":null,"outcome":outcome,"cause":cause,
        })
    };
    let mut low = open("lo", "terra", 1);
    low["features"] = json!({"brief_tokens":47,"risk":"standard","area":"parser","scope_size":2});
    low["prediction"] = json!({"model_version":VERSION,"model_hash":model_hash,"logits":[0.0, 2.0, 0.0]});
    vec![
        low,
        settle("lo", 1, "failed", "failed", Some("capability")),
        open("hi", high, 3),
        settle("hi", 3, "completed", "verified", None),
    ]
}

/// Installs a distilled candidate for `model` (a fresh manifest, so a new model hash) and freezes
/// `report(hash)` as its held-out routing comparison, which is the PD3 proof promotion requires.
pub fn prove(home: &Path, model: &Path, report: impl FnOnce(&str) -> EvalReport) -> String {
    fs::create_dir_all(model).unwrap();
    if !model.join("model.onnx").exists() {
        fs::write(model.join("model.onnx"), model.to_string_lossy().as_bytes()).unwrap();
    }
    ort::write_manifest(model, VERSION, "fused", "fixture", "fixture").unwrap();
    let hash = ort::sha256_file(&model.join("axiom-laya.json")).unwrap();
    let mut config = router::load_config(home).unwrap();
    config.model_dir = Some(model.to_path_buf());
    config.calibration = None;
    router::save_config(home, &config).unwrap();

    let store = model.with_file_name(format!("{}-receipts", model.file_name().unwrap().to_string_lossy()));
    let rows: Vec<Value> = CAL_WISHES
        .iter()
        .chain(&HELD_WISHES)
        .flat_map(|(wish, high)| pair(wish, high, &hash))
        .collect();
    fs::create_dir_all(store.join("receipts")).unwrap();
    let lines: String = rows.iter().map(|row| format!("{row}\n")).collect();
    fs::write(store.join("receipts/attempts.jsonl"), lines).unwrap();
    let out = home.join("laya/distill");
    let mut cmd = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    if std::env::var("AXIOM_TEST_FORBID_DEFAULT_HOME").as_deref() != Ok("1") {
        cmd.env("AXIOM_DATA_HOME", home);
    }
    let applied = cmd
        .env("AXIOM_HOME", home)
        .env("CLAUDE_PLUGIN_DATA", home)
        .env("AXIOM_CLAUDE_CMD", "unused-claude-fake")
        .env("AXIOM_AGY_CMD", "unused-agy-fake")
        .env("AXIOM_CODEX_CMD", "unused-codex-fake")
        .args(["laya", "distill", "--receipts"])
        .arg(&store)
        .arg("--out")
        .arg(&out)
        .arg("--apply")
        .output()
        .unwrap();
    assert!(applied.status.success(), "the PD3 fixture must install a candidate: {}", String::from_utf8_lossy(&applied.stderr));
    let evidence: Value = serde_json::from_slice(&fs::read(out.join("calibration.json")).unwrap()).unwrap();
    let candidate = evidence["candidate"].clone();
    assert_eq!(candidate["model_hash"], json!(hash), "the installed candidate must be the fixture model");

    let mut row = serde_json::to_value(report(&hash)).unwrap();
    row["candidate"] = candidate.clone();
    row["routing_comparison"] = json!({"samples": 3, "laya_matches": 2, "current_matches": 2});
    let comparison = home.join("laya/eval/candidates").join(format!(
        "{}-{}-acceptance.json",
        candidate["model_hash"].as_str().unwrap(),
        candidate["calibration_sha256"].as_str().unwrap()
    ));
    fs::create_dir_all(comparison.parent().unwrap()).unwrap();
    fs::write(comparison, row.to_string()).unwrap();
    hash
}
