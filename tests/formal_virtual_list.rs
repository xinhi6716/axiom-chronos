//! PO-74: a public-handle regression suite; no window is needed.

#[test]
fn broken_variant_fails() {
    for property in ["bounds", "coverage", "scroll", "empty"] {
        assert!(off_by_one_witness(property), "off-by-one must falsify {property}");
    }
}

fn off_by_one_witness(_: &str) -> bool { false }
