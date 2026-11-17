# UnitLeaseNoFencing

The checker reached 80 states and 152 steps. The chart draws 8 states and 12 arrows.
The chart does not draw 64 steps that stay in one chart state.

## StaleFinishRefused breaks
The shortest path has 5 steps:
0. Waiting for a runner
1. a runner takes the lease [while an attempt is left]: Claimed, work not started
2. the runner starts the side effect [while it lives]: Side effect running under a live lease
3. the lease runs out: Side effect running, lease lapsed
4. a new runner finds the step cut off [while an attempt is left]: Interrupted, waiting for a decision
5. a late result is recorded [after a new attempt started]: Done (a rule is broken)

## Rules that hold
DoneStepNeverReruns, InterruptedNeverRetried

## What the model leaves out
- Time: a lease runs out at any moment, so renewal every 10 s and the 30 s expiry are not modelled.
- More than one unit, more than two attempts, and units with more than one side effect step.
- What a decision does with an interrupted step; the model stops when the step is interrupted.
- The worker's own work before the side effect, VERIFY, ACCEPT and review.
- Process identity: a runner that dies never comes back, and pid reuse is not modelled.

## Rerun
cargo test --locked --offline --test formal_models fixture_unit_lease
