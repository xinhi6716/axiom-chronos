use super::*;
pub(super) fn targets() -> Vec<Target> {
    let mut targets = vec![
        entry("paper", "paper", Opening::Page("paper")),
        entry("paper.form", "paper", Opening::PaperStep("form")),
        entry("paper.shortlist", "paper", Opening::PaperStep("shortlist")),
        entry("paper.estimate", "paper", Opening::PaperStep("estimate")),
        entry("paper.progress", "paper", Opening::PaperStep("progress")),
        entry("paper.changelog", "paper", Opening::PaperStep("changelog")),
        entry("paper.preview", "paper", Opening::PaperStep("preview")),
        entry("paper.readiness", "paper", Opening::PaperStep("readiness")),
    ];
    for target in &mut targets {
        target.states = &[CaptureState::Live];
    }
    targets
}
pub(super) fn prepare(
    t: &Target,
    s: CaptureState,
    state: &mut AppState,
) -> Result<(), Unregistered> {
    match s {
        CaptureState::Live => {}
        CaptureState::Empty | CaptureState::Error | CaptureState::Action => {
            return Err(super::unavailable(t, s));
        }
    }
    match t.opening {
        Opening::Page("paper") => super::prepare_basic(t, s, state),
        Opening::PaperStep(
            "form" | "shortlist" | "estimate" | "progress" | "changelog" | "preview" | "readiness",
        ) => super::prepare_basic(&entry("paper", "paper", Opening::Page("paper")), s, state),
        _ => Err(super::unavailable(t, s)),
    }
}

pub(crate) fn open(
    t: &Target,
    s: CaptureState,
    state: &gpui_kit::Entity<AppState>,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
) -> Result<(), Unregistered> {
    match s {
        CaptureState::Live => {}
        CaptureState::Empty | CaptureState::Error | CaptureState::Action => {
            return Err(super::unavailable(t, s));
        }
    }
    match t.opening {
        Opening::Page("paper")
        | Opening::PaperStep(
            "form" | "shortlist" | "estimate" | "progress" | "changelog" | "preview" | "readiness",
        ) => {}
        _ => return Err(super::unavailable(t, s)),
    }
    let _ = window;
    state.update(cx, |state, cx| {
        if !matches!(state.ux.page, Some(Page::Paper(_))) {
            let session = state
                .runs
                .first()
                .map(|run| run.session.clone())
                .unwrap_or_default();
            state.ux.page = Some(Page::Paper(session));
        }
        cx.notify();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const PAPER_TARGETS: [(&str, &str); 8] = [
        ("paper", "form"),
        ("paper.form", "form"),
        ("paper.shortlist", "shortlist"),
        ("paper.estimate", "estimate"),
        ("paper.progress", "progress"),
        ("paper.changelog", "changelog"),
        ("paper.preview", "preview"),
        ("paper.readiness", "readiness"),
    ];

    #[test]
    fn paper_targets_prepare_on_plain_demo_state() {
        let targets = targets();
        assert_eq!(targets.len(), PAPER_TARGETS.len());
        let mut failures = Vec::new();
        for (id, _) in PAPER_TARGETS {
            let target = targets.iter().find(|t| t.id == id).expect(id);
            assert_eq!(target.states, &[CaptureState::Live], "{id}");

            for capture in [CaptureState::Empty, CaptureState::Error, CaptureState::Action] {
                let mut state = crate::desktop::demo::state();
                let page_before = state.ux.page.clone();
                let step_before = state.scene.clone();
                assert_eq!(prepare(target, capture, &mut state), Err(Unregistered {
                    target: id.into(), state: capture,
                }), "{id}: {capture:?} must remain unavailable");
                assert!(state.ux.seams.paper.is_none(), "{id}: rejected capture installed a seam");
                assert_eq!(state.ux.page, page_before, "{id}: rejected capture changed the page");
                assert_eq!(state.scene, step_before, "{id}: rejected capture changed the step");
            }

            let mut state = crate::desktop::demo::state();
            assert!(state.ux.seams.paper.is_none(), "{id}: fixture must be plain demo state");
            let first_session = state.runs.first().expect("demo has a first run").session.clone();
            let result = prepare(target, CaptureState::Live, &mut state);
            if result != Ok(()) {
                failures.push(format!("{id}: prepare(Live) returned {result:?}"));
            }
            if state.ux.seams.paper.is_none() {
                failures.push(format!("{id}: did not install a paper seam"));
            }
            if state.ux.page != Some(Page::Paper(first_session)) {
                failures.push(format!("{id}: did not open Paper for the first run: {:?}", state.ux.page));
            }
            if let Some(service) = state.ux.seams.paper.as_ref() {
                let session = state.runs[0].session.as_ref();
                let snapshot = service.status(session);
                assert_eq!(service.status(session), snapshot, "{id}: seam must be repeatable");
                let mut fresh = crate::desktop::demo::state();
                assert!(fresh.ux.seams.paper.is_none());
                assert_eq!(prepare(target, CaptureState::Live, &mut fresh), Ok(()), "{id}");
                let fresh_service = fresh.ux.seams.paper.as_ref().expect("fresh prepare installs a seam");
                assert_eq!(fresh_service.status(session), snapshot,
                    "{id}: independently prepared demo seams must be deterministic");
            }
        }
        assert!(failures.is_empty(), "plain demo state must support every paper target:\n{}", failures.join("\n"));
    }

    #[test]
    fn each_step_target_records_its_step() {
        let targets = targets();
        let mut state = crate::desktop::demo::state();
        state.ux.seams.paper = Some(std::sync::Arc::new(
            crate::desktop::ux::seams::FakePaper::new(),
        ));
        let installed = state.ux.seams.paper.clone().unwrap();
        let mut failures = Vec::new();
        let mut recorded = std::collections::HashSet::new();
        for &(id, expected) in PAPER_TARGETS[1..].iter().chain(PAPER_TARGETS[..1].iter()) {
            let target = targets.iter().find(|t| t.id == id).expect(id);
            assert_eq!(prepare(target, CaptureState::Live, &mut state), Ok(()), "{id}");
            assert!(std::sync::Arc::ptr_eq(state.ux.seams.paper.as_ref().unwrap(), &installed),
                "{id}: prepare must preserve an existing paper seam");
            let actual = state.scene.as_deref().unwrap_or("form");
            if actual != expected || (id != "paper" && state.scene.is_none()) {
                failures.push(format!("{id}: expected recorded step {expected:?}, got {:?}", state.scene));
            }
            if id != "paper" {
                recorded.insert(actual.to_string());
            }
            assert_eq!(state.ux.page, Some(Page::Paper(state.runs[0].session.clone())), "{id}");
        }
        assert!(failures.is_empty(), "paper targets must retain their selected step in state:\n{}", failures.join("\n"));
        assert_eq!(recorded.len(), 7, "all seven explicit steps must be distinct; plain paper aliases form");
    }

    #[test]
    fn every_paper_target_prepares_each_declared_state() {
        for target in targets() {
            for &capture in target.states {
                let mut state = crate::desktop::demo::state();
                state.ux.seams.paper = Some(std::sync::Arc::new(
                    crate::desktop::ux::seams::FakePaper::new(),
                ));
                assert_eq!(
                    prepare(&target, capture, &mut state),
                    Ok(()),
                    "{}",
                    target.id
                );
                assert!(
                    matches!(state.ux.page, Some(Page::Paper(_))),
                    "{}",
                    target.id
                );
            }
            let mut state = crate::desktop::demo::state();
            assert_eq!(
                prepare(&target, CaptureState::Action, &mut state),
                Err(Unregistered {
                    target: target.id.into(),
                    state: CaptureState::Action
                })
            );
        }
    }
}
