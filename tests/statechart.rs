//! The tool-independent cases of Pstack 0.15.48's statechart suite, ported as Rust golden
//! tests (PB-8, SK-37, SK-52). Each test names its upstream case; engine/pstack-map/
//! formal-verify.toml maps the upstream files, with their sha256, to this port. The corpus
//! goldens in tests/formal/golden/statechart are byte copies (LF) of the upstream files.
#![allow(dead_code)]

#[path = "formal/checker.rs"]
mod checker;
#[path = "formal/known.rs"]
mod known;
#[path = "formal/statechart.rs"]
mod statechart;
#[path = "formal/sync.rs"]
mod sync;

use checker::{check, Model};
use known::{Counter, DieHard};
use statechart::{compile, Graph, Output, Rule, Spec, State, Step, Vars, View};
use std::cell::RefCell;
use std::collections::BTreeMap;
use sha2::{Digest, Sha256};
use std::path::Path;

fn golden(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/formal/golden/statechart").join(name);
    std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n").trim_end().to_string()
}

fn tlc_spec(module: &str, rules: Vec<Rule>) -> Spec {
    Spec { module: module.into(), tool: "TLC".into(), rules, leaves_out: Vec::new(), rerun: None }
}

fn drawn<M: Model>(model: &M, module: &str, view: &View) -> Output {
    let outcome = check(model);
    let (rules, graph) = statechart::graph_of(model, &outcome);
    compile(&tlc_spec(module, rules), &graph, view).unwrap_or_else(|e| Output { chart: None, report: format!("error: {e}") })
}

fn vars(pairs: &[(&str, &str)]) -> Vars {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

type Row<'a> = (&'a [(&'a str, &'a str)], bool, &'a [&'a str]);

fn graph_of(states: &[Row], steps: &[(usize, usize, &str)]) -> Graph {
    Graph {
        states: states
            .iter()
            .map(|(v, start, breaks)| State { vars: vars(v), start: *start, breaks: breaks.iter().map(|b| Rule::invariant(b)).collect() })
            .collect(),
        steps: steps.iter().map(|&(from, to, action)| Step { from, to, action: action.into() }).collect(),
    }
}

fn draw(graph: &Graph, view: &View) -> Output {
    let mut rules: Vec<Rule> = Vec::new();
    for s in &graph.states {
        for b in &s.breaks {
            if !rules.contains(b) {
                rules.push(b.clone());
            }
        }
    }
    compile(&tlc_spec("Test", rules), graph, view).unwrap_or_else(|e| Output { chart: None, report: format!("error: {e}") })
}

fn chart(out: &Output) -> String {
    out.chart.clone().unwrap_or_else(|| format!("no chart; report: {}", out.report))
}

fn has_line(text: &str, line: &str) -> bool {
    text.lines().any(|l| l == line)
}

fn n(v: &Vars) -> String {
    v.iter().find(|(k, _)| k == "n").map(|(_, v)| v.clone()).unwrap_or_default()
}

fn two_states() -> Graph {
    graph_of(&[(&[("n", "0")], true, &[]), (&[("n", "1")], false, &[])], &[(0, 1, "Go")])
}

fn state_view<'a>(f: impl Fn(&Vars) -> String + 'a) -> View<'a> {
    View { state: Some(Box::new(f)), ..View::default() }
}

fn with_step<'a>(mut view: View<'a>, label: &'a str) -> View<'a> {
    view.step = Some(Box::new(move |_, _, _| Some(label.to_string())));
    view
}

#[test]
fn corpus_diehard_chart_and_report_match_upstream() {
    let out = drawn(&DieHard, "DieHard", &View::default());
    assert_eq!(chart(&out), golden("DieHard.chart.mmd"), "corpus/DieHard/chart.mmd");
    assert_eq!(out.report, golden("DieHard.report.md"), "corpus/DieHard/report.md");
}

#[test]
fn corpus_firstrule_chart_and_report_match_upstream() {
    let out = drawn(&Counter::first_rule(), "FirstRule", &View::default());
    assert_eq!(chart(&out), golden("FirstRule.chart.mmd"), "corpus/FirstRule/chart.mmd");
    assert_eq!(out.report, golden("FirstRule.report.md"), "corpus/FirstRule/report.md");
}

#[test]
fn corpus_counter_chart_matches_upstream() {
    let model = Counter { top: 3, action: "Inc", rules: Vec::new(), deadlock: false };
    let out = drawn(&model, "Counter", &View::default());
    assert_eq!(chart(&out), golden("Counter.chart.mmd"), "corpus/Counter/chart.mmd");
    let upstream = golden("Counter.report.md");
    let head: Vec<&str> = upstream.lines().take(3).collect();
    assert_eq!(out.report.lines().take(3).collect::<Vec<_>>(), head, "corpus/Counter/report.md's count line (its PROPERTY lines are TLA+-specific)");
}

#[test]
fn each_corpus_bug_path_is_the_shortest_way_to_its_rule() {
    let mut paths = BTreeMap::new();
    let first_rule = Counter::first_rule();
    let graphs = [statechart::graph_of(&DieHard, &check(&DieHard)).1, statechart::graph_of(&first_rule, &check(&first_rule)).1];
    for graph in graphs {
        for (rule, actions) in statechart::bug_paths(&graph) {
            paths.insert(rule, actions);
        }
    }
    let get = |r: &str| paths.get(r).cloned().unwrap_or_default();
    assert_eq!(get("NotSolved"), ["FillBig", "BigToSmall", "EmptySmall", "BigToSmall", "FillBig", "BigToSmall"], "DieHard's NotSolved path");
    assert_eq!(get("NotOne"), ["Next"], "FirstRule's NotOne path");
    assert_eq!(get("NotOneOrThree"), ["Next"], "FirstRule's NotOneOrThree path");
    assert_eq!(get("AlsoNotOne"), ["Next"], "FirstRule's AlsoNotOne path");
    assert_eq!(get("NoDeadlock"), ["Next", "Next", "Next"], "FirstRule's NoDeadlock path");
}

#[test]
fn a_chart_of_only_the_bug_paths_words_each_one_with_the_view_asked_once() {
    let mut states: Vec<Row> = Vec::new();
    let names: Vec<String> = (0..1234).map(|i| i.to_string()).collect();
    let pairs: Vec<[(&str, &str); 1]> = names.iter().map(|s| [("x", s.as_str())]).collect();
    for (i, p) in pairs.iter().enumerate() {
        let breaks: &[&str] = match i {
            1 => &["NotOne", "NotOneOrThree", "AlsoNotOne"],
            3 => &["NotOneOrThree"],
            _ => &[],
        };
        states.push((p, i == 0, breaks));
    }
    let steps: Vec<(usize, usize, &str)> = (0..1233).map(|i| (i, i + 1, "Next")).collect();
    let graph = graph_of(&states, &steps);
    let asked: RefCell<BTreeMap<String, u32>> = RefCell::new(BTreeMap::new());
    let count = |q: String| *asked.borrow_mut().entry(q).or_insert(0) += 1;
    let x = |v: &Vars| v[0].1.clone();
    let view = View {
        state: Some(Box::new(|v: &Vars| {
            count(format!("state {}", x(v)));
            format!("x is {}", x(v))
        })),
        step: Some(Box::new(|a: &str, f: &Vars, t: &Vars| {
            count(format!("step {} to {}", x(f), x(t)));
            Some(format!("{a} adds one"))
        })),
        ..View::default()
    };
    let rules = vec![Rule::invariant("NotOne"), Rule::invariant("NotOneOrThree"), Rule::invariant("AlsoNotOne")];
    let out = compile(&tlc_spec("FirstRule", rules), &graph, &view).unwrap_or_else(|e| Output { chart: None, report: e });
    assert!(
        has_line(&out.report, "TLC reached 1,234 states, more than the chart budget of 500, so the chart draws only the bug paths: 2 states and 1 arrows."),
        "the report says the chart draws only the bug paths:\n{}",
        out.report
    );
    assert!(out.chart.is_some(), "the bug paths are drawn");
    for rule in ["NotOne", "NotOneOrThree", "AlsoNotOne"] {
        assert!(
            out.report.contains(&format!("## {rule} breaks\nThe shortest path has 1 step:\n0. x is 0\n1. Next adds one: x is 1")),
            "{rule}'s path is worded by the view:\n{}",
            out.report
        );
    }
    let expected: BTreeMap<String, u32> = [("state 0", 1), ("step 0 to 1", 1), ("state 1", 1)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
    assert_eq!(*asked.borrow(), expected, "the view is asked once for each drawn state and step");
}

#[test]
fn over_budget_with_no_bug_writes_no_chart() {
    let names: Vec<String> = (0..600).map(|i| i.to_string()).collect();
    let pairs: Vec<[(&str, &str); 1]> = names.iter().map(|s| [("x", s.as_str())]).collect();
    let states: Vec<Row> = pairs.iter().enumerate().map(|(i, p)| (&p[..], i == 0, &[] as &[&str])).collect();
    let steps: Vec<(usize, usize, &str)> = (0..599).map(|i| (i, i + 1, "Next")).collect();
    let out = compile(&tlc_spec("Big", vec![Rule::invariant("Small")]), &graph_of(&states, &steps), &View::default()).unwrap_or_else(|e| Output { chart: Some(e), report: String::new() });
    assert_eq!(out.chart, None, "no chart.mmd when no rule breaks above the budget");
    assert!(has_line(&out.report, "TLC reached 600 states, more than the chart budget of 500, so the command wrote no chart.mmd."), "{}", out.report);
}

fn parent_view() -> View<'static> {
    View {
        state: Some(Box::new(|v| n(v).rsplit('.').next().unwrap().into())),
        parent: Some(Box::new(|v| n(v).split_once('.').map(|(parent, _)| parent.into()))),
        ..View::default()
    }
}

#[test]
fn review_parent_single_entrance_preserves_child_labels() {
    let graph = graph_of(
        &[
            (&[("n", "Asking")], true, &[]),
            (&[("n", "Layout.Flat")], false, &[]),
            (&[("n", "Layout.Parents")], false, &[]),
            (&[("n", "Done.Drawn")], false, &[]),
        ],
        &[(0, 1, "String"), (0, 2, "Array"), (1, 3, "Draw")],
    );
    let out = chart(&draw(&graph, &parent_view()));
    assert_eq!(
        out,
        "stateDiagram-v2\n  s0: Asking\n  state \"Layout\" as p0 {\n    s1: Flat\n    s2: Parents\n    [*] --> s1: String\n    [*] --> s2: Array\n  }\n  state \"Done\" as p1 {\n    s3: Drawn\n    [*] --> s3\n  }\n  [*] --> s0\n  s0 --> p0\n  s1 --> p1: Draw",
        "a single outside source enters at the parent and child start arrows carry the original labels",
    );
}

#[test]
fn review_parent_multiple_entrances_keep_separate_arrows() {
    let graph = graph_of(
        &[
            (&[("n", "A")], true, &[]),
            (&[("n", "B")], false, &[]),
            (&[("n", "P.p")], false, &[]),
            (&[("n", "P.q")], false, &[]),
        ],
        &[(0, 1, "Go"), (0, 2, "Left"), (1, 3, "Right")],
    );
    let out = chart(&draw(&graph, &parent_view()));
    assert_eq!(
        out,
        "stateDiagram-v2\n  s0: A\n  s1: B\n  state \"P\" as p0 {\n    s2: p\n    s3: q\n  }\n  [*] --> s0\n  s0 --> s1: Go\n  s0 --> s2: Left\n  s1 --> s3: Right",
        "different outside sources keep their separate child arrows",
    );
}

#[test]
fn review_parent_shared_exit_uses_one_arrow() {
    let graph = graph_of(
        &[
            (&[("n", "Open.x")], true, &[]),
            (&[("n", "Open.y")], false, &[]),
            (&[("n", "Closed")], false, &[]),
        ],
        &[(0, 1, "Next"), (0, 2, "Quit"), (1, 2, "Quit")],
    );
    let out = chart(&draw(&graph, &parent_view()));
    assert_eq!(
        out,
        "stateDiagram-v2\n  state \"Open\" as p0 {\n    s0: x\n    s2: y\n    [*] --> s0\n    s0 --> s2: Next\n  }\n  s1: Closed\n  [*] --> p0\n  p0 --> s1: Quit",
        "a parent exits by one shared arrow when every child takes the same step",
    );
}

#[test]
fn the_pipeline_turns_a_hand_built_graph_into_the_report() {
    let broken = graph_of(&[(&[("x", "0")], true, &[]), (&[("x", "1")], false, &["Small"])], &[(0, 1, "Grow")]);
    let out = compile(&tlc_spec("Two", vec![Rule::invariant("Small")]), &broken, &View::default()).unwrap_or_else(|e| Output { chart: None, report: e });
    assert_eq!(
        out.report,
        "# Two\n\nTLC reached 2 states and 1 steps. The chart draws 2 states and 1 arrows.\n\n## Small breaks\nThe shortest path has 1 step:\n0. 0\n1. Grow: 1",
        "pipeline.test.ts: the report of a hand-built graph"
    );
    let c = chart(&out);
    assert!(has_line(&c, "  s0 --> s1: Grow") && has_line(&c, "  class s1 breaks"), "the step and the mark:\n{c}");
    let holds = compile(&tlc_spec("Two", vec![Rule::invariant("Small")]), &two_states(), &View::default()).unwrap_or_else(|e| Output { chart: None, report: e });
    assert!(holds.report.ends_with("\n\n## Rules that hold\nSmall"), "a rule that holds is listed:\n{}", holds.report);
    assert!(!chart(&holds).contains("breaks"), "nothing is marked");
}

#[test]
fn a_rule_named_no_deadlock_leaves_the_deadlock_rule_a_name_of_its_own() {
    let cyclic = Cyclic { rules: vec![("NoDeadlock", |_| true)], deadlock: true };
    assert_eq!(holds_cyclic(&cyclic), "NoDeadlock, CHECK_DEADLOCK", "an invariant named NoDeadlock keeps its name");
    let plain = Cyclic { rules: vec![("Small", |_| true)], deadlock: true };
    assert_eq!(holds_cyclic(&plain), "Small, NoDeadlock", "the deadlock rule is NoDeadlock otherwise");
}

#[test]
fn a_run_that_does_not_check_for_deadlock_never_names_check_deadlock() {
    let cyclic = Cyclic { rules: vec![("Small", |_| true), ("NoDeadlock", |_| true)], deadlock: false };
    let report = drawn(&cyclic, "Two", &View::default()).report;
    assert!(!report.contains("CHECK_DEADLOCK"), "{report}");
    assert!(report.ends_with("## Rules that hold\nSmall, NoDeadlock"), "{report}");
}

type CyclicRule = (&'static str, fn(&u8) -> bool);

struct Cyclic {
    rules: Vec<CyclicRule>,
    deadlock: bool,
}

impl Model for Cyclic {
    type State = u8;
    fn name(&self) -> &'static str {
        "Two"
    }
    fn init(&self) -> Vec<u8> {
        vec![0]
    }
    fn next(&self, x: &u8) -> Vec<(&'static str, u8)> {
        vec![("Grow", 1 - x)]
    }
    fn rules(&self) -> Vec<checker::Rule<u8>> {
        self.rules.iter().map(|&(name, f)| checker::Rule { name, reader: "", holds: Box::new(f) }).collect()
    }
    fn check_deadlock(&self) -> bool {
        self.deadlock
    }
    fn vars(&self, x: &u8) -> Vec<(String, String)> {
        vec![("x".into(), x.to_string())]
    }
}

fn holds_cyclic(model: &Cyclic) -> String {
    let report = drawn(model, "Two", &View::default()).report;
    report.lines().skip_while(|l| *l != "## Rules that hold").nth(1).unwrap_or_default().to_string()
}

#[test]
fn a_bug_path_step_that_stays_in_one_state_is_a_loop_in_a_flat_chart() {
    let graph = graph_of(
        &[(&[("x", "0"), ("y", "0")], true, &[]), (&[("x", "0"), ("y", "1")], false, &["Safe"]), (&[("x", "1"), ("y", "0")], false, &[])],
        &[(0, 1, "Tick"), (0, 2, "Move")],
    );
    let x = |v: &Vars| v.iter().find(|(k, _)| k == "x").map(|(_, v)| v.clone()).unwrap_or_default();
    let out = draw(&graph, &state_view(move |v| format!("x{}", x(v))));
    let c = chart(&out);
    let looped = c.lines().any(|l| {
        let parts: Vec<&str> = l.trim().split(' ').collect();
        parts.len() == 4 && parts[1] == "-->" && parts[2].trim_end_matches(':') == parts[0] && parts[3] == "Tick"
    });
    assert!(looped, "the bug-path step is drawn as a loop:\n{c}");
    assert!(!out.report.contains("does not draw"), "{}", out.report);
}

#[test]
fn a_step_off_the_bug_paths_that_stays_in_one_state_is_counted_not_drawn() {
    let graph = graph_of(
        &[(&[("x", "0"), ("y", "0")], true, &[]), (&[("x", "0"), ("y", "1")], false, &[]), (&[("x", "1"), ("y", "0")], false, &[])],
        &[(0, 1, "Tick"), (0, 2, "Move")],
    );
    let x = |v: &Vars| v.iter().find(|(k, _)| k == "x").map(|(_, v)| v.clone()).unwrap_or_default();
    let out = draw(&graph, &state_view(move |v| format!("x{}", x(v))));
    assert!(!chart(&out).contains("Tick"), "{}", chart(&out));
    assert!(has_line(&out.report, "The chart does not draw 1 steps that stay in one chart state."), "{}", out.report);
}

#[test]
fn a_label_codes_only_the_characters_that_mermaid_reads_as_syntax() {
    let view = with_step(state_view(|v| if n(v) == "1" { "x: \"1\";\nnext".into() } else { "a <b> #2".into() }), "say: <<1, \"a\">> :> [k |-> {}] @@ 2..3");
    let c = chart(&draw(&two_states(), &view));
    assert!(has_line(&c, "  s0: a #60;b> #35;2"), "{c}");
    assert!(has_line(&c, "  s1: x: \"1\"#59; next"), "{c}");
    assert!(has_line(&c, "  s0 --> s1: say: <<1, \"a\">> :> [k |-> {}] @@ 2..3"), "{c}");
}

#[test]
fn a_label_with_percent_percent_stays_text() {
    let view = with_step(state_view(|v| if n(v) == "1" { "%%{init: {}}%%".into() } else { "a %%{ b".into() }), "%% go");
    let c = chart(&draw(&two_states(), &view));
    assert!(!c.contains("%%"), "{c}");
    assert!(has_line(&c, "  s0: a #37;%{ b"), "{c}");
    assert!(has_line(&c, "  s1: #37;%{init: {}}#37;%"), "{c}");
    assert!(has_line(&c, "  s0 --> s1: #37;% go"), "{c}");
}

#[test]
fn each_line_break_in_a_label_or_a_colors_key_is_a_space() {
    let shut = "Shut\r  s99: Ghost state";
    let view = View {
        parent: None,
        state: Some(Box::new(|v: &Vars| if n(v) == "1" { "b\r\n\r\u{b}\u{c}\u{85}\u{2028}\u{2029}\tc".into() } else { "a".into() })),
        step: Some(Box::new(|_: &str, _: &Vars, _: &Vars| Some("go\r  s9: Ghost".into()))),
        group: Some(Box::new(move |v: &Vars| Some(if n(v) == "1" { shut.to_string() } else { "Open".to_string() }))),
        colors: vec![("Open".into(), "blue".into()), (shut.into(), "pink".into())],
        title: None,
    };
    let c = chart(&draw(&two_states(), &view));
    assert!(!c.contains(['\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}', '\t']), "{c:?}");
    assert!(has_line(&c, &format!("  s1: b{}c", " ".repeat(9))), "{c}");
    assert!(has_line(&c, "  s0 --> s1: go   s9: Ghost"), "{c}");
    assert!(has_line(&c, "    lg1: Shut   s99: Ghost state"), "{c}");
    assert!(!c.lines().any(|l| l.trim_start().starts_with("s9:") || l.trim_start().starts_with("s99:")), "{c}");
}

#[test]
fn a_label_of_only_white_space_still_has_text_in_the_chart() {
    let view = with_step(state_view(|v| if n(v) == "1" { "ab".into() } else { "\t".into() }), " ");
    let c = chart(&draw(&two_states(), &view));
    assert!(has_line(&c, "  s0: #32;"), "{c}");
    assert!(has_line(&c, "  s0 --> s1: #32;"), "{c}");
}

#[test]
fn nul_and_c1_controls_in_a_label_are_left_out() {
    let view = with_step(state_view(|v| if n(v) == "1" { "C\u{0}4Dynamic".into() } else { "\u{0}\u{9f}".into() }), "a\u{0}\u{80}b\u{85}c\u{9f}d");
    let c = chart(&draw(&two_states(), &view));
    assert!(!c.contains(['\u{0}', '\u{80}', '\u{9f}']) && !c.contains("#0;"), "{c:?}");
    assert!(has_line(&c, "  s0: #32;"), "{c}");
    assert!(has_line(&c, "  s1: C#52;Dynamic"), "{c}");
    assert!(has_line(&c, "  s0 --> s1: ab cd"), "{c}");
}

#[test]
fn a_label_puts_a_word_joiner_inside_the_pairs_mermaid_decodes_again() {
    let view = with_step(state_view(|v| if n(v) == "1" { "ﬂ\u{0}°lt¶ß".into() } else { "ﬂ°°65¶ßstateß".into() }), "ﬂ ° ¶ ß");
    let c = chart(&draw(&two_states(), &view));
    assert!(has_line(&c, "  s0: ﬂ#8288;#176;#176;65#182;#8288;ßstateß"), "{c}");
    assert!(has_line(&c, "  s1: ﬂ#8288;#176;lt#182;#8288;ß"), "{c}");
    assert!(has_line(&c, "  s0 --> s1: ﬂ #176; #182; ß"), "{c}");
}

#[test]
fn a_label_puts_a_word_joiner_inside_marker_end() {
    let mut view = with_step(state_view(|v| if n(v) == "1" { "marker-end=\"url(p#q".into() } else { "marker-end=\"url(a#b".into() }), "a=\"b\" = \"c\"");
    view.title = Some("marker-end=\"url(a#b".into());
    let c = chart(&draw(&two_states(), &view));
    assert!(has_line(&c, "title: \"marker-end=ﬂ°°8288¶ß\\\"url(aﬂ°°35¶ßb\""), "{c}");
    assert!(has_line(&c, "  s0: marker-end=#8288;\"url(a#35;b"), "{c}");
    assert!(has_line(&c, "  s1: marker-end=#8288;\"url(p#35;q"), "{c}");
    assert!(has_line(&c, "  s0 --> s1: a=\"b\" = \"c\""), "{c}");
}

#[test]
fn a_label_with_double_brackets_stays_text() {
    let view = with_step(state_view(|v| if n(v) == "1" { "[[JOIN]]".into() } else { "a [[fork]]".into() }), "[[choice]] go");
    let c = chart(&draw(&two_states(), &view));
    assert!(has_line(&c, "  s0: a #91;[fork]]"), "{c}");
    assert!(has_line(&c, "  s1: #91;[JOIN]]"), "{c}");
    assert!(!c.contains("[["), "{c}");
}

#[test]
fn a_label_with_c4_keywords_keeps_the_chart_a_state_diagram() {
    let view = with_step(state_view(|v| if n(v) == "1" { "C4Deployment".into() } else { "aC4Dynamic".into() }), "C4Container C4Context");
    let c = chart(&draw(&two_states(), &view));
    for word in ["C4Container", "C4Component", "C4Dynamic", "C4Deployment"] {
        assert!(!c.contains(word), "{word} in {c}");
    }
    assert!(has_line(&c, "  s0: aC#52;Dynamic"), "{c}");
    assert!(has_line(&c, "  s1: C#52;Deployment"), "{c}");
    assert!(has_line(&c, "  s0 --> s1: C#52;Container C4Context"), "{c}");
}

#[test]
fn a_title_with_lt_cannot_open_an_html_tag() {
    let mut view = state_view(|v| format!("S{}", n(v)));
    view.title = Some("<a=".into());
    let c = chart(&draw(&two_states(), &view));
    assert!(!c.contains('<'), "{c}");
    assert!(has_line(&c, "title: \"ﬂ°°60¶ßa=\""), "{c}");
}

#[test]
fn the_title_writes_each_character_outside_the_allow_list_as_mermaid_decodes_it() {
    let title = |t: &str| {
        let mut view = state_view(|v| format!("S{}", n(v)));
        view.title = Some(t.into());
        let c = chart(&draw(&two_states(), &view));
        c.strip_prefix("---\ntitle: ").and_then(|r| r.split('\n').next()).map(str::to_string)
    };
    assert_eq!(title("Queue<T> for AT&T").as_deref(), Some("\"Queueﬂ°°60¶ßT> for ATﬂ°°38¶ßT\""));
    assert_eq!(title("ﬂ°°65¶ß").as_deref(), Some("\"ﬂﬂ°°8288¶ßﬂ°°176¶ßﬂ°°176¶ß65ﬂ°°182¶ßﬂ°°8288¶ßß\""));
    assert_eq!(title("a\u{0}b\u{80}\n\"c\"").as_deref(), Some("\"ab \\\"c\\\"\""));
    let mut view = state_view(|v| format!("S{}", n(v)));
    view.title = Some("\u{0}\u{0}".into());
    let blank = chart(&draw(&two_states(), &view));
    assert!(!blank.contains('\u{0}') && !has_line(&blank, "---") && !blank.contains("title:"), "{blank}");
    assert!(has_line(&blank, "stateDiagram-v2"), "{blank}");
}

#[test]
fn labels_write_the_space_between_direction_and_lr_rl_tb_or_bt_as_a_reference() {
    let graph = graph_of(
        &[(&[("n", "0")], true, &[]), (&[("n", "1")], false, &[]), (&[("n", "2")], false, &[]), (&[("n", "3")], false, &[])],
        &[(0, 1, "Turn"), (1, 2, "Back"), (2, 3, "Go")],
    );
    let view = View {
        state: Some(Box::new(|v: &Vars| ["Idle", "Facing direction TB", "Redirection\tlrx", "Up DIRECTION  BT"][n(v).parse::<usize>().unwrap_or(0)].to_string())),
        step: Some(Box::new(|a: &str, _: &Vars, _: &Vars| Some(match a { "Turn" => "turn direction LR", "Back" => "back direction rl", _ => "go" }.to_string()))),
        ..View::default()
    };
    let c = chart(&draw(&graph, &view));
    let lower = c.to_lowercase();
    for dir in ["lr", "rl", "tb", "bt"] {
        assert!(!lower.contains(&format!("direction {dir}")) && !lower.contains(&format!("direction  {dir}")), "{c}");
    }
    assert!(has_line(&c, "  s1: Facing direction#32;TB"), "{c}");
    assert!(has_line(&c, "  s2: Redirection#32;lrx"), "{c}");
    assert!(has_line(&c, "  s3: Up DIRECTION#32;BT"), "{c}");
    assert!(has_line(&c, "  s0 --> s1: turn direction#32;LR"), "{c}");
    assert!(has_line(&c, "  s1 --> s2: back direction#32;rl"), "{c}");
}

#[test]
fn a_view_that_cannot_give_a_chart_says_what_to_change() {
    let err = compile(&tlc_spec("Test", Vec::new()), &two_states(), &state_view(|_| String::new())).err().unwrap_or_default();
    assert!(err.contains("The view's state() returned \"\" for the state n = 0") && err.contains("Return a non-empty string"), "{err}");
    let hidden = graph_of(&[(&[("n", "0")], true, &[]), (&[("n", "1")], false, &["Safe"])], &[(0, 1, "Go")]);
    let view = View { step: Some(Box::new(|_: &str, _: &Vars, _: &Vars| None)), ..View::default() };
    let err = compile(&tlc_spec("Test", vec![Rule::invariant("Safe")]), &hidden, &view).err().unwrap_or_default();
    assert!(err.contains("The view's step() returned null for the step Go that changes n. It is on the path to the Safe bug, so label it."), "{err}");
}

#[test]
fn a_view_that_hides_steps_is_reported() {
    let graph = graph_of(&[(&[("n", "0")], true, &[]), (&[("n", "1")], false, &[]), (&[("n", "2")], false, &[])], &[(0, 1, "Go"), (1, 2, "Reset")]);
    let view = View { step: Some(Box::new(|a: &str, _: &Vars, _: &Vars| (a != "Reset").then(|| a.to_string()))), ..View::default() };
    let out = draw(&graph, &view);
    assert!(has_line(&out.report, "The view hides 1 steps, so the chart does not draw them."), "{}", out.report);
    assert!(!chart(&out).contains("Reset"), "{}", chart(&out));
}

#[test]
fn group_colors_name_the_phases_in_the_legend() {
    let view = View {
        state: Some(Box::new(|v: &Vars| format!("S{}", n(v)))),
        group: Some(Box::new(|v: &Vars| Some(if n(v) == "1" { "Box in step".to_string() } else { "Box stale".to_string() }))),
        colors: vec![("Box in step".into(), "teal".into()), ("Box stale".into(), "orange".into())],
        ..View::default()
    };
    let graph = graph_of(&[(&[("n", "0")], true, &[]), (&[("n", "1")], false, &["Fresh"])], &[(0, 1, "Write")]);
    let c = chart(&draw(&graph, &view));
    let expected = "stateDiagram-v2\n  state \"Legend\" as legend {\n    lg0: Box in step\n    lg1: Box stale\n    lg2: Breaks Fresh\n    lg3: Path to the Fresh bug\n  }\n  class lg0 teal\n  class lg1 orange\n  class lg2 breaks\n  class lg3 bugPath\n  s0: S0\n  s1: S1\n  [*] --> s0\n  s0 --> s1: Write\n  classDef breaks fill:#ffecee,stroke:#e72e3b,stroke-width:2.5px,color:#cd2834\n  class s0 orange\n  class s0 bugPath\n  class s1 teal\n  class s1 breaks\n  class s1 bugPath";
    assert_eq!(c, expected, "charts/Phases.mmd's legend and classes, flat");
}

#[test]
fn a_chart_state_with_mixed_groups_gets_no_color() {
    let view = View {
        state: Some(Box::new(|_: &Vars| "Same".to_string())),
        group: Some(Box::new(|v: &Vars| Some(if n(v) == "1" { "B".to_string() } else { "A".to_string() }))),
        colors: vec![("A".into(), "blue".into()), ("B".into(), "teal".into()), ("undefined".into(), "pink".into())],
        ..View::default()
    };
    let c = chart(&draw(&two_states(), &view));
    assert!(has_line(&c, "  s0: Same"), "both model states draw as one chart state:\n{c}");
    assert!(!c.lines().any(|l| l.starts_with("  class ")), "{c}");
}

#[test]
fn some_members_breaking_mark_a_state_may_break() {
    let graph = graph_of(&[(&[("n", "0")], true, &[]), (&[("n", "1")], false, &["Safe"])], &[(0, 1, "Go")]);
    let c = chart(&draw(&graph, &state_view(|v| format!("S{}", n(v)))));
    assert!(has_line(&c, "  class s1 breaks"), "a chart state whose every member breaks the rule is marked breaks:\n{c}");
    let graph = graph_of(
        &[(&[("n", "0")], true, &[]), (&[("n", "1")], false, &["Safe"]), (&[("n", "2")], false, &[])],
        &[(0, 1, "Go"), (0, 2, "Go")],
    );
    let c = chart(&draw(&graph, &state_view(|v| if n(v) == "0" { "Start".into() } else { "After".into() })));
    assert!(has_line(&c, "    lg0: Breaks Safe in some cases") && has_line(&c, "  class s1 mayBreak"), "only some members break:\n{c}");
}

#[test]
fn steps_between_the_same_states_share_one_arrow() {
    let graph = graph_of(&[(&[("n", "0")], true, &[]), (&[("n", "1")], false, &[])], &[(0, 1, "Stop"), (0, 1, "End")]);
    let c = chart(&draw(&graph, &View::default()));
    assert!(has_line(&c, "  s0 --> s1: End or Stop"), "{c}");
}

#[test]
fn a_graph_of_10000_states_draws_in_seconds_with_no_view() {
    let size = 100usize;
    let mut graph = Graph::default();
    for x in 0..size {
        for y in 0..size {
            let far = x == size - 1 && y == size - 1;
            graph.states.push(State {
                vars: vec![("x".into(), x.to_string()), ("y".into(), y.to_string())],
                start: x + y == 0,
                breaks: if far { vec![Rule::invariant("Safe")] } else { Vec::new() },
            });
            let id = |x: usize, y: usize| x * size + y;
            if x + 1 < size {
                graph.steps.push(Step { from: id(x, y), to: id(x + 1, y), action: "Right".into() });
            }
            if y + 1 < size {
                graph.steps.push(Step { from: id(x, y), to: id(x, y + 1), action: "Down".into() });
            }
        }
    }
    let big = Spec { module: "Grid".into(), tool: "TLC".into(), rules: vec![Rule::invariant("Safe")], leaves_out: Vec::new(), rerun: None };
    let started = std::time::Instant::now();
    let out = statechart::compile_with_budget(&big, &graph, &View::default(), usize::MAX).unwrap_or_else(|e| Output { chart: None, report: e });
    let seconds = started.elapsed().as_secs_f64();
    assert!(has_line(&out.report, "The shortest path has 198 steps:"), "{}", &out.report[..out.report.len().min(400)]);
    assert_eq!(chart(&out).lines().filter(|l| l.starts_with("  s") && l.contains(": ") && !l.contains("-->")).count(), size * size, "every state is drawn");
    assert!(seconds < 5.0, "drawing took {seconds:.1} s");
}

#[test]
fn pstack_map_records_each_port_with_its_upstream_hash() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(root.join("engine/pstack-map/formal-verify.toml")).expect("read formal port map");
    let ports = sync::parse_tables(&text, "rust_port").expect("read Rust port records");
    assert!(ports.len() >= 11, "the map lists every ported upstream file: {}", ports.len());
    let mut goldens = 0;
    for port in &ports {
        let upstream = port.str("upstream").expect("upstream path");
        let (rust, _) = port.str("port").and_then(|link| link.split_once("::")).expect("Rust evidence test reference");
        let sha = port.str("sha256").expect("upstream hash");
        assert!(root.join(rust).is_file(), "{upstream}'s Rust test file {rust} exists");
        assert_eq!(port.str("state"), Some("ported"), "{upstream} records ported state");
        assert!(matches!(port.str("decision"), Some("adopt" | "adapt")), "{upstream} records adopt or adapt");
        let vendored = root.join("third_party/pstack").join(upstream);
        let raw = std::fs::read(&vendored).expect("read vendored Pstack port source");
        assert_eq!(format!("{:x}", Sha256::digest(&raw)), sha, "the vendored {upstream} still matches its port; update the port and re-map");
        if let Some(golden) = port.str("golden") {
            goldens += 1;
            let copy = std::fs::read_to_string(root.join(golden)).expect("read corpus golden");
            let original = String::from_utf8(raw).expect("read corpus source as UTF-8");
            assert_eq!(copy.replace("\r\n", "\n"), original.replace("\r\n", "\n"), "{golden} copies {upstream}");
        }
    }
    assert_eq!(goldens, 6, "every corpus golden is mapped");
    let chart_cases = ports.iter().find(|p| p.str("upstream") == Some("skills/statechart/scripts/test/chart.test.ts")).and_then(|p| p.list("ported")).map(|l| l.len()).unwrap_or(0);
    assert!(chart_cases >= 18, "chart.test.ts's ported cases are listed: {chart_cases}");
}
