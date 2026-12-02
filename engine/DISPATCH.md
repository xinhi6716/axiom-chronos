# Dispatch policy

The supervisor runs the queue and hands each session one decision. Return its result with evidence. For a standalone wish, the core schedules dispatchers through orch. Workers see their unit brief, not a skill catalog.

## The brief

Call bridge `orch` with `["brief", "--template"]` before drafting a brief. The gate supplies its rules and a working example.

```
GOAL    one observable outcome, one sentence
SCOPE   exact paths the worker may create, change or delete
VERIFY  one command; exit code 0 means done
```

SCOPE lists paths only; include notes in CONTEXT. Write one brief per unit.

VERIFY runs under `cmd` on Windows and `sh` on Linux: write commands without `set` or `%VAR%`, and rely on the inherited CARGO_HOME.

Workers and VERIFY get private scratch (TMP, TEMP, TMPDIR, pytest `--basetemp`) automatically; workers' scratch is a sandbox writable root.

Call `codex_run` with `project`, `unit`, `role`, `cwd`, and `cycle: true`. To also register a unit, supply `track` and `brief_file`.

Supply `RISK <class>` when the map has no routing: trivial, standard, state_machine, concurrency, migration, parser, security, privacy, cross_module, prior_failure, novel. `TIER` and `EFFORT` are a pair.

Worker-visible sections between GOAL and CONTEXT:

```
CONTRACT
<observable promises>
TEST_MATRIX
<id> | <behaviour|edge|failure> | <file>::<case> | <assertion> | <command>
```

Test files must be in SCOPE. Both sections are required in routed stores; any matrix is enforced. Write tests first: engine records RED before implementation, and VERIFY runs the matrix. RED must report a failing test matching each row's case, not a compile error, missing command or bare nonzero exit. Do not change matrix test files during implementation (`red_tampered`). Without a real finding, clear `selfcheck_required` once with `orch` `["selfcheck", <unit>, "--repo", <dir>]`, not a brief edit; `selfcheck_failed` needs a fix unit.

Fix: `unit add --fixes <old>` climbs one routing step and writes TIER/EFFORT into its brief. A plan exception requires `--routing <tier>/<effort> --reason <text>` together; saturation without it gives `escalation_saturated`.

For dependencies outside SCOPE, paste the upstream HANDOFF block or retrieved snippet into CONTEXT.

## Before dispatch

- Decide every open choice in GOAL or SCOPE and fill every field precisely; if reasonable workers could deliver different results, decide and record it or split the unit.
- An invariant check gets a negative control: VERIFY includes a case that breaks it and expects the check to fail.
- Use Read, Glob and Grep to inspect files. Run setup, VERIFY and ACCEPT through the bridge.

## HANDOFF

Use a HANDOFF block with exactly these fields:

```
HANDOFF
RESULT  outcome and interface
PATHS   changed paths
COMMANDS  command and result
OPEN    unresolved items
EVIDENCE  report/verify paths
```
