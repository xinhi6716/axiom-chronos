use axiom::orch;

#[path = "fixtures/orch_command_cost.rs"]
mod orch_command_cost;

#[test]
fn accept_p95_on_150_units() {
    orch_command_cost::p95_on_150_units(true);
}
