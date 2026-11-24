//! Where the mesh last drew its core and each module card, in window pixels, so the wish launch
//! settles its constellation onto the very nodes the Run view shows, at their zoom and pan.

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
