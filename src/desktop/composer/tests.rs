use super::*;
use std::path::Path;
use std::time::Instant;
// Named, because the glob above also brings in gpui's own `test` macro.
use std::prelude::v1::test;
use crate::desktop::demo;

fn repo() -> FolderCheck {
    FolderCheck::Repo { head: Head::Branch("main".into()), changes: 0 }
}

#[test]
fn the_file_list_shrinks_to_the_room_below_the_wish_box() {
    let full = MENTION_ROW_H * MENTION_ROWS;
    assert_eq!(mention_rows_height(f32::MAX), full);
    assert_eq!(mention_rows_height(1000.0), full);
    let cut = mention_rows_height(300.0);
    assert!(cut < full && cut + MENTION_CHROME + MENTION_EDGE <= 300.0, "{cut}");
    assert_eq!(mention_rows_height(0.0), MENTION_ROW_H, "never less than one row");
}

#[test]
fn start_needs_a_folder_then_a_wish() {
    assert_eq!(validate(false, &FolderCheck::Idle, "wish", ""), Err(Blocked::NoFolder));
    assert_eq!(validate(true, &repo(), "", ""), Err(Blocked::NoWish));
    assert_eq!(validate(true, &repo(), "   \n ", ""), Err(Blocked::NoWish));
}

#[test]
fn no_folder_is_reported_before_no_wish() {
    assert_eq!(validate(false, &FolderCheck::Idle, "", ""), Err(Blocked::NoFolder));
}

#[test]
fn a_folder_that_is_gone_blocks_start() {
    assert_eq!(validate(true, &FolderCheck::Missing, "wish", ""), Err(Blocked::FolderMissing));
}

#[test]
fn start_waits_while_the_folder_is_being_checked() {
    assert_eq!(validate(true, &FolderCheck::Checking, "wish", ""), Err(Blocked::Checking));
}

#[test]
fn warnings_do_not_block_start() {
    let dirty = FolderCheck::Repo { head: Head::Branch("main".into()), changes: 4 };
    for check in [dirty, FolderCheck::NotRepo, FolderCheck::Unknown("x".into())] {
        assert!(validate(true, &check, "wish", "").is_ok(), "{check:?}");
    }
}

#[test]
fn a_ready_wish_is_trimmed_and_carries_its_limit() {
    assert_eq!(validate(true, &repo(), "  wish\n", "40"), Ok(Ready { wish: "wish".into(), max_turns: Some(40) }));
    assert_eq!(validate(true, &repo(), "wish", ""), Ok(Ready { wish: "wish".into(), max_turns: None }));
}

#[test]
fn maximum_turns_must_be_a_positive_whole_number() {
    assert_eq!(parse_turns(""), Some(None));
    assert_eq!(parse_turns("  "), Some(None));
    assert_eq!(parse_turns("12"), Some(Some(12)));
    assert_eq!(parse_turns("0"), None);
    assert_eq!(parse_turns("-3"), None);
    assert_eq!(parse_turns("1.5"), None);
    assert_eq!(parse_turns("99999999999"), None);
    assert_eq!(validate(true, &repo(), "wish", "0"), Err(Blocked::BadTurns));
}

#[test]
fn legacy_budget_request_hooks_are_absent() {
    let inputs = include_str!("inputs.rs");
    assert!(!inputs.contains("BadBudgets"), "the composer must omit the retired BadBudgets state");
    assert!(!inputs.contains("fn request("), "the composer must omit the retired budget-bearing builder");
}

#[test]
fn the_request_carries_the_research_switch_only_when_it_was_turned_on() {
    let ready = || Ready { wish: "wish".into(), max_turns: Some(9) };
    let off = request(PathBuf::from("C:\\p"), ready(), true, &Activation::default(), crate::council::Budgets::default());
    assert!(!off.advanced_research);
    assert_eq!(off.council_budgets,None);
    assert_eq!((off.wish.as_str(), off.creative, off.max_turns), ("wish", true, Some(9)));
    let mut switch = Activation::default();
    switch.set(true, Instant::now());
    assert!(request(PathBuf::from("C:\\p"), ready(), false, &switch, crate::council::Budgets::default()).advanced_research);
    let budgets=crate::council::Budgets {fable_cap_usd:20.0,astra_token_cap:600000,argon_token_cap:400000,rounds:5};
    assert_eq!(request(PathBuf::from("C:\\p"),ready(),false,&switch,budgets).council_budgets,Some(budgets));
    switch.set(false, Instant::now());
    assert!(!request(PathBuf::from("C:\\p"), ready(), false, &switch, crate::council::Budgets::default()).advanced_research);
}

#[test]
fn cancelling_asks_only_when_there_is_text_to_lose() {
    assert!(!asks_before_discarding(""));
    assert!(!asks_before_discarding(" \n\t"));
    assert!(asks_before_discarding("x"));
}

#[test]
fn git_status_gives_the_branch_and_the_number_of_changes() {
    let out = "# branch.oid 1a2b3c4d5e\n# branch.head main\n# branch.upstream origin/main\n1 .M N... 100644 100644 100644 a b src/a.rs\n? new.txt\n";
    assert_eq!(parse_status(out), FolderCheck::Repo { head: Head::Branch("main".into()), changes: 2 });
}

#[test]
fn a_clean_tree_has_no_changes() {
    let out = "# branch.oid 1a2b3c4d5e\n# branch.head feature/x\n";
    assert_eq!(parse_status(out), FolderCheck::Repo { head: Head::Branch("feature/x".into()), changes: 0 });
}

#[test]
fn a_detached_head_and_an_empty_repository_are_named() {
    let detached = "# branch.oid 1a2b3c4d5e6f\n# branch.head (detached)\n";
    assert_eq!(parse_status(detached), FolderCheck::Repo { head: Head::Detached("1a2b3c4".into()), changes: 0 });
    let unborn = "# branch.oid (initial)\n# branch.head main\n";
    assert_eq!(parse_status(unborn), FolderCheck::Repo { head: Head::Unborn("main".into()), changes: 0 });
}

#[test]
fn git_failures_are_told_apart() {
    assert_eq!(classify_git(false, "", "fatal: not a git repository (or any of the parent directories): .git"), FolderCheck::NotRepo);
    assert_eq!(classify_git(false, "", "fatal: detected dubious ownership\nmore"), FolderCheck::Unknown("fatal: detected dubious ownership".into()));
    assert_eq!(classify_git(true, "# branch.oid 1\n# branch.head main\n", ""), FolderCheck::Repo { head: Head::Branch("main".into()), changes: 0 });
}

#[test]
fn a_folder_that_cannot_be_found_is_missing() {
    assert_eq!(check_folder(Path::new("Z:\\no\\such\\folder\\anywhere")), FolderCheck::Missing);
}

#[test]
fn an_at_sign_after_a_space_or_chinese_text_starts_a_mention() {
    let text = "see @src/pa";
    assert_eq!(mention_at(text, text.len()), Some((4..11, "src/pa")));
    assert_eq!(mention_at("@", 1), Some((0..1, "")));
    let zh = "參考@desk";
    assert_eq!(mention_at(zh, zh.len()), Some(("參考".len()..zh.len(), "desk")));
    // The cursor in the middle of a word: the query is what was typed before it, the span the whole word.
    assert_eq!(mention_at("x @src/lib.rs y", 6), Some((2..13, "src")));
}

#[test]
fn an_email_address_or_finished_word_is_not_a_mention() {
    assert_eq!(mention_at("mail a@b.com", 12), None);
    assert_eq!(mention_at("@src/lib.rs done", 16), None);
    assert_eq!(mention_at("no at sign", 5), None);
    assert_eq!(mention_at("@@x", 3), None);
    assert_eq!(mention_at("abc", 99), None, "a cursor past the end is ignored");
}

#[test]
fn a_changed_measurement_asks_for_a_redraw_and_a_steady_one_does_not() {
    let room = Cell::new(f32::MAX);
    assert!(note_room(&room, 500.0), "the first measurement replaces the unmeasured default");
    assert!(!note_room(&room, 500.0), "the same size draws nothing again");
    assert!(!note_room(&room, 500.3), "sub-pixel jitter is ignored");
    assert!(note_room(&room, 220.0), "a window that shrank");
    assert_eq!(room.get(), 220.0);
    assert!(note_room(&room, 640.0), "a window that grew");
}

#[test]
fn a_list_ranked_for_one_word_does_not_replace_another() {
    let text = "see @src/li and @docs/ma now";
    assert_eq!(mention_span_for(text, 11, "src/li"), Some(4..11));
    // The cursor moved into the second word: the old query no longer applies.
    assert_eq!(mention_span_for(text, 24, "src/li"), None);
    assert_eq!(mention_span_for(text, 24, "docs/ma"), Some(16..24));
    // Out of any mention altogether.
    assert_eq!(mention_span_for(text, 2, "src/li"), None);
}

#[test]
fn the_inserted_path_is_quoted_when_it_has_spaces_and_spaced_from_what_follows() {
    assert_eq!(mention_insert("src/lib.rs", false), "src/lib.rs ");
    assert_eq!(mention_insert("src/lib.rs", true), "src/lib.rs");
    assert_eq!(mention_insert("docs/My Notes.md", false), "\"docs/My Notes.md\" ");
    let text = "fix @src/li please";
    let (span, _) = mention_at(text, 11).unwrap();
    let replaced = format!("{}{}{}", &text[..span.start], mention_insert("src/lib.rs", text[span.end..].starts_with(' ')), &text[span.end..]);
    assert_eq!(replaced, "fix src/lib.rs please");
}

#[test]
fn a_listing_holds_every_file_and_the_folders_on_the_way() {
    let listing = listing_from_files(["src/desktop/palette.rs", "src/lib.rs", "README.md", "", "src/lib.rs"], 100);
    assert_eq!(listing.entries, vec!["README.md", "src/", "src/desktop/", "src/desktop/palette.rs", "src/lib.rs"]);
    assert!(!listing.truncated);
    let capped = listing_from_files(["a", "b", "c"], 2);
    assert_eq!(capped.entries, vec!["a", "b"]);
    assert!(capped.truncated);
}

#[test]
fn gitignore_rules_follow_git() {
    let rules = IgnoreRules::parse("# build\ntarget/\n*.log\n/notes.txt\ndocs/**/draft*\n!keep.log\n");
    assert!(rules.ignored("target", true));
    assert!(!rules.ignored("target", false), "target/ names folders only");
    assert!(rules.ignored("a/b/run.log", false));
    assert!(!rules.ignored("keep.log", false), "a later ! rule brings a file back");
    assert!(rules.ignored("notes.txt", false));
    assert!(!rules.ignored("sub/notes.txt", false), "a leading / anchors to the top");
    assert!(rules.ignored("docs/a/b/draft-1.md", false));
    assert!(!rules.ignored("src/draft.md", false));
}

#[test]
fn globs_stop_single_stars_at_slashes() {
    assert!(glob("*.rs", "lib.rs"));
    assert!(!glob("*.rs", "src/lib.rs"));
    assert!(glob("src/**/*.rs", "src/a/b/lib.rs"));
    assert!(glob("src/**/lib.rs", "src/lib.rs"));
    assert!(glob("?at", "cat"));
    assert!(!glob("?at", "/at"));
}

#[test]
fn a_folder_outside_git_is_walked_without_what_it_ignores() {
    let root = tempfile::tempdir().unwrap();
    let p = root.path();
    for dir in ["src", "build", "node_modules/pkg", ".hidden"] {
        std::fs::create_dir_all(p.join(dir)).unwrap();
    }
    for file in [".gitignore", "src/main.rs", "src/debug.log", "build/out.bin", "node_modules/pkg/index.js", ".hidden/x", "README.md"] {
        std::fs::write(p.join(file), if file == ".gitignore" { "build/\n*.log\n" } else { "x" }).unwrap();
    }
    let listing = walk(p, 100);
    assert_eq!(listing.entries, vec!["README.md", "src/", "src/main.rs"]);
    assert!(!walk(p, 2).entries.contains(&"src/main.rs".to_owned()));
    assert!(walk(p, 2).truncated);
}

#[test]
fn a_git_repository_lists_tracked_and_new_files_but_not_ignored_ones() {
    let root = tempfile::tempdir().unwrap();
    let p = root.path();
    let run = |args: &[&str]| git(p, args).output().map(|o| o.status.success()).unwrap_or(false);
    assert!(run(&["init", "-q"]), "git must be installed to list repositories");
    std::fs::create_dir_all(p.join("src")).unwrap();
    std::fs::create_dir_all(p.join("target/debug")).unwrap();
    std::fs::write(p.join(".gitignore"), "target/\n*.tmp\n").unwrap();
    for file in ["src/lib.rs", "target/debug/app.exe", "scratch.tmp", "notes with space.md"] {
        std::fs::write(p.join(file), "x").unwrap();
    }
    assert!(run(&["add", "src/lib.rs"]));
    let listing = list_files(p).expect("listed");
    assert_eq!(listing.entries, vec![".gitignore", "notes with space.md", "src/", "src/lib.rs"]);
    assert!(list_files(&p.join("nope")).is_err());
}

fn paths(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

fn ranked(entries: &[String], query: &str) -> Vec<String> {
    rank_paths(entries, query, 10).into_iter().map(|hit| entries[hit.entry].clone()).collect()
}

#[test]
fn a_name_match_beats_a_match_spread_along_the_path() {
    let entries = paths(&["src/desktop/", "src/desktop/palette.rs", "src/desktop/superswitch.rs", "src/pal/notes.md", "docs/app-design.md"]);
    assert_eq!(ranked(&entries, "pal")[0], "src/desktop/palette.rs");
    assert_eq!(ranked(&entries, "desk")[0], "src/desktop/", "folders are offered too");
    assert!(!ranked(&entries, "pal").contains(&"docs/app-design.md".to_owned()));
}

#[test]
fn equal_names_go_to_the_shorter_path_and_slashes_match_the_whole_path() {
    let entries = paths(&["src/desktop/model.rs", "src/desktop/mod.rs", "tests/mod.rs"]);
    assert_eq!(ranked(&entries, "mod"), vec!["tests/mod.rs", "src/desktop/mod.rs", "src/desktop/model.rs"]);
    assert_eq!(ranked(&entries, "desk/mod")[..2], ["src/desktop/mod.rs", "src/desktop/model.rs"]);
    assert_eq!(ranked(&entries, "desk\\mod")[0], "src/desktop/mod.rs", "Windows separators work");
}

#[test]
fn marks_point_at_the_matched_characters_of_the_path() {
    let entries = paths(&["src/desktop/palette.rs"]);
    let hit = &rank_paths(&entries, "pal", 10)[0];
    assert_eq!(hit.marks, vec![12, 13, 14]);
}

#[test]
fn an_empty_query_lists_the_top_of_the_project_folders_first() {
    let entries = paths(&["README.md", "src/", "src/lib.rs", "Cargo.toml", "docs/"]);
    assert_eq!(ranked(&entries, ""), vec!["docs/", "src/", "Cargo.toml", "README.md"]);
}

#[test]
fn a_big_repository_is_ranked_quickly() {
    let entries: Vec<String> = (0..60_000).map(|i| format!("crates/c{}/src/module_{}/file_{i}.rs", i % 97, i % 31)).collect();
    let started = Instant::now();
    let hits = rank_paths(&entries, "file_4242", MENTION_LIMIT);
    let took = started.elapsed();
    assert_eq!(entries[hits[0].entry], "crates/c71/src/module_26/file_4242.rs");
    // It runs off the main thread; this only guards against it becoming quadratic.
    assert!(took < Duration::from_secs(3), "{took:?} for {} paths", entries.len());
}

#[test]
fn every_translation_key_used_here_exists() {
    let source = concat!(include_str!("../composer.rs"), include_str!("render.rs"));
    let used = regex::Regex::new(r#"tr\(cx, T, "((?:[^"\\]|\\.)*)"\)"#).unwrap();
    let mut found = 0;
    for capture in used.captures_iter(source) {
        found += 1;
        let known = T.iter().chain(super::super::i18n::COMMON.iter()).any(|(en, _)| *en == &capture[1]);
        assert!(known, "missing translation: {}", &capture[1]);
    }
    assert!(found > 20);
    for key in ["Fix the Codex parallel limit in Settings.","Change budgets in Settings","Fix advanced research budgets in Settings.","Fable ${} · Astra {} · Argon {} tokens · {} rounds/phase"] {
        assert_ne!(super::super::i18n::translate(super::super::i18n::Lang::ZhTw,T,key),key);
        assert_eq!(super::super::i18n::translate(super::super::i18n::Lang::En,T,key),key);
    }
}

#[test]
fn recent_projects_are_distinct_folders_in_run_order() {
    let mut runs = demo::state().runs;
    runs[3].cwd = None;
    let recent = recent_projects(&runs);
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0], ("sample-lab".into(), PathBuf::from("/demo/sample-lab")));
    let mut many = demo::state().runs;
    for (i, run) in many.iter_mut().enumerate() {
        run.cwd = Some(PathBuf::from(format!("C:\\p{i}")));
    }
    assert_eq!(recent_projects(&many).len(), 5);
}
