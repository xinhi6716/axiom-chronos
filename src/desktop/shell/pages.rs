use super::{
    modes::{ChatPage, PlazaPage, QuickTaskPage},
    Shell,
};
use crate::desktop::{doctor::storage::StoragePage, targets::{CaptureState, Target, Unregistered}, ux::Page};
use gpui_kit::*;

use crate::desktop::{
    components::panel::{Panel, PanelState as SurfaceState},
    data::faults::{self, Fault},
    model::{FeedKind, FeedStatus, Screen},
};
use std::time::Duration;

pub(super) fn page_escape_binding() -> KeyBinding {
    KeyBinding::new("escape", gpui_kit::component::input::Escape, Some("ChronosShell"))
}

pub(super) fn can_close_page(page_open: bool, overlay_open: bool, dialog_open: bool) -> bool {
    page_open && !overlay_open && !dialog_open
}

impl Shell {
    pub(super) fn page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.state.read(cx).ux.page.clone();
        if self.page_view.as_ref().map(|p| &p.0) != page.as_ref() {
            // The replaced screen's focus may have vanished; leave overlays and modals alone.
            if page.is_some() && self.palette.read(cx).overlay() == super::Overlay::Closed && !self.dialog_open(window, cx) {
                self.focus.focus(window, cx);
            }
            self.page_view = page.map(|page| {
                let view: AnyView = match &page {
                    // --- research workspace (phase 9) ---
                    Page::Research => cx.new(|cx| crate::desktop::research::ResearchPage::new(self.state.clone(), window, cx)).into(),
                    // --- end research workspace (phase 9) ---
                    Page::Routine => cx.new(|cx| super::modes::RoutinePage::new(self.state.clone(), window, cx)).into(),
                    Page::Storage => cx.new(|cx| StoragePage::new(self.state.clone(), cx)).into(),
                    Page::Chat => cx
                        .new(|cx| ChatPage::new(self.state.clone(), window, cx))
                        .into(),
                    Page::QuickTask => cx
                        .new(|cx| QuickTaskPage::new(self.state.clone(), window, cx))
                        .into(),
                    Page::Plaza => cx
                        .new(|cx| PlazaPage::new(self.state.clone(), window, cx))
                        .into(),
                    Page::Session(id) => crate::desktop::targets::sessions_settings::session_page(self.state.clone(), id.clone(), window, cx),
                    // p8: begin stub
                    Page::Paper(id) => cx
                        .new(|cx| crate::desktop::paper::PaperPage::new(self.state.clone(), id.clone(), window, cx))
                        .into(),
                    // p8: end stub
                };
                (page, view)
            });
        }
        self.page_view
            .as_ref()
            .map(|(page, view)| {
                let id = match page.kind() {
                    "research" => "research.page",
                    "storage" => "storage.page",
                    "chat" => "chat.page",
                    "quick" => "quick.page",
                    "plaza" => "plaza.page",
                    "session" => "session.page",
                    "paper" => "paper.page",
                    "routine" => return view.clone().into_any_element(),
                    kind => unreachable!("unknown page kind: {kind}"),
                };
                div().id(id).test_support().size_full().min_w_0().min_h_0().overflow_hidden().child(view.clone()).into_any_element()
            })
    }

    /// Esc ends the Run view's launch before anything else sees the key, wherever focus sits in
    /// the window, even on an element the launch keeps from being drawn.
    pub(super) fn esc_ends_the_launch(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let shell = cx.weak_entity();
        let own = window.window_handle();
        cx.intercept_keystrokes(move |event, window, cx| {
            let k = &event.keystroke;
            if k.key == "escape" && !k.modifiers.modified() && window.window_handle() == own {
                let _ = shell.update(cx, |this, cx| this.skip_run_launch(cx));
            }
        })
    }

    fn skip_run_launch(&mut self, cx: &mut Context<Self>) {
        if self.shown == Screen::Run && self.state.read(cx).ux.page.is_none() {
            self.run.update(cx, |run, cx| run.skip_launch(cx));
        }
    }

    pub(super) fn escape_page(&mut self, _: &gpui_kit::component::input::Escape, window: &mut Window, cx: &mut Context<Self>) {
        let page_visible = !super::chrome(crate::desktop::settings::Store::current(cx).mode).force_run
            && self.state.read(cx).ux.page.is_some();
        if can_close_page(page_visible, self.palette.read(cx).overlay() != super::Overlay::Closed, self.dialog_open(window, cx)) {
            self.state.update(cx, |s, cx| s.close_page(cx));
        } else {
            cx.propagate();
        }
    }

}

impl Shell {
 /// Opens a target through the shell for the capture harness.
 pub fn open_target(&mut self, t: &Target, s: CaptureState, window: &mut Window, cx: &mut Context<Self>) -> Result<(), Unregistered> {
  self.apply_target(t, s, window, cx)
 }

 pub(crate) fn apply_target(&mut self, t: &crate::desktop::targets::Target, s: crate::desktop::targets::CaptureState, window: &mut Window, cx: &mut Context<Self>) -> Result<(), crate::desktop::targets::Unregistered> {
  use crate::desktop::targets::{CaptureState, Opening, unavailable};
  if s != CaptureState::Live && !(matches!(t.opening, Opening::Screen(crate::desktop::model::Screen::Run | crate::desktop::model::Screen::Wishes | crate::desktop::model::Screen::Memory | crate::desktop::model::Screen::Usage)) && matches!(s, CaptureState::Empty | CaptureState::Error)) { return Err(unavailable(t,s)); }
  match t.opening {
   Opening::Page("research") => crate::desktop::targets::open(t, s, &self.state, window, cx),
   Opening::Screen(_) | Opening::Page(_) => Ok(()),
   Opening::Window("mini") => {
    if crate::desktop::targets::place::installed(cx).is_none() {
        return Err(unavailable(t, s));
    }
    crate::desktop::targets::open(t, s, &self.state, window, cx)?;
    self.apply_wanted(window, cx);
    self.mini.as_ref().map(|_| ()).ok_or_else(|| unavailable(t, s))
   },
   Opening::Window("focus.graph" | "focus.checklist") => {
    let panel = if t.id == "focus.graph" { crate::desktop::settings::FocusPanel::Graph } else { crate::desktop::settings::FocusPanel::Checklist };
    crate::desktop::settings::set_mode(crate::desktop::settings::WindowMode::Focus(panel), cx);
    self.apply_wanted(window, cx);
    Ok(())
   },
   Opening::Overlay("composer") | Opening::Dialog("composer") => { self.state.update(cx, |s, cx| s.set_composing(true, cx)); Ok(()) },
   Opening::Overlay("palette") => { self.toggle_palette(window,cx); Ok(()) },
   Opening::Dialog("close") => { self.show_close_dialog(false,window,cx); Ok(()) },
   Opening::Dialog("control") => crate::desktop::targets::open(t, s, &self.state, window, cx),
   Opening::Dialog("interjection") => crate::desktop::targets::open(t, s, &self.state, window, cx),
   Opening::Dialog("evolve") => crate::desktop::targets::open(t, s, &self.state, window, cx),
   _ => crate::desktop::targets::open(t, s, &self.state, window, cx),
  }
 }
}

#[cfg(test)]
mod tests {
    use crate::desktop::targets::{self, Opening};
    use std::prelude::v1::test;

    fn implementation() -> &'static str {
        include_str!("pages.rs").split_once("#[cfg(test)]").unwrap().0
    }

    fn has_literal(source: &str, id: &str) -> bool {
        source.contains(&format!("\"{id}\""))
    }

    #[test]
    fn page_targets_have_panel_ids() {
        let source = implementation();
        for target in targets::all() {
            if let Opening::Page(kind) = target.opening {
                if kind == "routine" { continue; }
                for id in target.panels.iter().filter(|id| id.ends_with(".page")) {
                    assert!(has_literal(source, id), "missing panel ID {id}");
                }
            }
        }
        assert!(!has_literal(source, "invented.page"));
    }

    #[test]
    fn session_page_uses_target_factory_and_routine_is_unwrapped() {
        let source = implementation();
        assert!(source.contains("targets::sessions_settings::session_page("));
        assert!(!source.contains("detail::SessionPage"));
        assert!(source.contains("page.kind()"));
        assert!(source.contains("Page::Routine"));
        assert!(!has_literal(source, "routine.page"));
    }

    fn routes_to_targets(source: &str, branch: &str) -> bool {
        source.lines().find(|line| line.contains(branch))
            .is_some_and(|line| line.contains("targets::open("))
    }

    #[test]
    fn public_harness_route_delegates_dialogs_and_fallback() {
        let source = implementation();
        assert!(source.contains("pub fn open_target("));
        for branch in ["Opening::Dialog(\"control\")", "Opening::Dialog(\"interjection\")", "Opening::Dialog(\"evolve\")", "_ =>"] {
            assert!(routes_to_targets(source, branch), "missing dispatch for {branch}");
            assert!(!routes_to_targets(&source.replace("targets::open(", "removed("), branch));
        }
    }
}

impl Shell {
    pub(super) fn screen(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (id, kind, content) = match screen {
            Screen::Run => ("run.overview", FeedKind::Runs, div().id("run.overview").test_support().size_full().min_w_0().min_h_0().overflow_hidden().child(self.run.clone()).into_any_element()),
            Screen::Wishes => return self.wishes.clone().into_any_element(),
            Screen::Memory => ("memory.list", FeedKind::Memory, div().id("memory.list").test_support().size_full().min_w_0().min_h_0().overflow_hidden().child(self.memory.clone()).into_any_element()),
            Screen::Usage => ("usage.summary", FeedKind::Usage, div().size_full().min_w_0().min_h_0().overflow_hidden().child(self.usage.clone()).into_any_element()),
            Screen::Doctor => return self.doctor.clone().into_any_element(),
        };
        let fault = faults::active(id, cx);
        let slow_elapsed = if let Some(Fault::Slow { ms }) = fault.as_ref() {
            if !self.panel_slow.get(id).is_some_and(|(delay, _, _)| delay == ms) {
                self.panel_slow_generation = self.panel_slow_generation.wrapping_add(1);
                let generation = self.panel_slow_generation;
                self.panel_slow.insert(id, (*ms, generation, *ms == 0));
                if *ms > 0 {
                    let delay = Duration::from_millis(*ms);
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(delay).await;
                        let _ = this.update_in(cx, |this, _, cx| {
                            if let Some((_, current, elapsed)) = this.panel_slow.get_mut(id) {
                                if *current == generation { *elapsed = true; cx.notify(); }
                            }
                        });
                    }).detach();
                }
            }
            self.panel_slow.get(id).is_some_and(|(_, _, elapsed)| *elapsed)
        } else {
            self.panel_slow.remove(id);
            false
        };
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis().min(i64::MAX as u128) as i64;
        let mut state = panel_state(self.state.read(cx).feeds.get(kind), fault.as_ref(), slow_elapsed, now_ms);
        let panic_active = fault == Some(Fault::Panic);
        match fault {
            Some(Fault::Panic) => { self.panel_faults.remove(id); }
            Some(Fault::Slow { .. }) if slow_elapsed => { self.panel_faults.remove(id); }
            Some(_) => { self.panel_faults.insert(id, state.clone()); }
            None => if let Some(pending) = self.panel_faults.get(id) { state = pending.clone(); },
        }
        if panic_active && state == SurfaceState::Ready { self.panel_panics.insert(id); }
        if self.panel_panics.contains(id) && !panic_active {
            state = SurfaceState::Failed { reason: "panel rendering failed".into() };
        }
        Panel::new(id, &state)
            .retry(cx.listener(move |this, _, _, cx| {
                this.panel_panics.remove(id);
                this.panel_faults.remove(id);
                this.panel_slow.remove(id);
                this.state.update(cx, |state, cx| state.retry(kind, cx));
                cx.notify();
            }))
            .content(move |_, _| content)
            .into_any_element()
    }
}

fn panel_state(feed: &FeedStatus, fault: Option<&Fault>, slow_elapsed: bool, now_ms: i64) -> SurfaceState {
    match fault {
        Some(Fault::Slow { .. }) if !slow_elapsed => return SurfaceState::Loading,
        Some(Fault::Corrupt) => return SurfaceState::Corrupt { reason: "injected corrupt".into() },
        Some(Fault::Missing) => return SurfaceState::Empty,
        Some(Fault::Stale { age_ms }) => return SurfaceState::Stale { since_ms: now_ms.saturating_sub(*age_ms) },
        Some(Fault::Offline) => return SurfaceState::Offline { reason: "injected offline".into() },
        _ => {}
    }
    if let Some((message, _)) = &feed.error {
        SurfaceState::Failed { reason: message.to_string() }
    } else if feed.loaded {
        SurfaceState::Ready
    } else {
        SurfaceState::Loading
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;
    use crate::desktop::components::panel::copy;
    use crate::desktop::i18n::Lang;
    use std::prelude::v1::test;
    use std::time::SystemTime;

    #[test]
    fn faults_and_feed_state_map_to_panel_states() {
        let ready = FeedStatus { loaded: true, error: None };
        for (fault, expected) in [
            (Fault::Slow { ms: 100 }, SurfaceState::Loading),
            (Fault::Corrupt, SurfaceState::Corrupt { reason: "injected corrupt".into() }),
            (Fault::Missing, SurfaceState::Empty),
            (Fault::Stale { age_ms: 40 }, SurfaceState::Stale { since_ms: 960 }),
            (Fault::Offline, SurfaceState::Offline { reason: "injected offline".into() }),
            (Fault::Panic, SurfaceState::Ready),
        ] {
            assert_eq!(panel_state(&ready, Some(&fault), false, 1000), expected);
        }
        assert_eq!(panel_state(&ready, Some(&Fault::Slow { ms: 100 }), true, 1000), SurfaceState::Ready);
        assert_eq!(panel_state(&ready, None, false, 1000), SurfaceState::Ready);
        assert_eq!(copy(Lang::En, &panel_state(&ready, None, false, 1000)), None);
        assert_eq!(panel_state(&FeedStatus::default(), None, false, 1000), SurfaceState::Loading);
        let failed = FeedStatus { loaded: true, error: Some(("failed".into(), SystemTime::now())) };
        assert_eq!(panel_state(&failed, None, false, 1000), SurfaceState::Failed { reason: "failed".into() });
    }
}
