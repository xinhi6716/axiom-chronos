# Engine benchmark harness

Python 3.12, standard library only. The CLI creates a synthetic 150-unit Rust
repository and isolated AXIOM_HOME/AXIOM_DATA_HOME/CODEX_HOME per repeat. All model
commands resolve to the existing scripted Codex fake; no live model is used.
Read-only orch calls, fake-worker dispatch and ACCEPT are retained in
`run-*/calls.jsonl`. Stores, receipts, reports and scorer output are retained too.
The workload checks the fake-written file contents and records deterministic
passing reviewer verdicts against each unit's actual review-pack tree. These
scripted reviews perform no Claude inference; a complete scripted-review marker
therefore establishes known zero Claude tokens when no assistant logs exist.
No cleanup of evidence is automatic. Use a fresh output directory for every run.

```text
python tools/bench/bench.py --axiom <exe> --out <new-dir> --repeats 30 --method method.json
python tools/bench/gate.py --base <base-exe> --change <change-exe> --base-tree <base-checkout> --out <new-dir> --method method.json
```

The default scorer and tariff come from `tools/ab/score.py` and `tariff.json`.
Their `load_run(store, logs)` and `score(run, tariff)` APIs are the salvage
contract. Missing imports, missing token evidence, unknown usage and unfinished
work remain explicit errors. Tests pass an isolated fake scorer; ab-freeze must
merge before a real build can be evaluated. Claude tokens are summed from the
scorer's deduplicated assistant messages (including cache writes), or its token
totals when provided. Codex totals, busy share and concurrency come from score.
Every receipt-derived readiness wait is retained alongside the scorer's p95.

`method.json` accepts a preregistered `claim`, `toolchain`, `warm_or_cold`,
`limiter`, `profile_artifact`, `tuning`, `workers`, `decision_threshold`,
`noise_floor`, and `checklist`. The result's `declared` paths identify the
supplied descriptions and settings, including the claim and checklist.
Each repeat records the time outside the parallel dispatch and review region
(`serial_ms`), the ACCEPT call (`component_ms`) and total workload time
(`end_to_end_ms`). The result derives `serial_fraction` and `end_to_end_share`
as the medians of the respective per-repeat fractions. The gate verifies
both against raw timings and reconciles the ACCEPT and total metric samples.
Input fractions have no effect on the measured results.
Each of the seven checklist keys (`limiter`, `tuning`, `limits`, `errors`,
`repeats`, `end_to_end`, `work`) is an object with a nonempty `answer` and
`evidence` pointers into the result. The required method fields, in the same
order, are `limiter`, `tuning`, `serial_fraction`, `error_count`, `repeats`,
`end_to_end_share`, and `work_count`. Each question accepts only its relevant
fields.
The profile is a separate run; the harness never invents a limiter or tuning
evidence. `fixtures/vetted.json` illustrates the schema with synthetic values;
its figures are test data, not measurement results or independent acceptance.

Each result has every sample, nearest-rank p50/p95/p99, spread, units, the claim
and its timestamp, harness hash, per-run timestamp/load/core count, error count
and verified work count. Unix records the one-minute load average. Windows
samples `GetSystemTimes` over a 100 ms interval and records busy logical cores
and the sample duration. Both load sources use the half-core-count busy threshold.
On Windows hosts with over 64 logical processors, the gate reports that load
across processor groups is unavailable and returns inconclusive. The ab-run
owner tracks machine-wide sampling for that topology in the review amendment.
Registration is written before calls. The fingerprint covers bench.py, gate.py,
compiler.py and the reused fake Codex implementation, checked again every run.

Set `run_timeout_s` in `method.json` to freeze a positive deadline per repeat.
Omit it or set it to null for an unbounded repeat. The deadline covers the
workload from setup through ACCEPT. On expiry the harness stops the active
command tree, records a timeout and retains call output. It excludes the entire
timed-out repeat from metrics and scoring.

The gate runs A,B,A,B in fresh directories, at least five runs per side (30 by
default). It snapshots only `<base-tree>/tools/bench/limits.json` before any
work and checks that snapshot again afterwards. The change tree's limits are
never consulted. Existing metrics use frozen ratios; new metrics need frozen
absolute budgets and matching units/scenarios. For an explicit end-to-end
speedup claim, set `speedup_kind` to `parallel` or `component` and supply
`claimed_speedup` as a multiplier greater than 1. The parallel bound is
`1 / (serial_fraction + (1-serial_fraction)/workers)`. The ACCEPT component
bound is `1 / (1-end_to_end_share)`. Both use measured baseline fractions.
Claims must also clear the measured end-to-end improvement threshold and
match or fall below the observed median gain. A supplied multiplier without
a kind uses the parallel bound. Ordinary metric comparisons use the frozen
regression rules and observed variation.
An equal pair passes the regression check with `no measurable difference`.
`compare(..., require_faster=True)` requires non-overlapping sample ranges and
an improvement beyond the run-to-run spread and the decision/noise floors.
Inconclusive always exits 1.

Performance units can call the same numbers gate:

```text
python tools/bench/gate.py --validate-unit <evidence-root>/unit.json --base-tree <base-checkout>
```

`unit.json` names relative `baseline`, `after`, and `profile` files, optionally
`require_faster`. Both results must name that profile in
`method.profile_artifact`. Supply the trusted base checkout as `--base-tree`.
The gate reads its `tools/bench/limits.json` and reports the SHA-256. Unit-level
limits and limits within the evidence root are rejected. Empty, missing, escaping
or unvetted artifacts refuse done. The engine/playbook/release owners must wire
this seam into their gates;
bench does not own those paths. A valid JSON response carries verdict and passed;
only passed=true exits 0.

The optional `bench.py --build-command '["cargo","build","--locked","--offline"]'`
adds a coupled-crate concurrency probe. Cargo invocations, including rustup
wrappers, must name the executable and both flags in separate arguments. The
probe refuses Cargo embedded in shell command strings. Each worker gets its own
target; RUSTC_WRAPPER records actual compiler PIDs, excluding version/metadata
queries, and requires N simultaneous compilers and no unclosed intervals.
Per-PID logs avoid cross-process append races. The worker tests this with fake
compiler commands and a barrier; actual compilation/performance runs belong to
ab-run and are not run by this module. This probe tests supplied commands with
separate targets; scheduler target allocation is an engine integration check.

Validation:

```text
python -m unittest discover -s tools/bench -p "test_*.py"
cargo test --locked --offline --no-fail-fast --test perf_claims
```
