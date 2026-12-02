use crate::common;
use axiom::goal;
use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Command, Stdio},
    time::Instant,
};
fn command(home: &std::path::Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_axiom"));
    c.current_dir(home).env("AXIOM_HOME", home).env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA");
    c.env_remove("ORCH_STORE");
    c
}

#[test]
fn wish_exports_validated_codex_parallel_limit() {
    let t = common::temp(); let record = t.path().join("record.json");
    for (value, expected) in [(None, "48"), (Some("2"), "2")] {
        let project = common::temp();
        let mut c = command(t.path());
        c.current_dir(project.path()).args(["wish", "test"]).env_remove("AXIOM_CODEX_MAX_PARALLEL")
            .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&common::fake("fake_claude")).unwrap())
            .env("FAKE_CLAUDE_RECORD", &record).stdin(Stdio::null());
        if let Some(value) = value { c.env("AXIOM_CODEX_MAX_PARALLEL", value); }
        let out = c.output().unwrap(); assert!(out.status.success());
        let v: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
        assert_eq!(v["env"]["AXIOM_CODEX_MAX_PARALLEL"], expected);
    }
    std::fs::remove_file(&record).unwrap();
    let project = common::temp();
    let out = command(t.path()).current_dir(project.path()).args(["wish", "test"])
        .env("AXIOM_CODEX_MAX_PARALLEL", "bad")
        .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&common::fake("fake_claude")).unwrap())
        .env("FAKE_CLAUDE_RECORD", &record).stdin(Stdio::null()).output().unwrap();
    assert!(!out.status.success()); assert!(!record.exists());
    assert!(String::from_utf8_lossy(&out.stderr).contains("AXIOM_CODEX_MAX_PARALLEL"));
}
#[test]
fn session_commands_reject_zero_max_turns() {
    let temp = common::temp();
    let record = temp.path().join("record.json");
    for args in [
        &["wish", "--max-turns", "0", "test"][..],
        &["research", "--max-turns", "0", "test"],
        &["wish", "--resume", "12345678-1234-1234-1234-123456789abc", "--max-turns", "0"],
    ] {
        let output = command(temp.path())
            .args(args)
            .env(
                "AXIOM_CLAUDE_CMD",
                serde_json::to_string(&common::fake("fake_claude")).unwrap(),
            )
            .env("FAKE_CLAUDE_RECORD", &record)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("--max-turns requires an integer above 0"),
            "{args:?} must reject zero as an invalid turn limit"
        );
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(!record.exists(), "invalid arguments must not launch a session");
    }
}

#[test]
fn wish_and_research() {
    for (args, expected, turns) in [
        (
            vec!["wish", "--no-architect", "add", "--pending"],
            "/chronos:wish [no-architect] add --pending",
            None,
        ),
        (
            vec!["research", "RRAM", "因果"],
            "/chronos:research RRAM 因果",
            None,
        ),
        (
            vec!["research", "--max-turns", "12", "RRAM", "因果"],
            "/chronos:research RRAM 因果",
            Some("12"),
        ),
    ] {
        let temp = common::temp();
        let record = temp.path().join("record.json");
        let o = command(temp.path())
            .args(args)
            .env(
                "AXIOM_CLAUDE_CMD",
                serde_json::to_string(&common::fake("fake_claude")).unwrap(),
            )
            .env("FAKE_CLAUDE_RECORD", &record)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let v: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
        assert_eq!(v["messages"][0]["message"]["content"][0]["text"], expected);
        let argv = v["argv"].as_array().unwrap();
        let mut flags = argv.iter().enumerate().filter(|(_, arg)| *arg == "--max-turns");
        match turns {
            Some(turns) => {
                let (index, _) = flags.next().expect("explicit --max-turns must reach the launcher");
                assert_eq!(argv[index + 1], turns);
                assert!(flags.next().is_none(), "--max-turns must be passed only once");
            }
            None => assert!(
                flags.next().is_none(),
                "{expected}: implicit launch must omit --max-turns; got {argv:?}"
            ),
        }
    }
    let temp = common::temp();
    let record = temp.path().join("record.json");
    let o = command(temp.path())
        .args(["research", "--max-turns", "invalid", "RRAM"])
        .env(
            "AXIOM_CLAUDE_CMD",
            serde_json::to_string(&common::fake("fake_claude")).unwrap(),
        )
        .env("FAKE_CLAUDE_RECORD", &record)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2), "invalid research turn limit");
    assert!(String::from_utf8_lossy(&o.stderr).contains("--max-turns requires an integer"));
    assert!(!record.exists(), "invalid turn limit must prevent launch");

    let o = command(temp.path())
        .args(["wish", "x"])
        .env("PATH", "")
        .env_remove("AXIOM_CLAUDE_CMD")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("claude is not on PATH"));
}
#[test]
fn wish_astra_option_removed() {
    let t = common::temp();
    let record = t.path().join("record.json");
    let fake = serde_json::to_string(&common::fake("fake_claude")).unwrap();
    let o = command(t.path())
        .current_dir(t.path())
        .args(["wish", "--astra", "x"])
        .env("AXIOM_CLAUDE_CMD", &fake)
        .env("FAKE_CLAUDE_RECORD", &record)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("unrecognized option: --astra"));
    assert!(!record.exists());
    for (args, expected) in [
        (["wish", "x", "--astra"], "/chronos:wish x --astra"),
        (["wish", "add", "x"], "/chronos:wish add x"),
    ] {
        let project = common::temp();
        let o = command(t.path())
            .current_dir(project.path())
            .args(args)
            .env("AXIOM_CLAUDE_CMD", &fake)
            .env("FAKE_CLAUDE_RECORD", &record)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let v: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
        assert_eq!(v["messages"][0]["message"]["content"][0]["text"], expected);
    }
}
#[test]
fn wish_rejects_model_without_starting_session() {
    let t = common::temp();
    let record = t.path().join("record.json");
    let o = command(t.path())
        .args(["wish", "--model", "opus", "x"])
        .env(
            "AXIOM_CLAUDE_CMD",
            serde_json::to_string(&common::fake("fake_claude")).unwrap(),
        )
        .env("FAKE_CLAUDE_RECORD", &record)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("unrecognized option: --model"));
    assert!(!record.exists());
}
fn pipe(
    exe: &std::path::Path,
    home: &std::path::Path,
    sub: &str,
    input: &str,
) -> std::process::Output {
    let mut p = Command::new(exe)
        .arg(sub)
        .env("AXIOM_HOME", home)
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    p.wait_with_output().unwrap()
}
#[test]
fn bridge_hook_and_unicode_path() {
    let t = common::temp();
    let dir = t.path().join("空 白");
    std::fs::create_dir(&dir).unwrap();
    let exe = dir.join(if cfg!(windows) { "axiom.exe" } else { "axiom" });
    std::fs::copy(env!("CARGO_BIN_EXE_axiom"), &exe).unwrap();
    assert_eq!(
        Command::new(&exe).arg("--version").output().unwrap().stdout,
        b"axiom-chronos 3.0.0-beta.1\n"
    );
    let input = format!(
        "{}\n{}\n",
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})
    );
    let o = pipe(&exe, t.path(), "bridge", &input);
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(
        text.contains("protocolVersion") && text.contains("codex_run"),
        "{text}"
    );
    let o = pipe(
        &exe,
        t.path(),
        "hook",
        "{\"hook_event_name\":\"Stop\",\"session_id\":\"none\"}",
    );
    assert!(o.status.success());
    axiom::goal::open(t.path(), "s", "wish", None).unwrap();
    let o = pipe(
        &exe,
        t.path(),
        "hook",
        &json!({"hook_event_name":"Stop","session_id":"s"}).to_string(),
    );
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["decision"], "block");
    let o = pipe(&exe, t.path(), "hook", &json!({"hook_event_name":"PreToolUse","session_id":"s","tool_name":"mcp__plugin_chronos_bridge__codex_run","tool_input":{}}).to_string());
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
    let fake = serde_json::to_string(&common::fake("fake_claude")).unwrap();
    let codex =
        serde_json::to_string(&common::fake_codex(&[&common::tested_codex_flag()])).unwrap();
    let o = Command::new(&exe)
        .arg("doctor")
        .env("AXIOM_HOME", t.path())
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .env("AXIOM_CLAUDE_CMD", &fake)
        .env("AXIOM_CODEX_CMD", &codex)
        .env("AXIOM_WSL_CMD", &fake)
        .env(
            "AXIOM_PWSH_CMD",
            serde_json::to_string(&vec!["pwsh"]).unwrap(),
        )
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
    let mut times = Vec::new();
    for _ in 0..20 {
        let now = Instant::now();
        assert!(pipe(&exe, t.path(), "hook", "{}").status.success());
        times.push(now.elapsed());
    }
    times.sort();
    println!("hook cold start median: {:?}", (times[9] + times[10]) / 2);
}
#[test]
fn orch_and_memory() {
    axiom::compose_graph();
    let t = common::temp();
    let store = t.path().join("store");
    for args in [
        vec!["init"],
        vec!["unit", "add", "u1", "--track", "core"],
        vec!["status"],
    ] {
        let o = command(t.path())
            .arg("orch")
            .arg("--store")
            .arg(&store)
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let o = command(t.path())
        .args(["orch", "--json", "status"])
        .env("ORCH_STORE", &store)
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).contains("u1"));
    let o = command(t.path())
        .args(["orch", "unit", "get", "nope"])
        .env("ORCH_STORE", &store)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("error:"));
    let o = command(t.path()).args(["orch", "status"]).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("orch: --store or ORCH_STORE is required"));
    axiom::memory::Memory::open(t.path()).unwrap();
    let db = rusqlite::Connection::open(t.path().join("memory/memory.db")).unwrap();
    db.execute("INSERT INTO entries (project, unit, title, summary, body, symbols, wish, files, project_dir, created) VALUES ('demo', 'u1', 'searchable title', 'searchable summary', 'searchable body', '[]', 'wish', '[]', '', 0)", []).unwrap();
    let o = command(t.path())
        .args(["memory", "search", "searchable", "--project", "demo"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("searchable"));
    for args in [vec!["memory", "get", "1"], vec!["memory", "digest", "demo"]] {
        let o = command(t.path()).args(args).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let _: Value = serde_json::from_slice(&o.stdout).unwrap();
    }
    let o = command(t.path())
        .args([
            "memory",
            "search",
            "searchable",
            "--project",
            "other",
            "--limit",
            "1",
        ])
        .output()
        .unwrap();
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["entries"].as_array().unwrap().len(), 0);
    db.execute("INSERT INTO entries (project, unit, title, summary, body, symbols, wish, files, project_dir, created) VALUES ('demo', 'u2', 'searchable second', '', '', '', '', '[]', '', 1)", []).unwrap();
    let o = command(t.path())
        .args([
            "memory",
            "search",
            "searchable",
            "--project",
            "demo",
            "--limit",
            "1",
        ])
        .output()
        .unwrap();
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["entries"].as_array().unwrap().len(), 1);
    let bad = t.path().join("file");
    std::fs::write(&bad, "x").unwrap();
    let o = command(&bad).current_dir(t.path()).args(["memory", "get", "1"]).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).starts_with("axiom: "));
}
#[test]
fn wish_usage_and_overrides() {
    let t = common::temp();
    for (args, message) in [
        (
            vec!["wish"],
            "axiom: wish: say what you want, e.g. axiom wish add a --stats flag to cli.py",
        ),
        (
            vec!["wish", "--no-architect"],
            "axiom: wish: say what you want, e.g. axiom wish add a --stats flag to cli.py",
        ),
        (
            vec!["unknown"],
            "axiom: unknown command or arguments: unknown",
        ),
        (vec![], "axiom: missing command"),
    ] {
        let o = command(t.path()).args(args).output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        assert_eq!(String::from_utf8_lossy(&o.stderr).trim_end(), message);
    }
    let o = command(t.path())
        .args(["wish", "--project", "does-not-exist", "x"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--project is not a directory"));
    let record = t.path().join("record.json");
    let o = command(t.path())
        .args(["wish", "--project"])
        .arg(t.path())
        .args(["--max-turns", "7", "text", "--model", "--max-turns"])
        .env(
            "AXIOM_CLAUDE_CMD",
            serde_json::to_string(&common::fake("fake_claude")).unwrap(),
        )
        .env("FAKE_CLAUDE_RECORD", &record)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(
        v["messages"][0]["message"]["content"][0]["text"],
        "/chronos:wish text --model --max-turns"
    );
    let argv = v["argv"].as_array().unwrap();
    let i = argv.iter().position(|v| v == "--max-turns").unwrap();
    assert_eq!(argv[i + 1], "7");
    assert_eq!(v["cwd"], t.path().to_string_lossy().as_ref());
}

#[test]
fn creative_and_resume_usage() {
    let t = common::temp();
    let record = t.path().join("record");
    for (args, expected) in [
        (vec!["wish", "--creative"], "/chronos:wish [creative]"),
        (
            vec!["wish", "--creative", "invent", "x"],
            "/chronos:wish [creative] invent x",
        ),
        (
            vec!["wish", "--creative", "--no-architect", "x"],
            "/chronos:wish [creative] x",
        ),
    ] {
        let project = common::temp();
        let o = command(t.path())
            .current_dir(project.path())
            .args(args)
            .env(
                "AXIOM_CLAUDE_CMD",
                serde_json::to_string(&common::fake("fake_claude")).unwrap(),
            )
            .env("FAKE_CLAUDE_RECORD", &record)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(o.status.success());
        let v: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
        assert_eq!(v["messages"][0]["message"]["content"][0]["text"], expected);
    }
    for args in [
        vec!["wish", "text", "--resume", "id"],
        vec!["wish", "--resume", "id", "--project", "."],
        vec!["wish", "--creative", "--resume", "id"],
        vec!["wish", "--resume", "id", "--astra"],
        vec!["wish", "--resume", "id", "--no-architect"],
        vec!["wish", "--resume", "id", "--resume", "id"],
        vec!["wish", "--resume"],
        vec!["wish", "--resume", "--max-turns", "3"],
    ] {
        let o = command(t.path()).current_dir(t.path()).args(&args).output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&o.stderr)
                .contains("axiom: --resume takes a session id and an optional message"),
            "{args:?}"
        );
    }
}

#[test]
fn resume_with_message() {
    let t = common::temp();
    let record = t.path().join("record");
    let session = "12345678-1234-1234-1234-123456789abc";
    for (args, expected) in [
        (
            vec![
                "wish",
                "--resume",
                session,
                "the",
                "binary",
                "--max-turns",
                "is fixed",
            ],
            "the binary --max-turns is fixed",
        ),
        (
            vec![
                "wish",
                "--max-turns",
                "3",
                "--resume",
                session,
                "--",
                "--go",
            ],
            "--go",
        ),
    ] {
        goal::open(&t.path(), session, "wish", t.path().to_str()).unwrap();
        goal::interrupt(t.path(), session, "stopped").unwrap();
        let o = command(t.path())
            .args(args)
            .env(
                "AXIOM_CLAUDE_CMD",
                serde_json::to_string(&common::fake("fake_claude")).unwrap(),
            )
            .env("FAKE_CLAUDE_RECORD", &record)
            .env("FAKE_CLAUDE_SCENARIO", "resume")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let v: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
        assert_eq!(v["messages"][0]["message"]["content"][0]["text"], expected);
        let argv = v["argv"].as_array().unwrap();
        let i = argv.iter().position(|v| v == "--resume").unwrap();
        assert_eq!(argv[i + 1], session);
        assert_eq!(
            goal::load(t.path(), session).unwrap().unwrap().status,
            "done"
        );
    }
}
#[test]
fn lint_exits_nonzero_on_a_fabricated_quote_and_zero_when_clean() {
    let temp = common::temp();
    let project = temp.path().join("proj");
    std::fs::create_dir_all(project.join("sub")).unwrap();
    std::fs::write(project.join("a.txt"), "the real line").unwrap();
    let research = temp.path().join("orchestrate/proj/research");
    std::fs::create_dir_all(&research).unwrap();
    let plan = research.join("plan-final.md");
    std::fs::write(&plan, "> \"the   real line\" - a.txt\n").unwrap();
    let run = || {
        command(temp.path())
            .args(["lint", "--project"])
            .arg(&project)
            .output()
            .unwrap()
    };
    let ok = run();
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    std::fs::write(&plan, "x\n> \"never written\" - a.txt\n").unwrap();
    let bad = run();
    assert_eq!(bad.status.code(), Some(1));
    let out = String::from_utf8_lossy(&bad.stdout);
    assert!(out.contains("fabricated_quote") && out.contains("plan-final.md line 2"), "{out}");
}
