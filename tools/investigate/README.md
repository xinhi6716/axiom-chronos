# Investigation evidence tools

Python standard library only. No model, desktop, profiler or network process is
started. Inputs are read-only; output tables use logical relative sources and
each must be smaller than 1 MB. `p3*.py` and `data/p3/` belong to another worker.

Run from the repository root in the worker's prescribed Git Bash environment:

```sh
python tools/investigate/run.py --fin "$FIN_STORE" --beta "$BETA_STORE" --logs "$FIN_LOGS" --evidence "$PRESERVED_SCRATCH" --ab-dir "$AB_DIR" --repo . --matrix "$PSTACK_MATRIX" --output docs/investigation/data
cargo test --locked --offline --no-fail-fast --test investigation_report
python -m unittest discover -s tools/investigate -p 'test_*.py'
```

The directory arguments must be supplied explicitly. `$AB_DIR` is the fixed
ab-freeze `tools/ab` directory containing `score.py` and `tariff.json`. Once that
module merges, use the local directory. Before integration the worker can read
the dependency through that parameter without copying or editing its source.
The hashes in `inputs.json` identify the scorer and tariff actually used.

The preserved scratch directory is `evidence/scratch`, not the real store home.
The beta argument names the historical beta run export; the original evidence
copy contains only three beta support files, not its complete scorer input.
No input path is built into a test. Tests use temporary directories or committed
derived tables and never read a real home or external evidence store.

Individual entry points:

```sh
python tools/investigate/events.py "$FIN_STORE" --logs "$FIN_LOGS"
python tools/investigate/events.py "$BETA_STORE" --releases
python tools/investigate/sessions.py "$FIN_STORE" --logs "$FIN_LOGS" --ab-dir "$AB_DIR"
python tools/investigate/xcheck.py .
python tools/investigate/symbols.py . orch bridge
python tools/investigate/layers.py docs/investigation/data/source-crosscheck.json
python tools/investigate/timings.py "$SAMPLE_ARRAY_JSON" --repo .
python tools/investigate/wait_p99.py "$F0_FIRST_STORE"
```

`wait_p99.py` reads the full, unfiltered `events.jsonl` from a completed
F0 #1 capture. It checks every row against the Rust `Event` field types and
the locked `serde_json` decoder's string, number and nesting rules. A completed
export also requires newline-terminated records, unique JSON keys, contiguous
event sequences, nondecreasing `ts_ms`, and an explicit `unit` (string or null)
on each wait event. An invalid row prevents publication of the summary. Replay
pairs starts and notifications by unit, wait ID and attempt, and calculates
nearest-rank p99 from the recorded millisecond durations. An exit without a
finish and a wait still open are counted
separately from completions. A site with no completion has a null p99.
Sites with no recorded starts are absent. The JSON includes the source
journal's SHA-256. Check its coverage against watch's site table before
using it to replace provisional deadlines.

`events.py` first loads event/receipt records into in-memory SQLite, preserving
each physical input line and each failed transition. It joins in-flight ACCEPT
results by module and timestamp. Historical readbacks and overwritten final
verdict sidecars are explicitly weaker hypotheses. Classification rules inspect
diagnostics, not event-seq lookup tables. Every row retains its rule and sources;
none is automatically eligible for capability training. One ACCEPT failure can
create many transition rows. The lint trigger also counts distinct diagnostic
reference sets.

`sessions.py` uses the scorer's message deduplication and counters. Activity is
classified after merging all content blocks for a message id. A strict status
or wait classification requires all tools in that message to match; a decision
tool takes precedence. Everything else is unclassified. This is an observed
message classifier, not recovered `decision_pending`. Causal decision/idle cost
stays unknown. After-gap cache writes are observations, not a paired experiment.
Their pricing in `run.py` also uses the fixed scorer, including its cache tariff.

Codex reports contain cumulative attempt usage. `inputTokens` already includes
cached input, which must not be added again. Fresh/resumed means first-seen or
previously seen thread id within this export. It is not a randomized comparison;
without resumed observations or per-turn records those estimates stay null.

`timings.py` only replays samples. Tool call/result differences include bridge
and queue overhead. Failures remain counted separately and missing commands are
`NOT_RUN`; the inventory is read from baseline command dispatch source. Original
three-repeat beta ranges are historical claims without retained raw samples.
A controlled 150-unit profile requires separate authorization under the worker
protocol's prohibition on performance measurements.

`xcheck.py`/`symbols.py` are an independent lexical cross-check, not an AST or
alias resolver. They mask strings/comments, handle grouped crate paths and
recognize the binary's `axiom::` paths. `layers.py` uses the round-2 ruled order.
Authoritative alias-aware counts and the architecture ratchet belong to
arch-metrics. The audit preserves all 168 playbook and 28 principle matrix rows;
partial mechanisms and deviations retain their baseline qualifiers.

The report lists future engine regressions as planned and `NOT_RUN`. The Rust
validator checks its section order, module ids, named regressions, six-goal
effects and proof/source/confidence fields, plus mutation controls and the
derived coverage invariants. A passing structure test does not complete P3,
independent review, missing usage recovery or a controlled performance run.

`release_review.json` holds the second reader's per-sequence reading of the
original release reasons (immediate refusal, contributing cause, reader class,
disposition, note), keyed by seq and bound to each reason's sha256.
`release_classes.json` freezes the historical and Round 4 adjudicated classes
by sequence. `events.py --releases` reads both files beside the module and
rejects missing classes, duplicate sequences and mismatched reader hashes.
`run.py` records both file hashes in `inputs.json` on recomputation. It also
passes the fin wish id to `sessions.attribute_sessions`, which labels every log
session attributed, mention_only or unrelated, and `cost_by_attribution` prices
each class apart from the all-logs total. Failure rows carry `matched_gate`
(null when no deps::/tokens:: gate matched). `p3_reduce.py` rewrites
`data/p3/results.json` with the same typed keys on every thread row.
