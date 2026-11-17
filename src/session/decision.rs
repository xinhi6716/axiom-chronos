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
    _store: &Path, _repo: &Path, _id: &str,
    _select: impl Fn(&UnitAttrs) -> Vec<pstack::Selected>, _skill: impl Fn(&str) -> Res<String>,
) -> Res<String> {
    Err(Failure::new("not_implemented", "decision packet skill composition"))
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
        let (_, goal) = wish_record(store)?;
        let extras = super::recall::collect(store, repo, &goal.wish)?;
        let selected = pstack::select(&UnitAttrs {
            risk: Vec::new(),
            area: None,
            scope: Vec::new(),
            mode: goal.mode.unwrap_or_else(|| "decision".into()),
            role: "core".into(),
            unattended: true,
        });
        let leaves: Vec<_> = selected
            .iter()
            .map(|s| (s.skill.as_str(), s.text.as_str()))
            .collect();
        let packet = packet_for_session_with(store, &id, &extras, &leaves)?;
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
