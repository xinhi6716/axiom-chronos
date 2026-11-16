#![cfg(test)]

    use std::prelude::v1::test;
    use super::super::demo::sample_run;
    use super::*;

    fn run(wish: &str, project: &str, status: RunStatus, started: &str) -> Run {
        let mut run = sample_run();
        run.wish = wish.to_owned().into();
        run.project = project.to_owned().into();
        run.status = status;
        run.started = started.to_owned().into();
        run
    }

    fn sample_runs() -> Vec<Run> {
        vec![
            run("Older run", "alpha", RunStatus::Active, "Nov 3, 05:15"),
            run("把批次改掉", "demo-batch", RunStatus::Waiting, "Nov 4, 12:50"),
            run("Migrate billing", "billing", RunStatus::Blocked, "Nov 2, 19:33"),
            run("Done one", "demo-project", RunStatus::Done, "Nov 3, 00:42"),
        ]
    }

    #[test]
    fn grouping_covers_every_run_in_all_six_states_and_preserves_input_order() {
        let statuses = [RunStatus::Done, RunStatus::Waiting, RunStatus::Blocked,
            RunStatus::Active, RunStatus::LimitWait, RunStatus::Interrupted, RunStatus::Active];
        let runs: Vec<_> = statuses.into_iter().map(|status| run("wish", "project", status, "Nov 1, 00:00")).collect();
        let groups = group_runs(&runs, &[6, 5, 4, 3, 2, 1, 0]);
        assert_eq!(groups.iter().map(|g| g.status).collect::<Vec<_>>(), GROUP_ORDER);
        assert_eq!(groups.iter().map(|g| g.runs.clone()).collect::<Vec<_>>(),
            vec![vec![2], vec![6, 3], vec![1], vec![4], vec![5], vec![0]]);
        let mut all: Vec<_> = groups.iter().flat_map(|g| g.runs.iter().copied()).collect();
        all.sort_unstable();
        assert_eq!(all, (0..runs.len()).collect::<Vec<_>>());
    }

    #[test]
    fn grouping_follows_filter_and_search_and_omits_empty_groups() {
        let runs = sample_runs();
        let visible = visible_runs(&runs, Filter::Running, &search_terms("batch"), 11);
        assert_eq!(group_runs(&runs, &visible), vec![RunGroup { status: RunStatus::Waiting, runs: vec![1] }]);
        assert!(group_runs(&runs, &[]).is_empty());
    }

    #[test]
    fn movement_skips_dividers_and_clamps_to_cards() {
        let groups = group_runs(&sample_runs(), &[1, 0, 3, 2]);
        let rows = ledger_rows(&groups);
        assert_eq!(rows[0], LedgerRow::Divider { status: RunStatus::Blocked, count: 1 });
        assert_eq!(step_cards(&rows, Some(2), 1), Some(0));
        assert_eq!(step_cards(&rows, Some(0), -1), Some(2));
        assert_eq!(step_cards(&rows, Some(1), isize::MIN), Some(2));
        assert_eq!(step_cards(&rows, Some(1), isize::MAX), Some(3));
        assert_eq!(step_cards(&[], None, 1), None);
    }

    #[test]
    fn selection_follows_session_across_regroup() {
        let mut runs = sample_runs();
        for (i, run) in runs.iter_mut().enumerate() { run.session = format!("session-{i}").into(); }
        let before = group_runs(&runs, &[1, 0, 3, 2]);
        let session = runs[0].session.clone();
        assert_eq!(index_path(&before, selected_index(&before, &runs, Some(&session)).unwrap()), Some(IndexPath::new(0).section(1)));
        runs[0].status = RunStatus::Done;
        let after = group_runs(&runs, &[1, 0, 3, 2]);
        let selected = selected_index(&after, &runs, Some(&session));
        assert_eq!(selected, Some(0));
        assert_eq!(index_path(&after, selected.unwrap()), Some(IndexPath::new(0).section(2)));
    }

    #[test]
    fn newest_first() {
        let runs = sample_runs();
        assert_eq!(visible_runs(&runs, Filter::All, &[], 11), vec![1, 0, 3, 2]);
    }

    #[test]
    fn ties_and_unreadable_times_keep_their_order_after_readable_ones() {
        let mut runs = sample_runs();
        runs[0].started = "".into();
        runs[1].started = "yesterday".into();
        runs[2].started = "Nov 3, 00:42".into();
        assert_eq!(visible_runs(&runs, Filter::All, &[], 11), vec![2, 3, 0, 1]);
    }

    #[test]
    fn december_sorts_below_january_early_in_the_year() {
        let runs = vec![
            run("last year", "a", RunStatus::Done, "Dec 30, 09:00"),
            run("this year", "a", RunStatus::Done, "Jan 2, 09:00"),
        ];
        assert_eq!(visible_runs(&runs, Filter::All, &[], 1), vec![1, 0]);
        assert_eq!(visible_runs(&runs, Filter::All, &[], 12), vec![0, 1]);
    }

    #[test]
    fn filters_group_statuses() {
        let runs = sample_runs();
        assert_eq!(visible_runs(&runs, Filter::Running, &[], 11), vec![1, 0]);
        assert_eq!(visible_runs(&runs, Filter::NeedsYou, &[], 11), vec![2]);
        assert_eq!(visible_runs(&runs, Filter::Done, &[], 11), vec![3]);
    }

    #[test]
    fn counts_follow_the_search() {
        let runs = sample_runs();
        assert_eq!(filter_counts(&runs, &[]), [4, 2, 1, 1]);
        assert_eq!(filter_counts(&runs, &search_terms("BILLING")), [1, 0, 1, 0]);
        assert_eq!(filter_counts(&runs, &search_terms("zzz")), [0, 0, 0, 0]);
    }

    #[test]
    fn search_covers_wish_and_project_case_insensitively() {
        let runs = sample_runs();
        assert_eq!(visible_runs(&runs, Filter::All, &search_terms("MIGRATE"), 11), vec![2]);
        assert_eq!(visible_runs(&runs, Filter::All, &search_terms("batch"), 11), vec![1]);
        assert_eq!(visible_runs(&runs, Filter::All, &search_terms("批次"), 11), vec![1]);
    }

    #[test]
    fn every_term_must_match_somewhere() {
        let runs = sample_runs();
        assert_eq!(visible_runs(&runs, Filter::All, &search_terms("billing migrate"), 11), vec![2]);
        assert!(visible_runs(&runs, Filter::All, &search_terms("billing done"), 11).is_empty());
    }

    #[test]
    fn blank_search_matches_everything() {
        let runs = sample_runs();
        assert_eq!(visible_runs(&runs, Filter::All, &search_terms("   "), 11).len(), 4);
    }

    #[test]
    fn start_times_read_naturally_in_chinese() {
        let started = SharedString::from("Nov 3, 05:15");
        assert_eq!(started_label(&started, Lang::ZhTw).as_ref(), "11月3日 05:15");
        assert_eq!(started_label(&started, Lang::En).as_ref(), "Nov 3, 05:15");
        let odd = SharedString::from("sometime");
        assert_eq!(started_label(&odd, Lang::ZhTw).as_ref(), "sometime");
    }

    #[test]
    fn unknown_figures_show_a_dash() {
        assert_eq!(progress_label(0, 0), "—");
        assert_eq!(progress_label(7, 9), "7 / 9");
        assert_eq!(cost_label(None), "—");
        assert_eq!(cost_label(Some(116.12)), "$116.12");
    }

    #[test]
    fn resume_is_offered_only_when_a_run_is_stopped_or_waiting() {
        assert!(can_resume(RunStatus::Blocked));
        assert!(can_resume(RunStatus::Waiting));
        assert!(!can_resume(RunStatus::Active));
        assert!(!can_resume(RunStatus::Done));
    }

    #[test]
    fn multi_line_wishes_flatten() {
        let wish = SharedString::from("first line\n  second\tpart");
        assert_eq!(one_line(&wish).as_ref(), "first line second part");
    }

    #[test]
    fn only_missing_claude_or_codex_blocks_new_wishes() {
        let check = |name: &'static str, status| Check {
            name: name.into(),
            status,
            detail: "".into(),
        };
        assert!(wish_blocker(&[check("codegraph", CheckStatus::Fail)]).is_none());
        assert!(wish_blocker(&[check("claude", CheckStatus::Warn)]).is_none());
        assert_eq!(
            wish_blocker(&[check("codex", CheckStatus::Fail)]).unwrap().name.as_ref(),
            "codex"
        );
    }

    #[test]
    fn table_keys_are_unique() {
        let mut keys: Vec<&str> = T.iter().map(|(en, _)| *en).collect();
        keys.sort_unstable();
        let total = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), total);
    }
