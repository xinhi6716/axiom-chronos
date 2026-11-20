use std::{fmt::Write, fs, path::{Path, PathBuf}};

pub const UNITS: usize = 150;
pub const SAMPLES: usize = 30;

pub fn generate(root: &Path) -> (PathBuf, PathBuf) {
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
        fs::write(&brief, format!("GOAL update {id}\nSCOPE src/m{m}/{id}.rs\nVERIFY echo ok\n")).unwrap();
        writeln!(units, "{id}\tm{m}\tpending\t\t\t\t{}", brief.display()).unwrap();
        fs::write(store.join(format!("reports/{id}.evidence.tsv")),
            "kind\tcommand\texit_code\tcommit\tts\nnote\timported\t0\t\t2026-11-01T00:00:00Z\n").unwrap();
        writeln!(events, "{}", serde_json::json!({"seq":i+1,"ts_ms":i,"ts":"2026-11-01T00:00:00Z",
            "kind":"note","wish":"cost","unit":id,"module":format!("m{m}"),"data":{}})).unwrap();
    }
    fs::write(store.join("modules.md"), map).unwrap();
    fs::write(store.join("units.tsv"), units).unwrap();
    fs::write(store.join("events.jsonl"), events).unwrap();
    (store, repo)
}

pub fn commands(repo: &Path) -> Vec<Vec<&str>> {
    let repo = repo.to_str().unwrap();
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
        vec!["schedule", "next", "--timeout", "0"],
    ]
}

pub fn label(args: &[&str]) -> String {
    let len = match args[0] {
        "unit" | "ledger" | "inbox" | "gate" | "standing" | "activity" | "schedule" | "frontier" => 2,
        _ => 1,
    };
    args[..len].join(" ")
}
