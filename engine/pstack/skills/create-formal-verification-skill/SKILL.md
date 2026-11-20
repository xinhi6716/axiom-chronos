---
name: create-formal-verification-skill
description: "Generate a project-local skill that formally verifies the code where a bug costs the most and tests reach the least, in any language, with whichever verification tool fits. Use for /create-formal-verification-skill, \"model-check this race\", \"prove this invariant\", or when concurrency, retries, state machines, parsers, or unsafe code need more than tests."
disable-model-invocation: true
---

Agree on the model boundaries, initial states, transitions and invariants. Check them with `cargo test --locked --offline --test formal_models --test formal_verify`. Keep a passing model, a broken variant with its shortest counterexample, and the coverage paths and tested revision.
