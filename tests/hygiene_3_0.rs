use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

fn doctor_graph_index_line(home: &Path) -> String {
    let missing_command = serde_json::to_string(&[home.join("missing-tool")]).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_axiom"));
    command
        .arg("doctor")
        .current_dir(home)
        .env("AXIOM_HOME", home)
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .env("PATH", "")
        .stdin(Stdio::null());
    for name in [
        "AXIOM_CLAUDE_CMD",
        "AXIOM_CODEX_CMD",
        "AXIOM_AGY_CMD",
        "AXIOM_PWSH_CMD",
        "AXIOM_WSL_CMD",
    ] {
        command.env(name, &missing_command);
    }
    let output = command.output().expect("run the axiom doctor binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    stdout
        .lines()
        .find(|line| {
            let mut words = line.split_whitespace();
            words.next();
            words.next() == Some("graph") && words.next() == Some("index")
        })
        .unwrap_or_else(|| {
            panic!(
                "doctor omitted the graph index line (status {}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
                output.status
            )
        })
        .to_owned()
}

#[test]
fn doctor_fresh_home_says_not_built_yet() {
    let home = tempfile::tempdir().unwrap();
    assert!(!home.path().join("memory/memory.db").exists());

    let line = doctor_graph_index_line(home.path());

    assert!(
        line.contains("not built yet"),
        "H1: a home without a graph database must say 'not built yet': {line}"
    );
    assert!(
        !line.contains("corrupt"),
        "H1: missing is not corrupt: {line}"
    );
}

#[test]
fn doctor_db_without_g_meta_says_not_built_yet() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(home.path().join("memory")).unwrap();
    let db = rusqlite::Connection::open(home.path().join("memory/memory.db")).unwrap();
    db.execute_batch("CREATE TABLE fixture (id INTEGER PRIMARY KEY);")
        .unwrap();
    let integrity: String = db
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    let has_g_meta: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='g_meta')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!has_g_meta);
    drop(db);

    let line = doctor_graph_index_line(home.path());

    assert!(
        line.contains("not built yet"),
        "H2: a valid database without g_meta must say 'not built yet': {line}"
    );
    assert!(
        !line.contains("corrupt"),
        "H2: a missing graph schema is not corrupt: {line}"
    );
}

#[test]
fn doctor_truncated_g_meta_reports_corrupt() {
    axiom::compose_graph();
    let home = tempfile::tempdir().unwrap();
    axiom::graph::GraphStore::open(home.path()).unwrap();
    let db = rusqlite::Connection::open(home.path().join("memory/memory.db")).unwrap();
    db.execute("DELETE FROM g_meta", []).unwrap();
    drop(db);

    let line = doctor_graph_index_line(home.path());
    assert!(line.contains("corrupt"), "{line}");
    assert!(!line.contains("not built yet"), "{line}");
}

#[test]
fn doctor_invalid_schema_or_fts_reports_corrupt() {
    axiom::compose_graph();
    for sql in [
        "UPDATE g_meta SET schema_version = schema_version + 1",
        "DROP TABLE g_fts",
    ] {
        let home = tempfile::tempdir().unwrap();
        axiom::graph::GraphStore::open(home.path()).unwrap();
        let db = rusqlite::Connection::open(home.path().join("memory/memory.db")).unwrap();
        db.execute_batch(sql).unwrap();
        drop(db);

        let line = doctor_graph_index_line(home.path());
        assert!(line.contains("corrupt"), "{sql}: {line}");
        assert!(!line.contains("not built yet"), "{sql}: {line}");
    }
}

#[test]
fn doctor_invalid_database_reports_corrupt() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(home.path().join("memory")).unwrap();
    fs::write(
        home.path().join("memory/memory.db"),
        b"not a SQLite database",
    )
    .unwrap();

    let line = doctor_graph_index_line(home.path());
    assert!(line.contains("corrupt"), "{line}");
    assert!(!line.contains("not built yet"), "{line}");
}

#[test]
fn tectonic_resolution_order() {
    const EXPECTED: &str = "HYGIENE_TECTONIC_EXPECTED";
    if let Ok(raw) = std::env::var(EXPECTED) {
        let expected: Vec<String> = serde_json::from_str(&raw).unwrap();
        let result = axiom::paper::tectonic::find(&axiom::base::axiom_home().unwrap());
        if expected.is_empty() {
            assert_eq!(result.unwrap_err().kind, "not_installed");
            assert!(axiom::paper::tectonic::find_for_tests().is_none());
        } else {
            assert_eq!(result.unwrap().argv, expected);
            assert_eq!(
                axiom::paper::tectonic::find_for_tests().map(|t| t.argv),
                Some(expected),
                "H3: test discovery must follow the runtime configuration order"
            );
        }
        return;
    }

    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let commands: Vec<Vec<String>> = ["env-tectonic", "settings-tectonic", "tectonic"]
        .into_iter()
        .map(|name| {
            let executable = bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            fs::write(&executable, b"discovery fixture; never executed").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
            }
            vec![executable.to_string_lossy().into_owned()]
        })
        .collect();
    let mut env_command = commands[0].clone();
    env_command.push("--env-option".into());
    let mut settings_command = commands[1].clone();
    settings_command.push("--settings-option".into());
    let settings = home.path().join("paper/settings.json");
    fs::create_dir(settings.parent().unwrap()).unwrap();
    fs::write(
        &settings,
        serde_json::to_vec(&serde_json::json!({"tectonic": settings_command})).unwrap(),
    )
    .unwrap();

    let mut failures = Vec::new();
    for (stage, expected) in [
        env_command.clone(),
        settings_command,
        commands[2].clone(),
        vec![],
    ]
    .into_iter()
    .enumerate()
    {
        if stage == 2 {
            fs::remove_file(&settings).unwrap();
        }
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "tectonic_resolution_order", "--nocapture"])
            .current_dir(home.path())
            .env("AXIOM_HOME", home.path())
            .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
            .env("PATH", if stage == 3 { Path::new("") } else { &bin })
            .env("PATHEXT", ".exe")
            .env(EXPECTED, serde_json::to_string(&expected).unwrap())
            .env_remove("AXIOM_TECTONIC_CMD")
            .stdin(Stdio::null());
        if stage == 0 {
            command.env(
                "AXIOM_TECTONIC_CMD",
                serde_json::to_string(&env_command).unwrap(),
            );
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            failures.push(format!("stage {stage}:\n{stdout}\n{stderr}"));
        } else if stage == 3 && !stderr.contains("Tectonic unavailable") {
            failures.push(format!("H4: missing Tectonic must be visible: {stderr}"));
        }
    }
    assert!(failures.is_empty(), "H3/H4: {}", failures.join("\n"));
}

#[test]
fn no_drive_letter_path_in_tectonic_sources() {
    fn scan(
        tokens: proc_macro2::TokenStream,
        pattern: &regex::Regex,
        path: &str,
        violations: &mut Vec<String>,
    ) {
        for token in tokens {
            match token {
                proc_macro2::TokenTree::Group(group) => {
                    scan(group.stream(), pattern, path, violations);
                }
                proc_macro2::TokenTree::Literal(token) => {
                    if let Ok(literal) = syn::parse_str::<syn::Lit>(&token.to_string()) {
                        let value = match literal {
                            syn::Lit::Str(value) => value.value(),
                            syn::Lit::ByteStr(value) => {
                                String::from_utf8_lossy(&value.value()).into_owned()
                            }
                            _ => continue,
                        };
                        if pattern.is_match(&value) {
                            violations
                                .push(format!("{path}:{}: {value:?}", token.span().start().line));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let drive_path = regex::Regex::new(r"[A-Za-z]:[/\\]").unwrap();
    let mut violations = Vec::new();
    for (path, source) in [
        ("build.rs", include_str!("../build.rs")),
        (
            "src/paper/tectonic.rs",
            include_str!("../src/paper/tectonic.rs"),
        ),
    ] {
        let tokens = source.parse().expect("tokenise Tectonic source");
        scan(tokens, &drive_path, path, &mut violations);
    }
    assert!(
        violations.is_empty(),
        "drive-letter paths in Tectonic sources:\n{}",
        violations.join("\n")
    );
}
