use super::{esc, ChartState, ChartStep};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Node {
    Start,
    State(usize),
    Parent(usize),
}

impl Node {
    fn id(self) -> String {
        match self {
            Self::Start => "[*]".into(),
            Self::State(index) => format!("s{index}"),
            Self::Parent(index) => format!("p{index}"),
        }
    }
}

struct Arrow {
    from: Node,
    to: Node,
    label: Option<String>,
}

impl Arrow {
    fn line(&self, indent: &str) -> String {
        let label = self.label.as_ref().map_or_else(String::new, |s| format!(": {}", esc(s, false)));
        format!("{indent}{} --> {}{label}", self.from.id(), self.to.id())
    }
}

struct Parent {
    name: String,
    children: Vec<usize>,
    starts: Vec<Arrow>,
}

pub(super) struct Layout {
    membership: Vec<Option<usize>>,
    parents: Vec<Parent>,
    arrows: Vec<Arrow>,
    step_count: usize,
}

impl Layout {
    pub(super) fn new(states: &[ChartState], steps: &[ChartStep]) -> Self {
        let mut parents = Vec::<Parent>::new();
        let mut by_name = BTreeMap::new();
        let mut membership = Vec::new();
        let mut arrows = Vec::new();
        for (child, state) in states.iter().enumerate() {
            membership.push(state.parent.as_ref().map(|name| {
                let index = *by_name.entry(name).or_insert_with(|| {
                    parents.push(Parent { name: name.clone(), children: Vec::new(), starts: Vec::new() });
                    parents.len() - 1
                });
                parents[index].children.push(child);
                index
            }));
            if state.start {
                arrows.push(Arrow { from: Node::Start, to: Node::State(child), label: None });
            }
        }

        let mut exits = BTreeMap::<_, BTreeSet<_>>::new();
        for step in steps {
            if let Some(parent) = membership[step.from].filter(|p| Some(*p) != membership[step.to]) {
                exits.entry((parent, step.to, step.label.as_str())).or_default().insert(step.from);
            }
        }
        let mut shared = BTreeSet::new();
        let mut merged: Vec<Arrow> = Vec::new();
        let mut positions = BTreeMap::new();
        for step in steps {
            let exit = membership[step.from].map(|parent| (parent, step.to, step.label.as_str()));
            let from = match exit.filter(|key| {
                exits.get(key).is_some_and(|from| from.len() > 1 && from.len() == parents[key.0].children.len())
            }) {
                Some(key) if shared.insert(key) => Node::Parent(key.0),
                Some(_) => continue,
                None => Node::State(step.from),
            };
            let to = Node::State(step.to);
            let position = *positions.entry((from, to)).or_insert_with(|| {
                merged.push(Arrow { from, to, label: None });
                merged.len() - 1
            });
            let label = merged[position].label.get_or_insert_with(String::new);
            if !label.is_empty() {
                label.push_str(" or ");
            }
            label.push_str(&step.label);
        }
        let step_count = merged.len();
        arrows.extend(merged);

        for (index, parent) in parents.iter_mut().enumerate() {
            let incoming: Vec<_> = arrows.iter().enumerate().filter_map(|(i, arrow)| {
                let Node::State(child) = arrow.to else { return None };
                let from_inside = matches!(arrow.from, Node::State(source) if membership[source] == Some(index));
                (membership[child] == Some(index) && !from_inside).then_some(i)
            }).collect();
            let Some(&first) = incoming.first() else { continue };
            let origin = arrows[first].from;
            if incoming.iter().any(|&i| arrows[i].from != origin) {
                continue;
            }
            for &i in incoming.iter().rev() {
                let edge = arrows.remove(i);
                let mut marker = Arrow { from: Node::Start, to: edge.to, label: edge.label };
                if i == first {
                    let label = if incoming.len() == 1 { marker.label.take() } else { None };
                    arrows.insert(first, Arrow { from: origin, to: Node::Parent(index), label });
                }
                parent.starts.push(marker);
            }
            parent.starts.reverse();
        }
        Self { membership, parents, arrows, step_count }
    }

    pub(super) fn step_count(&self) -> usize {
        self.step_count
    }

    fn scope(&self, arrow: &Arrow) -> Option<usize> {
        match (arrow.from, arrow.to) {
            (Node::State(from), Node::State(to)) if self.membership[from] == self.membership[to] => self.membership[from],
            _ => None,
        }
    }

    pub(super) fn lines(&self, states: &[String]) -> Vec<String> {
        let mut lines = Vec::new();
        for (index, state) in states.iter().enumerate() {
            let Some(parent_index) = self.membership[index] else {
                lines.push(format!("  {state}"));
                continue;
            };
            let parent = &self.parents[parent_index];
            if parent.children[0] != index {
                continue;
            }
            lines.push(format!("  state \"{}\" as p{parent_index} {{", esc(&parent.name, true)));
            lines.extend(parent.children.iter().map(|&child| format!("    {}", states[child])));
            lines.extend(parent.starts.iter().map(|edge| edge.line("    ")));
            lines.extend(self.arrows.iter().filter(|edge| self.scope(edge) == Some(parent_index)).map(|edge| edge.line("    ")));
            lines.push("  }".into());
        }
        lines.extend(self.arrows.iter().filter(|edge| self.scope(edge).is_none()).map(|edge| edge.line("  ")));
        lines
    }
}
