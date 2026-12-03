use super::{
    derive_unit_state, events, evidence, overlaps, parse_brief, parse_map, read_claims, read_units,
    standing_unit, Brief, Map, Module, Unit,
};
use crate::{
    base::{Failure, Res},
    codex::routing::{parse_effort, Effort},
};
use serde::Serialize;
use serde_json::json;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet, VecDeque},
    fs,
    path::Path,
    sync::OnceLock,
};

type PauseQuery = fn(&Path) -> Res<Option<String>>;
type CheckpointQuery = fn(&Path, Option<&str>) -> Res<bool>;

pub(crate) struct SchedulePorts {
    pub pause: PauseQuery,
    pub checkpoint_required: CheckpointQuery,
}

static PORTS: OnceLock<SchedulePorts> = OnceLock::new();

pub(crate) fn install_ports(ports: SchedulePorts) {
    assert!(PORTS.set(ports).is_ok(), "scheduler ports already installed");
}

pub(super) fn pause_state(store: &Path) -> Res<Option<String>> {
    if let Some(ports) = PORTS.get() {
        return (ports.pause)(store);
    }
    if events::read_events(store, 0)?.iter().any(|event| {
        event.kind == "interjection_classified" && event.data["kind"] == "pause_batch"
    }) {
        return Err(Failure::new("seam_not_installed", "scheduler pause query is unavailable"));
    }
    Ok(None)
}

pub(super) fn checkpoint_required(store: &Path, map: Option<&str>) -> Res<bool> {
    if let Some(ports) = PORTS.get() {
        return (ports.checkpoint_required)(store, map);
    }
    match fs::symlink_metadata(store.join("goal.json")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Failure::new("io", error.to_string())),
        Ok(_) => Err(Failure::new("seam_not_installed", "scheduler checkpoint query is unavailable")),
    }
}

struct Node {
    unit: Unit,
    brief: Option<Brief>,
    module: Option<usize>,
    phase: Phase,
    risk: usize,
    race: Option<RaceOffer>,
    brief_error: Option<Failure>,
}

fn read_brief(unit: &Unit) -> Res<(Brief, String)> {
    let text = fs::read_to_string(&unit.brief).map_err(|error| {
        Failure::new("brief_unreadable", format!("brief {}: {error}", unit.brief))
    })?;
    let brief = parse_brief(&text).map_err(|error| {
        Failure::new("brief_invalid", format!("brief {}: {error}", unit.brief))
    })?;
    Ok((brief, text))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RaceRule {
    FirstPass,
    RankAll,
    BestOf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RaceArm {
    pub model: String,
    pub effort: Effort,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RaceOffer {
    pub unit: String,
    pub rule: RaceRule,
    pub arms: Vec<RaceArm>,
    pub brief_sha256: String,
}

pub(super) fn race_offer(unit: &str, text: &str) -> Res<Option<RaceOffer>> {
    let invalid = |message| Failure::new("race_invalid", format!("unit {unit} RACE: {message}"));
    let mut declaration = None;
    let mut arms = Vec::new();
    let lines = text.lines().skip_while(|line| !field(line, "GOAL"))
        .take_while(|line| !field(line, "CONTEXT"));
    for line in lines {
        if field(line, "RACE") {
            if declaration.is_some() {
                return Err(invalid("duplicate declaration"));
            }
            let mut words = line.split_whitespace().skip(1);
            let rule = match words.next() {
                Some("first_pass") => RaceRule::FirstPass,
                Some("rank_all") => RaceRule::RankAll,
                Some("best_of") => RaceRule::BestOf,
                _ => return Err(invalid("expected first_pass, rank_all or best_of")),
            };
            let count = words.next().and_then(|word| word.parse::<usize>().ok())
                .filter(|&count| count > 0 && words.next().is_none())
                .ok_or_else(|| invalid("expected one positive arm count"))?;
            declaration = Some((rule, count));
        } else if field(line, "RACE_ARM") {
            let mut words = line.split_whitespace().skip(1);
            let model = words.next().filter(|word| word.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b)))
                .ok_or_else(|| invalid("each RACE_ARM needs a model"))?;
            let effort = words.next().and_then(|word| parse_effort(word).ok())
                .filter(|_| words.next().is_none())
                .ok_or_else(|| invalid("each RACE_ARM needs a model and effort"))?;
            arms.push(RaceArm { model: model.into(), effort });
        }
    }
    match declaration {
        Some((rule, count)) if count == arms.len() => Ok(Some(RaceOffer {
            unit: unit.into(), rule, arms,
            brief_sha256: crate::seams::sha256_hex(text.as_bytes()),
        })),
        Some(_) => Err(invalid("declare one RACE_ARM per arm")),
        None if arms.is_empty() => Ok(None),
        None => Err(invalid("RACE_ARM requires a race declaration")),
    }
}

pub(crate) fn owned_path_overlap(a: &str, b: &str) -> bool {
    fn prefix(path: &str) -> (String, bool) {
        let path = path.replace('\\', "/");
        let path = path.trim_start_matches("./");
        let split = path.find(['*', '?']);
        (
            path[..split.unwrap_or(path.len())]
                .trim_end_matches('/')
                .into(),
            split.is_some(),
        )
    }
    let (a, a_glob) = prefix(a);
    let (b, b_glob) = prefix(b);
    a.is_empty()
        || b.is_empty()
        || a == b
        || ((a_glob || b_glob) && (a.starts_with(&b) || b.starts_with(&a)))
        || a.strip_prefix(&b).is_some_and(|tail| tail.starts_with('/'))
        || b.strip_prefix(&a).is_some_and(|tail| tail.starts_with('/'))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Scaffold,
    Remove,
    Build,
    Cleanup,
}

impl Phase {
    fn from_brief(brief: Option<&Brief>, track: &str) -> Self {
        if track == "scaffold" {
            return Self::Scaffold;
        }
        match brief.and_then(super::unit_kind) {
            Some("scaffold") => Self::Scaffold,
            Some("remove") => Self::Remove,
            Some("cleanup") => Self::Cleanup,
            _ => Self::Build,
        }
    }
}

fn field(line: &str, name: &str) -> bool {
    line.strip_prefix(name)
        .is_some_and(|tail| tail.is_empty() || tail.starts_with(char::is_whitespace))
}

struct Input {
    id: String,
    target: Option<usize>,
    require_accept: bool,
}

#[derive(Default)]
struct Prerequisites {
    inputs: Vec<Input>,
    empty_modules: Vec<usize>,
}

impl Input {
    fn satisfied(&self, verified: &[bool], accepted: &[bool]) -> bool {
        self.target.is_some_and(|target| {
            if self.require_accept {
                accepted[target]
            } else {
                verified[target]
            }
        })
    }
}

struct Dag {
    map: Option<Map>,
    nodes: Vec<Node>,
    ids: HashMap<String, usize>,
    tracks: HashMap<String, Vec<usize>>,
    standing: Vec<Option<usize>>,
}

pub(super) fn scaffold(map: Option<&Map>, track: &str) -> bool {
    match map.and_then(|map| map.module_kind(track)) {
        Some(kind) => kind == "scaffold",
        None => track == "scaffold" && map.is_none_or(|map| {
            !map.modules.iter().any(|m| m.kind.as_deref() == Some("scaffold"))
        }),
    }
}

pub(super) fn checkpoint_error() -> Failure {
    Failure::new("checkpoint_required", "the requested design checkpoint needs sign-off on the current modules.md before implementation")
}

pub(super) fn load_map(store: &Path) -> Res<(Option<Map>, Option<String>)> {
    #[cfg(test)]
    super::evidence::read_count::map();
    match crate::base::read_view::read_to_string(store.join("modules.md")) {
        Ok(text) => Ok((Some(parse_map(&text).map_err(|e| Failure::new("invalid_argument", e))?), Some(text))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, None)),
        Err(e) => Err(Failure::new("io", e.to_string())),
    }
}

impl Dag {
    fn load(store: &Path) -> Res<Self> {
        Ok(Self::with_units(read_units(store)?, load_map(store)?.0))
    }

    fn with_units(units: Vec<Unit>, map: Option<Map>) -> Self {
        let module_indices: HashMap<_, _> = map
            .iter()
            .flat_map(|m| &m.modules)
            .enumerate()
            .map(|(i, m)| (m.id.as_str(), i))
            .collect();
        let ids: HashMap<_, _> = units
            .iter()
            .enumerate()
            .map(|(i, u)| (u.id.clone(), i))
            .collect();
        let standing = units
            .iter()
            .map(|u| standing_unit(&units, u).map(|u| ids[&u.id]))
            .collect();
        let mut tracks = HashMap::<String, Vec<usize>>::new();
        let mut nodes = Vec::with_capacity(units.len());
        for (i, unit) in units.into_iter().enumerate() {
            tracks.entry(unit.track.clone()).or_default().push(i);
            let module = module_indices.get(unit.track.as_str()).copied();
            let (brief, race, brief_error) = if unit.brief.is_empty() || unit.superseded_by().is_some() {
                (None, None, None)
            } else {
                match read_brief(&unit) {
                    Ok((brief, text)) => match race_offer(&unit.id, &text) {
                        Ok(race) => (Some(brief), race, None),
                        Err(error) => (Some(brief), None, Some(error)),
                    },
                    Err(error) => (None, None, Some(error)),
                }
            };
            let phase = if scaffold(map.as_ref(), &unit.track) {
                Phase::Scaffold
            } else {
                Phase::from_brief(brief.as_ref(), &unit.track)
            };
            let map_module = map.as_ref().zip(module).map(|(m, i)| &m.modules[i]);
            let risk = risk(&unit.id, map_module, brief.as_ref());
            nodes.push(Node {
                unit,
                brief,
                module,
                phase,
                risk,
                race,
                brief_error,
            });
        }
        Self {
            map,
            nodes,
            ids,
            tracks,
            standing,
        }
    }

    fn prerequisites(&self, index: usize) -> Prerequisites {
        let node = &self.nodes[index];
        let mut result = Prerequisites::default();
        let mut seen = HashSet::new();
        let mut covered = HashSet::new();
        let mut add = |id: &str, legacy: bool| {
            let target = self.ids.get(id).and_then(|&i| self.standing[i]);
            let require_accept =
                legacy || target.is_some_and(|i| self.nodes[i].phase == Phase::Scaffold);
            let id = target.map_or(id, |i| self.nodes[i].unit.id.as_str());
            if seen.insert(id.to_owned()) {
                result.inputs.push(Input {
                    id: id.into(),
                    target,
                    require_accept,
                });
            } else if require_accept {
                if let Some(input) = result.inputs.iter_mut().find(|input| input.id == id) {
                    input.require_accept = true;
                }
            }
        };
        if let Some(brief) = &node.brief {
            for dep in &brief.depends {
                if let Some(&i) = self.ids.get(dep) {
                    covered.insert(self.nodes[i].unit.track.as_str());
                }
                add(dep, false);
            }
        }
        if let (Some(map), Some(module)) = (&self.map, node.module) {
            for dep in &map.modules[module].depends {
                if covered.contains(dep.as_str()) {
                    continue;
                }
                if let Some(indices) = self.tracks.get(dep) {
                    for &i in indices {
                        add(&self.nodes[i].unit.id, true);
                    }
                } else if let Some(i) = map.modules.iter().position(|m| &m.id == dep) {
                    result.empty_modules.push(i);
                }
            }
        }
        if let Some(brief) = &node.brief {
            for other in &self.nodes {
                if other.phase >= node.phase
                    || !matches!(
                        (other.phase, node.phase),
                        (Phase::Remove, Phase::Build | Phase::Cleanup)
                            | (Phase::Build, Phase::Cleanup)
                    )
                {
                    continue;
                }
                if other
                    .brief
                    .as_ref()
                    .is_some_and(|b| overlaps(&b.scope, &brief.scope))
                {
                    add(&other.unit.id, false);
                }
            }
        }
        result
    }

    fn input_state(&self, store: &Path, index: usize, rows: &[super::Evidence]) -> (bool, bool) {
        let node = &self.nodes[index];
        let known = self.map.is_none() || node.module.is_some();
        let eligible = known && node.brief.is_some() && node.brief_error.is_none();
        let verified = eligible && derive_unit_state(store, &node.unit.id, rows, false) == "verified";
        let accepted = eligible && derive_unit_state(store, &node.unit.id, rows, node.module.is_some()) == "verified";
        (verified, accepted)
    }
}

fn critical_paths(pending: &[bool], edges: &[Prerequisites]) -> Vec<usize> {
    let mut outstanding = vec![0; edges.len()];
    let mut upstream = vec![Vec::new(); edges.len()];
    for (i, deps) in edges.iter().enumerate().filter(|(i, _)| pending[*i]) {
        for target in deps
            .inputs
            .iter()
            .filter_map(|d| d.target)
            .filter(|i| pending[*i])
        {
            upstream[i].push(target);
            outstanding[target] += 1;
        }
    }
    let mut chain = vec![0; edges.len()];
    let mut leaves: VecDeque<_> = (0..edges.len())
        .filter(|&i| pending[i] && outstanding[i] == 0)
        .collect();
    while let Some(i) = leaves.pop_front() {
        for &parent in &upstream[i] {
            chain[parent] = chain[parent].max(chain[i] + 1);
            outstanding[parent] -= 1;
            if outstanding[parent] == 0 {
                leaves.push_back(parent);
            }
        }
    }
    chain
}

pub(crate) fn routed_risk<'a>(unit: &str, module: Option<&'a Module>, brief: Option<&'a Brief>) -> Option<&'a str> {
    let route = module.and_then(|m| {
        m.routing.iter().find(|r| r.key == unit)
            .or_else(|| m.routing.iter().find(|r| r.key == "default"))
    });
    route.map(|r| r.risk.as_str()).or_else(|| brief.and_then(|b| b.risk.as_deref()))
}

fn risk(unit: &str, module: Option<&Module>, brief: Option<&Brief>) -> usize {
    match routed_risk(unit, module, brief) {
        Some("novel") => 4,
        Some("prior_failure") => 3,
        Some("state_machine") => 2,
        Some("concurrency") => 1,
        _ => 0,
    }
}

pub fn ready_units(store: &Path, free: usize) -> Res<Vec<String>> {
    if free == 0 {
        return Ok(vec![]);
    }
    ready_units_with_states(store, free, &super::lifecycle::scheduler::states(store)?)
}

pub(super) fn ready_units_with_states(
    store: &Path,
    free: usize,
    states: &HashMap<String, String>,
) -> Res<Vec<String>> {
    let (map, text) = load_map(store)?;
    let required = checkpoint_required(store, text.as_deref())?;
    Ok(ready_offers_for_map(store, free, states, map, required, None)?.ready)
}

struct BriefRejection {
    unit: String,
    module: String,
    failure: Failure,
}

#[derive(Default)]
pub(super) struct Selection {
    pub ready: Vec<String>,
    pub races: Vec<RaceOffer>,
    pub waiting: Vec<super::lifecycle::Waiting>,
    pub blocked_modules: HashSet<String>,
    rejected: Vec<BriefRejection>,
}

impl Selection {
    pub(super) fn rejected_brief(&self, unit: &str) -> bool {
        self.rejected.iter().any(|rejection| rejection.unit == unit)
    }

    pub(super) fn record_rejections(&self, store: &Path, history: &[events::Event]) -> Res<()> {
        const KIND: &str = "unit_brief_rejected";
        for BriefRejection { unit, module, failure } in &self.rejected {
            if history.iter().any(|event| {
                event.kind == KIND
                    && event.unit.as_deref() == Some(unit)
                    && event.module.as_deref() == Some(module)
                    && event.data["reason"] == failure.kind
                    && event.data["detail"] == failure.message
            }) {
                continue;
            }
            events::append_event(store, KIND, Some(module), Some(unit),
                json!({"reason": failure.kind, "detail": failure.message}))?;
        }
        Ok(())
    }
}

pub(super) fn ready_offers_for_map(
    store: &Path,
    free: usize,
    states: &HashMap<String, String>,
    map: Option<Map>,
    checkpoint_required: bool,
    held: Option<&str>,
) -> Res<Selection> {
    let dag = Dag::with_units(read_units(store)?, map);
    let mut selection = Selection::default();
    for node in &dag.nodes {
        let Some(failure) = &node.brief_error else { continue };
        selection.rejected.push(BriefRejection {
            unit: node.unit.id.clone(),
            module: node.unit.track.clone(),
            failure: failure.clone(),
        });
        selection.waiting.push(super::lifecycle::Waiting {
            unit: node.unit.id.clone(),
            state: node.unit.state.clone(),
            next: failure.to_string(),
        });
    }
    for rejected in &selection.rejected {
        if dag.tracks[&rejected.module].iter().all(|&i| {
            let node = &dag.nodes[i];
            node.unit.superseded_by().is_some() || node.brief_error.is_some()
        }) {
            selection.blocked_modules.insert(rejected.module.clone());
        }
    }
    if free == 0 {
        return Ok(selection);
    }
    let claims = read_claims(store)?;
    let claimed: HashSet<_> = claims.iter().map(|c| c.unit.as_str()).collect();
    let mut scope: Vec<_> = claims.iter().map(|c| c.scope.as_slice()).collect();
    let mut verified = vec![false; dag.nodes.len()];
    let mut accepted = vec![false; dag.nodes.len()];
    let mut details = vec![None; dag.nodes.len()];
    let mut pending = vec![false; dag.nodes.len()];
    let mut runnable = vec![None; dag.nodes.len()];
    for (i, node) in dag.nodes.iter().enumerate() {
        if node.brief.is_none() || node.brief_error.is_some() || (dag.map.is_some() && node.module.is_none()) {
            continue;
        }
        let rows = evidence(store, &node.unit.id)?;
        let state = derive_unit_state(store, &node.unit.id, &rows, node.module.is_some());
        let running = claimed.contains(node.unit.id.as_str());
        if !running {
            (verified[i], accepted[i]) = dag.input_state(store, i, &rows);
        }
        if !accepted[i] {
            details[i] = Some(dependency_detail(node, &rows, &state));
        }
        pending[i] = !verified[i];
        if !running
            && node.unit.state != "verified"
            && matches!(state.as_str(), "pending" | "failed")
            && rows.iter().filter(|r| r.kind == "run").take(2).count() < 2
        {
            runnable[i] = Some(state);
        }
    }
    let edges: Vec<_> = (0..dag.nodes.len()).map(|i| dag.prerequisites(i)).collect();
    let chains = critical_paths(&pending, &edges);
    let mut order: Vec<_> = (0..dag.nodes.len()).filter(|&i| runnable[i].is_some()).collect();
    order.sort_unstable_by_key(|&i| {
        (
            Reverse(chains[i]),
            Reverse(dag.nodes[i].risk),
            dag.nodes[i].module.unwrap_or(usize::MAX),
            i,
        )
    });
    let mut remaining = free;
    for i in order {
        let deps = &edges[i];
        let node = &dag.nodes[i];
        let Some(brief) = &node.brief else {
            continue;
        };
        let slots = node.race.as_ref().map_or(1, |race| race.arms.len());
        let reason = if let Some(held) = held {
            format!("hold {held}")
        } else if checkpoint_required && !scaffold(dag.map.as_ref(), &node.unit.track) {
            "checkpoint_required".into()
        } else if states.get(&node.unit.track).is_some_and(|s| s == events::MODULE_RELEASED) {
            "module_released".into()
        } else {
            let missing = dag.unmet(deps, &verified, &accepted, &details);
            if !missing.is_empty() {
                format!("wait {}", missing.join(", "))
            } else if slots > remaining {
                "waiting for Codex slots".into()
            } else if scope.iter().any(|s| overlaps(s, &brief.scope)) {
                "busy".into()
            } else {
                scope.push(&brief.scope);
                selection.ready.push(node.unit.id.clone());
                selection.races.extend(node.race.clone());
                remaining -= slots;
                if remaining == 0 {
                    break;
                }
                continue;
            }
        };
        selection.waiting.push(super::lifecycle::Waiting {
            unit: node.unit.id.clone(),
            state: runnable[i].take().expect("only runnable nodes are selected"),
            next: reason,
        });
    }
    Ok(selection)
}

fn dependency_detail(node: &Node, rows: &[super::Evidence], state: &str) -> String {
    let next = super::lifecycle::next_step(rows, state, node.module.is_some());
    format!("{} ({state}; next {next})", node.unit.id)
}

impl Dag {
    fn unmet(
        &self,
        deps: &Prerequisites,
        verified: &[bool],
        accepted: &[bool],
        details: &[Option<String>],
    ) -> Vec<String> {
        let mut missing: Vec<_> = deps.inputs.iter()
            .filter(|input| !input.satisfied(verified, accepted))
            .map(|input| match input.target {
                Some(i) if input.require_accept => {
                    details[i].clone().unwrap_or_else(|| input.id.clone())
                }
                None if self.ids.contains_key(&input.id) => {
                    let unit = &self.nodes[self.ids[&input.id]].unit;
                    format!("{} ({}; replacement chain is broken)", unit.id, unit.state)
                }
                _ => input.id.clone(),
            })
            .collect();
        if let Some(map) = &self.map {
            missing.extend(deps.empty_modules.iter().map(|&i| {
                format!("{} (no units registered)", map.modules[i].id)
            }));
        }
        missing
    }
}

pub(super) fn ready_for_command(store: &Path, held: Option<&str>) -> Res<(Option<Map>, Selection)> {
    let (map, text) = load_map(store)?;
    let checkpoint = held.is_none() && checkpoint_required(store, text.as_deref())?;
    let states = super::lifecycle::scheduler::states(store)?;
    let selection = ready_offers_for_map(store, usize::MAX, &states, map.clone(), checkpoint, held)?;
    Ok((map, selection))
}

pub(super) fn missing_for_claim(
    store: &Path,
    unit: &Unit,
    units: &[Unit],
    claims: &[super::DiskClaim],
) -> Res<Vec<String>> {
    if super::lifecycle::scheduler::states(store)?.get(&unit.track)
        .is_some_and(|state| state == events::MODULE_RELEASED)
    {
        return Err(Failure::new("not_ready", format!("module {} is released; claim it before starting a unit", unit.track)));
    }
    let (map, text) = load_map(store)?;
    if !scaffold(map.as_ref(), &unit.track) && checkpoint_required(store, text.as_deref())? {
        return Err(checkpoint_error());
    }
    let dag = Dag::with_units(units.to_vec(), map);
    let index = dag.ids[&unit.id];
    if let Some(error) = &dag.nodes[index].brief_error {
        return Err(error.clone());
    }
    let deps = dag.prerequisites(index);
    let mut verified = vec![false; dag.nodes.len()];
    let mut accepted = vec![false; dag.nodes.len()];
    let mut details = vec![None; dag.nodes.len()];
    for input in &deps.inputs {
        let Some(target) = input.target else { continue };
        let rows = evidence(store, &input.id)?;
        if !claims.iter().any(|claim| claim.unit == input.id) {
            (verified[target], accepted[target]) = dag.input_state(store, target, &rows);
        }
        let node = &dag.nodes[target];
        if input.require_accept && node.brief_error.is_none() && !accepted[target] {
            let state = derive_unit_state(store, &node.unit.id, &rows, node.module.is_some());
            details[target] = Some(dependency_detail(node, &rows, &state));
        }
    }
    Ok(dag.unmet(&deps, &verified, &accepted, &details))
}

pub fn unit_inputs(store: &Path, unit: &str) -> Res<Vec<String>> {
    let dag = Dag::load(store)?;
    let i = *dag
        .ids
        .get(unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    if let Some(error) = &dag.nodes[i].brief_error {
        return Err(error.clone());
    }
    Ok(dag
        .prerequisites(i)
        .inputs
        .into_iter()
        .map(|input| input.id)
        .collect())
}
