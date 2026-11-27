//! Manual performance runners are orchestrated by F3 f3-run.sh.
#![cfg(windows)]
#![allow(dead_code)]
mod perf_support;
mod release_support;
#[path = "perf_support/scenarios.rs"]
mod scenarios;
#[path = "perf_support/win.rs"]
mod win;

#[test]
#[ignore]
fn measure_before() {
    scenarios::measure("before");
}
#[test]
#[ignore]
fn measure_final() {
    scenarios::measure("final");
}

/// Frame time while the launch and a write's traversal play, in an isolated real-app run.
#[test]
#[ignore]
fn launch_and_traversal_stay_inside_the_frame_budget_while_they_play() {
    for m in scenarios::motion() {
        println!("{m}");
    }
}

mod pilot {
    #[test]
    #[ignore]
    fn running_app_emits_interactive_and_event_records() {
        super::scenarios::pilot();
    }
}

mod harness {
    use super::{perf_support::results, scenarios, win};
    use serde_json::json;
    use std::time::{Duration, Instant};
    #[test]
    fn motion_records_are_parsed_and_malformed_ones_rejected() {
        let log = scenarios::parse("{\"t\":\"motion\",\"name\":\"launch\",\"at_us\":5}
", false).unwrap();
        assert_eq!(log.motions.len(), 1);
        assert!(scenarios::parse("{\"t\":\"motion\",\"name\":\"launch\"}
", false).is_err());
    }
    fn frame(start_us: u64, cost_us: u64, motions: &[&str]) -> String {
        let mut v = json!({"t":"frame","start_us":start_us,"cost_us":cost_us,"interval_us":16_000});
        if !motions.is_empty() { v["motions"] = json!(motions); }
        format!("{v}
")
    }
    #[test]
    fn the_motion_window_is_its_played_frames_and_a_slow_first_frame_fails() {
        let budgets = super::release_support::load_matrix().budgets;
        let log_with = |first_cost: u64| {
            let mut text = frame(1_000_000, 50_000, &[]);
            text += &frame(1_016_000, first_cost, &["launch"]);
            for i in 0..70u64 { text += &frame(1_032_000 + i * 16_000, 3_000, &["launch"]); }
            text += &frame(3_000_000, 60_000, &[]);
            text += &frame(3_016_000, 3_000, &["write"]);
            scenarios::parse(&text, false).unwrap()
        };
        let log = log_with(40_000);
        let launch = scenarios::played(&log, "launch", 0);
        assert_eq!(launch.len(), 71, "the launch window is its 71 played frames, no frame before or after");
        assert_eq!(launch[0]["cost_us"], 40_000, "it starts at the first played frame");
        let costs: Vec<f64> = launch.iter().map(|v| v["cost_us"].as_f64().unwrap() / 1000.0).collect();
        let m = results::measurement("frame", "run", "launch", "raw", &costs, None, &budgets);
        assert_eq!(m["result"], "fail", "a first played frame of 40 ms fails the launch: {m}");
        let quiet = scenarios::played(&log_with(3_000), "launch", 0);
        let costs: Vec<f64> = quiet.iter().map(|v| v["cost_us"].as_f64().unwrap() / 1000.0).collect();
        let m = results::measurement("frame", "run", "launch", "raw", &costs, None, &budgets);
        assert_eq!(m["result"], "pass", "the 60 ms frame after the last played one is not sampled: {m}");
        assert_eq!(scenarios::played(&log, "write", 0).len(), 1);
        assert!(scenarios::played(&log, "launch", 1_200_000).len() < 71, "frames before `after` are left out");
    }
    #[test]
    fn a_motion_plays_through_only_with_enough_frames_over_its_whole_duration() {
        let frames = |n: u64, step_us: u64| -> Vec<serde_json::Value> {
            (0..n).map(|i| json!({"start_us": 1_000_000 + i * step_us, "cost_us": 1, "interval_us": step_us})).collect()
        };
        let second = Duration::from_secs(1);
        assert!(scenarios::plays_through(&frames(31, 33_333), second).is_ok(), "30 fps through the whole second");
        assert!(scenarios::plays_through(&frames(15, 70_000), second).unwrap_err().contains("did not play"), "too few frames");
        assert!(scenarios::plays_through(&frames(25, 20_000), second).unwrap_err().contains("cut short"), "half the second");
        assert!(scenarios::plays_through(&frames(61, 33_333), second).unwrap_err().contains("longer"), "two seconds of a one-second motion");
    }
    #[test]
    fn a_malformed_motion_tag_on_a_frame_is_rejected() {
        assert!(scenarios::parse("{\"t\":\"frame\",\"start_us\":1,\"cost_us\":1,\"interval_us\":1,\"motions\":\"launch\"}
", false).is_err());
    }
    #[test]
    fn parses_perf_records_and_pairs_by_sequence() {
        let text = concat!(
            "{\"t\":\"interactive\",\"since_start_us\":42}\n",
            "{\"t\":\"frame\",\"start_us\":2,\"cost_us\":3,\"interval_us\":4}\n",
            "{\"t\":\"event\",\"seq\":7,\"at_us\":8}\n",
            "{\"t\":\"pixel\",\"seq\":7,\"latency_us\":9}\n"
        );
        let log = scenarios::parse(text, true).unwrap();
        assert_eq!(log.interactive, Some(42));
        assert_eq!(log.frames.len(), 1);
        assert_eq!(log.events.len(), 1);
        assert_eq!(log.pixels.len(), 1);
        assert_eq!(scenarios::pairs(&log).unwrap()[0]["latency_us"], 9);
    }
    #[test]
    fn missing_interactive_is_an_error() {
        assert!(scenarios::parse("{\"t\":\"first_frame\"}\n", true).is_err());
    }
    #[test]
    fn unpaired_event_is_an_error() {
        let log = scenarios::parse("{\"t\":\"event\",\"seq\":1,\"at_us\":2}\n", false).unwrap();
        assert!(scenarios::pairs(&log).is_err());
    }
    #[test]
    fn source_tags_keep_overlapping_sequences_separate() {
        let text = concat!(
            "{\"t\":\"event\",\"seq\":1,\"at_us\":10}\n",
            "{\"t\":\"event\",\"source\":\"chat\",\"seq\":1,\"at_us\":20}\n",
            "{\"t\":\"pixel\",\"seq\":1,\"latency_us\":4}\n",
            "{\"t\":\"pixel\",\"source\":\"chat\",\"seq\":1,\"latency_us\":5}\n",
        );
        let log = scenarios::parse(text, false).unwrap();
        let pairs = scenarios::pairs(&log).unwrap();
        assert_eq!(pairs, vec![
            json!({"seq":1,"at_us":10,"latency_us":4}),
            json!({"source":"chat","seq":1,"at_us":20,"latency_us":5}),
        ]);
        let wrong_pixel = text.replace("\"chat\",\"seq\":1,\"latency_us\"", "\"plaza\",\"seq\":1,\"latency_us\"");
        assert!(scenarios::pairs(&scenarios::parse(&wrong_pixel, false).unwrap()).is_err());
    }
    #[test]
    fn busy_process_cpu_percent_is_sane() {
        let h = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() };
        let start = win::cpu_ticks(h);
        let wall = Instant::now();
        let mut n = 0u64;
        while wall.elapsed() < Duration::from_secs(1) {
            n = std::hint::black_box(n.wrapping_add(1));
        }
        std::hint::black_box(n);
        let pct = win::cpu_percent(start, win::cpu_ticks(h), wall.elapsed());
        assert!(pct > 20.0 && pct < 400.0, "busy spin cpu: {pct}");
    }
    #[test]
    fn measurement_uses_nearest_rank_percentiles() {
        let m = results::measurement(
            "frame",
            "run",
            "known",
            "raw",
            &[4.0, 1.0, 3.0, 2.0],
            None,
            &json!({"frame_p95_ms":4,"frame_p99_ms":4,"frame_max_ms":4}),
        );
        assert_eq!(m["p95"], 4.0);
        assert_eq!(m["p99"], 4.0);
        assert_eq!(m["n"], 4);
        assert_eq!(m["result"], "pass");
    }
    #[test]
    fn live_fixture_is_discovered_at_the_event_store() {
        let home = tempfile::tempdir().unwrap();
        let store = scenarios::seed_run(home.path());
        let snapshot = axiom::app::snapshot(home.path());
        assert_eq!(snapshot.wishes.len(), 1);
        assert_eq!(snapshot.wishes[0].store.as_deref(), Some(store.as_path()));
        assert_eq!(snapshot.wishes[0].runs.len(), 1);
        let event =
            axiom::orch::events::append_event(&store, "heartbeat", None, None, json!({})).unwrap();
        assert_eq!(event.seq, 1);
        let mut state = axiom::desktop::demo::state();
        let memory_home = tempfile::tempdir().unwrap();
        scenarios::seed_view(memory_home.path(), "memory");
        axiom::desktop::model::smoke_read(memory_home.path(), &mut state).unwrap();
        assert!(state.memory.iter().any(|entry| entry.title.starts_with("Memory fixture ")),
            "real projection sees seeded memory");
        let paper_home = tempfile::tempdir().unwrap();
        let paper = scenarios::seed_view(paper_home.path(), "paper.progress");
        assert!(paper.join("research/paper/passes/1-astra/pass-record.json").is_file());
        let plaza_home = tempfile::tempdir().unwrap();
        scenarios::seed_view(plaza_home.path(), "plaza");
        assert!(plaza_home.path().join("desktop/modes/aliases.json").is_file());
    }
}
