use super::*;
use std::prelude::v1::test;

#[derive(Default)]
struct RecordingBackend {
    starts: std::rc::Rc<std::cell::RefCell<Vec<PathBuf>>>,
    checks: std::rc::Rc<std::cell::Cell<usize>>,
    calls: std::rc::Rc<std::cell::Cell<usize>>,
    fail: bool,
}
impl Backend for RecordingBackend {
    fn evolve_check(&self) -> Res<()> {
        self.calls.set(self.calls.get() + 1);
        self.checks.set(self.checks.get() + 1);
        if self.fail { Err(Failure::new("engine_stopped", "queue closed")) } else { Ok(()) }
    }
    fn evolve_start(&self, repo: &Path) -> Res<()> {
        self.calls.set(self.calls.get() + 1);
        self.starts.borrow_mut().push(repo.to_path_buf());
        if self.fail { Err(Failure::new("engine_stopped", "queue closed")) } else { Ok(()) }
    }
    fn start_wish(&self, _: WishRequest) -> Res<()> { self.record_call(); Ok(()) }
    fn interject(&self, _: &str, _: &str) -> Res<()> { self.record_call(); Ok(()) }
    fn stop(&self, _: &str) -> Res<()> { self.record_call(); Ok(()) }
    fn resume(&self, _: &str, _: Option<&str>) -> Res<()> { self.record_call(); Ok(()) }
    fn delete_memory(&self, _: i64) -> Res<()> { self.record_call(); Ok(()) }
    fn correct_memory(&self, _: i64, _: &str) -> Res<()> { self.record_call(); Ok(()) }
    fn refresh(&self) -> Res<()> { self.record_call(); Ok(()) }
    fn recheck(&self) -> Res<()> { self.record_call(); Ok(()) }
    fn follow(&self, _: &str) -> Res<()> { self.record_call(); Ok(()) }
}
impl RecordingBackend {
    fn record_call(&self) { self.calls.set(self.calls.get() + 1); }
}

#[test]
fn evolve_check_and_confirmation_have_separate_commands_and_guard() {
    let backend = RecordingBackend::default();
    let starts = backend.starts.clone();
    let checks = backend.checks.clone();
    let calls = backend.calls.clone();
    let mut state = crate::desktop::demo::state();
    state.backend = Some(Box::new(backend));
    state.change_view(Screen::Doctor);
    assert_eq!(state.view, Screen::Doctor);
    assert_eq!(calls.get(), 0);
    state.queue_evolve_check();
    state.queue_evolve_check();
    state.command(Action::Refresh, None, |b| b.refresh());
    state.follow_current();
    assert_eq!(calls.get(), 3, "one check, one refresh, and one follow");
    let before_dismiss = calls.get();
    state.clear_evolve_result();
    assert_eq!(calls.get(), before_dismiss, "dismiss does not call the backend");
    assert_eq!(checks.get(), 1);
    assert!(starts.borrow().is_empty());
    assert!(!state.queue_evolve_start(PathBuf::from("repo")), "checking prevents start");
    state.evolve.checking = false;
    assert!(!state.queue_evolve_start(PathBuf::from("repo")), "preview is required");
    state.evolve.preview = Some(crate::desktop::demo::evolve_preview());
    let repo = PathBuf::from("chosen-repo");
    assert!(state.queue_evolve_start(repo.clone()));
    assert!(state.evolve.starting);
    assert_eq!(state.evolve.started_repo.as_ref(), Some(&repo));
    assert!(!state.queue_evolve_start(PathBuf::from("second")));
    assert_eq!(&*starts.borrow(), &[repo]);
}

#[test]
fn evolve_queue_errors_and_demo_do_not_start() {
    let backend = RecordingBackend { fail: true, ..Default::default() };
    let starts = backend.starts.clone();
    let mut state = crate::desktop::demo::state();
    state.backend = Some(Box::new(backend));
    state.queue_evolve_check();
    assert!(!state.evolve.checking);
    assert_eq!(state.evolve.error.as_ref().unwrap().kind.as_ref(), "engine_stopped");
    assert!(state.errors.is_empty());
    state.evolve.preview = Some(crate::desktop::demo::evolve_preview());
    assert!(!state.queue_evolve_start(PathBuf::from("repo")));
    assert!(!state.evolve.starting);
    assert_eq!(starts.borrow().len(), 1);
    assert_eq!(state.evolve.error.as_ref().unwrap().kind.as_ref(), "engine_stopped");
    state.backend = None;
    state.queue_evolve_check();
    assert!(state.evolve.preview.is_some());
    assert!(!state.evolve.runs.is_empty());
    assert!(!state.queue_evolve_start(PathBuf::from("repo")));
    assert_eq!(state.evolve.error.as_ref().unwrap().kind.as_ref(), "unavailable");
    state.clear_evolve_result();
    assert!(state.evolve.error.is_none());
    state.evolve.preview.as_mut().unwrap().issues.clear();
    assert!(!state.queue_evolve_start(PathBuf::from("repo")));
    assert!(state.evolve.error.is_none());
}

#[test]
fn known_model_with_missing_usage_is_not_unpriced() {
    let mut usage = crate::desktop::demo::state().runs[0].usage.clone();
    let terra = usage.models.iter_mut().find(|m| m.model.as_ref() == "gpt-6.1-terra").unwrap();
    terra.usd = None;
    terra.cached = None;
    assert_eq!(usage.unpriced(), vec![SharedString::from("gpt-unknown")]);
}

#[test]
fn wrapper_tags_come_off_and_the_words_inside_stay() {
    let raw = "<pasted_content id=\"a0d5\"> 工作目錄在：[E:\\x]\n做完整測試 </pasted_content>";
    assert_eq!(clean_wish(raw), "工作目錄在：[E:\\x]\n做完整測試");
    assert_eq!(clean_wish("<user-query>fix it</user-query> now"), "fix it now");
    assert_eq!(clean_wish("<pasted_content/>plain"), "plain");
}

#[test]
fn ordinary_angle_brackets_are_not_markup() {
    for text in ["return Vec<T> from <div> and a < b > c", "if x<5 and y>3", "use <Foo> or <b>bold</b>", "<3 love"] {
        assert_eq!(clean_wish(text), text);
    }
}

#[test]
fn custom_component_tags_in_prose_and_code_stay() {
    for text in [
        "修復 <my-widget>",
        "render <my-widget id=\"a\">x</my-widget> here",
        "use <snake_case_tag> and </kebab-tag>",
        "see `<my-widget>` and\n```\n<some_block>\n```",
    ] {
        assert_eq!(clean_wish(text), text);
    }
    assert_eq!(clean_wish("`<attachment>` stays <attachment>but this goes</attachment>"), "`<attachment>` stays but this goes");
}

#[test]
fn an_unclosed_bracket_keeps_the_rest() {
    assert_eq!(clean_wish("<pasted_content id=\"a"), "<pasted_content id=\"a");
}

#[test]
fn plain_line_keeps_identifiers_and_code() {
    assert_eq!(plain_line("- call `__init__` first"), Some("call `__init__` first".into()));
    assert_eq!(plain_line("- rename __init__ and __main__"), Some("rename __init__ and __main__".into()));
    assert_eq!(plain_line("- compute a ** b and 2**3"), Some("compute a ** b and 2**3".into()));
    assert_eq!(plain_line("- pass **kwargs through"), Some("pass **kwargs through".into()));
    assert_eq!(plain_line("- keep `**x**` as code"), Some("keep `**x**` as code".into()));
    assert_eq!(plain_line("- __two words__ and **強調** here"), Some("two words and 強調 here".into()));
    assert_eq!(plain_line("1. **Fix:** the `a ** b` case"), Some("Fix: the `a ** b` case".into()));
}

fn reads(agent: &str, path: &str, reads: u64, largest: u64) -> Note {
    Note::FileReads { agent: agent.into(), path: path.into(), reads, largest }
}

#[test]
fn reads_of_one_file_become_one_note_largest_first() {
    let grouped = group_notes([
        reads("chronos:reviewer", "E:/p/schema.json", 1, 90_000),
        reads("chronos:reviewer", "E:/p/big.log", 1, 900_000),
        reads("chronos:reviewer", "E:/p/schema.json", 4, 102_400),
        reads("chronos:architect", "E:/p/schema.json", 2, 50),
    ]);
    assert_eq!(
        grouped,
        vec![
            reads("chronos:reviewer", "E:/p/big.log", 1, 900_000),
            reads("chronos:reviewer", "E:/p/schema.json", 5, 102_400),
            reads("chronos:architect", "E:/p/schema.json", 2, 50),
        ]
    );
    assert_eq!(grouped[1].text(Lang::ZhTw), "審查員讀了 schema.json 5 次，最多 100 KB。");
}

#[test]
fn context_and_cache_notes_are_one_per_agent() {
    let high = |peak: u64| Note::ContextHigh { agent: "d".into(), model: format!("m{peak}"), peak };
    let rewrites = |count, tokens, usd| Note::CacheRewrites { agent: "d".into(), count, tokens, usd };
    let grouped = group_notes([high(900_000), high(965_312), rewrites(2, 10, 1.5), rewrites(3, 20, 1.5)]);
    assert_eq!(grouped, vec![high(965_312), rewrites(5, 30, 3.0)]);
}

#[test]
fn every_kind_has_a_chinese_sentence_that_keeps_its_figures() {
    let notes = [
        Note::ContextHigh { agent: "chronos:dispatcher".into(), model: "claude-sonnet-5-5".into(), peak: 965_312 },
        Note::CacheRewrites { agent: "chronos:dispatcher".into(), count: 6, tokens: 21_000_000, usd: 12.5 },
        reads("chronos:reviewer", "a/schema.json", 5, 100),
        Note::CopiedHistory { file: "s.jsonl".into(), calls: 7 },
    ];
    let figures = [
        vec!["965,312", "claude-sonnet-5-5", "調度員"],
        vec!["6", "21,000,000", "12.50"],
        vec!["schema.json", "5", "100 位元組"],
        vec!["7", "s.jsonl", "複製"],
    ];
    for (note, figures) in notes.iter().zip(figures) {
        let zh = note.text(Lang::ZhTw);
        let en = note.text(Lang::En);
        assert_ne!(zh, en);
        assert!(!zh.contains('{') && !en.contains('{'), "{zh} / {en}");
        for figure in figures {
            assert!(zh.contains(figure), "{zh} lacks {figure}");
        }
    }
    assert_eq!(notes[2].text(Lang::En), "Reviewer read a/schema.json 5 times, up to 100 bytes.");
}

#[test]
fn other_warnings_leave_out_the_text_of_ledger_notes() {
    let note = reads("chronos:reviewer", "a/b.json", 2, 5000);
    let run = Run {
        warnings: vec![note.text(Lang::ZhTw).into(), "Module x depends on y".into()],
        notes: vec![note],
        ..crate::desktop::demo::state().runs[0].clone()
    };
    let other: Vec<&str> = run.other_warnings().map(|w| w.as_ref()).collect();
    assert_eq!(other, ["Module x depends on y"]);
}

#[test]
fn markdown_lines_lose_their_markup_and_headings_vanish() {
    assert_eq!(plain_line("# Decisions"), None);
    assert_eq!(plain_line("- 精讀範圍：先以 **關鍵詞** 判定"), Some("精讀範圍：先以 關鍵詞 判定".into()));
    assert_eq!(plain_line("  12. second  "), Some("second".into()));
    assert_eq!(plain_line("1.5 million tokens"), Some("1.5 million tokens".into()));
    assert_eq!(plain_line("   "), None);
}

#[test]
fn sizes_read_naturally() {
    assert_eq!(size_text(Lang::ZhTw, 100 * 1024), "100 KB");
    assert_eq!(size_text(Lang::ZhTw, 1536), "1.5 KB");
    assert_eq!(size_text(Lang::ZhTw, 3 * 1024 * 1024), "3.0 MB");
    assert_eq!(size_text(Lang::En, 1_234_567), "1,234,567 bytes");
}
