//! The stars of the graph the mesh last drew, which the wish launch lands on.
use super::{node_center, Mesh};
use crate::desktop::model::Stars;
use gpui_kit::SharedString;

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
