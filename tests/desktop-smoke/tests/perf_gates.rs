mod perf_support;
mod release_support;

#[cfg(test)]
mod rules {
    use super::{perf_support::results, release_support::Matrix};
    use serde_json::{json, Value};
    use tempfile::TempDir;

    #[test]
    fn stale_candidate_is_refused_without_cargo_report() {
        let dir = tempfile::tempdir().unwrap();
        let stale = dir.path().join("target/release/chronos.exe");
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, b"stale").unwrap();
        let result = super::release_support::evidence_exe(
            dir.path(), None, super::release_support::candidate_build,
        );
        assert!(result.is_err(), "an unreported stale exe must be refused: {result:?}");
    }

    // AM-2026-12-01-240: the F3 workload was generated at <home>/research, which is the app's own research home.
    // The app refuses to keep a session for a source that overlaps its research home, so the large-data scenario
    // could never find the workspace in the recent list (acd42464 rehearsal run.14Ct8ww0, scenarios.rs:723).
    #[test]
    fn workload_root_stays_outside_the_app_research_home() {
        use super::perf_support::workload;
        let home = tempfile::tempdir().unwrap();
        let work = workload::workload(home.path(), 50, workload::REGRESSION_SEED);
        let research_home = home.path().join("research");
        assert!(
            !work.root.starts_with(&research_home) && !research_home.starts_with(&work.root),
            "the workload {} overlaps the app's research home {}",
            work.root.display(),
            research_home.display(),
        );
    }

    // AM-2026-11-28-232: F3 builds chronos once, before the measured timeline, and hands cargo's reported
    // executable to the tests. A measurement that runs cargo itself shows up in the quiet timeline and voids
    // the run (merge/perf-final-desktop/ea4e3fbb/run.2MFmLmvT). The temp dir is not a cargo tree, so any
    // cargo call fails here.
    #[test]
    fn measurement_uses_the_script_built_exe_without_running_cargo() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("pool");
        let exe = target.join("release/chronos.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"script-built").unwrap();
        let measured = super::perf_support::setup::measured_executable(dir.path(), Some(&exe), Some(&target));
        assert_eq!(
            measured.map(|path| path.canonicalize().unwrap()),
            Ok(exe.canonicalize().unwrap()),
            "the measured exe is the script's cargo-reported chronos.exe, resolved without running cargo",
        );
    }

    #[test]
    fn measurement_refuses_an_exe_outside_the_release_pool() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("pool");
        std::fs::create_dir_all(target.join("release")).unwrap();
        let elsewhere = dir.path().join("chronos.exe");
        std::fs::write(&elsewhere, b"elsewhere").unwrap();
        let measured = super::perf_support::setup::measured_executable(dir.path(), Some(&elsewhere), Some(&target));
        assert!(measured.is_err(), "only chronos.exe under CARGO_TARGET_DIR/release is measured: {measured:?}");
        let missing = super::perf_support::setup::measured_executable(dir.path(), None, Some(&target));
        assert!(missing.is_err(), "AXIOM_PERF_EXE is required: {missing:?}");
    }

    #[test]
    fn readiness_requires_first_frame_then_content_ready() {
        use super::perf_support::setup::ready;
        let input = "{\"t\":\"interactive\",\"since_start_us\":1}\n";
        let first = "{\"t\":\"first_frame\",\"since_start_us\":2}\n";
        let ready_record = "{\"t\":\"content_ready\",\"since_start_us\":3}\n";
        assert!(!ready(input), "interactive alone does not establish content readiness");
        assert!(!ready(&[input, ready_record, first].concat()), "content_ready before first_frame is invalid");
        assert!(ready(&[input, first, ready_record].concat()), "ordered readiness records establish readiness");
    }

    #[test]
    fn watch_failure_names_the_scenario() {
        let result = super::perf_support::setup::check_watch("wishes", || Err("foreground".into()));
        assert_eq!(result, Err("wishes: foreground".into()), "recorded watch violation must fail the scenario");
    }

    #[test]
    fn failed_scenario_leaves_final_evidence_byte_identical() {
        let dir = tempfile::tempdir().unwrap();
        let perf = dir.path().join("perf");
        std::fs::create_dir(&perf).unwrap();
        let raw = perf.join("sample.jsonl");
        let result = perf.join("results.json");
        std::fs::write(&raw, b"committed samples").unwrap();
        std::fs::write(&result, b"committed results").unwrap();
        let outcome = std::panic::catch_unwind(|| super::perf_support::setup::run(&perf, |stage| {
            std::fs::write(stage.join("sample.jsonl"), b"partial samples").unwrap();
            panic!("synthetic scenario failure");
        }));
        assert!(outcome.is_err());
        assert_eq!(std::fs::read(raw).unwrap(), b"committed samples", "failing scenario must not update raw evidence");
        assert_eq!(std::fs::read(result).unwrap(), b"committed results");
    }

    #[test]
    fn baseline_path_is_disjoint_from_the_final_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let path = |phase| super::perf_support::setup::phase_dir(dir.path(), phase);
        let before = path("before");
        let final_path = path("final");
        assert!(!before.starts_with(&final_path) && !final_path.starts_with(&before),
            "baseline and final must never overwrite the same evidence directory");
    }



    fn perf_dir(dir: &TempDir) -> std::path::PathBuf {
        dir.path().join("tests/desktop-smoke/perf")
    }

    fn git(dir: &TempDir, args: &[&str]) -> String {
        let out = axiom::base::proc::cmd("git").current_dir(dir.path()).args(args)
            .stdin(std::process::Stdio::null()).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().into()
    }

    fn load_sample(at: u64, processes: Value) -> Value {
        json!({"utc_ms":at,"system_cpu_pct":12,"app_cpu_pct":3,"plan_b":processes})
    }

    fn fixture() -> (TempDir, Matrix, Value) {
        let matrix = Matrix::from_value(json!({
            "budgets":{"large_rows":300,"frame_p95_ms":8.3,"frame_p99_ms":16.7,"frame_max_ms":33,"event_to_pixel_ms":250,
                "idle_cpu_pct_one_core":0.5,"cold_start_p95_s":2,"idle_private_mib":512,"exe_mib":150,"large_extra_peak_mib":512},
            "capture":{},"layout":{},"gates":{},"global_gates":["idle_cpu","cold_start","memory","exe_size"],
            "views":[{"id":"test","group":"test","opening":"test","panels":[],"actions":[],"states":[],"animated":true,"live":true,"gates":["frame","event_to_pixel"]}]
        })).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let perf = perf_dir(&dir);
        std::fs::create_dir_all(&perf).unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["config", "user.email", "fixture@example.invalid"]);
        git(&dir, &["config", "user.name", "F3 fixture"]);
        git(&dir, &["config", "core.autocrlf", "false"]);
        git(&dir, &["commit", "-qm", "base", "--allow-empty"]);
        let head = git(&dir, &["rev-parse", "HEAD"]);
        let workload = json!({"rows":300,"seed":42,"sha256":"a".repeat(64),
            "head":head,"drawn_at":"2026-01-01T00:00:00.000Z","source_id":"current"});
        std::fs::write(perf.join("workload.json"), workload.to_string()).unwrap();
        git(&dir, &["add", "tests/desktop-smoke/perf/workload.json"]);
        git(&dir, &["commit", "-qm", "workload"]);
        let commit = git(&dir, &["rev-parse", "HEAD"]);
        let load = results::write_raw(&perf, "final", "fixture.load.jsonl",
            &[load_sample(1000, json!([])), load_sample(2000, json!([]))]);
        let frame = json!({"t":"frame","start_us":1,"cost_us":1000,"interval_us":1000});
        let event = json!({"t":"event","seq":1,"at_us":10});
        let pixel = json!({"t":"pixel","seq":1,"latency_us":1000});
        let interactive = json!({"t":"interactive","since_start_us":200});
        let log = format!("{frame}\n{frame}\n{event}\n{pixel}\n{interactive}\n");
        let log_path = "raw/final/logs/test.jsonl";
        std::fs::create_dir_all(perf.join("raw/final/logs")).unwrap();
        std::fs::write(perf.join(log_path), &log).unwrap();
        std::fs::write(perf.join("raw/final/logs/test.drops"), "0\n").unwrap();
        use sha2::{Digest, Sha256};
        let log_ref = json!({"path":log_path,"sha256":format!("{:x}",Sha256::digest(log)),
            "dropped":0,"drops_sha256":format!("{:x}",Sha256::digest(b"0\n"))});
        let mut measurements = Vec::new();
        for (gate, view, v) in [
            ("frame", "test", 1.0),
            ("event_to_pixel", "test", 1.0),
            ("idle_cpu", "*", 0.1),
            ("cold_start", "*", 1.0),
            ("memory", "*", 1.0),
            ("exe_size", "*", 1.0),
            ("large_data", "*", 1.0),
        ] {
            let raw_samples = match gate {
                "frame" => vec![frame.clone(), frame.clone()],
                "event_to_pixel" => vec![json!({"seq":1,"at_us":10,"latency_us":1000})],
                "cold_start" => vec![json!({"value":v,"since_start_us":200})],
                _ => vec![json!(v), json!(v)],
            };
            let raw = results::write_raw(
                &perf,
                "final",
                &format!("{gate}.jsonl"),
                &raw_samples,
            );
            let mut m = results::measurement(
                gate,
                view,
                "synthetic",
                &raw,
                &vec![v; raw_samples.len()],
                Some(v),
                &matrix.budgets,
            );
            m["samples_sha256"] = json!(super::perf_support::retention::hash(&std::fs::read(perf.join(&raw)).unwrap()));
            m["load_sha256"] = json!(super::perf_support::retention::hash(&std::fs::read(perf.join(&load)).unwrap()));
            m["load"] = json!(load);
            m["start_ms"] = json!(1000);
            m["end_ms"] = json!(2000);
            m["logs"] = json!([log_ref]);
            measurements.push(m);
        }
        let doc = json!({"source_id":"current","commit":commit,"phase":"final","dropped_records":0,"machine":{"gpu":"test","refresh_hz":60,"dpi":100},"measurements":measurements,"workload":workload});
        (dir, matrix, doc)
    }

    fn check(dir: &TempDir, matrix: &Matrix, doc: &Value) -> Vec<String> {
        results::write_results(&perf_dir(dir), doc);
        results::validate(dir.path(), &perf_dir(dir), "final", matrix, "current")
    }

    #[test]
    fn plan_covers_every_required_gate() {
        let matrix = super::release_support::load_matrix();
        let plan = super::perf_support::plan::view_plan(&matrix);
        let missing: Vec<_> = results::required_gates(&matrix)
            .into_iter()
            .filter(|(_, view)| *view != "*")
            .filter(|(g, v)| !plan.iter().any(|(gate, view, _)| (gate, view) == (g, v)))
            .collect();
        assert!(missing.is_empty(), "missing gate/view pairs ({}): {missing:?}", missing.len());
    }

    #[test]
    fn missing_workload_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc.as_object_mut().unwrap().remove("workload");
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("missing workload")),
            "missing workload must be refused");
    }

    #[test]
    fn wrong_workload_rows_fail() {
        let (dir, matrix, mut doc) = fixture();
        doc["workload"]["rows"] = json!(299);
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("workload rows")),
            "wrong workload row count must be refused");
    }

    #[test]
    fn burned_workload_seeds_fail() {
        let (dir, matrix, mut doc) = fixture();
        for seed in [0, 1, 7919] {
            doc["workload"]["seed"] = json!(seed);
            assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("workload seed")),
                "burned workload seed {seed} must be refused");
        }
    }

    #[test]
    fn different_workload_sha_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["workload"]["sha256"] = json!("f".repeat(64));
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("workload sha256")),
            "workload sha256 must match the record");
    }

    #[test]
    fn workload_must_be_tracked_at_measured_commit() {
        let (dir, matrix, mut doc) = fixture();
        doc["commit"] = doc["workload"]["head"].clone();
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("tracked byte for byte")),
            "matching working-tree workload must exist at the measured commit");
    }

    #[test]
    fn missing_load_file_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["measurements"][0]["load"] = json!("raw/final/missing.load.jsonl");
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("invalid load")),
            "a missing load file must be refused");
    }

    #[test]
    fn load_gap_over_two_seconds_fails() {
        let (dir, matrix, mut doc) = fixture();
        let m = &mut doc["measurements"][0];
        m["start_ms"] = json!(1000);
        m["end_ms"] = json!(3001);
        m["load"] = json!(results::write_raw(&perf_dir(&dir), "final", "gap.load.jsonl",
            &[load_sample(1000, json!([])), load_sample(3001, json!([]))]));
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("load gap")),
            "a 2001 ms load gap must be refused");
    }

    #[test]
    fn overlapping_plan_b_process_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["measurements"][0]["load"] = json!(results::write_raw(
            &perf_dir(&dir), "final", "busy.load.jsonl",
            &[load_sample(1000, json!([{"name":"cargo.exe","pid":41}])), load_sample(2000, json!([]))]));
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("Plan B process")),
            "a Plan B process in the window must be refused");
    }

    #[test]
    fn dropped_app_record_voids_the_run() {
        let (dir, matrix, mut doc) = fixture();
        let sidecar = "raw/final/logs/test.drops";
        std::fs::write(perf_dir(&dir).join(sidecar), "1\n").unwrap();
        for measurement in doc["measurements"].as_array_mut().unwrap() {
            measurement["logs"][0]["dropped"] = json!(1);
        }
        doc["dropped_records"] = json!(1);
        let problems = check(&dir, &matrix, &doc);
        assert!(
            problems.iter().any(|p| p.contains("void: run dropped 1"))
                && problems.iter().any(|p| p.contains("void: app log dropped 1")),
            "{problems:?}"
        );
    }

    #[test]
    fn missing_drop_counter_refuses_evidence() {
        let (dir, matrix, doc) = fixture();
        std::fs::remove_file(perf_dir(&dir).join("raw/final/logs/test.drops")).unwrap();
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("missing or invalid app drop counter")));
    }

    #[test]
    fn missing_app_log_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["measurements"][0]["logs"][0]["path"] = json!("raw/final/logs/missing.jsonl");
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("app log")),
            "a missing app log must be refused");
    }

    #[test]
    fn a_raw_sample_must_appear_in_its_app_log() {
        let (dir, matrix, mut doc) = fixture();
        let absent = json!({"t":"frame","start_us":100,"cost_us":1000,"interval_us":1000});
        doc["measurements"][0]["samples"] = json!(results::write_raw(
            &perf_dir(&dir), "final", "wrong.jsonl", &[absent.clone(), absent]));
        assert!(check(&dir, &matrix, &doc).iter().any(|p| p.contains("sample missing from app log")),
            "valid-looking raw frame samples need matching source records");
    }


    #[test]
    fn clean_results_accepted() {
        let (dir, matrix, doc) = fixture();
        assert!(check(&dir, &matrix, &doc).is_empty());
    }
    #[test]
    fn missing_measurement_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["measurements"].as_array_mut().unwrap().remove(0);
        assert!(!check(&dir, &matrix, &doc).is_empty());
    }
    #[test]
    fn over_budget_value_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["measurements"][1]["value"] = json!(251);
        assert!(!check(&dir, &matrix, &doc).is_empty());
    }
    #[test]
    fn dropped_sample_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["measurements"][0]["n"] = json!(3);
        assert!(!check(&dir, &matrix, &doc).is_empty());
    }
    #[test]
    fn changed_budget_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["measurements"][0]["budget"] = json!(1000);
        assert!(!check(&dir, &matrix, &doc).is_empty());
    }
    #[test]
    fn old_source_id_fails() {
        let (dir, matrix, mut doc) = fixture();
        doc["source_id"] = json!("old");
        assert!(!check(&dir, &matrix, &doc).is_empty());
    }
}

#[cfg(test)]
mod evidence {
    use super::{perf_support::results, release_support};

    #[test]
    #[ignore = "This test remains ignored in 3.0.0. AM-2026-12-03-266 assigns the final performance run to capture-harness-3-1 for 3.1."]
    fn final_perf_passes_for_every_gate() {
        let repo = release_support::repo();
        let source_id = release_support::source_id(&repo).expect("current source_id");
        let matrix = release_support::load_matrix();
        let problems = results::validate(
            &repo,
            &repo.join("tests/desktop-smoke/perf"),
            "final",
            &matrix,
            &source_id,
        );
        assert!(
            problems.is_empty(),
            "performance evidence problems: {problems:#?}"
        );
    }
}

mod heldout {
    use super::{perf_support::workload_record, release_support};
    use std::path::PathBuf;

    #[test]
    #[ignore]
    fn record_workload() {
        let repo = release_support::repo();
        let seed = std::env::var("AXIOM_PERF_HELDOUT_SEED")
            .expect("AXIOM_PERF_HELDOUT_SEED is required").parse().expect("seed must be u64");
        let output = std::env::var_os("AXIOM_PERF_RECORD_COPY").map(PathBuf::from)
            .unwrap_or_else(|| repo.join(workload_record::PERF).join("workload.json"));
        let supersedes = std::env::var("AXIOM_PERF_SUPERSEDES").ok();
        workload_record::record(&repo, &output, seed, supersedes.as_deref())
            .unwrap_or_else(|error| panic!("{error}"));
    }
}
