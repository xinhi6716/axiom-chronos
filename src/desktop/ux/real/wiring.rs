//! Production desktop seam adapters. Service connections are made on demand.
pub(in crate::desktop) mod live;

use super::{
    approvals::EngineApprovals,
    background::ServiceBackground,
    dual_core::EventDualCore,
    extreme::CodexTurnPolicy,
    interjections::{EngineInterjections, ServiceTransport},
    modes::{LazyQuick, ModesEngine},
    sessions::ServiceSessions,
    storage::LedgerStorage,
    unit_actions::OrchUnitActions,
};
use crate::{
    base::Res,
    desktop::{
        data::{approval_outbox_for, interjection_outbox_for, unit_action_outbox_for},
        ux::Seams,
    },
    modes::runners::{ModelProvider, ModelRouter},
    service::{
        launcher::{ServiceLauncher, StartPath},
        Client, StartRequest,
    },
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) struct LazyStart(pub(super) PathBuf);
impl StartPath for LazyStart {
    fn start(&self, req: StartRequest) -> Res<String> {
        Client::connect(&self.0)?.start(req)
    }
}

fn production_background(home: &Path) -> Arc<dyn crate::desktop::ux::seams::BackgroundService> {
    Arc::new(ServiceBackground::new(home))
}

pub fn production(home: &Path, slots_home: &Path) -> Seams {
    let wish = Arc::new(ServiceLauncher {
        home: home.into(),
        start: Arc::new(LazyStart(home.into())),
    });
    let interjections = Arc::new(EngineInterjections::new(
        home.into(),
        Arc::new(ServiceTransport::new(home.into())),
    ));
    let approvals = Arc::new(EngineApprovals::new(home.into()));
    let unit_actions = Arc::new(OrchUnitActions::new(home.into()));
    Seams {
        dual_core: Some(Arc::new(EventDualCore::new(home.into()))),
        turn_policy: Some(Arc::new(CodexTurnPolicy::new(slots_home.into()))),
        interjections: Some(interjections.clone()),
        approvals: Some(approvals.clone()),
        approval_outbox: Some(approval_outbox_for(approvals)),
        interjection_outbox: Some(interjection_outbox_for(interjections)),
        unit_action_outbox: Some(unit_action_outbox_for(unit_actions.clone())),
        storage: Some(Arc::new(LedgerStorage::new(home))),
        background: Some(production_background(home)),
        modes: Some(Arc::new(ModesEngine::new(
            home,
            Arc::new(ModelProvider::new(home.into())),
            Arc::new(ModelRouter::new(home.into())),
            wish,
            Arc::new(LazyQuick { home: home.into() }),
        ))),
        unit_actions: Some(unit_actions),
        sessions: Some(Arc::new(ServiceSessions::new(home.into()))),
        optimizer: None,
        github: None,
        routines: Some(Arc::new(super::routines::StoreRoutines::new(home.into()))),
        paper: Some(Arc::new(super::paper::SessionPaper::new(home))), // p8:
    }
}

#[cfg(test)]
type UnwiredSeam = (&'static str, &'static str, &'static str, &'static str);

#[cfg(test)]
pub(super) fn unwired_seams(seams: &Seams) -> Vec<UnwiredSeam> {
    let Seams {
        dual_core,
        turn_policy,
        interjections,
        approvals,
        approval_outbox,
        interjection_outbox,
        unit_action_outbox,
        storage,
        background,
        modes,
        sessions,
        unit_actions,
        optimizer,
        github,
        routines,
        paper,
    } = seams;
    let registrations = [
        ("dual_core", dual_core.is_some(), None),
        ("turn_policy", turn_policy.is_some(), None),
        ("interjections", interjections.is_some(), None),
        ("approvals", approvals.is_some(), None),
        ("approval_outbox", approval_outbox.is_some(), None),
        ("interjection_outbox", interjection_outbox.is_some(), None),
        ("unit_action_outbox", unit_action_outbox.is_some(), None),
        ("storage", storage.is_some(), None),
        ("background", background.is_some(), None),
        ("modes", modes.is_some(), None),
        ("sessions", sessions.is_some(), None),
        ("unit_actions", unit_actions.is_some(), None),
        ("optimizer", optimizer.is_some(), Some((
            "ClaudeOptimizer", "desk-overlays", "Composer supplies the default optimizer on demand.",
        ))),
        ("github", github.is_some(), Some((
            "RealGh", "desk-overlays", "Composer supplies the default GitHub runner on demand.",
        ))),
        ("routines", routines.is_some(), None),
        ("paper", paper.is_some(), None),
    ];
    registrations.into_iter().filter_map(|(seam, wired, fallback)| {
        if wired {
            return None;
        }
        let (adapter, owner, reason) = fallback.unwrap_or_default();
        Some((seam, adapter, owner, reason))
    }).collect()
}
