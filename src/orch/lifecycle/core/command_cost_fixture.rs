use std::{fmt::Write, fs, path::{Path, PathBuf}};

pub const UNITS: usize = 150;
pub struct Fixture {
    pub store: PathBuf,
    pub repo: PathBuf,
    amendment: PathBuf,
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
            writeln!(map, "## m{m}\nPURPOSE fixture module {m}\nPATHS src/m{m}/\nDEPENDS {depends}\nCONTRACT preserve module {m}\nACCEPT check `echo ok`\n").unwrap();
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
    fs::write(store.join("modules.md"), map).unwrap();
    fs::write(store.join("units.tsv"), units).unwrap();
    fs::write(store.join("events.jsonl"), events).unwrap();
    assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).current_dir(&repo).output().unwrap();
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
    fs::write(&amendment, "Check the recorded result.").unwrap();
    Fixture { store, repo, amendment, revision }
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
        vec!["unit", "add", "u150", "--track", "m0"],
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
