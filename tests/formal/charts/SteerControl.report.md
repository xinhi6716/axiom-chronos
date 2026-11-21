# SteerControl

The checker reached 128 states and 363 steps. The chart draws 8 states and 20 arrows.
The chart does not draw 85 steps that stay in one chart state.

## Rules that hold
OneSteeringClient, NoInterjectionLost

## What the model leaves out
- More than one wish and more than two clients.
- The transport: a request either arrives whole or not at all.
- What an interjection says; only that it arrives.
- At most two interjections in a run.
- Rejected requests and idempotent retries with no state change, and I/O failures.

## Rerun
cargo test --locked --offline --test formal_models steer_handover
