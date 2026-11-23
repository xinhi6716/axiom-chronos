//! PO-74 oracles over the public handle. Coverage scans rows rather than reproducing
//! the implementation's binary searches. Bounds and empty use an end one too far;
//! coverage and scroll use an end one too early.
use axiom::desktop::components::controls::VirtualListHandle;

#[derive(Clone, Copy, Debug)]
pub enum Property {
    Bounds,
    Coverage,
    Scroll,
    Empty,
}
#[derive(Clone, Copy, Debug)]
pub enum End {
    Actual,
    TooFar,
    TooEarly,
}
pub const CONTROLS: [(Property, End); 4] = [
    (Property::Bounds, End::TooFar),
    (Property::Coverage, End::TooEarly),
    (Property::Scroll, End::TooEarly),
    (Property::Empty, End::TooFar),
];

#[derive(Clone, Debug)]
pub struct Case {
    pub heights: Vec<f32>,
    pub offset: f32,
    pub viewport: f32,
    pub overscan: usize,
    pub index: usize,
}

impl Case {
    pub fn check(&self, property: Property, end: End) -> bool {
        let mut handle = VirtualListHandle::variable(self.heights.clone());
        self.check_handle(&mut handle, property, end)
    }

    fn check_handle(&self, handle: &mut VirtualListHandle, property: Property, end: End) -> bool {
        let n = self.heights.len();
        let i = if n == 0 { 0 } else { self.index % n };
        let (offset, overscan) = if matches!(property, Property::Scroll) {
            handle.scroll_to(i, self.viewport);
            (handle.offset(), 0)
        } else {
            (self.offset, self.overscan)
        };
        let mut range = handle.visible_range(offset, self.viewport, overscan);
        range.end = match end {
            End::Actual => range.end,
            End::TooFar => range.end.saturating_add(1),
            End::TooEarly => range.end.saturating_sub(1),
        };
        match property {
            Property::Bounds => range.start <= range.end && range.end <= n,
            Property::Empty => n == 0 && range == (0..0),
            Property::Scroll => {
                n == 0
                    || !self.viewport.is_finite()
                    || !(self.heights[i] > 0. && self.heights[i] <= self.viewport)
                    || range.contains(&i)
            }
            Property::Coverage => {
                if !self.viewport.is_finite() || self.viewport <= 0. {
                    return true;
                }
                let start = if offset.is_finite() { offset.max(0.) } else { 0. };
                let mut top = 0.;
                self.heights.iter().enumerate().all(|(i, &h)| {
                    let bottom = top + if h.is_finite() { h.max(0.) } else { 0. };
                    let intersects = top < bottom && bottom > start && top < start + self.viewport;
                    top = bottom;
                    !intersects || range.contains(&i)
                })
            }
        }
    }
}

#[test]
fn four_controls_fail_on_the_real_handle_response() {
    for (prop, mutation) in CONTROLS {
        let mut case = Case {
            heights: vec![8., 0., f32::NAN, 16.],
            offset: 8.,
            viewport: 16.,
            overscan: 0,
            index: 3,
        };
        if matches!(prop, Property::Empty) {
            case.heights.clear();
        }
        assert!(case.check(prop, End::Actual), "real handle: {prop:?}");
        assert!(!case.check(prop, mutation), "off-by-one must falsify {prop:?}");
    }
}

#[test]
fn scroll_to_a_small_positive_last_row() {
    let case = Case {
        heights: vec![1., f32::EPSILON / 4.],
        offset: 0.,
        viewport: 1.,
        overscan: 0,
        index: 1,
    };
    assert!(
        case.check(Property::Scroll, End::Actual),
        "scroll_to(1) must show a positive fitting last row after cumulative f32 rounding"
    );
}

#[test]
fn scroll_to_keeps_a_fitting_row_visible_after_in_row_rounding() {
    let case = Case {
        heights: vec![22_694_334., 570.5, 325.75, 1.3194242e-18],
        offset: 0.,
        viewport: 548.5,
        overscan: 0,
        index: 3,
    };
    assert!(
        case.check(Property::Scroll, End::Actual),
        "rounding within the preceding row must not put the target below the viewport"
    );
}

fn check_small_domain(property: Property, end: End) -> Result<(), String> {
    const HEIGHTS: [f32; 6] = [0., 1., 2., 7.5, f32::NAN, f32::INFINITY];
    const GRID: [f32; 5] = [0., 0.5, 1., 2., 7.5];
    let scrolling = matches!(property, Property::Scroll);
    let offsets = if scrolling { &GRID[..1] } else { &GRID[..] };
    let max_overscan = if scrolling { 0 } else { 2 };
    let max_rows = if matches!(property, Property::Empty) { 0 } else { 6 };

    for count in 0..=max_rows {
        for mut digits in 0..HEIGHTS.len().pow(count) {
            let heights: Vec<f32> = (0..count)
                .map(|_| {
                    let height = HEIGHTS[digits % HEIGHTS.len()];
                    digits /= HEIGHTS.len();
                    height
                })
                .collect();
            let mut handle = VirtualListHandle::variable(heights.clone());
            let index_count = if scrolling { heights.len().max(1) } else { 1 };
            let mut case = Case {
                heights,
                offset: 0.,
                viewport: 0.,
                overscan: 0,
                index: 0,
            };
            for viewport in GRID {
                case.viewport = viewport;
                for &offset in offsets {
                    case.offset = offset;
                    for overscan in 0..=max_overscan {
                        case.overscan = overscan;
                        for index in 0..index_count {
                            case.index = index;
                            if !case.check_handle(&mut handle, property, end) {
                                return Err(format!("counterexample: {case:?}"));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn exhaustive_small_domain_holds() {
    for (property, _) in CONTROLS {
        assert_eq!(
            check_small_domain(property, End::Actual),
            Ok(()),
            "the public handle satisfies {property:?} throughout the small domain"
        );
    }
}

#[test]
fn exhaustive_small_domain_rejects_off_by_one() {
    for (property, mutation) in CONTROLS {
        let result = check_small_domain(property, mutation);
        assert!(
            result.as_ref().is_err_and(|why| why.starts_with("counterexample: ")),
            "the same small domain exposes off-by-one for {property:?}: {result:?}"
        );
    }
}
