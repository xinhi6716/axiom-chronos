//! Virtualized rows with uniform or variable heights.
use super::toolbar::Toolbar;
use crate::desktop::components::tokens::{space, Density, Step, Tokens};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    div, list, px, AnyElement, App, Context, Div, ElementId, Entity, InteractiveElement, IntoElement, ListAlignment,
    ListOffset, ListSizingBehavior, ListState, ParentElement, Pixels, RenderOnce, Styled, Window,
};
use std::{ops::Range, rc::Rc};

#[derive(Clone)]
pub struct VirtualListHandle {
    heights: Rc<Vec<f32>>,
    offsets: Rc<Vec<f64>>,
    state: ListState,
}
impl VirtualListHandle {
    pub fn uniform(count: usize, height: f32) -> Self {
        Self::variable(vec![height; count])
    }
    pub fn variable(heights: Vec<f32>) -> Self {
        let heights: Vec<_> = heights
            .into_iter()
            .map(|h| if h.is_finite() && h > 0. { h } else { 0. })
            .collect();
        let mut offsets = Vec::with_capacity(heights.len() + 1);
        let mut end = 0_f64;
        offsets.push(end);
        for &h in &heights {
            let next = end + f64::from(h);
            end = if h > 0. && next == end {
                end.next_up()
            } else {
                next
            };
            offsets.push(end);
        }
        let state = ListState::new(
            heights.len(),
            ListAlignment::Top,
            space(Density::Comfortable, Step::Lg),
        );
        if let Some(&height) = heights.first().filter(|&&h| h > 0.) {
            state.reset_with_uniform_height(heights.len(), px(height));
        }
        Self {
            heights: Rc::new(heights),
            offsets: Rc::new(offsets),
            state,
        }
    }
    /// Passing `offset()` preserves the current row anchor if it rounds to a pixel.
    pub fn visible_range(&self, offset: f32, viewport: f32, overscan: usize) -> Range<usize> {
        let n = self.heights.len();
        if n == 0 || self.offsets[n] <= 0. || !viewport.is_finite() || viewport <= 0. {
            return 0..0;
        }
        let offset = if offset == self.offset() {
            self.precise_offset()
        } else {
            finite_pixels(offset)
        };
        let viewport = f64::from(viewport);
        let start = self
            .offsets
            .partition_point(|&v| v <= offset)
            .saturating_sub(1)
            .min(n);
        let end = self
            .offsets
            .partition_point(|&v| v - offset < viewport)
            .min(n);
        start.saturating_sub(overscan)..end.saturating_add(overscan).min(n)
    }
    pub fn scroll_to(&mut self, index: usize, viewport: f32) {
        if index >= self.heights.len() {
            return;
        }
        let viewport = finite_pixels(viewport);
        let mut offset = self.precise_offset();
        let height = f64::from(self.heights[index]);
        let top = self.offsets[index];
        let bottom = self.offsets[index + 1];
        if top < offset {
            offset = top;
        } else if bottom - offset > viewport {
            let mut target = (bottom - viewport).max(0.);
            if height <= viewport {
                target = target.min(top);
            }
            let pixels = target as f32;
            let next = f64::from(pixels.next_up());
            offset = if f64::from(pixels) < target && next < bottom {
                next
            } else {
                target
            };
        }
        self.set_precise_offset(offset);
        let actual = self.precise_offset();
        if height > 0. && height <= viewport && (actual >= bottom || top - actual >= viewport) {
            self.set_precise_offset(top);
        }
    }

    /// Restores a pixel position from the top of the content. The rendered list
    /// can move it further up to fill the viewport at the end.
    pub fn set_offset(&self, offset: f32) {
        self.set_precise_offset(finite_pixels(offset).min(self.offsets[self.heights.len()]));
    }

    fn set_precise_offset(&self, offset: f64) {
        let first = self
            .offsets
            .partition_point(|&v| v <= offset)
            .saturating_sub(1);
        self.state.scroll_to(ListOffset {
            item_ix: first,
            offset_in_item: px((offset - self.offsets[first]) as f32),
        });
    }

    /// The rows from `offset` whose bottom fits in `viewport`, and the height they take. When
    /// not even the first one fits, that row alone is shown in the whole viewport.
    pub fn whole_rows(&self, offset: f32, viewport: f32) -> (Range<usize>, f32) {
        let n = self.heights.len();
        let viewport = finite_pixels(viewport);
        let offset = if offset == self.offset() {
            self.precise_offset()
        } else {
            finite_pixels(offset)
        };
        let first = self.offsets.partition_point(|&v| v <= offset).saturating_sub(1).min(n);
        const WHOLE_SLACK: f64 = 0.5;
        let end = self
            .offsets
            .partition_point(|&v| v - offset <= viewport + WHOLE_SLACK)
            .saturating_sub(1)
            .min(n);
        if end > first && self.offsets[end] > offset {
            (first..end, ((self.offsets[end] - offset) as f32).min(viewport as f32))
        } else {
            (first..(first + 1).min(n), viewport as f32)
        }
    }

    pub fn offset(&self) -> f32 {
        self.precise_offset().min(f64::from(f32::MAX)) as f32
    }

    fn precise_offset(&self) -> f64 {
        let top = self.state.logical_scroll_top();
        self.offsets[top.item_ix.min(self.heights.len())] + f64::from(top.offset_in_item.as_f32())
    }
}

fn finite_pixels(value: f32) -> f64 {
    if value.is_finite() {
        f64::from(value.max(0.))
    } else {
        0.
    }
}

type RenderRow = dyn Fn(usize, &mut Window, &mut App) -> AnyElement;

#[derive(IntoElement)]
pub struct VirtualList {
    id: ElementId,
    handle: VirtualListHandle,
    tokens: Tokens,
    render: Box<RenderRow>,
    estimate_range: bool,
    bare: bool,
    row_width: Option<Pixels>,
    whole_rows: Option<Pixels>,
}
impl VirtualList {
    /// Builds variable-height rows with the current entity and its context.
    /// GPUI requests rows as needed for layout, including its overscan.
    pub fn for_entity<T: 'static, E: IntoElement>(
        id: impl Into<ElementId>,
        handle: VirtualListHandle,
        tokens: &Tokens,
        entity: Entity<T>,
        render: impl Fn(&mut T, usize, &mut Window, &mut Context<T>) -> E + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            handle,
            tokens: *tokens,
            render: Box::new(move |index, window, cx| {
                entity.update(cx, |view, cx| render(view, index, window, cx).into_any_element())
            }),
            estimate_range: false,
            bare: false,
            row_width: None,
            whole_rows: None,
        }
    }

    pub fn new<E: IntoElement>(
        id: impl Into<ElementId>,
        handle: VirtualListHandle,
        tokens: &Tokens,
        render: impl Fn(usize) -> E + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            handle,
            tokens: *tokens,
            render: Box::new(move |i, _, _| render(i).into_any_element()),
            estimate_range: true,
            bare: false,
            row_width: None,
            whole_rows: None,
        }
    }
    pub fn row_width(mut self, width: Pixels) -> Self {
        self.row_width = Some(width);
        self
    }
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }
    /// Sizes the list, within `available`, to the rows that fit whole at the current scroll
    /// position, so the bottom edge never cuts a row; a zero `available` leaves the size alone.
    pub fn whole_rows(mut self, available: Pixels) -> Self {
        self.whole_rows = Some(available);
        self
    }
    /// The height the rows of a framed (not bare) list get inside `available`: the height
    /// `scroll_to` must use so a revealed row is one `whole_rows` keeps.
    pub fn framed_rows_height(available: Pixels) -> f32 {
        Self::inset_rows_height(available, super::toolbar::padding())
    }
    /// The height rows get inside `available` when `inset` pads them above and below: the
    /// height every reveal and visibility check of such a list measures against, so a row it
    /// counts as shown is one `whole_rows` keeps.
    pub fn inset_rows_height(available: Pixels, inset: Pixels) -> f32 {
        (available - inset * 2.).max(Pixels::ZERO).as_f32()
    }
}
fn build_row(
    render: impl FnOnce(usize) -> AnyElement,
    heights: &[f32],
    range: &Range<usize>,
    index: usize,
    width: Option<Pixels>,
) -> Div {
    let mut row = div().h(px(heights[index]));
    if let Some(width) = width {
        row = row.w(width);
    }
    if heights[index] > 0. && range.contains(&index) {
        row.child(render(index))
    } else {
        row
    }
}
fn render_range(handle: &VirtualListHandle, window_height: f32, offset: f32) -> Range<usize> {
    let viewport = window_height.max(space(Density::Comfortable, Step::Lg).as_f32());
    handle.visible_range(offset, viewport, 1)
}
impl RenderOnce for VirtualList {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let range = if self.estimate_range {
            render_range(
                &self.handle,
                window.viewport_size().height.as_f32(),
                self.handle.offset(),
            )
        } else {
            0..self.handle.heights.len()
        };
        let padding = if self.bare { Pixels::ZERO } else { super::toolbar::padding() };
        let (range, whole_rows) = match self.whole_rows.filter(|available| *available > padding * 2.) {
            Some(available) => {
                let (whole, height) = self.handle.whole_rows(self.handle.offset(), (available - padding * 2.).as_f32());
                (range.start.max(whole.start)..range.end.min(whole.end), Some(px(height) + padding * 2.))
            }
            None => (range, None),
        };
        let render = self.render;
        let heights = self.handle.heights.clone();
        let row_width = self.row_width;
        let state = self.handle.state;
        let rows = list(state.clone(), move |i, window, cx| {
            build_row(|index| render(index, window, cx), &heights, &range, i, row_width)
                .into_any_element()
        })
        .size_full();
        if self.bare {
            let bare = div().id(self.id).relative().size_full()
                .child(rows.with_sizing_behavior(ListSizingBehavior::Auto))
                .vertical_scrollbar(&state);
            return match whole_rows {
                Some(height) => div().w_full().h(height).flex_none().child(bare).into_any_element(),
                None => bare.into_any_element(),
            };
        }
        let toolbar = Toolbar::new(self.id, &self.tokens).child(rows);
        if let Some(height) = whole_rows {
            return div().w_full().h(height).flex_none().child(toolbar.fill_parent()).into_any_element();
        }
        if self.estimate_range {
            toolbar.into_any_element()
        } else {
            toolbar.fill_parent().into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_to_keeps_the_anchor_when_its_pixel_offset_rounds() {
        for (heights, viewport) in [
            (vec![601.25, 6.30668e-40], 0.25),
            (vec![8.851913e33, 6.463652e29, 7.216372e-35], 447.02945),
        ] {
            let last = heights.len() - 1;
            let mut handle = VirtualListHandle::variable(heights);
            handle.scroll_to(last, viewport);
            assert!(
                handle.visible_range(handle.offset(), viewport, 0).contains(&last),
                "the public offset must still locate the fitting row after rounding"
            );
        }
    }

    #[test]
    fn whole_rows_stop_at_the_last_row_that_fits() {
        let handle = VirtualListHandle::variable(vec![36., 82., 36., 82., 36., 82.]);
        assert_eq!(handle.whole_rows(0., 300.), (0..5, 272.));
        assert_eq!(handle.whole_rows(0., 354.), (0..6, 354.));
        assert_eq!(handle.whole_rows(36., 120.), (1..3, 118.));
        assert_eq!(handle.whole_rows(50., 120.), (1..3, 104.), "a row scrolled partly out at the top stays");
        assert_eq!(handle.whole_rows(0., 20.), (0..1, 20.), "a row taller than the viewport is shown alone");
        assert_eq!(handle.whole_rows(0., 1000.), (0..6, 354.), "short content takes only its own height");
        assert_eq!(VirtualListHandle::variable(vec![]).whole_rows(0., 50.), (0..0, 50.));
    }

    #[test]
    fn whole_rows_keep_a_bottom_aligned_last_row_at_fractional_scale() {
        let mut heights = vec![49., 29.];
        heights.extend([41.; 60]);
        let handle = VirtualListHandle::variable(heights);
        handle.set_offset(2538f32 - 392.8f32);
        assert_eq!(
            handle.whole_rows(handle.offset(), 392.8).0.end,
            62,
            "a last row bottom-aligned by f32 scrolling must stay whole at 125% scale"
        );
    }

    #[test]
    fn whole_rows_height_never_exceeds_the_viewport() {
        assert_eq!(
            VirtualListHandle::variable(vec![393.]).whole_rows(0., 392.8),
            (0..1, 392.8),
            "a row within the slack is shown in the viewport, not past it"
        );
    }

    #[test]
    fn whole_rows_keep_rows_that_overhang_by_less_than_the_slack() {
        let handle = VirtualListHandle::variable(vec![200., 193.]);
        assert_eq!(
            handle.whole_rows(0., 392.8),
            (0..2, 392.8),
            "rows overhanging by less than half a pixel must both stay"
        );
    }

    #[test]
    fn scroll_to_a_small_positive_last_row() {
        for (height, viewport) in [(1., 1.), (10., 5.)] {
            let mut handle = VirtualListHandle::variable(vec![height, f32::EPSILON / 4.]);
            handle.scroll_to(1, viewport);
            assert!(
                handle.visible_range(handle.offset(), viewport, 0).contains(&1),
                "scroll_to(1) must show the positive fitting last row even after cumulative rounding"
            );
        }

        let tiny = 8.286054e-34;
        let mut heights = vec![0.; 21];
        heights[14] = 0.25;
        heights[17] = tiny;
        for viewport in [4.3836273e-13, tiny] {
            let mut handle = VirtualListHandle::variable(heights.clone());
            handle.scroll_to(17, viewport);
            assert!(
                handle.visible_range(handle.offset(), viewport, 0).contains(&17),
                "scroll_to(17) must show the tiny positive row among zero-height neighbours"
            );
            if viewport == tiny {
                assert_eq!(
                    handle.state.logical_scroll_top().item_ix,
                    17,
                    "the narrow viewport must anchor on the tiny row itself"
                );
            }
        }
    }

    #[test]
    fn restores_pixel_offsets_through_clones_and_clamps_boundaries() {
        let handle = VirtualListHandle::variable(vec![0., 17., 38., 0., 11., 0.]);
        let clone = handle.clone();
        handle.set_offset(22.5);
        assert_eq!(
            clone.offset(), 22.5,
            "set_offset restores a pixel position inside a variable-height row"
        );
        assert_eq!(clone.state.logical_scroll_top().item_ix, 2);
        assert_eq!(clone.state.logical_scroll_top().offset_in_item, px(5.5));
        for offset in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.] {
            handle.set_offset(offset);
            assert_eq!(clone.offset(), 0., "invalid offsets start the list");
        }
        handle.set_offset(f32::MAX);
        assert_eq!(clone.offset(), 66., "finite offsets are bounded by the list's content");
        let empty = VirtualListHandle::variable(vec![]);
        empty.set_offset(10.);
        assert_eq!(empty.offset(), 0., "an empty list has no scrollable content");
    }
    #[test]
    fn row_width_is_optional_and_applied_to_all_rows() {
        let tokens = crate::desktop::theme::night();
        let handle = VirtualListHandle::uniform(2, 20.);
        let list = VirtualList::new("test", handle.clone(), &tokens, |_| div());
        assert_eq!(list.row_width, None);
        let list = list.row_width(px(120.));
        assert_eq!(list.row_width, Some(px(120.)));
        let range = 0..1;
        for index in 0..2 {
            let render = |_| div().into_any_element();
            let mut row = build_row(render, &handle.heights, &range, index, list.row_width);
            assert_eq!(row.style().size.width, Some(px(120.).into()));
            let mut default_row = build_row(render, &handle.heights, &range, index, None);
            assert_eq!(default_row.style().size.width, None);
        }
    }
    #[test]
    fn render_range_uses_window_height_floor_and_offset() {
        let floor = space(Density::Comfortable, Step::Lg).as_f32();
        let h = VirtualListHandle::uniform(100, floor);
        assert_eq!(render_range(&h, 0., 0.), 0..2);
        assert_eq!(render_range(&h, floor * 2., 0.), 0..3);
        assert_eq!(render_range(&h, floor * 2., floor * 5.), 4..8);
    }
    #[test]
    fn zero_height_rows_are_not_visible() {
        let h = VirtualListHandle::uniform(100_000, 0.);
        assert_eq!(h.visible_range(0., 40., 1), 0..0);
    }
    #[test]
    fn scroll_boundaries_and_empty_viewport() {
        let mut h = VirtualListHandle::uniform(100_000, 20.);
        h.scroll_to(500, 40.);
        h.scroll_to(3, 40.);
        assert_eq!(h.offset(), 60.);
        h.scroll_to(99_999, 40.);
        assert_eq!(h.offset(), 1_999_960.);
        assert_eq!(h.visible_range(h.offset(), 40., 1), 99_997..100_000);
        assert_eq!(h.visible_range(0., 0., 1), 0..0);
        let mut empty = VirtualListHandle::uniform(0, 20.);
        empty.scroll_to(0, 40.);
        assert_eq!(empty.offset(), 0.);
        assert_eq!(empty.visible_range(0., 40., 1), 0..0);
    }
    #[test]
    fn builds_only_rows_in_visible_range() {
        let called = Rc::new(std::cell::RefCell::new(Vec::new()));
        let received = called.clone();
        let render = move |i| {
            received.borrow_mut().push(i);
            div().into_any_element()
        };
        let h = VirtualListHandle::uniform(100_000, 20.);
        let range = h.visible_range(1_000_000., 40., 1);
        assert_eq!(range, 49_999..50_003);
        for i in 0..100_000 {
            let _ = build_row(&render, &h.heights, &range, i, None);
        }
        assert_eq!(called.borrow().len(), range.len());
        assert_eq!(*called.borrow(), range.collect::<Vec<_>>());
    }
    #[test]
    fn window_and_scroll() {
        let mut h = VirtualListHandle::uniform(100_000, 20.);
        assert_eq!(h.visible_range(100., 40., 1), 4..8);
        h.scroll_to(500, 40.);
        assert_eq!(h.visible_range(h.offset(), 40., 1), 498..502);
        let h = VirtualListHandle::variable(vec![10., 20., 30., 40.]);
        assert_eq!(h.visible_range(10., 20., 1), 0..3);
    }
}
