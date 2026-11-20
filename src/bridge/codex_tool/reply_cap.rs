use crate::{bridge::server::call_body, orch::summary::MAX_REPLY_BYTES};
use serde_json::json;

#[test]
fn reply_byte_cap_measures_whole_bridge_value() {
    let mut at_limit = false;
    let mut over_limit = false;
    for n in (MAX_REPLY_BYTES / 2 - 300)..=MAX_REPLY_BYTES / 2 {
        for extra in ["x", "\n"] {
            let value = call_body(|| Ok(json!({"text":"x".repeat(n), "extra":extra})));
            let size = serde_json::to_vec(&value).unwrap().len();
            at_limit |= size == MAX_REPLY_BYTES;
            over_limit |= size == MAX_REPLY_BYTES + 1;
        }
    }
    assert!(at_limit, "a whole bridge envelope can sit exactly at the limit");
    assert!(over_limit, "the first byte over the limit includes both reply copies");
}
