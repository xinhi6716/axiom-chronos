use super::Breakpoint;
use crate::desktop::theme::{space, Density, Step};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{div, InteractiveElement as _, IntoElement, ParentElement, Pixels, Styled};

pub fn columns(bp: Breakpoint) -> u8 {
    match bp {
        Breakpoint::Narrow => 4,
        Breakpoint::Compact => 8,
        Breakpoint::Regular | Breakpoint::Wide => 12,
        Breakpoint::Ultra => 16,
    }
}
pub fn gutter(bp: Breakpoint, d: Density) -> Pixels {
    space(
        d,
        if bp < Breakpoint::Regular {
            Step::Md
        } else {
            Step::Lg
        },
    )
}
pub fn margin(bp: Breakpoint, d: Density) -> Pixels {
    space(
        d,
        if bp < Breakpoint::Regular {
            Step::Lg
        } else {
            Step::Xl
        },
    )
}

/// The Secession grid of the wide views (Wishes, Usage, Settings, Memory): eight columns.
pub const SECESSION_COLUMNS: u8 = 8;

/// One measure laid out on the eight-column grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eight {
    pub column: f32,
    pub gutter: f32,
}

impl Eight {
    /// The grid across `content` pixels, or `None` when the measure is not a usable width.
    pub fn of(content: f32, d: Density) -> Option<Self> {
        let gutter = f32::from(space(d, Step::Lg));
        let column = (content - gutter * f32::from(SECESSION_COLUMNS - 1)) / f32::from(SECESSION_COLUMNS);
        (content.is_finite() && column > 0.0).then_some(Self { column, gutter })
    }

    /// The width of `n` whole columns and the gutters between them; `n` is held to 1..=8.
    pub fn span(&self, n: u8) -> f32 {
        let n = f32::from(n.clamp(1, SECESSION_COLUMNS));
        n * self.column + (n - 1.0) * self.gutter
    }
}

/// A row of a wide view laid on the eight Secession columns. Its children are `span`s, so the
/// panels of Wishes, Usage, Settings and Memory start and end on the same column lines.
pub fn eight_row(id: &'static str, d: Density) -> impl IntoElement + ParentElement + Styled {
    div().id(id).test_support().w_full().grid().grid_cols(u16::from(SECESSION_COLUMNS)).gap_x(space(d, Step::Lg)).items_start()
}

/// Cell `index` of an `eight_row`, spanning `n` whole columns and the gutters between them.
pub fn span(index: usize, n: u8, child: impl IntoElement) -> impl IntoElement {
    div().id(("grid-span", index)).test_support().min_w_0().col_span(u16::from(n.clamp(1, SECESSION_COLUMNS))).child(child)
}

/// The largest height that ends on a whole item: no item is cut by the bottom of a region that
/// shows `available` pixels. `items` are (top, bottom) relative to the region's top, after
/// scrolling. When no item fits whole, the region keeps its full height and scrolls.
pub fn whole_items_height(items: &[(f32, f32)], available: f32) -> f32 {
    if !available.is_finite() || available <= 0.0 { return 0.0; }
    match whole_fit(items, available) {
        Some(fit) if fit > 0.0 => fit,
        _ => available,
    }
}

/// Like `whole_items_height`, but an item the region can only show part of is never shown: when
/// no item fits whole, the region shows nothing.
pub fn whole_items_only(items: &[(f32, f32)], available: f32) -> f32 {
    if !available.is_finite() || available <= 0.0 { return 0.0; }
    whole_fit(items, available).unwrap_or(available)
}

/// The height ending on the last whole item when the bottom edge would cut one, else `None`.
fn whole_fit(items: &[(f32, f32)], available: f32) -> Option<f32> {
    const SLACK: f32 = 0.5;
    let fit = items.iter()
        .filter(|(top, bottom)| top.is_finite() && bottom.is_finite() && *bottom <= available + SLACK && *bottom > 0.0)
        .map(|(_, bottom)| bottom.min(available))
        .fold(0.0_f32, f32::max);
    items.iter().any(|(top, bottom)| *top < available - SLACK && *bottom > available + SLACK).then_some(fit)
}

#[cfg(test)]
mod secession_tests {
    use super::{whole_items_height, Eight, SECESSION_COLUMNS};
    use crate::desktop::theme::Density;

    #[test]
    fn eight_columns_and_their_gutters_fill_the_measure() {
        for d in [Density::Comfortable, Density::Dense] {
            let g = Eight::of(964.0, d).expect("a usable measure");
            assert!((g.span(SECESSION_COLUMNS) - 964.0).abs() < 0.01, "eight spans fill the measure");
            assert!((g.span(3) + g.gutter + g.span(5) - 964.0).abs() < 0.01, "3 + 5 spans meet on a gutter");
            assert_eq!(g.span(0), g.span(1));
            assert_eq!(g.span(12), g.span(8));
        }
        assert_eq!(Eight::of(f32::NAN, Density::Comfortable), None);
        assert_eq!(Eight::of(40.0, Density::Comfortable), None);
    }

    #[test]
    fn a_region_ends_on_a_whole_item_instead_of_cutting_one() {
        let rows = [(0.0, 40.0), (40.0, 80.0), (80.0, 120.0)];
        assert_eq!(whole_items_height(&rows, 100.0), 80.0, "the third row would be cut");
        assert_eq!(whole_items_height(&rows, 200.0), 200.0, "everything fits");
        assert_eq!(whole_items_height(&rows, 120.0), 120.0, "an exact fit keeps the height");
        let scrolled = [(-30.0, 10.0), (10.0, 50.0), (50.0, 90.0)];
        assert_eq!(whole_items_height(&scrolled, 70.0), 50.0, "scrolled rows still end whole");
        assert_eq!(whole_items_height(&[(0.0, 400.0)], 100.0), 100.0, "a single tall item scrolls");
        assert_eq!(whole_items_height(&rows, f32::NAN), 0.0);
        assert_eq!(whole_items_height(&[], 90.0), 90.0);
    }
}
