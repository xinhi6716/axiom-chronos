use axiom::base;

#[path = "../common/mod.rs"]
mod common;
#[path = "../../src/orch/lifecycle/core/command_cost_fixture.rs"]
mod command_cost_fixture;

pub fn p95_on_150_units(accept_only: bool) {
    use axiom::orch;
    use command_cost_fixture::{accept_receipts, commands, generate, label, UNITS};
    use std::{collections::{BTreeMap, BTreeSet}, io::Write, process::Command, time::{Duration, Instant}};
    const SAMPLES: usize = 30;
    let mut timings = BTreeMap::<String, Vec<Duration>>::new();
    let mut failures = Vec::new();
    let samples: Vec<_> = (0..SAMPLES).map(|_| {
        let temp = tempfile::tempdir().unwrap();
        let fixture = generate(temp.path());
        assert_eq!(orch::read_units(&fixture.store).unwrap().len(), UNITS);
        if accept_only {
            accept_receipts(&fixture);
        }
        (temp, fixture)
    }).collect();
    let distinct = |part: fn(&command_cost_fixture::Fixture) -> &std::path::Path| {
        samples.iter().map(|(_, fixture)| part(fixture)).collect::<BTreeSet<_>>().len()
    };
    assert_eq!((distinct(|f| &f.repo), distinct(|f| &f.store)), (SAMPLES, SAMPLES),
        "each sample must time its commands on its own fresh fixture and store");
    for (sample, (temp, fixture)) in (1..=SAMPLES).zip(&samples) {
        let home = temp.path().join("home");
        for args in commands(fixture) {
            let is_accept = args[0] == "accept";
            if is_accept && !accept_only {
                continue;
            }
            let mut cli = Command::new(env!("CARGO_BIN_EXE_axiom"));
            common::set_home(&mut cli, &home).current_dir(&fixture.repo)
                .env_remove("ORCH_STORE").args(["orch", "--store"]).arg(&fixture.store).arg("--json").args(&args);
            let start = Instant::now();
            let out = cli.output().unwrap();
            let elapsed = start.elapsed();
            let name = label(&args);
            if !out.status.success() {
                failures.push(format!("{name} sample {sample}: {} {} ({elapsed:?})", out.status, String::from_utf8_lossy(&out.stderr)));
            }
            if is_accept == accept_only {
                timings.entry(name).or_default().push(elapsed);
            }
            if is_accept {
                break;
            }
        }
    }
    drop(samples);
    assert_eq!(timings.len(), if accept_only { 1 } else { 40 });
    for (command, mut samples) in timings {
        let raw: Vec<_> = samples.iter().map(Duration::as_micros).collect();
        samples.sort_unstable();
        assert_eq!(samples.len(), SAMPLES, "{command} must retain every sample");
        let percentile = |p: usize| samples[(p * SAMPLES).div_ceil(100) - 1];
        let max = *samples.last().unwrap();
        writeln!(std::io::stderr().lock(), "A11 {command} n={SAMPLES} p50={:?} p95={:?} p99={:?} max={max:?} samples_us={raw:?}",
            percentile(50), percentile(95), percentile(99)).unwrap();
        if percentile(95) >= Duration::from_secs(2) || max > Duration::from_secs(60) {
            failures.push(format!("{command}: p95 {:?}, maximum {max:?}", percentile(95)));
        }
    }
    assert!(failures.is_empty(), "150-unit commands must succeed with p95 < 2 seconds and maximum <= 60 seconds:\n{}", failures.join("\n"));
}
