//! Statechart in Rust (PB-8, SK-37, GD-54): from a checked state graph, write chart.mmd
//! (Mermaid) and the report (the shortest path to each broken rule, states in the reader's
//! words, what the model leaves out, the rerun command). A Rust port of
//! Pstack 0.15.48 skills/statechart/scripts (passes/reach.ts, passes/label.ts,
//! passes/regions.ts, passes/lift.ts, backends/mermaid.ts, backends/report.ts).

use crate::checker::{Model, Outcome};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

#[path = "compound.rs"]
mod compound;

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
    pub parent: Option<GroupFn<'a>>,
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
    let walked = walk(graph);
    bugs(graph, &walked)
        .into_iter()
        .map(|b| (b.rule.name, b.path.iter().map(|&j| graph.steps[j].action.clone()).collect()))
        .collect()
}

pub fn compile(spec: &Spec, graph: &Graph, view: &View) -> Result<Output, String> {
    compile_with_budget(spec, graph, view, CHART_STATES)
}

/// Above `budget` states the chart draws only the bug paths.
pub fn compile_with_budget(spec: &Spec, graph: &Graph, view: &View, budget: usize) -> Result<Output, String> {
    if graph.states.len() > budget {
        let found = bugs(graph, &walk(graph));
        let (projection, text) = if found.is_empty() {
            (None, "the command wrote no chart.mmd".to_string())
        } else {
            let p = project(&path_graph(graph, &found), view)?;
            let (size, arrows) = p.chart.size();
            (Some(p), format!("the chart draws only the bug paths: {size} states and {arrows} arrows"))
        };
        let head = format!(
            "{} reached {} states, more than the chart budget of {budget}, so {text}.",
            spec.tool,
            thousands(graph.states.len())
        );
        let report = report(spec, head, projection.as_ref());
        return Ok(Output { chart: projection.map(|p| mermaid(&p.chart)), report });
    }
    let p = project(graph, view)?;
    let (size, arrows) = p.chart.size();
    let head = format!(
        "{} reached {} states and {} steps. The chart draws {size} states and {arrows} arrows.",
        spec.tool,
        graph.states.len(),
        graph.steps.len()
    );
    let report = report(spec, head, Some(&p));
    Ok(Output { chart: Some(mermaid(&p.chart)), report })
}

/// Problems with the chart's words: a model identifier used as a whole word in a label, or
/// a conditional arrow whose label has no bracketed condition (SK-37). An arrow is
/// conditional when only some of the model states behind its source chart state take it.
pub fn check_labels(graph: &Graph, view: &View, identifiers: &[&str]) -> Result<Vec<String>, String> {
    let identifiers: BTreeSet<_> = identifiers.iter().copied()
        .chain(graph.steps.iter().map(|step| step.action.as_str()))
        .collect();
    let walked = walk(graph);
    let found = bugs(graph, &walked);
    let answers = ask(graph, view)?;
    let labels = label_graph(graph, &walked, &answers, &found)?;
    let mut problems = Vec::new();
    let words = |kind: &str, text: &str| -> Vec<String> {
        identifiers
            .iter()
            .filter(|id| has_word(text, id))
            .map(|id| format!("{kind} label {text:?} names the model identifier {id}"))
            .collect()
    };
    for key in &labels.key_of {
        problems.extend(words("state", key));
    }
    let mut populations = vec![0; labels.key_of.len()];
    for &kind in &labels.kinds { populations[kind] += 1; }
    let mut sources = BTreeMap::new();
    let mut arrows = BTreeSet::new();
    for &j in &labels.sorted {
        let (f, t) = (labels.kinds[graph.steps[j].from], labels.kinds[graph.steps[j].to]);
        let text = labels.drawn[j].clone().unwrap_or_default();
        let key = (f,t,text);
        sources.entry(key.clone()).or_insert_with(HashSet::new).insert(graph.steps[j].from);
        if f != t || labels.path_steps.contains(&j) {
            arrows.insert(key);
        }
    }
    for (f, t, text) in arrows {
        problems.extend(words("arrow", &text));
        let taking = sources[&(f,t,text.clone())].len();
        let bracketed = text.ends_with(']') && text.contains(" [");
        if taking < populations[f] && !bracketed {
            problems.push(format!(
                "conditional arrow {:?} --> {:?}: {text:?} is taken from {taking} of the {} model states behind its source, so it needs a bracketed condition",
                labels.key_of[f],
                labels.key_of[t],
                populations[f]
            ));
        }
    }
    Ok(problems)
}

/// The checker's state graph and rules in the statechart's terms.
pub fn graph_of<M: Model>(model: &M, outcome: &Outcome<M::State>) -> (Vec<Rule>, Graph) {
    let rule = |name: &String| {
        if outcome.deadlock_rule.as_ref() == Some(name) {
            Rule::deadlock(name)
        } else {
            Rule::invariant(name)
        }
    };
    let rules = outcome.rules.iter().map(rule).collect();
    let states = outcome
        .states
        .iter()
        .enumerate()
        .map(|(i, s)| State {
            vars: model.vars(s),
            start: outcome.starts.contains(&i),
            breaks: outcome.breaks.get(i).map(|b| b.iter().map(rule).collect()).unwrap_or_default(),
        })
        .collect();
    let steps = outcome.steps.iter().map(|t| Step { from: t.from, to: t.to, action: t.action.clone() }).collect();
    (rules, Graph { states, steps })
}

fn has_word(text: &str, word: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn default_state(vars: &Vars) -> String {
    if vars.len() == 1 {
        return vars[0].1.clone();
    }
    vars.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")
}

fn state_text(vars: &Vars) -> String {
    vars.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join(" /\\ ")
}

fn rank_of(items: &[String]) -> Vec<usize> {
    let sorted: BTreeSet<&String> = items.iter().collect();
    let rank: HashMap<&String, usize> = sorted.into_iter().enumerate().map(|(i, s)| (s, i)).collect();
    items.iter().map(|s| rank[s]).collect()
}

struct Walk {
    name_rank: Vec<usize>,
    action_rank: Vec<usize>,
    depth: Vec<Option<usize>>,
    via: Vec<Option<usize>>,
    reached: Vec<usize>,
}

/// Breadth-first search from the start states, taking each state's steps in the order of
/// their action's name and then their target's name, as reach.ts does.
fn walk(graph: &Graph) -> Walk {
    let n = graph.states.len();
    let names: Vec<String> = graph.states.iter().map(|s| default_state(&s.vars)).collect();
    let name_rank = rank_of(&names);
    let actions: Vec<String> = graph.steps.iter().map(|t| t.action.clone()).collect();
    let action_rank = rank_of(&actions);
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut order: Vec<usize> = (0..graph.steps.len()).collect();
    order.sort_by_key(|&j| (action_rank[j], name_rank[graph.steps[j].to]));
    for j in order {
        out[graph.steps[j].from].push(j);
    }
    let mut starts: Vec<usize> = (0..n).filter(|&i| graph.states[i].start).collect();
    starts.sort_by_key(|&i| name_rank[i]);
    let mut depth = vec![None; n];
    let mut via = vec![None; n];
    let mut reached = Vec::new();
    for s in starts {
        depth[s] = Some(0);
        reached.push(s);
    }
    let mut q = 0;
    while q < reached.len() {
        let s = reached[q];
        for &j in &out[s] {
            let t = graph.steps[j].to;
            if depth[t].is_none() {
                depth[t] = depth[s].map(|d| d + 1);
                via[t] = Some(j);
                reached.push(t);
            }
        }
        q += 1;
    }
    Walk { name_rank, action_rank, depth, via, reached }
}

fn draw_order(w: &Walk) -> (Vec<usize>, Vec<usize>) {
    let deepest = w.depth.iter().flatten().max().copied().unwrap_or(0);
    let level: Vec<usize> = w.depth.iter().map(|d| d.unwrap_or(deepest + 1)).collect();
    let mut order: Vec<usize> = (0..w.depth.len()).collect();
    order.sort_by_key(|&i| (level[i], w.name_rank[i]));
    let mut rank = vec![0; order.len()];
    for (p, &i) in order.iter().enumerate() {
        rank[i] = p;
    }
    (order, rank)
}

struct Bug {
    rule: Rule,
    start: usize,
    path: Vec<usize>,
}

fn bugs(graph: &Graph, w: &Walk) -> Vec<Bug> {
    let mut first: Vec<(Rule, usize)> = Vec::new();
    for &i in &w.reached {
        for rule in &graph.states[i].breaks {
            if !first.iter().any(|(r, _)| r == rule) {
                first.push((rule.clone(), i));
            }
        }
    }
    let mut found: Vec<Bug> = first
        .into_iter()
        .map(|(rule, i)| {
            let mut path = Vec::new();
            let mut at = i;
            while let Some(j) = w.via[at] {
                path.push(j);
                at = graph.steps[j].from;
            }
            path.reverse();
            Bug { rule, start: at, path }
        })
        .collect();
    found.sort_by_key(|b| b.path.len());
    found
}

/// Only the states and steps of the bug paths; each path's last state breaks its rule.
fn path_graph(graph: &Graph, found: &[Bug]) -> Graph {
    let mut index: HashMap<usize, usize> = HashMap::new();
    let mut out = Graph::default();
    let mut taken = HashSet::new();
    let mut id = |out: &mut Graph, i: usize, start: bool| -> usize {
        let at = *index.entry(i).or_insert_with(|| {
            out.states.push(State { vars: graph.states[i].vars.clone(), start: false, breaks: Vec::new() });
            out.states.len() - 1
        });
        out.states[at].start |= start;
        at
    };
    for bug in found {
        let mut from = id(&mut out, bug.start, true);
        for &j in &bug.path {
            let to = id(&mut out, graph.steps[j].to, false);
            if taken.insert(j) {
                out.steps.push(Step { from, to, action: graph.steps[j].action.clone() });
            }
            from = to;
        }
        if !out.states[from].breaks.contains(&bug.rule) {
            out.states[from].breaks.push(bug.rule.clone());
        }
    }
    out
}

struct Answers {
    shapes: Vec<String>,
    parents: Vec<Option<String>>,
    labels: Vec<Option<String>>,
    groups: Vec<Option<String>>,
}

/// The view's answers, asked once for each state and each step.
fn ask(graph: &Graph, view: &View) -> Result<Answers, String> {
    let mut shapes = Vec::with_capacity(graph.states.len());
    for s in &graph.states {
        let label = match &view.state {
            Some(f) => f(&s.vars),
            None => default_state(&s.vars),
        };
        if label.is_empty() {
            return Err(format!(
                "The view's state() returned \"\" for the state {}. Return a non-empty string.",
                state_text(&s.vars)
            ));
        }
        shapes.push(label);
    }
    let mut labels = Vec::with_capacity(graph.steps.len());
    for t in &graph.steps {
        let label = match &view.step {
            Some(f) => f(&t.action, &graph.states[t.from].vars, &graph.states[t.to].vars),
            None => Some(t.action.clone()),
        };
        if label.as_deref() == Some("") {
            return Err(format!("The view's step() returned \"\" for the step {}. Return a label, or None to hide it.", t.action));
        }
        labels.push(label);
    }
    let groups = match &view.group {
        Some(f) => graph.states.iter().map(|s| f(&s.vars)).collect(),
        None => vec![None; graph.states.len()],
    };
    let parents = match &view.parent {
        Some(f) => graph.states.iter().map(|s| f(&s.vars)).collect(),
        None => vec![None; graph.states.len()],
    };
    Ok(Answers { shapes, parents, labels, groups })
}

struct Labels {
    kinds: Vec<usize>,
    key_of: Vec<String>,
    drawn: Vec<Option<String>>,
    sorted: Vec<usize>,
    path_steps: HashSet<usize>,
}

fn unlabeled(graph: &Graph, j: usize, rule: &Rule) -> String {
    let (before, after) = (&graph.states[graph.steps[j].from].vars, &graph.states[graph.steps[j].to].vars);
    let changed: Vec<&str> = after
        .iter()
        .filter(|(k, v)| before.iter().find(|(b, _)| b == k).map(|(_, bv)| bv) != Some(v))
        .map(|(k, _)| k.as_str())
        .collect();
    let changed = if changed.is_empty() { "nothing".to_string() } else { changed.join(", ") };
    format!(
        "The view's step() returned null for the step {} that changes {changed}. It is on the path to the {} bug, so label it.",
        graph.steps[j].action, rule.name
    )
}

fn label_graph(graph: &Graph, w: &Walk, answers: &Answers, found: &[Bug]) -> Result<Labels, String> {
    let (_, rank) = draw_order(w);
    let mut path_steps = HashSet::new();
    for b in found {
        for &j in &b.path {
            if answers.labels[j].is_none() {
                return Err(unlabeled(graph, j, &b.rule));
            }
            path_steps.insert(j);
        }
    }
    let mut kind_of = HashMap::new();
    let mut key_of = Vec::new();
    let mut kinds = Vec::with_capacity(graph.states.len());
    for (shape, parent) in answers.shapes.iter().zip(&answers.parents) {
        let k = *kind_of.entry((parent.as_deref(), shape.as_str())).or_insert_with(|| {
            key_of.push(shape.clone());
            key_of.len() - 1
        });
        kinds.push(k);
    }
    let mut sorted: Vec<usize> = (0..graph.steps.len()).filter(|&j| answers.labels[j].is_some()).collect();
    sorted.sort_by_key(|&j| (rank[graph.steps[j].from], rank[graph.steps[j].to], w.action_rank[j]));
    Ok(Labels { kinds, key_of, drawn: answers.labels.clone(), sorted, path_steps })
}

#[derive(Default)]
struct ChartState {
    label: String,
    parent: Option<String>,
    start: bool,
    works: bool,
    lead: bool,
    breaks: Vec<(Rule, bool)>,
    group: Option<String>,
}

struct ChartStep {
    from: usize,
    to: usize,
    label: String,
}

struct Chart {
    title: Option<String>,
    states: Vec<ChartState>,
    steps: Vec<ChartStep>,
    inside: usize,
    quiet: usize,
    colors: Vec<(String, String)>,
    paths: Vec<String>,
    compound: Option<compound::Layout>,
}

impl Chart {
    fn size(&self) -> (usize, usize) {
        let arrows = self.compound.as_ref().map_or(self.steps.len(), compound::Layout::step_count);
        (self.states.len(), arrows)
    }
}

type Story = Vec<(Option<String>, String)>;

struct Projection {
    chart: Chart,
    stories: Vec<(Rule, Story)>,
}

/// The flat chart: one chart state per label in draw order, one arrow per source, target and
/// label (a bug-path step that stays in one state is drawn as a loop), and arrows between
/// the same two states merged with "or".
fn project(graph: &Graph, view: &View) -> Result<Projection, String> {
    let w = walk(graph);
    let found = bugs(graph, &w);
    let answers = ask(graph, view)?;
    let labels = label_graph(graph, &w, &answers, &found)?;
    let (order, _) = draw_order(&w);
    let mut lead = vec![false; graph.states.len()];
    for b in &found {
        lead[b.start] = true;
        for &j in &b.path {
            lead[graph.steps[j].to] = true;
        }
    }
    let looped = |j: usize| labels.path_steps.contains(&j);
    let stays = |j: usize| labels.kinds[graph.steps[j].from] == labels.kinds[graph.steps[j].to];
    let inside = labels.sorted.iter().filter(|&&j| stays(j) && !looped(j)).count();
    let dirty: HashSet<usize> = order.iter().filter(|&&i| !graph.states[i].breaks.is_empty()).map(|&i| labels.kinds[i]).collect();
    let mut position: HashMap<usize, usize> = HashMap::new();
    let mut states: Vec<ChartState> = Vec::new();
    let mut members: Vec<Vec<usize>> = Vec::new();
    for &i in &order {
        let k = labels.kinds[i];
        let p = *position.entry(k).or_insert_with(|| {
            states.push(ChartState {
                label: labels.key_of[k].clone(),
                parent: answers.parents[i].clone(),
                ..ChartState::default()
            });
            members.push(Vec::new());
            states.len() - 1
        });
        let o = &mut states[p];
        o.start |= graph.states[i].start;
        o.works |= !dirty.contains(&k);
        o.lead |= lead[i];
        members[p].push(i);
    }
    for (o, ms) in states.iter_mut().zip(&members) {
        let mut rules: Vec<Rule> = Vec::new();
        for &i in ms {
            for r in &graph.states[i].breaks {
                if !rules.contains(r) {
                    rules.push(r.clone());
                }
            }
        }
        rules.sort_by(|a, b| a.name.cmp(&b.name).then(a.kind.cmp(&b.kind)));
        o.breaks = rules
            .into_iter()
            .map(|r| {
                let always = ms.iter().all(|&i| graph.states[i].breaks.contains(&r));
                (r, always)
            })
            .collect();
        let groups: BTreeSet<&Option<String>> = ms.iter().map(|&i| &answers.groups[i]).collect();
        o.group = if groups.len() == 1 { groups.into_iter().next().cloned().flatten() } else { None };
    }
    let has_parents = states.iter().any(|s| s.parent.is_some());
    let mut steps: Vec<ChartStep> = Vec::new();
    let mut seen = HashSet::new();
    let mut merged: HashMap<(usize, usize), usize> = HashMap::new();
    for &j in &labels.sorted {
        if stays(j) && !looped(j) {
            continue;
        }
        let from = position[&labels.kinds[graph.steps[j].from]];
        let to = position[&labels.kinds[graph.steps[j].to]];
        let label = labels.drawn[j].clone().unwrap_or_default();
        if !seen.insert((from, to, label.clone())) {
            continue;
        }
        if has_parents {
            steps.push(ChartStep { from, to, label });
            continue;
        }
        match merged.get(&(from, to)) {
            Some(&k) => {
                steps[k].label.push_str(" or ");
                steps[k].label.push_str(&label);
            }
            None => {
                merged.insert((from, to), steps.len());
                steps.push(ChartStep { from, to, label });
            }
        }
    }
    let stories = found
        .iter()
        .map(|b| {
            let mut story = vec![(None, answers.shapes[b.start].clone())];
            for &j in &b.path {
                story.push((labels.drawn[j].clone(), answers.shapes[graph.steps[j].to].clone()));
            }
            (b.rule.clone(), story)
        })
        .collect();
    let compound = has_parents.then(|| compound::Layout::new(&states, &steps));
    let chart = Chart {
        title: view.title.clone(),
        states,
        steps,
        inside,
        quiet: graph.steps.len() - labels.sorted.len(),
        colors: view.colors.clone(),
        paths: found.iter().map(|b| b.rule.name.clone()).collect(),
        compound,
    };
    Ok(Projection { chart, stories })
}

fn report(spec: &Spec, head: String, projection: Option<&Projection>) -> String {
    let mut out = vec![format!("# {}", spec.module), String::new(), head];
    let mut broken: Vec<&Rule> = Vec::new();
    if let Some(p) = projection {
        if p.chart.inside > 0 {
            out.push(format!("The chart does not draw {} steps that stay in one chart state.", p.chart.inside));
        }
        if p.chart.quiet > 0 {
            out.push(format!("The view hides {} steps, so the chart does not draw them.", p.chart.quiet));
        }
        for (rule, story) in &p.stories {
            broken.push(rule);
            let k = story.len() - 1;
            out.push(String::new());
            out.push(format!("## {} breaks", rule.name));
            out.push(format!("The shortest path has {k} step{}:", if k == 1 { "" } else { "s" }));
            for (i, (step, state)) in story.iter().enumerate() {
                out.push(match step {
                    Some(step) => format!("{i}. {step}: {state}"),
                    None => format!("{i}. {state}"),
                });
            }
        }
    }
    let holds: Vec<&str> = spec.rules.iter().filter(|r| !broken.contains(r)).map(|r| r.name.as_str()).collect();
    if !holds.is_empty() {
        out.push(String::new());
        out.push("## Rules that hold".into());
        out.push(holds.join(", "));
    }
    if !spec.leaves_out.is_empty() {
        out.push(String::new());
        out.push("## What the model leaves out".into());
        out.extend(spec.leaves_out.iter().map(|l| format!("- {l}")));
    }
    if let Some(rerun) = &spec.rerun {
        out.push(String::new());
        out.push("## Rerun".into());
        out.push(rerun.clone());
    }
    out.join("\n")
}

const MARK_STYLES: [(&str, &str); 2] = [
    ("breaks", "fill:#ffecee,stroke:#e72e3b,stroke-width:2.5px,color:#cd2834"),
    ("mayBreak", "fill:#fff3e6,stroke:#e8730c,stroke-width:2.5px,color:#b85a06"),
];

fn or<'a>(names: impl IntoIterator<Item = &'a String>) -> String {
    let mut sorted: Vec<&str> = names.into_iter().map(String::as_str).collect();
    sorted.sort();
    sorted.join(" or ")
}

fn mermaid(chart: &Chart) -> String {
    let mut marks = Vec::new();
    let mut used: HashSet<&str> = HashSet::new();
    let (mut breaks, mut may_break) = (BTreeSet::new(), BTreeSet::new());
    let mut state_lines = Vec::new();
    for (i, s) in chart.states.iter().enumerate() {
        state_lines.push(format!("s{i}: {}", esc(&s.label, false)));
        let mut mark = (!s.breaks.is_empty() && !s.works).then_some("mayBreak");
        if mark.is_some() && s.breaks.iter().any(|(_, always)| *always) {
            mark = Some("breaks");
        }
        let marked = if mark == Some("breaks") { &mut breaks } else { &mut may_break };
        if mark.is_some() {
            marked.extend(s.breaks.iter().map(|(r, _)| r.name.clone()));
        }
        let color = s.group.as_ref().and_then(|g| chart.colors.iter().find(|(k, _)| k == g)).map(|(_, c)| c.as_str());
        for cls in [color, mark, s.lead.then_some("bugPath")].into_iter().flatten() {
            used.insert(cls);
            marks.push(format!("  class s{i} {cls}"));
        }
    }
    let body = if let Some(layout) = &chart.compound {
        layout.lines(&state_lines)
    } else {
        let mut body: Vec<_> = state_lines.into_iter().map(|line| format!("  {line}")).collect();
        for (i, s) in chart.states.iter().enumerate() {
            if s.start {
                body.push(format!("  [*] --> s{i}"));
            }
        }
        for t in &chart.steps {
            body.push(format!("  s{} --> s{}: {}", t.from, t.to, esc(&t.label, false)));
        }
        body
    };
    let mut legend: Vec<(String, &str)> = chart.colors.iter().map(|(k, c)| (k.clone(), c.as_str())).collect();
    legend.push((format!("Breaks {}", or(&breaks)), "breaks"));
    legend.push((format!("Breaks {} in some cases", or(&may_break)), "mayBreak"));
    legend.push((format!("Path to the {} bug", or(&chart.paths)), "bugPath"));
    legend.retain(|(_, cls)| used.contains(cls));
    let mut lines = Vec::new();
    let title = chart.title.as_deref().map(title_code).unwrap_or_default();
    if !title.is_empty() {
        lines.extend(["---".to_string(), format!("title: {}", json_string(&title)), "---".to_string()]);
    }
    lines.push("stateDiagram-v2".to_string());
    if !legend.is_empty() {
        lines.push("  state \"Legend\" as legend {".to_string());
        for (i, (text, _)) in legend.iter().enumerate() {
            lines.push(format!("    lg{i}: {}", esc(text, false)));
        }
        lines.push("  }".to_string());
        for (i, (_, cls)) in legend.iter().enumerate() {
            lines.push(format!("  class lg{i} {cls}"));
        }
    }
    lines.extend(body);
    for (cls, style) in MARK_STYLES {
        if used.contains(cls) {
            lines.push(format!("  classDef {cls} {style}"));
        }
    }
    lines.extend(marks);
    lines.join("\n")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharKind {
    Kept,
    Blanked,
    Dropped,
    Coded,
}

fn letter_or_number(c: char) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^[\p{L}\p{N}]$").expect("regex"));
    re.is_match(c.encode_utf8(&mut [0u8; 4]))
}

fn letter(c: char) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^\p{L}$").expect("regex"));
    re.is_match(c.encode_utf8(&mut [0u8; 4]))
}

/// mermaid.ts kindOf: a space stays, other white space becomes a space, NUL and C1 controls
/// are left out, letters, numbers and the allow list stay, and the rest is coded.
fn kind_of(c: char) -> CharKind {
    if c == ' ' {
        CharKind::Kept
    } else if c.is_whitespace() {
        CharKind::Blanked
    } else if c == '\0' || ('\u{80}'..='\u{9f}').contains(&c) {
        CharKind::Dropped
    } else if letter_or_number(c) || " !'()+,-./=?[]\"_|@{}:\\^%<>".contains(c) {
        CharKind::Kept
    } else {
        CharKind::Coded
    }
}

/// The first character of a pair that Mermaid decodes again ("ﬂ°", "¶ß"), given its second.
fn first_of_pair(c: char) -> Option<char> {
    match c {
        '°' => Some('ﬂ'),
        'ß' => Some('¶'),
        _ => None,
    }
}

fn encode(s: &str, reference: &dyn Fn(u32) -> String) -> String {
    let mut out = String::new();
    let mut last: Option<char> = None;
    for c in s.chars() {
        let kind = kind_of(c);
        if kind == CharKind::Dropped {
            continue;
        }
        if first_of_pair(c).is_some() && first_of_pair(c) == last {
            out.push_str(&reference(0x2060));
        }
        match kind {
            CharKind::Kept => out.push(c),
            CharKind::Blanked => out.push(' '),
            _ => out.push_str(&reference(c as u32)),
        }
        last = Some(c);
    }
    out
}

fn js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// mermaid.ts HAZARD: a character Mermaid reads as syntax in its place.
fn hazard(chars: &[char], i: usize) -> bool {
    let next = chars.get(i + 1).copied();
    let prev = i.checked_sub(1).map(|p| chars[p]);
    match chars[i] {
        ':' => match next {
            None | Some(':') => true,
            Some(_) => chars[i + 1..].iter().take_while(|c| !js_space(**c)).any(|c| *c == '#'),
        },
        '\\' => matches!(next, Some('n' | 'N')),
        '%' => next == Some('%'),
        '<' => next.is_some_and(|c| letter(c) || matches!(c, '/' | '!' | '?')),
        '_' => !next.is_some_and(letter_or_number) || !prev.is_some_and(letter_or_number),
        _ => false,
    }
}

fn code(s: &str, reference: &dyn Fn(u32) -> String) -> String {
    let encoded = encode(s, reference);
    let marked = encoded.replace("marker-end=\"", &format!("marker-end={}\"", reference(0x2060)));
    let chars: Vec<char> = marked.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if hazard(&chars, i) {
            out.push_str(&reference(c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

fn esc(s: &str, quoted: bool) -> String {
    let plain = code(s, &|n| format!("#{n};"));
    let out = if quoted { plain.replace('"', "#34;") } else { plain };
    if out.trim().is_empty() {
        return "#32;".into();
    }
    static DIRECTION: OnceLock<regex::Regex> = OnceLock::new();
    static C4: OnceLock<regex::Regex> = OnceLock::new();
    let direction = DIRECTION.get_or_init(|| regex::Regex::new(r"(?i)(direction)\s+(LR|RL|TB|BT)").expect("regex"));
    let turned = direction.replace_all(&out, "${1}#32;${2}").into_owned();
    let opened = if turned.contains("[[") { open_brackets(&turned) } else { turned };
    if opened.contains("C4") {
        let c4 = C4.get_or_init(|| regex::Regex::new(r"C4(Container|Component|Dynamic|Deployment)").expect("regex"));
        c4.replace_all(&opened, "C#52;${1}").into_owned()
    } else {
        opened
    }
}

fn open_brackets(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c == '[' && chars.get(i + 1) == Some(&'[') {
            out.push_str("#91;");
        } else {
            out.push(c);
        }
    }
    out
}

fn title_code(title: &str) -> String {
    code(title, &|n| format!("ﬂ°°{n}¶ß")).replace('<', "ﬂ°°60¶ß")
}

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
