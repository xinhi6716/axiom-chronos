#[path = "png_support/mod.rs"]
mod png_support;
#[path = "release_support/mod.rs"]
mod release_support;
#[path = "isolation_support/build_identity.rs"]
mod build_identity;

use png_support::wait_ready;

fn canvas() -> png_support::Png {
    png_support::Png {
        width: 320,
        height: 200,
        rgba: [8, 10, 19, 255].repeat(320 * 200),
    }
}

#[test]
fn prototype_capture_is_bound_to_scope_and_label() {
    use png_support::prototype::capture_variant;
    let temp = tempfile::tempdir().unwrap();
    let scratch = temp.path().join("arena-1");
    std::fs::create_dir(&scratch).unwrap();
    let artifact = scratch.join("first.png");
    let bytes = panel_and_text().encode().unwrap();
    std::fs::write(&artifact, &bytes).unwrap();
    let outside = temp.path().join("outside.png");
    std::fs::write(&outside, &bytes).unwrap();
    let result = capture_variant(&scratch, "arena-1", "first", &artifact);
    assert!(result.is_ok(), "capture must issue a receipt for an observation in the active scratch: {result:?}");
    let receipt = result.unwrap();
    assert_eq!(receipt.scratch, scratch.canonicalize().unwrap());
    assert_eq!((receipt.scope.as_str(), receipt.label.as_str()), ("arena-1", "first"));
    assert_eq!(receipt.artifact, std::path::Path::new("first.png"));
    assert_eq!(receipt.sha256, png_support::hash(&bytes));
    for (scope, label, path) in [
        ("another-arena", "first", artifact.as_path()),
        ("arena-1", "../first", artifact.as_path()),
        ("arena-1", "first", outside.as_path()),
        ("arena-1", "first", &scratch.join("../outside.png")),
        ("arena-1", "first", &scratch.join("missing.png")),
    ] {
        assert!(capture_variant(&scratch, scope, label, path).is_err(), "refuse {scope} {label} {path:?}");
    }
}

#[test]
fn prototype_launch_scopes_switcher_and_requires_fresh_observation() {
    use png_support::prototype::launch_with;
    let temp = tempfile::tempdir().unwrap();
    let scratch = temp.path().join("arena-1");
    std::fs::create_dir(&scratch).unwrap();
    let exe = temp.path().join("fake-switcher.exe");
    std::fs::write(&exe, b"fake switcher").unwrap();
    let root = scratch.canonicalize().unwrap();
    let result = launch_with(&scratch, "arena-1", "first", "first.png".as_ref(), &exe, |command, policy| {
        assert_eq!(policy.read, vec![root.clone(), exe.canonicalize().unwrap()]);
        assert_eq!(policy.write.len(), 1);
        assert!(!policy.write[0].starts_with(&root));
        assert!(!policy.network);
        assert_eq!(command.get_current_dir(), Some(root.as_path()));
        let args = command.get_args().collect::<Vec<_>>();
        assert_eq!(&args[..5], &["--scope", "arena-1", "--variant", "first", "--capture"]);
        std::fs::write(args[5], b"captured").unwrap();
        Ok(())
    });
    assert!(result.is_ok(), "a scoped, successful switcher must produce a receipt: {result:?}");
    assert_eq!(result.unwrap().sha256, png_support::hash(b"captured"));
    for bad in ["first.png", "../outside.png"] {
        let response = launch_with(&scratch, "arena-1", "first", bad.as_ref(), &exe, |_, _| {
            panic!("must refuse {bad} before starting the switcher")
        });
        assert!(response.is_err());
    }
    let failure = launch_with(&scratch, "arena-1", "first", "second.png".as_ref(), &exe, |_, _| {
        Err(axiom::base::Failure::new("fake_switcher", "failed"))
    }).unwrap_err();
    assert_eq!(failure.kind, "fake_switcher", "switcher errors must fail the receipt");
    assert!(launch_with(&scratch, "arena-1", "first", "second.png".as_ref(), &exe, |_, _| Ok(())).is_err(),
        "a successful process without a fresh artifact must fail");
}

#[test]
fn switcher_inputs_are_readonly() {
    use png_support::prototype::launch_with;
    let temp = tempfile::tempdir().unwrap();
    let scratch = temp.path().join("arena-1");
    std::fs::create_dir(&scratch).unwrap();
    let exe = scratch.join("switcher.exe");
    std::fs::write(&exe, b"fake executable").unwrap();
    let root = scratch.canonicalize().unwrap();
    let receipt = launch_with(&scratch, "arena-1", "first", "first.png".as_ref(), &exe, |command, policy| {
        assert_eq!(policy.read, vec![root.clone()], "the in-frame switcher and assets must be read-only sandbox inputs");
        std::fs::write(command.get_args().last().unwrap(), b"observation").unwrap();
        Ok(())
    });
    assert_eq!(receipt.unwrap().sha256, png_support::hash(b"observation"));
    #[cfg(windows)]
    {
        use png_support::prototype::run_sandboxed;
        let executable = std::env::current_exe().unwrap();
        std::fs::copy(executable, &exe).unwrap();
        std::fs::write(scratch.join("asset.txt"), b"native switcher asset").unwrap();
        let artifact = std::path::Path::new("native.png");
        let launch = |reject| {
            launch_with(&scratch, "arena-1", "first", artifact, &exe, |planned, policy| {
                let mut command = axiom::base::proc::checked_cmd(planned.get_program())?;
                command.current_dir(planned.get_current_dir().unwrap())
                    .args(["--exact", "fake_prototype_switcher"])
                    .env("AXIOM_TEST_PROTOTYPE_OUTPUT", planned.get_args().last().unwrap());
                run_sandboxed(command, policy, |_| move || {
                    if reject {
                        Err(axiom::base::Failure::new("prototype_isolation", "rejected test observation"))
                    } else {
                        Ok(())
                    }
                })
            })
        };
        let failed = launch(true);
        assert_eq!(failed.unwrap_err().kind, "prototype_isolation", "the Windows sandboxed switcher must execute before isolation rejects it");
        assert!(!scratch.join(artifact).exists(), "rejected native output remains private");
        let valid = launch(false);
        assert!(valid.is_ok(), "a Windows sandboxed switcher can retry the same observation: {valid:?}");
        assert_eq!(valid.unwrap().sha256, png_support::hash(b"native switcher asset"));
        assert_eq!(std::fs::read(scratch.join(artifact)).unwrap(), b"native switcher asset");
    }
}

#[test]
fn fake_prototype_switcher() {
    let Some(output) = std::env::var_os("AXIOM_TEST_PROTOTYPE_OUTPUT") else { return; };
    let asset = std::fs::read("asset.txt").unwrap();
    assert!(std::fs::write("asset.txt", b"mutated").is_err(), "sandbox input cannot be modified");
    std::fs::write(output, asset).unwrap();
}

#[test]
fn failed_switcher_observation_can_retry() {
    use png_support::prototype::launch_with;
    let temp = tempfile::tempdir().unwrap();
    let scratch = temp.path().join("arena-1");
    std::fs::create_dir(&scratch).unwrap();
    let exe = temp.path().join("switcher.exe");
    std::fs::write(&exe, b"fake executable").unwrap();
    let root = scratch.canonicalize().unwrap();
    let launch = |run| launch_with(&scratch, "arena-1", "first", "first.png".as_ref(), &exe, run);
    let failure = launch(|command: std::process::Command, _| {
        let output = std::path::Path::new(command.get_args().last().unwrap());
        std::fs::write(output, b"failed observation").unwrap();
        Err(axiom::base::Failure::new("prototype_isolation", "transient foreground"))
    }).unwrap_err();
    assert_eq!(failure.kind, "prototype_isolation");
    assert!(!root.join("first.png").exists(), "a failed observation must leave the final path free");
    let receipt = launch_with(&scratch, "arena-1", "first", "first.png".as_ref(), &exe, |command, _| {
        std::fs::write(command.get_args().last().unwrap(), b"retry observation").unwrap();
        Ok(())
    });
    assert_eq!(receipt.unwrap().sha256, png_support::hash(b"retry observation"));
}

fn paint(png: &mut png_support::Png, rect: (u32, u32, u32, u32), rgb: [u8; 3]) {
    for y in rect.1..rect.3 {
        for x in rect.0..rect.2 {
            let i = ((y * png.width + x) * 4) as usize;
            png.rgba[i..i + 3].copy_from_slice(&rgb);
        }
    }
}

fn starfield_and_emblem() -> png_support::Png {
    let mut png = canvas();
    for n in 0..90 {
        let x = (n * 73 + 17) % 320;
        let y = (n * 47 + n * n * 3 + 11) % 200;
        paint(&mut png, (x, y, x + 1, y + 1), [208, 220, 248]);
    }
    for y in 76u32..124 {
        for x in 136u32..184 {
            if (x as i32 - 160).pow(2) + (y as i32 - 100).pow(2) <= 24 * 24 {
                paint(&mut png, (x, y, x + 1, y + 1), [120, 164, 224]);
            }
        }
    }
    png
}

fn panel_and_text() -> png_support::Png {
    let mut png = canvas();
    paint(&mut png, (0, 0, 320, 32), [62, 72, 92]);
    paint(&mut png, (0, 32, 72, 200), [28, 36, 52]);
    paint(&mut png, (84, 44, 308, 116), [46, 54, 68]);
    paint(&mut png, (84, 128, 308, 188), [70, 78, 90]);
    for (left, top, count) in [(10, 48, 5), (96, 56, 4), (96, 140, 3)] {
        for row in 0..count {
            for glyph in 0..8 {
                let x = left + glyph * 6;
                let y = top + row * 12;
                paint(&mut png, (x, y, x + 3 + glyph % 2, y + 5), [216, 224, 236]);
            }
        }
    }
    png
}

fn png_entry(root: &std::path::Path, phase: &str, image: &png_support::Png) -> serde_json::Value {
    let bytes = image.encode().expect("encode synthetic PNG");
    let file = format!("files/{phase}/run.png");
    std::fs::create_dir_all(root.join("files").join(phase)).unwrap();
    std::fs::write(root.join(&file), &bytes).unwrap();
    serde_json::json!({
        "view": "run", "state": "live", "lang": "en", "theme": "dark",
        "size": "320x200", "dpi": 96, "source_id": "synthetic", "commit": "fixture",
        "scenario": "synthetic/run", "file": file, "sha256": png_support::hash(&bytes),
        "width": image.width, "height": image.height
    })
}

#[test]
fn splash_only_fixture_fails_gate() {
    use png_support::*;
    let splash = Png::decode(&starfield_and_emblem().encode().unwrap()).unwrap();
    let app = Png::decode(&panel_and_text().encode().unwrap()).unwrap();
    assert!(
        splash.nonblank(),
        "splash must exercise more than the blank-image gate"
    );
    assert!(
        app.nonblank(),
        "panel fixture must pass the blank-image gate"
    );
    let mut errors = Vec::new();
    if !splash.splash_only() {
        errors.push("starfield plus emblem must be splash_only".to_owned());
    }
    if app.splash_only() {
        errors.push("panels and text must not be splash_only".to_owned());
    }
    let cases = vec![(
        "run".into(),
        "live".into(),
        "en".into(),
        "dark".into(),
        "320x200".into(),
    )];
    for (label, before, after, reject) in [
        ("app", &app, &app, false),
        ("current splash", &app, &splash, true),
        ("baseline splash", &splash, &app, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let baseline = png_entry(dir.path(), "before", before);
        let current = png_entry(dir.path(), "after", after);
        let manifest = serde_json::json!({
            "baseline": [baseline], "current": [current], "approvals": [],
            "thresholds": {"run": 1.0}
        });
        let result = validate(dir.path(), &manifest, &cases, "synthetic");
        match result {
            Err(error) if reject && error.contains("splash") => {}
            Ok(()) if !reject => {}
            other => errors.push(format!(
                "{label}: expected splash rejection={reject}, got {other:?}"
            )),
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn wait_ready_times_out_without_content_ready() {
    use png_support::*;
    use std::cell::Cell;
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("perf.jsonl");
    let first = "{\"t\":\"first_frame\",\"since_start_us\":100}\n";
    let ready = "{\"t\":\"content_ready\",\"since_start_us\":2700100}\n";
    let mut errors = Vec::new();
    for (label, text, should_be_ready) in [
        ("only first_frame", first.to_owned(), false),
        ("ordered", format!("{first}{ready}"), true),
        ("reversed", format!("{ready}{first}"), false),
        ("only content_ready", ready.to_owned(), false),
        ("empty", String::new(), false),
        ("later ordered pair", format!("{ready}{first}{ready}"), true),
    ] {
        std::fs::write(&log, text).unwrap();
        let start = Instant::now();
        let clock = Cell::new(start);
        let deadline = start + Duration::from_millis(20);
        let result = wait_ready_with_clock(
            log.to_str().unwrap(),
            deadline,
            || Ok(()),
            || clock.get(),
            |delay| clock.set(clock.get() + delay),
        );
        let finished = clock.get();
        match result {
            Ok(()) if should_be_ready => {
                if finished != start {
                    errors.push(format!("{label}: existing readiness should not require a poll interval"));
                }
            }
            Err(error) if !should_be_ready && error.contains("content_ready timed out") => {
                if finished != deadline {
                    errors.push(format!("{label}: must return timeout at the deadline"));
                }
            }
            other => errors.push(format!("{label}: ready={should_be_ready}, got {other:?}")),
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn waits_for_content_ready() {
    use std::cell::Cell;
    use std::io::Write;
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().expect("temporary perf log directory");
    let log = dir.path().join("perf.jsonl");
    std::fs::write(&log, "{\"t\":\"first_frame\"}\n").expect("write first_frame fixture");
    let log_path = log.to_str().expect("UTF-8 perf log path");
    let snapshots = Cell::new(0);
    let fake_snapshot = || {
        snapshots.set(snapshots.get() + 1);
        Ok("fake PNG")
    };

    let result = png_support::capture_when_ready(
        log_path,
        Instant::now() + Duration::from_millis(20),
        || Ok(()),
        fake_snapshot,
    );
    assert_eq!(snapshots.get(), 0, "first_frame must not trigger a snapshot");
    assert_eq!(
        result,
        Err("content_ready timed out".into()),
        "first_frame alone must time out waiting for content_ready"
    );

    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .expect("open fake perf log for append"),
        r#"{{"t":"content_ready"}}"#
    )
    .expect("append content_ready fixture");
    let result = png_support::capture_when_ready(
        log_path,
        Instant::now() + Duration::from_secs(2),
        || Ok(()),
        fake_snapshot,
    );
    assert_eq!(result, Ok("fake PNG"), "content_ready must release capture");
    assert_eq!(snapshots.get(), 1, "capture must take exactly one snapshot");
}

#[test]
fn readiness_wait_polls_child_and_window_watch() {
    use std::cell::Cell;
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().expect("temporary perf log directory");
    let log = dir.path().join("perf.jsonl");
    std::fs::write(&log, "{\"t\":\"first_frame\"}
").expect("write first_frame fixture");
    let log_path = log.to_str().expect("UTF-8 perf log path");
    for (label, failure) in [
        ("child exited before content_ready", "application exited exit code: 3"),
        ("primary display violation already recorded", "window on the primary display"),
        ("foreground violation already recorded", "process took the foreground"),
    ] {
        let polls = Cell::new(0u32);
        let snapshots = Cell::new(0u32);
        let started = Instant::now();
        let result = png_support::capture_when_ready(
            log_path,
            started + Duration::from_secs(30),
            || {
                polls.set(polls.get() + 1);
                if polls.get() >= 3 { Err(failure.to_owned()) } else { Ok(()) }
            },
            || { snapshots.set(snapshots.get() + 1); Ok(()) },
        );
        assert_eq!(result, Err(failure.to_owned()), "{label}: the wait must surface the failure, not a readiness timeout");
        assert!(started.elapsed() < Duration::from_secs(10), "{label}: the failure must end the wait long before the 30 s deadline");
        assert_eq!(polls.get(), 3, "{label}: the check must run on every poll iteration");
        assert_eq!(snapshots.get(), 0, "{label}: no snapshot after a failed check");
    }
}

fn source_body<'a>(source: &'a str, signature: &str) -> &'a str {
    let tail = source.split_once(signature).expect("source signature").1;
    let start = tail.find('{').expect("body opening brace");
    let mut depth = 0;
    for (i, byte) in tail.bytes().enumerate().skip(start) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return &tail[start + 1..i];
                }
            }
            _ => {}
        }
    }
    panic!("unclosed source body: {signature}");
}

#[test]
fn capture_has_no_fixed_sleep_after_first_frame() {
    let native = include_str!("png_support/native.rs");
    let compact: String = native.chars().filter(|c| !c.is_whitespace()).collect();
    let capture = source_body(&compact, "pubfncapture(");
    let mut errors = Vec::new();
    if !include_str!("png_support/ready.rs").contains("\"content_ready\"") {
        errors.push("readiness helper must require content_ready".to_owned());
    }
    if !capture.contains("capture_when_ready(") {
        errors.push("capture must use png_support's snapshot readiness gate".to_owned());
    }
    if compact.contains("from_millis(500)") {
        errors.push("the fixed 500 ms sleep must be removed".to_owned());
    }
    for (offset, _) in compact.match_indices("thread::sleep(") {
        let millis = compact[offset..]
            .strip_prefix("thread::sleep(Duration::from_millis(")
            .and_then(|s| s.split_once(")"))
            .and_then(|(n, _)| n.parse::<u64>().ok());
        let in_poll = compact.match_indices("loop{").any(|(start, _)| {
            let body = source_body(&compact[start..], "loop");
            start < offset && offset < start + "loop{".len() + body.len()
        });
        if !millis.is_some_and(|ms| (1..=50).contains(&ms)) || !in_poll {
            errors.push(format!(
                "only a short polling-loop sleep is allowed: {}",
                &compact[offset..compact.len().min(offset + 70)]
            ));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn readiness_accepts_inline_logs_and_later_file_records() {
    use std::time::{Duration, Instant};
    let first = "{\"t\":\"first_frame\"}\n";
    let ready = "{\"t\":\"content_ready\"}\n";
    assert!(png_support::wait_ready(
        &format!("{first}not JSON\n{ready}"),
        Instant::now() + Duration::from_secs(2),
    ).is_ok());
    assert!(png_support::wait_ready(
        &format!("{ready}{first}"),
        Instant::now() + Duration::from_millis(20),
    ).unwrap_err().contains("content_ready timed out"));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("growing.jsonl");
    std::fs::write(&path, first).unwrap();
    let (sent, received) = std::sync::mpsc::channel();
    let log_path = path.clone();
    let waiter = std::thread::spawn(move || {
        let result = png_support::wait_ready(
            log_path.to_str().unwrap(), Instant::now() + Duration::from_secs(2),
        );
        sent.send(result).unwrap();
    });
    let premature = received.recv_timeout(Duration::from_millis(50));
    std::fs::write(&path, format!("{first}{ready}")).unwrap();
    let result = received.recv_timeout(Duration::from_secs(3));
    waiter.join().unwrap();
    assert!(matches!(premature, Err(std::sync::mpsc::RecvTimeoutError::Timeout)));
    assert_eq!(result.unwrap(), Ok(()), "must reread a growing perf log");
}

#[test]
fn capture_window_watch_covers_post_capture_work() {
    let native: String = include_str!("png_support/native.rs")
        .chars().filter(|c| !c.is_whitespace()).collect();
    let capture = source_body(&native, "pubfncapture(");
    assert!(!capture.contains("watch.finish("), "capture must not stop the watch while the process remains alive");
    assert!(!capture.contains(".take()"), "capture must retain the watch for DPI and PNG persistence");
    let launch = source_body(&native, "pubfnlaunch(");
    assert!(launch.contains("WindowWatch::start("), "start watching at launch, before capture polling");
    assert!(capture.contains("isolation::shown("));
    assert!(capture.contains("isolation::not_foreground("));
    let finish = source_body(&native, "pubfnfinish(&self)");
    let kill = finish.find(".child.kill()").expect("stop the launched process");
    let wait = finish.find(".child.wait()").expect("reap the launched process");
    let join = finish.find(".finish()").expect("join and check the watch");
    assert!(kill < wait && wait < join, "monitor until the process has exited");
    assert!(source_body(&native, "implDropforApp").contains("self.finish()"));
    let phase: String = source_body(include_str!("png_capture.rs"), concat!("fn capture_", "phase("))
        .chars().filter(|c| !c.is_whitespace()).collect();
    assert!(phase.find("entries.push(").unwrap() < phase.find("app.finish()").expect("propagate final isolation errors"));
}

#[test]
fn capture_uses_cargo_executable_from_candidate() {
    let repo = tempfile::tempdir().unwrap();
    let stale = repo.path().join("target/release/chronos.exe");
    std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
    std::fs::write(&stale, b"stale build").unwrap();
    let built = repo.path().join("candidate-chronos.exe");
    std::fs::write(&built, b"candidate build").unwrap();
    let chosen = release_support::evidence_exe(repo.path(), None, |tree| {
        assert_eq!(tree, repo.path());
        Ok(built.clone())
    }).unwrap();
    assert_eq!(chosen, built, "PNG evidence must use the candidate Cargo artifact");
    let error = release_support::evidence_exe(repo.path(), Some(&stale), |_| Ok(built.clone()))
        .unwrap_err();
    assert!(error.contains("stale_build"));
    for exe in [&stale, &built] {
        assert!(error.contains(&axiom::engine::binary_id(exe).unwrap()), "{error}");
    }
}

struct CaptureOutput {
    root: std::path::PathBuf,
    manifest: Option<serde_json::Value>,
}

fn capture_output(
    repo: &std::path::Path, selective: bool, out: Option<&std::path::Path>,
) -> Result<CaptureOutput, String> {
    use std::{fs, io, path::Component};
    let Some(out) = out else {
        if selective {
            return Err("pilot or filtered capture requires CAPTURE_OUT".into());
        }
        let root = repo.join("tests/desktop-smoke/captures/png");
        let manifest = match fs::read(root.join("manifest.json")) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).map_err(|e| e.to_string())?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        return Ok(CaptureOutput { root, manifest });
    };
    if !out.is_absolute() || out.components().any(|part| part == Component::ParentDir) {
        return Err("CAPTURE_OUT must be an absolute path outside the worktree".into());
    }
    let tree = repo.canonicalize().map_err(|e| e.to_string())?;
    for ancestor in out.ancestors() {
        match ancestor.canonicalize() {
            Ok(path) if path.starts_with(&tree) => return Err("CAPTURE_OUT is inside the worktree".into()),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let root = out.canonicalize().map_err(|e| e.to_string())?;
    if root.starts_with(tree) {
        return Err("CAPTURE_OUT is inside the worktree".into());
    }
    Ok(CaptureOutput { root, manifest: None })
}

#[test]
fn pilot_output_is_named_and_survives_capture() {
    let base = tempfile::tempdir().unwrap();
    let repo = base.path().join("repo");
    let out = base.path().join("pilot");
    std::fs::create_dir(&repo).unwrap();
    assert!(capture_output(&repo, true, None).is_err());
    let inside = repo.join("inside");
    assert!(capture_output(&repo, true, Some(&inside)).is_err());
    assert!(!inside.exists());
    let paths = capture_output(&repo, true, Some(&out)).unwrap();
    std::fs::write(paths.root.join("frame.png"), b"fixture").unwrap();
    drop(paths);
    assert!(out.join("frame.png").is_file(), "the requested pilot folder must retain its files");
    assert!(!repo.join("tests/desktop-smoke/captures/png").exists(), "pilot must leave release evidence untouched");
}

#[test]
fn first_full_capture_does_not_need_manifest() {
    let repo = tempfile::tempdir().unwrap();
    assert!(
        capture_output(repo.path(), false, None).is_ok(),
        "the first full capture must work before manifest creation"
    );
}

fn capture_cases(
    matrix: &release_support::Matrix, pilot: bool, views: Option<&str>,
) -> Result<Vec<(String, String, String, String, String)>, String> {
    let mut cases = png_support::matrix_cases(matrix, pilot);
    if let Some(views) = views {
        let selected: std::collections::HashSet<_> = views.split(',').collect();
        for view in &selected {
            if !cases.iter().any(|case| case.0 == *view) {
                return Err(format!("unknown capture view: {view}"));
            }
        }
        cases.retain(|case| selected.contains(case.0.as_str()));
    }
    Ok(cases)
}

#[test]
fn filtered_capture_keeps_all_cases_of_selected_views() {
    let matrix = release_support::load_matrix();
    let cases = capture_cases(&matrix, false, Some("run,mini")).unwrap();
    let expected: Vec<_> = png_support::matrix_cases(&matrix, false).into_iter()
        .filter(|case| matches!(case.0.as_str(), "run" | "mini")).collect();
    assert_eq!(cases.len(), expected.len(), "filtered capture must select only the requested views");
    assert_eq!(cases, expected);
    assert!(capture_cases(&matrix, false, Some("run,typo")).is_err());
}

#[cfg(windows)]
fn capture_phase(phase: &str) {
    use serde_json::json;
    use std::fs;
    let repo = release_support::repo();
    let source = release_support::source_id(&repo).expect("clean application source required");
    let commit = release_support::commit(&repo);
    let matrix = release_support::load_matrix();
    let pilot = std::env::var("CAPTURE_PILOT").as_deref() == Ok("1");
    let views = std::env::var_os("CAPTURE_VIEWS");
    let out = std::env::var_os("CAPTURE_OUT");
    let compare = std::env::var_os("CAPTURE_COMPARE_OUT").map(std::path::PathBuf::from);
    assert!(compare.is_none() || out.is_some(), "noise measurement requires a separate CAPTURE_OUT");
    let cases = capture_cases(&matrix, pilot, views.as_ref().map(|s| s.to_str().expect("UTF-8 views")))
        .expect("capture cases");
    let output = capture_output(&repo, pilot || views.is_some(), out.as_deref().map(std::path::Path::new))
        .expect("capture output");
    let root = &output.root;
    let requested = std::env::var_os("DESK_DRIVE_EXE");
    let exe = release_support::evidence_exe(&repo, requested.as_deref().map(std::path::Path::new), release_support::candidate_build)
        .expect("release executable");
    let _build_lease = release_support::lease_executable(&exe).expect("fixed release build");
    let binary = axiom::engine::binary_id(&exe).expect("candidate binary id");
    assert_eq!(release_support::source_id(&repo).unwrap(), source, "source changed during release build");
    let folder = root.join("files").join(phase);
    fs::create_dir_all(&folder).expect("capture folder");
    let mut entries = Vec::new();
    for (view, state, lang, theme, size) in cases {
        let started = std::time::Instant::now();
        let home = release_support::isolated_home();
        let app = png_support::launch(
            &exe,
            home.path(),
            &view,
            &state,
            &lang,
            &theme,
            png_support::size(&size).unwrap(),
        );
        let image = png_support::capture(&app)
            .unwrap_or_else(|e| panic!("{view}/{state}/{lang}/{theme}/{size}: {e}"));
        let dpi = png_support::dpi(&app);
        assert!(dpi > 0, "missing window DPI");
        let bytes = image.encode().expect("encode PNG");
        let name = format!("{view}.{state}.{lang}.{theme}.{size}.png");
        let file = format!("files/{phase}/{name}");
        let placement = app.placement();
        fs::write(root.join(&file), &bytes).expect("write PNG");
        entries.push(json!({"view":view,"state":state,"lang":lang,"theme":theme,"size":size,"dpi":dpi,"source_id":source,"binary_id":binary,"commit":commit,"placement":placement,"scenario":format!("{view}/{state}/{lang}/{theme}/{size}"),"file":file,"sha256":png_support::hash(&bytes),"width":image.width,"height":image.height}));
        app.finish().unwrap_or_else(|e| panic!("{view}/{state}/{lang}/{theme}/{size}: {e}"));
        eprintln!("{view}/{state}/{lang}/{theme}/{size}: {placement} at {dpi} DPI, {:.3} s", started.elapsed().as_secs_f64());
    }
    assert_eq!(release_support::source_id(&repo).unwrap(), source, "source changed during capture");
    if let Some(previous) = compare {
        let previous = previous.canonicalize().expect("reference capture folder");
        assert_ne!(&previous, root, "noise measurement needs two independent captures");
        let index = previous.join(format!("files/capture-{phase}.json"));
        let earlier: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(index).expect("reference capture index"))
            .expect("reference capture entries");
        let diffs = png_support::compare_same_build((&previous, &earlier), (root, &entries), phase)
            .expect("same-build noise");
        let report = serde_json::to_vec_pretty(&diffs).expect("serialize noise measurements");
        axiom::base::atomic_write(&root.join("noise.json"), &report).expect("write noise measurements");
    }
    let (index, content) = if let Some(mut manifest) = output.manifest {
        manifest[if phase == "before" {
            "baseline"
        } else {
            "current"
        }] = json!(entries);
        (root.join("manifest.json"), manifest)
    } else {
        (root.join(format!("files/capture-{phase}.json")), json!(entries))
    };
    let content = serde_json::to_string_pretty(&content).unwrap() + "\n";
    axiom::base::atomic_write(&index, content.as_bytes()).expect("write capture index");
}
#[cfg(windows)]
#[test]
#[ignore]
fn capture_before() {
    capture_phase("before");
}
#[cfg(windows)]
#[test]
#[ignore]
fn capture_after() {
    capture_phase("after");
}

#[test]
fn win32_dependency_is_target_specific() {
    let manifest = include_str!("../Cargo.toml");
    let windows = manifest.find("[target.'cfg(windows)'.dependencies]");
    let dependency = manifest.find("windows-sys =");
    assert!(matches!((windows, dependency), (Some(section), Some(dep)) if section < dep),
        "windows-sys must be a cfg(windows) dependency so desktop-smoke builds on Linux");
}

#[test]
fn isolation_geometry_is_portable_and_win32_tests_are_gated() {
    let isolation = include_str!("isolation.rs");
    assert!(!isolation.trim_start().starts_with("#![cfg(windows)]"),
        "isolation.rs must not be cfg(windows) as a whole file: the pure geometry tests must run on Linux");
    let geometry = include_str!("isolation_support/geometry.rs");
    for item in ["pub fn window_violations(", "pub fn monitor_of(", "pub fn place(", "pub struct WinInfo", "pub struct Monitor"] {
        assert!(geometry.contains(item), "geometry.rs must hold {item} so it builds without windows-sys");
    }
    assert!(!geometry.contains("windows_sys"), "geometry.rs must not name windows_sys");
    let support = include_str!("isolation_support/mod.rs");
    assert!(support.contains("mod geometry;"), "the Win32 support module must reuse the shared geometry");
    assert!(!support.contains("pub fn window_violations("), "window_violations must live only in geometry.rs");
}

#[test]
fn stale_build_id_refused() {
    let dir = tempfile::tempdir().expect("temporary build directory");
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("write fixture executable");
        path
    };
    let running = write("running.exe", b"older build of chronos");
    let built = write("built.exe", b"newer build of chronos");
    let same = write("same.exe", b"newer build of chronos");
    let id = |path: &std::path::Path| axiom::engine::binary_id(path);
    let running_id = id(&running).expect("hash running image");
    let built_id = id(&built).expect("hash built executable");
    assert_ne!(running_id, built_id);

    let error = build_identity::verify_build(&running, &built, &id)
        .expect_err("a running image that differs from the built executable must be refused");
    assert!(error.contains("stale_build"), "refusal must be named stale_build: {error}");
    assert!(error.contains(&running_id) && error.contains(&built_id),
        "stale_build must name both ids ({running_id}, {built_id}): {error}");
    assert_eq!(build_identity::verify_build(&same, &built, &id), Ok(()),
        "an identical binary must be accepted");

    let missing = dir.path().join("missing.exe");
    for (label, running, built) in [("unreadable running image", &missing, &built), ("unreadable built executable", &same, &missing)] {
        let error = build_identity::verify_build(running, built, &id)
            .expect_err(label);
        assert!(error.contains("stale_build"), "{label}: an id that cannot be read must refuse, not pass: {error}");
    }
}
