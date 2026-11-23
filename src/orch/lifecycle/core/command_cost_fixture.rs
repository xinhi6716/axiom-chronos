use std::{fmt::Write, fs, path::{Path, PathBuf}};

pub const UNITS: usize = 150;
const AMENDMENT: &str = "Check the recorded result.";

pub struct Fixture {
    pub store: PathBuf,
    pub repo: PathBuf,
    amendment: PathBuf,
    new_brief: PathBuf,
    revision: String,
}

pub fn generate(root: &Path) -> Fixture {
    use crate::orch;
    let store = root.join("home/orchestrate/cost");
    let repo = root.join("repo");
    for dir in ["briefs", "reports", "receipts", "inbox"] {
        fs::create_dir_all(store.join(dir)).unwrap();
    }
    let mut map = String::new();
    let mut units = String::from("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n");
    let mut events = String::new();
    for i in 0..UNITS {
        let m = i / 30;
        if i % 30 == 0 {
            let depends = if m == 0 { "none".into() } else { format!("m{}", m - 1) };
            fs::create_dir_all(repo.join(format!("src/m{m}"))).unwrap();
            writeln!(map, "## m{m}\nPURPOSE fixture module {m}\nPATHS src/m{m}/\nDEPENDS {depends}\nCONTRACT preserve module {m}\nACCEPT check `echo ok`").unwrap();
            if m == 0 {
                map.push_str("SERVES A01\n");
            }
            map.push('\n');
        }
        let id = format!("u{i:03}");
        let brief = store.join(format!("briefs/{id}.md"));
        let scope = if i == 149 { format!("src/m{m}/") } else { format!("src/m{m}/{id}.rs") };
        fs::write(&brief, format!("GOAL update {id}\nSCOPE {scope}\nVERIFY echo ok\n")).unwrap();
        writeln!(units, "{id}\tm{m}\tpending\t\t\t\t{}", brief.display()).unwrap();
        let kind = if i == 0 { "run\tgpt-worker" } else { "note\timported" };
        fs::write(store.join(format!("reports/{id}.evidence.tsv")),
            format!("kind\tcommand\texit_code\tcommit\tts\n{kind}\t0\t\t2026-11-01T00:00:00Z\n")).unwrap();
        writeln!(events, "{}", serde_json::json!({"seq":i+1,"ts_ms":i,"ts":"2026-11-01T00:00:00Z",
            "kind":"note","wish":"cost","unit":id,"module":format!("m{m}"),"data":{}})).unwrap();
    }
    fs::write(store.join("modules.md"), &map).unwrap();
    closed_map_arena(&store, &map);
    fs::write(store.join("units.tsv"), units).unwrap();
    fs::write(store.join("events.jsonl"), events).unwrap();
    assert!(super::base::proc::cmd("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());
    let git = |args: &[&str]| {
        let out = super::base::proc::cmd("git").args(args).current_dir(&repo).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "--allow-empty", "-qm", "fixture"]);
    let revision = git(&["rev-parse", "HEAD"]);
    fs::write(repo.join("src/m0/u000.rs"), "fn fixture() {}").unwrap();
    let tree = orch::snapshot(&repo, &["src/m0/u000.rs".into()]);
    assert!(tree.starts_with("tree:"));
    fs::write(orch::verdict_path(&store, "u000"), serde_json::json!({"unit":"u000","tree":tree,
        "verdict":"fail","findings":[{"severity":"major","check":"fixture","location":"src/m0/u000.rs","evidence":"sample","fix":"review"}]}).to_string()).unwrap();
    record_receipt(&store, "u000", &revision, &tree);
    fs::write(store.join("claims.tsv"), "unit\tattempt\tscope\tstarted\nu001\t1-cost\tsrc/m0/u001.rs\t2026-11-01T00:00:00Z\n").unwrap();
    orch::attempts::open(&store, &orch::attempts::AttemptOpen {
        unit: Some("u001".into()), attempt_id: "1-cost".into(), stage: "claimed".into(), role: "worker".into(),
        model: "unknown".into(), effort: "unknown".into(), reason: "cost fixture".into(), claimed_ms: 1,
    }).unwrap();
    let amendment = root.join("amendment.txt");
    fs::write(&amendment, AMENDMENT).unwrap();
    let new_brief = store.join("briefs/u150.md");
    fs::write(&new_brief, format!(
        "GOAL Register the next fixture unit.\nSCOPE src/m0/u029.rs\nVERIFY cargo test --test u029\nSERVES A01\nCONTRACT USAGE fn fixture()\nAMENDMENT {AMENDMENT}\nTEST_MATRIX\n  primary | new | src/m0/u029.rs::fixture | fixture runs | cargo test --test u029\nCONTEXT\n  GRAPH_PACKET unavailable\n  PATHS src/m0/\n  FILE_MAP src/m0/\n"
    )).unwrap();
    Fixture { store, repo, amendment, new_brief, revision }
}

fn closed_map_arena(store: &Path, map: &str) {
    use super::base::arena;
    use serde_json::json;

    let plan = "# Read budget fixture\n";
    fs::create_dir_all(store.join("astra")).unwrap();
    fs::write(arena::map_input(store), plan).unwrap();
    let revision = arena::revision_of(plan.as_bytes());
    let arena_root = store.join("arena");
    fs::create_dir_all(arena_root.join(".active")).unwrap();
    fs::create_dir_all(arena_root.join("map")).unwrap();
    let write = |path: &str, value: serde_json::Value| {
        fs::write(arena_root.join(path), value.to_string()).unwrap();
    };
    write(".active/map.json", json!({"subject":"map", "id":"map", "input_revision":revision}));
    let runners = arena::DEFAULT_PANEL;
    write("map/frame.json", json!({
        "id":"map", "subject":"map", "input_revision":revision, "kind":"map",
        "task":{"brief":plan}, "rubric":["correctness"], "runners":runners,
        "picker":"opus", "pool":[]
    }));
    let shorter_map = map.rsplit_once("\n## ").unwrap().0;
    let candidates: Vec<_> = [map, shorter_map].into_iter().zip(runners).enumerate()
        .map(|(i, (artifact, model))| json!({
            "label":format!("candidate-{i}"), "status":"submitted", "artifact":artifact,
            "seat":{"requested":model, "model":model, "family":arena::runner_family(model), "alias":false}
        }))
        .collect();
    let mut run = json!({
        "candidates":candidates, "reframe":false, "judge":{"status":"skipped","failures":[]}
    });
    write("map/ready.json", run.clone());
    run["id"] = json!("map");
    run["kind"] = json!("map");
    run["merge_eligible"] = json!(true);
    run["synthesis"] = json!({"base":"candidate-0","grafts":[]});
    write("map/closed.json", run);
}

pub fn accept_receipts(f: &Fixture) {
    for i in 1..30 {
        let unit = format!("u{i:03}");
        let brief = crate::orch::unit_brief(&f.store, &unit).unwrap();
        let tree = crate::orch::snapshot(&f.repo, &brief.scope);
        record_receipt(&f.store, &unit, &f.revision, &tree);
    }
}

fn record_receipt(store: &Path, unit: &str, revision: &str, tree: &str) {
    crate::orch::proof::record(store, unit, &serde_json::json!({
        "v":1, "unit":unit, "attempt_id":"1", "tree":tree,
        "e01_revision":{"status":"PASS","commit":revision},
        "e02_repro":{"status":"NOT_RUN"},
        "e03_run":[
            {"kind":"types","status":"PASS","command":"echo types","exit":0},
            {"kind":"lint","status":"PASS","command":"axiom lint --code","exit":0},
            {"kind":"matrix","status":"PASS","command":"echo ok","exit":0}
        ],
        "e04_proof":{"kind":"log","status":"PASS","artifact":format!("reports/{unit}.evidence.tsv")},
        "e05_limits":{"status":"PASS","not_run":[]}
    })).unwrap();
}

pub fn commands(f: &Fixture) -> Vec<Vec<&str>> {
    let repo = f.repo.to_str().unwrap();
    vec![
        vec!["init"], vec!["status"], vec!["unit", "list"], vec!["unit", "counts"],
        vec!["unit", "get", "u000"], vec!["unit", "set", "u000", "--state", "pending"],
        vec!["ready"], vec!["map", "--repo", repo], vec!["frontier", "show"],
        vec!["module-context", "m0", "--repo", repo], vec!["evidence", "u000"],
        vec!["activity", "start", "--module", "m0", "--actor", "core", "--phase", "brief"],
        vec!["activity", "finish", "--module", "m0", "--actor", "core", "--phase", "brief"],
        vec!["ledger", "record", "1", "abc", "unit-test-verified", "--evidence", "fixture"],
        vec!["ledger", "check", "1", "abc"], vec!["ledger", "summary"],
        vec!["inbox", "push", "sol", "u000", "pending"], vec!["inbox", "count"], vec!["inbox", "drain"],
        vec!["gate", "park", "check", "--question", "ready?", "--options", "yes/no", "--default", "yes"],
        vec!["gate", "list"], vec!["gate", "resolve", "check", "--answer", "yes"],
        vec!["standing", "add", "record evidence"], vec!["standing", "show"],
        vec!["decide", "verify", "retain", "fixture", "reports/u000.evidence.tsv", "recorded"],
        vec!["release", "u001", "--attempt", "1-cost"],
        vec!["map", "amend", "m0", "--text", f.amendment.to_str().unwrap(), "--repo", repo],
        vec!["unit", "supersede", "u148", "--by", "u149"],
        vec!["verify", "u000", "--repo", repo], vec!["review-pack", "u000", "--repo", repo],
        vec!["accept", "m0", "--repo", repo],
        vec!["review", "u000", "--repo", repo, "--reviewer", "chronos:reviewer"],
        vec!["waive", "u000", "1", "--reason", "fixture ruling"],
        vec!["fulltest", "--repo", repo, "--command", "echo fixture"],
        vec!["handoff", "--module", "m0", "--next", "Run the next fixture unit"],
        vec!["resume", "--module", "m0", "--repo", repo], vec!["report", "--module", "m0", "--repo", repo],
        vec!["schedule", "claim", "m0"], vec!["schedule", "release", "m0", "--reason", "fixture"],
        vec!["schedule", "next", "--timeout", "0"],
        vec!["unit", "add", "u150", "--track", "m0", "--brief", f.new_brief.to_str().unwrap()],
    ]
}

pub fn label(args: &[&str]) -> String {
    let len = match args[0] {
        "unit" | "ledger" | "inbox" | "gate" | "standing" | "activity" | "schedule" | "frontier" => 2,
        "map" if args.get(1) == Some(&"amend") => 2,
        _ => 1,
    };
    args[..len].join(" ")
}
