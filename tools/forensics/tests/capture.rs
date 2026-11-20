#[test]
fn stall_alert_captures_artifact() {
    let s = Store::new();
    s.start("dispatcher");
    s.tick(START + 1, false);
    let artifact = s.status()["stuck"][0]["forensics"]
        .as_str()
        .map(std::path::PathBuf::from);
    assert!(
        artifact.is_some_and(|dir| dir.starts_with(s.path().join("forensics"))
            && dir.join("events.jsonl").is_file()
            && dir.join("capture.json").is_file()),
        "stall keeps a forensics manifest and store snapshot"
    );
}

#[test]
fn forensics_summary_bounded() {
    let stacks = (0..50)
        .map(|i| format!("thread {i}\n[<00>] {i}{}", "x".repeat(300)))
        .collect::<Vec<_>>()
        .join("\n");
    let summary = axiom::orch::forensics::summarize_stacks(&stacks);
    let rows = summary["top_frames"].as_array().unwrap();
    assert_eq!(
        summary["distinct_frames"], 50,
        "the reducer counts all distinct frames"
    );
    assert!(
        rows.len() == 10
            && rows
                .iter()
                .all(|r| r["frame"].as_str().unwrap_or("").len() <= 160),
        "only bounded frame summaries are returned"
    );
}

#[test]
fn events_and_receipts_loaded_one_row_per_record() {
    let s = Store::new();
    s.start("codex");
    s.event("heartbeat", START + 1, json!({}));
    s.receipt("open", None);
    s.receipt("settle", Some("completed"));
    for name in ["events.jsonl", "receipts/attempts.jsonl"] {
        let path = s.path().join(name);
        let original = fs::read(&path).unwrap();
        let result = axiom::orch::forensics::query::inspect(&path).unwrap();
        assert_eq!(
            result["query"], "records_by_kind",
            "the query name is recorded with its rows"
        );
        assert_eq!(
            result["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["value"].as_u64().unwrap())
                .sum::<u64>(),
            2,
            "each source record contributes exactly once"
        );
        assert_eq!(
            fs::read(&path).unwrap(),
            original,
            "querying must not mutate the capture"
        );
    }
}

#[test]
fn test_format_detected_and_large_artifact_never_inlined() {
    let s = Store::new();
    let path = s.path().join("unknown.data");
    let large = "untrusted frame name".repeat(30_000);
    fs::write(
        &path,
        json!({"traceEvents":[{"ph":"X","name":large,"dur":42}]}).to_string(),
    )
    .unwrap();
    let result = axiom::orch::forensics::query::inspect(&path).unwrap();
    assert_eq!(
        result["format"], "trace_json",
        "content identifies a trace despite its filename"
    );
    assert!(
        result.to_string().len() < 512,
        "large artifacts are never inlined into the report"
    );
}

#[test]
fn test_hot_path_query_recorded_with_result_rows() {
    let s = Store::new();
    let path = s.path().join("profile.cpuprofile");
    fs::write(&path, json!({"nodes":[{"id":1,"callFrame":{"functionName":"root"},"children":[2]},{"id":2,"callFrame":{"functionName":"hot","url":"app.js","lineNumber":9}}],"samples":[2,1,2],"timeDeltas":[40,2,60]}).to_string()).unwrap();
    let result = axiom::orch::forensics::query::inspect(&path).unwrap();
    assert_eq!(
        result["query"], "top_self_time_us",
        "the hot-path query is named"
    );
    assert_eq!(
        result["rows"][0],
        json!({"name":"hot","value":100}),
        "sample deltas score the hottest frame"
    );
    assert_eq!(
        result["hot_path"][0]["url"], "app.js",
        "the hot frame is attributed to source"
    );
    assert_eq!(
        result["hot_path"][1]["frame"], "root",
        "the hot path walks from the leaf to its caller"
    );
}

#[test]
fn heap_query_finds_a_strong_shortest_retainer_chain() {
    let s = Store::new();
    let path = s.path().join("heap.heapsnapshot");
    let bytes = json!({"snapshot":{"meta":{"node_fields":["type","name","id","self_size","edge_count"],
        "edge_fields":["type","name_or_index","to_node"],"edge_types":[["property","weak"],"string_or_number","node"]}},
        "nodes":[0,0,1,0,2, 0,1,2,100,0, 0,2,3,1,1], "edges":[1,3,5, 0,4,10, 0,5,5],
        "strings":["GC roots","leak","owner","weakShortcut","global","cache"]}).to_string();
    fs::write(&path, &bytes).unwrap();
    let result = axiom::orch::forensics::query::inspect(&path).unwrap();
    assert_eq!(
        result["retainer_chain"]["rows"],
        json!([
            {"id":1,"name":"GC roots","via":null}, {"id":3,"name":"owner","via":"global"}, {"id":2,"name":"leak","via":"cache"}
        ]),
        "heap query must ignore the shorter weak edge and prove the strong root path"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), bytes);
}

#[test]
fn minidump_reduces_threads_without_claiming_symbolized_frames() {
    let s = Store::new();
    let path = s.path().join("stack.dmp");
    let mut dump = vec![0; 96];
    dump[..4].copy_from_slice(b"MDMP");
    for (at, n) in [
        (4, 0xA793_u32),
        (8, 1),
        (12, 32),
        (32, 3),
        (36, 52),
        (40, 44),
        (44, 1),
        (48, 42),
        (72, 0x2000),
        (80, 0),
        (84, 96),
    ] {
        dump[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    fs::write(&path, &dump).unwrap();
    let result = axiom::orch::forensics::query::inspect(&path).unwrap();
    assert_eq!(
        result["rows"][0],
        json!({"thread_id":42,"stack_start":"0x2000","stack_bytes":0,"context_bytes":0}),
        "minidump reduction must report captured thread stack metadata"
    );
    assert_eq!(result["symbolization"]["tool"], "WinDbg (cdb.exe)");
    assert_eq!(fs::read(path).unwrap(), dump);
}

#[test]
fn forensics_captures_live_stacks_via_debugger_and_summarizes_windbg_frames() {
    let s = Store::new();
    let dir = tempfile::tempdir().unwrap();
    let fake_dbg = if cfg!(windows) {
        let p = dir.path().join("fake-cdb.cmd");
        fs::write(
            &p,
            "@echo off\r\necho Microsoft (R) Windows Debugger Version 10.0\r\necho    0  Id: 1.2 Suspend: 1 Unfrozen\r\necho Child-SP          RetAddr               Call Site\r\necho 00000039`8c6ff9e8 00007ffa`655b4d0e     ntdll!NtWaitForWorkViaWorkerFactory+0x14\r\necho 00000039`8c6ffd50 00007ffa`65659c5c     KERNEL32!BaseThreadInitThunk+0x17\r\necho quit:\r\n",
        )
        .unwrap();
        p
    } else {
        let p = dir.path().join("fake-cdb");
        fs::write(
            &p,
            "#!/bin/sh\nprintf 'Microsoft (R) Windows Debugger Version 10.0\\n   0  Id: 1.2 Suspend: 1 Unfrozen\\nChild-SP          RetAddr               Call Site\\n00000039`8c6ff9e8 00007ffa`655b4d0e     ntdll!NtWaitForWorkViaWorkerFactory+0x14\\n00000039`8c6ffd50 00007ffa`65659c5c     KERNEL32!BaseThreadInitThunk+0x17\\nquit:\\n'\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    };
    let pid = std::process::id();
    let token = axiom::orch::forensics::process_start_token(pid).unwrap();
    let out = axiom::orch::forensics::capture_with_debugger(
        s.path(),
        &json!({"why":"no_progress"}),
        Some((pid, token)),
        Some(&fake_dbg),
    )
    .unwrap();
    let manifest: Value =
        serde_json::from_slice(&fs::read(out.join("capture.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["stacks"]["status"], "captured",
        "debugger capture must record captured stacks: {manifest}"
    );
    assert_eq!(
        manifest["stacks"]["file"], "debugger-stacks.txt",
        "debugger capture must persist debugger-stacks.txt: {manifest}"
    );
    let frames = manifest["stacks"]["summary"]["top_frames"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        frames
            .iter()
            .any(|f| f["frame"] == "ntdll!NtWaitForWorkViaWorkerFactory+0x14"),
        "WinDbg stack summary must extract normalized Call Site frames: {frames:?}"
    );

    let bad = axiom::orch::forensics::capture_with_debugger(
        s.path(),
        &json!({"why":"no_progress"}),
        Some((pid, token.wrapping_add(1))),
        Some(&fake_dbg),
    )
    .unwrap();
    let bad_manifest: Value =
        serde_json::from_slice(&fs::read(bad.join("capture.json")).unwrap()).unwrap();
    assert_eq!(
        bad_manifest["stacks"]["status"], "not_run",
        "mismatched process start token must refuse debugger attach"
    );

    #[cfg(windows)]
    {
        let debugger = if std::env::var("AXIOM_TEST_LIVE_CDB").as_deref() == Ok("1") {
            axiom::orch::forensics::find_windows_debugger()
                .expect("AXIOM_TEST_LIVE_CDB=1 requires an installed Windows debugger")
        } else {
            let fixture_cdb = dir.path().join("cdb.exe");
            fs::write(&fixture_cdb, b"debugger discovery fixture").unwrap();
            let cdb = axiom::orch::forensics::find_windows_debugger_in(dir.path());
            assert_eq!(
                cdb.as_deref(),
                Some(fixture_cdb.as_path()),
                "default debugger discovery must select cdb.exe from the temporary search root"
            );
            fake_dbg
        };
        let mut child = axiom::base::proc::cmd("cmd.exe")
            .args(["/d", "/q"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let cpid = child.id();
        let ctoken = axiom::orch::forensics::process_start_token(cpid).unwrap();
        let live = axiom::orch::forensics::capture_with_debugger(
            s.path(),
            &json!({"why":"live_windows_check"}),
            Some((cpid, ctoken)),
            Some(&debugger),
        );
        let _ = child.kill();
        let _ = child.wait();
        let live_dir = live.unwrap();
        let live_manifest: Value =
            serde_json::from_slice(&fs::read(live_dir.join("capture.json")).unwrap()).unwrap();
        assert_eq!(
            live_manifest["stacks"]["status"], "captured",
            "debugger must capture the owned Windows child's stack evidence: {live_manifest}"
        );
        assert!(
            !live_manifest["stacks"]["summary"]["top_frames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .is_empty(),
            "live Windows stack capture must yield summarized frames: {live_manifest}"
        );
    }
}

#[test]
fn continuation_debugger_banner_alone_is_inconclusive() {
    let s = Store::new();
    let dbg = s.path().join(if cfg!(windows) {
        "empty-cdb.cmd"
    } else {
        "empty-cdb"
    });
    fs::write(
        &dbg,
        if cfg!(windows) {
            "@echo off\r\necho Windows Debugger\r\n"
        } else {
            "#!/bin/sh\necho 'Windows Debugger'\n"
        },
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dbg, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let pid = std::process::id();
    let token = axiom::orch::forensics::process_start_token(pid).unwrap();
    let dir =
        axiom::orch::forensics::capture_with_debugger(s.path(), &Value::Null, Some((pid, token)), Some(&dbg))
            .unwrap();
    let readout: Value = serde_json::from_slice(&fs::read(dir.join("capture.json")).unwrap()).unwrap();
    assert_ne!(
        readout["stacks"]["status"], "captured",
        "a successful debugger exit without a stack frame must stay inconclusive"
    );
    let mut header = [0u8; 32];
    header[..4].copy_from_slice(b"MDMP");
    header[4..8].copy_from_slice(&0xa793_u32.to_le_bytes());
    let dump = s.path().join("empty.dmp");
    fs::write(&dump, header).unwrap();
    let inspected = axiom::orch::forensics::query::inspect_with_debugger(&dump, &dbg).unwrap();
    assert_ne!(
        inspected["symbolization"]["status"], "captured",
        "an empty debugger stream cannot prove dump symbolization"
    );
}

#[test]
fn minidump_query_with_debugger_records_symbolized_stacks_without_mutating_dump() {
    let s = Store::new();
    let path = s.path().join("stack.dmp");
    let mut dump = vec![0; 96];
    dump[..4].copy_from_slice(b"MDMP");
    for (at, n) in [
        (4, 0xA793_u32),
        (8, 1),
        (12, 32),
        (32, 3),
        (36, 52),
        (40, 44),
        (44, 1),
        (48, 42),
        (72, 0x2000),
        (80, 0),
        (84, 96),
    ] {
        dump[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    fs::write(&path, &dump).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let fake_dbg = if cfg!(windows) {
        let p = dir.path().join("fake-cdb-dump.cmd");
        fs::write(
            &p,
            "@echo off\r\necho 00000039`8c6ff9e8 00007ffa`655b4d0e     axiom!orch::watch::tick+0x42\r\necho quit:\r\n",
        )
        .unwrap();
        p
    } else {
        let p = dir.path().join("fake-cdb-dump");
        fs::write(
            &p,
            "#!/bin/sh\nprintf '00000039`8c6ff9e8 00007ffa`655b4d0e     axiom!orch::watch::tick+0x42\\nquit:\\n'\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        p
    };
    let result = axiom::orch::forensics::query::inspect_with_debugger(&path, &fake_dbg).unwrap();
    assert_eq!(
        result["symbolization"]["status"], "captured",
        "minidump debugger query must record captured symbolization: {result}"
    );
    assert!(
        result["symbolization"]["summary"]["top_frames"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .any(|f| f["frame"] == "axiom!orch::watch::tick+0x42"),
        "minidump debugger query must summarize unwound frames: {result}"
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        dump,
        "minidump debugger query must never mutate the captured dump"
    );
}
