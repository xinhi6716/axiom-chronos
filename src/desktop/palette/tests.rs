use super::*;
use super::shortcuts::{primary, Shortcut};
// Named, because the glob above also brings in gpui's own `test` macro.
use std::prelude::v1::test;
use crate::desktop::demo;

fn score(query: &str, text: &str) -> i32 {
    fuzzy(query, text).map_or(i32::MIN, |m| m.score)
}

fn run_item(id: &str, title: &str) -> Item {
    let mut item = command("New wish", Command::NewWish, IconKind::Plus, None, Lang::En);
    item.kind = Kind::Wish;
    item.title = title.to_owned().into();
    item.target = Target::Run(id.to_owned().into());
    item
}

fn hit(item: usize) -> Hit {
    Hit { item, score: 0, title_marks: vec![0], detail_marks: vec![] }
}

#[test]
fn results_follow_their_items_when_the_index_reorders_or_shrinks() {
    let old = vec![run_item("a", "alpha"), run_item("b", "beta"), run_item("c", "gamma")];
    let hits = vec![hit(0), hit(1), hit(2)];
    // Reordered: each result still points at its own run.
    let new = vec![run_item("c", "gamma"), run_item("a", "alpha"), run_item("b", "beta")];
    let moved = remap_hits(&old, &hits, &new);
    let targets: Vec<&Target> = moved.iter().map(|h| &new[h.item].target).collect();
    assert_eq!(targets, [&old[0].target, &old[1].target, &old[2].target]);
    // Shrunk: the removed run's result is dropped and nothing points past the end.
    let new = vec![run_item("b", "beta")];
    let shrunk = remap_hits(&old, &hits, &new);
    assert_eq!(shrunk.len(), 1);
    assert!(shrunk.iter().all(|h| h.item < new.len()));
    assert_eq!(new[shrunk[0].item].target, old[1].target);
    // A retitled item keeps its place but loses marks that no longer fit its text.
    let new = vec![run_item("a", "renamed")];
    let retitled = remap_hits(&old, &hits[..1], &new);
    assert_eq!(retitled.len(), 1);
    assert!(retitled[0].title_marks.is_empty());
}

#[test]
fn every_query_character_must_appear_in_order() {
    assert!(fuzzy("pdf", "pdftext").is_some());
    assert!(fuzzy("PDF", "pdftext").is_some(), "case is ignored");
    assert!(fuzzy("fdp", "pdftext").is_none(), "order matters");
    assert!(fuzzy("pdfz", "pdftext").is_none());
    assert!(fuzzy("", "pdftext").is_none());
    assert!(fuzzy("a", "").is_none());
}

#[test]
fn a_contiguous_prefix_beats_letters_spread_through_a_word() {
    assert!(score("pdf", "pdftext") > score("pdf", "paper_draft_format"));
    assert!(score("read", "read_batch") > score("read", "reviewer_audit"));
}

#[test]
fn word_starts_beat_the_middle_of_words() {
    // `b` starts a word in read_batch but sits inside "rubber".
    assert!(score("rb", "read_batch") > score("rb", "rubber"));
    assert!(score("cr", "core_retry") > score("cr", "scrap"));
    assert!(score("dt", "DataTable") > score("dt", "update"));
}

#[test]
fn earlier_and_whole_matches_rank_higher() {
    assert!(score("core", "core") > score("core", "core_retry"));
    assert!(score("core", "core_retry") > score("core", "the core retry"));
}

#[test]
fn letters_strewn_across_a_long_text_are_not_a_match() {
    // a, b and c all sit inside words, far apart.
    assert!(fuzzy("abc", "waxed hobby ducks").is_none());
    // The same letters starting words read as initials and do match.
    assert!(fuzzy("abc", "a big castle").is_some());
    assert!(fuzzy("ace", "ace").is_some());
}

#[test]
fn chinese_text_is_matched_by_character() {
    let wish = "全面盤點 HfO₂ 電阻式記憶體 PDF，建立可追溯的資料集";
    let m = fuzzy("電阻", wish).expect("found");
    let ranges = mark_ranges(wish, &m.positions);
    assert_eq!(ranges.len(), 1);
    assert_eq!(&wish[ranges[0].clone()], "電阻");
    assert!(fuzzy("記憶 資料", wish).is_some(), "spaces inside one term are ignored");
}

#[test]
fn marks_cover_whole_characters_and_merge_neighbours() {
    let text = "a電b";
    let m = fuzzy("電b", text).unwrap();
    assert_eq!(mark_ranges(text, &m.positions), vec![1..5]);
    assert_eq!(mark_ranges("abc", &[2, 0, 0]), vec![0..1, 2..3]);
}

#[test]
fn the_empty_query_lists_commands_then_recent_wishes() {
    let state = demo::state();
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let hits = search(&items, "  ", LIMIT);
    let kinds: Vec<Kind> = hits.iter().map(|hit| items[hit.item].kind).collect();
    let first_wish = kinds.iter().position(|k| *k == Kind::Wish).expect("wishes listed");
    assert!(kinds[..first_wish].iter().all(|k| *k == Kind::Command));
    assert!(kinds[first_wish..].iter().all(|k| *k == Kind::Wish));
    assert_eq!(kinds.iter().filter(|k| **k == Kind::Wish).count(), state.runs.len().min(RECENT_WISHES));
}

#[test]
fn one_box_finds_every_kind_of_thing() {
    let state = demo::state();
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let first_kind = |query: &str| search(&items, query, LIMIT).first().map(|hit| items[hit.item].kind);
    assert_eq!(first_kind("new wish"), Some(Kind::Command));
    assert_eq!(first_kind("pdftext"), Some(Kind::Module));
    assert_eq!(first_kind("read_batch"), Some(Kind::Unit));
    assert_eq!(first_kind("tiled sheets"), Some(Kind::Memory));
    assert_eq!(first_kind("範例文獻庫"), Some(Kind::Wish));
    let goal = &state.runs[0].goals[0];
    assert_eq!(first_kind(&goal.title), Some(Kind::Goal));
}

#[test]
fn every_word_must_be_found_somewhere() {
    let state = demo::state();
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let hits = search(&items, "read sample-lab", LIMIT);
    assert!(!hits.is_empty());
    for hit in &hits {
        let item = &items[hit.item];
        let all = format!("{} {} {} {}", item.title, item.detail, item.place, item.keywords).to_lowercase();
        assert!(all.contains("sample-lab"), "{} lacks the project", item.title);
    }
    assert!(search(&items, "read zzzzqq", LIMIT).is_empty());
}

#[test]
fn memory_bodies_are_searched_for_words_not_scattered_letters() {
    let state = demo::state();
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let memory_titles = |query: &str| -> Vec<String> {
        search(&items, query, LIMIT).iter().filter(|h| items[h.item].kind == Kind::Memory).map(|h| items[h.item].title.to_string()).collect()
    };
    assert_eq!(memory_titles("downscaled"), vec!["Page images beat tiled sheets".to_string()]);
    // "dwn" is strewn through the same body but is not a word in it.
    assert!(memory_titles("dwnscld").is_empty());
}

#[test]
fn the_open_run_ranks_ahead_of_an_equal_match_elsewhere() {
    let mut state = demo::state();
    let twin = state.runs[0].clone();
    state.runs.push(Run { session: "twin".into(), ..twin });
    state.current = Some(0);
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let hits = search(&items, "pdftext", LIMIT);
    let modules: Vec<&Item> = hits.iter().map(|h| &items[h.item]).filter(|i| i.kind == Kind::Module).collect();
    assert!(modules.len() >= 2, "the demo runs share their modules");
    assert!(modules[0].current && modules[1..].iter().all(|m| !m.current));
    assert_eq!(modules[0].target, Target::Module(state.runs[0].session.clone(), "pdftext".into()));
    state.current = Some(5);
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let first = search(&items, "pdftext", LIMIT).into_iter().map(|h| &items[h.item]).find(|i| i.kind == Kind::Module).unwrap();
    assert_eq!(first.target, Target::Module("twin".into(), "pdftext".into()));
}

#[test]
fn equal_scores_keep_the_index_order() {
    let state = demo::state();
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let hits = search(&items, "verified", LIMIT);
    for pair in hits.windows(2) {
        assert!(pair[0].score > pair[1].score || pair[0].item < pair[1].item);
    }
}

#[test]
fn results_are_capped() {
    let mut state = demo::state();
    for i in 0..40 {
        let mut run = state.runs[0].clone();
        run.session = format!("copy-{i}").into();
        state.runs.push(run);
    }
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    assert!(items.len() > 1000);
    assert_eq!(search(&items, "e", 25).len(), 25);
}

#[test]
fn stop_and_resume_are_offered_only_where_the_control_bar_allows_them() {
    let commands = |status: RunStatus, hosted: bool| -> Vec<Command> {
        let mut state = demo::state();
        state.runs[0].status = status;
        state.runs[0].hosted = hosted;
        state.current = Some(0);
        index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default())
            .into_iter()
            .filter_map(|item| match item.target {
                Target::Command(c @ (Command::Stop | Command::Resume)) => Some(c),
                _ => None,
            })
            .collect()
    };
    assert_eq!(commands(RunStatus::Active, true), vec![Command::Stop]);
    assert_eq!(commands(RunStatus::Active, false), vec![], "a run started in a terminal is view only");
    assert_eq!(commands(RunStatus::LimitWait, true), vec![Command::Stop]);
    assert_eq!(commands(RunStatus::Blocked, true), vec![Command::Resume]);
    assert_eq!(commands(RunStatus::Interrupted, false), vec![Command::Resume]);
    assert_eq!(commands(RunStatus::Waiting, true), vec![Command::Resume]);
    assert_eq!(commands(RunStatus::Done, true), vec![]);
    let mut none = demo::state();
    none.current = None;
    assert!(!index(&none, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default()).iter().any(|i| matches!(i.target, Target::Command(Command::Stop | Command::Resume))));
}

#[test]
fn the_theme_command_offers_the_other_theme() {
    let state = demo::state();
    let theme = |dark: bool| index(&state, Lang::En, dark, &crate::desktop::ux::prefs::UxPrefs::default()).into_iter().find(|i| i.target == Target::Command(Command::ToggleTheme)).unwrap().title;
    assert_eq!(theme(true).as_ref(), "Switch to the light theme");
    assert_eq!(theme(false).as_ref(), "Switch to the dark theme");
}

#[test]
fn commands_are_found_by_their_english_words_in_chinese_too() {
    let state = demo::state();
    let items = index(&state, Lang::ZhTw, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let first = |q: &str| search(&items, q, LIMIT).first().map(|h| items[h.item].target.clone());
    assert!(search(&items, "go to memory", LIMIT).iter().any(|h| items[h.item].target == Target::Command(Command::Open(Screen::Memory))));
    assert_eq!(first("前往記憶"), Some(Target::Command(Command::Open(Screen::Memory))));
    assert_eq!(items[0].title.as_ref(), "許一個新願望");
}

#[test]
fn a_goal_stands_for_its_first_open_module() {
    let run = demo::sample_run();
    for goal in &run.goals {
        let Some(lead) = goal_lead(&run, goal) else { continue };
        assert!(goal.modules.contains(&lead));
        let module = &run.modules[lead];
        let all_done = goal.modules.iter().all(|&m| run.module_done(&run.modules[m]) == run.modules[m].units.len());
        assert!(all_done || run.module_done(module) < module.units.len(), "{} chose a finished module", goal.id);
    }
    let empty = GoalItem { id: "G9".into(), title: "none".into(), modules: vec![] };
    assert_eq!(goal_lead(&run, &empty), None);
}

#[test]
fn hundreds_of_items_are_searched_in_a_blink() {
    let mut state = demo::state();
    for i in 0..60 {
        let mut run = state.runs[0].clone();
        run.session = format!("copy-{i}").into();
        state.runs.push(run);
    }
    let items = index(&state, Lang::En, true, &crate::desktop::ux::prefs::UxPrefs::default());
    let started = std::time::Instant::now();
    for query in ["r", "re", "rea", "read", "read b", "zz"] {
        search(&items, query, LIMIT);
    }
    let per_query = started.elapsed() / 6;
    // A debug build on a slow machine stays far below one frame per query for ~2000 items.
    assert!(per_query < std::time::Duration::from_millis(60), "{per_query:?} per query over {} items", items.len());
}

// --- The shortcut table -----------------------------------------------------------------

#[test]
fn every_key_in_the_table_parses() {
    for shortcut in SHORTCUTS {
        assert!(!shortcut.keys.is_empty(), "{}", shortcut.does);
        for keys in shortcut.keys {
            assert!(Keystroke::parse(keys).is_ok(), "{keys} does not parse");
        }
    }
}

#[test]
fn the_window_wide_bindings_are_exactly_the_global_rows() {
    let bindings = global_bindings();
    let globals: Vec<&Shortcut> = SHORTCUTS.iter().filter(|s| s.global.is_some()).collect();
    assert_eq!(bindings.len(), globals.iter().map(|s| s.keys.len()).sum::<usize>());
    for global in [Global::Palette, Global::NewWish, Global::Shortcuts, Global::Undo, Global::ToggleFocus, Global::ToggleMini, Global::ToggleDensity, Global::ContextMenu] {
        assert_eq!(globals.iter().filter(|s| s.global == Some(global)).count(), 1, "{global:?} bound once");
    }
    let pairs = globals.iter().flat_map(|s| s.keys.iter().map(move |keys| (s.global.unwrap(), *keys)));
    for (binding, (global, keys)) in bindings.iter().zip(pairs) {
        let stroke = Keystroke::parse(keys).unwrap();
        let bound = binding.keystrokes();
        assert_eq!(bound.len(), 1);
        assert_eq!((&bound[0].inner().key, bound[0].inner().modifiers), (&stroke.key, stroke.modifiers), "{keys}");
        let action = match global {
            Global::Palette => "OpenPalette",
            Global::NewWish => "NewWish",
            Global::Shortcuts => "ShowShortcuts",
            Global::Undo => "Undo",
            Global::ToggleFocus => "ToggleFocus",
            Global::ToggleMini => "ToggleMini",
            Global::ToggleDensity => "ToggleDensity",
            Global::ContextMenu => "ContextMenu",
        };
        assert!(binding.action().name().ends_with(action), "{keys} runs {}", binding.action().name());
    }
    assert_eq!(keys_of(Global::Shortcuts), "?");
    assert!(keys_of(Global::Palette).ends_with("-k"));
}

#[test]
fn no_shortcut_is_listed_twice_in_one_place() {
    for (i, a) in SHORTCUTS.iter().enumerate() {
        for b in &SHORTCUTS[i + 1..] {
            if a.area == b.area {
                for keys in a.keys {
                    assert!(!b.keys.contains(keys) || a.does == b.does, "{keys} means two things in {:?}", a.area);
                }
            }
        }
    }
    for area in Area::ALL {
        assert!(in_area(area).next().is_some(), "{area:?} has no shortcuts");
    }
}

// Match direct bindings, ordinary key arms and (key, command-modifier) arms.
fn scanned_keys(source: &str) -> Vec<String> {
    let names = ["up", "down", "left", "right", "enter", "escape", "space", "tab", "home", "end", "pageup", "pagedown", "delete", "backspace"];
    let direct = regex::Regex::new(r#"(?:KeyBinding::new\(\s*|keystroke\.key\s*==\s*|Keystroke::parse\()"([^"]+)""#).unwrap();
    let arm = regex::Regex::new(r#"(?m)^\s*((?:"[a-z-]+"\s*\|\s*)*"[a-z-]+")\s*(?:if [^=\n]+)?=>"#).unwrap();
    let tuple = regex::Regex::new(r#"(?m)^\s*\(\s*((?:"[^"]+"\s*\|\s*)*"[^"]+")\s*,\s*(true|false)\s*\)\s*=>"#).unwrap();
    let literal = regex::Regex::new(r#""([^"]+)""#).unwrap();
    let mut keys: Vec<String> = direct.captures_iter(source).map(|c| c[1].to_owned()).collect();
    for capture in arm.captures_iter(source) {
        let arm_keys: Vec<&str> = literal.captures_iter(&capture[1]).map(|c| c.get(1).unwrap().as_str()).collect();
        if arm_keys.iter().all(|k| names.contains(k)) {
            keys.extend(arm_keys.into_iter().map(str::to_owned));
        }
    }
    for capture in tuple.captures_iter(source) {
        for key in literal.captures_iter(&capture[1]) {
            keys.push(if &capture[2] == "true" { format!("{}-{}", primary("ctrl", "cmd"), &key[1]) } else { key[1].to_owned() });
        }
    }
    if cfg!(target_os = "macos") {
        keys = keys.into_iter().map(|key| key.replace("ctrl-", "cmd-")).collect();
    }
    keys
}

fn missing_scanned_keys(source: &str) -> Vec<String> {
    let known: Vec<&str> = SHORTCUTS.iter().flat_map(|s| s.keys.iter().copied()).collect();
    scanned_keys(source).into_iter().filter(|key| !known.contains(&key.as_str())).collect()
}

/// Screen-handled keys must be represented in the table.
#[test]
fn every_key_the_screens_handle_is_in_the_table() {
    let sources = [
        ("composer.rs", include_str!("../composer.rs")),
        ("composer/render.rs", include_str!("../composer/render.rs")),
        ("control.rs", include_str!("../control.rs")),
        ("detail.rs", include_str!("../detail.rs")),
        ("doctor.rs", include_str!("../doctor.rs")),
        ("memory.rs", include_str!("../memory.rs")),
        ("mesh.rs", include_str!("../mesh.rs")),
        ("run_view.rs", include_str!("../run_view.rs")),
        ("settings.rs", include_str!("../settings.rs")),
        ("shell.rs", include_str!("../shell.rs")),
        ("superswitch.rs", include_str!("../superswitch.rs")),
        ("todo.rs", include_str!("../todo.rs")),
        ("usage.rs", include_str!("../usage.rs")),
        ("wishes.rs", include_str!("../wishes.rs")),
    ];
    let mut found = 0;
    for (file, source) in sources {
        found += scanned_keys(source).len();
        let missing = missing_scanned_keys(source);
        assert!(missing.is_empty(), "{file} handles keys absent from the shortcut table: {missing:?}");
    }
    assert!(found >= 20, "the scan found only {found} keys; the patterns no longer match the sources");
}

#[test]
fn the_scan_catches_a_key_the_table_lacks() {
    let source = r#"
        ("enter", false) => (),
        ("=" | "+" | "f12", true) => (),
    "#;
    let missing = missing_scanned_keys(source);
    assert_eq!(missing, vec![format!("{}-f12", primary("ctrl", "cmd"))]);
}

#[test]
fn every_string_shown_has_a_chinese_translation() {
    let mut keys: Vec<&str> = SHORTCUTS.iter().map(|s| s.does).collect();
    keys.extend(Area::ALL.iter().map(|a| a.title()));
    keys.extend([Kind::Command, Kind::Wish, Kind::Goal, Kind::Module, Kind::Unit, Kind::Memory].map(Kind::label));
    let source = concat!(include_str!("../palette.rs"), include_str!("search.rs"), include_str!("shortcuts.rs"));
    let used = regex::Regex::new(r#"tr\(cx, T, "((?:[^"\\]|\\.)*)"\)"#).unwrap();
    let mut owned: Vec<String> = used.captures_iter(source).map(|c| c[1].to_owned()).collect();
    let command = regex::Regex::new(r#"command\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
    owned.extend(command.captures_iter(source).map(|c| c[1].to_owned()));
    let translate_keys = regex::Regex::new(r#"\bt\("((?:[^"\\]|\\.)*)"\)"#).unwrap();
    owned.extend(translate_keys.captures_iter(source).map(|c| c[1].to_owned()));
    keys.extend(owned.iter().map(String::as_str));
    assert!(keys.len() > 60);
    for key in keys {
        let found = T.iter().chain(crate::desktop::i18n::COMMON.iter()).any(|(en, _)| *en == key);
        assert!(found, "missing translation: {key}");
    }
}
#[test]
fn review_static_capture_shows_the_open_palette_at_full_opacity() {
    let mut state = crate::desktop::demo::state();
    let now = std::time::Instant::now();
    let mut presence = Presence::default();
    presence.show(now);
    state.scene = Some("capture".into());
    let reduced = |state: &AppState| motion::capture_motion_reduced(state.reduce_motion, state.scene.as_deref(), true);
    assert_eq!(presence.level(now, reduced(&state)), 1.0,
        "a registered Palette capture must draw the open overlay");
    state.scene = Some("palette-at-0".into());
    assert_eq!(presence.level(now, reduced(&state)), 0.0);
}
