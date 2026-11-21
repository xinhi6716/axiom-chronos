# Chronos verification map

This directory is the maintained source for verifying the user-facing behaviour of the Chronos desktop app. Read this index before driving the app, then use the matching feature file as the recipe. Drive with `desk-drive`; see `../SKILL.md`.

Status: the recipes were written from the target inventory and the `desk-drive` command set. capture-harness may not launch the app (C17), so none has been run yet; captures-final's manual runners are the first run. Treat an unverified step as a draft, and fix the recipe when a run disproves it.

## Baseline preconditions

- Build the executable from the tree under test and pass it with `--exe`. A running image whose `binary_id` differs from it is refused as `stale_build`.
- Start every recipe with `desk-drive health relaunch` (demo data, throwaway AXIOM_HOME, secondary or offscreen window) and require `desk-drive perf wait-ready` and `desk-drive health doctor` to pass.
- Never drive an instance that this run did not start. Never run on the primary display, take focus or move the mouse: `desk-drive` posts window messages only.
- The app opens a target at launch, so `navigate open <target>` restarts the instance. Reach a feature's view with `navigate open`, or with `health relaunch -- --target <id>`.

## Driving conventions

- Prefer the registered target ids (`desk-drive inspect targets`) over coordinates. Panel and action ids below are the ids the target inventory declares (src/desktop/targets/mod.rs); a target that is not registered logs `unregistered target` to stderr (`logs tail`).
- Coordinates for `act click` are client-area pixels of the main window; take a screenshot first and read the point from it.
- Key and text input is posted to the window; it does not need focus.
- Run `health cleanup` after every run, failed or not. Cleanup removes the instance and scratch home, never the evidence.

## Proof and skip reporting

- A proof is the action plus the resulting state: `act` output, a screenshot after the action, `perf record` showing `content_ready: yes`, and the doctor output of the same run.
- A screenshot taken before `content_ready` is refused (blank or splash-only); that is a failed proof, not a skip.
- Report an unreachable path with the attempted command and the unmet precondition. Never weaken a journey to make it pass.

## Feature entry contract

Each feature file has a title, one introductory paragraph, and four sections in order. List the sub-features, explain how a user gets to them, give the exact desk-drive commands, and document any setup or pitfalls under Gotchas.

## Features

| Feature | Target ids | File |
| --- | --- | --- |
| Run overview | `run` | [run.md](run.md) |
| Usage summary | `usage` | [usage.md](usage.md) |
| Research | `research`, `research.map`, `research.sources`, `research.evidence`, `research.dataset`, `research.exports` | [research.md](research.md) |
| Paper | `paper`, `paper.form`, `paper.shortlist`, `paper.estimate`, `paper.progress`, `paper.changelog`, `paper.preview`, `paper.readiness` | [paper.md](paper.md) |
| Mini window | `mini` | [mini.md](mini.md) |

Not yet mapped: wishes, memory, settings, storage, chat, quick, plaza, routine, session, palette, composer and the dialogs. Add a file per feature before relying on them for a proof.
