//! PO-74: a public-handle regression suite; no window is needed.
#![cfg(feature = "app")]

#[path = "formal/list_properties.rs"]
mod properties;

use properties::{Case, End, Property};
use proptest::{
    prelude::*,
    test_runner::{TestCaseError, TestError, TestRng, TestRunner},
};

fn dimension() -> impl Strategy<Value = f32> {
    prop_oneof![4 => any::<f32>(), 4 => (0..4096u16).prop_map(|n| n as f32 / 4.),
        1 => Just(0.), 1 => Just(f32::NAN), 1 => Just(f32::INFINITY), 1 => Just(f32::NEG_INFINITY)]
}

fn cases() -> impl Strategy<Value = Case> {
    (
        prop::collection::vec(dimension(), 0..40),
        dimension(),
        dimension(),
        prop_oneof![Just(0usize), Just(usize::MAX), 0..64usize],
        any::<usize>(),
    )
        .prop_map(|(heights, offset, viewport, overscan, index)| Case {
            heights,
            offset,
            viewport,
            overscan,
            index,
        })
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn visible_range_covers_viewport_any_heights(case in cases()) {
        prop_assert!(case.check(Property::Bounds,End::Actual));
        prop_assert!(case.check(Property::Coverage,End::Actual));
    }
    #[test]
    fn scroll_to_shows_row(case in cases()) {
        prop_assert!(case.check(Property::Scroll,End::Actual));
    }
    #[test]
    fn zero_rows_give_empty_range(mut case in cases()) {
        case.heights.clear();
        prop_assert!(case.check(Property::Empty,End::Actual));
    }
}

#[test]
fn broken_variant_fails() {
    let config = ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    };
    let rng = TestRng::deterministic_rng(config.rng_algorithm);
    let mut runner = TestRunner::new_with_rng(config, rng);
    for (property, mutation) in properties::CONTROLS {
        let strategy = (1..32usize, 1..1024u16, any::<usize>()).prop_map(|(n, h, index)| Case {
            heights: vec![f32::from(h); n],
            offset: 0.,
            viewport: f32::from(h),
            overscan: 0,
            index,
        });
        let result = runner.run(&strategy, |mut case| {
            if matches!(property, Property::Empty) {
                case.heights.clear();
            }
            if matches!(property, Property::Bounds) {
                case.overscan = usize::MAX;
            }
            if case.check(property, mutation) {
                Ok(())
            } else {
                Err(TestCaseError::fail("off-by-one"))
            }
        });
        assert!(
            matches!(result, Err(TestError::Fail(ref why,_)) if why.message() == "off-by-one"),
            "off-by-one must falsify {property:?}: {result:?}"
        );
    }
}
