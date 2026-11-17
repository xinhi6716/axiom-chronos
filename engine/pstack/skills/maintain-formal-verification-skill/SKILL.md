---
name: maintain-formal-verification-skill
description: "Bring a project's formal verification back in line with the code after the code changes: find the commits that touched verified code, update the model, harness, or properties to describe the code as it is now, rerun, and say whether each failure is drift in the verification or a bug in the code. Use for /maintain-formal-verification-skill, \"is the model still true to the code\", or after merges and refactors that touched verified code without rechecking it."
disable-model-invocation: true
---

Rerun `cargo test --locked --offline --test formal_models --test formal_verify --test statechart`. Compare coverage paths and tested revision against the implementation. Use the observed trace to distinguish model drift from a defect. Retain the known broken variant and report what remains unchecked.
