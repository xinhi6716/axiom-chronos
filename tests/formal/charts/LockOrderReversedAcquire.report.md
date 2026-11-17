# LockOrderReversedAcquire

The checker reached 1010 states and 1179 steps. The chart draws 10 states and 14 arrows.
The chart does not draw 683 steps that stay in one chart state.

## IncreasingRank breaks
The shortest path has 2 steps:
0. Outside the locks
1. take the event log [when free]: Inside a critical section
2. refuse the request [rank would decrease]: Out-of-order request refused

## NoWaitCycle breaks
The shortest path has 2 steps:
0. Outside the locks
1. take the event log [when free]: Inside a critical section
2. enter the store [when free]: Inside a critical section

## Rules that hold
BoundedWait, NoChildUnderLock, FenceUnchanged

## What the model leaves out
- Two processes, one store and unit, and one successor. Each reservation transaction is atomic under store; the claims leaf only copies or changes one entry.
- The store gate and file lock are one rank. Time is discrete; only waiting consumes time. The peer can retain events across the deadline.
- Holder-file I/O, OS scheduling, crash/event replay and ACCEPT single-flight are not simulated. In-process thread schedules need the real claims-leaf loom check after orch-core.

## Rerun
cargo test --locked --offline --test formal_models fixture_lock_order
