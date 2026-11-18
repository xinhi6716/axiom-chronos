use axiom::orch::{self, Begin};
use serde_json::json;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

static LOG: Mutex<()> = Mutex::new(());

fn root() -> PathBuf {
    let root = PathBuf::from(std::env::var_os("P3_WORK").expect("run tools/investigate/p3.py"));
    assert!(
        root.join("disposable-p3").is_file(),
        "requires a disposable runner directory"
    );
    root
}

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "coordination deadline: {}",
            path.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn record(root: &Path, call: &str, state: &str, result: &str) {
    let _guard = LOG.lock().unwrap();
    #[cfg(target_os = "linux")]
    let tid = unsafe { libc::syscall(libc::SYS_gettid) as u64 };
    #[cfg(not(target_os = "linux"))]
    let tid = 0u64;
    let row = json!({"thread":thread::current().name(), "rust_thread":format!("{:?}", thread::current().id()),
        "tid":tid, "call":call, "state":state, "result":result, "ts":axiom::base::now_iso()});
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("calls.jsonl"))
        .unwrap();
    writeln!(file, "{row}").unwrap();
    file.sync_all().unwrap();
}

fn begin(store: &Path, repo: &Path, unit: &str) -> String {
    match orch::begin_unit(store, unit, "sol", repo, false).expect("fixture begin must run") {
        Begin::Run { attempt_id, .. } => attempt_id,
        Begin::Reused => panic!("fixture must not reuse"),
    }
}

#[test]
#[ignore = "manual fault injection; use tools/investigate/p3.py with a read-only source store"]
fn p3_manual() {
    let root = root();
    #[cfg(target_os = "linux")]
    unsafe {
        assert_eq!(
            libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY, 0, 0, 0),
            0
        );
    }
    let store = root.join("home/orchestrate/store");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let mut units = fs::read_to_string(store.join("units.tsv")).unwrap();
    if !units.ends_with('\n') {
        units.push('\n');
    }
    for i in 0..17 {
        let unit = format!("p3-u{i}");
        let brief = store.join(format!("briefs/{unit}.md"));
        let track = if i >= 12 {
            "p3-fix".to_owned()
        } else {
            format!("p3-track{i}")
        };
        fs::write(
            &brief,
            format!("GOAL reproduction\nRISK trivial\nSCOPE p3/f{i}.txt\nVERIFY echo ok\n"),
        )
        .unwrap();
        units.push_str(&format!(
            "{unit}\t{track}\tpending\t\t\t\t{}\n",
            brief.display()
        ));
        fs::write(
            store.join(format!("reports/{unit}.evidence.tsv")),
            "kind\tcommand\texit_code\tcommit\tts\nrun\tgpt-worker\t0\t\t1\n",
        )
        .unwrap();
        if i >= 12 {
            use axiom::codex::routing::{self, Effort, Risk, RoutingSnapshot, Rule, Tier};
            routing::write_snapshot(
                &store,
                &RoutingSnapshot {
                    unit,
                    attempt_id: "fixture".into(),
                    role: "sol".into(),
                    tier: Some(Tier::Terra),
                    effort: Some(Effort::Medium),
                    risk: Some(Risk::Trivial),
                    model: "fake-worker".into(),
                    rule: Rule::RiskRubric,
                    reason: "P3 fake route metadata, no model launch".into(),
                    settings_version: None,
                },
            )
            .unwrap();
        }
    }
    fs::write(store.join("units.tsv"), units).unwrap();
    let mut attempts = Vec::new();
    for i in 6..12 {
        attempts.push(begin(&store, &repo, &format!("p3-u{i}")));
    }
    fs::write(store.join("reports/p3-u11.evidence.tsv"),
        "kind\tcommand\texit_code\tcommit\tts\nrun\tgpt-worker\t0\t\t1\nverify\techo ok\t0\ttree:p3\t2\nreview\tclaude-review\t0\ttree:p3\t3\n").unwrap();
    assert_eq!(
        orch::derive_state(&orch::evidence(&store, "p3-u11").unwrap(), false),
        "verified"
    );
    fs::write(root.join("ready"), "ready").unwrap();
    wait_for(&root.join("go"));
    let injection = std::env::var("P3_INJECTION").unwrap();
    let mut jobs = Vec::new();
    for i in 0..16 {
        let call = if i == 0 && injection == "events" {
            "release_claim"
        } else if i <= 5 {
            "begin"
        } else if i <= 10 {
            "finish"
        } else {
            "unit add --fixes"
        };
        let name = format!("p3-{i:02}");
        jobs.push({
            let (root, store, repo, attempts) =
                (root.clone(), store.clone(), repo.clone(), attempts.clone());
            thread::Builder::new()
                .name(name.clone())
                .spawn(move || {
                    let _scope = orch::call_scope(&format!("{name} {call}"));
                    record(&root, call, "enter", "");
                    let result = match call {
                        "release_claim" => orch::release_claim(&store, "p3-u11", &attempts[5])
                            .map(|_| "released".into()),
                        "begin" => {
                            orch::begin_unit(&store, &format!("p3-u{i}"), "sol", &repo, false)
                                .map(|_| "begun".into())
                        }
                        "finish" => orch::finish_unit(
                            &store,
                            &format!("p3-u{i}"),
                            &attempts[i - 6],
                            &repo,
                            "sol",
                            "fake-worker",
                            &json!({"status":"failed", "final_message":"P3 fixture"}),
                        )
                        .map(|_| "finished".into()),
                        _ => {
                            let parent = i + 1;
                            let brief = store.join(format!("briefs/p3-u{parent}.md"));
                            let out = orch::run(
                                &store,
                                &[
                                    "unit".into(),
                                    "add".into(),
                                    format!("p3-fix{i}"),
                                    "--track".into(),
                                    "p3-fix".into(),
                                    "--brief".into(),
                                    brief.to_string_lossy().into(),
                                    "--fixes".into(),
                                    format!("p3-u{parent}"),
                                ],
                                true,
                                false,
                            );
                            if out.exit_code == 0 {
                                Ok("added".into())
                            } else {
                                Err(axiom::base::Failure::new("cli", out.stderr))
                            }
                        }
                    };
                    let text: String =
                        result.unwrap_or_else(|e| format!("ERROR {}: {}", e.kind, e.message));
                    record(&root, call, "exit", &text);
                })
                .unwrap()
        });
        if i == 0 && injection == "slow_git" {
            wait_for(&root.join("git-entered"));
        }
        if i == 0 && injection == "events" {
            let start = Instant::now();
            while store.join("checkpoints/p3-u11.json").exists()
                || !fs::read_to_string(store.join(".orch.lock"))
                    .unwrap_or_default()
                    .contains("p3-00 release_claim")
            {
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "release never held store lock"
                );
                thread::sleep(Duration::from_millis(5));
            }
        }
    }
    fs::write(root.join("loaded"), "16").unwrap();
    for job in jobs {
        job.join().unwrap();
    }
    fs::write(root.join("done"), "done").unwrap();
}

#[test]
#[ignore = "foreign events.lock holder owned by the P3 watchdog"]
fn p3_events_holder() {
    let root = root();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(root.join("home/orchestrate/store/events.lock"))
        .unwrap();
    file.lock().unwrap();
    fs::write(
        root.join("events-held"),
        format!(
            "pid={} started={}\n",
            std::process::id(),
            axiom::base::now_iso()
        ),
    )
    .unwrap();
    wait_for(&root.join("events-release"));
    drop(file);
}
