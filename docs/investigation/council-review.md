# Council review of the Chronos 3.0.0 investigation

**Verdict: approve**

The core recorded approval for `cadced0c` on 2026-11-21 at 06:04 (UTC+08). A cross-family Claude Opus review confirmed R1–R9. The investigation validator passed on Windows and WSL. The approval applies to engine-integration, arch-close and F8 under AM-2026-11-21-03 and AM-2026-11-21-53.

The [council record](council/record.json) binds the SHA-256 digests of the [investigation](3.0.0.md) and the [approved A20 evidence](council/a20-evidence-approved.md). The [current A20 evidence](../architecture/a20-evidence.md) records the subsequent Rust migration. The council record includes the Round 2 structure and the separate Round 4 crate map. Digests use UTF-8 with LF for in-tree documents and answers, and the original bytes for prompts and validator logs.

Fable's four model names come from Claude's archived `modelUsage` receipts. The Astra, Argon and Neon names come from the Plan B seat configuration. Their archived answers have no model receipt.

## Round 1

Start gate adopted. The three seats returned nonempty answers. Input SHA-256 `2704d811a60f7f9e5b4ed2cb9aa6f8b7c217471c304e8a3bdf1dddc394b8c170`.

| Member | CLI | Model | Status | Vote | Usage |
| --- | --- | --- | --- | --- | --- |
| astra | `codex exec` | gpt-6-astra (configured) | ok | revise | tokens unknown, USD unknown |
| fable | `claude` | claude-fable-5-2 | ok | revise | 30 input and 26,712 output tokens, $3.92 |
| argon | `agy` | gemini-4-argon-high (configured) | ok | approve | 289,605 input and 12,419 output tokens, USD unknown |

| Finding | Concern | Resolution |
| --- | --- | --- |
| R1-astra-B1 | Unfinished A/B can appear to pass. | D6 and F5 require both arms to finish. |
| R1-astra-B2 | Fin cost is incomplete and its population unclear. | P6 separates known fin cost and labels the multi-wish total. |
| R1-astra-B3 | P3 can wait indefinitely on events.lock. | The report records injected evidence. D1 assigns bounded waits and fault tests. |
| R1-astra-B4 | Laya can learn engine failures and lacks held-out checks. | laya-distill owns independent checks and excludes engine labels. |
| R1-astra-B5 | Desktop-smoke needs Windows and Linux. | D7 names each Win32-only exception. |
| R1-astra-B6 | A/B store deletion can remove evidence. | Build-plan-final §11 requires the evidence bundle and signature before cleanup. |
| R1-fable-B1 | Scaffold lacks cross-group interfaces. | S1/S2 land the signatures, base data and seams. |
| R1-fable-B2 | Cycle-break destinations and wish_of_store ownership are unclear. | R2 names sink and importer owners and assigns the shared path predicate. |
| R1-fable-B3 | The merge gate lacks a green baseline. | D12 freezes the expiring known-red ledger. |
| R1-fable-B4 | Salvage can claim false fail-first evidence. | R15 requires a named assertion failure without the reused implementation. |
| R1-fable-B5 | P3 needs reproduction and evidence retention before D1. | The report documents two injected waits. R3 finalizes D1. |

## Round 2

Structure ruled. The three seats returned nonempty answers. Input SHA-256 `d0410024272256969c4a0c84c6dbeaf347876eb7e710896cd0311b87cb269f62`.

| Member | CLI | Model | Status | Vote | Usage |
| --- | --- | --- | --- | --- | --- |
| astra | `codex exec` | gpt-6-astra (configured) | ok | revise | 1,598,532 input and 21,593 output tokens, USD unknown |
| fable | `claude` | claude-fable-5-2 | ok | revise | 22 input and 30,701 output tokens, $2.57 |
| argon | `agy` | gemini-4-argon-high (configured) | ok | revise | 546,938 input and 49,783 output tokens, USD unknown |

| Finding | Concern | Resolution |
| --- | --- | --- |
| R2-astra-B1 | Draft sinks would pull higher layers into base. | R2-2 rules sinks by dependency closure. |
| R2-astra-B2 | The draft lacks file-level assignments and handoffs. | R2-3 names importers. R3 adds the remaining edge 13 owners. |
| R2-astra-B3 | Proposed codex and engine form a same-layer SCC. | R2 puts codex below engine and breaks codex→engine. |
| R2-astra-B4 | Fan-out misses new seams and base. | R2-5 counts the full post-break dependency union. |
| R2-argon-B1 | storage_context would pull storage ownership into base. | R2-2 keeps it in storage. |
| R2-argon-B2 | Member types and the paper adapter have different closures. | R2-2 and R2-3 rows 21–22 rule the adapter move to paper. |
| R2-argon-B3 | Whole modules are unsafe scaffold sinks. | R2-2 assigns individual data and contracts. |
| R2-argon-B4 | orch→bridge needs its test owner. | R2-3 row 11 assigns the test move to orch-core. |
| R2-argon-B5 | usage→hook needs an importer owner. | R2-3 row 4 assigns arch-core-cycles and moves MAX_READ_LINES. |
| R2-argon-B6 | storage→goal requires a separate type and importer owner. | R2-3 row 2 names the landing and the worktrees change. |
| R2-argon-B7 | graph→council was listed as upward. | R2-1 makes it one-directional within the domain layer. |
| R2-argon-B8 | Cross-file edges need co-owners. | R2-3 retains co-owners for rows 3, 6, 13, 14 and 19. Downward edges leave the list. |
| R2-argon-B9 | The narrow facade would break integration tests. | R2-4 defers the two-module facade to the split. |
| R2-fable-B1 | Alias uses undercount dependencies. | E2 regenerates the symbol-level projection. |
| R2-fable-B2 | The store belongs under engine. | R2-1 adopts that measured ordering. |
| R2-fable-B3 | The adapter move would create a research pair. | R2-3 rows 21–22 move the adapter into paper. |

## Round 3

Revise. The three seats returned nonempty answers. Input SHA-256 `e57f5b228b70ab5fb5570ff586744f14f9a10c5af6c55768953814481d1fa935`.

| Member | CLI | Model | Status | Vote | Usage |
| --- | --- | --- | --- | --- | --- |
| astra | `opencode` | gpt-6.2-astra (configured) | ok | revise | 106,596 input and 10,453 output tokens, $3.91 |
| fable | `claude` | claude-fable-5-2 | ok | revise | 28 input and 27,862 output tokens, $3.93 |
| argon | `agy` | gemini-4-argon-high (configured) | ok | approve | 437,810 input and 34,044 output tokens, USD unknown |
| astra follow-up | `opencode` | gpt-6.2-astra (configured) | ok | keep claims as a leaf lock | 38,070 input and 1,424 output tokens, $0.8678056 across five steps |

The D1 addendum adopts three requirements from Astra's follow-up. The record keeps the separate prompt and answer digests and all metered token counters for that call.

| Finding | Concern | Resolution |
| --- | --- | --- |
| R3-astra-B1 | The P3 narrative is stale and misses lock sites. | The amended report identifies the reproduced cases, seven sites and unknown original trigger. |
| R3-astra-B2 | Release totals conceal disagreements and lack cross-family evidence. | Round 4 adjudicates all 32 rows through R1–R4. |
| R3-astra-B3 | P6 has an unlabeled spend population. | The report distinguishes multi-wish and known fin-attributed cost. |
| R3-astra-B4 | The controlled P9 profile remains outstanding. | R8 records the bench/ab-run obligation as pending. |
| R3-astra-B5 | Edge 13 has importer files without owners. | R3 adds the scheduler and briefs assignments. |
| R3-fable-B1 | P3 still calls the captured mechanism unresolved. | The report distinguishes the injected cases and the unknown fin trigger. |
| R3-fable-B2 | There are seven claim mutex sites. | The report identifies five store-spanning sites and two read-only sites. |
| R3-fable-B3 | The report misses child calls under locks. | P3 lists the additional call sites. D1 requires releasing locks before launch. |
| R3-fable-B4 | Other lock waits are unbounded. | P3 and D1 include events, runs, routing and the remaining waits. |
| R3-fable-B5 | Release classification requires per-row evidence and a second reader. | R4 records the reader’s disagreements and limitations. Round 4 rules on the original reasons. |
| Astra follow-up | PID reuse can make an abandoned claim look live. | D1 requires a matching store, unit and attempt ID in `RUNNING` to establish local membership. PID liveness may block takeover. |
| Astra follow-up | A foreign release can leave a stale local entry. | D1 requires finish, cleanup and settle to recheck the disk attempt ID under the store lock before committing and drop any stale local entry. |
| Astra follow-up | A stale dirty baseline can blame the worker for pre-existing edits. | D1 requires resume to resample outside all locks and adopt the baseline after rechecking the reservation under the store lock. |

## Round 4

Approve after confirmation. The three seats returned nonempty answers. Input SHA-256 `2233393c9c71d9b33524a04c116caa2be82fd42dee8f35652051295e534185fe`.

| Member | CLI | Model | Status | Vote | Usage |
| --- | --- | --- | --- | --- | --- |
| astra | `codex exec` | gpt-6.2-astra (configured) | ok | revise | 2,949,738 input and 40,675 output tokens, USD unknown |
| fable | `claude` | claude-fable-5-2 | ok | revise | 58 input and 66,790 output tokens, $5.23 |
| neon | `agy` | gemini-4-neon-xhigh (configured) | ok | revise | 1,123,256 input and 80,891 output tokens, USD unknown |

Neon’s first agy invocation returned an empty answer after Bash access was denied. Its metering is retained. The second answer is counted above. The seats voted to revise, and the core approved after confirming the corrected report.

| Finding | Concern | Resolution |
| --- | --- | --- |
| R4-astra-B1 | Historical classes were copied from the script. | R1 restores the frozen sequence assignments, including 1377 and 1422. |
| R4-astra-B2 | New causes still uses 27/32 without qualification. | R5 uses 24/32 adjudicated, including 21 single-class rows. |
| R4-astra-B3 | The report conflates historical order with final D1. | R6 gives the deddcbde order and the final claims-leaf order. |
| R4-astra-B4 | Closed unknowns and P9 are still described as open. | R7 closes the unknowns. R8 records the profile obligation and corrected source. |
| R4-fable-B1 | The conclusion overstates agreement. | R5 corrects the share and R9 pins the wording. |
| R4-fable-B2 | Leftover and shared-tree causes were handled unevenly. | R2 and R4 apply the owner-local rule and keep three ambiguous rows. |
| R4-neon-B1 | The second reader was not fully independent. | Overruled as blocking. R4 discloses the four dependent rows and the independent three-family result. |
| R4-neon-B2 | 1367 and compound cases need adjudication. | R2 and R3 correct 981, the compounded rows and 1367. The 1434 objection was overruled. |
| R4-neon-B3 | P9 has a stale amendment request and preserved source. | R8 records the assigned profile and investigation.md:192. |
| R4-neon-B4 | The report still lists both unidentifiable questions as open. | R7 closes them and R9 pins the corrected distinction. |

## Round 4 confirmations

- R1 preserves frozen historical classes by sequence.
- R2 records adjudicated classes and the 24/21 totals.
- R3 corrects release 1367’s immediate refusal.
- R4 states the leftover rule and extent of reader independence.
- R5 uses the adjudicated 24/32 in New causes.
- R6 gives the historical and final D1 lock orders.
- R7 closes the two questions the export cannot identify.
- R8 records the profile obligation and correct P9 source.
- R9 pins these distinctions in the investigation validator.

## D1–D16

- **D1** Store → events → runs → routing → claims, with claims as a leaf. Children run outside the locks. Recheck revision and fence before committing. T1–T11 verify the rules.
- **D2** Adopt the eleven layers, owned edge breaks, separate SCC check, facade and fan-out targets.
- **D3** Land only the ruled base data and seam sinks in S1/S2. Preserve compatibility re-exports and assign importer changes.
- **D4** Defer the Round 2 split. Round 4 preserves the crate map and staged split, with a 3.0 or 4.0 owner decision.
- **D5** Touched Rust source files must stay within 800 lines. Split behavior-neutrally.
- **D6** Both arms must finish for F5. Freeze and sign the Arm A stop rule. Unfinished ratios are diagnostic. Rerun B once only for an independently proved engine defect.
- **D7** Run the full matrix on Windows and Linux with named Win32-only exceptions.
- **D8** Independent units start in parallel. Preserve pilot intent through brief lint and the batch pilot record.
- **D9** Codex concurrency is unlimited. Respect the 100 GB disk floor, shared-target locks and three-Claude-lead limit.
- **D10** Record resolved model, effort and tier per worker attempt. Apply the later owner routing and model-selection rules.
- **D11** Record the Pstack deviations under R13. Use Rust for formal checks, require named fail-first assertions under R15, and keep automatic fast-tier promotion off.
- **D12** Use the integrator’s frozen known-red ledger with test, platform, signature, expiry and evidence. It must be empty at F8.
- **D13** The Plan B runner records three independent uncapped seats and explicit usage gaps. Neon replaces Argon in Round 4. Round 4 adjudication supplies approval.
- **D14** The scaffold cap-flag removal changes behavior. Its fail-first runs against deddcbde.
- **D15** Use frozen six-goal metrics and the stricter of 3× fin and 3× arm A for concurrency. Record costs, tokens and rework separately.
- **D16** F0 dogfoods a small real wish in a scratch clone before A/B. Require full receipts, zero manual resumes and correct plain status.
