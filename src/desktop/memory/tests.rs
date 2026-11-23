use super::*;
    use std::prelude::v1::test;

    fn entry(id: i64, project: &str, title: &str, body: &str, stale: bool) -> MemoryEntry {
        MemoryEntry {
            id,
            project: project.to_owned().into(),
            title: title.to_owned().into(),
            body: body.to_owned().into(),
            stale,
            wish: SharedString::default(),
            confirmed: SharedString::default(),
            corrected: false,
            graph: None,
        }
    }

    fn sample() -> Vec<MemoryEntry> {
        vec![
            entry(33, "project-a", "CRLF breaks doc tests", "Read with CRLF tolerance", true),
            entry(48, "project-b", "Stop hook blocks idle turns", "Polling wastes turns", false),
            entry(41, "project-c", "Page images beat tiles", "單頁 300 dpi 比拼貼便宜", false),
        ]
    }

    #[test]
    fn newest_recorded_first() {
        assert_eq!(visible_memories(&sample(), None, &[]), vec![1, 2, 0]);
    }

    #[test]
    fn filters_by_project() {
        assert_eq!(visible_memories(&sample(), Some("project-c"), &[]), vec![2]);
        assert!(visible_memories(&sample(), Some("nope"), &[]).is_empty());
    }

    #[test]
    fn search_covers_title_body_and_project() {
        let memory = sample();
        assert_eq!(visible_memories(&memory, None, &search_terms("crlf")), vec![0]);
        assert_eq!(visible_memories(&memory, None, &search_terms("polling")), vec![1]);
        assert_eq!(visible_memories(&memory, None, &search_terms("拼貼")), vec![2]);
        assert_eq!(visible_memories(&memory, None, &search_terms("project-b")), vec![1]);
    }

    #[test]
    fn project_and_search_combine() {
        let memory = sample();
        assert_eq!(
            visible_memories(&memory, Some("project-b"), &search_terms("stop")),
            vec![1]
        );
        assert!(visible_memories(&memory, Some("project-c"), &search_terms("stop")).is_empty());
    }

    #[test]
    fn project_counts_are_sorted_and_tallied() {
        let mut memory = sample();
        memory.push(entry(7, "project-c", "x", "y", false));
        let counts = project_counts(&memory);
        let names: Vec<&str> = counts.iter().map(|(name, _)| name.as_ref()).collect();
        assert_eq!(names, ["project-a", "project-b", "project-c"]);
        assert_eq!(counts[2].1, 2);
    }

    #[test]
    fn no_memories_give_no_projects() {
        assert!(project_counts(&[]).is_empty());
    }

    #[test]
    fn search_also_finds_the_wish_an_entry_came_from() {
        let mut memory = sample();
        memory[1].wish = "make the nightly report faster".into();
        assert_eq!(visible_memories(&memory, None, &search_terms("nightly")), vec![1]);
    }

    fn failure(id: u64) -> AppError {
        AppError { id, action: crate::desktop::model::Action::CorrectMemory, session: None, message: "disk full".into() }
    }

    #[test]
    fn a_correction_is_kept_until_saved_and_a_failure_can_be_retried() {
        let mut c = Corrections::default();
        let old = "old text";
        c.submit(7, "my edit".into(), 0);
        c.settle(|_| Some(old.to_owned()), &[]);
        assert_eq!(c.start_text(7, old), "my edit");
        c.settle(|_| Some(old.to_owned()), &[failure(1)]);
        assert!(c.sent.is_empty());
        assert_eq!(c.drafts.get(&7).map(String::as_str), Some("my edit"));
        assert_eq!(c.start_text(7, old), "my edit");
        c.submit(7, "my edit".into(), 1);
        c.settle(|_| Some("my edit".to_owned()), &[failure(1)]);
        assert!(c.sent.is_empty() && c.drafts.is_empty());
        assert_eq!(c.start_text(7, "my edit"), "my edit");
    }

    #[test]
    fn a_correction_of_a_deleted_entry_is_forgotten() {
        let mut c = Corrections::default();
        c.submit(7, "x".into(), 0);
        c.settle(|_| None, &[]);
        assert!(c.sent.is_empty() && c.drafts.is_empty());
    }

    #[test]
    fn a_correction_must_say_something_new_and_fit_the_store() {
        assert_eq!(correction_problem("  \n ", "old"), Some(Problem::Empty));
        assert_eq!(correction_problem(" old \n", "old"), Some(Problem::Unchanged));
        assert_eq!(correction_problem("new", "old"), None);
        let twelve = vec!["line"; MAX_CORRECTION_LINES].join("\n");
        assert_eq!(correction_problem(&twelve, "old"), None);
        let thirteen = vec!["line"; MAX_CORRECTION_LINES + 1].join("\n");
        assert_eq!(correction_problem(&thirteen, "old"), Some(Problem::TooLong));
    }

    #[test]
    fn the_line_limit_is_the_one_the_memory_store_enforces() {
        crate::compose_graph();
        let dir = tempfile::tempdir().unwrap();
        let store = crate::memory::Memory::open(dir.path()).unwrap();
        let db = rusqlite::Connection::open(dir.path().join("memory/memory.db")).unwrap();
        db.execute(
            "INSERT INTO entries (project, unit, title, summary, body, symbols, wish, files, project_dir, created) VALUES ('p', 'u', 't', 's', 'b', '', 'w', '[]', '/nowhere', 1000.0)",
            [],
        )
        .unwrap();
        let id = db.last_insert_rowid();
        let fits = vec!["x"; MAX_CORRECTION_LINES].join("
");
        let over = vec!["x"; MAX_CORRECTION_LINES + 1].join("
");
        assert!(store.correct(id, &fits).is_ok());
        assert!(store.correct(id, &over).is_err());
    }

    #[test]
    fn the_confirmed_time_reads_in_both_languages_and_never_guesses() {
        let mut e = entry(1, "p", "t", "b", false);
        e.confirmed = "Nov 3, 05:15".into();
        assert_eq!(confirmed_line(&e, Lang::En), "Last confirmed Nov 3, 05:15");
        assert_eq!(confirmed_line(&e, Lang::ZhTw), "最近確認於 11月3日 05:15");
        e.confirmed = SharedString::default();
        assert_eq!(confirmed_line(&e, Lang::En), "Last confirmed: not recorded");
        assert_eq!(confirmed_line(&e, Lang::ZhTw), "最近確認時間：沒有記錄");
    }

    #[test]
    fn table_keys_are_unique() {
        let mut keys: Vec<&str> = T.iter().map(|(en, _)| *en).collect();
        keys.sort_unstable();
        let total = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), total);
    }
    #[test]
    fn sample_data_has_no_real_project_names() {
        let memory = sample();
        assert_eq!(memory.len(), 3, "check the existing sample, not an empty replacement");
        for entry in &memory {
            for field in [&entry.project, &entry.title, &entry.body, &entry.wish, &entry.confirmed] {
                let normalized = field.to_ascii_lowercase();
                for forbidden in ["hfo2", "chronos-r"] {
                    assert!(!normalized.contains(forbidden),
                        "sample entry {} field {field:?} contains {forbidden}", entry.id);
                }
                for word in field.split_whitespace() {
                    let path = word.trim_matches(['\"', '\'', '`', '(', ')']).replace('\\', "/");
                    assert!(!path.starts_with('/') && path.as_bytes().get(1..3) != Some(&b":/"[..]),
                        "sample data must not contain an absolute local path: {word:?}");
                }
            }
        }
        let projects: Vec<&str> = memory.iter().map(|entry| entry.project.as_ref()).collect();
        assert_eq!(projects, ["project-a", "project-b", "project-c"]);
    }
