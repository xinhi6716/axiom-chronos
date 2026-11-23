---
name: verify-chronos
description: "Drive the real Chronos desktop app (Windows, GPUI) the way a user does, on a secondary or offscreen window, and capture evidence. Use to prove a UI change works in the running app, to screenshot a view or capture target, or to read the perf and stderr logs of a live instance. Not for unit or layout tests, which run in process."
---

# verify-chronos

Chronos is a native Windows desktop app. A user touches its window with the mouse, keyboard and wheel. `desk-drive` (tests/desktop-smoke/src/bin/desk_drive.rs) drives one isolated instance the same way, over `isolation_support`: posted window messages only, never the cursor, never focus, never the primary display.

Windows only. On other systems `desk-drive` lists its groups and parses arguments, and every driving command refuses.

## Launch

Build the app from the tree under test, then start an isolated instance:

```
cargo build --release --features app --bin chronos
cargo run --manifest-path tests/desktop-smoke/Cargo.toml --bin desk-drive -- --exe target/release/chronos.exe health relaunch
```

`--exe` (or `DESK_DRIVE_EXE`) names the built executable; without it `target/release/chronos.exe` of the checkout is used. `--session DIR` (or `DESK_DRIVE_DIR`) picks the session directory; the default is `%TEMP%/axiom-desk-drive`. The session directory holds `session.json` (pid, process creation time, exe, scratch home, perf and stderr logs, placement), `home/` (a throwaway AXIOM_HOME), the logs and `evidence/`.

`relaunch` starts the app with `--demo --perf-log <dir>/perf.jsonl`. Arguments after `--` go to the app: `health relaunch -- --light --english --size 1280x800`. The window is placed on a secondary display, or offscreen when only the primary exists; the placement is printed.

Ready means the app drew its real content, not that the process exists:

```
desk-drive perf wait-ready --timeout 30
```

It waits for `first_frame` and then `content_ready` in the perf log, fails if the app exits first, and fails on timeout. Do not sleep and hope.

Only one instance is managed per session directory. `relaunch` refuses while the recorded one is alive: refusing to double-drive beats corrupting a session.

## Doctor

Read-only. Run it first whenever anything looks off.

```
desk-drive health doctor
```

It reports `ok:` or `FAIL:` for the process (pid and creation time match the record), build identity, window isolation and the perf log. Build identity compares `engine::binary_id` of the running process image with `binary_id` of the built exe and refuses with `stale_build`, naming both ids. A stale build means the running app is not the code under test: relaunch from the new build. Window isolation fails if any window of the process touches the primary display or the process holds the foreground.

## Drive

Every command re-checks the instance (alive, not stale, isolated) before it touches it.

| Group | Commands |
| --- | --- |
| inspect | `info`, `screenshot [out.png]`, `targets` |
| navigate | `open <target> [--state live\|empty\|error]` |
| act | `click <x> <y>`, `wheel <delta>`, `key <name>`, `type <text>` |
| perf | `record`, `wait-ready [--timeout secs]` |
| logs | `tail [lines]` |
| health | `doctor`, `cleanup`, `relaunch [-- app args]` |

`inspect targets` lists the registered capture targets (run, memory, usage, palette, composer, wishes, mini, settings, session, research.*, paper.*, storage, chat, quick, plaza, routine and more). `navigate open` restarts the instance into that target, because the app opens a target at launch. The previous instance's logs go to `evidence/`. Posted input and screenshots use the window for the session's launch target. For `mini`, both require the Mini window even when the main window is visible. Click coordinates are client-area pixels of the selected window. Key names include enter, escape, tab, backspace, space, delete, home, end, pageup, pagedown, arrows, a-z, 0-9 and f1-f12.

There is no eval and no internal setter. State changes only through the input a user could give, so a proof exercises the real path.

The feature map is in `features/README.md`. A proof that drives one convenient entry point is incomplete when the map lists others.

## Evidence

A proof is the action and the state it caused:

- `inspect screenshot` writes a PNG into `<session>/evidence/shot-NNN.png` and prints its sha256. It refuses a blank or splash-only image, so a screenshot taken before `content_ready` fails instead of passing.
- `perf record` prints frame counts, whether `content_ready` was reached and the worst input-to-pixel latency.
- `logs tail` shows the app's stderr; an `unregistered target` line means the target does not exist.
- Check side effects (files in `<session>/home`, perf records) next to what is visible.

Do not claim a view works from a screenshot alone: pair it with the `perf record` line and the doctor output of the same run.

## Cleanup

```
desk-drive health cleanup
```

Stops exactly the recorded pid, and only if its creation time still matches (never by process name), stops the service the instance started, removes the scratch `home/`, and copies `perf.jsonl`, `stderr.log` and `session.json` into `evidence/`. Evidence is never deleted: screenshots and logs survive cleanup. Cleanup after every failed run too, so no instance is stranded. If the process will not stop, cleanup fails and keeps `session.json` so it can be retried.

## Helpers

- `desk-drive groups` lists the six groups; `desk-drive help` prints every command.
- Manual runners (Windows, quiet machine, no window on the primary display; registered in engine/arch/ignored.toml and run by captures-final):
  `cargo test --locked --offline --manifest-path tests/desktop-smoke/Cargo.toml --test desk_drive -- --ignored six_groups_drive_isolated_instance proving_run_keeps_evidence_after_cleanup`
- The CLI parsing, session record, log tail, perf summary and evidence-keeping cleanup run without the app in `--test desk_drive`.

The verification engine reads the `desktop` driver in `driver.json`. Put the built `desk-drive` binary on PATH. In the verification context the driver builds Chronos from the candidate tree it runs in (`cargo build --locked --release --features app --bin chronos`) and drives only the executable cargo reports for that tree. It refuses `DESK_DRIVE_EXE`, so a stale or foreign build cannot prove the candidate. The engine supplies `AXIOM_VERIFY_OUT` and `AXIOM_VERIFY_FEATURE` for each run. The driver opens that feature, waits for readiness, posts Tab, and captures `chronos.png` in the run directory. Its evidence command prints one JSON object describing the observed frame and reporting `writes: false` for the read-only Tab journey. A supervisor watches the session from launch through exit. A recorded window violation fails evidence and cleanup.

For a prototype arena, pass the active frame scratch as `--session` and the single switcher as `--exe`. Run `inspect prototype <scope> <label> <artifact>` once per labelled observation. The switcher runs with read-only staged inputs and a private writable output directory. It receives `--scope`, `--variant`, `--capture`, and the isolated `--place`. It must select the variant, write the observation at the requested path, and exit successfully. After the isolation check passes, the driver publishes the observation to the frame and emits its scoped SHA-256 receipt on stdout.

## Proving run

`desk_drive::proving_run_keeps_evidence_after_cleanup` runs this skill end to end on the `usage` feature: launch with `--target usage`, wait for `content_ready`, doctor, screenshot, cleanup, then check that the screenshot, `perf.jsonl` and `stderr.log` still exist. It launches the real app, so it is a manual runner. Status: written and compiled by capture-harness, which may not launch the app (C17); its first run is owed by captures-final on Windows, and until then this skill is a draft in that respect.
