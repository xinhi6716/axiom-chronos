//! Where the mesh last drew its core and each module card, in window pixels, so the wish launch
//! settles its constellation onto the very nodes the Run view shows, at their zoom and pan.
use super::{node_center, Mesh};
use gpui_kit::SharedString;

#[derive(Clone, Debug, PartialEq)]
pub struct Stars {
    pub core: (f32, f32),
    /// Each module's index in the run and the centre of its card.
    pub modules: Vec<(usize, (f32, f32))>,
}

impl Stars {
    /// The same stars measured from `origin` instead of the window's corner.
    pub fn from_origin(self, (x, y): (f32, f32)) -> Stars {
        Stars { core: (self.core.0 - x, self.core.1 - y), modules: self.modules.into_iter().map(|(i, (mx, my))| (i, (mx - x, my - y))).collect() }
    }

    pub fn module(&self, index: usize) -> Option<(f32, f32)> {
        self.modules.iter().find(|(i, _)| *i == index).map(|(_, at)| *at)
    }
}

impl Mesh {
    /// The stars of the graph last drawn for `session`, or `None` when it has not drawn that run.
    pub fn stars(&self, session: &SharedString) -> Option<Stars> {
        if self.seen_session.as_ref() != Some(session) || self.graph.modules.is_empty() || self.view_h <= 0.0 {
            return None;
        }
        let origin = (f32::from(self.origin.x), f32::from(self.origin.y));
        let core = self.graph.core(self.view_h, &self.view);
        Some(Stars {
            core: (origin.0 + core.x, origin.1 + core.y),
            modules: self.graph.modules.iter().map(|m| {
                let r = self.view.rect(m.rect);
                (m.index, node_center(origin, (r.x, r.y, r.w, r.h)))
            }).collect(),
        })
    }
}
