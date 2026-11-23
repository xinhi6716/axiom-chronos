use super::super::model::*;
    use super::{
        chart_scale, fmt_cost, fmt_count, fmt_dollars, fmt_ratio, fmt_tokens, fmt_usd, note_text, role_key, role_name, run_cost,
        run_rows, summarize, warning_texts, ContextRow, Dollars, Warning, CONTEXT_WARNING_TOKENS, TEXT, UNKNOWN,
    };
    use crate::desktop::i18n::{Lang, COMMON};

    fn run(project: &'static str) -> Run {
        Run {
            session: "s".into(),
            project: project.into(),
            cwd: None,
            wish: "w".into(),
            status: RunStatus::Done,
            hosted: false,
            started: "".into(),
            started_at: None,
            stages: vec![],
            goals: vec![],
            modules: vec![],
            units: vec![],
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

    fn model(name: &'static str, usd: Option<f64>, tokens: [u64; 3]) -> ModelCost {
        ModelCost { model: name.into(), usd, input: Some(tokens[0]), cached: Some(tokens[1]), cache_write: Some(0), output: Some(tokens[2]), total: Some(tokens.iter().sum()) }
    }

    #[test]
    fn runs_without_models_mark_summary_token_counts_as_lower_bounds() {
        let measured = |value| {
            let mut measured = run("measured");
            measured.usage.models.push(ModelCost {
                model: "claude-sonnet-4-6".into(),
                input: Some(value), cached: Some(value), output: Some(value),
                usd: Some(0.), cache_write: None, total: None,
            });
            measured
        };
        for (runs, expected) in [
            (vec![measured(0)], "0"),
            (vec![run("unknown")], UNKNOWN),
            (vec![measured(0), run("unknown")], "0+"),
            (vec![run("unknown"), measured(42)], "42+"),
        ] {
            let summary = summarize(&runs);
            assert_eq!([summary.input.label(), summary.cached.label(), summary.output.label()],
                [expected; 3], "missing runs must make the reported token sum a lower bound");
        }
    }

    #[test]
    fn overflowing_usage_counts_show_unknown_without_losing_other_counts() {
        let mut huge = model("unknown", None, [0, 2, 3]);
        huge.input = Some(u64::MAX);
        huge.total = Some(u64::MAX);
        let ordinary = model("unknown", None, [7, 2, 3]);
        let runs = [
            with_usage("one", Usage { models: vec![huge.clone()], ..Default::default() }),
            with_usage("two", Usage { models: vec![ordinary.clone()], ..Default::default() }),
            with_usage("three", Usage { models: vec![ordinary.clone()], ..Default::default() }),
        ];
        let result = std::panic::catch_unwind(|| {
            let summary = summarize(&runs);
            let row = &summary.models[0];
            (
                summary.input.label(),
                summary.cached.label(),
                row.total.label(),
                row.output.label(),
            )
        });
        assert_eq!(
            result.ok(),
            Some((UNKNOWN.into(), "6".into(), UNKNOWN.into(), "9".into())),
            "overflowing summary and model cells must stay unknown while other cells stay exact",
        );
        let run = with_usage("one", Usage { models: vec![huge, ordinary], ..Default::default() });
        let result = std::panic::catch_unwind(|| {
            let row = &run_rows(std::slice::from_ref(&run))[0];
            row.tokens.label()
        });
        assert_eq!(result.ok().as_deref(), Some(UNKNOWN), "run-row token overflow must display as unknown");
    }

    #[test]
    fn overflowing_wish_counts_stay_unknown_in_the_model_snapshot() {
        let session = |id: &'static str, input| {
            let mut row = model("unknown", Some(0.), [0, 2, 3]);
            row.input = Some(input);
            crate::desktop::model::facade::usage::UsageSession {
                wish: "wish".into(),
                session: id.into(),
                label: "Wish".into(),
                usage: Usage { total_usd: Some(0.), models: vec![row], ..Default::default() },
                complete: true,
                started_at: None,
            }
        };
        let result = std::panic::catch_unwind(|| {
            let total = super::wish_scope::aggregate(&[session("one", u64::MAX), session("two", 1), session("three", 1)], Some("wish"));
            (total.models[0].input, total.models[0].cached)
        });
        assert_eq!(result.ok(), Some((None, Some(6))), "wish-model overflow must stay unknown across later additions");
    }

    #[test]
    fn overflowing_role_counts_do_not_erase_reported_columns() {
        let run = with_usage("one", Usage {
            roles: vec![
                RoleCost { role: "reviewer".into(), usd: None, input: u64::MAX, cached: 1, output: 0 },
                RoleCost { role: "reviewer".into(), usd: None, input: 1, cached: 2, output: 0 },
            ],
            ..Default::default()
        });
        let result = std::panic::catch_unwind(|| {
            let summary = summarize(std::slice::from_ref(&run));
            let row = &summary.roles[0];
            (
                row.input.label(),
                row.cached.label(),
                row.tokens_only(),
            )
        });
        assert_eq!(
            result.ok(),
            Some((UNKNOWN.into(), "3".into(), true)),
            "only the overflowing role column is unknown; reported tokens still make it a tokens-only row",
        );
    }

    #[test]
    fn split_columns_sum_and_preserve_missing_zero_and_unpriced_bounds() {
        let mut a = model("gpt-unknown", None, [10, 20, 30]);
        a.cache_write = Some(4);
        a.total = Some(64);
        let mut b = model("gpt-unknown", None, [1, 0, 2]);
        b.cache_write = None;
        b.total = None;
        let summary = summarize(&[
            with_usage("a", Usage { total_usd: Some(2.0), models: vec![a], ..Default::default() }),
            with_usage("b", Usage { total_usd: Some(3.0), models: vec![b], ..Default::default() }),
        ]);
        let row = &summary.models[0];
        assert_eq!([row.input, row.cached, row.cache_write, row.output, row.total].map(|count| count.value), [11, 20, 4, 32, 64].map(Some));
        assert!(row.cache_write.missing && row.total.missing);
        assert_eq!(fmt_count(0, true, false), "0");
        assert_eq!(fmt_count(0, false, true), UNKNOWN);
        assert_eq!(fmt_count(0, true, true), "0+");
        assert_eq!(fmt_dollars(summary.cost), "$5.00+");
        assert!(run_rows(&[with_usage("a", Usage { total_usd: Some(2.0), models: vec![model("unknown", None, [0; 3])], ..Default::default() })])[0].cost_incomplete);
    }

    #[test]
    fn an_agent_with_no_reported_peak_is_not_charted() {
        let usage = Usage { contexts: vec![agent("silent", 0), agent("loud", 42)], ..Default::default() };
        let summary = summarize(&[with_usage("a", usage)]);
        let names: Vec<&str> = summary.contexts.iter().map(|c| c.agent.as_ref()).collect();
        assert_eq!(names, ["loud"]);
    }

    fn agent(name: &'static str, peak_tokens: u64) -> AgentContext {
        AgentContext { agent: name.into(), peak_tokens }
    }

    fn with_usage(project: &'static str, usage: Usage) -> Run {
        Run { usage, ..run(project) }
    }

    #[test]
    fn an_unknown_figure_stays_unknown_and_never_becomes_zero() {
        let summary = summarize(&[run("a")]);
        assert_eq!(summary.cost.known, None);
        assert_eq!(fmt_dollars(summary.cost), UNKNOWN);
        assert_eq!(summary.input.label(), UNKNOWN);
        assert_eq!(fmt_tokens(summary.peak()), UNKNOWN);
    }

    #[test]
    fn a_reported_zero_is_a_figure() {
        let mut dollars = Dollars::default();
        dollars.add(Some(0.0));
        assert_eq!(fmt_dollars(dollars), "$0.00");
    }

    #[test]
    fn a_sum_with_missing_parts_is_marked_as_a_lower_bound() {
        let runs = [
            with_usage("a", Usage { total_usd: Some(2.5), ..Default::default() }),
            run("b"),
        ];
        let summary = summarize(&runs);
        assert_eq!(summary.cost, Dollars { known: Some(2.5), missing: 1, ..Default::default() });
        assert_eq!(fmt_dollars(summary.cost), "$2.50+");
    }

    #[test]
    fn a_run_without_a_total_falls_back_to_its_model_dollars() {
        let usage = Usage {
            models: vec![model("a", Some(1.25), [0; 3]), model("b", None, [1, 2, 3]), model("c", Some(0.75), [0; 3])],
            ..Default::default()
        };
        assert_eq!(run_cost(&usage), Some(2.0));
        assert_eq!(run_cost(&Usage { models: vec![model("b", None, [1, 2, 3])], ..Default::default() }), None);
    }

    #[test]
    fn a_reported_total_wins_over_the_model_sum() {
        let usage = Usage { total_usd: Some(9.0), models: vec![model("a", Some(1.0), [0; 3])], ..Default::default() };
        assert_eq!(run_cost(&usage), Some(9.0));
    }

    #[test]
    fn codex_rows_keep_their_tokens_with_no_dollars_and_sort_after_priced_rows() {
        let usage = Usage {
            total_usd: Some(3.0),
            models: vec![
                model("gpt-terra", None, [100, 50, 20]),
                model("claude-haiku", Some(1.0), [1, 2, 3]),
                model("claude-sonnet", Some(2.0), [4, 5, 6]),
            ],
            ..Default::default()
        };
        let summary = summarize(&[with_usage("a", usage)]);
        let names: Vec<&str> = summary.models.iter().map(|m| m.name.as_ref()).collect();
        assert_eq!(names, ["claude-sonnet", "claude-haiku", "gpt-terra"]);
        let codex = &summary.models[2];
        assert_eq!(codex.usd.known, None);
        assert!(codex.tokens_only());
        assert_eq!(fmt_dollars(codex.usd), UNKNOWN);
        assert_eq!([codex.input, codex.cached, codex.output].map(|count| count.value), [100, 50, 20].map(Some));
        assert_eq!([summary.input, summary.cached, summary.output].map(|count| count.value), [105, 57, 29].map(Some));
    }

    #[test]
    fn the_same_model_adds_up_across_runs_and_notes_runs_without_dollars() {
        let runs = [
            with_usage("a", Usage { models: vec![model("m", Some(1.5), [10, 20, 30])], ..Default::default() }),
            with_usage("b", Usage { models: vec![model("m", None, [1, 2, 3])], ..Default::default() }),
            with_usage("c", Usage { models: vec![model("m", Some(0.5), [100, 200, 300])], ..Default::default() }),
        ];
        let summary = summarize(&runs);
        assert_eq!(summary.models.len(), 1);
        let row = &summary.models[0];
        assert_eq!(row.usd, Dollars { known: Some(2.0), missing: 1, ..Default::default() });
        assert_eq!([row.input, row.cached, row.output].map(|count| count.value), [111, 222, 333].map(Some));
    }

    #[test]
    fn roles_add_up_like_models_and_are_empty_when_none_are_recorded() {
        let role = |usd| RoleCost { role: "reviewer".into(), usd, input: 1, cached: 2, output: 3 };
        let runs = [
            with_usage("a", Usage { roles: vec![role(Some(1.0))], ..Default::default() }),
            with_usage("b", Usage { roles: vec![role(Some(2.0))], ..Default::default() }),
        ];
        let summary = summarize(&runs);
        assert_eq!(summary.roles.len(), 1);
        assert_eq!(summary.roles[0].usd.known, Some(3.0));
        assert_eq!(summary.roles[0].cached.value, Some(4));
        assert!(summarize(&[run("c")]).roles.is_empty());
    }

    #[test]
    fn peaks_keep_the_worst_run_for_each_agent_largest_first() {
        let runs = [
            with_usage("small", Usage { contexts: vec![agent("dispatcher", 600_000), agent("main", 90_000)], ..Default::default() }),
            with_usage("big", Usage { contexts: vec![agent("dispatcher", 965_312), agent("reviewer", 44_120)], ..Default::default() }),
        ];
        let summary = summarize(&runs);
        let peaks: Vec<(&str, u64)> = summary.contexts.iter().map(|c| (c.agent.as_ref(), c.peak)).collect();
        assert_eq!(peaks, [("dispatcher", 965_312), ("main", 90_000), ("reviewer", 44_120)]);
        let worst = &summary.contexts[0];
        assert_eq!(worst.project.as_ref(), "big");
        assert_eq!((worst.runs_seen, worst.runs_over), (2, 2));
    }

    #[test]
    fn two_agents_with_one_name_in_a_run_count_as_one_run() {
        let usage = Usage { contexts: vec![agent("dispatcher", 600_000), agent("dispatcher", 100_000)], ..Default::default() };
        let summary = summarize(&[with_usage("a", usage)]);
        assert_eq!(summary.contexts.len(), 1);
        assert_eq!(summary.contexts[0].peak, 600_000);
        assert_eq!((summary.contexts[0].runs_seen, summary.contexts[0].runs_over), (1, 1));
    }

    #[test]
    fn only_agents_past_the_line_warn() {
        let usage = Usage {
            contexts: vec![
                agent("under", CONTEXT_WARNING_TOKENS - 1),
                agent("on", CONTEXT_WARNING_TOKENS),
                agent("over", CONTEXT_WARNING_TOKENS + 1),
            ],
            ..Default::default()
        };
        let summary = summarize(&[with_usage("a", usage)]);
        assert_eq!(
            summary.warnings,
            [Warning::ContextTooLarge { agent: "over".into(), peak: CONTEXT_WARNING_TOKENS + 1, runs_seen: 1, runs_over: 1 }]
        );
    }

    fn noted(project: &'static str, notes: Vec<Note>) -> Run {
        Run { notes, ..run(project) }
    }

    fn high(agent: &str) -> Note {
        Note::ContextHigh { agent: agent.into(), model: "m".into(), peak: 965_312 }
    }

    fn reads(path: &str, reads: u64) -> Note {
        Note::FileReads { agent: "chronos:reviewer".into(), path: path.into(), reads, largest: 100 }
    }

    #[test]
    fn the_ledgers_context_line_is_not_shown_beside_the_context_card() {
        let usage = Usage { contexts: vec![agent("dispatcher", 965_312)], ..Default::default() };
        let mut one = with_usage("a", usage);
        one.notes = vec![high("dispatcher"), reads("x/schema.json", 5)];
        one.warnings = one.notes.iter().map(|n| n.text(Lang::En).into()).chain(["Log was cut short".into()]).collect();
        let summary = summarize(&[one]);
        let kinds: Vec<&str> = summary
            .warnings
            .iter()
            .map(|w| match w {
                Warning::ContextTooLarge { .. } => "card",
                Warning::Ledger { note: Note::FileReads { .. }, .. } => "reads",
                Warning::Ledger { .. } => "other note",
                Warning::Reported { .. } => "reported",
            })
            .collect();
        assert_eq!(kinds, ["card", "reads", "reported"], "{:?}", summary.warnings);
    }

    #[test]
    fn ledger_notes_across_runs_come_largest_first_and_never_repeat_as_plain_text() {
        let big = Note::FileReads { agent: "a".into(), path: "big.log".into(), reads: 1, largest: 9_000_000 };
        let mut first = noted("p1", vec![reads("schema.json", 5)]);
        first.warnings = vec![first.notes[0].text(Lang::ZhTw).into()];
        let second = noted("p2", vec![big.clone()]);
        let summary = summarize(&[first, second]);
        assert_eq!(
            summary.warnings,
            [
                Warning::Ledger { project: "p2".into(), note: big },
                Warning::Ledger { project: "p1".into(), note: reads("schema.json", 5) },
            ]
        );
    }

    #[test]
    fn the_965k_dispatcher_is_flagged_first_and_warnings_the_run_carries_follow() {
        let usage = Usage { contexts: vec![agent("reviewer", 510_000), agent("dispatcher", 965_312)], ..Default::default() };
        let mut flagged = with_usage("a", usage);
        flagged.warnings = vec!["Log was cut short".into()];
        let summary = summarize(&[flagged]);
        assert!(matches!(&summary.warnings[0], Warning::ContextTooLarge { agent, peak: 965_312, .. } if agent.as_ref() == "dispatcher"));
        assert!(matches!(&summary.warnings[1], Warning::ContextTooLarge { agent, .. } if agent.as_ref() == "reviewer"));
        assert_eq!(summary.warnings[2], Warning::Reported { project: "a".into(), text: "Log was cut short".into() });
        assert_eq!(fmt_ratio(965_312), "1.9");
    }

    #[test]
    fn run_rows_are_newest_first_and_keep_their_place_in_the_list() {
        let at = |project, time| Run { started_at: time, ..run(project) };
        let rows = run_rows(&[at("old", Some(100)), at("none-1", None), at("new", Some(300)), at("none-2", None), at("mid", Some(200))]);
        let order: Vec<(&str, usize)> = rows.iter().map(|r| (r.project.as_ref(), r.index)).collect();
        assert_eq!(order, [("new", 2), ("mid", 4), ("old", 0), ("none-1", 1), ("none-2", 3)]);
    }

    #[test]
    fn a_run_row_shows_unknown_for_what_was_not_reported() {
        let row = &run_rows(&[run("a")])[0];
        assert_eq!(fmt_cost(row.cost), UNKNOWN);
        assert_eq!(row.tokens.label(), UNKNOWN);
        assert_eq!(fmt_tokens(row.peak), UNKNOWN);
    }

    #[test]
    fn a_run_row_sums_every_model_and_takes_the_largest_context() {
        let usage = Usage {
            total_usd: Some(4.0),
            models: vec![model("a", Some(4.0), [1, 2, 3]), model("b", None, [10, 20, 30])],
            contexts: vec![agent("x", 5), agent("y", 50)],
            ..Default::default()
        };
        let row = &run_rows(&[with_usage("a", usage)])[0];
        assert_eq!((row.cost, row.tokens.value, row.peak), (Some(4.0), Some(66), 50));
    }

    #[test]
    fn the_warning_line_is_always_inside_the_chart() {
        assert_eq!(chart_scale(&[]), 625_000);
        let row = |peak| ContextRow { agent: "a".into(), ids: vec![], peak, project: "p".into(), runs_seen: 1, runs_over: 0 };
        assert_eq!(chart_scale(&[row(10)]), 625_000);
        assert_eq!(chart_scale(&[row(965_312), row(10)]), 965_312);
    }

    #[test]
    fn dollars_format_with_cents_and_thousands() {
        assert_eq!(fmt_usd(0.0), "$0.00");
        assert_eq!(fmt_usd(0.004), "<$0.01");
        assert_eq!(fmt_usd(0.005), "$0.01");
        assert_eq!(fmt_usd(116.12), "$116.12");
        assert_eq!(fmt_usd(1_234.5), "$1,234.50");
        assert_eq!(fmt_usd(1_234_567.891), "$1,234,567.89");
    }

    #[test]
    fn invalid_or_unrepresentable_costs_do_not_display_as_money() {
        for value in [-1.0, f64::NAN, f64::INFINITY, f64::MAX] {
            assert_eq!(fmt_usd(value), UNKNOWN, "invalid or unrepresentable cost {value}");
        }
    }

    #[test]
    fn overflowing_dollars_stay_unknown_in_subsequent_sums() {
        let mut dollars = Dollars::default();
        for value in [f64::MAX, f64::MAX, 1.0] {
            dollars.add(Some(value));
        }
        assert_eq!(dollars.known, None, "an overflowing sum must stay unknown after another amount");
    }

    #[test]
    fn overflowing_wish_cost_is_unknown_in_the_snapshot() {
        let sessions = ["one", "two"].map(|id| crate::desktop::model::facade::usage::UsageSession {
            session: id.into(),
            wish: "wish".into(),
            label: "Wish".into(),
            started_at: None,
            usage: Usage {
                total_usd: Some(f64::MAX),
                models: vec![model("example-model", Some(f64::MAX), [1, 0, 1])],
                ..Default::default()
            },
            complete: true,
        });
        let aggregate = super::wish_scope::aggregate(&sessions, Some("wish"));
        assert_eq!((aggregate.total_usd, aggregate.models[0].usd, aggregate.incomplete),
            (None, None, true), "overflow must mark the wish and model costs unknown");
    }

    #[test]
    fn tokens_format_in_three_significant_digits() {
        assert_eq!(fmt_tokens(999), "999");
        assert_eq!(fmt_tokens(1_234), "1.2k");
        assert_eq!(fmt_tokens(44_120), "44.1k");
        assert_eq!(fmt_tokens(99_960), "100k");
        assert_eq!(fmt_tokens(965_312), "965k");
        assert_eq!(fmt_tokens(999_499), "999k");
        assert_eq!(fmt_tokens(999_500), "1.0M");
        assert_eq!(fmt_tokens(11_643_991), "11.6M");
        assert_eq!(fmt_tokens(226_026_522), "226M");
        assert_eq!(fmt_tokens(1_500_000_000), "1.5B");
    }

    #[test]
    fn each_role_id_reads_as_one_localized_name() {
        let zh = |id| role_name(Lang::ZhTw, id).to_string();
        for (ids, name) in [
            (&["main", "core", "chronos:main"][..], "主控"),
            (&["chronos:dispatcher", "dispatcher", "Dispatcher"][..], "調度員"),
            (&["chronos:reviewer", "reviewer"][..], "審查員"),
            (&["chronos:architect", "architect"][..], "架構師"),
            (&["chronos:memory-keeper", "memory_keeper"][..], "記憶管理員"),
            (&["chronos:critic", "critic"][..], "第二審"),
            (&["chronos:astra", "astra"][..], "Astra"),
        ] {
            for id in ids {
                assert_eq!(zh(id), name, "{id}");
            }
        }
        assert_eq!(role_name(Lang::En, "chronos:memory-keeper").as_ref(), "Memory keeper");
        assert_eq!(role_name(Lang::En, "main").as_ref(), "Core");
        assert_eq!(zh("codex-worker-7"), "codex-worker-7");
        assert_eq!(role_key("chronos:dispatcher"), role_key("dispatcher"));
        assert_ne!(role_key("dispatcher"), role_key("reviewer"));
    }

    #[test]
    fn a_role_reported_under_two_ids_is_one_row_with_both_ids_kept() {
        let usage = Usage {
            contexts: vec![agent("chronos:dispatcher", 600_000), agent("dispatcher", 700_000), agent("main", 10)],
            roles: vec![
                RoleCost { role: "chronos:reviewer".into(), usd: Some(1.0), input: 1, cached: 0, output: 0 },
                RoleCost { role: "reviewer".into(), usd: Some(2.0), input: 1, cached: 0, output: 0 },
            ],
            ..Default::default()
        };
        let summary = summarize(&[with_usage("a", usage)]);
        assert_eq!(summary.contexts.len(), 2);
        let dispatcher = &summary.contexts[0];
        assert_eq!((dispatcher.peak, dispatcher.runs_seen), (700_000, 1));
        assert_eq!(dispatcher.ids, ["chronos:dispatcher", "dispatcher"]);
        assert_eq!(summary.roles.len(), 1);
        assert_eq!(summary.roles[0].usd.known, Some(3.0));
        assert_eq!(summary.roles[0].ids, ["chronos:reviewer", "reviewer"]);
    }

    #[test]
    fn ledger_notes_use_the_same_role_names_as_the_charts() {
        let note = Note::FileReads { agent: "chronos:architect".into(), path: "a/b.json".into(), reads: 2, largest: 10 };
        let text = note_text(&note, Lang::ZhTw);
        assert!(text.starts_with("架構師"), "{text}");
        let keeper = Note::CacheRewrites { agent: "chronos:memory-keeper".into(), count: 2, tokens: 5, usd: 0.1 };
        assert!(note_text(&keeper, Lang::ZhTw).starts_with("記憶管理員"));
        assert!(note_text(&keeper, Lang::En).starts_with("Memory keeper"));
        let mut run = noted("p", vec![note]);
        run.warnings = vec!["Log was cut short".into(), run.notes[0].text(Lang::ZhTw).into()];
        let texts = warning_texts(&run, Lang::ZhTw);
        assert_eq!(texts.len(), 2);
        assert_eq!(texts[0].as_ref(), "Log was cut short");
        assert!(texts[1].starts_with("架構師"));
    }

    #[test]
    fn every_string_the_screen_draws_is_in_a_table() {
        let source = concat!(include_str!("tables.rs"), "\n", include_str!("../usage.rs"));
        let calls = regex::Regex::new(r#"tr\(\s*cx,\s*TEXT,\s*"([^"]+)""#).unwrap();
        let drawn = calls.captures_iter(source).map(|call| call.get(1).unwrap().as_str());
        let passed = [
            "API cost", "Input", "Cached", "Output", "Status", "Project", "Wish", "Tokens", "Peak context", "Started",
            "Model", "Role", "Cost by model", "Cost by role", "Cached input", "Cache writes", "Total",
        ];
        for text in drawn.chain(passed) {
            assert!(TEXT.iter().chain(COMMON).any(|(key, _)| *key == text), "no translation for {text}");
        }
    }

    #[test]
    fn pricing_gaps_and_priced_codex_roles_are_distinguished() {
        let mut usage = Usage {
            total_usd: Some(1.0),
            models: vec![model("gpt-5", None, [1, 2, 3])],
            roles: vec![RoleCost { role: "codex".into(), usd: Some(0.5), input: 1, cached: 2, output: 3 }],
            ..Default::default()
        };
        let summary = summarize(&[with_usage("a", usage.clone())]);
        assert!(!summary.unpriced && summary.incomplete);
        assert_eq!(fmt_dollars(summary.cost), "$1.00+");
        assert_eq!(fmt_dollars(summary.roles[0].usd), "$0.50");
        assert!(!summary.roles[0].tokens_only());
        assert!(run_rows(&[with_usage("a", usage.clone())])[0].cost_incomplete);
        usage.models.push(model("unknown-model", None, [1, 2, 3]));
        let summary = summarize(&[with_usage("a", usage)]);
        assert!(summary.unpriced && summary.incomplete);
    }

    #[test]
    fn stale_codex_pricing_note_is_absent() {
        assert!(!include_str!("../usage.rs").contains(concat!("Codex reports tokens", " but no dollars")));
    }

    #[test]
    fn every_interface_string_has_a_translation_that_keeps_its_placeholders() {
        for (en, zh) in TEXT {
            assert!(!zh.is_empty(), "{en}");
            for placeholder in ["{n}", "{runs}", "{missing}", "{ratio}", "{limit}", "{tokens}", "{project}", "{over}", "{seen}", "{agent}", "{peak}"] {
                assert_eq!(en.contains(placeholder), zh.contains(placeholder), "{placeholder} in {en}");
            }
        }
    }
