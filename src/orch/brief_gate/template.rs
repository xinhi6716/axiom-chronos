use super::*;

pub(crate) fn brief_template() -> String {
    let [paths, file_map, interfaces] = CONTEXT_FIELDS;
    let command = "cargo test --locked --offline --test smoke";
    let example_paths = "src/component.rs tests/smoke.rs";
    let shapes = CONTRACT_SHAPES.map(str::trim).join(", ");
    let cargo = verify::CARGO_RULE;
    format!(
        "Use one brief per unit, at most {CODEX_INPUT_LIMIT} characters.\n\
         When the saved plan has a wish restatement, {RESTATEMENT_RULE}.\n\
         SCOPE lists only editable paths. With a plan-backed module, SERVES must name a plan item owned by the module.\n\
         CONTRACT must name a data shape ({shapes}). {STATE_RULE}. An {NEGATIVE_RULE}. PLAYBOOK {REPRO_RULE}.\n\
         Indent {paths}, {file_map}, {interfaces} and {GRAPH_PACKET} under CONTEXT. \
         Copy all module paths into both {paths} and {file_map}, all dependencies into {interfaces}, and include a nonempty graph packet. \
         Include applicable AMENDMENT lines or the CONTRACT_BUDGET reference.\n\
         TEST_MATRIX rows are unique id | kind | file::case | assertion | command. Each file belongs to SCOPE. \
         {VERIFY_RULE}: at least one row's command is one whole VERIFY step and runs that row's file. {cargo} \
         Separate portable VERIFY steps with &&.\n\n\
         Example for component (SERVES A01, no dependencies):\n\
         ~~~text\n\
         {RESTATED_GOAL} Test the component\n\
         GOAL The component reports readiness.\n\
         SCOPE {example_paths}\n\
         VERIFY {command}\n\
         SERVES A01\n\
         CONTRACT\n\
         fn run() returns the readiness status.\n\
         TEST_MATRIX\n\
         readiness | behaviour | tests/smoke.rs::reports_status | Reports ready for a valid input | {command}\n\
         CONTEXT\n  {paths} {example_paths}\n  {file_map} {example_paths}\n  {interfaces} none\n  {GRAPH_PACKET} src/component.rs owns run().\n\
         ~~~\n"
    )
}
