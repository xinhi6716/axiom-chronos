# UnitLeaseNoFencing

The checker reached 68 states and 119 steps. The chart draws 7 states and 8 arrows.
The chart does not draw 54 steps that stay in one chart state.

## StaleFinishRefused breaks
The shortest path has 4 steps:
0. Waiting for a runner
1. a runner takes the lease [while an attempt is left]: Claimed, work not started
2. the runner starts the side effect [while it owns the current lease]: Side effect running under a live lease
3. the lease runs out [while ownership is live]: Side effect running, lease lapsed
4. a late result is recorded [after ownership is lost]: Done (a rule is broken)

## Rules that hold
StaleBeginRefused, InterruptionRecoverable, DoneStepNeverReruns, InterruptedNeverRetried

## What the model leaves out
- Time: a lease runs out at any moment, so renewal every 10 s and the 30 s expiry are not modelled.
- More than one unit, more than two attempts, and units with more than one side effect step.
- What a decision does with an interrupted step; the model stops when the step is interrupted.
- The worker's own work before the side effect, VERIFY, ACCEPT (including a new fence at ReadyAccept) and review.
- Process identity: a runner that dies never comes back, and pid reuse is not modelled.

## Rerun
cargo test --locked --offline --test formal_models fixture_unit_lease
