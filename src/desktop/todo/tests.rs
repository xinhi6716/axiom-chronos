use super::*;
    use super::super::model::{Stage, UnitFiles, Usage};
    use std::prelude::v1::test;

    #[test]
    fn production_code_has_no_uncapped_spinner() {
        let source = super::production_source();
        assert!(!source.contains("Spinner::new"));
        assert!(!source.contains("component::spinner"));
    }

    fn unit(module: usize, state: UnitState) -> Unit {
        Unit {
            id: "u".into(),
            title: "title".into(),
            module,
            state,
            raw_state: "".into(),
            attempts: 1,
            files: UnitFiles::default(),
        }
    }

    fn module(units: Vec<usize>) -> Module {
        Module { id: "m".into(), purpose: "purpose".into(), depends: vec![], units, contract: None }
    }

    fn goal(modules: Vec<usize>) -> GoalItem {
        GoalItem { id: "G".into(), title: "goal".into(), modules }
    }

    fn run_of(goals: Vec<GoalItem>, modules: Vec<Module>, units: Vec<Unit>) -> Run {
        Run {
            started_at: None,
            session: "s".into(),
            project: "p".into(),
            cwd: None,
            wish: "w".into(),
            status: RunStatus::Active,
            hosted: true,
            started: "".into(),
            stages: vec![],
            goals,
            modules,
            units,
            usage: Usage::default(),
            needs: vec![],
            log: vec![],
            decisions: vec![],
            report: None,
            elapsed: None,
            warnings: vec![],
            notes: vec![],
        }
    }

    fn sample() -> Run {
        run_of(
            vec![goal(vec![0, 1]), goal(vec![2])],
            vec![module(vec![0, 1]), module(vec![2]), module(vec![3, 4])],
            vec![
                unit(0, UnitState::Verified),
                unit(0, UnitState::Running),
                unit(1, UnitState::Verified),
                unit(2, UnitState::Failed),
                unit(2, UnitState::Built),
            ],
        )
    }

    fn keys(rows: &[Row]) -> Vec<RowKey> {
        rows.iter().map(|r| r.key).collect()
    }

    fn all_rows(run: &Run) -> Vec<Row> {
        build_rows(run, &Expansion::default(), Filter::All, &Selection::None)
    }

    fn stage(name: &'static str, phase: Phase) -> Stage {
        Stage { name: name.into(), phase, note: None }
    }

    fn tally_of(states: &[UnitState]) -> Tally {
        let mut tally = Tally::default();
        for state in states {
            tally.add(Some(*state));
        }
        tally
    }

    #[test]
    fn empty_module_is_not_done() {
        assert_eq!(Tally::default().progress(), Progress::Pending);
    }

    #[test]
    fn module_is_done_only_when_every_unit_is_verified() {
        assert_eq!(tally_of(&[UnitState::Verified, UnitState::Verified]).progress(), Progress::Done);
        assert_eq!(tally_of(&[UnitState::Verified, UnitState::Pending]).progress(), Progress::Partial);
        assert_eq!(tally_of(&[UnitState::Verified, UnitState::Built]).progress(), Progress::Review);
    }

    #[test]
    fn progress_prefers_what_needs_attention() {
        let failed_while_running = tally_of(&[UnitState::Failed, UnitState::Running, UnitState::Verified]);
        assert_eq!(failed_while_running.progress(), Progress::Failed);
        assert_eq!(tally_of(&[UnitState::Running, UnitState::Built]).progress(), Progress::Running);
    }

    #[test]
    fn a_unit_that_cannot_be_found_keeps_a_module_from_done() {
        let run = run_of(vec![], vec![], vec![unit(0, UnitState::Verified)]);
        let tally = Tally::of(&run, &[0, 7]);
        assert_eq!(tally.unknown, 1);
        assert_eq!(tally.progress(), Progress::Partial);
    }

    #[test]
    fn goal_without_modules_is_neutral() {
        let (_, progress) = goal_summary(&goal(vec![]), &[]);
        assert_eq!(progress, Progress::Unknown);
    }

    #[test]
    fn goal_naming_only_missing_modules_is_neutral() {
        let (_, progress) = goal_summary(&goal(vec![4, 9]), &[Tally::default()]);
        assert_eq!(progress, Progress::Unknown);
    }

    #[test]
    fn goal_with_a_missing_module_is_never_done() {
        let tallies = [tally_of(&[UnitState::Verified])];
        let (tally, progress) = goal_summary(&goal(vec![0, 9]), &tallies);
        assert_eq!(tally.unknown, 1);
        assert_eq!(progress, Progress::Partial);
    }

    #[test]
    fn goal_counts_a_repeated_module_once() {
        let tallies = [tally_of(&[UnitState::Verified, UnitState::Pending])];
        let (tally, _) = goal_summary(&goal(vec![0, 0]), &tallies);
        assert_eq!(tally.total(), 2);
    }

    #[test]
    fn goal_state_comes_from_its_modules() {
        let run = sample();
        let tallies: Vec<Tally> = run.modules.iter().map(|m| Tally::of(&run, &m.units)).collect();
        assert_eq!(goal_summary(&run.goals[0], &tallies).1, Progress::Running);
        assert_eq!(goal_summary(&run.goals[1], &tallies).1, Progress::Failed);
    }

    #[test]
    fn modules_needing_attention_open_by_default() {
        let rows = all_rows(&sample());
        assert_eq!(
            keys(&rows),
            vec![
                RowKey::Goal(0),
                RowKey::Module { goal: Some(0), module: 0 },
                RowKey::Unit { goal: Some(0), module: Some(0), unit: 0 },
                RowKey::Unit { goal: Some(0), module: Some(0), unit: 1 },
                RowKey::Module { goal: Some(0), module: 1 },
                RowKey::Goal(1),
                RowKey::Module { goal: Some(1), module: 2 },
                RowKey::Unit { goal: Some(1), module: Some(2), unit: 3 },
                RowKey::Unit { goal: Some(1), module: Some(2), unit: 4 },
            ]
        );
    }

    #[test]
    fn finished_goals_start_closed_and_a_user_can_open_them() {
        let run = run_of(vec![goal(vec![0])], vec![module(vec![0])], vec![unit(0, UnitState::Verified)]);
        assert_eq!(keys(&all_rows(&run)), vec![RowKey::Goal(0)]);
        let mut expansion = Expansion::default();
        expansion.set(RowKey::Goal(0), true);
        let rows = build_rows(&run, &expansion, Filter::All, &Selection::None);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].open, Some(true));
    }

    #[test]
    fn a_user_can_close_a_module_with_active_work() {
        let run = sample();
        let mut expansion = Expansion::default();
        expansion.set(RowKey::Module { goal: Some(0), module: 0 }, false);
        let rows = build_rows(&run, &expansion, Filter::All, &Selection::None);
        assert!(!rows.iter().any(|r| matches!(r.key, RowKey::Unit { unit: 0 | 1, .. })));
    }

    #[test]
    fn rows_with_nothing_under_them_have_no_chevron() {
        let run = run_of(vec![goal(vec![])], vec![module(vec![])], vec![]);
        let rows = all_rows(&run);
        assert_eq!(rows[0].open, None);
        assert_eq!(rows.iter().find(|r| matches!(r.key, RowKey::Module { .. })).unwrap().open, None);
    }

    #[test]
    fn filter_keeps_only_matching_units_and_their_parents() {
        let run = sample();
        let rows = build_rows(&run, &Expansion::default(), Filter::Failed, &Selection::None);
        assert_eq!(
            keys(&rows),
            vec![
                RowKey::Goal(1),
                RowKey::Module { goal: Some(1), module: 2 },
                RowKey::Unit { goal: Some(1), module: Some(2), unit: 3 },
            ]
        );
    }

    #[test]
    fn filtering_ignores_what_is_closed() {
        let run = sample();
        let mut expansion = Expansion::default();
        expansion.set(RowKey::Goal(0), false);
        expansion.set(RowKey::Module { goal: Some(0), module: 0 }, false);
        let rows = build_rows(&run, &expansion, Filter::Active, &Selection::None);
        assert!(rows.iter().any(|r| matches!(r.key, RowKey::Unit { unit: 1, .. })));
        assert!(rows.iter().all(|r| r.open.is_none()));
    }

    #[test]
    fn filters_match_the_right_states() {
        assert!(Filter::Active.matches(UnitState::Running));
        assert!(!Filter::Active.matches(UnitState::Built));
        assert!(Filter::Review.matches(UnitState::Built));
        assert!(Filter::Failed.matches(UnitState::Failed));
        assert!(!Filter::Failed.matches(UnitState::Verified));
        assert!(Filter::All.matches(UnitState::Pending));
    }

    #[test]
    fn filter_counts_come_from_the_tally() {
        let tally = tally_of(&[UnitState::Running, UnitState::Built, UnitState::Built, UnitState::Failed]);
        assert_eq!(Filter::All.count(tally), 4);
        assert_eq!(Filter::Active.count(tally), 1);
        assert_eq!(Filter::Review.count(tally), 2);
        assert_eq!(Filter::Failed.count(tally), 1);
    }

    #[test]
    fn a_filter_never_hides_the_selected_unit() {
        let run = sample();
        let rows = build_rows(&run, &Expansion::default(), Filter::Failed, &Selection::Unit(2));
        let selected: Vec<_> = rows.iter().filter(|r| r.selected).map(|r| r.key).collect();
        assert_eq!(selected, vec![RowKey::Unit { goal: Some(0), module: Some(1), unit: 2 }]);
    }

    #[test]
    fn a_filter_never_hides_the_selected_module() {
        let run = sample();
        let rows = build_rows(&run, &Expansion::default(), Filter::Failed, &Selection::Module(1));
        assert!(rows.iter().any(|r| r.key == RowKey::Module { goal: Some(0), module: 1 } && r.selected));
    }

    #[test]
    fn modules_linked_to_no_goal_are_still_listed() {
        let run = run_of(
            vec![goal(vec![0])],
            vec![module(vec![0]), module(vec![1])],
            vec![unit(0, UnitState::Pending), unit(1, UnitState::Pending)],
        );
        let rows = all_rows(&run);
        let section = rows.iter().position(|r| r.key == RowKey::Section).expect("a section");
        assert_eq!(rows[section + 1].key, RowKey::Module { goal: None, module: 1 });
    }

    #[test]
    fn without_goals_modules_need_no_section() {
        let run = run_of(vec![], vec![module(vec![0])], vec![unit(0, UnitState::Running)]);
        let rows = all_rows(&run);
        assert!(rows.iter().all(|r| r.key != RowKey::Section));
        assert_eq!(rows[0].key, RowKey::Module { goal: None, module: 0 });
    }

    #[test]
    fn units_no_module_claims_are_still_listed() {
        let run = run_of(vec![goal(vec![0])], vec![module(vec![0])], vec![unit(0, UnitState::Pending), unit(9, UnitState::Failed)]);
        let rows = all_rows(&run);
        assert!(rows.iter().any(|r| r.key == RowKey::Unit { goal: None, module: None, unit: 1 }));
    }

    #[test]
    fn every_module_and_unit_appears_when_everything_is_open() {
        let run = sample();
        let mut expansion = Expansion::default();
        for g in 0..run.goals.len() {
            expansion.goals.insert(g, true);
        }
        for m in 0..run.modules.len() {
            expansion.modules.insert(m, true);
        }
        let rows = build_rows(&run, &expansion, Filter::All, &Selection::None);
        for m in 0..run.modules.len() {
            assert!(rows.iter().any(|r| matches!(r.key, RowKey::Module { module, .. } if module == m)));
        }
        for u in 0..run.units.len() {
            assert!(rows.iter().any(|r| matches!(r.key, RowKey::Unit { unit, .. } if unit == u)));
        }
    }

    #[test]
    fn indices_out_of_range_do_not_panic() {
        let run = run_of(vec![goal(vec![5])], vec![module(vec![8])], vec![]);
        let rows = all_rows(&run);
        assert_eq!(rows[0].progress, Progress::Unknown);
        assert!(rows.iter().any(|r| matches!(r.key, RowKey::Module { module: 0, .. })));
    }

    #[test]
    fn selecting_a_goal_selects_the_module_that_most_needs_a_look() {
        let run = run_of(
            vec![goal(vec![0, 1, 2])],
            vec![module(vec![0]), module(vec![1]), module(vec![2])],
            vec![unit(0, UnitState::Verified), unit(1, UnitState::Running), unit(2, UnitState::Failed)],
        );
        assert_eq!(selection_of(&run, RowKey::Goal(0)), Selection::Module(2));
    }

    #[test]
    fn a_goal_with_unknown_modules_selects_nothing() {
        let run = run_of(vec![goal(vec![])], vec![], vec![]);
        assert_eq!(selection_of(&run, RowKey::Goal(0)), Selection::None);
    }

    #[test]
    fn rows_select_their_own_item() {
        let run = sample();
        assert_eq!(selection_of(&run, RowKey::Module { goal: Some(0), module: 1 }), Selection::Module(1));
        assert_eq!(selection_of(&run, RowKey::Unit { goal: None, module: None, unit: 3 }), Selection::Unit(3));
    }

    #[test]
    fn revealing_a_unit_opens_its_module_and_goal() {
        let run = run_of(
            vec![goal(vec![0])],
            vec![module(vec![0])],
            vec![unit(0, UnitState::Verified)],
        );
        let mut expansion = Expansion::default();
        expand_for(&run, &mut expansion, &Selection::Unit(0));
        assert_eq!(keys(&build_rows(&run, &expansion, Filter::All, &Selection::Unit(0))).len(), 3);
    }

    #[test]
    fn revealing_a_module_opens_its_goal_only() {
        let run = run_of(
            vec![goal(vec![0])],
            vec![module(vec![0])],
            vec![unit(0, UnitState::Verified)],
        );
        let mut expansion = Expansion::default();
        expand_for(&run, &mut expansion, &Selection::Module(0));
        assert_eq!(expansion.goals.get(&0), Some(&true));
        assert!(expansion.modules.is_empty());
    }

    #[test]
    fn reveal_finds_a_unit_whose_declared_module_is_wrong() {
        let run = run_of(vec![goal(vec![1])], vec![module(vec![]), module(vec![0])], vec![unit(0, UnitState::Verified)]);
        let mut expansion = Expansion::default();
        expand_for(&run, &mut expansion, &Selection::Unit(0));
        assert_eq!(expansion.modules.get(&1), Some(&true));
    }

    #[test]
    fn follow_prefers_running_units() {
        let rows = all_rows(&sample());
        assert_eq!(rows[follow_target(&rows).unwrap()].key, RowKey::Unit { goal: Some(0), module: Some(0), unit: 1 });
    }

    #[test]
    fn follow_falls_back_to_failures_then_review() {
        let run = run_of(
            vec![goal(vec![0])],
            vec![module(vec![0, 1])],
            vec![unit(0, UnitState::Built), unit(0, UnitState::Failed)],
        );
        let rows = all_rows(&run);
        assert_eq!(rows[follow_target(&rows).unwrap()].key, RowKey::Unit { goal: Some(0), module: Some(0), unit: 1 });
    }

    #[test]
    fn follow_uses_the_module_when_its_units_are_closed() {
        let run = sample();
        let mut expansion = Expansion::default();
        expansion.set(RowKey::Module { goal: Some(0), module: 0 }, false);
        let rows = build_rows(&run, &expansion, Filter::All, &Selection::None);
        assert_eq!(rows[follow_target(&rows).unwrap()].key, RowKey::Module { goal: Some(0), module: 0 });
    }

    #[test]
    fn nothing_active_means_nothing_to_follow() {
        let run = run_of(vec![], vec![module(vec![0])], vec![unit(0, UnitState::Verified)]);
        assert_eq!(follow_target(&all_rows(&run)), None);
    }

    #[test]
    fn visibility_requires_the_whole_row() {
        assert!(is_visible(100.0, 40.0, 100.0, 40.0));
        assert!(!is_visible(90.0, 40.0, 100.0, 200.0));
        assert!(!is_visible(280.0, 40.0, 100.0, 200.0));
    }

    #[test]
    fn centering_stays_inside_the_content() {
        assert_eq!(centered_scroll(0.0, 40.0, 200.0, 1000.0), 0.0);
        assert_eq!(centered_scroll(500.0, 40.0, 200.0, 1000.0), 420.0);
        assert_eq!(centered_scroll(980.0, 20.0, 200.0, 1000.0), 800.0);
        assert_eq!(centered_scroll(10.0, 20.0, 200.0, 100.0), 0.0);
    }

    #[test]
    fn nearest_scroll_moves_only_as_far_as_needed() {
        assert_eq!(nearest_scroll(50.0, 40.0, 100.0, 200.0), 50.0);
        assert_eq!(nearest_scroll(280.0, 40.0, 100.0, 200.0), 120.0);
        assert_eq!(nearest_scroll(150.0, 40.0, 100.0, 200.0), 100.0);
    }

    fn row(key: RowKey, lines: usize) -> Row {
        let mut row = Row::new(key, "x".into(), Progress::Pending, Tally::default());
        row.lines = lines;
        row
    }

    #[test]
    fn row_heights_follow_their_line_count() {
        assert!(row(RowKey::Goal(0), 2).height() > row(RowKey::Goal(0), 1).height());
        assert_eq!(row(RowKey::Goal(0), 5).height(), row(RowKey::Goal(0), MAX_TITLE_LINES).height());
    }

    #[test]
    fn anchored_scroll_keeps_the_top_row_in_place() {
        let unit_key = |unit| RowKey::Unit { goal: None, module: None, unit };
        let old = vec![row(RowKey::Goal(0), 1), row(unit_key(1), 1), row(unit_key(2), 1)];
        let new = vec![row(RowKey::Goal(0), 1), row(unit_key(9), 1), row(unit_key(1), 1), row(unit_key(2), 1)];
        let top = old[0].height() + 5.0;
        assert_eq!(anchored_scroll(&old, &new, top), row_top(&new, 2) + 5.0);
    }

    #[test]
    fn anchored_scroll_falls_forward_when_the_top_row_is_gone() {
        let unit_key = |unit| RowKey::Unit { goal: None, module: None, unit };
        let old = vec![row(unit_key(1), 1), row(unit_key(2), 1), row(unit_key(3), 1)];
        let new = vec![row(unit_key(2), 1), row(unit_key(3), 1)];
        assert_eq!(anchored_scroll(&old, &new, 3.0), 0.0);
    }

    #[test]
    fn plan_note_says_who_is_working() {
        let mut run = run_of(vec![], vec![], vec![]);
        run.stages = vec![stage("Astra", Phase::Running), stage("Critic", Phase::Waiting)];
        let note = plan_note(&run);
        assert_eq!(note.text, "Astra is planning…");
        assert!(note.busy);
        run.stages = vec![stage("Astra", Phase::Done), stage("Critic", Phase::Running)];
        assert_eq!(plan_note(&run).text, "The critic is reviewing the plan…");
        run.stages = vec![stage("Critic", Phase::Done), stage("Architect", Phase::Running)];
        assert_eq!(plan_note(&run).text, "The architect is splitting the plan into modules…");
    }

    #[test]
    fn plan_note_is_quiet_when_nothing_is_running() {
        let mut run = run_of(vec![], vec![], vec![]);
        run.stages = vec![stage("Astra", Phase::Waiting)];
        let note = plan_note(&run);
        assert_eq!(note.text, "Getting the work ready…");
        assert!(!note.busy);
    }

    #[test]
    fn plan_note_reports_a_failed_stage_first() {
        let mut run = run_of(vec![], vec![], vec![]);
        run.status = RunStatus::Blocked;
        run.stages = vec![stage("Astra", Phase::Failed)];
        let note = plan_note(&run);
        assert!(note.failed);
        assert_eq!(note.text, "Planning stopped before a plan was made.");
    }

    #[test]
    fn plan_note_follows_a_run_that_is_not_active() {
        let mut run = run_of(vec![], vec![], vec![]);
        run.stages = vec![stage("Astra", Phase::Running)];
        run.status = RunStatus::Blocked;
        assert_eq!(plan_note(&run).text, "This wish needs you before it can plan.");
        assert!(!plan_note(&run).busy);
        run.status = RunStatus::Done;
        assert_eq!(plan_note(&run).text, "This wish ended without a plan.");
        run.status = RunStatus::Waiting;
        assert_eq!(plan_note(&run).text, "Waiting on a background batch.");
    }

    #[test]
    fn unknown_figures_show_a_dash() {
        assert_eq!(fraction(Tally::default()), "—");
        assert_eq!(fraction(tally_of(&[UnitState::Verified, UnitState::Failed])), "1/2");
    }

    #[test]
    fn verified_counts_nothing_else_as_done() {
        let tally = tally_of(&[UnitState::Built, UnitState::Built, UnitState::Verified]);
        assert_eq!(fraction(tally), "1/3");
    }

    #[test]
    fn building_rows_stays_quick_at_large_size() {
        let units: Vec<Unit> = (0..800).map(|i| unit(i / 10, UnitState::Verified)).collect();
        let modules: Vec<Module> = (0..80).map(|m| module((m * 10..m * 10 + 10).collect())).collect();
        let goals: Vec<GoalItem> = (0..20).map(|g| goal((g * 4..g * 4 + 4).collect())).collect();
        let run = run_of(goals, modules, units);
        let mut expansion = Expansion::default();
        for m in 0..80 {
            expansion.modules.insert(m, true);
        }
        for g in 0..20 {
            expansion.goals.insert(g, true);
        }
        let started = std::time::Instant::now();
        for _ in 0..100 {
            let rows = build_rows(&run, &expansion, Filter::All, &Selection::Unit(400));
            assert!(rows.len() > 800);
        }
        assert!(started.elapsed() < std::time::Duration::from_millis(500), "{:?}", started.elapsed());
    }
