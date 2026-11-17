mod common;

use axiom::{
    orch::{pause, supervise},
    seams::contracts::CODEX_INPUT_LIMIT,
};

#[test]
fn oversized_input_names_the_section() {
    let text = "亞".repeat(CODEX_INPUT_LIMIT - 4);
    assert!(supervise::preflight(&[("brief", "1234"), ("constraints", &text)]).is_ok());
    let result = supervise::preflight(&[("brief", "12345"), ("constraints", &text)]);
    assert!(
        result.is_err_and(|e| e.section == "constraints" && e.chars == CODEX_INPUT_LIMIT + 1 && e.limit == CODEX_INPUT_LIMIT),
        "reject the first section that crosses the total scalar-value limit"
    );
}

#[test]
fn pause_emits_no_git_operation() {
    let temp = common::temp();
    let held = pause::pause(temp.path());
    assert!(held.is_ok_and(|v| v["held"] == true), "hold must work in a store without a git checkout");
    assert_eq!(supervise::status(temp.path()).unwrap()["held"], true);
    assert_eq!(pause::resume(temp.path()).unwrap()["held"], false);
    assert_eq!(supervise::status(temp.path()).unwrap()["held"], false);
}

#[test]
fn stopping_an_absent_supervisor_is_idempotent() {
    let temp = common::temp();
    assert!(supervise::stop(temp.path()).is_ok(), "no live supervisor is a successful stop");
    assert!(supervise::stop(temp.path()).is_ok());
    assert_eq!(supervise::status(temp.path()).unwrap()["running"], false);
}
