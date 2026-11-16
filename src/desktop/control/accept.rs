#![cfg(test)]

    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn entry_tab_and_shift_tab_advance_focus() {
        let mut advances = 0;
        for shift in [false, true] {
            let event = KeyDownEvent {
                keystroke: Keystroke { key: "tab".into(), modifiers: Modifiers { shift, ..Default::default() }, ..Default::default() },
                is_held: false,
                prefer_character_input: false,
            };
            assert!(escape_entry_tab(&event, || advances += 1));
        }
        assert_eq!(advances, 2);
        let event = KeyDownEvent {
            keystroke: Keystroke { key: "tab".into(), modifiers: Modifiers { control: true, ..Default::default() }, ..Default::default() },
            is_held: false,
            prefer_character_input: false,
        };
        assert!(!escape_entry_tab(&event, || advances += 1));
        assert_eq!(advances, 2);
    }

    fn production_source() -> String {
        [include_str!("../control.rs").split("#[cfg(test)]").next().unwrap(), include_str!("render.rs")].join("\n")
    }

    fn scale_violations(source: &str) -> Vec<String> {
        let mut violations = Vec::new();
        for forbidden in ["text_size(px(", ".text_xs()", ".text_sm()", "rounded_md", "rounded_lg", "rounded_xl"] {
            if source.contains(forbidden) {
                violations.push(forbidden.to_owned());
            }
        }
        for prefix in [".rounded(px(", ".rounded_t(px("] {
            for rest in source.split(prefix).skip(1) {
                let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
                match number.parse::<f32>() {
                    Ok(radius) if radius <= 4.0 => {},
                    _ => violations.push(format!("{prefix}{number}")),
                }
            }
        }
        violations
    }

    #[test]
    fn control_uses_theme_type_and_radius_scales() {
        assert_eq!(scale_violations(".rounded_t(px(8.))").len(), 1);
        assert!(scale_violations(".rounded(px(4.))").is_empty());
        let violations = scale_violations(&production_source());
        assert!(violations.is_empty(), "scale violations: {violations:?}");
    }

    #[test]
    fn literal_translation_keys_are_present_and_unique() {
        let mut keys = std::collections::HashSet::new();
        for &(key, _) in T {
            assert!(keys.insert(key), "duplicate translation key: {key}");
        }
        for rest in production_source().split("tr(cx, T, \"").skip(1) {
            let key = rest.split('"').next().expect("closing quote");
            assert!(keys.contains(key), "missing translation key: {key}");
        }
    }

    #[test]
    fn running_here_offers_send_and_stop() {
        let o = offer(RunStatus::Active, true, true, false);
        assert_eq!(o.primary, Some(Primary::Send));
        assert_eq!(o.entry, Entry::Interjection);
        assert!(o.stop);
        assert!(!o.view_only);
        assert!(!o.open_folder);
    }

    #[test]
    fn running_elsewhere_is_view_only_and_offers_nothing() {
        let o = offer(RunStatus::Active, false, true, true);
        assert_eq!(o.primary, None);
        assert_eq!(o.entry, Entry::Hidden);
        assert!(!o.stop);
        assert!(o.view_only);
    }

    #[test]
    fn blocked_offers_resume_with_a_reply_whoever_started_it() {
        for hosted in [true, false] {
            let o = offer(RunStatus::Blocked, hosted, true, false);
            assert_eq!(o.primary, Some(Primary::Resume));
            assert_eq!(o.entry, Entry::Reply);
            assert!(o.open_folder);
            assert!(!o.stop);
        }
    }

    #[test]
    fn waiting_offers_resume_now_and_the_batch() {
        for hosted in [true, false] {
            let o = offer(RunStatus::Waiting, hosted, true, false);
            assert_eq!(o.primary, Some(Primary::ResumeNow));
            assert_eq!(o.entry, Entry::Hidden);
            assert!(o.batch);
        }
    }

    #[test]
    fn done_offers_another_wish_the_folder_and_the_report() {
        for hosted in [true, false] {
            let o = offer(RunStatus::Done, hosted, true, true);
            assert_eq!(o.primary, Some(Primary::AnotherWish));
            assert!(o.open_folder);
            assert_eq!(o.report, ReportOffer::Ready);
        }
    }

    #[test]
    fn a_missing_folder_or_report_is_not_offered_as_working() {
        let blocked = offer(RunStatus::Blocked, false, false, false);
        assert!(!blocked.open_folder);
        let done = offer(RunStatus::Done, false, false, false);
        assert!(!done.open_folder);
        assert_eq!(done.report, ReportOffer::NotWritten);
    }

    #[test]
    fn only_a_run_started_here_and_running_can_be_stopped() {
        let cases = [
            (RunStatus::Active, true, true),
            (RunStatus::Active, false, false),
            (RunStatus::Blocked, true, false),
            (RunStatus::Waiting, true, false),
            (RunStatus::Done, true, false),
        ];
        for (status, hosted, can_stop) in cases {
            assert_eq!(offer(status, hosted, true, true).stop, can_stop, "{status:?} {hosted}");
        }
    }

    #[test]
    fn blank_text_cannot_be_sent() {
        assert_eq!(sendable(""), None);
        assert_eq!(sendable("   \n\t "), None);
        assert_eq!(sendable("  hello\n"), Some("hello"));
        assert_eq!(sendable("第一行\n第二行"), Some("第一行\n第二行"));
    }

    #[test]
    fn log_sources_that_are_roles_use_the_shared_role_names() {
        let name = |lang, id: &str| source_name(lang, &id.into()).to_string();
        assert_eq!(name(Lang::ZhTw, "chronos:dispatcher"), "調度員");
        assert_eq!(name(Lang::En, "chronos:memory-keeper"), "Memory keeper");
        assert_eq!(name(Lang::ZhTw, "dispatcher"), "調度員");
        assert_eq!(name(Lang::ZhTw, "read_batch"), "read_batch");
        assert_eq!(name(Lang::En, "claude"), "claude");
    }

    #[test]
    fn a_sent_message_is_a_log_line_from_you() {
        let line = you_line("先修這個", "09:05:03".into(), "你");
        assert_eq!(line.text.as_ref(), "先修這個");
        assert_eq!(line.time.as_ref(), "09:05:03");
        assert_eq!(line.source.as_ref(), "你");
        assert_eq!(line.level, LogLevel::Info);
    }

    #[test]
    fn a_selected_unit_is_addressed_with_its_module_and_goal() {
        let run = crate::desktop::demo::sample_run();
        let unit = 0;
        let module = run.units[unit].module;
        let goal = run.goals.iter().find(|g| g.modules.contains(&module)).expect("demo units belong to a goal");
        let subject = subject_of(&run, &Selection::Unit(unit)).unwrap();
        assert_eq!(subject.goal.as_ref(), Some(&goal.id));
        assert_eq!(subject.module, run.modules[module].id);
        assert_eq!(subject.unit.as_ref(), Some(&run.units[unit].id));
        assert_eq!(
            address_line(&subject, Lang::En),
            format!("About goal {} · module {} · unit {}: ", goal.id, run.modules[module].id, run.units[unit].id)
        );
        assert!(address_line(&subject, Lang::ZhTw).starts_with("關於 目標 "));
    }

    #[test]
    fn nothing_selected_or_a_gone_item_has_no_address() {
        let run = crate::desktop::demo::sample_run();
        assert_eq!(subject_of(&run, &Selection::None), None);
        assert_eq!(subject_of(&run, &Selection::Unit(9999)), None);
        assert_eq!(subject_of(&run, &Selection::Module(9999)), None);
    }

    #[test]
    fn a_module_with_no_goal_is_addressed_without_inventing_one() {
        let mut run = crate::desktop::demo::sample_run();
        run.goals.clear();
        let subject = subject_of(&run, &Selection::Module(0)).unwrap();
        assert_eq!(subject.goal, None);
        assert_eq!(address_line(&subject, Lang::En), format!("About module {}: ", run.modules[0].id));
    }

    #[test]
    fn a_second_address_replaces_the_first_and_keeps_what_was_typed() {
        let first = "About module m1: ";
        let second = "About unit u4: ";
        assert_eq!(addressed_draft("", first, None), first);
        let typed = addressed_draft("use the cache", first, None);
        assert_eq!(typed, "About module m1: use the cache");
        assert_eq!(addressed_draft(&typed, second, Some(first)), "About unit u4: use the cache");
        assert_eq!(addressed_draft("關於 單元 u1：先停下", "關於 模組 m2：", Some("關於 單元 u1：")), "關於 模組 m2：先停下");
    }

    #[test]
    fn text_that_only_looks_like_an_address_is_not_cut() {
        let ours = "About unit u4: ";
        for typed in ["About module initialization: preserve ordering", "About the cache: use less", "About module m1
and more: x"] {
            assert_eq!(addressed_draft(typed, ours, None), format!("{ours}{typed}"));
            assert_eq!(addressed_draft(typed, ours, Some("About module m1: ")), format!("{ours}{typed}"));
        }
        let first = "About module m1: ";
        let typed = addressed_draft("About module m1: keep", ours, None);
        assert_eq!(typed, "About unit u4: About module m1: keep");
        assert_eq!(addressed_draft(&typed, first, Some(ours)), "About module m1: About module m1: keep");
    }

    #[test]
    fn clock_shows_local_hours_minutes_seconds() {
        assert_eq!(clock(0), "00:00:00");
        assert_eq!(clock(3 * 3600 + 7 * 60 + 9), "03:07:09");
        assert_eq!(clock(86_400 + 61), "00:01:01");
        assert_eq!(clock(-1), "23:59:59");
    }

    #[test]
    fn log_changes_are_classified() {
        assert_eq!(log_change(true, 5, 5), LogChange::Same);
        assert_eq!(log_change(true, 5, 8), LogChange::Append);
        assert_eq!(log_change(true, 5, 3), LogChange::Rebuild);
        assert_eq!(log_change(false, 5, 5), LogChange::Rebuild);
    }

    #[test]
    fn log_levels_filter_as_labelled() {
        let levels = [LogLevel::Info, LogLevel::Ok, LogLevel::Warn, LogLevel::Error];
        for level in levels {
            assert!(Level::All.admits(level));
        }
        assert!(Level::Warn.admits(LogLevel::Warn));
        assert!(!Level::Warn.admits(LogLevel::Error));
        assert!(!Level::Error.admits(LogLevel::Warn));
        assert!(Level::Ok.admits(LogLevel::Ok));
        assert!(!Level::Info.admits(LogLevel::Ok));
    }

    #[test]
    fn long_reports_are_cut_at_a_character_boundary() {
        let (text, cut) = cut_report("短".to_owned());
        assert_eq!((text.as_str(), cut), ("短", false));
        let long = "一".repeat(REPORT_LIMIT);
        let (text, cut) = cut_report(long);
        assert!(cut);
        assert!(text.len() <= REPORT_LIMIT);
        assert!(text.chars().all(|c| c == '一'));
    }
