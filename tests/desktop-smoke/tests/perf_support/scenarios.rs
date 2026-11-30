#[path = "../isolation_support/mod.rs"]
mod isolation;
#[path = "app.rs"]
mod app;
#[path = "fixtures.rs"]
mod fixtures;
#[path = "session_feed.rs"]
mod session_feed;
use app::{archive_dir, release_executable, App};
use session_feed::SessionFeed;
use crate::{
    perf_support::{plan, results, retention, setup, workload, workload_record},
    release_support, win,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Log {
    pub interactive: Option<u64>,
    pub frames: Vec<Value>,
    pub events: Vec<Value>,
    pub pixels: Vec<Value>,
    pub motions: Vec<Value>,
}
pub fn parse(text: &str, require_interactive: bool) -> Result<Log, String> {
    let mut log = Log::default();
    for line in text.split_inclusive('\n') {
        if !line.ends_with('\n') {
            break;
        }
        let v: Value =
            serde_json::from_str(line).map_err(|e| format!("invalid perf JSONL: {e}"))?;
        match v["t"].as_str() {
            Some("interactive") => {
                let n = v["since_start_us"].as_u64().ok_or("invalid interactive")?;
                if log.interactive.replace(n).is_some() {
                    return Err("duplicate interactive".into());
                }
            }
            Some("frame") => {
                for k in ["start_us", "cost_us", "interval_us"] {
                    if v[k].as_u64().is_none() {
                        return Err(format!("invalid frame {k}"));
                    }
                }
                if let Some(m) = v.get("motions") {
                    if !m.as_array().is_some_and(|m| !m.is_empty() && m.iter().all(Value::is_string)) {
                        return Err("invalid frame motions".into());
                    }
                }
                log.frames.push(v);
            }
            Some("event") => {
                if event_key(&v).is_none() || v["at_us"].as_u64().is_none() {
                    return Err("invalid event".into());
                }
                log.events.push(v);
            }
            Some("motion") => {
                if v["name"].as_str().is_none() || v["at_us"].as_u64().is_none() {
                    return Err("invalid motion".into());
                }
                log.motions.push(v);
            }
            Some("pixel") => {
                if event_key(&v).is_none() || v["latency_us"].as_u64().is_none() {
                    return Err("invalid pixel".into());
                }
                log.pixels.push(v);
            }
            _ => {}
        }
    }
    if require_interactive && log.interactive.is_none() {
        return Err("missing interactive record".into());
    }
    Ok(log)
}
fn event_key(v: &Value) -> Option<(Option<&str>, u64)> {
    let source = match v.get("source") {
        Some(value) => Some(plan::event_source(value.as_str()?)?),
        None => None,
    };
    Some((source, v["seq"].as_u64()?))
}
pub fn pairs(log: &Log) -> Result<Vec<Value>, String> {
    let mut pixels = BTreeMap::new();
    for p in &log.pixels {
        let key = event_key(p).ok_or("invalid pixel")?;
        if pixels.insert(key, p).is_some() {
            return Err(format!("duplicate pixel {key:?}"));
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for e in &log.events {
        let key = event_key(e).ok_or("invalid event")?;
        if !seen.insert(key) {
            return Err(format!("duplicate event {key:?}"));
        }
        let p = pixels
            .get(&key)
            .ok_or_else(|| format!("unpaired event {key:?}"))?;
        let (source, seq) = key;
        let mut pair = json!({"seq":seq,"at_us":e["at_us"],"latency_us":p["latency_us"]});
        if let Some(source) = source {
            pair["source"] = json!(source);
        }
        out.push(pair);
    }
    Ok(out)
}
fn read(path: &Path, require: bool) -> Result<Log, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text, require),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => parse("", require),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}
fn display(shown: &isolation::Shown) -> String {
    win::display_device(shown.hwnd)
}
fn same_display(shown: &isolation::Shown, expected: &str) {
    let actual = display(shown);
    assert_eq!(
        actual, expected,
        "scenario window is on a different display"
    );
}
const WISH: &str = "w-1234567890123-abcdef";
fn write(path: &Path, data: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
pub(super) fn seed_run(home: &Path) -> PathBuf {
    let store = home.join("orchestrate/proj").join(WISH);
    fs::create_dir_all(&store).unwrap();
    fs::create_dir_all(home.join("project")).unwrap();
    write(
        &home.join("goals/s1.json"),
        &json!({"wish":"Performance run","wish_id":WISH,"project":"proj","status":"active","cwd":home.join("project")})
            .to_string(),
    );
    write(
        &home.join("logs/20261109-100000-wish.jsonl"),
        &format!(
            "{}\n",
            json!({"type":"system","subtype":"init","session_id":"s1"})
        ),
    );
    store
}
fn append(store: &Path, count: usize) -> BTreeSet<u64> {
    (0..count).map(|_| {
        axiom::orch::events::append_event(store, "heartbeat", None, None, json!({}))
            .expect("append live run event").seq
    }).collect()
}
fn wait_events(app: &mut App, expected: &BTreeSet<u64>, timeout: Duration, target: &str) -> Vec<Value> {
    let deadline = Instant::now() + timeout;
    let source = plan::event_source(target);
    loop {
        let mut log = read(&app.log, false).unwrap();
        let wanted = |v: &Value| {
            event_key(v).is_some_and(|(origin, seq)| origin == source && expected.contains(&seq))
        };
        log.events.retain(wanted);
        log.pixels.retain(wanted);
        if log.events.len() == expected.len() {
            if let Ok(p) = pairs(&log) {
                if p.len() == expected.len() {
                    return p;
                }
            }
        }
        app.check();
        if Instant::now() >= deadline && log.events.is_empty() {
            panic!("no event records for {target}");
        }
        assert!(
            Instant::now() < deadline,
            "missing event/pixel pairs for {target}: events={}, pixels={}; {}",
            log.events.len(),
            log.pixels.len(),
            pairs(&log).err().unwrap_or_default()
        );
        thread::sleep(Duration::from_millis(100));
    }
}
pub fn pilot() {
    let exe = release_executable();
    let home = release_support::isolated_home();
    let store = seed_run(home.path());
    let mut app = App::start(&exe, home.path(), "run", "pilot");
    app.ready(true);
    let expected = append(&store, 5);
    let p = wait_events(&mut app, &expected, Duration::from_secs(20), "run");
    let log = read(&app.log, false).unwrap();
    assert!(!log.frames.is_empty(), "no frame records");
    assert!(p.len() >= 5);
    app.finish();
}
fn seed_wishes(home: &Path) {
    for n in 0..2000 {
        let session = format!("s{n}");
        let wish = format!("w-{n:013}-abcdef");
        write(&home.join("goals").join(format!("{session}.json")), &json!({"wish":format!("Performance wish {n}"),"wish_id":wish,"project":"proj","status":"active"}).to_string());
        write(
            &home
                .join("logs")
                .join(format!("20261109-100000-wish-{n}.jsonl")),
            &format!(
                "{}\n",
                json!({"type":"system","subtype":"init","session_id":session})
            ),
        );
    }
    assert_eq!(
        axiom::app::snapshot(home).wishes.len(),
        2000,
        "seed did not produce 2000 wishes"
    );
}
fn research_session(home: &Path, root: PathBuf) {
    axiom::research_workspace::session::save(
        &home.join("research"),
        &axiom::research_workspace::session::SessionPrefs {
            last: Some(axiom::research_workspace::session::ResearchRef { root, store: None }),
            ..Default::default()
        },
    ).unwrap();
}

pub(super) fn seed_view(home: &Path, target: &str) -> PathBuf {
    if target == "wishes" {
        seed_wishes(home);
        let store = home.join("orchestrate/proj/w-0000000000000-abcdef");
        fs::create_dir_all(&store).unwrap();
        return store;
    }
    let store = seed_run(home);
    write(&store.join("astra/council-events.jsonl"),
        &format!("{}\n", json!({"type":"council","subtype":"turn_start","member":"astra","phase":"A","round":1})));
    if matches!(target, "mini" | "focus.graph" | "focus.checklist") {
        write(&store.join("modules.md"), MOTION_MAP);
        write(&store.join("units.tsv"), MOTION_UNITS);
    }
    match target {
        "memory" => fixtures::memory(home, &store),
        "paper.progress" | "paper.changelog" => fixtures::paper(&store),
        "chat" => fixtures::chat(home),
        "plaza" => fixtures::plaza(home),
        _ => {}
    }
    if target.starts_with("research.") {
        let fixture = release_support::repo().join("tests/fixtures/research/rram");
        if matches!(target, "research.map" | "research.sources") {
            assert!(fixture.is_dir(), "missing research fixture: {}", fixture.display());
            let root = home.join("research-fixture");
            retention::copy_tree(&fixture, &root).expect("copy research fixture into isolated home");
            research_session(home, root);
        } else {
            let work = workload::workload(home, 300, workload::REGRESSION_SEED);
            research_session(home, work.root);
        }
    }
    store
}

fn record(
    out: &mut Vec<Value>,
    dir: &Path,
    phase: &str,
    budgets: &Value,
    gate: &str,
    view: &str,
    scenario: &str,
    raw: Vec<Value>,
    values: Vec<f64>,
    value: Option<f64>,
) {
    let path = results::write_raw(dir, phase, &format!("{scenario}.jsonl"), &raw);
    let mut m = results::measurement(gate, view, scenario, &path, &values, value, budgets);
    m["samples_sha256"] = json!(retention::hash(&fs::read(dir.join(&path)).unwrap()));
    out.push(m);
}
fn scalar(
    out: &mut Vec<Value>,
    dir: &Path,
    phase: &str,
    budgets: &Value,
    gate: &str,
    values: Vec<f64>,
) {
    let raw = values.iter().map(|v| json!({"value":v})).collect();
    let v = *values.last().unwrap();
    record(
        out,
        dir,
        phase,
        budgets,
        gate,
        "*",
        gate,
        raw,
        values,
        Some(v),
    );
}
fn frames(
    exe: &Path,
    phase: &str,
    dir: &Path,
    budgets: &Value,
    expected_display: Option<(&str, u32)>,
    target: &str,
    scenario: &str,
    scrolling: bool,
    out: &mut Vec<Value>,
    rehearsal: bool,
) -> (isolation::Shown, isolation::Place, String) {
    let home = release_support::isolated_home();
    seed_view(home.path(), target);
    let _session = (target == "session").then(|| SessionFeed::start(home.path()));
    let mut app = App::start(exe, home.path(), target, scenario);
    let (_, shown, _) = app.ready(false);
    let device = display(&shown);
    let hz = if let Some((expected, hz)) = expected_display {
        assert_eq!(
            device, expected,
            "scenario window is on a different display"
        );
        hz
    } else {
        shown.hz
    };
    let start_ms = retention::now_ms();
    let start = Instant::now();
    // ready(false) above waits for first_frame and content_ready and posts no click, so no interactive record
    // is required here. 1a4511b0 changed the wait but not this read, and F3 failed with "missing interactive
    // record" (ea4e3fbb run.2MFmLmvT, AM-2026-11-28-232).
    let start_us = read(&app.log, false)
        .unwrap()
        .frames
        .last()
        .map(|v| v["start_us"].as_u64().unwrap())
        .unwrap_or(0);
    let w = shown.hwnd;
    while start.elapsed() < Duration::from_secs(if rehearsal { 2 } else { 30 }) {
        app.check();
        if scrolling {
            isolation::input::post_wheel(
                w,
                if start.elapsed().as_secs() % 8 < 4 {
                    -120
                } else {
                    120
                },
            )
            .expect("post wheel");
        }
        thread::sleep(Duration::from_millis(50));
    }
    let end_ms = retention::now_ms();
    let pid = app.launched.child.id();
    let place = app.launched.place;
    let log = read(&app.log, false).unwrap();
    let raw: Vec<_> = log
        .frames
        .into_iter()
        .filter(|v| v["start_us"].as_u64().unwrap() > start_us)
        .collect();
    assert!(!raw.is_empty(), "no frame samples for {scenario}");
    let values = raw
        .iter()
        .map(|v| v["cost_us"].as_f64().unwrap() / 1000.0)
        .collect();
    record(
        out,
        dir,
        phase,
        budgets,
        "frame",
        target,
        scenario,
        raw.clone(),
        values,
        None,
    );
    if hz >= 120 {
        let values = raw
            .iter()
            .map(|v| v["interval_us"].as_f64().unwrap() / 1000.0)
            .collect();
        record(
            out,
            dir,
            phase,
            budgets,
            "frame",
            target,
            &format!("{scenario}.interval"),
            raw,
            values,
            None,
        );
    }
    app.finish();
    let n = if hz >= 120 { 2 } else { 1 };
    let first = out.len() - n;
    for m in &mut out[first..] {
        retention::attach(dir, phase, m, start_ms, end_ms, &[pid], &[scenario.into()]);
    }
    (shown, place, device)
}
/// The modules of the wish the motion scenario launches, as the architect's map records them.
const MOTION_MAP: &str = "## core\nPURPOSE the core\nKIND library\nPATHS src/core/\nDEPENDS none\nCONTRACT c\nACCEPT test, `cargo test`\n\n## ui\nPURPOSE the ui\nKIND app\nPATHS src/ui/\nDEPENDS core\nSHARED_OWNER core\nCONTRACT c\nACCEPT test, `cargo test`\n\n## docs\nPURPOSE the docs\nKIND docs\nPATHS docs/\nDEPENDS core\nCONTRACT c\nACCEPT test, `cargo test`\n";
const MOTION_UNITS: &str = "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nc1\tcore\tpending\t\t\t\t\nc2\tcore\tpending\t\t\t\t\nu1\tui\tpending\t\t\t\t\nd1\tdocs\tpending\t\t\t\t\n";
const CLAIMS_HEADER: &str = "unit\tattempt\tscope\tstarted\tmodule\twish\tpid\tpeers\n";
/// The launch plays for at most this long (motion token ASSEMBLY_MAX).
const LAUNCH_SPAN: Duration = Duration::from_millis(5000);
/// A write's traversal and its glow's fade (motion::writes::span) end inside this.
const WRITE_SPAN: Duration = Duration::from_millis(2000);
/// Fewer frames than this per second of a motion's own duration means it did not really play.
const MIN_PLAYED_FPS: f64 = 20.0;
/// The frames that drew a motion cover its duration to within this.
const COVER_SLACK: Duration = Duration::from_millis(100);

/// Whether the frames that drew a motion show it played through its `duration`: enough frames,
/// from its start to its end, and no longer.
pub fn plays_through(raw: &[Value], duration: Duration) -> Result<(), String> {
    let need = (duration.as_secs_f64() * MIN_PLAYED_FPS).ceil() as usize;
    if raw.len() < need.max(2) {
        return Err(format!("{} frames drew it, fewer than {need} over its {duration:?}: it did not play", raw.len()));
    }
    let at = |v: &Value| v["start_us"].as_u64().unwrap_or(0);
    let first_end = at(&raw[0]).saturating_add(raw[0]["cost_us"].as_u64().unwrap_or(0));
    let drawn = Duration::from_micros(at(&raw[raw.len() - 1]).saturating_sub(first_end));
    if drawn + COVER_SLACK < duration {
        return Err(format!("drawn over {drawn:?} of its {duration:?}: it was cut short"));
    }
    if drawn > duration + COVER_SLACK {
        return Err(format!("drawn over {drawn:?}, longer than its {duration:?}"));
    }
    Ok(())
}

fn claim(unit: &str, module: &str, pid: u32) -> String {
    format!("{unit}\ta-{unit}\tsrc/{module}/\t2026-11-24T00:00:00.000Z\t{module}\t{WISH}\t{pid}\t\n")
}
fn wait_motion(app: &mut App, name: &str, after_us: u64, timeout: Duration) -> u64 {
    let deadline = Instant::now() + timeout;
    loop {
        let log = read(&app.log, false).unwrap();
        if let Some(at) = log.motions.iter().filter(|m| m["name"] == name).filter_map(|m| m["at_us"].as_u64()).find(|at| *at > after_us) {
            return at;
        }
        app.check();
        assert!(Instant::now() < deadline, "the {name} motion never started; motions seen: {:?}", log.motions);
        thread::sleep(Duration::from_millis(50));
    }
}
/// The frames that drew the measured motion `name` after `after_us`: from the first frame that
/// drew it to the last, with every frame between them.
pub fn played(log: &Log, name: &str, after_us: u64) -> Vec<Value> {
    let drew = |f: &Value| f["motions"].as_array().is_some_and(|m| m.iter().any(|n| n == name));
    let frames: Vec<&Value> = log.frames.iter().filter(|f| f["start_us"].as_u64().is_some_and(|s| s >= after_us)).collect();
    match (frames.iter().position(|f| drew(f)), frames.iter().rposition(|f| drew(f))) {
        (Some(first), Some(last)) => frames[first..=last].iter().map(|f| (*f).clone()).collect(),
        _ => Vec::new(),
    }
}
fn frames_between(log: &Log, from_us: u64, span: Duration) -> Vec<Value> {
    let to_us = from_us + span.as_micros() as u64;
    log.frames.iter().filter(|f| f["start_us"].as_u64().is_some_and(|s| s >= from_us && s <= to_us)).cloned().collect()
}

/// The scenario's three modules register well inside ASSEMBLY_MIN, so its launch plays exactly
/// that long; a write plays `write_span`.
/// Frame time while the wish launch and a write's graph traversal actually play in the real app,
/// each sampled from the first frame that drew it to the last (the app tags those frames) and
/// held to the frame budget of the release gates.
pub fn motion() -> Vec<Value> {
    let exe = release_executable();
    let matrix = release_support::load_matrix();
    let home = release_support::isolated_home();
    let store = seed_run(home.path());
    write(&store.join("modules.md"), MOTION_MAP);
    write(&store.join("units.tsv"), MOTION_UNITS);
    write(&store.join("claims.tsv"), CLAIMS_HEADER);
    axiom::orch::events::append_event(&store, "activity_start", Some("astra"), None, json!({"activity":"plan","actor":"core","phase":"brief"}))
        .expect("append planning event");
    let mut app = App::start(&exe, home.path(), "run", "motion");
    let _ = app.ready(true);
    thread::sleep(Duration::from_secs(3));
    write(&store.join("claims.tsv"), &format!("{CLAIMS_HEADER}{}", claim("c1", "core", 101)));
    axiom::orch::events::append_event(&store, "module_claimed", Some("core"), None, json!({})).expect("append module claim");
    let launch = wait_motion(&mut app, "launch", 0, Duration::from_secs(20));
    thread::sleep(LAUNCH_SPAN + Duration::from_secs(1));
    write(&store.join("claims.tsv"), &format!("{CLAIMS_HEADER}{}{}", claim("c1", "core", 101), claim("u1", "ui", 102)));
    let wrote = wait_motion(&mut app, "write", launch + LAUNCH_SPAN.as_micros() as u64, Duration::from_secs(20));
    thread::sleep(WRITE_SPAN + Duration::from_secs(1));
    let log = read(&app.log, false).unwrap();
    let mut out = Vec::new();
    let mut failures = Vec::new();
    let control = frames_between(&log, launch.saturating_sub(2_500_000), Duration::from_millis(2000));
    if !control.is_empty() {
        let costs: Vec<f64> = control.iter().map(|v| v["cost_us"].as_f64().unwrap() / 1000.0).collect();
        let rel = results::write_raw(&archive_dir(), "final", "control.jsonl", &control);
        println!("control (the same Run view before the claim, nothing launched; not gated): {}", results::measurement("frame", "run", "control", &rel, &costs, None, &matrix.budgets));
    }
    let launched = played(&log, "launch", launch.saturating_sub(1_000_000));
    let after_launch = launched.last().and_then(|f| f["start_us"].as_u64()).map_or(0, |s| s + 1).max(wrote.saturating_sub(250_000));
    let windows = [("launch", launch, launched, axiom::desktop::ASSEMBLY_MIN), ("traversal", wrote, played(&log, "write", after_launch), axiom::desktop::write_span())];
    for (scenario, from, raw, duration) in windows {
        if let Err(e) = plays_through(&raw, duration) {
            failures.push(format!("{scenario}: {e}"));
            if raw.is_empty() { continue; }
        }
        let values: Vec<f64> = raw.iter().map(|v| v["cost_us"].as_f64().unwrap() / 1000.0).collect();
        let rel = results::write_raw(&archive_dir(), "final", &format!("{scenario}.jsonl"), &raw);
        let m = results::measurement("frame", "run", scenario, &rel, &values, None, &matrix.budgets);
        println!("{scenario}: {m}; costs in order (ms): {:?}", values.iter().map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>());
        if m["result"] != "pass" {
            let mut slow: Vec<(f64, f64)> = raw.iter().map(|v| ((v["start_us"].as_u64().unwrap() as f64 - from as f64) / 1000.0, v["cost_us"].as_f64().unwrap() / 1000.0)).collect();
            slow.sort_by(|a, b| b.1.total_cmp(&a.1));
            slow.truncate(8);
            failures.push(format!("{scenario}: over the frame budget: {m}; slowest (ms after start, cost ms): {slow:?}"));
        }
        out.push(m);
    }
    if let Some(end) = played(&log, "write", after_launch).last().and_then(|f| f["start_us"].as_u64()) {
        let after = frames_between(&log, end + 200_000, Duration::from_millis(1000));
        if !after.is_empty() {
            let costs: Vec<f64> = after.iter().map(|v| v["cost_us"].as_f64().unwrap() / 1000.0).collect();
            let rel = results::write_raw(&archive_dir(), "final", "after.jsonl", &after);
            println!("after (the same Run view once the write has shown; not gated): {}", results::measurement("frame", "run", "after", &rel, &costs, None, &matrix.budgets));
        }
    }
    app.finish();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    out
}

pub fn measure(phase: &str) {
    let repo = release_support::repo();
    let dir = setup::phase_dir(&repo, phase);
    let archive = archive_dir();
    let rehearsal = std::env::var_os("AXIOM_PERF_REHEARSAL").is_some();
    let matrix = release_support::load_matrix();
    let source = release_support::source_id(&repo).expect("committed application sources");
    if rehearsal {
        measure_in(phase, &archive, &matrix, &source, true);
        return;
    }
    setup::run(&dir, |stage| {
        measure_in(phase, &archive, &matrix, &source, false);
        retention::copy_tree(&archive.join("raw"), &stage.join("raw")).expect("stage raw evidence");
        fs::copy(archive.join("results.json"), stage.join("results.json")).expect("stage results");
        fs::write(stage.join(".gitignore"), "/raw/\n").expect("ignore archived raw evidence");
        let problems = results::validate_structure(&repo, stage, phase, &matrix, &source);
        assert!(problems.is_empty(), "invalid staged evidence: {problems:#?}");
    });
}

fn measure_in(phase: &str, dir: &Path, matrix: &release_support::Matrix, source: &str, rehearsal: bool) {
    let repo = release_support::repo();
    let exe = release_executable();
    let budgets = &matrix.budgets;
    let rows = budgets["large_rows"].as_u64().expect("matrix needs large_rows");
    let final_record = (phase == "final" && !rehearsal).then(|| {
        workload_record::committed(&repo, rows).expect("committed held-out workload")
    });
    let mut out = Vec::new();
    let mut machine = None;
    for (gate, target, scenario) in plan::view_plan(&matrix) {
        if gate == "frame" {
            let expected = machine.as_ref().map(|(_, hz, _, _, device): &(String, u32, u32, _, String)| (device.as_str(), *hz));
            let (shown, place, device) = frames(&exe, phase, &dir, budgets, expected,
                target, scenario, target != "run", &mut out, rehearsal);
            machine.get_or_insert_with(|| {
                let (gpu, hz, dpi) = win::machine(shown.hz, shown.dpi);
                (gpu, hz, dpi, place, device)
            });
        } else {
            let (_, _, _, _, device) = machine.as_ref().expect("frame measurement must establish display");
            let home = release_support::isolated_home();
            let store = seed_view(home.path(), target);
            let session = (target == "session").then(|| SessionFeed::start(home.path()));
            let name = format!("events.{scenario}");
            let mut app = App::start(&exe, home.path(), target, &name);
            let (_, shown, _) = app.ready(false);
            same_display(&shown, device);
            let start = retention::now_ms();
            let count = if rehearsal { 5 } else { 200 };
            let expected = match target {
                "chat" | "plaza" => fixtures::append_transcript(home.path(), target, count),
                "session" => session.as_ref().unwrap().append(count),
                "paper.progress" => {
                    let mut expected = BTreeSet::new();
                    for seq in 1..=count as u64 {
                        fixtures::paper_transition(&store, seq);
                        expected.insert(seq);
                        // The status reader sees snapshots. Acknowledge each
                        // transition before publishing the next one.
                        if seq < count as u64 {
                            wait_events(&mut app, &expected, Duration::from_secs(30), target);
                        }
                    }
                    expected
                }
                _ => append(&store, count),
            };
            let raw = wait_events(&mut app, &expected, Duration::from_secs(30), target);
            let end = retention::now_ms();
            assert_eq!(raw.len(), count, "expected {count} paired events for {target}");
            let vals: Vec<f64> = raw.iter().map(|v| v["latency_us"].as_f64().unwrap() / 1000.0).collect();
            let max = vals.iter().copied().fold(0.0, f64::max);
            record(&mut out, &dir, phase, budgets, gate, target, &name, raw, vals, Some(max));
            let pid = app.launched.child.id();
            app.finish();
            retention::attach(dir, phase, out.last_mut().unwrap(), start, end, &[pid], &[name]);
        }
    }
    let (gpu, hz, dpi, place, device) = machine.expect("matrix needs a frame measurement");
    let placement = place.name();
    let idle_view = matrix
        .views
        .iter()
        .find(|v| !v.animated && v.id == "research")
        .expect("matrix needs non-animated research target");
    let home = release_support::isolated_home();
    let mut app = App::start(&exe, home.path(), &idle_view.id, "idle");
    let (_, shown, _) = app.ready(false);
    same_display(&shown, &device);
    let idle_pid = app.launched.child.id();
    let memory_start = retention::now_ms();
    let idle = win::private_mib(&app.launched.child);
    let memory_end = retention::now_ms();
    scalar(&mut out, &dir, phase, budgets, "memory", vec![idle]);
    let cpu_start = retention::now_ms();
    let t = Instant::now();
    let cpu = win::cpu_ticks(win::handle(&app.launched.child));
    while t.elapsed() < Duration::from_secs(if rehearsal { 2 } else { 60 }) {
        app.check();
        thread::sleep(Duration::from_millis(50));
    }
    let pct = win::cpu_percent(
        cpu,
        win::cpu_ticks(win::handle(&app.launched.child)),
        t.elapsed(),
    );
    let cpu_end = retention::now_ms();
    scalar(&mut out, dir, phase, budgets, "idle_cpu", vec![pct]);
    app.finish();
    let n = out.len();
    retention::attach(dir, phase, &mut out[n - 2], memory_start, memory_end, &[idle_pid], &["idle".into()]);
    retention::attach(dir, phase, &mut out[n - 1], cpu_start, cpu_end, &[idle_pid], &["idle".into()]);
    let mut starts = Vec::new();
    let mut start_raw = Vec::new();
    let mut cold_pids = Vec::new();
    let mut cold_logs = Vec::new();
    let cold_start = retention::now_ms();
    for n in 0..if rehearsal { 2 } else { 20 } {
        let home = release_support::isolated_home();
        let now = Instant::now();
        let name = format!("cold{n}");
        let mut app = App::start(&exe, home.path(), "run", &name);
        cold_logs.push(name);
        cold_pids.push(app.launched.child.id());
        let (since_start_us, shown, seen) = app.ready(true);
        same_display(&shown, &device);
        // The writer and poll introduce a small delay after the recorded input.
        let elapsed = seen.duration_since(now).as_secs_f64();
        starts.push(elapsed);
        start_raw.push(json!({"value":elapsed,"since_start_us":since_start_us}));
        app.finish();
    }
    record(
        &mut out,
        &dir,
        phase,
        budgets,
        "cold_start",
        "*",
        "cold_start",
        start_raw,
        starts,
        None,
    );
    retention::attach(dir, phase, out.last_mut().unwrap(), cold_start, retention::now_ms(),
        &cold_pids, &cold_logs);
    let home = release_support::isolated_home();
    let seed = final_record.as_ref().map_or(workload::REGRESSION_SEED, |r| r["seed"].as_u64().unwrap());
    let work = workload::workload(home.path(), if rehearsal { 300 } else { usize::try_from(rows).unwrap() }, seed);
    if let Some(record) = &final_record {
        assert_eq!(record["sha256"].as_str(), Some(work.sha256.as_str()), "regenerated workload sha256 differs");
    }
    let workload = final_record.unwrap_or_else(|| json!({"rows":work.rows,"seed":work.seed,"sha256":work.sha256}));
    research_session(home.path(), work.root.clone());
    let mut app = App::start(&exe, home.path(), "research", "large");
    let (_, shown, _) = app.ready(false);
    same_display(&shown, &device);
    let start_ms = retention::now_ms();
    let start = Instant::now();
    let mut samples = Vec::new();
    while start.elapsed() < Duration::from_secs(if rehearsal { 2 } else { 30 }) {
        app.check();
        samples.push((start.elapsed().as_secs_f64(), win::private_mib(&app.launched.child)));
        thread::sleep(Duration::from_millis(10));
    }
    let end_ms = retention::now_ms();
    let pid = app.launched.child.id();
    app.finish();
    let restored = axiom::research_workspace::session::load(&home.path().join("research"));
    assert!(
        restored.recent.iter().any(|r| r.root == work.root),
        "research workspace was not opened by the app"
    );
    let values: Vec<_> = samples.iter().map(|(_, mib)| mib - idle).collect();
    let extra = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let raw = samples
        .iter()
        .map(|(at_s, mib)| json!({"at_s":at_s,"private_mib":mib,"idle_mib":idle,"value":mib-idle}))
        .collect();
    record(
        &mut out,
        &dir,
        phase,
        budgets,
        "large_data",
        "*",
        "large_data",
        raw,
        values,
        Some(extra),
    );
    retention::attach(dir, phase, out.last_mut().unwrap(), start_ms, end_ms, &[pid], &["large".into()]);
    let exe_start = retention::now_ms();
    scalar(
        &mut out,
        &dir,
        phase,
        budgets,
        "exe_size",
        vec![fs::metadata(&exe).unwrap().len() as f64 / 1048576.0],
    );
    retention::attach(dir, phase, out.last_mut().unwrap(), exe_start, retention::now_ms(), &[], &[]);
    let size = fs::metadata(&exe).expect("release executable metadata").len();
    let binary_id = axiom::engine::binary_id(&exe).expect("release executable identity");
    results::write_results(
        &dir,
        &json!({"source_id":source,"commit":release_support::commit(&repo),"machine":{"gpu":gpu,"refresh_hz":hz,"dpi":dpi,"display":device,"placement":placement},"phase":phase,"rehearsal":rehearsal,"dropped_records":0,"measurements":out,"workload":workload,"exe":{"binary_id":binary_id,"size_bytes":size}}),
    );
}
