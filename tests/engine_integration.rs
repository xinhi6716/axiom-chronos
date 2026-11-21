use axiom::orch;

#[path = "fixtures/orch_command_cost.rs"]
mod orch_command_cost;

#[test]
#[ignore = "engine-integration ACCEPT after the accept-gate A11 fix (AM-2026-11-21-05)"]
fn accept_p95_on_150_units() {
    orch_command_cost::p95_on_150_units(true);
}
