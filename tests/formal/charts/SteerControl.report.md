# SteerControl

The checker reached 126 states and 285 steps. The chart draws 4 states and 7 arrows.
The chart does not draw 123 steps that stay in one chart state.

## Rules that hold
OneSteeringClient, NoInterjectionLost

## What the model leaves out
- More than one wish and more than two clients.
- The transport: a request either arrives whole or not at all.
- What an interjection says; only that it arrives.
- At most two interjections in a run.

## Rerun
cargo test --locked --offline --test formal_models steer_handover
