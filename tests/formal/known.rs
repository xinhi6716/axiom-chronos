//! Known-answer models: Rust copies of upstream statechart corpus specs (DieHard, FirstRule,
//! Counter) and seeded random graphs whose answers a brute-force reference computes.

use crate::checker::{Model, Rule};

pub struct DieHard;

impl Model for DieHard {
    type State = (u8, u8);

    fn name(&self) -> &'static str {
        "DieHard"
    }

    fn init(&self) -> Vec<(u8, u8)> {
        vec![(0, 0)]
    }

    fn next(&self, &(big, small): &(u8, u8)) -> Vec<(&'static str, (u8, u8))> {
        let to_big = (big + small).min(5);
        let to_small = (big + small).min(3);
        vec![
            ("FillSmall", (big, 3)),
            ("FillBig", (5, small)),
            ("EmptySmall", (big, 0)),
            ("EmptyBig", (0, small)),
            ("SmallToBig", (to_big, small - (to_big - big))),
            ("BigToSmall", (big - (to_small - small), to_small)),
        ]
    }

    fn rules(&self) -> Vec<Rule<(u8, u8)>> {
        vec![
            Rule { name: "TypeOK", reader: "The jugs hold what they can.", holds: Box::new(|&(b, s)| b <= 5 && s <= 3) },
            Rule { name: "NotSolved", reader: "The big jug never holds 4 gallons.", holds: Box::new(|&(b, _)| b != 4) },
        ]
    }

    fn check_deadlock(&self) -> bool {
        true
    }

    fn vars(&self, &(big, small): &(u8, u8)) -> Vec<(String, String)> {
        vec![("big".into(), big.to_string()), ("small".into(), small.to_string())]
    }
}

pub type CounterRule = (&'static str, fn(&u32) -> bool);

/// x counts from 0 to `top` by one action; rules break on chosen values.
pub struct Counter {
    pub top: u32,
    pub action: &'static str,
    pub rules: Vec<CounterRule>,
    pub deadlock: bool,
}

impl Counter {
    pub fn first_rule() -> Counter {
        Counter {
            top: 3,
            action: "Next",
            rules: vec![("NotOne", |x| *x != 1), ("NotOneOrThree", |x| *x != 1 && *x != 3), ("AlsoNotOne", |x| *x != 1)],
            deadlock: true,
        }
    }
}

impl Model for Counter {
    type State = u32;

    fn name(&self) -> &'static str {
        "Counter"
    }

    fn init(&self) -> Vec<u32> {
        vec![0]
    }

    fn next(&self, x: &u32) -> Vec<(&'static str, u32)> {
        if *x < self.top {
            vec![(self.action, x + 1)]
        } else {
            Vec::new()
        }
    }

    fn rules(&self) -> Vec<Rule<u32>> {
        self.rules
            .iter()
            .map(|&(name, f)| Rule { name, reader: "", holds: Box::new(f) })
            .collect()
    }

    fn check_deadlock(&self) -> bool {
        self.deadlock
    }

    fn vars(&self, x: &u32) -> Vec<(String, String)> {
        vec![("x".into(), x.to_string())]
    }
}

/// A seeded random directed graph over `n` nodes; rule "Safe" breaks on the `bad` nodes.
pub struct RandomGraph {
    pub n: usize,
    pub edges: Vec<(usize, usize)>,
    pub bad: Vec<usize>,
}

pub struct Lcg(pub u64);

impl Lcg {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n as u64) as usize
    }
}

impl RandomGraph {
    pub fn seeded(seed: u64) -> RandomGraph {
        let mut rng = Lcg(seed);
        let n = 2 + rng.below(30);
        let m = rng.below(n * 3);
        let edges = (0..m).map(|_| (rng.below(n), rng.below(n))).collect();
        let bad = (0..rng.below(3)).map(|_| rng.below(n)).collect();
        RandomGraph { n, edges, bad }
    }

    /// Breadth-first distances from node 0 by repeated relaxation, independent of the checker.
    pub fn reference_distance(&self) -> Option<usize> {
        let mut dist = vec![usize::MAX; self.n];
        dist[0] = 0;
        for _ in 0..self.n {
            for &(a, b) in &self.edges {
                if dist[a] != usize::MAX && dist[a] + 1 < dist[b] {
                    dist[b] = dist[a] + 1;
                }
            }
        }
        self.bad.iter().map(|&b| dist[b]).filter(|&d| d != usize::MAX).min()
    }

    pub fn reachable(&self) -> usize {
        let mut seen = vec![false; self.n];
        seen[0] = true;
        let mut stack = vec![0];
        while let Some(a) = stack.pop() {
            for &(x, y) in &self.edges {
                if x == a && !seen[y] {
                    seen[y] = true;
                    stack.push(y);
                }
            }
        }
        seen.iter().filter(|s| **s).count()
    }
}

impl Model for RandomGraph {
    type State = usize;

    fn name(&self) -> &'static str {
        "RandomGraph"
    }

    fn init(&self) -> Vec<usize> {
        vec![0]
    }

    fn next(&self, a: &usize) -> Vec<(&'static str, usize)> {
        self.edges.iter().filter(|(x, _)| x == a).map(|&(_, y)| ("Go", y)).collect()
    }

    fn rules(&self) -> Vec<Rule<usize>> {
        let bad = self.bad.clone();
        vec![Rule { name: "Safe", reader: "", holds: Box::new(move |a| !bad.contains(a)) }]
    }

    fn vars(&self, a: &usize) -> Vec<(String, String)> {
        vec![("node".into(), a.to_string())]
    }
}
