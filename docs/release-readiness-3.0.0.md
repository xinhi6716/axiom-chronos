# Axiom Chronos 3.0.0 release readiness

## Planned (3.1)

| Row | Owner | Release | Ruling |
| --- | --- | --- | --- |
| AU-01 | modes-live | 3.1 | PB-51 |
| AU-02 | modes-live | 3.1 | PB-51 |
| AU-04 | modes-live | 3.1 | PB-51 |
| AU-07 | modes-live | 3.1 | PB-51 |
| GD-26 | race-dispatch | 3.1 | PB-51 |
| GD-53 | formal-template | 3.1 | PB-51 |
| GD-55 | worktrees-fu | 3.1 | PB-51 |
| GD-56 | worktrees-fu | 3.1 | PB-51 |
| GD-74 | evolve-loop | 3.1 | PB-51 |
| GD-75 | evolve-loop | 3.1 | PB-51 |
| GD-76 | evolve-loop | 3.1 | PB-51 |
| GD-79 | evolve-loop | 3.1 | PB-51 |
| PL-032 | evolve-loop | 3.1 | PB-51 |
| PL-033 | evolve-loop | 3.1 | PB-51 |
| PL-034 | ab-run | 3.1 | PB-51 |
| PL-037 | worktrees-fu | 3.1 | PB-51 |
| PL-062 | worktrees-fu | 3.1 | PB-51 |
| PL-069 | worktrees-fu | 3.1 | PB-51 |
| PL-139 | evolve-loop | 3.1 | PB-51 |
| PL-154 | worktrees-fu | 3.1 | PB-51 |
| PL-159 | worktrees-fu | 3.1 | PB-51 |
| PL-164 | worktrees-fu | 3.1 | PB-51 |
| PM-19 | evolve-loop | 3.1 | PB-51 |
| PO-09 | evolve-loop | 3.1 | PB-51 |
| PO-102 | evolve-loop | 3.1 | PB-51 |
| PO-103 | evolve-loop | 3.1 | PB-51 |
| PO-111 | ab-run | 3.1 | PB-51 |
| PO-12 | ab-run | 3.1 | PB-51 |
| PO-139 | evolve-loop | 3.1 | PB-51 |
| PO-146 | evolve-loop | 3.1 | PB-51 |
| PO-46 | evolve-loop | 3.1 | PB-51 |
| PO-47 | evolve-loop | 3.1 | PB-51 |
| PO-55 | workspace-split | 3.1 | PB-51 |
| PO-59 | comment-purge | 3.1 | PB-51 |
| PO-80 | why-sources | 3.1 | PB-51 |
| PR-24 | worktrees-fu | 3.1 | PB-51 |
| SK-09 | race-dispatch | 3.1 | PB-51 |
| SK-25 | evolve-loop | 3.1 | PB-51 |
| SK-40 | evolve-loop | 3.1 | PB-51 |
| SK-46 | formal-template | 3.1 | PB-51 |
| SK-51 | evolve-loop | 3.1 | PB-51 |
| SK-56 | why-sources | 3.1 | PB-51 |

### Bridge follow-up

| Follow-up | Owner | Release | Ruling |
| --- | --- | --- | --- |
| Bridge judge factory (AM-176) | ro-sandbox | 3.1 | PB-51 |

## Skipped and ignored

| Test | Owner | Rulings | Readiness |
| --- | --- | --- | --- |
| `tests/arch_close.rs::fan_out_within_structure` | arch-3-1 | AM-2026-11-27-202, AM-2026-11-27-208, AM-2026-11-27-210, AM-2026-11-27-211 | Reduce the recorded fan-out targets to the strict R4 limits in 3.1. |
| `tests/arch_close.rs::paper_fan_out_fits_ruled_target` | arch-3-1 | AM-2026-11-27-202, AM-2026-11-27-208, AM-2026-11-27-210, AM-2026-11-27-211 | Move paper's direct council, engine and usage dependencies behind the R4 seams in 3.1. |
| `tests/arch_close.rs::no_domain_edge_from_orch_or_bridge` | arch-3-1 | AM-2026-11-27-202, AM-2026-11-27-208, AM-2026-11-27-210, AM-2026-11-27-211 | Move the direct bridge-to-paper provider dependency behind the R4 seam in 3.1. |
| `tests/arch_close.rs::no_reexport_at_old_sink_path` | arch-3-1 | AM-2026-11-27-202, AM-2026-11-27-208, AM-2026-11-27-210, AM-2026-11-27-211 | Migrate the remaining callers and remove the old-sink re-exports in 3.1. |
| `tests/arch_close.rs::desktop_cli_edges_only_to_base_seams_protocol` | arch-3-1 | AM-2026-11-27-202, AM-2026-11-27-208, AM-2026-11-27-210, AM-2026-11-27-211 | Move the remaining desktop and CLI presentation bypasses behind the R4 seams in 3.1. |
| `tests/arch_close.rs::research_edges_only_through_seams` | arch-3-1 | AM-2026-11-27-202, AM-2026-11-27-208, AM-2026-11-27-210, AM-2026-11-27-211 | Move the remaining desktop and non-desktop research bypasses behind the R4 seams in 3.1. |
| `tests/arch_close.rs::final_architecture_gate_passes` | arch-3-1 | AM-2026-11-27-202, AM-2026-11-27-208, AM-2026-11-27-210, AM-2026-11-27-211 | Close the recorded 3.1 architecture residuals and re-enable the full final R4 gate. |

## Known gaps

- The dual-core countersign outside `council rule`, the Bridge orch/goal adjudicator and finding verifier, and the arena judges use Codex's read-only sandbox. A shared Bridge judge factory with Axiom AppContainer confinement and declared-input staging is planned for 3.1.

## Potato adoption

The [Potato map](../engine/pstack-map/potato.toml) records each disposition and its checks.

## Fail-first evidence

The release record will cite the named RED assertions and final Windows runs.

## Pstack adoption

The engine maps record each adopted mechanism and its checks. This table records every declared deviation.

| Entry | Deviation | Ruling |
| --- | --- | --- |
| GD-05 | The owner forbids cutting work for budget; the receipt path meters usage without enforcing spend caps. | R13 |
| GD-06 | `Upstream 0.15.43 dropped the skip: <reason> rule; Potato PO-86 still requires a skipped step to keep its reason, so the step-journal gate stays.` | AM-2026-11-25-193 |
| GD-16 | A wish does not invoke individual skills. Explicit wish markers provide overrides instead of listing skills in prompts. | R13 |
| GD-33 | Critic findings on abstract plans are limited to intent, scope, and evidence checks. Bug and regression review is for built code. | R13 |
| GD-58 | D8 disallows a global pilot barrier; detached-batch pilot and verification-path gates remain separate from DAG admission. | R13 |
| GD-80 | Chronos has no Grok Bot integration or webhook trigger; its desktop and routines provide the supported surfaces. | R13 |
| GD-87 | Chronos installs Pstack with the engine; there is no marketplace or model-rule setup. | R13 |
| PK-04 | Use the existing versioned Chronos model settings writer, preserving Claude and project instruction files. | R13 |
| PK-08 | The owner research-first workflow plans every wish and checks its plan by machine. The scaffold is compiling specification and small changes skip the architect with a reason. | R13 |
| PK-11 | The upstream plugin roots are reference metadata; Chronos installs its selected shipped skills through its own plugin manifest. | R13 |
| PK-12 | The upstream logo is retained byte-identically as reference but never installed or displayed; Chronos uses its own branding. | R13 |
| PK-13 | The upstream gitignore is a byte-identical reference file only; the Chronos repository owns its ignore rules. | R13 |
| PK-14 | Guide illustrations are reference-only files carrying no independent behavioral rule and are never installed in the engine plugin. | R13 |
| PK-15 | No user-invoked upstream slash commands; direct use is help, sharpen, reframe, and chat teach. | AM-2026-11-25-193 |
| PL-017 | A scoped tree, command, toolchain, contract and platform replace patch-id for units that carry no commit. | R13 |
| PL-020 | enforced mechanism kept; upstream text removed in 0.15.43: Babysit dropped one babysitter per stack; the supervisor keeps a single live owner per run. | AM-2026-11-25-193 |
| PL-043 | An idle session may stop without closing the goal. Closing below the frozen target requires an adjudicated marginal ruling. | R13 |
| PL-047 | Check the verdict, reasons and premise explicitly; do not try to enforce a tone of disagreement. | R13 |
| PL-053 | enforced mechanism kept; upstream text removed in 0.15.43: check-plan.mjs left upstream; Chronos keeps its Rust plan lint (PK-08) for the plan file of multi-phase-plan step 3. | AM-2026-11-25-193 |
| PL-054 | The owner runs Plan B as one goal. The non-degraded council verdict supplies the authorization point for engine-integration, arch-close and F8. | R13 |
| PL-056 | Ten cloud VMs cannot be reproduced on one host with desktop isolation; the regression-lane obligation remains. | R13 |
| PL-064 | A failing base remains a release blocker. PB-53 requires Windows evidence for 3.0. | R13 |
| PL-066 | upstream text removed in 0.15.43: multi-phase-plan dropped its appendices. Chronos keeps the risks-section plan lint as its own planned mechanism for the plan file of step 3; it is not built yet, so this row stays planned. | AM-2026-11-25-193 |
| PL-067 | enforced mechanism kept; upstream text removed in 0.15.43: the live-lane boot recipe left multi-phase-plan; isolated desktop smoke runs stay off the main screen (owner rule). | AM-2026-11-25-193 |
| PL-072 | Chronos uses narrow units and modules within one release PR rather than five stacked PRs. | R13 |
| PL-075 | enforced mechanism kept; upstream text removed in 0.15.43: Orchestrate left upstream; the dispatcher still never edits project files. | AM-2026-11-25-193 |
| PL-076 | enforced mechanism kept; upstream text removed in 0.15.43: Orchestrate left upstream; the supervisor keeps no polling or relay by the core. Listed for 3.1. | AM-2026-11-25-193 |
| PL-079 | enforced mechanism kept; upstream text removed in 0.15.43: Orchestrate left upstream; the pool keeps rolling refill of free slots. | AM-2026-11-25-193 |
| PL-082 | D8 strikes global pilot serialization; independent units start together. Brief lint and the detached-batch pilot keep the upstream intent. | R13 |
| PL-086 | enforced mechanism kept; upstream text removed in 0.15.43: Orchestrate left upstream; every attempt still settles with a receipt. | AM-2026-11-25-193 |
| PL-087 | enforced mechanism kept; upstream text removed in 0.15.43: Orchestrate left upstream; stalls are still judged by side effects. | AM-2026-11-25-193 |
| PL-133 | Chronos has no iOS simulator surface | R13 |
| PL-156 | Upstream 0.15.43 retired the architect runners role and runs arena only for a large or contested design; Chronos keeps the map arena on architect_runners because the release gate requires multi-module planning through the map-arena gate (PB-52). | AM-2026-11-25-193 |
| PM-39 | Upstream bootstrap and package dependencies are vendored reference bytes only and never executed or installed. PB-8 replaces the upstream script suites with Rust ports. | R13 |
| SK-28 | Chronos reports through its desktop and CLI. A subtitled video renderer would add a media toolchain without improving a decision. | R13 |
| SK-32 | Batch wishes have no live learner; teach is selectable in chat only. | R13 |
| SK-37 | PB-8 runs the checked Rust graph and emits Mermaid text and counterexample reports. | R13 |
| SK-39 | Claude roles default to Opus at xhigh and Fable counts as Claude (0.15.48). No -fast tier (PB-12); efforts above xhigh stay user-selectable where the owner model rules use them (model-choice-6-2). | AM-2026-11-25-193 |
| SK-42 | Chronos has no Cursor or Grok Bot webhook routines; the skill depends on those services and their secret-request cards. | R13 |
| SK-52 | PB-8 ports chart, pipeline and corpus assertions to Rust, including single-level parent arrows. The TLC frontend and image-render suites apply to the upstream toolchain. Parallel regions and deeper composite views remain pending. | R13 |
