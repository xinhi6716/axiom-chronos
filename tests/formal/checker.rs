//! Explicit-state model checker (PB-8): breadth-first search over every reachable state,
//! invariants checked in each state, and the shortest path to the first state that breaks
//! each rule. The full state graph is kept so that the statechart can be drawn from it.

use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;

/// A rule the reader agrees to, with the sentence the reader would say.
pub struct Rule<S> {
    pub name: &'static str,
    pub reader: &'static str,
    pub holds: Box<dyn Fn(&S) -> bool>,
}

pub trait Model {
    type State: Clone + Eq + Hash + Debug;
    fn name(&self) -> &'static str;
    fn init(&self) -> Vec<Self::State>;
    /// Every step out of `state`, each with the name of the action that takes it.
    fn next(&self, state: &Self::State) -> Vec<(&'static str, Self::State)>;
    fn rules(&self) -> Vec<Rule<Self::State>>;
    /// When true, a state with no step out breaks the deadlock rule.
    fn check_deadlock(&self) -> bool {
        false
    }
    /// The state's variables as (name, value) pairs, values written as TLA+ would print them.
    fn vars(&self, state: &Self::State) -> Vec<(String, String)>;
}

pub const NO_DEADLOCK: &str = "NoDeadlock";
pub const CHECK_DEADLOCK: &str = "CHECK_DEADLOCK";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub from: usize,
    pub to: usize,
    pub action: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trace {
    pub rule: String,
    pub start: usize,
    /// Each step as (action, state reached).
    pub steps: Vec<(String, usize)>,
}

#[derive(Debug)]
pub struct Outcome<S> {
    /// States in the order the search found them.
    pub states: Vec<S>,
    pub starts: Vec<usize>,
    pub steps: Vec<Step>,
    /// Rule names in the order they are checked: the invariants, then the deadlock rule.
    pub rules: Vec<String>,
    /// The deadlock rule's name when the model checks for deadlock.
    pub deadlock_rule: Option<String>,
    /// For each state, the rules it breaks.
    pub breaks: Vec<Vec<String>>,
    /// The shortest path to each broken rule, in the order the search found them.
    pub counterexamples: Vec<Trace>,
}

impl<S> Outcome<S> {
    pub fn holds(&self, rule: &str) -> bool {
        self.rules.iter().any(|r| r == rule) && self.counterexample(rule).is_none()
    }

    pub fn counterexample(&self, rule: &str) -> Option<&Trace> {
        self.counterexamples.iter().find(|t| t.rule == rule)
    }

    pub fn actions(&self, rule: &str) -> Vec<String> {
        self.counterexample(rule)
            .map(|t| t.steps.iter().map(|(a, _)| a.clone()).collect())
            .unwrap_or_default()
    }

    pub fn broken(&self) -> Vec<&str> {
        self.counterexamples.iter().map(|t| t.rule.as_str()).collect()
    }
}

/// The name the deadlock rule takes: NoDeadlock, or CHECK_DEADLOCK when a rule already has that name.
pub fn deadlock_name(names: &[&str]) -> String {
    if !names.contains(&NO_DEADLOCK) { return NO_DEADLOCK.into(); }
    let mut name = CHECK_DEADLOCK.to_owned();
    while names.contains(&name.as_str()) { name.push('_'); }
    name
}

pub fn check<M: Model>(model: &M) -> Outcome<M::State> {
    let rules = model.rules();
    let names: Vec<&str> = rules.iter().map(|r| r.name).collect();
    assert!(names.iter().collect::<std::collections::HashSet<_>>().len() == names.len(), "duplicate invariant name");
    let deadlock = model.check_deadlock().then(|| deadlock_name(&names));
    let mut out = Outcome {
        states: Vec::new(),
        starts: Vec::new(),
        steps: Vec::new(),
        rules: names.iter().map(|n| n.to_string()).chain(deadlock.clone()).collect(),
        deadlock_rule: deadlock.clone(),
        breaks: Vec::new(),
        counterexamples: Vec::new(),
    };
    let mut index: HashMap<M::State, usize> = HashMap::new();
    let mut parent: Vec<Option<(usize, String)>> = Vec::new();
    for s in model.init() {
        if !index.contains_key(&s) {
            index.insert(s.clone(), out.states.len());
            out.starts.push(out.states.len());
            out.states.push(s);
            parent.push(None);
        }
    }
    let mut at = 0;
    while at < out.states.len() {
        let state = out.states[at].clone();
        let mut broken: Vec<String> = rules.iter().filter(|r| !(r.holds)(&state)).map(|r| r.name.to_string()).collect();
        let next = model.next(&state);
        let mut seen: Vec<(usize, &str)> = Vec::new();
        for (action, to) in next {
            let target = match index.get(&to) {
                Some(&i) => i,
                None => {
                    let i = out.states.len();
                    index.insert(to.clone(), i);
                    out.states.push(to);
                    parent.push(Some((at, action.to_string())));
                    i
                }
            };
            if !seen.contains(&(target, action)) {
                seen.push((target, action));
                out.steps.push(Step { from: at, to: target, action: action.to_string() });
            }
        }
        if seen.is_empty() {
            if let Some(name) = &deadlock {
                broken.push(name.clone());
            }
        }
        for rule in &broken {
            if out.counterexample(rule).is_none() {
                out.counterexamples.push(trace(rule, at, &parent));
            }
        }
        out.breaks.push(broken);
        at += 1;
    }
    out
}

fn trace(rule: &str, end: usize, parent: &[Option<(usize, String)>]) -> Trace {
    let mut steps = Vec::new();
    let mut at = end;
    while let Some((from, action)) = &parent[at] {
        steps.push((action.clone(), at));
        at = *from;
    }
    steps.reverse();
    Trace { rule: rule.to_string(), start: at, steps }
}
