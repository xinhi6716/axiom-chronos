//! Statechart in Rust (PB-8, SK-37, GD-54): from a checked state graph, write chart.mmd
//! (Mermaid) and the report (the shortest path to each broken rule, states in the reader's
//! words, what the model leaves out, the rerun command). A port of the flat-chart part of
//! Pstack 0.15.42 skills/statechart/scripts (passes/reach.ts, passes/label.ts,
//! passes/regions.ts, passes/lift.ts, backends/mermaid.ts, backends/report.ts).

use crate::checker::{Model, Outcome};

pub type Vars = Vec<(String, String)>;

pub const CHART_STATES: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Deadlock,
    Invariant,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Rule {
    pub kind: Kind,
    pub name: String,
}

impl Rule {
    pub fn invariant(name: &str) -> Self {
        Rule { kind: Kind::Invariant, name: name.into() }
    }

    pub fn deadlock(name: &str) -> Self {
        Rule { kind: Kind::Deadlock, name: name.into() }
    }
}

#[derive(Clone, Debug)]
pub struct State {
    pub vars: Vars,
    pub start: bool,
    pub breaks: Vec<Rule>,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub from: usize,
    pub to: usize,
    pub action: String,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub states: Vec<State>,
    pub steps: Vec<Step>,
}

type StateFn<'a> = Box<dyn Fn(&Vars) -> String + 'a>;
type StepFn<'a> = Box<dyn Fn(&str, &Vars, &Vars) -> Option<String> + 'a>;
type GroupFn<'a> = Box<dyn Fn(&Vars) -> Option<String> + 'a>;

/// The reader's words: the state label, the step label (None hides the step), the phase
/// group with its color class, and the title.
#[derive(Default)]
pub struct View<'a> {
    pub state: Option<StateFn<'a>>,
    pub step: Option<StepFn<'a>>,
    pub group: Option<GroupFn<'a>>,
    pub colors: Vec<(String, String)>,
    pub title: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub module: String,
    /// Who explored the states, as the report's first line names it.
    pub tool: String,
    /// Every rule that was checked, in order.
    pub rules: Vec<Rule>,
    pub leaves_out: Vec<String>,
    pub rerun: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub chart: Option<String>,
    pub report: String,
}

/// The shortest path to each rule that breaks, as rule name and actions, shortest first.
pub fn bug_paths(graph: &Graph) -> Vec<(String, Vec<String>)> {
    let _ = graph;
    vec![("not_implemented".into(), Vec::new())]
}

pub fn compile(spec: &Spec, graph: &Graph, view: &View) -> Result<Output, String> {
    compile_with_budget(spec, graph, view, CHART_STATES)
}

/// Above `budget` states the chart draws only the bug paths.
pub fn compile_with_budget(spec: &Spec, graph: &Graph, view: &View, budget: usize) -> Result<Output, String> {
    let _ = (spec, graph, view, budget);
    Err("not_implemented: compile".into())
}

/// Problems with the chart's words: a model identifier used as a whole word in a label, or
/// a conditional arrow whose label has no bracketed condition (SK-37).
pub fn check_labels(graph: &Graph, view: &View, identifiers: &[&str]) -> Result<Vec<String>, String> {
    let _ = (graph, view, identifiers);
    Err("not_implemented: check_labels".into())
}

/// The checker's state graph and rules in the statechart's terms.
pub fn graph_of<M: Model>(model: &M, outcome: &Outcome<M::State>) -> (Vec<Rule>, Graph) {
    let _ = (model, outcome);
    (Vec::new(), Graph::default())
}
