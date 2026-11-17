# LockOrder

The checker reached 3445 states and 4014 steps. The chart draws 9 states and 10 arrows.
The chart does not draw 2516 steps that stay in one chart state.

## Rules that hold
NoWaitCycle, IncreasingRank, BoundedWait, NoChildUnderLock, FenceUnchanged

## What the model leaves out
- Two processes, one store and unit, and one successor. Each reservation transaction is atomic under store; the claims leaf only copies or changes one entry.
- The store gate and file lock are one rank. Time is discrete; only waiting consumes time. The peer can retain events across the deadline.
- Holder-file I/O, OS scheduling, crash/event replay and ACCEPT single-flight are not simulated. In-process thread schedules need the real claims-leaf loom check after orch-core.

## Rerun
cargo test --locked --offline --test formal_models fixture_lock_order
