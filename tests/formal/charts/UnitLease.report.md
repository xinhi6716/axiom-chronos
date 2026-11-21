# UnitLease

The checker reached 73 states and 126 steps. The chart draws 6 states and 6 arrows.
The chart does not draw 68 steps that stay in one chart state.

## Rules that hold
StaleFinishRefused, StaleBeginRefused, InterruptionRecoverable, DoneStepNeverReruns, InterruptedNeverRetried

## What the model leaves out
- Time: a lease runs out at any moment, so renewal every 10 s and the 30 s expiry are not modelled.
- More than one unit, more than two attempts, and units with more than one side effect step.
- What a decision does with an interrupted step; the model stops when the step is interrupted.
- The worker's own work before the side effect, VERIFY, ACCEPT (including a new fence at ReadyAccept) and review.
- Process identity: a runner that dies never comes back, and pid reuse is not modelled.

## Rerun
cargo test --locked --offline --test formal_models fixture_unit_lease
