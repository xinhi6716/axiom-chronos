use super::{Mesh, animation::Moment, geometry::{Pt, reveal_view}, layout::Node};
use crate::desktop::model::{Module, Phase, Run, Selection, Unit, UnitFiles, UnitState};
use gpui_kit::{Context, Window, px, size};

/// Demo only: what a scene does once the graph has been laid out.
#[derive(Clone, Copy, Debug)]
pub(super) enum SceneView {
    /// Zoom by this factor about the given node, with the keyboard cursor on it.
    ZoomAt(f32, Node),
    Fit,
}

pub(super) fn scene_runs_needed(name: &str) -> usize {
    match name {
        "mesh-partial" | "mesh-done" => 4,
        "mesh-blocked" => 3,
        "mesh-waiting" => 2,
        _ => 1,
    }
}

impl Mesh {
    /// Demo only: puts the graph into a named state so it can be captured.
    pub(super) fn set_scene(&mut self, scene: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, window_size) = scene.split_once('@').unwrap_or((scene, ""));
        if let Some((w, h)) = window_size.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
            window.resize(size(px(w), px(h)));
        }
        self.pinned = true;
        if self.state.read(cx).runs.len() < scene_runs_needed(name) {
            return;
        }
        self.state.update(cx, |s, cx| {
            let first_with = |run: &Run, state| run.units.iter().position(|u| u.state == state);
            match name {
                "mesh-large" => s.runs[0] = large_run(s.runs[0].clone(), 14, 320),
                "mesh-huge" | "mesh-huge-fit" => s.runs[0] = large_run(s.runs[0].clone(), 40, 900),
                "mesh-planning" => {
                    let run = &mut s.runs[0];
                    run.modules.clear();
                    run.units.clear();
                    run.goals.clear();
                    for (i, stage) in run.stages.iter_mut().enumerate() {
                        stage.phase = if i == 0 { Phase::Running } else { Phase::Waiting };
                        stage.note = None;
                    }
                }
                "mesh-waiting" => s.current = Some(1),
                "mesh-blocked" => s.current = Some(2),
                "mesh-done" => s.current = Some(3),
                "mesh-partial" => {
                    s.current = Some(3);
                    let run = &mut s.runs[3];
                    run.units[1].state = UnitState::Failed;
                    run.units[3].state = UnitState::Built;
                    run.stages[4].phase = Phase::Failed;
                }
                "mesh-select-unit" => {
                    let unit = first_with(&s.runs[0], UnitState::Failed).unwrap_or(0);
                    s.selection = Selection::Unit(unit);
                }
                "mesh-select-module" => s.selection = Selection::Module(7),
                "mesh-reduced" => s.reduce_motion = true,
                "mesh-orbit-fade" => self.frozen = Some((Moment::Started(s.runs[0].session.clone()), 0.45)),
                "mesh-hourglass-turn" => self.frozen = Some((Moment::Ended(s.runs[0].session.clone()), 0.4)),
                _ => {}
            }
            cx.notify();
        });
        let run = &self.state.read(cx).runs[0];
        match name {
            "mesh-hover-unit" => self.hover = run.units.iter().position(|u| u.state == UnitState::Running).map(Node::Unit),
            "mesh-hover-module" => self.hover = Some(Node::Module(7)),
            "mesh-hover-core" => self.hover = Some(Node::Core),
            // Zoomed in on the failed unit, which the arrow keys have reached.
            "mesh-zoom-keys" => {
                let unit = run.units.iter().position(|u| u.state == UnitState::Failed).unwrap_or(0);
                self.scene_view = Some(SceneView::ZoomAt(1.8, Node::Unit(unit)));
            }
            "mesh-fit" | "mesh-huge-fit" => self.scene_view = Some(SceneView::Fit),
            _ => {}
        }
    }

    /// Demo only: applies a scene's view once the first layout exists.
    pub(super) fn apply_scene_view(&mut self) {
        let Some(scene) = self.scene_view.take() else {
            return;
        };
        match scene {
            SceneView::ZoomAt(factor, node) => {
                if let Some(rect) = self.graph.rect_of(node) {
                    self.auto_fit = None;
                    let at = self.view.rect(rect);
                    self.view = self.view.zoomed_about(Pt { x: at.x + at.w / 2.0, y: at.cy() }, factor);
                    self.view = reveal_view(self.view, rect, self.view_w, self.view_h);
                    self.cursor = Some(node);
                }
            }
            SceneView::Fit => self.fit(),
        }
    }
}

/// A plausible large run, for the demo scene and the tests.
pub(super) fn large_run(mut run: Run, modules: usize, units: usize) -> Run {
    const STATES: [UnitState; 19] = [
        UnitState::Verified,
        UnitState::Verified,
        UnitState::Pending,
        UnitState::Verified,
        UnitState::Running,
        UnitState::Verified,
        UnitState::Pending,
        UnitState::Built,
        UnitState::Verified,
        UnitState::Pending,
        UnitState::Verified,
        UnitState::Failed,
        UnitState::Verified,
        UnitState::Pending,
        UnitState::Verified,
        UnitState::Running,
        UnitState::Verified,
        UnitState::Pending,
        UnitState::Built,
    ];
    run.modules.clear();
    run.units.clear();
    run.goals.clear();
    let per = units / modules.max(1);
    for m in 0..modules {
        let count = if m + 1 == modules { units - per * (modules - 1) } else { per };
        let mut indices = vec![];
        for u in 0..count {
            let state = STATES[(m * 7 + u) % STATES.len()];
            indices.push(run.units.len());
            run.units.push(Unit {
                id: format!("m{m:02}_task_{u:03}").into(),
                title: format!("Build part {u} of module {m}").into(),
                module: m,
                state,
                raw_state: state.label().to_lowercase().into(),
                attempts: u32::from(state != UnitState::Pending),
                files: UnitFiles::default(),
            });
        }
        run.modules.push(Module {
            id: format!("module_{m:02}").into(),
            purpose: format!("The purpose of module {m}").into(),
            depends: m.checked_sub(1).into_iter().collect(),
            units: indices,
            contract: None,
        });
    }
    run
}
