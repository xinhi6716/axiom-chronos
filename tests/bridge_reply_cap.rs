use axiom::{bridge::call_body, orch::summary::MAX_REPLY_BYTES};
use serde_json::json;

#[test]
fn reply_byte_cap_measures_whole_bridge_value() {
    let mut at_limit = false;
    let mut over_limit = false;
    for n in 3800..4200 {
        for extra in ["x", "\n"] {
            let wire = call_body(|| Ok(json!({"text": "x".repeat(n), "extra": extra})));
            let size = serde_json::to_vec(&wire).unwrap().len();
            at_limit |= size == MAX_REPLY_BYTES;
            over_limit |= size == MAX_REPLY_BYTES + 1;
        }
    }
    assert!(at_limit, "the serialized bridge response can exactly fill the cap");
    assert!(over_limit, "the next byte is outside the cap");
}
