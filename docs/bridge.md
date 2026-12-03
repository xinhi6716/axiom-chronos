<p><a href="../README.md">Axiom Chronos</a> / Engine reference · <a href="../README.zh-TW.md">繁體中文概覽</a></p>

# The bridge

<p><a href="#tools">Tools</a> · <a href="#contracts">Contracts</a> · <a href="#configuration">Configuration</a> · <a href="#tests">Tests</a></p>

`axiom bridge` runs an MCP stdio server that lets Claude Code drive Codex through typed tools instead of ad-hoc shell calls. The engine's plugin manifest registers it as `bridge`, so its tools appear as `mcp__plugin_chronos_bridge__<tool>`. Source: [engine/bridge](../engine/bridge).

<a id="tools"></a>

## I · Tools

| Tool | Backend | Use |
| --- | --- | --- |
| `codex_run` | one long-lived `codex app-server` (JSON-RPC over stdio), one ephemeral thread per call | Send a brief to a Codex worker. The route resolves to a model the signed-in account lists. |
| `orch` | in process | Units, inbox, gates and status for one program, a bounded `report` digest for the core and a `review-pack` of each unit's contract and diff for the reviewer; the store lives under `CLAUDE_PLUGIN_DATA` (or `AXIOM_DATA_HOME`) so it survives plugin updates |
| `memory_record`, `memory_search`, `memory_get`, `memory_digest` | SQLite FTS5 (trigram) in the same data directory | Long-run memory: verified units distilled for later briefs, and a one-line-per-wish history per project. Original-wish text remains searchable even when summaries are English. CJK query runs become bigrams; matching uses stored terms, not translation. Each entry hashes its files and reports `stale` once they change |
| `bridge_status` | `--version` probe | Resolved Codex executable, whether the app-server is up, and how the installed Codex compares with the versions Chronos has been tested with (`codex.version_check`) |

`axiom wish` runs the [wish skill](../engine/skills/wish/SKILL.md) in a headless Claude Code session. The supervisor starts workers for planned units through the engineer role, which defaults to Sol. Terra and Astra selections follow recorded routing decisions. Fix routing can promote to Astra after two evidenced failed Sol rounds. The [memory keeper](../engine/agents/memory-keeper.md) (`chronos:memory-keeper`, Haiku) records what later units can reuse.

Every wish runs Astra first; no option or marker skips it.

Unit reviews go to the Astra reviewer (Codex) by default in routed stores when policy.json has no `reviewer` key; an explicit value wins. `chronos:reviewer` is the Claude policy option or fallback; `chronos:critic` reviews the Astra plan; `chronos:narrator` (Haiku) writes the final report from the run digest and the core's rulings.

Every result carries `status`; anything other than `completed` carries `error.kind` (for example `usageLimitExceeded`, `timeout`, `codex_exited`, `codex_protocol`).

<a id="contracts"></a>

## II · Contracts

- Unit mode takes `project`, `unit`, `role` and `cwd`, optionally `cycle: true`, plus `track` and `brief_file` to register a new unit in the same call; brief mode is for Astra. With `cycle: true`, the reply is an outcome with `next`, `reason`, `verdict`, `review` entries `{unit, pack}`, `paths` and `module_done`, alongside `accept`, `verify_output` and `report`.
- The `approval` bridge tool takes `project` and `op`: `request` also takes `action: {command: [program, ...args], cwd}` and `reason`, returning `id` and `digest`; `status` and `execute` take `id`. Approve and deny are person-only via `axiom approval approve|deny`: use `axiom approval approve|deny <id> --project <project> --digest <digest> [--wish <wish-id>]`, with `--reason <text>` required for denial. CLI approval immediately executes the exact approved command; a bridge `execute` is also available once approved, but an action can be claimed only once. A denial emits `approval_denied` with the action and reason; the attempted correction memory may be refused because its id is not a verified unit.
- The `goal` tool accepts `session` and `classify` (`amend`, `answer`, `stop`, `replan`, or `pause_batch`). For a classified interjection, use the `interjection` key: pass `interjection: {id, applied: {plan_revision, units, scope}}` or `interjection: {id, declined: <reason>}`; exactly one of `applied` and `declined` is required, and `replan` requires a nonempty `plan_revision`. `answer` and `stop` are applied during classification; `pause_batch` holds the batch until resolved. The wish events include `interjection_sent`, `interjection_received`, `interjection_classified`, `interjection_applied` and `interjection_declined`.
- The `goal` tool's `steps` op records the steps of the playbook that the goal notice lists: `steps: [{id, done: <evidence pointer>}]`, or `{id, skip: <reason>}` for a step that does not apply, where `id` is the step name or its 1-based number. Record each step as it lands. The engine writes `<store>/step-journal.json` with one row per recorded step of the routed playbook, in catalog order after the rows of any playbook the wish was routed to before; the last record of a step wins. It also adds a `playbook:<playbook>/<step>` row to `decisions.tsv` for each changed record. A `steps` call alone replies with `steps.recorded` and `playbook: {id, unrecorded: [{id, text}]}`; a `mode` reply carries the same `playbook` object. Feature `implement` cannot be skipped.
- `steps` may also come with `status` as a recovery path: the steps are recorded first, then the close runs, so a refused close keeps them. Status `done` is refused with `unresolved_step` while a step of the routed playbook is unrecorded; the refusal lists each unrecorded step with its text and one example `steps` call, for the first of them, in its done and skip forms, and the goal stays active. `inconclusive` and `blocked` closes ignore the journal. A goal whose notice never showed the steps, or with no wish store or known playbook, closes as before.
- `orch` accepts `policy set` as `policy set <key> <value>`, and `policy show` via its `args`. Keys include `adjudicator` (on/off), `adjudicator.max_adjudications`, `adjudicator.max_usd`, `pm_qa`, `dual_core`, `reviewer` (claude/astra-max/both), and `budget.<role>` (amount or none). Only the person or core may set policy. A role at its budget, or with unknown spend, emits `budget_exceeded` and the call is refused.
- The engine reviews inline; dispatchers do not spawn reviewers. Remaining review entries carry `reviewer` and the unit pack for the selected fallback. PM/QA writes `<store>/reports/<unit>.pm-qa.verdict.json` with the usual verdict format. When the finding verification gate rejects a fix, `orch unit add --fixes` returns `findings_rejected`; no fix unit is created. Do not treat that reply as a fix.
- Goal and orch replies may include `adjudication` (id, decision, reason, evidence, answer) and `person_requests`; council replies use `adjudications` with rulings or a `person` reason. Respect the decision or surface the person request. A person can overturn a ruling with `axiom adjudication overturn <id> --project <project> --reason <text>` (store selection follows the CLI).
- `axiom stats` reports review counts and finding, rejection and escape rates; use `--project <project>`, optionally `--wish <wish-id>` with a project, and `--json` for structured output.
- A registered brief may carry `EFFORT` (`low`, `medium`, `high`, `xhigh`, `max`) and `TIER` (`terra`, `sol`, `astra`) together as lines between GOAL and CONTEXT. Alternatively use `RISK <class>` there. The bridge strips these settings before sending the brief to the worker. Invalid values or positions are refused; TIER astra requires high, xhigh or max. Account model availability comes from model/list; missing models fail rather than falling back.
- `orch` `["module-context", <module>, "--repo", <dir>]` returns bounded module context (16,384 bytes), with `missing` and `incomplete` sections naming sources to consult. `orch` `["map", "--repo", <dir>]` lints the map and reports all problems together, including `NEW_PATHS` and `SHARED_OWNER`.
- A PostToolUse review hook records the reviewer verdict and says `Chronos recorded the review.`; if it says the review was not recorded, fix the cause and call `orch review` yourself.
- When every unit of a module has passed VERIFY, the unit reply's `accept` carries the module ACCEPT result.
- `brief` follows the [dispatch policy](../engine/DISPATCH.md): GOAL, SCOPE and VERIFY, decided before dispatch. The worker sees nothing else. Map a returned report onto `orch inbox push` the same way as any other worker completion.
- A workspace-writing `codex_run` without a bound project and unit is refused with `unbound_write` before Codex starts.
- `cwd` must be an existing absolute directory; give each writer its own worktree.
- `sandbox` is `read-only` or `workspace-write`. The bridge never exposes `danger-full-access`, and `approvalPolicy` is fixed to `never`; stray approval requests are refused and listed in `refused_requests`.
- Codex threads are ephemeral, so workers keep no memory between calls.
- `lean` defaults to on for the worker thread. It asks the app-server which plugins and configured MCP servers are enabled and turns them off along with the apps connector, goals, skills catalog and personality. The worker can keep web search with `web_search: true` and named plugins with `keep_plugins`. Lean mode passes remote plugin IDs in the turn's `disabledPluginIds`. The report lists what was disabled, which MCP servers started and the thread's token `usage`.
- When the [optional code graph](#code-graph) is active, lean mode leaves that one server running; every other configured server is still turned off.
- Upstream API rejections that Codex labels `other` are reported by their provider code, such as `model_not_found`. Available models depend on the signed-in account; `model/list` is the source of truth.

- Each wish has its own store, `<data home>/orchestrate/<project>/<wish id>`, resolved by `orch::wish_store`; a goal without a wish id keeps the project store, and memory and history stay per project.
- `orch` `schedule next|claim|release` uses `<store>/events.jsonl`, with one JSON object per line and gap-free `seq`. `schedule next [--cursor N] [--timeout S]` blocks until a wake kind (`module_claimed`, `module_verified` or `module_released`) after the cursor; S defaults to 300, is capped at 1800, and 0 means no wait. It claims modules whose DEPENDS are all verified and returns `cursor`, `start`, `running`, `verified`, `waiting`, `stuck`, `held`, `done`, `timed_out`. Replaying an old cursor lists the same `start` modules again and never claims twice; a stop or max-turns hold claims nothing. `schedule claim <module>` re-claims a released module; `schedule release <module> --reason <text>` releases it.
- The hook allows `chronos:dispatcher` with `run_in_background: true` only for an engine-claimed module: the goal store has `modules.md` and the target module is claimed. Otherwise it must run in the foreground. Agents may call `schedule release` and `activity`, but not `schedule next`, `schedule claim` or `setup`.
- `activity start|finish --module M --actor core|dispatcher --phase brief|review|decide [--id ID] [--outcome finished|cancelled|failed]` writes activity events with id `a<seq>`; a finish with nothing open appends nothing, and session end and `schedule release` close open activities. A `heartbeat` event every `AXIOM_HEARTBEAT_MS` (default 30000, minimum 100) records `emitted_at` and `latest_activity_at` and never moves `latest_activity_at`.
- `.axiom/setup.json` has `{"version": 1, "steps": [...]}` with step fields `id`, `argv`, `cwd`, `timeout_s` (1..=7200, default 600), `plan_independent`, `cache_dirs`. Built-in steps are `index` and, when Cargo.toml exists, `cargo-fetch`. Use `orch setup start --repo <dir>`, `orch setup status`, `orch setup keep <id>...` or `orch setup cancel [<id>...]`. Cancel kills the process tree and removes the step's scratch output, never cache dirs or repository files; it also runs on stop and session end. Setup never counts as VERIFY or ACCEPT.
- At unit end, scratch removal is recorded in the storage deletion audit log, including its outcome.
- Setup preflights disk space before starting each step; `cargo-fetch` and steps with cache directories use the cache-build estimate, and other steps use the setup-step estimate.
- In `.axiom/setup.json`, the top-level `estimates` object accepts `wish`, `batch`, `unpack` and `cache_build`, and each step can have an `estimate`; a step estimate takes precedence for that step.
- `orch report` writes `<store>/receipts.json` with `T` (wish window), `N` (final verified non-superseded units), `T/N`, mean concurrency (run overlap integrated over the whole window, including idle gaps), `peak` and `cap`; failed and cancelled runs count.
- Per-attempt scratch writable roots: unit runs get workspace-write with `<store>/scratch/<unit>/<attempt>` as an extra writable root, plus the module's build-lane `CARGO_TARGET_DIR` for eligible Cargo repositories; Astra stays read-only.
- Workers and VERIFY commands get private scratch (`TMP`, `TEMP`, `TMPDIR`, pytest `--basetemp`) under `<store>/scratch/`, removed afterwards; nothing is created in the repository.
- The scope check records git-ignored and test-scratch paths as `scope-ignored` and changes made while peers ran as `scope-unattributed` (also in `reports/<unit>.scope.json`); only writes outside the unit's own SCOPE are refused.
- Dispatching a running or verified unit again returns `status: "refused"` with `error.kind` `already_running` or `already_verified` and the `owner` (wish, module, unit, attempt); no Codex turn starts.
- A dispatcher is bound to one module by its first `codex_run` or its first brief inside that module's PATHS; briefs, `unit add --track` and `codex_run` for another module are denied.
- A session that reaches its turn limit stops with exit code 3 and a `chronos` `max_turns` event; the goal is `blocked` with reason `max_turns`, and `axiom wish --resume <session>` continues it.
- `"needs": null` in a verdict reads as omitted, and a brief's SCOPE may span lines or bullets; a repeated SCOPE or a note inside it is rejected at registration.
- The council keeps each member's raw reply, repairs a malformed Argon review once, changes only attribution when anonymising, and records `degraded_members` and `member_degraded` events (progress notifications and `council-events.jsonl`).
- Council and research-program members read evidence in place, read-only, from the project, the data home, the wish's store and any directory under the data home that the brief names (`council::evidence_dirs`). Fable gets Read, Glob and Grep with `--restricted` and one `--add-dir` per directory; Argon keeps `--sandbox --mode plan` and gets the same `--add-dir` list. An empty agy reply is reported as `argon: empty response` with the actions agy refused, and a Fable reply without the asked-for JSON is reported with what it said and any refused reads. In the research program a valid answer still carries its refused reads into the stage's `detail` in `state.json` (`<member>: ok; ...`), and an investigation answer with no items counts as `no findings` (member status `NoFindings`), not toward the two-member quorum. Paper members keep tools off, since the paper runner puts the evidence in the prompt.


### Routing and test-first units

A routed store has a ROUTING block with a default line in every module of modules.md. A map routes every module or none (`routing_partial`). Each block contains indented lines:

```
ROUTING
  <default|unit-id> <tier>/<effort> <risk> <reason...>
```

A unit line overrides default. Precedence is same-attempt snapshot, fix record, map unit line, map default line, brief TIER+EFFORT, brief RISK rubric, explicit model. A disagreeing brief is refused (`routing_mismatch`); a lone TIER or EFFORT gives `routing_incomplete`, and no source gives `routing_missing`. In unit mode role is only a label, not a model or effort choice; settings.models.worker is not consulted. Terra is the floor; luna is refused (`model_floor`). Routing is resolved once per attempt, saved in `routing/<unit>.attempt.json`, and reused on resume; `receipts/routing.jsonl` records assignments and reasons.

Astra assigns units in the plan and the architect writes the map. An unrouted bridge unit with a `RISK` line uses Sol for every risk class. Effort is `high` for `trivial` and `standard`, and `xhigh` for `state_machine`, `concurrency`, `migration`, `parser`, `security`, `privacy`, `cross_module`, `prior_failure` and `novel`. The plan records each assignment. Receipts record the resolved route.

`unit add --fixes <old>` uses the parent's route and failure record. A fix stays on Sol if the next step is Astra and fewer than two failed Sol rounds have evidence. Astra/max is saturated (`escalation_saturated`). An explicit plan exception uses `unit add ... --fixes <old> --routing <tier>/<effort> --reason <text>`. Supply both flags and a nonempty reason. Orch writes TIER/EFFORT after GOAL in the fix brief and rejects disagreement.

CONTRACT and TEST_MATRIX are paired worker-visible sections between GOAL and CONTEXT. Each matrix row is:

```
<id> | <behaviour|edge|failure> | <file>::<case> | <assertion> | <command>
```

Test files must be in SCOPE. Both sections are mandatory in routed stores; a present matrix is always enforced, including in legacy stores. For a wish without a map, dispatchers write both in every brief. The worker writes tests first in a separate RED turn in the same attempt; the engine runs each row command and records RED evidence against the observed test-file tree before implementation. Valid RED reports a failing test whose name contains that row's case. Compile errors, missing commands (127/9009 or command-not-found), and bare nonzero exits without a failing test are not RED; stub signatures so assertions fail. Changing matrix test files in the implementation turn fails with `red_tampered`; self-check may strengthen them. VERIFY runs the matrix commands.

After VERIFY and before review, the engine runs self-check (default sol/xhigh). It compares CONTRACT, TEST_MATRIX, tests and diff, can fix within SCOPE, and writes evidence kind `selfcheck` and `reports/<unit>.selfcheck.json`. Self-check reports contain `untested`, `vacuous_check` and `contract_mismatch` findings with their fixes. The review pack includes CONTRACT, TEST_MATRIX and RED and matrix results. The self-check report stays in its own file. Reviewers are fresh and bound to the verified tree. Claude verifies Astra's blocker and major findings. Codex verifies Claude's blocker and major findings. The routed-store default is `astra-max`. Policy can set `reviewer` to `claude`, `astra-max` or `both`.

The self-check brief carries RECORDED ENGINE EVIDENCE: the unit's latest VERIFY, each TEST_MATRIX row of the current attempt and the module ACCEPT, each only when the engine ran it on the unit's current scope tree, with its exit code, test counts and a bounded output tail (4 KB VERIFY and ACCEPT, 2 KB per matrix row). The engine runs these outside the Codex sandbox; the self-check runs inside it, where Windows may refuse to start subprocesses or build scripts (0xc0000142, STATUS_DLL_INIT_FAILED). The role therefore counts a recorded run as evidence, reserves `untested` for a clause no test covers, never reports such an environmental failure of a re-run as a finding, and re-runs a command only when its recorded evidence is missing. The current attempt is the attempt whose worker built the unit: attempt ids number the runs, so a routing snapshot left by an attempt that ended before its worker ran (for example on `red_invalid`) does not replace it, and does not make a passed self-check stale. When no RED, matrix or self-check row names the built attempt, the snapshot's attempt stays current.

Recovery: a unit blocked by `selfcheck_required` (failed, stale or missing self-check) whose findings are not real defects re-runs only its self-check with `orch` `["selfcheck", <unit>, "--repo", <dir>]`. The bridge intercepts it, because it needs the Codex app server; the `axiom orch` CLI refuses it. It requires a built unit (state `built` or `accept-failed`) whose latest VERIFY passed on its current scope tree, no standing review and no claim on its scope; otherwise it answers `not_built`, `verify_required` (run `orch verify` first) or `busy`. It always runs TEST_MATRIX again first through the engine's matrix gate, so a row that exits 0 without running a test (`matrix_not_run`) or a RED that no longer holds (`red_invalid`, `red_tampered`) refuses the re-run before any self-check. It then runs the self-check for that attempt, which appends the `selfcheck` row and report as usual; a self-check that changes files re-runs VERIFY and the matrix. A passed self-check is not run again. A failed self-check re-runs once per attempt and scope tree: the re-run's brief lists the earlier findings for it to answer, and the earlier failed report stays as `reports/<unit>.selfcheck.<n>.json`, numbered by its `selfcheck` row. Once two self-checks of the attempt failed on the same files, every further self-check of them, through this call or a re-dispatch, answers `selfcheck_failed` without sending a turn; only a fix unit (`unit add --fixes <unit>`), which changes the files, clears it. The reply carries `selfcheck`, `state`, `findings`, `next`, `attempt_id` and `matrix_rerun`; a failed self-check returns `selfcheck_required` while its re-run is left and `selfcheck_failed` after. Every `selfcheck_required` message names this call, and editing a built unit's brief is not a recovery: the changed brief digest makes `codex_run` start a new attempt, whose RED fails with `red_invalid` once the tests already pass.

On Windows `orch map` refuses an ACCEPT (`accept_env`) or FULL TEST (`full_test_env`) command that opens a segment with a POSIX environment assignment such as `CARGO_HOME=x cargo test`: orch runs both under `cmd`, which treats the assignment as a program. Text inside double quotes, which `cmd` takes literally, opens no segment. Put the build env in the wish environment, which both inherit, and keep the commands plain. Both kinds also refuse `export`, `set` and `%VAR%` on every host.

### Core models, settings and resume

Core stages planning, build, escalation and close default to opus, opus, opus and opus at xhigh. At turn boundaries the engine derives the stage from store state. Configure the `models` block in policy.json, then `<home>/settings/models.json`, then defaults. The block uses `core` keys `planning`, `build`, `escalation`, `close`; `worker` maps tiers to model ids but is not consulted for unit routing; `self_check` and `reviewer` contain `tier` and `effort`. Global settings wrap `models` with `version`.

The engine first switches via a `control_request` with subtype `set_model`; on error, unsupported subtype or a 10-second timeout, it resumes the same session id with `--model` at the next turn boundary. Confirmed turns are logged in `<home>/goals/<session>.turns.jsonl`.

Settings need no restart: slot cap is read on each acquire, Codex command when constructing the bridge (next wish), and models at new turn boundaries. Started attempts retain their routing snapshot. Resume reruns no verified or built unit; an interrupted unit resumes its own attempt, without superseding it.

Codex's base instructions (~3.5k tokens) stay in place because they teach the shell and patch tools.

### Native graph and memory

Chronos also has a native code and memory graph, separate from the optional external CodeGraph integration below. The bridge tool `graph_explore` requires `project_dir` and accepts `project`, `query`, `node`, `view` (`code`, `memory`, or `mixed`, default `mixed`), `direction` (`out`, `in`, or `both`, default `both`), `hops` (0–2, default 2), `budget`, and `refresh`. The response budget is a UTF-8 byte upper bound, default 2400 and clamped to 256–4096 bytes; memory bundles have a separate 1200-byte cap. The response reports freshness, revision, omissions and truncation when space permits.

In the default unit mode, `memory_record` can also take typed `nodes` and `links` arrays alongside the usual record. Each node has `key`, `kind`, `label`, `summary`, `attrs`, `state`, and optional `entry_id`; each link has `kind`, `to`, and optional `from`. In `mode: "source"`, `source` specifies an `artifact` and `links` with `to`, `quote`, and optional `line`.

`axiom graph refresh [--dir <absolute-dir>] [--json]` synchronizes the code index and available orchestration data. `axiom graph explore <query> [--dir <absolute-dir>] [--project <slug>] [--view code|memory|mixed] [--budget <bytes>]` prints a graph packet as JSON. `axiom dream` maintains graph memory; its options include `--dry-run`, `--project`, `--dir`, `--max-changes`, `--max-seconds`, and `--json`.

Constraints are read first from the project root's `CONSTRAINTS.md`, then from `<project store>/constraints.md`. Duplicate entries are removed; paragraphs and bullets with their indented continuations are kept as whole entries in order, within a default 1024-byte budget. The resulting block is prepended to unit-mode briefs. `<project store>/aliases.csv`, with header `canonical,alias`, maps aliases to canonical names for graph queries.

The `UserPromptSubmit` hook supplies a bounded launch context packet with the goal notice, including constraints and relevant graph context when available. It is injected once, recorded as `<wish store>/launch.json`; later prompts do not inject it again. See the [A/B protocol](graph-ab.md) for measurement status.

<a id="configuration"></a>

## III · Configuration

The bridge resolves `codex` from `PATH`. Override it with a JSON array, e.g. `AXIOM_CODEX_CMD='["/opt/codex/bin/codex"]'`. A missing executable fails the call with `not_installed`. Memory needs SQLite with FTS5 trigram support, which `axiom doctor` checks.

The [plugin manifest](../engine/.claude-plugin/plugin.json) sets the Claude Code MCP timeout to 20 hours (72,000,000 ms). The bundled release FULL TEST can run 19 suites at 1,800 seconds each plus a 30-second toolchain check, twice with the infrastructure retry. That uses 19 hours and one minute of command time. Headless sessions use the same manifest via `--plugin-dir`.

Claude Code gets a `job_id` with `status: running` when long validation or worker calls start. Call `bridge_status` with that ID for the original result. Each query waits up to 60 seconds. Query the same ID again if the job is still running. IDs live in the current bridge process. Synchronous MCP clients can still receive FULL TEST progress notifications when they send a progress token.

<a id="code-graph"></a>

### Optional code graph

[CodeGraph](https://github.com/colbymchenry/codegraph) stays outside Chronos: nothing is bundled or installed, and no Claude or Codex configuration is written. A run uses it only when a `codegraph` executable is on `PATH` and the project has a `.codegraph/` directory (`codegraph init` creates it). Then, for that run:

- The Claude session gets `codegraph serve --mcp` through `--mcp-config`, with `alwaysLoad` as CodeGraph's setup documents, and `--allowedTools` gains `mcp__codegraph__codegraph_explore`, the one tool the server lists by default.
- Each Codex thread gets the same server with `cwd` set to the thread's directory, and lean mode does not disable it.
- The server runs with `CODEGRAPH_TELEMETRY=0`. A daemon CodeGraph already started for the project without it keeps its own setting until it exits; `codegraph telemetry off` covers every process.

`chronos:architect`, `chronos:dispatcher` and `chronos:reviewer` list that tool. Claude Code drops the entry when the server is absent. The run can continue if the server fails to start.

### Codex versions

Chronos is not tied to one Codex build, but it speaks that build's app-server protocol. [`src/codex/version.rs`](../src/codex/version.rs) holds the one record of what has been tested: a minimum and a last-tested version. Raise `last_tested` only after running Chronos on that release.

`axiom doctor` and `bridge_status` read `codex --version` and give the same result:

| Installed Codex | Result |
| --- | --- |
| From the minimum through the last-tested version | ok |
| Newer than the last-tested version | warning; runs are not blocked |
| Older than the minimum, or the version cannot be read | failure |

A failed app-server handshake, a request Codex rejects as malformed, a reply missing a field Chronos needs, and a turn that ends with an unknown status all fail with `error.kind` `codex_protocol`. The message names the installed version and the last-tested version, followed by the start of the raw error. A timeout keeps the kind `timeout` and gains the same note when the installed version is outside the tested range.

### Windows · PowerShell

On Windows, the Codex sandbox cannot start Microsoft Store (MSIX) apps: launching the Store builds of `pwsh` directly fails with `CreateProcessAsUserW failed: 5` every time, while System32 `powershell.exe` and `cmd.exe` work. Codex runs worker commands through `pwsh` when one is on PATH, so a machine whose only PowerShell 7 is the Store build leaves workers unable to run VERIFY; the dispatcher then reruns it, so results stay trustworthy.

The fix is PowerShell 7 from its MSI. winget installs the MSIX build by default and refuses to replace a Store install with an MSI, so remove the Store package first, then:

```powershell
winget install --id Microsoft.PowerShell --exact --installer-type wix
```

Restart Claude Code afterwards so the bridge's Codex app-server sees the new PATH.

<a id="tests"></a>

## IV · Tests

`cargo test` runs the backends and the MCP session against scripted stand-ins in `tests/fakes/`.

## Real-host acceptance checklist

Fake-driven tests are regression checks; real-host acceptance is separate. The following items have **not been verified** on a real Claude Code host:

- [ ] **Not verified — Launch:** Install and launch the Chronos plugin in Claude Code, and start its bridge.
- [ ] **Not verified — Drive:** Run a wish, a `--creative` wish, an interjection, and `--resume`.
- [ ] **Not verified — Observe:** During a long `codex_run`, observe progress notifications; inspect `claims.tsv` and verify the evidence files.
- [ ] **Not verified — Cleanup:** Remove the acceptance run's claims, goals, and temporary worktrees.
