use crate::{
    base::{self, Failure, Res},
    engine::pstack::{self, UnitAttrs},
    hook::context::DEFAULT_HANDOFF_TOKENS,
    orch::{
        hooks::SupervisorCtl,
        packet::{packet_for_session_with, wish_record},
    },
};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    MalformedCall,
    ValidCall,
    McpTimeout,
    Context(u64),
    Recorded,
    Exited,
}

pub trait CoreSession {
    fn next(&mut self) -> Res<Signal>;
    fn close(self) -> Res<()>;
}

pub fn prepare_packet(
    store: &Path,
    repo: &Path,
    id: &str,
    select: impl Fn(&UnitAttrs) -> Vec<pstack::Selected>,
    skill: impl Fn(&str) -> Res<String>,
) -> Res<String> {
    let (_, goal) = wish_record(store)?;
    let mut extras = super::recall::collect(store, repo, &goal.wish)?;
    if goal.other.get("playbook").and_then(|v| v.as_str()) == Some("figure-it-out") {
        extras.design = match (skill("poteto-mode"), skill("figure-it-out")) {
            (Ok(poteto), Ok(figure)) => {
                let section = poteto
                    .lines()
                    .skip_while(|l| l.trim_end() != "## Principles")
                    .skip(1)
                    .take_while(|l| !l.starts_with("## "))
                    .collect::<Vec<_>>()
                    .join("\n");
                let headings = figure
                    .lines()
                    .filter(|l| l.starts_with("## Phase "))
                    .collect::<Vec<_>>()
                    .join("\n");
                if section.trim().is_empty() || headings.is_empty() {
                    return Err(Failure::new(
                        "invalid_skill",
                        "missing Principles or FigureItOut phases",
                    ));
                }
                let section = format!("## Principles\n{}\n", section.trim_end());
                Some(format!(
                    "principles_read: {}\n{section}{headings}\n",
                    crate::seams::sha256_hex(section.as_bytes())
                ))
            }
            (Err(e), _) | (_, Err(e)) if e.kind == "unknown_skill" => {
                Some("DESIGN: skills unavailable (poteto-mode, figure-it-out)\n".into())
            }
            (Err(e), _) | (_, Err(e)) => return Err(e),
        };
    }
    let selected = select(&UnitAttrs {
        risk: Vec::new(),
        area: None,
        scope: Vec::new(),
        mode: goal.mode.unwrap_or_else(|| "decision".into()),
        role: "core".into(),
        unattended: true,
    });
    let mut steer = std::collections::BTreeMap::new();
    for e in crate::orch::events::read_events(store, 0)?
        .into_iter()
        .filter(|e| e.kind == "interjection_applied")
    {
        for name in e.data["principles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
        {
            let leaf = format!("principle-{}", name.strip_prefix("principle-").unwrap_or(name));
            if !steer.contains_key(&leaf) {
                let text = skill(&leaf)?;
                steer.insert(leaf, text);
            }
        }
    }
    let leaves = steer
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .chain(selected.iter().map(|s| (s.skill.as_str(), s.text.as_str())))
        .collect::<Vec<_>>();
    packet_for_session_with(store, id, &extras, &leaves)
}

pub fn run_pending<S: CoreSession>(
    ctl: &dyn SupervisorCtl,
    store: &Path,
    repo: &Path,
    mut pending: impl FnMut() -> Res<bool>,
    mut open: impl FnMut(&str, &str) -> Res<S>,
) -> Res<()> {
    ctl.start(store, repo)?;
    while pending()? {
        let id = base::unique();
        let packet = prepare_packet(store, repo, &id, pstack::select, pstack::skill)?;
        let mut session = open(&id, &packet)?;
        let mut malformed = false;
        let outcome = loop {
            match session.next() {
                Ok(Signal::Recorded) => break Ok(true),
                Ok(Signal::McpTimeout) => break Ok(false),
                Ok(Signal::Context(tokens)) if tokens > DEFAULT_HANDOFF_TOKENS => break Ok(false),
                Ok(Signal::MalformedCall) if malformed => break Ok(false),
                Ok(Signal::MalformedCall) => malformed = true,
                Ok(Signal::ValidCall) => malformed = false,
                Ok(Signal::Context(_)) => (),
                Ok(Signal::Exited) => {
                    break Err(Failure::new(
                        "decision_interrupted",
                        "core exited before recording its decision",
                    ))
                }
                Err(error) => break Err(error),
            }
        };
        let closed = session.close();
        if outcome? {
            return closed;
        }
        closed?;
    }
    Ok(())
}
