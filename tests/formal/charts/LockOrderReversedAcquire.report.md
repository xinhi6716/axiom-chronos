# LockOrderReversedAcquire

The checker reached 1,012 states, more than the chart budget of 500, so the chart draws only the bug paths: 3 states and 2 arrows.

## IncreasingRank breaks
The shortest path has 2 steps:
0. Outside the locks
1. take the event log [when free]: Inside a critical section
2. refuse the request [rank would decrease]: Out-of-order request refused

## Rules that hold
NoWaitCycle, BoundedWait, NoChildUnderLock, FenceUnchanged

## What the model leaves out
- Two processes, one store and unit, and one successor. Each reservation transaction is atomic under store; the claims leaf only copies or changes one entry.
- The store gate and file lock are one rank. Time is discrete; only waiting consumes time. The peer can retain events across the deadline.
- Holder-file I/O, OS scheduling, crash/event replay and ACCEPT single-flight are outside this model. The live claims leaf has a separate Loom check.
- The build projection covers lock nesting in the engine, including Cargo's profile lock. It assumes child build commands do not re-enter engine operations on their own lane.

## Rerun
cargo test --locked --offline --test formal_models fixture_lock_order
