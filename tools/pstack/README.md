# Pstack drift guard

The Rust guard is included by `tests/pstack_drift.rs`. It uses existing locked
dependencies and never fetches or runs the upstream scripts. The small Python
unittest adapter preserves the required `PY(tools/pstack)` acceptance entry point;
all domain checks and assertions run in Rust.

Run with the worker protocol's Cargo environment:

```sh
cargo test --locked --offline --no-fail-fast --test pstack_drift fixture_
python -m unittest discover -s tools/pstack -p 'test_*.py'
```

Integration and release own these gates:

```sh
cargo test --locked --offline --no-fail-fast --test pstack_drift -- --ignored real_tree_
cargo test --locked --offline --no-fail-fast --test pstack_drift -- --ignored release_
```

`real_tree_emit_unit_hashes` verifies the unit hashes and writes them when
`AXIOM_PSTACK_EMIT` names an output file.
The integration and release gates require the repository's `third_party/pstack`.
A missing tree is a failure. Enumeration excludes the local
`SOURCE.json` wrapper, which authenticates every other file by raw-byte SHA256.
Unit hashes normalize CRLF; Markdown units also strip trailing line whitespace.
Directory units hash sorted `relative/path sha256` lines joined by LF.

The map reader supports the contract's TOML subset: double-quoted strings,
booleans, unsigned integers, arrays, inline tables, `[units]`, `[external]`,
`[[entry]]` and `[[rust_port]]`. Unsupported syntax, duplicate keys and incomplete
values fail. Other owner fragments cannot supply the global crosswalk.

Each PM-42 `[[rust_port]]` has `upstream` relative to the Pstack root, the raw
`sha256` of that upstream test file, a `port` Rust test reference and `state`.
Only `ported` passes the guard. All three watch-pr upstream files are mandatory
when PM-42 is mapped. They link to the reviewed suites executed by
`cargo test --locked --offline --test no_silent_waits watch_pr_port_tests::watch_pr_`.
PM-42 names all eight watch cases for release evidence. Pstack 0.15.43 deleted
check-plan.test.ts, so no check-plan port remains; the Rust plan lint stays a
Chronos check (PL-053, AM-2026-11-25-193).

Every map entry must be linked by a unit that still exists. An entry whose units
upstream removed fails as orphaned until it is re-pointed or retired.

For the upstream gate, CI first obtains the current manifest from
`https://raw.githubusercontent.com/cursor/plugins/main/pstack/plugin.json` using
its existing network step, then passes its JSON content in
`AXIOM_PSTACK_UPSTREAM_JSON`:

```sh
cargo test --locked --offline --no-fail-fast --test pstack_drift -- --ignored ci_upstream_version_is_current
```

No payload, malformed versions, or a newer version fail. No network operation
runs during Cargo tests. Scheduling and fetching belong to release's CI workflow.

Release requires a clean Git tree and `AXIOM_PSTACK_EVIDENCE` pointing to a JSONL
export of accept-gate's full evidence. PB-53 requires Windows evidence for each
applicable named test in the 3.0 release.

```json
{"test":"tests/example.rs::enforces_rule","platform":"windows","commit":"<40-character HEAD>","status":"green","exit_code":0,"skipped":0}
```

The latest record for that test and commit wins. A failure or skip supersedes
an earlier green. Missing commit, exit code or skip counts fail.
The evidence file should live outside the repository. Release readiness must
also list named-assertion RED evidence under `## Fail-first evidence`. Each row
has the exact test reference, stub tree, `FAIL` result and assertion, in that
order. List each deviation's id, reason and ruling under `## Pstack adoption`.
R13 authorizes specific rows and their full or partial deviation types under
D11 and the later Plan B rulings. Partial deviations retain their named
mechanism tests.

PB-51 and PB-52 allow specific planned Pstack and Potato rows to defer to 3.1.
Each deferral needs its approved owner, `release = "3.1"`, and `ruling = "PB-51"` or
`"PB-52"` in the map. Record each deferral once in the release-readiness section
`## Planned (3.1)` using these columns.

| Row | Owner | Release | Ruling |
| --- | --- | --- | --- |
| PL-034 | ab-run | 3.1 | PB-51 |

Release fails for any planned map row outside the approved 3.1 scope and for
any readiness row without a corresponding approved planned map entry. The
validator reads standalone four-column Markdown tables under the matching H2.
Code blocks and raw HTML containers cannot supply release evidence.

The source matrix and the 809-unit fixture `units-0.15.48.txt` are frozen inputs.
Core ruling AM-2026-11-25-193 regenerated them for Pstack 0.15.48 and added the
SK-59 (reframe) and SK-60 (worker.md) rows.
PB-11's separate Potato check runs with `cargo test --locked --offline --test
potato_map`. It expects the core-generated `engine/pstack-map/potato.toml` with
146 `[[entry]]` records. Adopted or adapted rows link an existing test under
`src/` or `tests/`. An ignored test counts only with a manual runner entry in
`engine/arch/ignored.toml`. F6 checks the same index and applies the release
deferral rule to every planned Potato row.
