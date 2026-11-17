//! SteerControl: serve-steer's attach, inject and release handover (potato-adoption
//! formal-verify block, PB-11, PO-73). Two clients steer one wish through the daemon. A
//! client attaches, injects interjections, releases, or dies; the daemon delivers queued
//! interjections and reclaims a dead client's attachment.

use crate::checker::{Model, Rule};
use crate::statechart::{Vars, View};

pub const COVERED: &[&str] = &["src/service/steer.rs", "src/service/protocol.rs"];

pub const LEAVES_OUT: &[&str] = &[
    "More than one wish and more than two clients.",
    "The transport: a request either arrives whole or not at all.",
    "What an interjection says; only that it arrives.",
    "At most two interjections in a run.",
];

pub const IDENTIFIERS: &[&str] = &[
    "attached", "believes1", "believes2", "alive1", "alive2", "queued", "injected", "delivered",
    "Attach", "Inject", "Release", "Die", "Deliver", "Reclaim",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Correct,
    NoAttachedElsewhereCheck,
    DuplicateFirstOnDelivery,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct State {
    pub attached: Option<usize>,
    pub believes: [bool; 2],
    pub alive: [bool; 2],
    pub queued: Vec<u8>,
    pub injected: u8,
    pub delivered: Vec<u8>,
}

pub struct SteerControl {
    pub variant: Variant,
}

const INTERJECTIONS: u8 = 2;

impl Model for SteerControl {
    type State = State;

    fn name(&self) -> &'static str {
        match self.variant {
            Variant::Correct => "SteerControl",
            Variant::NoAttachedElsewhereCheck => "SteerControlNoAttachedElsewhere",
            Variant::DuplicateFirstOnDelivery => "SteerControlDuplicateFirst",
        }
    }

    fn init(&self) -> Vec<State> {
        vec![State { attached: None, believes: [false; 2], alive: [true; 2], queued: vec![], injected: 0, delivered: vec![] }]
    }

    fn next(&self, s: &State) -> Vec<(&'static str, State)> {
        let mut out = Vec::new();
        for c in 0..2 {
            if !s.alive[c] {
                continue;
            }
            if !s.believes[c] {
                let free = s.attached.is_none();
                if free || self.variant == Variant::NoAttachedElsewhereCheck {
                    let mut t = s.clone();
                    t.attached = Some(c);
                    t.believes[c] = true;
                    out.push(("Attach", t));
                }
            } else {
                if s.attached == Some(c) && s.injected < INTERJECTIONS {
                    let mut t = s.clone();
                    t.injected += 1;
                    t.queued.push(t.injected);
                    out.push(("Inject", t));
                }
                let mut t = s.clone();
                t.believes[c] = false;
                if s.attached == Some(c) {
                    t.attached = None;
                }
                out.push(("Release", t));
            }
            let mut t = s.clone();
            t.alive[c] = false;
            out.push(("Die", t));
        }
        if !s.queued.is_empty() {
            let mut t = s.clone();
            let id = t.queued.remove(0);
            t.delivered.push(if self.variant == Variant::DuplicateFirstOnDelivery { 1 } else { id });
            out.push(("Deliver", t));
        }
        if let Some(c) = s.attached {
            if !s.alive[c] {
                let mut t = s.clone();
                t.attached = None;
                out.push(("Reclaim", t));
            }
        }
        out
    }

    fn rules(&self) -> Vec<Rule<State>> {
        vec![
            Rule {
                name: "OneSteeringClient",
                reader: "At most one live client believes it steers the wish.",
                holds: Box::new(|s| (0..2).filter(|&c| s.alive[c] && s.believes[c]).count() <= 1),
            },
            Rule {
                name: "NoInterjectionLost",
                reader: "Every interjection a client sends is delivered or still waiting.",
                holds: Box::new(preserved),
            },
        ]
    }

    fn vars(&self, s: &State) -> Vec<(String, String)> {
        let flag = |b: bool| if b { "TRUE" } else { "FALSE" }.to_string();
        vec![
            ("alive1".into(), flag(s.alive[0])),
            ("alive2".into(), flag(s.alive[1])),
            ("attached".into(), s.attached.map(|c| (c + 1).to_string()).unwrap_or_else(|| "0".into())),
            ("believes1".into(), flag(s.believes[0])),
            ("believes2".into(), flag(s.believes[1])),
            ("preserved".into(), flag(preserved(s))),
            ("injected".into(), s.injected.to_string()),
            ("queued".into(), s.queued.len().to_string()),
        ]
    }
}

fn preserved(s: &State) -> bool {
    s.delivered.iter().chain(&s.queued).copied().eq(1..=s.injected)
}

fn get<'v>(vars: &'v Vars, name: &str) -> &'v str {
    vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn label(vars: &Vars) -> String {
    let steering = (1..=2)
        .filter(|c| get(vars, &format!("alive{c}")) == "TRUE" && get(vars, &format!("believes{c}")) == "TRUE")
        .count();
    let waiting = get(vars, "queued") != "0";
    let lost = get(vars, "preserved") == "FALSE";
    let who = match (get(vars, "attached"), steering) {
        (_, 2) => "Two clients steer",
        ("0", _) => "Nobody steers",
        _ => "One client steers",
    };
    let mut text = who.to_string();
    if waiting {
        text.push_str(", messages waiting");
    }
    if lost {
        text.push_str(", a message lost");
    }
    text
}

fn step_label(action: &str, from: &Vars, to: &Vars) -> Option<String> {
    let text = match action {
        "Attach" if get(from, "attached") != "0" => "a second client takes over [while another steers]",
        "Attach" => "a client attaches [while a live client is free]",
        "Inject" => "the steering client sends a message [while it lives and has one to send]",
        "Release" if get(from, "attached") != get(to, "attached") => "the steering client lets go [while it lives]",
        "Release" => "a pushed-out client lets go",
        "Die" => "a client dies",
        "Deliver" if get(to, "queued") == "0" => "the daemon delivers a message [the last one waiting]",
        "Deliver" => "the daemon delivers a message [more still waiting]",
        "Reclaim" => "the daemon frees a dead client's wish [after the steering client died]",
        _ => action,
    };
    Some(text.to_string())
}

pub fn view() -> View<'static> {
    View {
        state: Some(Box::new(label)),
        step: Some(Box::new(step_label)),
        group: None,
        colors: Vec::new(),
        title: Some("Who steers the wish".into()),
    }
}
