# P3 reproduction, no fix

The two injected blocking mechanisms were reproduced on WSL. The historical fin hang trigger remains **unknown**. No production source or lock implementation changed.

The successful captures used workload commit `8a5337a1878115789d1684454fc3e7ce7d16d816`, based on `deddcbde6f8935f15b71820280b9488f14b70e75`. The final reducer also handles gdb's unqualified function names and the readiness scan's claims acquisition. `results.json` contains each in-flight thread, captured acquisition, source location and explicit missing-symbol flag. `artifacts.json` hashes the preserved raw evidence.

## Observed waits

For WSL slow git, `p3-00` waits for the fake git child in `dirty`, `src/orch/lifecycle.rs:235`, called under begin at line 729. The store holder record names `p3-00 begin`. Threads `p3-01` through `p3-05` wait for the claims mutex at line 597; `p3-06` through `p3-10` wait for it in finish at line 1092; the five `unit add --fixes` threads, `p3-11` through `p3-15`, wait for it in the readiness scan at line 471. All sixteen waits have captured source locations.

For WSL foreign events.lock, `p3-00` waits in `src/orch/events.rs:46`, reached from `release_claim` at `src/orch/lifecycle.rs:859`. The store holder names `p3-00 release_claim`; this path has taken claims at line 829 and store at line 830. The remaining fifteen threads wait on the claims mutex at the same begin, finish and readiness sites listed above. The foreign holder is a separate process using the same Rust file-lock API; its PID and start record are preserved.

On Windows, all sixteen calls are in flight at each injection capture. The store holder names begin or release_claim respectively, and the foreign events holder record is present. The individual acquisitions remain **unknown**: call entry and a holder record do not supply a thread stack. Windows thread dumps: **NOT_RUN**, no Windows debugger installed. No wait is inferred from the WSL result.

## Load, bound and controls

Each scenario starts from a fresh temporary copy of the supplied fin-copy: 170 historical units, plus 17 isolated fixture units. Only the copy's brief references are rebound: 169 briefs exist, while the already-verified historical unit `keys-2` has a missing brief and remains missing. Historical evidence and module definitions are retained. The original input hash is checked again after every scenario and was unchanged in all six successful runs. Raw hashes from the capture version used platform-specific Path sorting; the final implementation sorts relative path strings consistently across systems.

One workload process runs sixteen threads: six begin, five finish, five `unit add --fixes`; the events scenario substitutes one begin thread with release_claim. The public begin/finish wrappers exercise the same begin_inner/finish_inner used by codex_run. Finish uses a fake failed-worker report; the separate release fixture is seeded with verified evidence to exercise module_verified and the event append. No model CLI or real repository command executes. Fake route metadata only permits the fix commands to reach the normal readiness and write paths.

An independent Python supervisor has a 40-second workload deadline. Both injected holds remain active through the snapshot, approximately two seconds after all threads are launched; then the supervisor releases the injection. Each of the six scenarios completed all sixteen calls without errors. After release, Windows slow git/events recovered in 2.031/2.266 seconds; WSL recovered in 1.568/1.519 seconds. These are this run's recovery observations, not performance measurements or acceptance thresholds. The un-injected controls also completed. The watchdog mutation test disables the deadline check and fails its named assertion.

The fake git and events holder have their own coordination bounds; cleanup only terminates processes created by this supervisor. WSL uses gdb 12.1 `thread apply all bt`, with the clone under `~/r14/investigate-p3`, and disables DISPLAY/WAYLAND_DISPLAY. Raw captures are loaded into SQLite before reduction. The immutable raw files live in the assigned worker scratch, under `windows-2/` and `wsl-2/`; the failed exploratory attempts remain under `windows-1/` and `wsl-1/` and are excluded from the successful evidence table.

## Meaning and limits

Confidence: **confirmed** for the two injected waits and the captured lock retention; **unknown** for the original fin hang trigger. This is controlled fault injection, not an independent historical validation set. It does not demonstrate that fin encountered either injected condition, prove ABBA, or establish that the un-injected run can never hang. The events lock's unbounded API remains unchanged.

Pstack: **adapt** runtime-forensics and trace-forensics (PL-107/108/121/122/123): preserve live artifacts, prove the injected mechanism, query calls/frames with SQLite, map to source or flag missing symbols, and separate confirmed injection from historical hypothesis. No fix or app capture is included. The regression belongs to orch-core's later race_store work; D1's final form remains a round-3 decision.

## Re-run and verification

Use the worker protocol's environment and build target. Compile with `cargo test --locked --offline --no-fail-fast --test p3_repro --no-run`; supply the emitted test executable to `python tools/investigate/p3.py --binary <test-executable> --source-store <read-only-fin-copy> --output <new-scratch-directory>`. The Rust tests remain ignored in the ordinary suite; the Python supervisor invokes them explicitly with `--ignored --exact`.

Reproduce these frozen derived tables with `python tools/investigate/p3_reduce.py --scratch <assigned-worker-scratch> --output docs/investigation/data/p3`. The reducer asserts all six source copies stayed read-only, all sixteen calls completed per run without errors, and both WSL injection captures map every workload thread to a known acquisition and source.

Ten Python tests pass on Windows and WSL. The Rust runner compiles on both systems; its ordinary run reports two explicitly ignored manual tests. The six supervised manual scenarios pass. The full investigate ACCEPT, `cargo test --locked --offline --no-fail-fast --test investigation_report && python -m unittest discover -s tools/investigate -p "test_*.py"`, passes on Windows after investigate-core was merged into this branch: fourteen Rust tests and twenty-nine Python tests (review-fix round), including eleven P3 tests; results.json rows now carry identical typed keys.
