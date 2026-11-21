use std::path::Path;

fn norm(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .replace(",)", ")")
        .replace(",}", "}")
        .replace(",>", ">")
        .replace(",]", "]")
}

fn source(path: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap_or_default()
}

fn missing(path: &str, needles: &[&str]) -> Vec<String> {
    let text = norm(&source(path));
    needles
        .iter()
        .filter(|needle| !text.contains(&norm(needle)))
        .map(|needle| format!("{path} lacks `{needle}`"))
        .collect()
}

fn require(path: &str, needles: &[&str]) {
    let missing = missing(path, needles);
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn base_events_defines_event() {
    require("src/base/events.rs", &["pub struct Event"]);
}

#[test]
fn base_mod_declares_events() {
    require("src/base/mod.rs", &["pub mod events;"]);
}

#[test]
fn orch_events_holds_only_reexports() {
    let path = "src/orch/events.rs";
    let text = source(path);
    let offending: Vec<_> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let line = line.trim();
            !line.is_empty()
                && !line.starts_with("//")
                && !line.starts_with("pub use crate::base::events::")
        })
        .take(5)
        .map(|(line, text)| format!("{path}:{}: {text}", line + 1))
        .collect();
    assert!(
        text.lines().next().is_some() && offending.is_empty(),
        "{path} must have at least one line and only base event reexports; offending lines:\n{}",
        offending.join("\n")
    );
}

fn absent(path: &str, needle: &str) -> Vec<String> {
    if norm(&source(path)).contains(&norm(needle)) {
        vec![format!("{path} still contains `{needle}`")]
    } else {
        Vec::new()
    }
}

#[test]
fn parse_timestamp_moved_to_base() {
    let mut problems = missing(
        "src/base/mod.rs",
        &["fn parse_timestamp(s:&str)->Option<i64>"],
    );
    problems.extend(absent("src/orch/receipts.rs", "fn parse_timestamp("));
    problems.extend(missing(
        "src/orch/receipts.rs",
        &["use crate::base::parse_timestamp"],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn wish_of_store_moved_to_base() {
    let mut problems = missing(
        "src/base/mod.rs",
        &["pub fn wish_of_store(store:&Path)->String"],
    );
    problems.extend(absent("src/orch/store.rs", "fn wish_of_store("));
    problems.extend(missing(
        "src/orch/store.rs",
        &["pub use crate::base::wish_of_store"],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn progress_events_in_base_events() {
    require("src/base/events.rs", &[
        "pub enum ProgressKind{WorkerStarted, CodexTurn, VerifyStart, VerifyEnd, MatrixStart, MatrixEnd",
        "pub struct Progress{pub kind:ProgressKind, pub unit:String, pub attempt:Option<String>, pub detail:Value",
        "pub fn append_progress(store:&Path, p:&Progress)->Res<Option<Event>>",
        "pub const WORKER_STARTED:&str",
        "pub const CODEX_TURN:&str",
        "pub const VERIFY_START:&str",
        "pub const VERIFY_END:&str",
        "pub const MATRIX_START:&str",
        "pub const MATRIX_END:&str",
    ]);
}

fn rust_files(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read src/base directory") {
        let path = entry.expect("read src/base entry").path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

fn tokens(text: &str) -> Vec<(&str, usize)> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut line = 1;
    while let Some((start, ch)) = chars.next() {
        if ch == '\n' {
            line += 1;
        }
        if ch.is_whitespace() {
            continue;
        }
        let mut end = start + ch.len_utf8();
        if ch.is_alphanumeric() || ch == '_' {
            while let Some(&(offset, next)) = chars.peek() {
                if !next.is_alphanumeric() && next != '_' {
                    break;
                }
                end = offset + next.len_utf8();
                chars.next();
            }
        }
        tokens.push((&text[start..end], line));
    }
    tokens
}

fn forbidden_references(text: &str) -> Vec<usize> {
    let tokens = tokens(text);
    let mut hits = Vec::new();
    for i in 0..tokens.len().saturating_sub(3) {
        if tokens[i].0 != "crate" || tokens[i + 1].0 != ":" || tokens[i + 2].0 != ":" {
            continue;
        }
        let (name, line) = tokens[i + 3];
        if name != "{" {
            if name != "base" {
                hits.push(line);
            }
            continue;
        }
        let mut depth = 1;
        let mut member_start = true;
        for &(token, line) in &tokens[i + 4..] {
            match token {
                "{" => depth += 1,
                "}" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                "," if depth == 1 => member_start = true,
                _ if depth == 1 && member_start => {
                    if token != "base" {
                        hits.push(line);
                    }
                    member_start = false;
                }
                _ => {}
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    hits
}

#[test]
fn keeps_base_free_of_other_modules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src/base"), &mut files);
    files.sort();
    let mut hits = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path).expect("read base Rust source");
        for line in forbidden_references(&text) {
            let relative = path.strip_prefix(root).expect("source within repo");
            hits.push(format!("{}:{line}", relative.display()));
        }
    }
    assert!(
        hits.is_empty(),
        "base references other modules:\n{}",
        hits.join("\n")
    );
}

#[test]
fn event_is_one_type() {
    fn same(e: axiom::base::events::Event) -> axiom::orch::events::Event {
        e
    }

    assert_eq!(
        std::any::TypeId::of::<axiom::base::events::Event>(),
        std::any::TypeId::of::<axiom::orch::events::Event>()
    );
    let store = tempfile::tempdir().unwrap();
    let event = axiom::base::events::append_event(
        store.path(),
        "same_type",
        None,
        None,
        serde_json::json!({}),
    )
    .unwrap();
    assert_eq!(same(event.clone()), event);
}

#[test]
fn append_round_trip_through_old_and_new_paths() {
    use axiom::{base::events as new, orch::events as old};

    let store = tempfile::tempdir().unwrap();
    let path = store.path();
    let file = path.join("events.jsonl");
    let first = old::append_event(
        path,
        "old_path",
        Some("module"),
        Some("unit"),
        serde_json::json!({"source": "orch"}),
    )
    .unwrap();
    assert_eq!(new::read_events(path, 0).unwrap(), vec![first.clone()]);
    let first_bytes = std::fs::read(&file).unwrap();
    let second = new::append_event(
        path,
        "new_path",
        None,
        None,
        serde_json::json!({"source": "base"}),
    )
    .unwrap();
    let expected = vec![first, second];
    assert_eq!(old::read_events(path, 0).unwrap(), expected);
    assert_eq!(new::read_events(path, 0).unwrap(), expected);
    let bytes = std::fs::read(&file).unwrap();
    assert!(bytes.starts_with(&first_bytes));
    let on_disk: Vec<new::Event> = std::str::from_utf8(&bytes)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(on_disk, expected);
    let mut files: Vec<_> = std::fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    files.sort();
    assert_eq!(
        files,
        vec![
            std::ffi::OsString::from("events.jsonl"),
            std::ffi::OsString::from("events.lock"),
            std::ffi::OsString::from("timestamp.lock"),
            std::ffi::OsString::from("timestamp.ms"),
        ]
    );
}

#[test]
fn wish_of_store_old_and_new_paths_agree() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("example-wish");
    assert_eq!(axiom::base::wish_of_store(&store), "example-wish");
    assert_eq!(
        axiom::base::wish_of_store(&store),
        axiom::orch::store::wish_of_store(&store)
    );
    assert_eq!(
        axiom::base::wish_of_store(&store),
        axiom::orch::wish_of_store(&store)
    );
}

#[test]
fn progress_kinds_round_trip() {
    use axiom::base::events::*;

    let kinds: std::collections::HashSet<_> = ProgressKind::ALL.into_iter().collect();
    assert_eq!(ProgressKind::ALL.len(), 6);
    assert_eq!(kinds.len(), 6);
    for kind in ProgressKind::ALL {
        assert_eq!(ProgressKind::parse(kind.as_str()), Some(kind));
    }
    assert_eq!(ProgressKind::parse("unknown"), None);
    for (constant, kind) in [
        (WORKER_STARTED, ProgressKind::WorkerStarted),
        (CODEX_TURN, ProgressKind::CodexTurn),
        (VERIFY_START, ProgressKind::VerifyStart),
        (VERIFY_END, ProgressKind::VerifyEnd),
        (MATRIX_START, ProgressKind::MatrixStart),
        (MATRIX_END, ProgressKind::MatrixEnd),
    ] {
        assert_eq!(constant, kind.as_str());
    }
    assert_eq!(
        serde_json::to_string(&ProgressKind::CodexTurn).unwrap(),
        "\"codex_turn\""
    );
    assert_eq!(
        serde_json::from_str::<ProgressKind>("\"codex_turn\"").unwrap(),
        ProgressKind::CodexTurn
    );
}

#[test]
fn append_progress_persists_event_fields() {
    use axiom::base::events::{append_progress, read_events, Progress, ProgressKind};

    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let file = store.join("events.jsonl");
    let progress = Progress {
        kind: ProgressKind::CodexTurn,
        unit: "unit".into(),
        attempt: Some("attempt".into()),
        detail: serde_json::json!({"turn": 1}),
    };
    let first = append_progress(&store, &progress).unwrap().unwrap();
    assert_eq!(first.kind, "codex_turn");
    assert_eq!(first.unit.as_deref(), Some("unit"));
    assert_eq!(first.data, serde_json::json!({"attempt":"attempt", "detail":{"turn":1}}));
    let bytes = std::fs::read(&file).unwrap();
    let second = append_progress(&store, &progress).unwrap().unwrap();
    assert_eq!(second.seq, first.seq + 1);
    assert!(std::fs::read(&file).unwrap().starts_with(&bytes));
    assert_eq!(read_events(&store, 0).unwrap(), vec![first, second]);
}

#[test]
fn s2_goal_closure_moved_to_base() {
    let mut problems = missing("src/base/mod.rs", &["pub mod goal;"]);
    problems.extend(missing(
        "src/base/goal.rs",
        &[
            "pub struct Goal {",
            "pub struct Interjection {",
            "pub struct Batch {",
            "pub enum BatchEnd {",
            "pub struct Waited {",
        ],
    ));
    problems.extend(absent("src/goal/mod.rs", "pub struct Goal {"));
    problems.extend(absent("src/goal/mod.rs", "pub struct Interjection {"));
    let _: fn(axiom::goal::Goal) -> axiom::base::goal::Goal = |goal| goal;
    let _: fn(axiom::goal::Interjection) -> axiom::base::goal::Interjection =
        |interjection| interjection;
    problems.extend(absent("src/goal/batch.rs", "pub struct Batch {"));
    problems.extend(absent("src/goal/batch.rs", "pub enum BatchEnd {"));
    problems.extend(absent("src/goal/batch.rs", "pub struct Waited {"));
    problems.extend(missing(
        "src/goal/batch.rs",
        &["pub use crate::base::goal::{Batch, BatchEnd, Waited};"],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn s2_wish_store_moved_to_base() {
    let mut problems = missing(
        "src/base/mod.rs",
        &[
            "pub fn is_wish_id(id: &str) -> bool",
            "pub fn wish_store(home: &Path, project: &str, wish_id: Option<&str>) -> Res<PathBuf>",
        ],
    );
    problems.extend(absent("src/orch/store.rs", "fn is_wish_id("));
    problems.extend(absent("src/orch/store.rs", "fn wish_store("));
    problems.extend(missing(
        "src/orch/store.rs",
        &[
            "pub use crate::base::is_wish_id;",
            "pub use crate::base::wish_store;",
        ],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn s2_max_read_lines_moved_to_base() {
    let mut problems = missing(
        "src/base/mod.rs",
        &["pub(crate) const MAX_READ_LINES: u64 = 500;"],
    );
    problems.extend(absent("src/hook/mod.rs", "const MAX_READ_LINES:"));
    problems.extend(missing(
        "src/hook/mod.rs",
        &["pub(crate) use crate::base::MAX_READ_LINES;"],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn s2_laya_dir_moved_to_base() {
    let mut problems = missing(
        "src/base/mod.rs",
        &["pub fn laya_dir(home: &Path) -> PathBuf"],
    );
    problems.extend(absent("src/laya/mod.rs", "fn laya_dir("));
    problems.extend(missing(
        "src/laya/mod.rs",
        &["pub use crate::base::laya_dir;"],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn s2_comma_moved_to_base() {
    let mut problems = missing(
        "src/base/mod.rs",
        &["pub(crate) fn comma(n: u64) -> String"],
    );
    problems.extend(absent("src/session/render.rs", "fn comma("));
    problems.extend(missing(
        "src/session/render.rs",
        &["pub(crate) use crate::base::comma;"],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn goal_types_are_one_type() {
    use std::any::TypeId;

    fn same_goal(g: axiom::base::goal::Goal) -> axiom::goal::Goal {
        g
    }
    fn same_interjection(g: axiom::base::goal::Interjection) -> axiom::goal::Interjection {
        g
    }
    fn same_batch(g: axiom::base::goal::Batch) -> axiom::goal::Batch {
        g
    }
    fn same_batch_end(g: axiom::base::goal::BatchEnd) -> axiom::goal::BatchEnd {
        g
    }
    fn same_waited(g: axiom::base::goal::Waited) -> axiom::goal::Waited {
        g
    }

    let goal = same_goal(
        serde_json::from_value(serde_json::json!({"wish": "move types", "status": "active"}))
            .unwrap(),
    );
    assert_eq!(goal.wish, "move types");
    let interjection = same_interjection(axiom::base::goal::Interjection {
        id: Some("i-1".into()),
        prompt: "continue".into(),
        prior_status: "active".into(),
        prior_note: None,
        amendment_index: None,
    });
    assert_eq!(interjection.prompt, "continue");
    let batch = same_batch(axiom::base::goal::Batch {
        progress_file: "progress.json".into(),
        marker_file: "done".into(),
        pid: 42,
    });
    let end = same_batch_end(axiom::base::goal::BatchEnd::Finished);
    let waited = same_waited(axiom::base::goal::Waited {
        note: "waiting".into(),
        batch: Some(batch),
        end: Some(end),
    });
    assert_eq!(waited.batch.unwrap().pid, 42);
    assert_eq!(waited.end, Some(axiom::goal::BatchEnd::Finished));

    assert_eq!(
        TypeId::of::<axiom::base::goal::Goal>(),
        TypeId::of::<axiom::goal::Goal>()
    );
    assert_eq!(
        TypeId::of::<axiom::base::goal::Interjection>(),
        TypeId::of::<axiom::goal::Interjection>()
    );
    assert_eq!(
        TypeId::of::<axiom::base::goal::Batch>(),
        TypeId::of::<axiom::goal::Batch>()
    );
    assert_eq!(
        TypeId::of::<axiom::base::goal::BatchEnd>(),
        TypeId::of::<axiom::goal::BatchEnd>()
    );
    assert_eq!(
        TypeId::of::<axiom::base::goal::Waited>(),
        TypeId::of::<axiom::goal::Waited>()
    );
}

#[test]
fn goal_json_round_trip_through_old_and_new_paths() {
    let batch = serde_json::json!({
        "progress_file": "progress.json",
        "marker_file": "done",
        "pid": 42
    });
    let interjection = serde_json::json!({
        "id": "i-1",
        "prompt": "continue",
        "prior_status": "active",
        "prior_note": "previous note",
        "amendment_index": 0
    });
    let full = serde_json::json!({
        "wish": "move types",
        "wish_id": "w-1730000000000-abcdef",
        "turn_limit": 10,
        "need_bytes": 1024,
        "cwd": "project",
        "status": "waiting",
        "amendments": ["keep behavior"],
        "note": "current note",
        "batch": batch.clone(),
        "waited": {"note": "waiting", "batch": batch, "end": "finished"},
        "project": "project",
        "mode": "research",
        "mode_locked": true,
        "asked": true,
        "dispatched": true,
        "reason": "review",
        "interjection": interjection.clone(),
        "queued": [interjection],
        "interjection_counter": 1,
        "provenance": [{"source": "test"}],
        "extra": {"preserved": true}
    });
    let old: axiom::goal::Goal = serde_json::from_value(full.clone()).unwrap();
    let new: axiom::base::goal::Goal = serde_json::from_value(full.clone()).unwrap();
    assert_eq!(serde_json::to_value(&old).unwrap(), full);
    assert_eq!(serde_json::to_value(&new).unwrap(), full);
    assert_eq!(
        serde_json::to_vec(&old).unwrap(),
        serde_json::to_vec(&new).unwrap()
    );

    let minimal = serde_json::json!({"wish": "move types", "status": "active"});
    let expected = serde_json::json!({
        "wish": "move types", "status": "active", "cwd": null, "amendments": []
    });
    let old: axiom::goal::Goal = serde_json::from_value(minimal.clone()).unwrap();
    let new: axiom::base::goal::Goal = serde_json::from_value(minimal).unwrap();
    assert_eq!(serde_json::to_value(&old).unwrap(), expected);
    assert_eq!(serde_json::to_value(&new).unwrap(), expected);
    assert_eq!(
        serde_json::to_vec(&old).unwrap(),
        serde_json::to_vec(&new).unwrap()
    );
}

#[test]
fn wish_store_old_and_new_paths_agree() {
    let home = tempfile::tempdir().unwrap();
    let valid = "w-1730000000000-abcdef";
    let invalid = "invalid";
    for id in [None, Some(valid), Some(invalid)] {
        let old = axiom::orch::wish_store(home.path(), "project", id);
        let new = axiom::base::wish_store(home.path(), "project", id);
        assert_eq!(old, new);
        match id {
            None => assert_eq!(new.unwrap(), home.path().join("orchestrate/project")),
            Some(id) if id == valid => {
                assert_eq!(
                    new.unwrap(),
                    home.path().join("orchestrate/project").join(id)
                );
            }
            Some(id) => {
                let error = new.unwrap_err();
                assert_eq!(error.kind, "invalid_argument");
                assert_eq!(error.message, format!("invalid wish id: {id:?}"));
            }
        }
    }
    for (id, expected) in [(valid, true), (invalid, false)] {
        assert_eq!(axiom::orch::is_wish_id(id), axiom::base::is_wish_id(id));
        assert_eq!(axiom::base::is_wish_id(id), expected);
    }
}

#[test]
fn laya_dir_old_and_new_paths_agree() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        axiom::laya::laya_dir(home.path()),
        axiom::base::laya_dir(home.path())
    );
    assert_eq!(axiom::base::laya_dir(home.path()), home.path().join("laya"));
}
