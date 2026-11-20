---
name: statechart
description: "Check a TLA+ model of a system that moves between states, such as a product flow, a protocol, or a service, and draw it as a Mermaid statechart. The report gives the shortest path to each state that breaks a rule. Use for /statechart, or to show a bug as a path through states."
disable-model-invocation: true
---

Run `cargo test --locked --offline --test formal_models --test formal_verify --test statechart`. Use the Rust explicit-state checker’s recorded graph to write `chart.mmd` and the shortest trace for each broken rule. Label states and edges in the reader’s words and bracket transition conditions. Report model limits and the rerun command.
