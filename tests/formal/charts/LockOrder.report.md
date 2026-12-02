# LockOrder

The checker reached 3,447 states, more than the chart budget of 500, so the command wrote no chart.mmd.

## Rules that hold
NoWaitCycle, IncreasingRank, BoundedWait, NoChildUnderLock, FenceUnchanged

## What the model leaves out
- Two processes, one store and unit, and one successor. Each reservation transaction is atomic under store; the claims leaf only copies or changes one entry.
- The store gate and file lock are one rank. Time is discrete; only waiting consumes time. The peer can retain events across the deadline.
- Holder-file I/O, OS scheduling, crash/event replay and ACCEPT single-flight are outside this model. The live claims leaf has a separate Loom check.
- The build projection covers lock nesting in the engine, including Cargo's profile lock. It assumes child build commands do not re-enter engine operations on their own lane.

## Rerun
cargo test --locked --offline --test formal_models fixture_lock_order
