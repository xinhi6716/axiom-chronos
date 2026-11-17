# LockOrder

The checker reached 187 states and 338 steps. The chart draws 18 states and 50 arrows.
The chart does not draw 68 steps that stay in one chart state.

## Rules that hold
NoWaitCycle, NoChildUnderLock

## What the model leaves out
- Lock deadlines: D1's lock_timeout fallback is left out, so a wait cycle shows as a run that never ends.
- Which data each lock guards and what the runs write under it.
- More than three runs, and runs that repeat.
- The claims mutex inside one process is checked with loom, not here (cfg(loom)).
- D1's final form: round 3 may shrink or remove the claims mutex; the model is re-synced then.

## Rerun
cargo test --locked --offline --test formal_models fixture_lock_order
