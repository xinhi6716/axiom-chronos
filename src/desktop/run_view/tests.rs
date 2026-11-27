use super::columns::*;
use super::super::demo::sample_run;
    use super::super::i18n::COMMON;
    use super::super::model::*;
    use super::{
        beginning, cost_text, fix_hint, one_line, required_failures, stage_key, unpriced_models, without_fix, FullTest,
        StageState, Summary, Verdict, FULL_TEST, STAGE_NAMES, TEXT,
    };
    use super::super::i18n::Lang;
    use super::{brief_of, Brief, FirstDay, Tone};
    use super::{attention_title, blocked_brief_title, work::Plain};
    use gpui_kit::SharedString;

    #[test]
    fn layout_height_accounts_for_the_control_bar() {
        let threshold = super::DETAIL_OVERVIEW_MIN + super::board::STRIP_ROW_HEIGHT;
        let padding = 8.0;
        let height = threshold + 200.0;
        assert_eq!(super::layout_height(height, false, padding), height);
        assert_eq!(super::layout_height(height, true, padding),
            height - f32::from(super::work::RUNNING_ENTRY_HEIGHT) - padding);
        assert_eq!(super::layout_height(threshold - 1.0, true, padding), threshold - 1.0);
        assert_eq!(super::layout_height(threshold, true, padding), threshold);
        assert_eq!(super::layout_height(f32::INFINITY, true, padding), f32::INFINITY);
        assert_eq!(super::layout_height(f32::NEG_INFINITY, true, padding), f32::NEG_INFINITY);
        assert!(super::layout_height(f32::NAN, true, padding).is_nan());
    }

    #[test]
    fn small_details_show_strip_only_when_attention_is_needed() {
        let height = super::layout_height(super::DETAIL_OVERVIEW_MIN + super::board::STRIP_ROW_HEIGHT + 1.0, true, 8.0);
        assert_eq!(super::board_layout(height, 1, 1, 8.0).unwrap().mode, super::BoardMode::Strip);
        assert_eq!(super::board_layout(height, 1, 0, 8.0), None);
    }

    #[test]
    fn production_code_has_no_uncapped_spinner() {
        let source = super::production_source();
        assert!(source.contains("fn details_column"));
        assert!(!source.contains("Spinner::new"));
        assert!(!source.contains("component::spinner"));
    }

    #[test]
    fn unpriced_list_uses_model_price_not_missing_usage() {
        let mut usage = crate::desktop::demo::state().runs[0].usage.clone();
        let terra = usage.models.iter_mut().find(|m| m.model.as_ref() == "gpt-6.1-terra").unwrap();
        terra.usd = None;
        terra.cached = None;
        assert_eq!(unpriced_models(&usage), usage.unpriced());
        assert_eq!(unpriced_models(&usage), vec![SharedString::from("gpt-unknown")]);
    }

    #[test]
    fn plain_titles_supply_attention_and_blocked_text_with_original_tooltips() {
        let title = Plain { shown: "Plain\n title".into(), original: Some("Technical title".into()) };
        let (shown, tooltip) = attention_title(title.clone());
        assert_eq!(shown.as_ref(), "Plain\n title");
        assert_eq!(tooltip.as_ref(), "Technical title");
        let (arg, original) = blocked_brief_title(title);
        assert_eq!(arg, "Plain");
        assert_eq!(original.as_deref(), Some("Technical title"));
    }

    #[test]
    fn untranslated_titles_keep_attention_and_blocked_fallbacks() {
        let title = Plain { shown: "Untranslated title".into(), original: None };
        let (shown, tooltip) = attention_title(title.clone());
        assert_eq!(shown.as_ref(), "Untranslated title");
        assert_eq!(tooltip.as_ref(), "Untranslated title");
        let (arg, original) = blocked_brief_title(title);
        assert_eq!(arg, "Untranslated title");
        assert_eq!(original, None);
    }

    fn run_with(states: &[UnitState]) -> Run {
        let mut run = sample_run();
        run.units.truncate(states.len());
        for (unit, state) in run.units.iter_mut().zip(states) {
            unit.state = *state;
        }
        run.status = RunStatus::Done;
        for stage in &mut run.stages {
            stage.phase = Phase::Done;
        }
        run
    }

    fn set_full_test(run: &mut Run, phase: Phase) {
        run.stages.iter_mut().find(|s| s.name == FULL_TEST).unwrap().phase = phase;
    }

    #[test]
    fn one_line_collapses_whitespace_and_stays_bounded() {
        assert_eq!(one_line("  first\n\n second\u{3000}third\t", 400).as_ref(), "first second third");
        let long = "長".repeat(10_000);
        assert_eq!(one_line(&long, 400).chars().count(), 400);
    }

    #[test]
    fn beginning_cuts_only_between_characters() {
        assert_eq!(beginning("願望清單", 2), ("願望", true));
        assert_eq!(beginning("願望", 2), ("願望", false));
        assert_eq!(beginning("", 2), ("", false));
    }

    #[test]
    fn cost_is_a_dash_when_unknown_and_never_a_guess() {
        assert_eq!(cost_text(None).as_ref(), "—");
        assert_eq!(cost_text(Some(f64::NAN)).as_ref(), "—");
        assert_eq!(cost_text(Some(-1.)).as_ref(), "—");
        assert_eq!(cost_text(Some(0.)).as_ref(), "$0.00");
        assert_eq!(cost_text(Some(116.123)).as_ref(), "$116.12");
    }

    #[test]
    fn models_without_a_price_are_named() {
        let usage = sample_run().usage;
        assert_eq!(unpriced_models(&usage), vec![SharedString::from("gpt-unknown")]);
        assert!(unpriced_models(&Usage::default()).is_empty());
    }

    #[test]
    fn a_running_stage_reads_as_what_its_run_is_doing() {
        assert_eq!(StageState::of(Phase::Running, RunStatus::Active), StageState::Running);
        assert_eq!(StageState::of(Phase::Running, RunStatus::Waiting), StageState::OnBatch);
        assert_eq!(StageState::of(Phase::Running, RunStatus::Blocked), StageState::NeedsYou);
        assert_eq!(StageState::of(Phase::Running, RunStatus::Done), StageState::Unfinished);
    }

    #[test]
    fn a_finished_run_never_says_a_later_stage_is_still_waiting() {
        assert_eq!(StageState::of(Phase::Waiting, RunStatus::Done), StageState::Unfinished);
        assert_eq!(StageState::of(Phase::Waiting, RunStatus::Active), StageState::Waiting);
        assert_eq!(StageState::of(Phase::Done, RunStatus::Blocked), StageState::Done);
        assert_eq!(StageState::of(Phase::Failed, RunStatus::Done), StageState::Failed);
    }

    #[test]
    fn summary_counts_only_verified_units_as_verified() {
        let run = run_with(&[UnitState::Verified, UnitState::Built, UnitState::Verified, UnitState::Failed]);
        let summary = Summary::of(&run);
        assert_eq!((summary.verified, summary.total), (2, 4));
        assert_eq!(summary.verdict, Verdict::NotVerified);
    }

    #[test]
    fn every_unverified_unit_is_listed_with_the_worst_first() {
        let run = run_with(&[
            UnitState::Pending,
            UnitState::Running,
            UnitState::Verified,
            UnitState::Built,
            UnitState::Failed,
        ]);
        assert_eq!(Summary::of(&run).unverified, vec![4, 3, 1, 0]);
    }

    #[test]
    fn verdict_requires_the_full_test_to_have_passed() {
        let mut run = run_with(&[UnitState::Verified]);
        assert_eq!(Summary::of(&run).verdict, Verdict::Clean);
        assert_eq!(Summary::of(&run).full_test, FullTest::Passed);

        set_full_test(&mut run, Phase::Failed);
        assert_eq!(Summary::of(&run).verdict, Verdict::TestFailed);
        assert_eq!(Summary::of(&run).full_test, FullTest::Failed);

        set_full_test(&mut run, Phase::Waiting);
        assert_eq!(Summary::of(&run).verdict, Verdict::TestNotRun);
        assert_eq!(Summary::of(&run).full_test, FullTest::NotRun);
    }

    #[test]
    fn missing_stage_data_reads_as_unknown_not_passed() {
        let mut run = run_with(&[UnitState::Verified]);
        run.stages.clear();
        assert_eq!(Summary::of(&run).full_test, FullTest::Unknown);
    }

    #[test]
    fn a_run_without_units_is_not_called_verified() {
        let summary = Summary::of(&run_with(&[]));
        assert_eq!(summary.verdict, Verdict::NoUnits);
        assert_eq!(summary.fraction(), 0.);
    }

    #[test]
    fn headline_counts_the_units_it_names() {
        let one = Summary::of(&run_with(&[UnitState::Failed, UnitState::Verified]));
        assert_eq!(one.headline(), ("1 unit is not verified", None));
        let many = Summary::of(&run_with(&[UnitState::Failed, UnitState::Built]));
        assert_eq!(many.headline(), ("{n} units are not verified", Some(2)));
    }

    #[test]
    fn only_failed_checks_block_a_wish() {
        let check = |name: &'static str, status| Check { name: name.into(), status, detail: "".into() };
        let checks = [
            check("claude", CheckStatus::Ok),
            check("codegraph", CheckStatus::Warn),
            check("codex", CheckStatus::Fail),
        ];
        let failures = required_failures(&checks);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].name.as_ref(), "codex");
    }

    #[test]
    fn fix_hints_cover_every_required_check_the_doctor_reports() {
        for name in ["claude", "codex", "sqlite fts5", "state", "pwsh"] {
            let hint = fix_hint(name).unwrap_or_else(|| panic!("no hint for {name}"));
            assert!(TEXT.iter().any(|(key, _)| *key == hint), "untranslated hint for {name}");
        }
        assert_eq!(fix_hint("codegraph"), None);
    }

    #[test]
    fn the_doctors_fix_is_not_said_twice() {
        let fix = fix_hint("claude");
        assert_eq!(without_fix("not on PATH. Install Claude Code and sign in with `claude`.", fix), "not on PATH.");
        assert_eq!(without_fix("claude failed: exit 1", fix), "claude failed: exit 1");
        assert_eq!(without_fix("anything", None), "anything");
    }

    #[test]
    fn stage_names_translate_only_when_known() {
        assert_eq!(stage_key("Full test"), Some("Full test"));
        assert_eq!(stage_key("Something new"), None);
        for key in STAGE_NAMES {
            assert!(COMMON.iter().chain(TEXT.iter()).any(|(k, _)| *k == key), "no translation for {key}");
        }
    }

    #[test]
    fn state_words_have_translations() {
        let unit_words = [
            UnitState::Pending,
            UnitState::Running,
            UnitState::Built,
            UnitState::Verified,
            UnitState::Failed,
        ]
        .map(UnitState::label);
        let stage_words = [
            StageState::Done,
            StageState::Running,
            StageState::Waiting,
            StageState::Failed,
            StageState::NeedsYou,
            StageState::OnBatch,
            StageState::Unfinished,
        ]
        .map(StageState::word);
        for key in unit_words.iter().chain(stage_words.iter()) {
            assert!(COMMON.iter().chain(TEXT.iter()).any(|(k, _)| k == key), "no translation for {key}");
        }
    }


    fn running_run(running_units: usize) -> Run {
        let mut run = sample_run();
        run.status = RunStatus::Active;
        for unit in &mut run.units {
            unit.state = UnitState::Pending;
        }
        for unit in run.units.iter_mut().take(running_units) {
            unit.state = UnitState::Running;
        }
        run
    }

    #[test]
    fn pending_approval_names_the_action_and_target() {
        let state = crate::desktop::demo::state();
        let run = &state.runs[0];
        let card = crate::desktop::ux::seams::ApprovalCard {
            action_id: "publish".into(), version: 1, session: run.session.to_string(),
            action: "Publish".into(), target: "Research report".into(),
            scope: "report".into(), cost_usd: None,
        };
        let text = super::banner_attention(&state, run, std::slice::from_ref(&card)).text(&brief_of(run), Lang::En);
        let mut state = state;
        state.ux.approvals.cards = Some(vec![card]);
        assert_eq!(super::banner::wish_decision(&state, &state.runs[0], Lang::En).as_deref(),
            Some("Approve or reject Publish Research report"));
        assert!(text.contains("Publish Research report"), "{text}");
    }

    #[test]
    fn failed_unit_names_the_retry_or_waive_decision() {
        let mut run = running_run(0);
        run.status = RunStatus::Blocked;
        run.needs.clear();
        run.units[0].state = UnitState::Failed;
        let decision = super::banner::run_decision(&run, Lang::En);
        let lines = super::board::board_lines(&run, None, 0, Lang::En, decision.as_deref());
        let expected = format!("Retry or waive {}", run.units[0].id);
        assert!(lines.facts.contains(&expected), "{lines:?}");
    }

    #[test]
    fn waiting_on_work_is_not_a_pending_decision() {
        let mut run = running_run(0);
        run.status = RunStatus::Waiting;
        run.needs = vec![Need {
            kind: NeedKind::Waiting, title: "Background batch running".into(), note: "".into(),
        }];
        let decision = super::banner::run_decision(&run, Lang::En);
        let lines = super::board::board_lines(&run, None, 0, Lang::En, decision.as_deref());
        assert!(!lines.facts.to_lowercase().contains("needs you"), "{lines:?}");
    }

    #[test]
    fn round5_waiting_and_interjection_keep_the_ordinary_brief() {
        let mut state = crate::desktop::demo::state();
        for (status, kind) in [(RunStatus::Waiting, NeedKind::Waiting), (RunStatus::Active, NeedKind::Interjection)] {
            let mut run = running_run(2);
            run.status = status;
            run.needs = vec![Need { kind, title: "Background work".into(), note: "".into() }];
            state.runs = vec![run];
            let run = &state.runs[0];
            let attention = super::banner_attention(&state, run, &[]);
            assert!(!attention.requires_action());
            for lang in [Lang::En, Lang::ZhTw] {
                let brief = brief_of(run);
                assert_eq!(attention.text(&brief, lang), brief.text(lang));
            }
        }
    }

    #[test]
    fn round5_batch_card_says_no_action_is_needed() {
        let state = crate::desktop::demo::state();
        let run = state.runs.iter().find(|run| run.status == RunStatus::Waiting).unwrap();
        let entry = state.board.get(&run.session);
        assert!(entry.is_some());
        for (lang, expected) in [
            (Lang::En, "Work progress has been updated — Waiting for the batch to finish; nothing needed from you now"),
            (Lang::ZhTw, "工作進度已更新，接下來：等待批次完成，目前無須操作"),
        ] {
            let decision = super::banner::wish_decision(&state, run, lang);
            let lines = super::board::board_lines(run, entry, 0, lang, decision.as_deref());
            assert_eq!(super::board::board_line(&lines, lang), expected);
        }
    }

    #[test]
    fn review_waiting_card_keeps_the_summary_and_the_writer_note() {
        let mut run = running_run(0);
        run.status = RunStatus::Waiting;
        let mut entry = BoardEntry {
            status: BoardStatus::Failed("rate limit".into()),
            text: Some(BoardText { recent: "A real summary.".into(), next: Some("Continue with the next step.".into()), written_unix: 0 }),
        };
        for (lang, clause, failed, old_next) in [
            (Lang::En, "Waiting for the batch to finish; nothing needed from you now", "Could not update (rate limit)", "Continue with the next step"),
            (Lang::ZhTw, "等待批次完成，目前無須操作", "無法更新（rate limit）", "繼續下一步"),
        ] {
            entry.status = BoardStatus::Failed("rate limit".into());
            let lines = super::board::board_lines(&run, Some(&entry), 120, lang, None);
            assert_eq!(lines.recent.as_deref(), Some("A real summary."), "{lines:?}");
            assert_eq!(lines.next.as_deref(), Some(clause), "{lines:?}");
            assert!(lines.note.as_deref().is_some_and(|note| note.contains(failed)), "{lines:?}");
            let line = super::board::board_line(&lines, lang);
            // compact_line joins exactly these parts when the run has no decision.
            let compact = super::board::line_with_note(&line, lines.note.as_deref());
            let card = super::board::card_parts(&lines, true, lang).next.unwrap_or_default();
            for shown in [&line, &compact, &card] {
                assert!(shown.contains("A real summary") && shown.contains(clause) && !shown.contains(old_next), "{shown}");
            }
            assert!(compact.contains(failed) && card.contains(failed), "{compact} / {card}");
            // A missing or Off entry shows the clause as the card's only line.
            entry.status = BoardStatus::Off;
            for missing in [None, Some(&entry)] {
                let lines = super::board::board_lines(&run, missing, 120, lang, None);
                assert_eq!((lines.recent.as_deref(), lines.next.as_deref(), lines.note.as_deref()), (None, Some(clause), None));
                assert_eq!(super::board::board_line(&lines, lang), clause);
            }
        }
    }

    #[test]
    fn run_banner_surfaces_approvals_and_wishes_needing_attention() {
        let mut selected = running_run(2);
        selected.session = "selected".into();
        selected.project = "Sample lab".into();
        let mut other = running_run(0);
        other.session = "other".into();
        other.status = RunStatus::Blocked;
        other.needs.push(Need { kind: NeedKind::Blocked, title: "Check input".into(), note: "".into() });
        let card = crate::desktop::ux::seams::ApprovalCard {
            action_id: "publish".into(), version: 1, session: "selected".into(),
            action: "Publish".into(), target: "Research report".into(),
            scope: "report".into(), cost_usd: None,
        };
        let mut state = crate::desktop::demo::state();
        for (cards, include_other, current, others) in [
            (vec![card.clone()], true, 1, 1),
            (vec![card.clone()], false, 1, 0),
            (vec![], true, 0, 1),
        ] {
            state.runs = vec![selected.clone()];
            if include_other { state.runs.push(other.clone()); }
            let attention = super::banner_attention(&state, &selected, &cards);
            assert_eq!((attention.approvals, attention.other_wishes), (current, others));
            for lang in [Lang::En, Lang::ZhTw] {
                let shown = attention.text(&brief_of(&selected), lang);
                assert!(!shown.contains("Nothing needs you") && !shown.contains("不需要你動手"), "{shown}");
                assert!(shown.starts_with("Sample lab") && shown.contains('2'), "{shown}");
            }
        }
        let key = state.ux.approvals.key_for(&card);
        state.ux.approvals.finish(&key, Ok(crate::desktop::ux::seams::ApprovalReceipt {
            action_id: card.action_id.clone(), key: key.clone(),
            outcome: crate::desktop::ux::seams::ApprovalOutcome::Rejected,
        }));
        assert_eq!(super::banner_attention(&state, &selected, &[card]).approvals, 0);
        selected.needs.push(Need { kind: NeedKind::Blocked, title: "Check input".into(), note: "".into() });
        let attention = super::banner_attention(&state, &selected, &[]);
        assert!(attention.text(&brief_of(&selected), Lang::En).contains("Check input"));
    }

    #[test]
    fn building_units_is_said_with_the_real_count_and_no_action_asked() {
        let brief = brief_of(&running_run(2));
        assert_eq!(brief.tone, Tone::Working);
        assert_eq!(brief.text(Lang::ZhTw), "正在建造 2 個單元，暫時不需要你動手；建好後會逐項驗收。");
        assert!(brief.text(Lang::En).starts_with("Building 2 units."));
        let one = brief_of(&running_run(1));
        assert!(one.text(Lang::En).starts_with("Building 1 unit."), "{}", one.text(Lang::En));
    }

    #[test]
    fn with_no_unit_running_the_running_stage_decides_the_sentence() {
        let mut run = running_run(0);
        for stage in &mut run.stages {
            stage.phase = Phase::Waiting;
        }
        run.stages.iter_mut().find(|s| s.name == "Astra").unwrap().phase = Phase::Running;
        assert!(brief_of(&run).text(Lang::En).starts_with("Astra is planning."));
        run.stages.iter_mut().find(|s| s.name == "Astra").unwrap().phase = Phase::Done;
        run.stages.iter_mut().find(|s| s.name == "Full test").unwrap().phase = Phase::Running;
        assert!(brief_of(&run).text(Lang::En).starts_with("Running the full test."));
        for stage in &mut run.stages {
            stage.phase = Phase::Waiting;
        }
        assert!(brief_of(&run).text(Lang::En).starts_with("Chronos is working."), "unknown stage says no more than that");
        run.units.clear();
        assert!(brief_of(&run).text(Lang::En).starts_with("Chronos is starting."));
    }

    #[test]
    fn a_blocked_run_says_it_needs_the_person_and_quotes_its_own_note() {
        let mut run = sample_run();
        run.status = RunStatus::Blocked;
        run.needs = vec![Need { kind: NeedKind::Blocked, title: "A credential is needed".into(), note: "x".into() }];
        let brief = brief_of(&run);
        assert_eq!(brief.tone, Tone::NeedsYou);
        assert_eq!(brief.args, vec!["A credential is needed".to_owned()]);
        assert!(!brief.text(Lang::En).contains("Nothing needs you"));
        run.needs.clear();
        let bare = brief_of(&run);
        assert_eq!(bare.tone, Tone::NeedsYou);
        assert!(bare.args.is_empty());
    }

    #[test]
    fn waiting_and_interrupted_runs_are_told_apart() {
        let mut run = sample_run();
        run.status = RunStatus::Waiting;
        assert_eq!(brief_of(&run).tone, Tone::Waiting);
        run.status = RunStatus::LimitWait;
        assert!(brief_of(&run).text(Lang::En).contains("usage limit"));
        run.status = RunStatus::Interrupted;
        assert_eq!(brief_of(&run).tone, Tone::NeedsYou);
    }

    #[test]
    fn finished_is_claimed_only_when_everything_is_verified_and_the_test_passed() {
        let mut run = run_with(&[UnitState::Verified, UnitState::Verified]);
        let brief = brief_of(&run);
        assert_eq!(brief.tone, Tone::Finished);
        assert_eq!(brief.args, vec!["2".to_owned()]);
        set_full_test(&mut run, Phase::Failed);
        assert_eq!(brief_of(&run).tone, Tone::Unsettled);
        assert!(brief_of(&run).text(Lang::En).contains("full test failed"));
        let mut partial = run_with(&[UnitState::Verified, UnitState::Failed, UnitState::Built]);
        let brief = brief_of(&partial);
        assert_eq!(brief.tone, Tone::Unsettled);
        assert_eq!(brief.args, vec!["2".to_owned()]);
        partial.units.clear();
        assert_eq!(brief_of(&partial).tone, Tone::Unsettled, "no units is never finished");
    }

    #[test]
    fn every_sentence_the_brief_can_say_is_translated() {
        let mut briefs: Vec<Brief> = vec![];
        let mut run = running_run(1);
        briefs.push(brief_of(&run));
        run.units[1].state = UnitState::Running;
        briefs.push(brief_of(&run));
        for name in ["Astra", "Critic", "Architect", "Build", "Full test", "Memory", "Report", "none"] {
            let mut r = running_run(0);
            for stage in &mut r.stages {
                stage.phase = if stage.name == name { Phase::Running } else { Phase::Waiting };
            }
            briefs.push(brief_of(&r));
            r.units.clear();
            briefs.push(brief_of(&r));
        }
        for status in [RunStatus::Waiting, RunStatus::LimitWait, RunStatus::Interrupted, RunStatus::Blocked] {
            let mut r = sample_run();
            r.status = status;
            r.needs.clear();
            briefs.push(brief_of(&r));
            r.needs = vec![Need { kind: NeedKind::Blocked, title: "t".into(), note: String::new().into() }];
            briefs.push(brief_of(&r));
        }
        let verified = run_with(&[UnitState::Verified]);
        briefs.push(brief_of(&verified));
        let mut failed_test = verified.clone();
        set_full_test(&mut failed_test, Phase::Failed);
        briefs.push(brief_of(&failed_test));
        let mut not_run = verified.clone();
        set_full_test(&mut not_run, Phase::Waiting);
        briefs.push(brief_of(&not_run));
        briefs.push(brief_of(&run_with(&[UnitState::Failed])));
        briefs.push(brief_of(&run_with(&[UnitState::Failed, UnitState::Built])));
        briefs.push(brief_of(&run_with(&[])));
        for brief in briefs {
            let zh = TEXT.iter().find(|(en, _)| *en == brief.key);
            assert!(zh.is_some(), "no translation for {:?}", brief.key);
            assert_eq!(brief.key.matches("{}").count(), brief.args.len(), "{:?}", brief.key);
            assert_eq!(zh.unwrap().1.matches("{}").count(), brief.args.len(), "{:?}", brief.key);
            assert!(!brief.text(Lang::ZhTw).contains("{}"));
        }
    }

    fn ok_check(name: &str) -> Check {
        Check { name: name.to_owned().into(), status: CheckStatus::Ok, detail: "1.0".into() }
    }

    #[test]
    fn the_first_day_ticks_only_from_what_is_true() {
        let day = FirstDay::of(&[], &[], false);
        assert_eq!(day, FirstDay { tools: false, signed_in: false, project: false, wish: false });
        assert!(!day.complete());
        assert_eq!(day.done_count(), 0);

        let checks = [ok_check("claude"), ok_check("codex")];
        let day = FirstDay::of(&checks, &[], false);
        assert!(day.tools && day.signed_in && !day.project && !day.wish);
        assert_eq!(day.done_count(), 2);
    }

    #[test]
    fn a_missing_tool_and_a_signed_out_tool_untick_different_items() {
        let missing = Check {
            name: "codex".into(),
            status: CheckStatus::Fail,
            detail: "not on PATH. Install the Codex CLI and sign in.".into(),
        };
        let day = FirstDay::of(&[ok_check("claude"), missing], &[], false);
        assert!(!day.tools && !day.signed_in);

        let signed_out =
            Check { name: "codex".into(), status: CheckStatus::Fail, detail: "codex failed: not logged in".into() };
        let day = FirstDay::of(&[ok_check("claude"), signed_out], &[], false);
        assert!(day.tools, "found on PATH");
        assert!(!day.signed_in, "but failing");
        let day = FirstDay::of(&[ok_check("claude")], &[], false);
        assert!(!day.tools, "codex is not reported at all");
    }

    #[test]
    fn a_project_counts_from_the_recent_list_or_from_a_run_with_a_folder() {
        assert!(FirstDay::of(&[], &[], true).project);
        let mut run = sample_run();
        run.cwd = Some("E:/work".into());
        assert!(FirstDay::of(&[], &[run.clone()], false).project);
        run.cwd = None;
        assert!(!FirstDay::of(&[], &[run], false).project);
    }

    #[test]
    fn only_a_wish_that_ended_ticks_the_last_item_and_all_four_complete_the_list() {
        let checks = [ok_check("claude"), ok_check("codex")];
        let mut run = sample_run();
        run.cwd = Some("E:/work".into());
        for status in [RunStatus::Active, RunStatus::Waiting, RunStatus::Blocked, RunStatus::Interrupted] {
            run.status = status;
            assert!(!FirstDay::of(&checks, &[run.clone()], true).wish, "{status:?}");
        }
        run.status = RunStatus::Done;
        let day = FirstDay::of(&checks, &[run], false);
        assert!(day.wish && day.complete());
    }

    #[test]
    fn the_translation_table_has_no_duplicate_keys() {
        let mut keys: Vec<_> = TEXT.iter().map(|(key, _)| *key).collect();
        keys.sort_unstable();
        let total = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), total);
    }
