# LockOrderReversedAcquire

The checker reached 199 states and 370 steps. The chart draws 20 states and 58 arrows.
The chart does not draw 70 steps that stay in one chart state.

## NoWaitCycle breaks
The shortest path has 3 steps:
0. No lock held
1. claim takes claims p1: claim has claims p1
2. claim takes store: claim has claims p1, claim has store
3. receipt takes events: claim has claims p1, claim has store, receipt has events

## Rules that hold
NoChildUnderLock

## What the model leaves out
- Lock deadlines: D1's lock_timeout fallback is left out, so a wait cycle shows as a run that never ends.
- Which data each lock guards and what the runs write under it.
- More than three runs, and runs that repeat.
- The claims mutex inside one process is checked with loom, not here (cfg(loom)).
- D1's final form: round 3 may shrink or remove the claims mutex; the model is re-synced then.

## Rerun
cargo test --locked --offline --test formal_models fixture_lock_order
