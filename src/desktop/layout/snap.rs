//! Regions that end on a whole item, so no row, card or line is cut by the region's bottom edge.
//!
//! Each frame records where the items and the region were painted; the next render clips the
//! region to the last whole item of that record. The record does not depend on the clip, so the
//! height settles after one frame, and a frame is asked for only when the record moves.
use super::grid::{whole_items_height, whole_items_only};
use gpui_kit::{App, Bounds, Pixels, Window};
use std::{cell::{Cell, RefCell}, rc::Rc};

#[derive(Default)]
struct Record {
    items: RefCell<Vec<(f32, f32)>>,
    previous: RefCell<Vec<(f32, f32)>>,
    region: Cell<(f32, f32)>,
    whole_only: bool,
}

/// Shared between a view and the prepaint callbacks of its region and items.
#[derive(Clone, Default)]
pub struct Snap(Rc<Record>);

impl Snap {
    /// A region that shows an item whole or not at all, even when one item is taller than it.
    pub fn whole_or_absent() -> Self {
        Self(Rc::new(Record { whole_only: true, ..Record::default() }))
    }

    /// Starts a frame and returns the height the region shows: the last whole item of the
    /// previous frame, or `None` before anything has been measured.
    pub fn begin(&self) -> Option<f32> {
        let items = std::mem::take(&mut *self.0.items.borrow_mut());
        *self.0.previous.borrow_mut() = items;
        self.shows(&self.0.previous.borrow())
    }

    /// The height the next `begin` will return, without starting a frame.
    pub fn peek(&self) -> Option<f32> {
        self.shows(&self.0.items.borrow())
    }

    fn shows(&self, items: &[(f32, f32)]) -> Option<f32> {
        let (top, available) = self.0.region.get();
        (available > 0.0).then(|| {
            let relative: Vec<(f32, f32)> = items.iter().map(|(a, b)| (a - top, b - top)).collect();
            if self.0.whole_only { whole_items_only(&relative, available) } else { whole_items_height(&relative, available) }
        })
    }

    /// The height the region could show at the last frame, or 0 before it was measured.
    pub fn available(&self) -> f32 {
        self.0.region.get().1
    }

    /// Records the top of the region and the height it may show, in window coordinates.
    pub fn region(&self, top: f32, available: f32, window: &mut Window) {
        if self.0.region.replace((top, available)) != (top, available) {
            window.request_animation_frame();
        }
    }

    /// Records one item's painted bounds.
    pub fn item(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let edge = (f32::from(bounds.origin.y), f32::from(bounds.origin.y + bounds.size.height));
        let mut items = self.0.items.borrow_mut();
        if self.0.previous.borrow().get(items.len()) != Some(&edge) {
            window.request_animation_frame();
        }
        items.push(edge);
    }

    /// A prepaint callback that records an item.
    pub fn marker(&self) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let snap = self.clone();
        move |bounds, window, _| snap.item(bounds, window)
    }
}

#[cfg(test)]
mod tests {
    use super::Snap;

    #[test]
    fn the_region_shows_whole_items_of_the_last_frame() {
        let snap = Snap::default();
        assert_eq!(snap.begin(), None, "nothing measured yet");
        snap.0.region.set((100.0, 100.0));
        snap.0.items.borrow_mut().extend([(100.0, 140.0), (140.0, 180.0), (180.0, 220.0)]);
        assert_eq!(snap.peek(), Some(80.0), "peek sees the next frame's height");
        assert_eq!(snap.peek(), Some(80.0), "and does not start a frame");
        assert_eq!(snap.begin(), Some(80.0), "the third item would be cut");
        assert_eq!(snap.begin(), Some(100.0), "a frame with no items keeps the full height");
    }

    #[test]
    fn a_whole_or_absent_region_hides_an_item_it_can_only_show_a_sliver_of() {
        let snap = Snap::whole_or_absent();
        snap.0.region.set((226.0, 14.0));
        snap.0.items.borrow_mut().push((234.0, 390.0));
        assert_eq!(snap.begin(), Some(0.0), "a 156 px card in a 14 px region is absent, not cut");
        snap.0.items.borrow_mut().extend([(226.0, 236.0), (236.0, 392.0)]);
        assert_eq!(snap.begin(), Some(10.0), "the strip above it stays whole");
        let scrolling = Snap::default();
        scrolling.0.region.set((226.0, 14.0));
        scrolling.0.items.borrow_mut().push((234.0, 390.0));
        assert_eq!(scrolling.begin(), Some(14.0), "a plain region still lets one tall item scroll");
    }
}
