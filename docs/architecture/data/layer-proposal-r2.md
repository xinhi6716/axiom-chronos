# Architecture layer proposal

[tested] Commit: deddcbde6f8935f15b71820280b9488f14b70e75

[tested] = computed by tested code from measure.py output.
[proposed] = heuristic proposal for council round 2.

Anchor-dependent directions/counts and ownership are proposed; underlying use evidence is tested.

## Provenance and heuristic legend

[proposed] **type_or_constant**: A CamelCase or UPPER_CASE last segment is treated as a type or constant.
[proposed] **snake_symbol**: A lowercase identifier with optional underscore segments is a function candidate.
[proposed] **move_test**: When every use is test_only, move the test to the higher module or tests/.
[proposed] **move_down**: When every last segment is CamelCase or UPPER_CASE, move items below from, to base.
[proposed] **seam_trait**: A module-alone symbol or at least three distinct snake_case function paths needs a seam.
[proposed] **pass_as_data**: If no earlier rule fires, break the from side by passing data; no sink is selected.
[proposed] **file_owner**: Exact files beat directories, longer directory prefixes win, ties join sorted IDs.
[proposed] **proposal_owner**: Vote once per non-test source file, or per distinct symbol's target when moving down. The most frequent file-owner wins; tied winning IDs are sorted and joined. No eligible file or no ownership match yields arch-layers/unowned.
[proposed] **scaffold_candidates**: A symbol named by at least two distinct lower modules is a shared-types scaffold. Type/constant and snake_case candidates land in base at stage S2; other spellings remain candidates with no selected destination.
[proposed] **greedy_order**: Weighted Eades-Lin-Smyth: peel sinks, sources, then maximum out-minus-in. Lexical ties choose the smallest module. Reverse the usual source-first order so dependency sinks have low layer positions and forward edges are up. Only non-test edges participate, weighted by their full use counts.

[proposed] Method rules run in order: move test, move down, seam trait, pass as data; the scaffold rule then adjusts the sink.
[proposed] Source ownership counts distinct non-test files; test-only breaks with no eligible files are unowned. owner_source is owners when any winning vote is mapped, otherwise unowned.
[proposed] Ordering: edges by (from, to); upward by (from_layer, from, to); uses by (file, line, symbol); SCCs lexically; sinks by symbol; owner steps by (lowest from_layer, owner). Anchored module order is retained.

## Council round 2 ruling

ruling-r2.md R2-1, R2-3, R2-5; ruling-r3.md Edge 13 owners; decisions.md PB-46 src/orch/ext.rs; importer owners follow build-plan.md 4

This table governs owners and methods; heuristic proposal columns below remain diagnostic only.

Remove the 24 ruled upward edges, then union the explicit base/seams and moved-code targets. Count every distinct target, including base and seams; retain all other measured edges.

## Ruled upward edges

<table>
<thead><tr><th>Provenance [ruled]</th><th>Edge</th><th>Importer owners</th><th>Side</th><th>Method</th><th>Full symbols [tested]</th></tr></thead>
<tbody>
<tr><td>[ruled]</td><td>storage → engine</td><td>arch-core-cycles</td><td>from</td><td>pass build identity as data</td><td>engine::build_id</td></tr>
<tr><td>[ruled]</td><td>storage → goal</td><td>worktrees</td><td>to</td><td>Goal pure-data closure to base (shared-types S2)</td><td>goal::Goal</td></tr>
<tr><td>[ruled]</td><td>storage → orch</td><td>worktrees; arch-layers</td><td>to</td><td>events and wish_store/is_wish_id to base (shared-types S1/S2)</td><td>orch::events; orch::events::append_event; orch::store; orch::store::wish_store</td></tr>
<tr><td>[ruled]</td><td>usage → hook</td><td>arch-core-cycles</td><td>to</td><td>MAX_READ_LINES to base (shared-types S2)</td><td>hook::MAX_READ_LINES</td></tr>
<tr><td>[ruled]</td><td>usage → laya</td><td>arch-core-cycles</td><td>to</td><td>laya_dir to base (shared-types S2)</td><td>laya::laya_dir</td></tr>
<tr><td>[ruled]</td><td>usage → orch</td><td>arch-layers; arch-core-cycles</td><td>from</td><td>pass units, receipts, evidence, store lists and lock as data; events in base</td><td>orch; orch::FIXES_KIND; orch::events::Event; orch::events::UNIT_STATE; orch::events::read_events; orch::evidence; orch::is_wish_id; orch::parse_brief; orch::read_units; orch::receipts::parse_timestamp; orch::receipts::read_routing; orch::store::lock_store; orch::wish_store; orch::wish_stores</td></tr>
<tr><td>[ruled]</td><td>usage → session</td><td>receipts</td><td>to</td><td>render::comma to base (shared-types S2)</td><td>session::render::comma</td></tr>
<tr><td>[ruled]</td><td>codex → council</td><td>scheduler</td><td>to</td><td>BudgetError and env_value to base (council C1)</td><td>council::budgets::BudgetError; council::budgets::env_value</td></tr>
<tr><td>[ruled]</td><td>codex → engine</td><td>briefs</td><td>from</td><td>pass effective model settings as data</td><td>engine::policy::effective_models</td></tr>
<tr><td>[ruled]</td><td>codex → orch</td><td>briefs</td><td>from</td><td>move Brief-taking routing entry into orch; codex takes plain data</td><td>orch::parse::Brief; orch::parse::parse_map; orch::store::read_units</td></tr>
<tr><td>[ruled]</td><td>orch → bridge</td><td>orch-core</td><td>from</td><td>move reply_byte_cap_measures_whole_bridge_value test and both assertions into bridge</td><td>bridge::call_body</td></tr>
<tr><td>[ruled]</td><td>orch → council</td><td>accept-gate</td><td>from</td><td>pass stage note as data</td><td>council::stage_note_at</td></tr>
<tr><td>[ruled]</td><td>orch → engine</td><td>orch-core; accept-gate; scheduler; briefs</td><td>from</td><td>move policy command arms up; base-only constants down, otherwise pass data; pstack-gates owns engine-side changes</td><td>engine::FILES; engine::interjections::paused; engine::kinds::REVIEW_RECORDED; engine::policy::ReviewerMode; engine::policy::ReviewerMode::AstraMax; engine::policy::ReviewerMode::Both; engine::policy::ReviewerMode::Claude; engine::policy::load; engine::policy::set</td></tr>
<tr><td>[ruled]</td><td>orch → goal</td><td>orch-core; accept-gate; scheduler</td><td>to type/from calls</td><td>Goal pure-data closure to base (shared-types S2); pass load/disk_pause results as data</td><td>goal; goal::Goal; goal::accept_hold; goal::disk_pause; goal::load</td></tr>
<tr><td>[ruled]</td><td>orch → graph</td><td>scheduler</td><td>from</td><td>conflict oracle trait in seams implemented by graph</td><td>graph::conflicts; graph::conflicts::blocking</td></tr>
<tr><td>[ruled]</td><td>orch → laya</td><td>orch-core</td><td>from</td><td>verdict observer trait in seams registered at composition</td><td>laya::router::observe_verdict</td></tr>
<tr><td>[ruled]</td><td>orch → research_program</td><td>accept-gate</td><td>from</td><td>seams::domain gate; never default success</td><td>research_program::gate</td></tr>
<tr><td>[ruled]</td><td>orch → setup</td><td>orch-core</td><td>from</td><td>four setup command arms to cli; scaffold amendment for cli owner</td><td>setup::cancel; setup::keep; setup::start; setup::status</td></tr>
<tr><td>[ruled]</td><td>engine → council</td><td>arch-layers; pstack-gates</td><td>from</td><td>claude_call seam names no council type; FABLE_MODEL from base or passed as data</td><td>council; council::FABLE_MODEL; council::claude_call</td></tr>
<tr><td>[ruled]</td><td>memory → graph</td><td>arch-core-cycles</td><td>from</td><td>transactional graph seam preserves transaction, revision and rollback</td><td>graph::GraphStore::open_existing; graph::TypedWrite; graph::lint::check; graph::store::apply_typed; graph::store::migrate</td></tr>
<tr><td>[ruled]</td><td>council → paper</td><td>council-followup</td><td>from</td><td>paper_member.rs moves to paper</td><td>paper::members::PaperMember</td></tr>
<tr><td>[ruled]</td><td>council → research_program</td><td>council-followup</td><td>from</td><td>paper_member.rs moves to paper; no MemberCall/MemberReply/ResearchMember sink</td><td>research_program::investigation::MemberCall; research_program::investigation::MemberReply; research_program::investigation::ResearchMember</td></tr>
<tr><td>[ruled]</td><td>laya → evolve</td><td>arch-layers</td><td>from</td><td>narrow RepoOps seam implemented by evolve and injected higher up</td><td>evolve::repo::check; evolve::repo::create_branch</td></tr>
<tr><td>[ruled]</td><td>desktop → cli</td><td>arch-live</td><td>to</td><td>doctor checks to service::diagnostics (arch-core-cycles lands); cli keeps output wrapper</td><td>cli::doctor; cli::doctor::Check; cli::doctor::checks</td></tr>
</tbody>
</table>

## Ruled fan-out projection

<table>
<thead><tr><th>Provenance [ruled]</th><th>Module</th><th>Target count</th><th>All targets (including base/seams)</th></tr></thead>
<tbody>
<tr><td>[ruled]</td><td>app</td><td>6</td><td>base; goal; orch; session; storage; usage</td></tr>
<tr><td>[ruled]</td><td>base</td><td>0</td><td>—</td></tr>
<tr><td>[ruled]</td><td>board</td><td>2</td><td>base; codex</td></tr>
<tr><td>[ruled]</td><td>bridge</td><td>16</td><td>base; codex; council; engine; goal; graph; laya; linux; memory; orch; paper; provenance; research_program; review; storage; usage</td></tr>
<tr><td>[ruled]</td><td>cli</td><td>24</td><td>base; bridge; codegraph; codex; council; desktop; engine; evolve; graph; hook; laya; memory; modes; orch; provenance; research_program; review; seams; service; session; setup; storage; usage; workshop</td></tr>
<tr><td>[ruled]</td><td>codegraph</td><td>1</td><td>base</td></tr>
<tr><td>[ruled]</td><td>codex</td><td>3</td><td>base; codegraph; usage</td></tr>
<tr><td>[ruled]</td><td>compute</td><td>3</td><td>base; seams; usage</td></tr>
<tr><td>[ruled]</td><td>council</td><td>7</td><td>base; codex; engine; orch; seams; storage; usage</td></tr>
<tr><td>[ruled]</td><td>desktop</td><td>21</td><td>app; base; board; bridge; codex; council; engine; evolve; goal; graph; host; memory; modes; orch; paper; research_workspace; seams; service; session; storage; usage</td></tr>
<tr><td>[ruled]</td><td>engine</td><td>8</td><td>base; codex; goal; memory; orch; seams; storage; usage</td></tr>
<tr><td>[ruled]</td><td>evolve</td><td>9</td><td>base; engine; goal; memory; orch; seams; session; storage; usage</td></tr>
<tr><td>[ruled]</td><td>goal</td><td>3</td><td>base; orch; storage</td></tr>
<tr><td>[ruled]</td><td>graph</td><td>9</td><td>base; codex; council; engine; goal; memory; orch; seams; usage</td></tr>
<tr><td>[ruled]</td><td>hook</td><td>6</td><td>base; engine; goal; graph; orch; usage</td></tr>
<tr><td>[ruled]</td><td>host</td><td>5</td><td>base; council; session; storage; usage</td></tr>
<tr><td>[ruled]</td><td>laya</td><td>6</td><td>base; engine; goal; orch; seams; usage</td></tr>
<tr><td>[ruled]</td><td>linux</td><td>1</td><td>base</td></tr>
<tr><td>[ruled]</td><td>memory</td><td>3</td><td>base; orch; seams</td></tr>
<tr><td>[ruled]</td><td>modes</td><td>9</td><td>base; codex; council; engine; memory; orch; paper; review; usage</td></tr>
<tr><td>[ruled]</td><td>orch</td><td>4</td><td>base; codex; seams; storage</td></tr>
<tr><td>[ruled]</td><td>paper</td><td>6</td><td>base; council; engine; research_program; seams; usage</td></tr>
<tr><td>[ruled]</td><td>provenance</td><td>2</td><td>base; engine</td></tr>
<tr><td>[ruled]</td><td>research_program</td><td>4</td><td>base; council; orch; seams</td></tr>
<tr><td>[ruled]</td><td>research_workspace</td><td>4</td><td>base; paper; research_program; seams</td></tr>
<tr><td>[ruled]</td><td>review</td><td>6</td><td>base; codex; council; engine; orch; usage</td></tr>
<tr><td>[ruled]</td><td>routines</td><td>2</td><td>base; seams</td></tr>
<tr><td>[ruled]</td><td>seams</td><td>0</td><td>—</td></tr>
<tr><td>[ruled]</td><td>service</td><td>13</td><td>base; codegraph; codex; engine; goal; graph; host; modes; provenance; routines; seams; session; usage</td></tr>
<tr><td>[ruled]</td><td>session</td><td>12</td><td>base; codegraph; codex; council; engine; goal; hook; modes; orch; provenance; setup; storage</td></tr>
<tr><td>[ruled]</td><td>setup</td><td>3</td><td>base; orch; storage</td></tr>
<tr><td>[ruled]</td><td>storage</td><td>1</td><td>base</td></tr>
<tr><td>[ruled]</td><td>usage</td><td>2</td><td>base; storage</td></tr>
<tr><td>[ruled]</td><td>workshop</td><td>5</td><td>base; codex; laya; seams; usage</td></tr>
</tbody>
</table>

## Summary

<table>
<thead><tr><th>Provenance [proposed]</th><th>Metric</th><th>Value</th></tr></thead>
<tbody>
<tr><td>[tested]</td><td>top_modules</td><td>34</td></tr>
<tr><td>[tested]</td><td>edges</td><td>218</td></tr>
<tr><td>[tested]</td><td>test_only_edges</td><td>1</td></tr>
<tr><td>[tested]</td><td>pairs</td><td>21</td></tr>
<tr><td>[tested]</td><td>sccs</td><td>20; 2</td></tr>
<tr><td>[proposed]</td><td>upward_edges</td><td>24</td></tr>
<tr><td>[proposed]</td><td>upward_uses</td><td>88</td></tr>
<tr><td>[proposed]</td><td>upward_test_only_edges</td><td>1</td></tr>
<tr><td>[proposed]</td><td>same_layer_edges</td><td>12</td></tr>
<tr><td>[proposed]</td><td>down_edges</td><td>182</td></tr>
</tbody>
</table>

## Layers

<table>
<thead><tr><th>Provenance [proposed]</th><th>Layer</th><th>Name</th><th>Modules</th></tr></thead>
<tbody>
<tr><td>[proposed]</td><td>0</td><td>base</td><td>base; seams</td></tr>
<tr><td>[proposed]</td><td>1</td><td>infra</td><td>linux; codegraph; storage; usage</td></tr>
<tr><td>[proposed]</td><td>2</td><td>codex</td><td>codex</td></tr>
<tr><td>[proposed]</td><td>3</td><td>store</td><td>orch</td></tr>
<tr><td>[proposed]</td><td>4</td><td>engine</td><td>engine; goal; setup; memory; routines</td></tr>
<tr><td>[proposed]</td><td>5</td><td>domain</td><td>council; graph; hook; laya; review; provenance</td></tr>
<tr><td>[proposed]</td><td>6</td><td>research</td><td>paper; research_program; research_workspace</td></tr>
<tr><td>[proposed]</td><td>7</td><td>orchestration</td><td>evolve; session; modes; board; compute; workshop</td></tr>
<tr><td>[proposed]</td><td>8</td><td>hosts</td><td>bridge; host; service; app</td></tr>
<tr><td>[proposed]</td><td>9</td><td>desktop</td><td>desktop</td></tr>
<tr><td>[proposed]</td><td>10</td><td>cli</td><td>cli</td></tr>
</tbody>
</table>

## Bidirectional pairs

<table>
<thead><tr><th>Provenance [proposed]</th><th>Pair</th><th>Layers</th><th>Up</th><th>a → b [tested]</th><th>b → a [tested]</th></tr></thead>
<tbody>
<tr><td>[proposed]</td><td>bridge ↔ orch</td><td>8, 3</td><td>orch-&gt;bridge</td><td>src/bridge/codex_tool.rs:2 orch::summary; src/bridge/codex_tool.rs:2 orch::summary::Next; src/bridge/codex_tool.rs:2 orch::summary::Outcome; src/bridge/codex_tool.rs:2 orch::summary::ReviewItem; src/bridge/codex_tool.rs:10 orch; src/bridge/codex_tool.rs:52 orch::parse_brief; src/bridge/codex_tool.rs:57 orch::store_for; src/bridge/codex_tool.rs:59 orch::summary::cycle_ready; src/bridge/codex_tool.rs:65 orch::summary::cycle_ready; src/bridge/codex_tool.rs:67 orch::summary::cycle_core; src/bridge/codex_tool.rs:68 orch::summary::cycle_handoff; src/bridge/codex_tool.rs:111 orch::read_units; src/bridge/codex_tool.rs:124 orch::run; src/bridge/codex_tool.rs:144 orch::evidence; src/bridge/codex_tool.rs:167 orch::append_evidence; src/bridge/codex_tool.rs:170 orch::Evidence; src/bridge/codex_tool.rs:189 orch::abort_unit; src/bridge/codex_tool.rs:211 orch::Finished; src/bridge/codex_tool.rs:217 orch::unit_brief; src/bridge/codex_tool.rs:219 orch::current_attempt; src/bridge/codex_tool.rs:221 orch::lifecycle::final_matrix; src/bridge/codex_tool.rs:228 orch::selfcheck_state; src/bridge/codex_tool.rs:229 orch::SelfCheckState::NotRequired; src/bridge/codex_tool.rs:229 orch::SelfCheckState::Passed; src/bridge/codex_tool.rs:234 orch::current_attempt; src/bridge/codex_tool.rs:249 orch::lifecycle::checkpoint_stage; src/bridge/codex_tool.rs:255 orch::AutoAccept::Skipped; src/bridge/codex_tool.rs:259 orch::accept_if_ready; src/bridge/codex_tool.rs:262 orch::AutoAccept::Ran; src/bridge/codex_tool.rs:270 orch::summary::summary; src/bridge/codex_tool.rs:275 orch::AutoAccept::Skipped; src/bridge/codex_tool.rs:277 orch::summary::one_line; src/bridge/codex_tool.rs:281 orch::summary::one_line; src/bridge/codex_tool.rs:288 orch::derive_state; src/bridge/codex_tool.rs:289 orch::evidence; src/bridge/codex_tool.rs:290 orch::needs_accept; src/bridge/codex_tool.rs:305 orch::summary::one_line; src/bridge/codex_tool.rs:312 orch::summary::summary; src/bridge/codex_tool.rs:318 orch::summary::MAX_PATH_SAMPLE; src/bridge/codex_tool.rs:322 orch::summary::MAX_PATH_SAMPLE; src/bridge/codex_tool.rs:329 orch::summary::MAX_PATH_SAMPLE; src/bridge/codex_tool.rs:336 orch::summary::one_line; src/bridge/codex_tool.rs:340 orch::summary::Next::Done; src/bridge/codex_tool.rs:342 orch::summary::next_for; src/bridge/codex_tool.rs:355 orch::summary::Next::Wait; src/bridge/codex_tool.rs:372 orch::summary::Next::Review; src/bridge/codex_tool.rs:373 orch::read_units; src/bridge/codex_tool.rs:384 orch::summary::Next::Review; src/bridge/codex_tool.rs:384 orch::summary::next_for; src/bridge/codex_tool.rs:392 orch::lifecycle::checkpoint_stage; src/bridge/codex_tool.rs:402 orch::pack_path; src/bridge/codex_tool.rs:411 orch::derive_state; src/bridge/codex_tool.rs:412 orch::evidence; src/bridge/codex_tool.rs:413 orch::needs_accept; src/bridge/codex_tool.rs:416 orch::summary::Next::Review; src/bridge/codex_tool.rs:418 orch::summary::Next::Review; src/bridge/codex_tool.rs:420 orch::summary::Next::Done; src/bridge/codex_tool.rs:422 orch::summary::next_for; src/bridge/codex_tool.rs:448 orch::summary::one_line; src/bridge/codex_tool.rs:549 orch::store_for; src/bridge/codex_tool.rs:602 orch::lifecycle::begin_dispatch; src/bridge/codex_tool.rs:606 orch::evidence; src/bridge/codex_tool.rs:607 orch::derive_state; src/bridge/codex_tool.rs:607 orch::needs_accept; src/bridge/codex_tool.rs:621 orch::read_units; src/bridge/codex_tool.rs:633 orch::evidence; src/bridge/codex_tool.rs:640 orch::pack_path; src/bridge/codex_tool.rs:651 orch::review_pack; src/bridge/codex_tool.rs:664 orch::Finished; src/bridge/codex_tool.rs:691 orch::lifecycle::report_paths; src/bridge/codex_tool.rs:721 orch::Begin::Run; src/bridge/codex_tool.rs:740 orch::lifecycle::checkpoint_routing; src/bridge/codex_tool.rs:802 orch::lifecycle::checkpoint_worker; src/bridge/codex_tool.rs:808 orch::unit_lane; src/bridge/codex_tool.rs:814 orch::unit_brief; src/bridge/codex_tool.rs:815 orch::lifecycle::validate_red; src/bridge/codex_tool.rs:830 orch::lifecycle::record_red; src/bridge/codex_tool.rs:837 orch::scratch_dir; src/bridge/codex_tool.rs:839 orch::scratch_dir; src/bridge/codex_tool.rs:841 orch::store::storage_context; src/bridge/codex_tool.rs:889 orch::lifecycle::suspend_claim; src/bridge/codex_tool.rs:894 orch::record_stage; src/bridge/codex_tool.rs:908 orch::receipts::read_runs; src/bridge/codex_tool.rs:909 orch::receipts::RunRecord; src/bridge/codex_tool.rs:909 orch::receipts::record_run; src/bridge/codex_tool.rs:917 orch::lifecycle::suspend_claim; src/bridge/codex_tool.rs:925 orch::lifecycle::validate_red; src/bridge/codex_tool.rs:928 orch::lifecycle::checkpoint_worker; src/bridge/codex_tool.rs:933 orch::receipts::RoutingReceipt; src/bridge/codex_tool.rs:950 orch::receipts::read_routing; src/bridge/codex_tool.rs:955 orch::receipts::record_routing; src/bridge/codex_tool.rs:974 orch::store::with_lock; src/bridge/codex_tool.rs:975 orch::events::read_events; src/bridge/codex_tool.rs:979 orch::events::append_event; src/bridge/codex_tool.rs:991 orch::receipts::read_runs; src/bridge/codex_tool.rs:992 orch::receipts::record_run; src/bridge/codex_tool.rs:994 orch::receipts::RunRecord; src/bridge/codex_tool.rs:1004 orch::lifecycle::finish_checkpointed; src/bridge/codex_tool.rs:1007 orch::lifecycle::suspend_claim; src/bridge/codex_tool.rs:1045 orch::lifecycle::suspend_claim; src/bridge/codex_tool.rs:1063 orch::record_stage; src/bridge/council_tool.rs:13 orch; src/bridge/council_tool.rs:333 orch::store_for; src/bridge/paper_tool.rs:157 orch::events [test]; src/bridge/paper_tool.rs:196 orch::events::read_events [test]; src/bridge/tools.rs:10 orch; src/bridge/tools.rs:88 orch::store_for; src/bridge/tools.rs:197 orch::summary::MAX_REPLY_BYTES; src/bridge/tools.rs:245 orch::accept_output_path; src/bridge/tools.rs:285 orch::SelfCheckState::NotRequired; src/bridge/tools.rs:286 orch::SelfCheckState::Missing; src/bridge/tools.rs:287 orch::SelfCheckState::Stale; src/bridge/tools.rs:288 orch::SelfCheckState::Failed; src/bridge/tools.rs:289 orch::SelfCheckState::Passed; src/bridge/tools.rs:291 orch::summary::next_for; src/bridge/tools.rs:296 orch::SelfCheckState::NotRequired; src/bridge/tools.rs:296 orch::SelfCheckState::Passed; src/bridge/tools.rs:303 orch::summary::one_line; src/bridge/tools.rs:485 orch::run; src/bridge/tools.rs:638 orch::store_for_goal; src/bridge/tools.rs:660 orch::read_units; src/bridge/tools.rs:661 orch::events::read_events; src/bridge/tools.rs:663 orch::read_verdict; src/bridge/tools.rs:666 orch::evidence; src/bridge/tools.rs:666 orch::waivers</td><td>src/orch/summary.rs:273 bridge::call_body [test]</td></tr>
<tr><td>[proposed]</td><td>cli ↔ desktop</td><td>10, 9</td><td>desktop-&gt;cli</td><td>src/cli/mod.rs:666 desktop::parse_options; src/cli/mod.rs:667 desktop::run</td><td>src/desktop/live.rs:7 cli::doctor; src/desktop/live.rs:1699 cli::doctor::checks; src/desktop/live.rs:2524 cli::doctor::Check</td></tr>
<tr><td>[proposed]</td><td>codex ↔ council</td><td>2, 5</td><td>codex-&gt;council</td><td>src/codex/slots.rs:4 council::budgets::BudgetError; src/codex/slots.rs:66 council::budgets::env_value</td><td>src/council/member.rs:232 codex::slots::home</td></tr>
<tr><td>[proposed]</td><td>codex ↔ engine</td><td>2, 4</td><td>codex-&gt;engine</td><td>src/codex/routing.rs:150 engine::policy::effective_models</td><td>src/engine/adjudicator.rs:9 codex::AppServer; src/engine/calls.rs:7 codex::AppServer; src/engine/calls.rs:7 codex::RunRequest; src/engine/dual_core.rs:8 codex::AppServer; src/engine/finding_verification.rs:8 codex::AppServer; src/engine/policy.rs:80 codex::routing::routed_store; src/engine/policy.rs:283 codex::routing::parse_tier; src/engine/policy.rs:284 codex::routing::Tier::Luna; src/engine/policy.rs:291 codex::routing::parse_effort; src/engine/self_check.rs:3 codex::AppServer; src/engine/self_check.rs:3 codex::RunRequest</td></tr>
<tr><td>[proposed]</td><td>codex ↔ orch</td><td>2, 3</td><td>codex-&gt;orch</td><td>src/codex/routing.rs:11 orch::parse::Brief; src/codex/routing.rs:25 orch::store::read_units; src/codex/routing.rs:29 orch::parse::parse_map; src/codex/routing.rs:382 orch::parse::parse_map</td><td>src/orch/evidence.rs:1202 codex::routing::read_snapshot; src/orch/lifecycle.rs:55 codex::routing::RoutingSnapshot; src/orch/lifecycle.rs:155 codex::routing::RoutingSnapshot; src/orch/lifecycle.rs:720 codex::routing::routed_store; src/orch/parse.rs:436 codex::routing; src/orch/parse.rs:436 codex::routing::Routing; src/orch/parse.rs:436 codex::routing::Tier; src/orch/parse.rs:452 codex::routing::parse_tier; src/orch/parse.rs:453 codex::routing::parse_effort; src/orch/parse.rs:454 codex::routing::Risk; src/orch/parse.rs:457 codex::routing::Tier::Luna; src/orch/parse.rs:461 codex::routing::check_rubric; src/orch/report.rs:556 codex::role_matches; src/orch/report.rs:717 codex::slots::from_env; src/orch/store.rs:917 codex::routing::FixRecord; src/orch/store.rs:929 codex::routing::Effort; src/orch/store.rs:929 codex::routing::Tier; src/orch/store.rs:933 codex::routing; src/orch/store.rs:933 codex::routing::Escalation; src/orch/store.rs:933 codex::routing::FixRecord; src/orch/store.rs:933 codex::routing::Risk; src/orch/store.rs:933 codex::routing::Routing; src/orch/store.rs:933 codex::routing::Rule; src/orch/store.rs:961 codex::routing::read_snapshot; src/orch/store.rs:986 codex::routing::Rule::ExplicitModel; src/orch/store.rs:994 codex::routing::parse_tier; src/orch/store.rs:995 codex::routing::parse_effort; src/orch/store.rs:1025 codex::routing::check_rubric; src/orch/store.rs:1028 codex::routing::Rule::PlanException; src/orch/store.rs:1030 codex::routing::escalate; src/orch/store.rs:1031 codex::routing::Escalation::Next; src/orch/store.rs:1031 codex::routing::Rule::FixEscalation; src/orch/store.rs:1032 codex::routing::Escalation::Saturated; src/orch/store.rs:1045 codex::routing::parse_tier; src/orch/store.rs:1047 codex::routing::parse_effort; src/orch/store.rs:1762 codex::routing::parse_tier; src/orch/store.rs:1765 codex::routing::Tier::Luna; src/orch/store.rs:1771 codex::routing::parse_effort; src/orch/store.rs:1836 codex::routing; src/orch/store.rs:1848 codex::routing::fix_record_path; src/orch/store.rs:1867 codex::routing::write_fix</td></tr>
<tr><td>[proposed]</td><td>council ↔ engine</td><td>5, 4</td><td>engine-&gt;council</td><td>src/council/mod.rs:750 engine::budgets::record_model; src/council/mod.rs:753 engine::budgets::Role::CouncilMember</td><td>src/engine/calls.rs:8 council; src/engine/calls.rs:87 council::claude_call; src/engine/dual_core.rs:9 council; src/engine/dual_core.rs:127 council::FABLE_MODEL</td></tr>
<tr><td>[proposed]</td><td>council ↔ orch</td><td>5, 3</td><td>orch-&gt;council</td><td>src/council/mod.rs:715 orch::store::is_wish_id; src/council/mod.rs:727 orch::store::storage_context</td><td>src/orch/report.rs:713 council::stage_note_at</td></tr>
<tr><td>[proposed]</td><td>council ↔ paper</td><td>5, 6</td><td>council-&gt;paper</td><td>src/council/paper_member.rs:8 paper::members::PaperMember</td><td>src/paper/disclosure.rs:62 council::Status::Ok; src/paper/model.rs:47 council::Status; src/paper/model.rs:99 council::Status; src/paper/models.rs:21 council::FABLE_MODEL; src/paper/models.rs:23 council::FABLE_MODEL; src/paper/review.rs:7 council::Status; src/paper/review.rs:161 council::Status::Ok; src/paper/runner.rs:3 council::Status; src/paper/runner.rs:201 council::Status::Failed; src/paper/runner.rs:223 council::Status::BudgetCut; src/paper/runner.rs:291 council::Status::Ok; src/paper/service.rs:77 council::DEFAULT_FABLE_CAP_USD</td></tr>
<tr><td>[proposed]</td><td>council ↔ research_program</td><td>5, 6</td><td>council-&gt;research_program</td><td>src/council/paper_member.rs:9 research_program::investigation::MemberCall; src/council/paper_member.rs:9 research_program::investigation::MemberReply; src/council/paper_member.rs:9 research_program::investigation::ResearchMember</td><td>src/research_program/adjudication.rs:7 council::Status; src/research_program/adjudication.rs:107 council::Status::Ok; src/research_program/adjudication.rs:108 council::Status::Malformed; src/research_program/budget.rs:193 council::settings::parse_argon_every_round; src/research_program/budget.rs:194 council::budgets::env_value; src/research_program/budget.rs:194 council::settings::ARGON_EVERY_ROUND_ENV; src/research_program/budget.rs:195 council::settings::load; src/research_program/budget.rs:197 council::Budgets::from_env; src/research_program/investigation.rs:2 council::Status; src/research_program/investigation.rs:158 council::Status::Ok; src/research_program/investigation.rs:184 council::Status::Malformed; src/research_program/runner.rs:13 council; src/research_program/runner.rs:13 council::Status; src/research_program/runner.rs:39 council::Setup; src/research_program/runner.rs:40 council::CrossReply; src/research_program/runner.rs:40 council::CrossRequest; src/research_program/runner.rs:53 council::Setup; src/research_program/runner.rs:64 council::run_with_events; src/research_program/runner.rs:66 council::Request; src/research_program/runner.rs:160 council::Status::BudgetCut; src/research_program/runner.rs:171 council::Status::Ok; src/research_program/runner.rs:178 council::Status::Malformed; src/research_program/runner.rs:236 council::Status::Ok; src/research_program/runner.rs:238 council::Status::BudgetCut; src/research_program/runner.rs:240 council::Status::Malformed; src/research_program/runner.rs:258 council::Status::Ok; src/research_program/runner.rs:259 council::Status::Ok; src/research_program/runner.rs:542 council::Status::Ok; src/research_program/runner.rs:713 council::DIGEST_MAX_CHARS; src/research_program/runner.rs:716 council::DIGEST_MAX_CHARS</td></tr>
<tr><td>[proposed]</td><td>engine ↔ orch</td><td>4, 3</td><td>orch-&gt;engine</td><td>src/engine/adjudicator.rs:11 orch; src/engine/adjudicator.rs:12 orch::events; src/engine/adjudicator.rs:12 orch::events::Event; src/engine/adjudicator.rs:108 orch::events::append_event; src/engine/adjudicator.rs:150 orch::events::read_events; src/engine/adjudicator.rs:221 orch::events::append_event; src/engine/adjudicator.rs:289 orch::read_verdict; src/engine/adjudicator.rs:315 orch::events::read_events; src/engine/adjudicator.rs:336 orch::read_units; src/engine/adjudicator.rs:341 orch::standing_unit; src/engine/adjudicator.rs:343 orch::evidence; src/engine/adjudicator.rs:348 orch::read_verdict; src/engine/adjudicator.rs:350 orch::waivers; src/engine/adjudicator.rs:357 orch::append_evidence; src/engine/adjudicator.rs:360 orch::waive_row; src/engine/adjudicator.rs:368 orch::evidence::update_unit_state; src/engine/adjudicator.rs:372 orch::events::read_events; src/engine/adjudicator.rs:381 orch::events::append_event; src/engine/approvals.rs:4 orch::events::Event; src/engine/approvals.rs:4 orch::events::append_event; src/engine/approvals.rs:4 orch::events::append_if; src/engine/approvals.rs:4 orch::events::read_events; src/engine/approvals.rs:5 orch::store::wish_of_store; src/engine/approvals.rs:6 orch::store_for; src/engine/approvals.rs:6 orch::unit_brief; src/engine/budgets.rs:4 orch::events; src/engine/budgets.rs:4 orch::events::Event; src/engine/budgets.rs:64 orch::events::read_events; src/engine/budgets.rs:89 orch::events::append_event; src/engine/budgets.rs:115 orch::events::append_event; src/engine/calls.rs:111 orch::events [test]; src/engine/calls.rs:203 orch::events::read_events [test]; src/engine/calls.rs:257 orch::events::read_events [test]; src/engine/dual_core.rs:10 orch::events; src/engine/dual_core.rs:104 orch::events::append_event; src/engine/dual_core.rs:134 orch::events::append_event; src/engine/dual_core.rs:147 orch::events::append_event; src/engine/finding_verification.rs:9 orch; src/engine/finding_verification.rs:9 orch::Evidence; src/engine/finding_verification.rs:9 orch::Finding; src/engine/finding_verification.rs:9 orch::Severity; src/engine/finding_verification.rs:9 orch::events; src/engine/finding_verification.rs:47 orch::events::read_events; src/engine/finding_verification.rs:99 orch::CARRIED_MARK; src/engine/finding_verification.rs:101 orch::review_verdict_path; src/engine/finding_verification.rs:103 orch::parse_verdict; src/engine/finding_verification.rs:112 orch::waivers; src/engine/finding_verification.rs:117 orch::review_id; src/engine/finding_verification.rs:131 orch::Severity::Blocker; src/engine/finding_verification.rs:132 orch::Severity::Major; src/engine/finding_verification.rs:133 orch::Severity::Minor; src/engine/finding_verification.rs:159 orch::evidence; src/engine/finding_verification.rs:178 orch::CARRIED_MARK; src/engine/finding_verification.rs:206 orch::events::read_events; src/engine/finding_verification.rs:208 orch::events::read_events; src/engine/finding_verification.rs:255 orch::events::append_event; src/engine/finding_verification.rs:296 orch::CHECKED_KIND; src/engine/finding_verification.rs:303 orch::append_evidence; src/engine/finding_verification.rs:307 orch::CHECKED_KIND; src/engine/finding_verification.rs:321 orch::evidence; src/engine/interjections.rs:5 orch; src/engine/interjections.rs:6 orch::events; src/engine/interjections.rs:6 orch::events::Event; src/engine/interjections.rs:32 orch::StoreLock; src/engine/interjections.rs:35 orch::lock_store; src/engine/interjections.rs:41 orch::store_for_goal; src/engine/interjections.rs:52 orch::lock_store; src/engine/interjections.rs:57 orch::events::append_event; src/engine/interjections.rs:58 orch::events::append_event; src/engine/interjections.rs:74 orch::lock_store; src/engine/interjections.rs:78 orch::events::append_event; src/engine/interjections.rs:86 orch::events::append_event; src/engine/interjections.rs:115 orch::lock_store; src/engine/interjections.rs:116 orch::events::read_events; src/engine/interjections.rs:125 orch::events::append_event; src/engine/interjections.rs:140 orch::lock_store; src/engine/interjections.rs:141 orch::events::read_events; src/engine/interjections.rs:142 orch::events::append_event; src/engine/interjections.rs:153 orch::events::read_events; src/engine/interjections.rs:185 orch::events::read_events; src/engine/self_check.rs:5 orch; src/engine/self_check.rs:46 orch::SelfCheckState; src/engine/self_check.rs:61 orch::Evidence; src/engine/self_check.rs:65 orch::summary::test_counts; src/engine/self_check.rs:87 orch::unit_brief; src/engine/self_check.rs:88 orch::evidence; src/engine/self_check.rs:90 orch::Evidence; src/engine/self_check.rs:132 orch::read_units; src/engine/self_check.rs:143 orch::accept_output_path; src/engine/self_check.rs:202 orch::unit_brief; src/engine/self_check.rs:211 orch::evidence; src/engine/self_check.rs:236 orch::unit_brief; src/engine/self_check.rs:237 orch::snapshot; src/engine/self_check.rs:242 orch::snapshot; src/engine/self_check.rs:275 orch::unit_lane; src/engine/self_check.rs:293 orch::snapshot; src/engine/self_check.rs:322 orch::parse::covers; src/engine/self_check.rs:323 orch::snapshot; src/engine/self_check.rs:349 orch::evidence; src/engine/self_check.rs:362 orch::append_evidence; src/engine/self_check.rs:365 orch::Evidence; src/engine/self_check.rs:388 orch::record_verify; src/engine/self_check.rs:395 orch::lifecycle::final_matrix; src/engine/self_check.rs:448 orch::read_units; src/engine/self_check.rs:454 orch::current_attempt; src/engine/self_check.rs:455 orch::selfcheck_state; src/engine/self_check.rs:456 orch::SelfCheckState::NotRequired; src/engine/self_check.rs:456 orch::SelfCheckState::Passed; src/engine/self_check.rs:459 orch::unit_brief; src/engine/self_check.rs:460 orch::read_claims; src/engine/self_check.rs:462 orch::parse::overlaps; src/engine/self_check.rs:469 orch::evidence; src/engine/self_check.rs:470 orch::derive_state; src/engine/self_check.rs:470 orch::needs_accept; src/engine/self_check.rs:480 orch::snapshot; src/engine/self_check.rs:492 orch::lifecycle::final_matrix; src/engine/self_check.rs:494 orch::selfcheck_state; src/engine/self_check.rs:495 orch::SelfCheckState::NotRequired; src/engine/self_check.rs:495 orch::SelfCheckState::Passed</td><td>src/orch/commands.rs:83 engine::policy::load; src/orch/commands.rs:84 engine::policy::set; src/orch/evidence.rs:769 engine::policy::load; src/orch/evidence.rs:771 engine::policy::ReviewerMode; src/orch/evidence.rs:773 engine::policy::ReviewerMode::Claude; src/orch/evidence.rs:774 engine::policy::ReviewerMode::Both; src/orch/evidence.rs:774 engine::policy::ReviewerMode::Claude; src/orch/evidence.rs:777 engine::policy::ReviewerMode::AstraMax; src/orch/evidence.rs:777 engine::policy::ReviewerMode::Both; src/orch/evidence.rs:1036 engine::kinds::REVIEW_RECORDED; src/orch/lifecycle/scheduler.rs:54 engine::interjections::paused; src/orch/restore.rs:9 engine::FILES</td></tr>
<tr><td>[proposed]</td><td>engine ↔ storage</td><td>4, 1</td><td>storage-&gt;engine</td><td>src/engine/mod.rs:227 storage::Owner; src/engine/mod.rs:228 storage::Owner; src/engine/mod.rs:229 storage::SYSTEM_PROJECT; src/engine/mod.rs:248 storage::dir; src/engine/mod.rs:261 storage::Class; src/engine/mod.rs:261 storage::Lease; src/engine/mod.rs:261 storage::Ledger; src/engine/mod.rs:264 storage::Ledger::open; src/engine/mod.rs:267 storage::Class::EngineCopy; src/engine/mod.rs:272 storage::ledger::normalize; src/engine/mod.rs:287 storage::retention::AuditRecord; src/engine/mod.rs:288 storage; src/engine/mod.rs:288 storage::Class; src/engine/mod.rs:288 storage::EntryState; src/engine/mod.rs:288 storage::Ledger; src/engine/mod.rs:289 storage::Ledger::open; src/engine/mod.rs:291 storage::ledger::normalize; src/engine/mod.rs:292 storage::ledger::normalize; src/engine/mod.rs:312 storage::ledger::normalize; src/engine/mod.rs:321 storage::EntryState::Deleted; src/engine/mod.rs:325 storage::Class::EngineCopy; src/engine/mod.rs:337 storage::Class::EngineCopy; src/engine/mod.rs:369 storage::retention::remove_entry</td><td>src/storage/retention.rs:231 engine::build_id</td></tr>
<tr><td>[proposed]</td><td>goal ↔ orch</td><td>4, 3</td><td>orch-&gt;goal</td><td>src/goal/mod.rs:110 orch::StoreLock; src/goal/mod.rs:113 orch::lock_store; src/goal/mod.rs:291 orch::store_for_goal; src/goal/mod.rs:292 orch::events::append_event; src/goal/mod.rs:533 orch::done_gate; src/goal/mod.rs:534 orch::store_for_goal; src/goal/mod.rs:542 orch::store_for_goal; src/goal/mod.rs:543 orch::pending_handoffs; src/goal/mod.rs:546 orch::stalled_out; src/goal/mod.rs:550 orch::handoff_blocker; src/goal/mod.rs:556 orch::handoff_path; src/goal/mod.rs:830 orch::store_for_goal [test]; src/goal/mod.rs:831 orch::events::read_events [test]; src/goal/mod.rs:838 orch::events::read_events [test]; src/goal/progress.rs:29 orch::store_for_goal</td><td>src/orch/evidence.rs:681 goal::load; src/orch/evidence.rs:719 goal::disk_pause; src/orch/lifecycle/scheduler.rs:3 goal; src/orch/lifecycle/scheduler.rs:75 goal::accept_hold; src/orch/store.rs:119 goal::Goal; src/orch/store.rs:137 goal::Goal</td></tr>
<tr><td>[proposed]</td><td>goal ↔ storage</td><td>4, 1</td><td>storage-&gt;goal</td><td>src/goal/mod.rs:225 storage::preflight::REASON; src/goal/mod.rs:236 storage::preflight::REASON; src/goal/mod.rs:259 storage::preflight::Probe; src/goal/mod.rs:261 storage::Policy; src/goal/mod.rs:261 storage::preflight; src/goal/mod.rs:267 storage::preflight::REASON; src/goal/mod.rs:275 storage::Policy::load; src/goal/mod.rs:276 storage::preflight::need; src/goal/mod.rs:278 storage::preflight::Kind::Wish; src/goal/mod.rs:283 storage::preflight::Kind::Wish; src/goal/mod.rs:283 storage::preflight::check; src/goal/mod.rs:285 storage::preflight::REASON; src/goal/mod.rs:287 storage::preflight::Kind::Wish; src/goal/mod.rs:287 storage::preflight::check; src/goal/mod.rs:289 storage::preflight::REASON; src/goal/mod.rs:294 storage::preflight::EVENT_DISK_RESUMED; src/goal/mod.rs:664 storage::preflight::REASON; src/goal/mod.rs:666 storage::preflight::REASON; src/goal/mod.rs:692 storage::preflight [test]; src/goal/mod.rs:692 storage::preflight::Probe [test]; src/goal/mod.rs:833 storage::preflight::EVENT_DISK_RESUMED [test]</td><td>src/storage/worktree.rs:8 goal::Goal</td></tr>
<tr><td>[proposed]</td><td>graph ↔ memory</td><td>5, 4</td><td>memory-&gt;graph</td><td>src/graph/dream/mod.rs:5 memory::lint; src/graph/dream/mod.rs:443 memory::lint::normalize; src/graph/dream/mod.rs:444 memory::lint::normalize; src/graph/dream/mod.rs:445 memory::lint::normalize; src/graph/dream/mod.rs:510 memory::lint::check_quotes; src/graph/lint.rs:7 memory::lint::Problem; src/graph/measure.rs:10 memory::Memory; src/graph/measure.rs:10 memory::Record; src/graph/measure.rs:146 memory::Memory::open; src/graph/store.rs:144 memory::Memory::open</td><td>src/memory/mod.rs:127 graph::store::migrate; src/memory/mod.rs:139 graph::TypedWrite; src/memory/mod.rs:142 graph::TypedWrite; src/memory/mod.rs:250 graph::store::apply_typed; src/memory/mod.rs:270 graph::store::apply_typed; src/memory/mod.rs:528 graph::lint::check; src/memory/mod.rs:529 graph::GraphStore::open_existing</td></tr>
<tr><td>[proposed]</td><td>graph ↔ orch</td><td>5, 3</td><td>orch-&gt;graph</td><td>src/graph/conflicts.rs:4 orch; src/graph/conflicts.rs:170 orch::Module; src/graph/conflicts.rs:266 orch::Module; src/graph/conflicts.rs:277 orch::Module; src/graph/conflicts.rs:278 orch::Module; src/graph/conflicts.rs:287 orch::Module; src/graph/conflicts.rs:288 orch::Module; src/graph/conflicts.rs:297 orch::Module; src/graph/conflicts.rs:298 orch::Module; src/graph/conflicts.rs:434 orch::is_wish_id; src/graph/conflicts.rs:464 orch::Module; src/graph/conflicts.rs:465 orch::Module; src/graph/feedback.rs:8 orch; src/graph/feedback.rs:108 orch::events::read_events; src/graph/feedback.rs:191 orch::wish_store; src/graph/feedback.rs:244 orch::wish_stores; src/graph/feedback.rs:245 orch::wish_of_store; src/graph/feedback.rs:249 orch::read_units; src/graph/feedback.rs:250 orch::evidence; src/graph/feedback.rs:251 orch::findings::waivers; src/graph/feedback.rs:255 orch::findings::read_verdict; src/graph/ingest/orch.rs:3 orch; src/graph/ingest/orch.rs:123 orch::read_units; src/graph/ingest/orch.rs:124 orch::read_claims; src/graph/ingest/orch.rs:134 orch::parse_map; src/graph/ingest/orch.rs:180 orch::covers; src/graph/ingest/orch.rs:236 orch::evidence; src/graph/ingest/orch.rs:237 orch::waivers; src/graph/ingest/orch.rs:350 orch::read_verdict; src/graph/ingest/orch.rs:422 orch::read_handoff; src/graph/ingest/orch.rs:423 orch::handoff_path; src/graph/ingest/orch.rs:435 orch::read_handoff; src/graph/launch.rs:187 orch::store_for_goal; src/graph/measure.rs:11 orch; src/graph/measure.rs:117 orch::wish_store; src/graph/measure.rs:119 orch::wish_store; src/graph/measure.rs:202 orch::wish_store</td><td>src/orch/lifecycle/scheduler.rs:4 graph::conflicts; src/orch/lifecycle/scheduler.rs:178 graph::conflicts::blocking; src/orch/lifecycle/scheduler.rs:238 graph::conflicts::blocking; src/orch/lifecycle/scheduler.rs:344 graph::conflicts::blocking</td></tr>
<tr><td>[proposed]</td><td>hook ↔ usage</td><td>5, 1</td><td>usage-&gt;hook</td><td>src/hook/context.rs:105 usage::call_usage</td><td>src/usage/scan.rs:323 hook::MAX_READ_LINES</td></tr>
<tr><td>[proposed]</td><td>laya ↔ orch</td><td>5, 3</td><td>orch-&gt;laya</td><td>src/laya/curate/mod.rs:40 orch::store::lock_store; src/laya/router/observer.rs:214 orch::Verdict; src/laya/router/observer.rs:227 orch::Severity::Blocker; src/laya/router/observer.rs:228 orch::Severity::Major; src/laya/router/observer.rs:229 orch::Severity::Minor; src/laya/router/observer.rs:232 orch::Needs::Smoke; src/laya/router/observer.rs:233 orch::Needs::Manual; src/laya/router/record.rs:128 orch::store::lock_store; src/laya/shadow/mod.rs:301 orch::store::lock_store; src/laya/shadow/mod.rs:331 orch::store::lock_store</td><td>src/orch/commands.rs:427 laya::router::observe_verdict</td></tr>
<tr><td>[proposed]</td><td>laya ↔ usage</td><td>5, 1</td><td>usage-&gt;laya</td><td>src/laya/pipeline.rs:137 usage::laya::record; src/laya/pipeline.rs:309 usage::laya::cli_text; src/laya/router/observer.rs:97 usage::laya::UsageEvent; src/laya/router/observer.rs:107 usage::laya::record; src/laya/train/mod.rs:4 usage::laya::UsageEvent</td><td>src/usage/laya.rs:45 laya::laya_dir; src/usage/laya.rs:59 laya::laya_dir</td></tr>
<tr><td>[proposed]</td><td>orch ↔ research_program</td><td>3, 6</td><td>orch-&gt;research_program</td><td>src/orch/evidence.rs:1086 research_program::gate</td><td>src/research_program/runner.rs:14 orch; src/research_program/runner.rs:393 orch::record_stage</td></tr>
<tr><td>[proposed]</td><td>orch ↔ setup</td><td>3, 4</td><td>orch-&gt;setup</td><td>src/orch/commands.rs:179 setup::start; src/orch/commands.rs:180 setup::status; src/orch/commands.rs:181 setup::keep; src/orch/commands.rs:182 setup::cancel</td><td>src/setup/mod.rs:2 orch::scratch_dir; src/setup/mod.rs:261 orch::store::storage_context; src/setup/mod.rs:517 orch::store::storage_context</td></tr>
<tr><td>[proposed]</td><td>orch ↔ storage</td><td>3, 1</td><td>storage-&gt;orch</td><td>src/orch/evidence.rs:172 storage::archive::read_to_string; src/orch/evidence.rs:217 storage::archive::restore; src/orch/evidence.rs:244 storage::ensure_dir; src/orch/evidence.rs:247 storage::Class::Evidence; src/orch/evidence.rs:266 storage::ensure_dir; src/orch/evidence.rs:269 storage::Class::Evidence; src/orch/evidence.rs:549 storage::lane::Lane; src/orch/evidence.rs:551 storage::lane::acquire; src/orch/evidence.rs:564 storage::lane::Lane; src/orch/evidence.rs:585 storage::Class::Scratch; src/orch/evidence.rs:585 storage::ensure_dir; src/orch/evidence.rs:586 storage::Ledger::open; src/orch/evidence.rs:591 storage::worktree::worker_env; src/orch/evidence.rs:604 storage::retention::remove_scratch; src/orch/evidence.rs:632 storage::ensure_dir; src/orch/evidence.rs:635 storage::Class::Evidence; src/orch/evidence.rs:655 storage::Policy; src/orch/evidence.rs:655 storage::preflight; src/orch/evidence.rs:686 storage::preflight::REASON; src/orch/evidence.rs:699 storage::Policy::load; src/orch/evidence.rs:700 storage::preflight::need; src/orch/evidence.rs:702 storage::preflight::Kind::Wish; src/orch/evidence.rs:709 storage::preflight::guard; src/orch/evidence.rs:711 storage::preflight::os_probe; src/orch/evidence.rs:714 storage::preflight::Kind::Wish; src/orch/evidence.rs:721 storage::preflight::notify_paused; src/orch/evidence.rs:723 storage::preflight::EVENT_DISK_PAUSE; src/orch/evidence.rs:727 storage::preflight::REASON; src/orch/evidence.rs:758 storage::ensure_dir; src/orch/evidence.rs:761 storage::Class::Evidence; src/orch/evidence.rs:870 storage::ensure_dir; src/orch/evidence.rs:873 storage::Class::Evidence; src/orch/lifecycle.rs:1122 storage::Owner; src/orch/lifecycle.rs:1125 storage::retention::remove_scratch; src/orch/lifecycle.rs:1139 storage::ensure_dir; src/orch/lifecycle.rs:1142 storage::Class::Scratch; src/orch/lifecycle.rs:1164 storage::Class::Evidence; src/orch/lifecycle.rs:1164 storage::ensure_dir; src/orch/lifecycle.rs:1262 storage::ensure_dir; src/orch/lifecycle.rs:1265 storage::Class::Scratch; src/orch/lifecycle.rs:1269 storage::Ledger::open; src/orch/lifecycle.rs:1387 storage::Class::Scratch; src/orch/lifecycle.rs:1387 storage::ensure_dir; src/orch/lifecycle.rs:1391 storage::Ledger::open; src/orch/lifecycle.rs:1395 storage::retention::remove_scratch; src/orch/lifecycle.rs:1398 storage::Class::Evidence; src/orch/lifecycle.rs:1398 storage::ensure_dir; src/orch/receipts.rs:39 storage::archive::read; src/orch/receipts.rs:55 storage::archive::restore; src/orch/report.rs:22 storage::archive::read_to_string; src/orch/report.rs:387 storage::archive::read_to_string; src/orch/report.rs:436 storage::archive::read_to_string; src/orch/store.rs:144 storage::Owner; src/orch/store.rs:167 storage::Owner; src/orch/store.rs:1688 storage::Class::UnitStore; src/orch/store.rs:1688 storage::ensure_dir; src/orch/store.rs:1690 storage::ensure_dir; src/orch/store.rs:1693 storage::Class::Evidence</td><td>src/storage/preflight.rs:4 orch::events; src/storage/preflight.rs:580 orch::events::append_event; src/storage/worktree.rs:9 orch::events; src/storage/worktree.rs:9 orch::store; src/storage/worktree.rs:463 orch::store::wish_store; src/storage/worktree.rs:465 orch::events::append_event</td></tr>
</tbody>
</table>

## SCCs

<table>
<thead><tr><th>Provenance [proposed]</th><th>Graph</th><th>Components</th></tr></thead>
<tbody>
<tr><td>[tested]</td><td>All edges [tested]</td><td>bridge, codex, council, engine, evolve, goal, graph, hook, laya, memory, modes, orch, paper, provenance, research_program, review, session, setup, storage, usage; cli, desktop</td></tr>
<tr><td>[tested]</td><td>Non-test edges [tested]</td><td>cli, desktop; codex, council, engine, evolve, goal, graph, hook, laya, memory, modes, orch, paper, provenance, research_program, review, session, setup, storage, usage</td></tr>
<tr><td>[proposed]</td><td>Same-layer edges</td><td>—</td></tr>
</tbody>
</table>

## Upward edges

<table>
<thead><tr><th>Provenance [proposed]</th><th>Edge</th><th>Layers</th><th>Test only [tested]</th><th>Locations [tested]</th><th>Symbols [tested]</th><th>Break side</th><th>Method</th><th>Owner</th><th>Sink</th><th>Rationale</th></tr></thead>
<tbody>
<tr><td>[proposed]</td><td>storage → engine</td><td>1 → 4</td><td>false</td><td>src/storage/retention.rs:231</td><td>engine::build_id</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>storage → goal</td><td>1 → 4</td><td>false</td><td>src/storage/worktree.rs:8</td><td>goal::Goal</td><td>to</td><td>move down</td><td>arch-layers</td><td>base</td><td>All-type-or-constant rule: move target items below the source into base; the shared-symbol rule also proposes a shared-types scaffold.</td></tr>
<tr><td>[proposed]</td><td>storage → orch</td><td>1 → 3</td><td>false</td><td>src/storage/preflight.rs:4; src/storage/preflight.rs:580; src/storage/worktree.rs:463; src/storage/worktree.rs:465; src/storage/worktree.rs:9</td><td>orch::events; orch::events::append_event; orch::store; orch::store::wish_store</td><td>from</td><td>seam trait</td><td>arch-layers</td><td>seams</td><td>Module-alone-or-three-functions rule: introduce a from-side seam trait.</td></tr>
<tr><td>[proposed]</td><td>usage → hook</td><td>1 → 5</td><td>false</td><td>src/usage/scan.rs:323</td><td>hook::MAX_READ_LINES</td><td>to</td><td>move down</td><td>arch-layers</td><td>base</td><td>All-type-or-constant rule: move target items below the source into base.</td></tr>
<tr><td>[proposed]</td><td>usage → laya</td><td>1 → 5</td><td>false</td><td>src/usage/laya.rs:45; src/usage/laya.rs:59</td><td>laya::laya_dir</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>usage → orch</td><td>1 → 3</td><td>false</td><td>src/usage/laya.rs:47; src/usage/review_stats.rs:120; src/usage/review_stats.rs:139; src/usage/review_stats.rs:158; src/usage/review_stats.rs:159; src/usage/review_stats.rs:2; src/usage/review_stats.rs:267; src/usage/review_stats.rs:332; src/usage/review_stats.rs:333; src/usage/review_stats.rs:336; src/usage/review_stats.rs:342; src/usage/review_stats.rs:343; src/usage/review_stats.rs:418; src/usage/review_stats.rs:422; src/usage/review_stats.rs:436; src/usage/review_stats.rs:484; src/usage/review_stats.rs:74; src/usage/review_stats.rs:76</td><td>orch; orch::FIXES_KIND; orch::events::Event; orch::events::UNIT_STATE; orch::events::read_events; orch::evidence; orch::is_wish_id; orch::parse_brief; orch::read_units; orch::receipts::parse_timestamp; orch::receipts::read_routing; orch::store::lock_store; orch::wish_store; orch::wish_stores</td><td>from</td><td>seam trait</td><td>arch-layers</td><td>seams</td><td>Module-alone-or-three-functions rule: introduce a from-side seam trait.</td></tr>
<tr><td>[proposed]</td><td>usage → session</td><td>1 → 7</td><td>false</td><td>src/usage/report.rs:2</td><td>session::render::comma</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>codex → council</td><td>2 → 5</td><td>false</td><td>src/codex/slots.rs:4; src/codex/slots.rs:66</td><td>council::budgets::BudgetError; council::budgets::env_value</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>codex → engine</td><td>2 → 4</td><td>false</td><td>src/codex/routing.rs:150</td><td>engine::policy::effective_models</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>codex → orch</td><td>2 → 3</td><td>false</td><td>src/codex/routing.rs:11; src/codex/routing.rs:25; src/codex/routing.rs:29; src/codex/routing.rs:382</td><td>orch::parse::Brief; orch::parse::parse_map; orch::store::read_units</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>orch → bridge</td><td>3 → 8</td><td>true</td><td>src/orch/summary.rs:273</td><td>bridge::call_body</td><td>from</td><td>move test</td><td>arch-layers</td><td>—</td><td>Every-use-test rule: move tests to the higher module or tests/.</td></tr>
<tr><td>[proposed]</td><td>orch → council</td><td>3 → 5</td><td>false</td><td>src/orch/report.rs:713</td><td>council::stage_note_at</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>orch → engine</td><td>3 → 4</td><td>false</td><td>src/orch/commands.rs:83; src/orch/commands.rs:84; src/orch/evidence.rs:1036; src/orch/evidence.rs:769; src/orch/evidence.rs:771; src/orch/evidence.rs:773; src/orch/evidence.rs:774; src/orch/evidence.rs:777; src/orch/lifecycle/scheduler.rs:54; src/orch/restore.rs:9</td><td>engine::FILES; engine::interjections::paused; engine::kinds::REVIEW_RECORDED; engine::policy::ReviewerMode; engine::policy::ReviewerMode::AstraMax; engine::policy::ReviewerMode::Both; engine::policy::ReviewerMode::Claude; engine::policy::load; engine::policy::set</td><td>from</td><td>seam trait</td><td>arch-layers</td><td>seams</td><td>Module-alone-or-three-functions rule: introduce a from-side seam trait.</td></tr>
<tr><td>[proposed]</td><td>orch → goal</td><td>3 → 4</td><td>false</td><td>src/orch/evidence.rs:681; src/orch/evidence.rs:719; src/orch/lifecycle/scheduler.rs:3; src/orch/lifecycle/scheduler.rs:75; src/orch/store.rs:119; src/orch/store.rs:137</td><td>goal; goal::Goal; goal::accept_hold; goal::disk_pause; goal::load</td><td>from</td><td>seam trait</td><td>arch-layers</td><td>base</td><td>Module-alone-or-three-functions rule: introduce a from-side seam trait; the shared-symbol rule also proposes a shared-types scaffold.</td></tr>
<tr><td>[proposed]</td><td>orch → graph</td><td>3 → 5</td><td>false</td><td>src/orch/lifecycle/scheduler.rs:178; src/orch/lifecycle/scheduler.rs:238; src/orch/lifecycle/scheduler.rs:344; src/orch/lifecycle/scheduler.rs:4</td><td>graph::conflicts; graph::conflicts::blocking</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>orch → laya</td><td>3 → 5</td><td>false</td><td>src/orch/commands.rs:427</td><td>laya::router::observe_verdict</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>orch → research_program</td><td>3 → 6</td><td>false</td><td>src/orch/evidence.rs:1086</td><td>research_program::gate</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>orch → setup</td><td>3 → 4</td><td>false</td><td>src/orch/commands.rs:179; src/orch/commands.rs:180; src/orch/commands.rs:181; src/orch/commands.rs:182</td><td>setup::cancel; setup::keep; setup::start; setup::status</td><td>from</td><td>seam trait</td><td>arch-layers</td><td>seams</td><td>Module-alone-or-three-functions rule: introduce a from-side seam trait.</td></tr>
<tr><td>[proposed]</td><td>engine → council</td><td>4 → 5</td><td>false</td><td>src/engine/calls.rs:8; src/engine/calls.rs:87; src/engine/dual_core.rs:127; src/engine/dual_core.rs:9</td><td>council; council::FABLE_MODEL; council::claude_call</td><td>from</td><td>seam trait</td><td>arch-layers</td><td>seams</td><td>Module-alone-or-three-functions rule: introduce a from-side seam trait.</td></tr>
<tr><td>[proposed]</td><td>memory → graph</td><td>4 → 5</td><td>false</td><td>src/memory/mod.rs:127; src/memory/mod.rs:139; src/memory/mod.rs:142; src/memory/mod.rs:250; src/memory/mod.rs:270; src/memory/mod.rs:528; src/memory/mod.rs:529</td><td>graph::GraphStore::open_existing; graph::TypedWrite; graph::lint::check; graph::store::apply_typed; graph::store::migrate</td><td>from</td><td>seam trait</td><td>arch-layers</td><td>seams</td><td>Module-alone-or-three-functions rule: introduce a from-side seam trait.</td></tr>
<tr><td>[proposed]</td><td>council → paper</td><td>5 → 6</td><td>false</td><td>src/council/paper_member.rs:8</td><td>paper::members::PaperMember</td><td>to</td><td>move down</td><td>arch-layers</td><td>base</td><td>All-type-or-constant rule: move target items below the source into base.</td></tr>
<tr><td>[proposed]</td><td>council → research_program</td><td>5 → 6</td><td>false</td><td>src/council/paper_member.rs:9</td><td>research_program::investigation::MemberCall; research_program::investigation::MemberReply; research_program::investigation::ResearchMember</td><td>to</td><td>move down</td><td>arch-layers</td><td>base</td><td>All-type-or-constant rule: move target items below the source into base.</td></tr>
<tr><td>[proposed]</td><td>laya → evolve</td><td>5 → 7</td><td>false</td><td>src/laya/shadow/mod.rs:298; src/laya/shadow/mod.rs:304</td><td>evolve::repo::check; evolve::repo::create_branch</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
<tr><td>[proposed]</td><td>desktop → cli</td><td>9 → 10</td><td>false</td><td>src/desktop/live.rs:1699; src/desktop/live.rs:2524; src/desktop/live.rs:7</td><td>cli::doctor; cli::doctor::Check; cli::doctor::checks</td><td>from</td><td>pass as data</td><td>arch-layers</td><td>—</td><td>Fallback rule: pass data across the from-side boundary.</td></tr>
</tbody>
</table>

## Same-layer edges

<table>
<thead><tr><th>Provenance [proposed]</th><th>Edge</th><th>Layer</th><th>Test only [tested]</th><th>Files [tested]</th><th>Uses [tested]</th></tr></thead>
<tbody>
<tr><td>[proposed]</td><td>engine → goal</td><td>4</td><td>false</td><td>src/engine/interjections.rs</td><td>7</td></tr>
<tr><td>[proposed]</td><td>engine → memory</td><td>4</td><td>false</td><td>src/engine/approvals.rs</td><td>3</td></tr>
<tr><td>[proposed]</td><td>evolve → session</td><td>7</td><td>false</td><td>src/evolve/mod.rs</td><td>4</td></tr>
<tr><td>[proposed]</td><td>graph → council</td><td>5</td><td>false</td><td>src/graph/feedback.rs</td><td>1</td></tr>
<tr><td>[proposed]</td><td>hook → graph</td><td>5</td><td>false</td><td>src/hook/mod.rs</td><td>1</td></tr>
<tr><td>[proposed]</td><td>paper → research_program</td><td>6</td><td>false</td><td>src/paper/budget.rs; src/paper/evidence.rs; src/paper/members.rs; src/paper/model.rs; src/paper/review.rs; src/paper/runner.rs</td><td>17</td></tr>
<tr><td>[proposed]</td><td>research_workspace → paper</td><td>6</td><td>false</td><td>src/research_workspace/paper_handoff.rs</td><td>6</td></tr>
<tr><td>[proposed]</td><td>research_workspace → research_program</td><td>6</td><td>false</td><td>src/research_workspace/paper_handoff.rs</td><td>11</td></tr>
<tr><td>[proposed]</td><td>review → council</td><td>5</td><td>false</td><td>src/review/mod.rs</td><td>5</td></tr>
<tr><td>[proposed]</td><td>service → host</td><td>8</td><td>false</td><td>src/service/server.rs</td><td>18</td></tr>
<tr><td>[proposed]</td><td>session → modes</td><td>7</td><td>false</td><td>src/session/wait.rs</td><td>1</td></tr>
<tr><td>[proposed]</td><td>usage → storage</td><td>1</td><td>false</td><td>src/usage/mod.rs; src/usage/scan.rs</td><td>9</td></tr>
</tbody>
</table>

## Scaffold sink candidates

<table>
<thead><tr><th>Provenance [proposed]</th><th>Symbol [tested]</th><th>Target file [tested]</th><th>Named by modules [tested]</th><th>Named by files [tested]</th><th>Destination</th><th>Landed by</th></tr></thead>
<tbody>
<tr><td>[proposed]</td><td>goal::Goal</td><td>src/goal/mod.rs</td><td>orch; storage</td><td>src/orch/store.rs; src/storage/worktree.rs</td><td>base</td><td>shared-types</td></tr>
</tbody>
</table>

## Fan-out

<table>
<thead><tr><th>Provenance [proposed]</th><th>Module</th><th>Current [tested]</th><th>After breaks</th></tr></thead>
<tbody>
<tr><td>[proposed]</td><td>app</td><td>6</td><td>6</td></tr>
<tr><td>[proposed]</td><td>board</td><td>2</td><td>2</td></tr>
<tr><td>[proposed]</td><td>bridge</td><td>16</td><td>16</td></tr>
<tr><td>[proposed]</td><td>cli</td><td>23</td><td>24</td></tr>
<tr><td>[proposed]</td><td>codegraph</td><td>1</td><td>1</td></tr>
<tr><td>[proposed]</td><td>codex</td><td>6</td><td>3</td></tr>
<tr><td>[proposed]</td><td>compute</td><td>3</td><td>3</td></tr>
<tr><td>[proposed]</td><td>council</td><td>8</td><td>7</td></tr>
<tr><td>[proposed]</td><td>desktop</td><td>22</td><td>21</td></tr>
<tr><td>[proposed]</td><td>engine</td><td>8</td><td>8</td></tr>
<tr><td>[proposed]</td><td>evolve</td><td>8</td><td>9</td></tr>
<tr><td>[proposed]</td><td>goal</td><td>3</td><td>3</td></tr>
<tr><td>[proposed]</td><td>graph</td><td>8</td><td>9</td></tr>
<tr><td>[proposed]</td><td>hook</td><td>6</td><td>6</td></tr>
<tr><td>[proposed]</td><td>host</td><td>5</td><td>5</td></tr>
<tr><td>[proposed]</td><td>laya</td><td>6</td><td>6</td></tr>
<tr><td>[proposed]</td><td>linux</td><td>1</td><td>1</td></tr>
<tr><td>[proposed]</td><td>memory</td><td>3</td><td>3</td></tr>
<tr><td>[proposed]</td><td>modes</td><td>9</td><td>9</td></tr>
<tr><td>[proposed]</td><td>orch</td><td>12</td><td>4</td></tr>
<tr><td>[proposed]</td><td>paper</td><td>6</td><td>6</td></tr>
<tr><td>[proposed]</td><td>provenance</td><td>2</td><td>2</td></tr>
<tr><td>[proposed]</td><td>research_program</td><td>4</td><td>4</td></tr>
<tr><td>[proposed]</td><td>research_workspace</td><td>4</td><td>4</td></tr>
<tr><td>[proposed]</td><td>review</td><td>6</td><td>6</td></tr>
<tr><td>[proposed]</td><td>routines</td><td>2</td><td>2</td></tr>
<tr><td>[proposed]</td><td>service</td><td>8</td><td>13</td></tr>
<tr><td>[proposed]</td><td>session</td><td>12</td><td>12</td></tr>
<tr><td>[proposed]</td><td>setup</td><td>3</td><td>3</td></tr>
<tr><td>[proposed]</td><td>storage</td><td>4</td><td>1</td></tr>
<tr><td>[proposed]</td><td>usage</td><td>6</td><td>2</td></tr>
<tr><td>[proposed]</td><td>workshop</td><td>5</td><td>5</td></tr>
<tr><td>[proposed]</td><td>base</td><td>0</td><td>0</td></tr>
<tr><td>[proposed]</td><td>seams</td><td>0</td><td>0</td></tr>
</tbody>
</table>

## Proposed order

<table>
<thead><tr><th>Provenance [proposed]</th><th>Step</th><th>Kind</th><th>Owner</th><th>Edges</th></tr></thead>
<tbody>
<tr><td>[proposed]</td><td>1</td><td>scaffold sinks</td><td>shared-types</td><td>orch-&gt;goal; storage-&gt;goal</td></tr>
<tr><td>[proposed]</td><td>2</td><td>edge breaks</td><td>arch-layers</td><td>codex-&gt;council; codex-&gt;engine; codex-&gt;orch; council-&gt;paper; council-&gt;research_program; desktop-&gt;cli; engine-&gt;council; laya-&gt;evolve; memory-&gt;graph; orch-&gt;bridge; orch-&gt;council; orch-&gt;engine; orch-&gt;goal; orch-&gt;graph; orch-&gt;laya; orch-&gt;research_program; orch-&gt;setup; storage-&gt;engine; storage-&gt;goal; storage-&gt;orch; usage-&gt;hook; usage-&gt;laya; usage-&gt;orch; usage-&gt;session</td></tr>
<tr><td>[proposed]</td><td>3</td><td>close</td><td>arch-close</td><td>—</td></tr>
</tbody>
</table>

## Alternatives

<table>
<thead><tr><th>Provenance [proposed]</th><th>Name</th><th>Upward edges</th><th>Upward uses</th><th>Order</th></tr></thead>
<tbody>
<tr><td>[proposed]</td><td>anchored</td><td>24</td><td>88</td><td>—</td></tr>
<tr><td>[proposed]</td><td>greedy feedback-arc-set</td><td>32</td><td>147</td><td>base; codegraph; linux; seams; routines; memory; storage; usage; laya; codex; council; goal; research_program; paper; evolve; setup; orch; graph; hook; engine; review; provenance; modes; session; workshop; host; service; research_workspace; bridge; cli; board; app; desktop; compute</td></tr>
</tbody>
</table>

[proposed] Anchored counts include test-only edges; the greedy comparison excludes test-only edges, uses full use counts as weights, and assigns each module position as its layer. Neither ordering is an optimality claim.

## Appendix: every cross-module edge

### [tested] app → base

- [tested] src/app/mod.rs:2 base
- [tested] src/app/mod.rs:193 base::now_iso
- [tested] src/app/store.rs:2 base
- [tested] src/app/store.rs:242 base::require_slug

### [tested] app → goal

- [tested] src/app/mod.rs:3 goal
- [tested] src/app/mod.rs:3 goal::Goal
- [tested] src/app/mod.rs:229 goal::load

### [tested] app → orch

- [tested] src/app/mod.rs:4 orch
- [tested] src/app/mod.rs:141 orch::store_for_goal
- [tested] src/app/store.rs:3 orch
- [tested] src/app/store.rs:3 orch::Evidence
- [tested] src/app/store.rs:3 orch::Map
- [tested] src/app/store.rs:126 orch::claims_columns
- [tested] src/app/store.rs:133 orch::parse_claim_row
- [tested] src/app/store.rs:221 orch::parse_map
- [tested] src/app/store.rs:258 orch::derive_state
- [tested] src/app/store.rs:357 orch::parse_plan

### [tested] app → session

- [tested] src/app/log.rs:14 session::BRIDGE
- [tested] src/app/log.rs:190 session::local_offset_secs

### [tested] app → storage

- [tested] src/app/log.rs:533 storage::archive::list
- [tested] src/app/log.rs:545 storage::archive::archived_path
- [tested] src/app/log.rs:548 storage::archive::read
- [tested] src/app/store.rs:83 storage::archive::read
- [tested] src/app/store.rs:256 storage::archive::exists

### [tested] app → usage

- [tested] src/app/log.rs:1 usage::quota
- [tested] src/app/log.rs:1 usage::quota::Provider
- [tested] src/app/log.rs:1 usage::quota::ProviderQuota
- [tested] src/app/log.rs:1 usage::quota::Quotas
- [tested] src/app/log.rs:315 usage::quota::claude_log_time
- [tested] src/app/log.rs:317 usage::quota::parse_claude_event
- [tested] src/app/log.rs:318 usage::quota::Provider::Claude

### [tested] board → base

- [tested] src/board/mod.rs:7 base::Failure
- [tested] src/board/mod.rs:7 base::Res
- [tested] src/board/mod.rs:131 base::Failure::new
- [tested] src/board/mod.rs:134 base::Failure::new
- [tested] src/board/mod.rs:147 base::Failure::new
- [tested] src/board/mod.rs:157 base::Failure::new
- [tested] src/board/real.rs:3 base::Failure
- [tested] src/board/real.rs:3 base::Res
- [tested] src/board/real.rs:3 base::proc
- [tested] src/board/real.rs:53 base::Failure::new
- [tested] src/board/real.rs:55 base::Failure::new
- [tested] src/board/real.rs:64 base::Failure::new
- [tested] src/board/real.rs:129 base::Failure::new
- [tested] src/board/real.rs:153 base::Failure::new
- [tested] src/board/real.rs:166 base::proc::command
- [tested] src/board/real.rs:172 base::Failure::new
- [tested] src/board/real.rs:194 base::proc::kill_tree
- [tested] src/board/real.rs:204 base::proc::kill_tree
- [tested] src/board/real.rs:205 base::Failure::new
- [tested] src/board/real.rs:217 base::Failure::new
- [tested] src/board/real.rs:219 base::Failure::new
- [tested] src/board/real.rs:226 base::Failure::new
- [tested] src/board/real.rs:232 base::Failure::new

### [tested] board → codex

- [tested] src/board/real.rs:4 codex::AppServer
- [tested] src/board/real.rs:4 codex::RunRequest

### [tested] bridge → base

- [tested] src/bridge/codex_tool.rs:4 base
- [tested] src/bridge/codex_tool.rs:4 base::Failure
- [tested] src/bridge/codex_tool.rs:4 base::Res
- [tested] src/bridge/codex_tool.rs:18 base::Failure::new
- [tested] src/bridge/codex_tool.rs:87 base::Failure::new
- [tested] src/bridge/codex_tool.rs:89 base::Failure::new
- [tested] src/bridge/codex_tool.rs:94 base::Failure::new
- [tested] src/bridge/codex_tool.rs:96 base::Failure::new
- [tested] src/bridge/codex_tool.rs:134 base::Failure::new
- [tested] src/bridge/codex_tool.rs:175 base::now_iso
- [tested] src/bridge/codex_tool.rs:220 base::Failure::new
- [tested] src/bridge/codex_tool.rs:547 base::Failure::new
- [tested] src/bridge/codex_tool.rs:564 base::require_directory
- [tested] src/bridge/codex_tool.rs:595 base::Failure::new
- [tested] src/bridge/codex_tool.rs:829 base::Failure::new
- [tested] src/bridge/codex_tool.rs:839 base::unique
- [tested] src/bridge/codex_tool.rs:851 base::proc::scratch_env
- [tested] src/bridge/codex_tool.rs:852 base::Failure::new
- [tested] src/bridge/codex_tool.rs:926 base::Failure::new
- [tested] src/bridge/codex_tool.rs:1057 base::Failure::new
- [tested] src/bridge/codex_tool.rs:1058 base::Failure::new
- [tested] src/bridge/codex_tool.rs:1058 base::atomic_write
- [tested] src/bridge/council_tool.rs:4 base
- [tested] src/bridge/council_tool.rs:4 base::Failure
- [tested] src/bridge/council_tool.rs:4 base::Res
- [tested] src/bridge/council_tool.rs:26 base::Failure::new
- [tested] src/bridge/council_tool.rs:249 base::require_directory
- [tested] src/bridge/council_tool.rs:277 base::Failure::new
- [tested] src/bridge/council_tool.rs:303 base::Failure::new
- [tested] src/bridge/council_tool.rs:307 base::progress::current
- [tested] src/bridge/council_tool.rs:331 base::Failure::new
- [tested] src/bridge/council_tool.rs:343 base::require_directory
- [tested] src/bridge/council_tool.rs:368 base::Failure::new
- [tested] src/bridge/council_tool.rs:373 base::progress::current
- [tested] src/bridge/council_tool.rs:411 base::Failure::new
- [tested] src/bridge/council_tool.rs:444 base::Failure::new
- [tested] src/bridge/council_tool.rs:446 base::Failure::new
- [tested] src/bridge/council_tool.rs:456 base::Failure::new
- [tested] src/bridge/council_tool.rs:483 base::Failure::new
- [tested] src/bridge/paper_tool.rs:157 base::Failure [test]
- [tested] src/bridge/paper_tool.rs:178 base::Failure::new [test]
- [tested] src/bridge/paper_tool.rs:211 base::Failure::new [test]
- [tested] src/bridge/server.rs:1 base
- [tested] src/bridge/server.rs:1 base::Failure
- [tested] src/bridge/server.rs:1 base::Res
- [tested] src/bridge/server.rs:24 base::data_home
- [tested] src/bridge/server.rs:28 base::resolve_command
- [tested] src/bridge/server.rs:34 base::resolve_command
- [tested] src/bridge/server.rs:40 base::resolve_command
- [tested] src/bridge/server.rs:107 base::Failure::new
- [tested] src/bridge/server.rs:314 base::progress::Progress::new
- [tested] src/bridge/server.rs:316 base::progress::scope
- [tested] src/bridge/tools.rs:3 base::Failure
- [tested] src/bridge/tools.rs:3 base::Res
- [tested] src/bridge/tools.rs:28 base::now_iso
- [tested] src/bridge/tools.rs:71 base::Failure::new
- [tested] src/bridge/tools.rs:75 base::Failure::new
- [tested] src/bridge/tools.rs:108 base::Failure::new
- [tested] src/bridge/tools.rs:260 base::Failure::new
- [tested] src/bridge/tools.rs:270 base::require_directory
- [tested] src/bridge/tools.rs:348 base::Failure::new
- [tested] src/bridge/tools.rs:359 base::Failure::new
- [tested] src/bridge/tools.rs:364 base::Failure::new
- [tested] src/bridge/tools.rs:385 base::Failure::new
- [tested] src/bridge/tools.rs:394 base::Failure::new
- [tested] src/bridge/tools.rs:466 base::Failure::new
- [tested] src/bridge/tools.rs:566 base::Failure::new
- [tested] src/bridge/tools.rs:567 base::Failure::new
- [tested] src/bridge/tools.rs:569 base::Failure::new
- [tested] src/bridge/tools.rs:574 base::Failure::new
- [tested] src/bridge/tools.rs:590 base::Failure::new
- [tested] src/bridge/tools.rs:604 base::Failure::new
- [tested] src/bridge/tools.rs:609 base::Failure::new
- [tested] src/bridge/tools.rs:620 base::Failure::new
- [tested] src/bridge/tools.rs:633 base::Failure::new
- [tested] src/bridge/tools.rs:762 base::Failure::new
- [tested] src/bridge/tools.rs:769 base::Failure::new
- [tested] src/bridge/tools.rs:786 base::Failure::new
- [tested] src/bridge/tools.rs:791 base::Failure::new
- [tested] src/bridge/tools.rs:793 base::Failure::new
- [tested] src/bridge/tools.rs:832 base::Failure::new

### [tested] bridge → codex

- [tested] src/bridge/codex_tool.rs:5 codex
- [tested] src/bridge/codex_tool.rs:5 codex::RunRequest
- [tested] src/bridge/codex_tool.rs:127 codex::routing::Tier::Luna
- [tested] src/bridge/codex_tool.rs:127 codex::routing::check_floor
- [tested] src/bridge/codex_tool.rs:505 codex::routing::check_floor
- [tested] src/bridge/codex_tool.rs:508 codex::role_matches
- [tested] src/bridge/codex_tool.rs:626 codex::routing::Tier::Luna
- [tested] src/bridge/codex_tool.rs:626 codex::routing::check_floor
- [tested] src/bridge/codex_tool.rs:730 codex::routing::for_attempt
- [tested] src/bridge/codex_tool.rs:782 codex::routing::check_floor
- [tested] src/bridge/council_tool.rs:5 codex::RunRequest
- [tested] src/bridge/server.rs:2 codex::AppServer
- [tested] src/bridge/server.rs:30 codex::slots::load_runtime
- [tested] src/bridge/server.rs:93 codex::AppServer::new
- [tested] src/bridge/server.rs:97 codex::slots::home
- [tested] src/bridge/tools.rs:822 codex::probe_version

### [tested] bridge → council

- [tested] src/bridge/council_tool.rs:6 council
- [tested] src/bridge/council_tool.rs:6 council::CrossReply
- [tested] src/bridge/council_tool.rs:6 council::CrossRequest
- [tested] src/bridge/council_tool.rs:6 council::Status
- [tested] src/bridge/council_tool.rs:45 council::Status::Failed
- [tested] src/bridge/council_tool.rs:85 council::Status::Ok
- [tested] src/bridge/council_tool.rs:86 council::Status::Malformed
- [tested] src/bridge/council_tool.rs:87 council::Status::BudgetCut
- [tested] src/bridge/council_tool.rs:88 council::Status::Timeout
- [tested] src/bridge/council_tool.rs:89 council::Status::Quota
- [tested] src/bridge/council_tool.rs:90 council::Status::Malformed
- [tested] src/bridge/council_tool.rs:91 council::Status::Failed
- [tested] src/bridge/council_tool.rs:99 council::Status::Ok
- [tested] src/bridge/council_tool.rs:118 council::Setup
- [tested] src/bridge/council_tool.rs:150 council::Status::Failed
- [tested] src/bridge/council_tool.rs:163 council::Status::Failed
- [tested] src/bridge/council_tool.rs:185 council::ask_fable_once
- [tested] src/bridge/council_tool.rs:194 council::ask_agy_reading
- [tested] src/bridge/council_tool.rs:216 council::Status::Ok
- [tested] src/bridge/council_tool.rs:220 council::Status::Malformed
- [tested] src/bridge/council_tool.rs:224 council::Status::Malformed
- [tested] src/bridge/council_tool.rs:242 council::Setup
- [tested] src/bridge/council_tool.rs:278 council::evidence_dirs
- [tested] src/bridge/council_tool.rs:344 council::Request
- [tested] src/bridge/council_tool.rs:356 council::ARGON_MODEL
- [tested] src/bridge/council_tool.rs:409 council::run_with_events
- [tested] src/bridge/council_tool.rs:431 council::rule
- [tested] src/bridge/council_tool.rs:443 council::Council
- [tested] src/bridge/council_tool.rs:480 council::ClaimStatus::Consensus
- [tested] src/bridge/paper_tool.rs:4 council
- [tested] src/bridge/paper_tool.rs:5 council::paper_member::PaperFable
- [tested] src/bridge/paper_tool.rs:5 council::paper_member::PaperGemini
- [tested] src/bridge/paper_tool.rs:6 council::CrossRequest
- [tested] src/bridge/paper_tool.rs:6 council::Status
- [tested] src/bridge/paper_tool.rs:26 council::Setup
- [tested] src/bridge/paper_tool.rs:46 council::Status::Failed
- [tested] src/bridge/paper_tool.rs:93 council::CrossReply
- [tested] src/bridge/paper_tool.rs:94 council::Status::Ok
- [tested] src/bridge/paper_tool.rs:98 council::Status::Malformed
- [tested] src/bridge/paper_tool.rs:102 council::Status::Malformed
- [tested] src/bridge/paper_tool.rs:118 council::Setup
- [tested] src/bridge/paper_tool.rs:134 council::paper_member::PaperFable::new
- [tested] src/bridge/paper_tool.rs:139 council::paper_member::PaperGemini::new
- [tested] src/bridge/server.rs:3 council
- [tested] src/bridge/server.rs:51 council::Setup
- [tested] src/bridge/server.rs:69 council::Setup
- [tested] src/bridge/server.rs:73 council::Setup
- [tested] src/bridge/server.rs:273 council::Setup::from_env

### [tested] bridge → engine

- [tested] src/bridge/codex_tool.rs:7 engine::budgets
- [tested] src/bridge/codex_tool.rs:8 engine::policy
- [tested] src/bridge/codex_tool.rs:8 engine::policy::ReviewerMode
- [tested] src/bridge/codex_tool.rs:140 engine::policy::load
- [tested] src/bridge/codex_tool.rs:141 engine::policy::ReviewerMode::Claude
- [tested] src/bridge/codex_tool.rs:153 engine::policy::ReviewerMode::Both
- [tested] src/bridge/codex_tool.rs:153 engine::policy::ReviewerMode::Claude
- [tested] src/bridge/codex_tool.rs:156 engine::policy::ReviewerMode::AstraMax
- [tested] src/bridge/codex_tool.rs:156 engine::policy::ReviewerMode::Both
- [tested] src/bridge/codex_tool.rs:236 engine::self_check::run_settled
- [tested] src/bridge/codex_tool.rs:245 engine::self_check::block
- [tested] src/bridge/codex_tool.rs:387 engine::policy::load
- [tested] src/bridge/codex_tool.rs:388 engine::policy::ReviewerMode::AstraMax
- [tested] src/bridge/codex_tool.rs:388 engine::policy::ReviewerMode::Both
- [tested] src/bridge/codex_tool.rs:550 engine::budgets::role_for_codex
- [tested] src/bridge/codex_tool.rs:552 engine::budgets::check
- [tested] src/bridge/codex_tool.rs:976 engine::kinds::ROLE_SPEND
- [tested] src/bridge/codex_tool.rs:979 engine::kinds::ROLE_SPEND
- [tested] src/bridge/council_tool.rs:8 engine::adjudicator
- [tested] src/bridge/council_tool.rs:8 engine::adjudicator::Case
- [tested] src/bridge/council_tool.rs:8 engine::adjudicator::Evidence
- [tested] src/bridge/council_tool.rs:8 engine::adjudicator::Outcome
- [tested] src/bridge/council_tool.rs:9 engine::budgets
- [tested] src/bridge/council_tool.rs:9 engine::budgets::Role
- [tested] src/bridge/council_tool.rs:10 engine::dual_core
- [tested] src/bridge/council_tool.rs:10 engine::dual_core::Decision
- [tested] src/bridge/council_tool.rs:10 engine::dual_core::Kind
- [tested] src/bridge/council_tool.rs:11 engine::policy
- [tested] src/bridge/council_tool.rs:148 engine::budgets::Role::CouncilMember
- [tested] src/bridge/council_tool.rs:148 engine::budgets::check
- [tested] src/bridge/council_tool.rs:205 engine::budgets::record
- [tested] src/bridge/council_tool.rs:207 engine::budgets::Role::CouncilMember
- [tested] src/bridge/council_tool.rs:262 engine::budgets::Role::CouncilMember
- [tested] src/bridge/council_tool.rs:262 engine::budgets::check
- [tested] src/bridge/council_tool.rs:351 engine::budgets::check_model
- [tested] src/bridge/council_tool.rs:354 engine::budgets::Role::CouncilMember
- [tested] src/bridge/council_tool.rs:359 engine::budgets::Role::CouncilMember
- [tested] src/bridge/council_tool.rs:359 engine::budgets::check
- [tested] src/bridge/council_tool.rs:432 engine::policy::load
- [tested] src/bridge/council_tool.rs:458 engine::dual_core::Kind::CouncilRuling
- [tested] src/bridge/council_tool.rs:467 engine::adjudicator::is_reserved
- [tested] src/bridge/council_tool.rs:468 engine::adjudicator::is_reserved
- [tested] src/bridge/council_tool.rs:470 engine::dual_core::judge
- [tested] src/bridge/council_tool.rs:484 engine::adjudicator::Case::CouncilDispute
- [tested] src/bridge/council_tool.rs:493 engine::adjudicator::adjudicate
- [tested] src/bridge/council_tool.rs:502 engine::adjudicator::Outcome::Ruled
- [tested] src/bridge/council_tool.rs:503 engine::adjudicator::apply
- [tested] src/bridge/council_tool.rs:506 engine::adjudicator::Outcome::Person
- [tested] src/bridge/paper_tool.rs:8 engine::budgets
- [tested] src/bridge/paper_tool.rs:8 engine::budgets::Role
- [tested] src/bridge/paper_tool.rs:44 engine::budgets::check_model
- [tested] src/bridge/paper_tool.rs:69 engine::budgets::record_model
- [tested] src/bridge/paper_tool.rs:133 engine::budgets::Role::CouncilMember
- [tested] src/bridge/paper_tool.rs:140 engine::budgets::Role::Reviewer
- [tested] src/bridge/paper_tool.rs:157 engine::policy [test]
- [tested] src/bridge/paper_tool.rs:190 engine::policy::set [test]
- [tested] src/bridge/paper_tool.rs:202 engine::kinds::ROLE_SPEND [test]
- [tested] src/bridge/tools.rs:5 engine::adjudicator
- [tested] src/bridge/tools.rs:5 engine::adjudicator::Case
- [tested] src/bridge/tools.rs:5 engine::adjudicator::Outcome
- [tested] src/bridge/tools.rs:6 engine::approvals
- [tested] src/bridge/tools.rs:6 engine::dual_core
- [tested] src/bridge/tools.rs:6 engine::finding_verification
- [tested] src/bridge/tools.rs:6 engine::interjections
- [tested] src/bridge/tools.rs:6 engine::policy
- [tested] src/bridge/tools.rs:19 engine::dual_core::Kind
- [tested] src/bridge/tools.rs:23 engine::policy::load
- [tested] src/bridge/tools.rs:26 engine::dual_core::Decision
- [tested] src/bridge/tools.rs:34 engine::adjudicator::is_reserved
- [tested] src/bridge/tools.rs:36 engine::dual_core::judge
- [tested] src/bridge/tools.rs:41 engine::adjudicator::evidence_for
- [tested] src/bridge/tools.rs:42 engine::adjudicator::Case::CloseAsk
- [tested] src/bridge/tools.rs:43 engine::adjudicator::Evidence
- [tested] src/bridge/tools.rs:49 engine::adjudicator::adjudicate
- [tested] src/bridge/tools.rs:50 engine::adjudicator::Outcome::Ruled
- [tested] src/bridge/tools.rs:51 engine::adjudicator::apply
- [tested] src/bridge/tools.rs:55 engine::adjudicator::Ruling
- [tested] src/bridge/tools.rs:256 engine::self_check
- [tested] src/bridge/tools.rs:279 engine::self_check::rerun
- [tested] src/bridge/tools.rs:313 engine::self_check::failed
- [tested] src/bridge/tools.rs:366 engine::approvals::request
- [tested] src/bridge/tools.rs:368 engine::approvals::Action
- [tested] src/bridge/tools.rs:374 engine::approvals::Origin::Model
- [tested] src/bridge/tools.rs:378 engine::approvals::status
- [tested] src/bridge/tools.rs:380 engine::approvals::execute
- [tested] src/bridge/tools.rs:449 engine::finding_verification::fix_gate
- [tested] src/bridge/tools.rs:458 engine::dual_core::Kind::ModuleMap
- [tested] src/bridge/tools.rs:460 engine::dual_core::Kind::FixRounds
- [tested] src/bridge/tools.rs:462 engine::dual_core::Kind::ScopeReduction
- [tested] src/bridge/tools.rs:465 engine::policy::load
- [tested] src/bridge/tools.rs:524 engine::dual_core::Kind::FixRounds
- [tested] src/bridge/tools.rs:539 engine::policy::load
- [tested] src/bridge/tools.rs:546 engine::adjudicator::Case::FixRounds
- [tested] src/bridge/tools.rs:547 engine::adjudicator::Outcome::Ruled
- [tested] src/bridge/tools.rs:548 engine::adjudicator::Outcome::Person
- [tested] src/bridge/tools.rs:644 engine::dual_core::Kind::GoalClose
- [tested] src/bridge/tools.rs:658 engine::policy::load
- [tested] src/bridge/tools.rs:683 engine::adjudicator::Case::NeedsCheck
- [tested] src/bridge/tools.rs:689 engine::adjudicator::Outcome::Ruled
- [tested] src/bridge/tools.rs:698 engine::adjudicator::Outcome::Person
- [tested] src/bridge/tools.rs:718 engine::adjudicator::Case::CloseAsk
- [tested] src/bridge/tools.rs:722 engine::adjudicator::Outcome::Ruled
- [tested] src/bridge/tools.rs:729 engine::adjudicator::Outcome::Person
- [tested] src/bridge/tools.rs:750 engine::interjections::classify
- [tested] src/bridge/tools.rs:774 engine::interjections::apply
- [tested] src/bridge/tools.rs:778 engine::interjections::Links
- [tested] src/bridge/tools.rs:788 engine::interjections::decline

### [tested] bridge → goal

- [tested] src/bridge/codex_tool.rs:10 goal
- [tested] src/bridge/codex_tool.rs:254 goal::accept_hold
- [tested] src/bridge/codex_tool.rs:589 goal::find_active
- [tested] src/bridge/codex_tool.rs:592 goal::creative_requested
- [tested] src/bridge/council_tool.rs:13 goal
- [tested] src/bridge/council_tool.rs:437 goal::find_active
- [tested] src/bridge/server.rs:3 goal
- [tested] src/bridge/server.rs:146 goal::load
- [tested] src/bridge/server.rs:166 goal::add_provenance
- [tested] src/bridge/tools.rs:8 goal
- [tested] src/bridge/tools.rs:90 goal::Batch
- [tested] src/bridge/tools.rs:103 goal::Batch
- [tested] src/bridge/tools.rs:418 goal::find_active
- [tested] src/bridge/tools.rs:632 goal::load
- [tested] src/bridge/tools.rs:738 goal::reopen
- [tested] src/bridge/tools.rs:741 goal::set_status_with_batch
- [tested] src/bridge/tools.rs:746 goal::set_mode
- [tested] src/bridge/tools.rs:749 goal::load
- [tested] src/bridge/tools.rs:752 goal::classify
- [tested] src/bridge/tools.rs:790 goal::load

### [tested] bridge → graph

- [tested] src/bridge/codex_tool.rs:10 graph
- [tested] src/bridge/codex_tool.rs:747 graph::constraints::prepend
- [tested] src/bridge/codex_tool.rs:749 graph::constraints::load
- [tested] src/bridge/codex_tool.rs:752 graph::constraints::DEFAULT_BUDGET
- [tested] src/bridge/codex_tool.rs:760 graph::GraphStore::open
- [tested] src/bridge/codex_tool.rs:761 graph::code::SyncOptions
- [tested] src/bridge/codex_tool.rs:765 graph::code::sync
- [tested] src/bridge/codex_tool.rs:767 graph::ingest::sync_orch
- [tested] src/bridge/codex_tool.rs:1016 graph::GraphStore::open
- [tested] src/bridge/codex_tool.rs:1018 graph::code::SyncOptions
- [tested] src/bridge/codex_tool.rs:1022 graph::code::sync
- [tested] src/bridge/codex_tool.rs:1023 graph::ingest::sync_orch
- [tested] src/bridge/tools.rs:8 graph
- [tested] src/bridge/tools.rs:568 graph::ingest::SourceLink
- [tested] src/bridge/tools.rs:570 graph::GraphStore::open
- [tested] src/bridge/tools.rs:570 graph::ingest::import_source
- [tested] src/bridge/tools.rs:589 graph::TypedWrite
- [tested] src/bridge/tools.rs:608 graph::query::ExploreRequest
- [tested] src/bridge/tools.rs:610 graph::query::explore

### [tested] bridge → laya

- [tested] src/bridge/codex_tool.rs:516 laya::router::observe_routing
- [tested] src/bridge/codex_tool.rs:517 laya::home_from_env
- [tested] src/bridge/tools.rs:748 laya::router::observe_interjection

### [tested] bridge → linux

- [tested] src/bridge/tools.rs:8 linux
- [tested] src/bridge/tools.rs:557 linux::run

### [tested] bridge → memory

- [tested] src/bridge/tools.rs:9 memory::Memory
- [tested] src/bridge/tools.rs:9 memory::Record
- [tested] src/bridge/tools.rs:587 memory::Memory::open
- [tested] src/bridge/tools.rs:596 memory::Memory::open
- [tested] src/bridge/tools.rs:601 memory::Memory::open
- [tested] src/bridge/tools.rs:606 memory::Memory::open

### [tested] bridge → orch

- [tested] src/bridge/codex_tool.rs:2 orch::summary
- [tested] src/bridge/codex_tool.rs:2 orch::summary::Next
- [tested] src/bridge/codex_tool.rs:2 orch::summary::Outcome
- [tested] src/bridge/codex_tool.rs:2 orch::summary::ReviewItem
- [tested] src/bridge/codex_tool.rs:10 orch
- [tested] src/bridge/codex_tool.rs:52 orch::parse_brief
- [tested] src/bridge/codex_tool.rs:57 orch::store_for
- [tested] src/bridge/codex_tool.rs:59 orch::summary::cycle_ready
- [tested] src/bridge/codex_tool.rs:65 orch::summary::cycle_ready
- [tested] src/bridge/codex_tool.rs:67 orch::summary::cycle_core
- [tested] src/bridge/codex_tool.rs:68 orch::summary::cycle_handoff
- [tested] src/bridge/codex_tool.rs:111 orch::read_units
- [tested] src/bridge/codex_tool.rs:124 orch::run
- [tested] src/bridge/codex_tool.rs:144 orch::evidence
- [tested] src/bridge/codex_tool.rs:167 orch::append_evidence
- [tested] src/bridge/codex_tool.rs:170 orch::Evidence
- [tested] src/bridge/codex_tool.rs:189 orch::abort_unit
- [tested] src/bridge/codex_tool.rs:211 orch::Finished
- [tested] src/bridge/codex_tool.rs:217 orch::unit_brief
- [tested] src/bridge/codex_tool.rs:219 orch::current_attempt
- [tested] src/bridge/codex_tool.rs:221 orch::lifecycle::final_matrix
- [tested] src/bridge/codex_tool.rs:228 orch::selfcheck_state
- [tested] src/bridge/codex_tool.rs:229 orch::SelfCheckState::NotRequired
- [tested] src/bridge/codex_tool.rs:229 orch::SelfCheckState::Passed
- [tested] src/bridge/codex_tool.rs:234 orch::current_attempt
- [tested] src/bridge/codex_tool.rs:249 orch::lifecycle::checkpoint_stage
- [tested] src/bridge/codex_tool.rs:255 orch::AutoAccept::Skipped
- [tested] src/bridge/codex_tool.rs:259 orch::accept_if_ready
- [tested] src/bridge/codex_tool.rs:262 orch::AutoAccept::Ran
- [tested] src/bridge/codex_tool.rs:270 orch::summary::summary
- [tested] src/bridge/codex_tool.rs:275 orch::AutoAccept::Skipped
- [tested] src/bridge/codex_tool.rs:277 orch::summary::one_line
- [tested] src/bridge/codex_tool.rs:281 orch::summary::one_line
- [tested] src/bridge/codex_tool.rs:288 orch::derive_state
- [tested] src/bridge/codex_tool.rs:289 orch::evidence
- [tested] src/bridge/codex_tool.rs:290 orch::needs_accept
- [tested] src/bridge/codex_tool.rs:305 orch::summary::one_line
- [tested] src/bridge/codex_tool.rs:312 orch::summary::summary
- [tested] src/bridge/codex_tool.rs:318 orch::summary::MAX_PATH_SAMPLE
- [tested] src/bridge/codex_tool.rs:322 orch::summary::MAX_PATH_SAMPLE
- [tested] src/bridge/codex_tool.rs:329 orch::summary::MAX_PATH_SAMPLE
- [tested] src/bridge/codex_tool.rs:336 orch::summary::one_line
- [tested] src/bridge/codex_tool.rs:340 orch::summary::Next::Done
- [tested] src/bridge/codex_tool.rs:342 orch::summary::next_for
- [tested] src/bridge/codex_tool.rs:355 orch::summary::Next::Wait
- [tested] src/bridge/codex_tool.rs:372 orch::summary::Next::Review
- [tested] src/bridge/codex_tool.rs:373 orch::read_units
- [tested] src/bridge/codex_tool.rs:384 orch::summary::Next::Review
- [tested] src/bridge/codex_tool.rs:384 orch::summary::next_for
- [tested] src/bridge/codex_tool.rs:392 orch::lifecycle::checkpoint_stage
- [tested] src/bridge/codex_tool.rs:402 orch::pack_path
- [tested] src/bridge/codex_tool.rs:411 orch::derive_state
- [tested] src/bridge/codex_tool.rs:412 orch::evidence
- [tested] src/bridge/codex_tool.rs:413 orch::needs_accept
- [tested] src/bridge/codex_tool.rs:416 orch::summary::Next::Review
- [tested] src/bridge/codex_tool.rs:418 orch::summary::Next::Review
- [tested] src/bridge/codex_tool.rs:420 orch::summary::Next::Done
- [tested] src/bridge/codex_tool.rs:422 orch::summary::next_for
- [tested] src/bridge/codex_tool.rs:448 orch::summary::one_line
- [tested] src/bridge/codex_tool.rs:549 orch::store_for
- [tested] src/bridge/codex_tool.rs:602 orch::lifecycle::begin_dispatch
- [tested] src/bridge/codex_tool.rs:606 orch::evidence
- [tested] src/bridge/codex_tool.rs:607 orch::derive_state
- [tested] src/bridge/codex_tool.rs:607 orch::needs_accept
- [tested] src/bridge/codex_tool.rs:621 orch::read_units
- [tested] src/bridge/codex_tool.rs:633 orch::evidence
- [tested] src/bridge/codex_tool.rs:640 orch::pack_path
- [tested] src/bridge/codex_tool.rs:651 orch::review_pack
- [tested] src/bridge/codex_tool.rs:664 orch::Finished
- [tested] src/bridge/codex_tool.rs:691 orch::lifecycle::report_paths
- [tested] src/bridge/codex_tool.rs:721 orch::Begin::Run
- [tested] src/bridge/codex_tool.rs:740 orch::lifecycle::checkpoint_routing
- [tested] src/bridge/codex_tool.rs:802 orch::lifecycle::checkpoint_worker
- [tested] src/bridge/codex_tool.rs:808 orch::unit_lane
- [tested] src/bridge/codex_tool.rs:814 orch::unit_brief
- [tested] src/bridge/codex_tool.rs:815 orch::lifecycle::validate_red
- [tested] src/bridge/codex_tool.rs:830 orch::lifecycle::record_red
- [tested] src/bridge/codex_tool.rs:837 orch::scratch_dir
- [tested] src/bridge/codex_tool.rs:839 orch::scratch_dir
- [tested] src/bridge/codex_tool.rs:841 orch::store::storage_context
- [tested] src/bridge/codex_tool.rs:889 orch::lifecycle::suspend_claim
- [tested] src/bridge/codex_tool.rs:894 orch::record_stage
- [tested] src/bridge/codex_tool.rs:908 orch::receipts::read_runs
- [tested] src/bridge/codex_tool.rs:909 orch::receipts::RunRecord
- [tested] src/bridge/codex_tool.rs:909 orch::receipts::record_run
- [tested] src/bridge/codex_tool.rs:917 orch::lifecycle::suspend_claim
- [tested] src/bridge/codex_tool.rs:925 orch::lifecycle::validate_red
- [tested] src/bridge/codex_tool.rs:928 orch::lifecycle::checkpoint_worker
- [tested] src/bridge/codex_tool.rs:933 orch::receipts::RoutingReceipt
- [tested] src/bridge/codex_tool.rs:950 orch::receipts::read_routing
- [tested] src/bridge/codex_tool.rs:955 orch::receipts::record_routing
- [tested] src/bridge/codex_tool.rs:974 orch::store::with_lock
- [tested] src/bridge/codex_tool.rs:975 orch::events::read_events
- [tested] src/bridge/codex_tool.rs:979 orch::events::append_event
- [tested] src/bridge/codex_tool.rs:991 orch::receipts::read_runs
- [tested] src/bridge/codex_tool.rs:992 orch::receipts::record_run
- [tested] src/bridge/codex_tool.rs:994 orch::receipts::RunRecord
- [tested] src/bridge/codex_tool.rs:1004 orch::lifecycle::finish_checkpointed
- [tested] src/bridge/codex_tool.rs:1007 orch::lifecycle::suspend_claim
- [tested] src/bridge/codex_tool.rs:1045 orch::lifecycle::suspend_claim
- [tested] src/bridge/codex_tool.rs:1063 orch::record_stage
- [tested] src/bridge/council_tool.rs:13 orch
- [tested] src/bridge/council_tool.rs:333 orch::store_for
- [tested] src/bridge/paper_tool.rs:157 orch::events [test]
- [tested] src/bridge/paper_tool.rs:196 orch::events::read_events [test]
- [tested] src/bridge/tools.rs:10 orch
- [tested] src/bridge/tools.rs:88 orch::store_for
- [tested] src/bridge/tools.rs:197 orch::summary::MAX_REPLY_BYTES
- [tested] src/bridge/tools.rs:245 orch::accept_output_path
- [tested] src/bridge/tools.rs:285 orch::SelfCheckState::NotRequired
- [tested] src/bridge/tools.rs:286 orch::SelfCheckState::Missing
- [tested] src/bridge/tools.rs:287 orch::SelfCheckState::Stale
- [tested] src/bridge/tools.rs:288 orch::SelfCheckState::Failed
- [tested] src/bridge/tools.rs:289 orch::SelfCheckState::Passed
- [tested] src/bridge/tools.rs:291 orch::summary::next_for
- [tested] src/bridge/tools.rs:296 orch::SelfCheckState::NotRequired
- [tested] src/bridge/tools.rs:296 orch::SelfCheckState::Passed
- [tested] src/bridge/tools.rs:303 orch::summary::one_line
- [tested] src/bridge/tools.rs:485 orch::run
- [tested] src/bridge/tools.rs:638 orch::store_for_goal
- [tested] src/bridge/tools.rs:660 orch::read_units
- [tested] src/bridge/tools.rs:661 orch::events::read_events
- [tested] src/bridge/tools.rs:663 orch::read_verdict
- [tested] src/bridge/tools.rs:666 orch::evidence
- [tested] src/bridge/tools.rs:666 orch::waivers

### [tested] bridge → paper

- [tested] src/bridge/paper_tool.rs:10 paper::members::PaperMember
- [tested] src/bridge/paper_tool.rs:10 paper::members::PaperMembers
- [tested] src/bridge/paper_tool.rs:11 paper::models::DEFAULT_ASTRA_MODEL
- [tested] src/bridge/paper_tool.rs:12 paper::paper_dir

### [tested] bridge → provenance

- [tested] src/bridge/server.rs:3 provenance
- [tested] src/bridge/server.rs:152 provenance::inherited
- [tested] src/bridge/server.rs:157 provenance::Sources
- [tested] src/bridge/server.rs:157 provenance::collect

### [tested] bridge → research_program

- [tested] src/bridge/council_tool.rs:126 research_program::investigation::MemberCall
- [tested] src/bridge/council_tool.rs:137 research_program::investigation::ResearchMember
- [tested] src/bridge/council_tool.rs:144 research_program::investigation::MemberCall
- [tested] src/bridge/council_tool.rs:146 research_program::investigation::MemberReply
- [tested] src/bridge/council_tool.rs:147 research_program::investigation::MemberReply
- [tested] src/bridge/council_tool.rs:244 research_program::adjudication::MemberAdjudicator
- [tested] src/bridge/council_tool.rs:245 research_program::runner
- [tested] src/bridge/council_tool.rs:245 research_program::runner::CouncilRunner
- [tested] src/bridge/council_tool.rs:245 research_program::runner::Members
- [tested] src/bridge/council_tool.rs:245 research_program::runner::ProgramConfig
- [tested] src/bridge/council_tool.rs:322 research_program::runner::run
- [tested] src/bridge/paper_tool.rs:14 research_program::investigation::MemberCall
- [tested] src/bridge/paper_tool.rs:14 research_program::investigation::MemberReply
- [tested] src/bridge/paper_tool.rs:14 research_program::investigation::ResearchMember

### [tested] bridge → review

- [tested] src/bridge/codex_tool.rs:11 review::roles
- [tested] src/bridge/codex_tool.rs:390 review::roles::engine_review_with_home
- [tested] src/bridge/codex_tool.rs:397 review::roles::review_items

### [tested] bridge → storage

- [tested] src/bridge/codex_tool.rs:842 storage::Class::Scratch
- [tested] src/bridge/codex_tool.rs:842 storage::ensure_dir
- [tested] src/bridge/codex_tool.rs:843 storage::ensure_dir
- [tested] src/bridge/codex_tool.rs:846 storage::Class::Evidence
- [tested] src/bridge/codex_tool.rs:849 storage::Ledger::open
- [tested] src/bridge/codex_tool.rs:859 storage::worktree::register
- [tested] src/bridge/codex_tool.rs:867 storage::retention::remove_scratch

### [tested] bridge → usage

- [tested] src/bridge/codex_tool.rs:12 usage::price
- [tested] src/bridge/codex_tool.rs:12 usage::price::CodexUsage
- [tested] src/bridge/codex_tool.rs:964 usage::price::codex_usd
- [tested] src/bridge/tools.rs:327 usage::review_stats::astra_summary

### [tested] cli → base

- [tested] src/cli/doctor.rs:2 base
- [tested] src/cli/doctor.rs:18 base::resolve_command
- [tested] src/cli/doctor.rs:66 base::proc::cmd
- [tested] src/cli/doctor.rs:134 base::axiom_home
- [tested] src/cli/doctor.rs:136 base::unique
- [tested] src/cli/doctor.rs:159 base::axiom_home
- [tested] src/cli/doctor.rs:171 base::on_path
- [tested] src/cli/doctor.rs:187 base::resolve_command
- [tested] src/cli/doctor.rs:214 base::resolve_command
- [tested] src/cli/doctor.rs:224 base::resolve_command
- [tested] src/cli/doctor.rs:225 base::proc::cmd
- [tested] src/cli/doctor.rs:251 base::resolve_command
- [tested] src/cli/launch.rs:2 base
- [tested] src/cli/launch.rs:91 base::axiom_home
- [tested] src/cli/mod.rs:10 base
- [tested] src/cli/mod.rs:107 base::data_home
- [tested] src/cli/mod.rs:159 base::Res
- [tested] src/cli/mod.rs:160 base::axiom_home
- [tested] src/cli/mod.rs:303 base::axiom_home
- [tested] src/cli/mod.rs:344 base::slug_for_dir
- [tested] src/cli/mod.rs:345 base::axiom_home
- [tested] src/cli/mod.rs:497 base::require_slug
- [tested] src/cli/mod.rs:498 base::axiom_home
- [tested] src/cli/mod.rs:507 base::Res
- [tested] src/cli/mod.rs:513 base::slug_for_dir
- [tested] src/cli/mod.rs:569 base::data_home
- [tested] src/cli/mod.rs:690 base::data_home
- [tested] src/cli/research_budget.rs:2 base
- [tested] src/cli/research_budget.rs:2 base::Failure
- [tested] src/cli/research_budget.rs:2 base::Res
- [tested] src/cli/research_budget.rs:13 base::axiom_home
- [tested] src/cli/research_budget.rs:30 base::Failure::new
- [tested] src/cli/research_budget.rs:33 base::Failure::new
- [tested] src/cli/research_budget.rs:44 base::axiom_home
- [tested] src/cli/research_budget.rs:57 base::data_home
- [tested] src/cli/storage.rs:2 base
- [tested] src/cli/storage.rs:2 base::Failure
- [tested] src/cli/storage.rs:2 base::Res
- [tested] src/cli/storage.rs:47 base::axiom_home
- [tested] src/cli/storage.rs:82 base::axiom_home
- [tested] src/cli/storage.rs:144 base::axiom_home
- [tested] src/cli/workshop.rs:2 base
- [tested] src/cli/workshop.rs:2 base::Failure
- [tested] src/cli/workshop.rs:2 base::Res
- [tested] src/cli/workshop.rs:38 base::resolve_command
- [tested] src/cli/workshop.rs:39 base::Failure::new
- [tested] src/cli/workshop.rs:61 base::axiom_home
- [tested] src/cli/workshop.rs:61 base::data_home
- [tested] src/cli/workshop.rs:67 base::axiom_home
- [tested] src/cli/workshop.rs:82 base::axiom_home

### [tested] cli → bridge

- [tested] src/cli/mod.rs:10 bridge
- [tested] src/cli/mod.rs:673 bridge::serve
- [tested] src/cli/mod.rs:674 bridge::Config::from_env

### [tested] cli → codegraph

- [tested] src/cli/doctor.rs:2 codegraph
- [tested] src/cli/doctor.rs:171 codegraph::NAME
- [tested] src/cli/doctor.rs:173 codegraph::indexed

### [tested] cli → codex

- [tested] src/cli/doctor.rs:3 codex
- [tested] src/cli/doctor.rs:3 codex::Verdict
- [tested] src/cli/doctor.rs:35 codex::check_installed_version
- [tested] src/cli/doctor.rs:37 codex::Verdict::Ok
- [tested] src/cli/doctor.rs:38 codex::Verdict::Warn
- [tested] src/cli/doctor.rs:52 codex::slots::from_env
- [tested] src/cli/doctor.rs:52 codex::slots::home
- [tested] src/cli/doctor.rs:52 codex::slots::in_use
- [tested] src/cli/extreme.rs:1 codex::extreme
- [tested] src/cli/extreme.rs:1 codex::slots
- [tested] src/cli/extreme.rs:4 codex::slots::home
- [tested] src/cli/extreme.rs:6 codex::extreme::load
- [tested] src/cli/extreme.rs:7 codex::extreme::set
- [tested] src/cli/extreme.rs:16 codex::extreme::TierStatus::Accepted
- [tested] src/cli/workshop.rs:3 codex
- [tested] src/cli/workshop.rs:42 codex::AppServer::new
- [tested] src/cli/workshop.rs:60 codex::slots::home

### [tested] cli → council

- [tested] src/cli/mod.rs:87 council::budgets::ASTRA_CAP
- [tested] src/cli/mod.rs:87 council::budgets::FABLE_CAP
- [tested] src/cli/mod.rs:87 council::budgets::ROUNDS
- [tested] src/cli/mod.rs:101 council::Budgets::parse
- [tested] src/cli/mod.rs:101 council::budgets::env_value

### [tested] cli → desktop

- [tested] src/cli/mod.rs:666 desktop::parse_options
- [tested] src/cli/mod.rs:667 desktop::run

### [tested] cli → engine

- [tested] src/cli/doctor.rs:288 engine::check_plugin
- [tested] src/cli/doctor.rs:293 engine::build_id
- [tested] src/cli/mod.rs:585 engine::adjudicator::overturn
- [tested] src/cli/mod.rs:597 engine::approvals::reply
- [tested] src/cli/mod.rs:605 engine::approvals::Origin::Person
- [tested] src/cli/mod.rs:616 engine::approvals::execute

### [tested] cli → evolve

- [tested] src/cli/mod.rs:10 evolve
- [tested] src/cli/mod.rs:408 evolve::DEFAULT_SINCE_DAYS
- [tested] src/cli/mod.rs:413 evolve::MAX_SINCE_DAYS
- [tested] src/cli/mod.rs:417 evolve::MAX_SINCE_DAYS
- [tested] src/cli/mod.rs:432 evolve::Inputs::from_env
- [tested] src/cli/mod.rs:434 evolve::preview
- [tested] src/cli/mod.rs:457 evolve::start
- [tested] src/cli/mod.rs:464 evolve::StartOutcome::NoOp
- [tested] src/cli/mod.rs:468 evolve::StartOutcome::Ran

### [tested] cli → graph

- [tested] src/cli/doctor.rs:159 graph::code::health
- [tested] src/cli/mod.rs:477 graph
- [tested] src/cli/mod.rs:477 graph::GraphStore
- [tested] src/cli/mod.rs:477 graph::query::ExploreRequest
- [tested] src/cli/mod.rs:477 graph::query::View
- [tested] src/cli/mod.rs:477 graph::types::Direction
- [tested] src/cli/mod.rs:481 graph::query::DEFAULT_BUDGET
- [tested] src/cli/mod.rs:481 graph::query::View::Mixed
- [tested] src/cli/mod.rs:488 graph::query::View::Code
- [tested] src/cli/mod.rs:488 graph::query::View::Memory
- [tested] src/cli/mod.rs:488 graph::query::View::Mixed
- [tested] src/cli/mod.rs:501 graph::query::MAX_HOPS
- [tested] src/cli/mod.rs:501 graph::types::Direction::Both
- [tested] src/cli/mod.rs:502 graph::query::explore
- [tested] src/cli/mod.rs:508 graph::GraphStore::open
- [tested] src/cli/mod.rs:509 graph::code::sync
- [tested] src/cli/mod.rs:516 graph::ingest::orch::sync_orch
- [tested] src/cli/mod.rs:687 graph::dream::command

### [tested] cli → hook

- [tested] src/cli/mod.rs:10 hook
- [tested] src/cli/mod.rs:678 hook::main_stdin

### [tested] cli → laya

- [tested] src/cli/mod.rs:379 laya::home_from_env
- [tested] src/cli/mod.rs:392 laya::home_from_env
- [tested] src/cli/mod.rs:684 laya::pipeline::cli

### [tested] cli → memory

- [tested] src/cli/mod.rs:10 memory::Memory
- [tested] src/cli/mod.rs:303 memory::Memory::open
- [tested] src/cli/mod.rs:345 memory::Memory::open

### [tested] cli → modes

- [tested] src/cli/modes.rs:2 modes::quick
- [tested] src/cli/modes.rs:2 modes::quick::Brief
- [tested] src/cli/modes.rs:3 modes::receipts
- [tested] src/cli/modes.rs:96 modes::quick::QuickConfig::from_env
- [tested] src/cli/modes.rs:109 modes::quick::run_quick
- [tested] src/cli/modes.rs:113 modes::receipts::render

### [tested] cli → orch

- [tested] src/cli/mod.rs:10 orch
- [tested] src/cli/mod.rs:258 orch::run
- [tested] src/cli/mod.rs:514 orch::current_wish
- [tested] src/cli/mod.rs:514 orch::wish_store
- [tested] src/cli/mod.rs:574 orch::wish_store
- [tested] src/cli/mod.rs:575 orch::store_for
- [tested] src/cli/mod.rs:596 orch::wish_of_store

### [tested] cli → provenance

- [tested] src/cli/doctor.rs:255 provenance::run_bounded

### [tested] cli → research_program

- [tested] src/cli/mod.rs:107 research_program::PROGRAM_TYPE
- [tested] src/cli/mod.rs:107 research_program::history::estimate
- [tested] src/cli/research_budget.rs:4 research_program
- [tested] src/cli/research_budget.rs:5 research_program::budget::Budget
- [tested] src/cli/research_budget.rs:5 research_program::budget::RaiseReceipt
- [tested] src/cli/research_budget.rs:6 research_program::PROGRAM_TYPE
- [tested] src/cli/research_budget.rs:6 research_program::history
- [tested] src/cli/research_budget.rs:23 research_program::budget::council_models
- [tested] src/cli/research_budget.rs:32 research_program::program_dir
- [tested] src/cli/research_budget.rs:34 research_program::budget::Budget::open
- [tested] src/cli/research_budget.rs:57 research_program::history::estimate
- [tested] src/cli/research_budget.rs:60 research_program::budget::estimate_line

### [tested] cli → review

- [tested] src/cli/mod.rs:689 review::command

### [tested] cli → seams

- [tested] src/cli/research_budget.rs:8 seams::PersonApproval
- [tested] src/cli/research_budget.rs:8 seams::TtyApproval
- [tested] src/cli/workshop.rs:4 seams::TtyApproval

### [tested] cli → service

- [tested] src/cli/mod.rs:653 service::serve_command

### [tested] cli → session

- [tested] src/cli/launch.rs:3 session::launch
- [tested] src/cli/launch.rs:3 session::launch::LaunchSpec
- [tested] src/cli/launch.rs:3 session::launch::Launched
- [tested] src/cli/launch.rs:91 session::launch::launch
- [tested] src/cli/launch.rs:92 session::launch::Launched::Started
- [tested] src/cli/launch.rs:99 session::launch::Launched::Paused
- [tested] src/cli/mod.rs:10 session
- [tested] src/cli/mod.rs:31 session::Launch::default
- [tested] src/cli/mod.rs:118 session::resume
- [tested] src/cli/mod.rs:119 session::Config::from_env
- [tested] src/cli/mod.rs:197 session::wish_text
- [tested] src/cli/mod.rs:198 session::run_with
- [tested] src/cli/mod.rs:199 session::Config::from_env
- [tested] src/cli/mod.rs:220 session::wait_and_resume
- [tested] src/cli/mod.rs:221 session::Config::from_env
- [tested] src/cli/mod.rs:460 session::Config::from_env

### [tested] cli → storage

- [tested] src/cli/launch.rs:5 storage::preflight
- [tested] src/cli/launch.rs:5 storage::preflight::Kind
- [tested] src/cli/launch.rs:6 storage::Class
- [tested] src/cli/launch.rs:37 storage::preflight::Kind::Batch
- [tested] src/cli/launch.rs:38 storage::preflight::Kind::Unpack
- [tested] src/cli/launch.rs:39 storage::preflight::Kind::CacheBuild
- [tested] src/cli/launch.rs:44 storage::preflight::parse_size
- [tested] src/cli/launch.rs:56 storage::Class::parse
- [tested] src/cli/launch.rs:91 storage::preflight::os_probe
- [tested] src/cli/mod.rs:80 storage::preflight::parse_size
- [tested] src/cli/mod.rs:161 storage::Policy::load
- [tested] src/cli/mod.rs:162 storage::preflight::os_probe
- [tested] src/cli/mod.rs:163 storage::preflight::need
- [tested] src/cli/mod.rs:165 storage::preflight::Kind::Wish
- [tested] src/cli/mod.rs:171 storage::preflight::check
- [tested] src/cli/mod.rs:176 storage::preflight::Kind::Wish
- [tested] src/cli/storage.rs:4 storage::retention
- [tested] src/cli/storage.rs:4 storage::retention::Mode
- [tested] src/cli/storage.rs:5 storage::usage
- [tested] src/cli/storage.rs:6 storage::worktree
- [tested] src/cli/storage.rs:6 storage::worktree::Removal
- [tested] src/cli/storage.rs:6 storage::worktree::State
- [tested] src/cli/storage.rs:7 storage::Ledger
- [tested] src/cli/storage.rs:7 storage::Policy
- [tested] src/cli/storage.rs:50 storage::Ledger::open
- [tested] src/cli/storage.rs:55 storage::Policy::load
- [tested] src/cli/storage.rs:56 storage::usage::summarize
- [tested] src/cli/storage.rs:57 storage::retention::is_reclaimable
- [tested] src/cli/storage.rs:65 storage::usage::render_text
- [tested] src/cli/storage.rs:85 storage::Policy::load
- [tested] src/cli/storage.rs:86 storage::retention::plan
- [tested] src/cli/storage.rs:90 storage::retention::Mode::Pressure
- [tested] src/cli/storage.rs:92 storage::retention::Mode::Routine
- [tested] src/cli/storage.rs:104 storage::retention::Action::Delete
- [tested] src/cli/storage.rs:105 storage::retention::Action::Compress
- [tested] src/cli/storage.rs:120 storage::retention::execute
- [tested] src/cli/storage.rs:174 storage::worktree::remove
- [tested] src/cli/storage.rs:175 storage::worktree::Removal::Planned
- [tested] src/cli/storage.rs:187 storage::worktree::Removal::Removed
- [tested] src/cli/storage.rs:211 storage::worktree::adopt
- [tested] src/cli/storage.rs:213 storage::worktree::scan
- [tested] src/cli/storage.rs:222 storage::worktree::State::Merged
- [tested] src/cli/storage.rs:233 storage::worktree::State::Merged

### [tested] cli → usage

- [tested] src/cli/mod.rs:376 usage::Locations::from_env
- [tested] src/cli/mod.rs:376 usage::ledger
- [tested] src/cli/mod.rs:380 usage::laya::cli_json
- [tested] src/cli/mod.rs:391 usage::render
- [tested] src/cli/mod.rs:393 usage::laya::cli_text
- [tested] src/cli/mod.rs:691 usage::review_stats::command

### [tested] cli → workshop

- [tested] src/cli/workshop.rs:6 workshop::api::Api
- [tested] src/cli/workshop.rs:7 workshop::host::Host
- [tested] src/cli/workshop.rs:7 workshop::host::HostConfig
- [tested] src/cli/workshop.rs:7 workshop::host::Status
- [tested] src/cli/workshop.rs:8 workshop::router::BackendRouter
- [tested] src/cli/workshop.rs:10 workshop::services::BackendHeldSlots
- [tested] src/cli/workshop.rs:10 workshop::services::ClaudeBackend
- [tested] src/cli/workshop.rs:10 workshop::services::CodexBackend
- [tested] src/cli/workshop.rs:10 workshop::services::ModelBackend
- [tested] src/cli/workshop.rs:10 workshop::services::ModelCall
- [tested] src/cli/workshop.rs:10 workshop::services::ModelReply
- [tested] src/cli/workshop.rs:11 workshop::services::NoNetwork
- [tested] src/cli/workshop.rs:11 workshop::services::Services
- [tested] src/cli/workshop.rs:80 workshop::host::Host::new
- [tested] src/cli/workshop.rs:85 workshop::api::Api::new
- [tested] src/cli/workshop.rs:158 workshop::host::Status::Running
- [tested] src/cli/workshop.rs:160 workshop::host::Status::Stopped
- [tested] src/cli/workshop.rs:161 workshop::host::Status::Exited

### [tested] codegraph → base

- [tested] src/codegraph/mod.rs:1 base
- [tested] src/codegraph/mod.rs:12 base::on_path

### [tested] codex → base

- [tested] src/codex/extreme.rs:1 base
- [tested] src/codex/extreme.rs:1 base::Failure
- [tested] src/codex/extreme.rs:1 base::Res
- [tested] src/codex/extreme.rs:42 base::Failure::new
- [tested] src/codex/extreme.rs:54 base::Failure::new
- [tested] src/codex/extreme.rs:55 base::atomic_write
- [tested] src/codex/extreme.rs:61 base::now_iso
- [tested] src/codex/routing.rs:1 base::Res
- [tested] src/codex/routing.rs:14 base::Failure
- [tested] src/codex/routing.rs:21 base::Failure::new
- [tested] src/codex/routing.rs:65 base::Failure::new
- [tested] src/codex/routing.rs:94 base::Failure::new
- [tested] src/codex/routing.rs:121 base::Failure::new
- [tested] src/codex/routing.rs:144 base::Failure::new
- [tested] src/codex/routing.rs:309 base::Failure::new
- [tested] src/codex/routing.rs:345 base::Failure::new
- [tested] src/codex/routing.rs:347 base::Failure::new
- [tested] src/codex/routing.rs:352 base::Failure::new
- [tested] src/codex/routing.rs:354 base::Failure::new
- [tested] src/codex/routing.rs:355 base::atomic_write
- [tested] src/codex/routing.rs:356 base::Failure::new
- [tested] src/codex/routing.rs:380 base::Failure::new
- [tested] src/codex/rpc.rs:4 base::Failure
- [tested] src/codex/rpc.rs:4 base::Res
- [tested] src/codex/rpc.rs:4 base::proc
- [tested] src/codex/rpc.rs:115 base::proc::kill_tree
- [tested] src/codex/rpc.rs:129 base::Failure::new
- [tested] src/codex/rpc.rs:133 base::Failure::new
- [tested] src/codex/rpc.rs:135 base::proc::command
- [tested] src/codex/rpc.rs:142 base::Failure::new
- [tested] src/codex/rpc.rs:238 base::Failure::new
- [tested] src/codex/rpc.rs:246 base::Failure::new
- [tested] src/codex/rpc.rs:265 base::Failure::new
- [tested] src/codex/rpc.rs:268 base::Failure::new
- [tested] src/codex/rpc.rs:285 base::Failure::new
- [tested] src/codex/rpc.rs:289 base::Failure::new
- [tested] src/codex/rpc.rs:296 base::Failure::new
- [tested] src/codex/rpc.rs:398 base::Failure::new
- [tested] src/codex/rpc.rs:415 base::Failure::new
- [tested] src/codex/run.rs:3 base
- [tested] src/codex/run.rs:3 base::Failure
- [tested] src/codex/run.rs:3 base::Res
- [tested] src/codex/run.rs:63 base::require_directory
- [tested] src/codex/run.rs:68 base::Failure::new
- [tested] src/codex/run.rs:83 base::Failure::new
- [tested] src/codex/run.rs:88 base::Failure::new
- [tested] src/codex/run.rs:183 base::Failure::new
- [tested] src/codex/run.rs:234 base::now_iso
- [tested] src/codex/run.rs:382 base::progress::current
- [tested] src/codex/run.rs:437 base::schema::validate
- [tested] src/codex/slots.rs:3 base
- [tested] src/codex/slots.rs:3 base::Failure
- [tested] src/codex/slots.rs:3 base::Res
- [tested] src/codex/slots.rs:25 base::Failure::new
- [tested] src/codex/slots.rs:28 base::Failure::new
- [tested] src/codex/slots.rs:42 base::Failure::new
- [tested] src/codex/slots.rs:47 base::Failure::new
- [tested] src/codex/slots.rs:50 base::atomic_write
- [tested] src/codex/slots.rs:59 base::Failure::new
- [tested] src/codex/slots.rs:88 base::axiom_home
- [tested] src/codex/slots.rs:88 base::data_home
- [tested] src/codex/slots.rs:91 base::Failure::new
- [tested] src/codex/slots.rs:118 base::atomic_write
- [tested] src/codex/slots.rs:193 base::atomic_write
- [tested] src/codex/slots.rs:199 base::progress::current
- [tested] src/codex/version.rs:1 base::Failure
- [tested] src/codex/version.rs:1 base::Res
- [tested] src/codex/version.rs:1 base::proc
- [tested] src/codex/version.rs:160 base::Failure::new
- [tested] src/codex/version.rs:161 base::proc::command
- [tested] src/codex/version.rs:173 base::proc::capture
- [tested] src/codex/version.rs:226 base::Failure::new

### [tested] codex → codegraph

- [tested] src/codex/run.rs:4 codegraph
- [tested] src/codex/run.rs:123 codegraph::enabled
- [tested] src/codex/run.rs:146 codegraph::NAME
- [tested] src/codex/run.rs:169 codegraph::NAME
- [tested] src/codex/run.rs:169 codegraph::codex_server

### [tested] codex → council

- [tested] src/codex/slots.rs:4 council::budgets::BudgetError
- [tested] src/codex/slots.rs:66 council::budgets::env_value

### [tested] codex → engine

- [tested] src/codex/routing.rs:150 engine::policy::effective_models

### [tested] codex → orch

- [tested] src/codex/routing.rs:11 orch::parse::Brief
- [tested] src/codex/routing.rs:25 orch::store::read_units
- [tested] src/codex/routing.rs:29 orch::parse::parse_map
- [tested] src/codex/routing.rs:382 orch::parse::parse_map

### [tested] codex → usage

- [tested] src/codex/run.rs:466 usage::extensions::append
- [tested] src/codex/run.rs:468 usage::extensions::ExtRecord
- [tested] src/codex/run.rs:472 usage::extensions::Tier::Extreme

### [tested] compute → base

- [tested] src/compute/colab.rs:9 base::Failure
- [tested] src/compute/colab.rs:9 base::Res
- [tested] src/compute/colab.rs:9 base::proc
- [tested] src/compute/colab.rs:52 base::Failure::new
- [tested] src/compute/colab.rs:54 base::proc::command
- [tested] src/compute/colab.rs:59 base::Failure::new
- [tested] src/compute/colab.rs:59 base::proc::spawn_group
- [tested] src/compute/colab.rs:60 base::proc::capture
- [tested] src/compute/colab.rs:62 base::Failure::new
- [tested] src/compute/colab.rs:72 base::Failure::new
- [tested] src/compute/consent.rs:3 base::Failure
- [tested] src/compute/consent.rs:3 base::Res
- [tested] src/compute/consent.rs:3 base::atomic_write
- [tested] src/compute/consent.rs:27 base::Failure::new
- [tested] src/compute/consent.rs:30 base::Failure::new
- [tested] src/compute/consent.rs:59 base::Failure::new
- [tested] src/compute/consent.rs:73 base::Failure::new
- [tested] src/compute/limits.rs:2 base::Res
- [tested] src/compute/limits.rs:37 base::Failure::new
- [tested] src/compute/local.rs:6 base::Failure
- [tested] src/compute/local.rs:6 base::Res
- [tested] src/compute/local.rs:6 base::proc
- [tested] src/compute/local.rs:33 base::proc::command
- [tested] src/compute/local.rs:36 base::proc::capture
- [tested] src/compute/local.rs:36 base::proc::spawn_group
- [tested] src/compute/local.rs:51 base::Failure::new
- [tested] src/compute/local.rs:53 base::proc::command
- [tested] src/compute/local.rs:60 base::Failure::new
- [tested] src/compute/local.rs:60 base::proc::spawn_group
- [tested] src/compute/local.rs:100 base::Failure::new
- [tested] src/compute/local.rs:112 base::proc::kill_tree
- [tested] src/compute/mod.rs:1 base::Failure
- [tested] src/compute/mod.rs:1 base::Res
- [tested] src/compute/mod.rs:27 base::Failure::new
- [tested] src/compute/routing.rs:3 base::Res
- [tested] src/compute/session.rs:7 base::Failure
- [tested] src/compute/session.rs:7 base::Res
- [tested] src/compute/session.rs:7 base::atomic_write
- [tested] src/compute/session.rs:7 base::now_iso
- [tested] src/compute/session.rs:84 base::Failure::new
- [tested] src/compute/session.rs:183 base::Failure::new
- [tested] src/compute/session.rs:194 base::Failure::new

### [tested] compute → seams

- [tested] src/compute/consent.rs:4 seams::ApprovalRequest
- [tested] src/compute/consent.rs:4 seams::Decision
- [tested] src/compute/consent.rs:4 seams::PersonApproval
- [tested] src/compute/consent.rs:4 seams::sha256_hex
- [tested] src/compute/consent.rs:159 seams::Decision::Approved
- [tested] src/compute/limits.rs:2 seams::Clock
- [tested] src/compute/routing.rs:4 seams::Clock
- [tested] src/compute/routing.rs:4 seams::PersonApproval

### [tested] compute → usage

- [tested] src/compute/routing.rs:5 usage::extensions
- [tested] src/compute/routing.rs:5 usage::extensions::ExtRecord
- [tested] src/compute/routing.rs:71 usage::extensions::append

### [tested] council → base

- [tested] src/council/budgets.rs:2 base::Failure
- [tested] src/council/budgets.rs:2 base::Res
- [tested] src/council/budgets.rs:23 base::Failure::new
- [tested] src/council/member.rs:4 base::Failure
- [tested] src/council/member.rs:4 base::Res
- [tested] src/council/member.rs:4 base::proc
- [tested] src/council/member.rs:4 base::schema
- [tested] src/council/member.rs:82 base::Failure::new
- [tested] src/council/member.rs:151 base::atomic_write
- [tested] src/council/member.rs:271 base::proc::kill_tree
- [tested] src/council/member.rs:275 base::proc::kill_tree
- [tested] src/council/member.rs:288 base::proc::kill_tree
- [tested] src/council/member.rs:294 base::proc::kill_tree
- [tested] src/council/member.rs:375 base::schema::validate
- [tested] src/council/member.rs:491 base::Failure::new
- [tested] src/council/member.rs:511 base::Failure::new
- [tested] src/council/member.rs:585 base::proc::command
- [tested] src/council/member.rs:788 base::schema::validate
- [tested] src/council/member.rs:865 base::proc::command
- [tested] src/council/member.rs:928 base::proc::cmd [test]
- [tested] src/council/member.rs:1371 base::proc::command
- [tested] src/council/mod.rs:13 base
- [tested] src/council/mod.rs:13 base::Failure
- [tested] src/council/mod.rs:13 base::Res
- [tested] src/council/mod.rs:228 base::resolve_command
- [tested] src/council/mod.rs:229 base::resolve_command
- [tested] src/council/mod.rs:239 base::axiom_home
- [tested] src/council/mod.rs:428 base::unique
- [tested] src/council/mod.rs:481 base::Failure::new
- [tested] src/council/mod.rs:490 base::family_of
- [tested] src/council/mod.rs:491 base::Family::OpenAi
- [tested] src/council/mod.rs:492 base::Family::Google
- [tested] src/council/mod.rs:493 base::Family::Anthropic
- [tested] src/council/mod.rs:494 base::Family::Unknown
- [tested] src/council/mod.rs:511 base::require_slug
- [tested] src/council/mod.rs:520 base::atomic_write
- [tested] src/council/mod.rs:620 base::atomic_write
- [tested] src/council/mod.rs:633 base::atomic_write
- [tested] src/council/mod.rs:640 base::atomic_write
- [tested] src/council/mod.rs:667 base::Failure::new
- [tested] src/council/mod.rs:683 base::Failure::new
- [tested] src/council/mod.rs:691 base::schema::validate
- [tested] src/council/mod.rs:737 base::atomic_write
- [tested] src/council/mod.rs:863 base::atomic_write
- [tested] src/council/mod.rs:942 base::atomic_write
- [tested] src/council/mod.rs:996 base::schema::validate
- [tested] src/council/mod.rs:1058 base::schema::validate
- [tested] src/council/mod.rs:1497 base::Failure::new
- [tested] src/council/paper_member.rs:7 base::Res
- [tested] src/council/running.rs:21 base::unique
- [tested] src/council/settings.rs:1 base
- [tested] src/council/settings.rs:1 base::Failure
- [tested] src/council/settings.rs:1 base::Res
- [tested] src/council/settings.rs:29 base::Failure::new
- [tested] src/council/settings.rs:31 base::Failure::new
- [tested] src/council/settings.rs:37 base::Failure::new
- [tested] src/council/settings.rs:38 base::Failure::new
- [tested] src/council/settings.rs:39 base::atomic_write
- [tested] src/council/settings.rs:40 base::Failure::new

### [tested] council → codex

- [tested] src/council/member.rs:232 codex::slots::home

### [tested] council → engine

- [tested] src/council/mod.rs:750 engine::budgets::record_model
- [tested] src/council/mod.rs:753 engine::budgets::Role::CouncilMember

### [tested] council → orch

- [tested] src/council/mod.rs:715 orch::store::is_wish_id
- [tested] src/council/mod.rs:727 orch::store::storage_context

### [tested] council → paper

- [tested] src/council/paper_member.rs:8 paper::members::PaperMember

### [tested] council → research_program

- [tested] src/council/paper_member.rs:9 research_program::investigation::MemberCall
- [tested] src/council/paper_member.rs:9 research_program::investigation::MemberReply
- [tested] src/council/paper_member.rs:9 research_program::investigation::ResearchMember

### [tested] council → storage

- [tested] src/council/mod.rs:728 storage::Class::ResearchCache
- [tested] src/council/mod.rs:728 storage::ensure_dir

### [tested] council → usage

- [tested] src/council/member.rs:5 usage
- [tested] src/council/member.rs:5 usage::price
- [tested] src/council/member.rs:73 usage::price::CallUsage
- [tested] src/council/member.rs:128 usage::price::CallUsage
- [tested] src/council/member.rs:138 usage::price::usd
- [tested] src/council/member.rs:163 usage::price::CallUsage
- [tested] src/council/member.rs:518 usage::price::CallUsage::default
- [tested] src/council/member.rs:518 usage::price::usd
- [tested] src/council/member.rs:606 usage::call_usage
- [tested] src/council/member.rs:616 usage::call_usage
- [tested] src/council/mod.rs:739 usage::pools::check
- [tested] src/council/mod.rs:762 usage::pools::charge
- [tested] src/council/paper_member.rs:10 usage::pools::HYDROGEN_XHIGH

### [tested] desktop → app

- [tested] src/desktop/live.rs:5 app
- [tested] src/desktop/live.rs:5 app::Poller
- [tested] src/desktop/live.rs:5 app::Snapshot
- [tested] src/desktop/live.rs:750 app::unix
- [tested] src/desktop/live.rs:913 app::Poller::new
- [tested] src/desktop/live.rs:1590 app::unix
- [tested] src/desktop/live.rs:2519 app::unix
- [tested] src/desktop/live.rs:2590 app::Attention
- [tested] src/desktop/live.rs:2644 app::Wish
- [tested] src/desktop/live.rs:2654 app::Stage
- [tested] src/desktop/live.rs:2660 app::Status::NotStarted
- [tested] src/desktop/live.rs:2661 app::Status::Running
- [tested] src/desktop/live.rs:2662 app::Status::Done
- [tested] src/desktop/live.rs:2663 app::Status::Failed
- [tested] src/desktop/live.rs:2664 app::Status::Skipped
- [tested] src/desktop/live.rs:2684 app::UnitView
- [tested] src/desktop/live.rs:2730 app::UnitView
- [tested] src/desktop/live.rs:2747 app::ModuleView
- [tested] src/desktop/live.rs:2761 app::UnitView
- [tested] src/desktop/live.rs:2761 app::Wish
- [tested] src/desktop/live.rs:2783 app::Wish
- [tested] src/desktop/live.rs:2851 app::GoalView
- [tested] src/desktop/live.rs:2866 app::Attention
- [tested] src/desktop/live.rs:2888 app::Wish
- [tested] src/desktop/live.rs:2919 app::Wish
- [tested] src/desktop/live.rs:2930 app::iso
- [tested] src/desktop/live.rs:2945 app::Wish
- [tested] src/desktop/live.rs:3071 app::Wish
- [tested] src/desktop/live.rs:3092 app::Scan
- [tested] src/desktop/live.rs:3094 app::Tokens
- [tested] src/desktop/live.rs:3225 app::Wish
- [tested] src/desktop/live.rs:3256 app::Wish
- [tested] src/desktop/live.rs:3319 app::Wish
- [tested] src/desktop/live.rs:3368 app::unix
- [tested] src/desktop/live.rs:3398 app::unmarked

### [tested] desktop → base

- [tested] src/desktop/composer.rs:258 base::proc::cmd
- [tested] src/desktop/composer/github.rs:2 base
- [tested] src/desktop/composer/github.rs:157 base::proc::cmd
- [tested] src/desktop/composer/github.rs:173 base::proc::capture
- [tested] src/desktop/composer/optimizer.rs:2 base
- [tested] src/desktop/composer/optimizer.rs:2 base::Failure
- [tested] src/desktop/composer/optimizer.rs:2 base::Res
- [tested] src/desktop/composer/optimizer.rs:134 base::proc::cmd
- [tested] src/desktop/composer/optimizer.rs:146 base::Failure::new
- [tested] src/desktop/composer/optimizer.rs:156 base::Failure::new
- [tested] src/desktop/composer/optimizer.rs:160 base::proc::capture
- [tested] src/desktop/composer/optimizer.rs:162 base::Failure::new
- [tested] src/desktop/composer/optimizer.rs:165 base::Failure::new
- [tested] src/desktop/composer/optimizer.rs:171 base::Failure::new
- [tested] src/desktop/composer/optimizer.rs:186 base::Failure::new
- [tested] src/desktop/composer/panel.rs:475 base::Failure [test]
- [tested] src/desktop/composer/panel.rs:475 base::Res [test]
- [tested] src/desktop/composer/panel.rs:535 base::Failure::new [test]
- [tested] src/desktop/control.rs:13 base::Res
- [tested] src/desktop/data/accept.rs:4 base::Failure [test]
- [tested] src/desktop/data/accept.rs:17 base::Res [test]
- [tested] src/desktop/data/accept.rs:83 base::Failure::new [test]
- [tested] src/desktop/data/accept.rs:86 base::Failure::new [test]
- [tested] src/desktop/data/accept.rs:97 base::Res [test]
- [tested] src/desktop/data/accept.rs:278 base::Failure::new [test]
- [tested] src/desktop/data/accept.rs:290 base::Failure::new [test]
- [tested] src/desktop/data/accept.rs:302 base::Failure::new [test]
- [tested] src/desktop/data/accept.rs:312 base::Failure::new [test]
- [tested] src/desktop/data/accept.rs:317 base::Failure::new [test]
- [tested] src/desktop/data/accept.rs:329 base::Failure::new [test]
- [tested] src/desktop/data/accept.rs:366 base::Res [test]
- [tested] src/desktop/data/feed.rs:6 base::Failure
- [tested] src/desktop/data/feed.rs:6 base::Res
- [tested] src/desktop/data/feed.rs:107 base::Failure::new
- [tested] src/desktop/data/feed.rs:108 base::Failure::new
- [tested] src/desktop/data/feed.rs:109 base::Failure::new
- [tested] src/desktop/data/io.rs:1 base::Failure
- [tested] src/desktop/data/io.rs:1 base::Res
- [tested] src/desktop/data/io.rs:19 base::Failure::new
- [tested] src/desktop/data/mod.rs:9 base::Res
- [tested] src/desktop/data/outboxes.rs:4 base::Failure
- [tested] src/desktop/detail.rs:861 base::on_path
- [tested] src/desktop/detail.rs:862 base::proc::cmd
- [tested] src/desktop/detail/actions.rs:51 base::Res
- [tested] src/desktop/detail/actions.rs:56 base::Res
- [tested] src/desktop/detail/approvals.rs:2 base::Res
- [tested] src/desktop/detail/sessions.rs:2 base::Res
- [tested] src/desktop/detail/sessions.rs:595 base::Res [test]
- [tested] src/desktop/detail/sessions.rs:596 base::Failure::new [test]
- [tested] src/desktop/detail/sessions.rs:604 base::Res [test]
- [tested] src/desktop/detail/sessions.rs:607 base::Res [test]
- [tested] src/desktop/detail/sessions.rs:610 base::Res [test]
- [tested] src/desktop/detail/sessions.rs:613 base::Res [test]
- [tested] src/desktop/detail/sessions_accept.rs:11 base::Res [test]
- [tested] src/desktop/doctor/adapter.rs:16 base::Res
- [tested] src/desktop/doctor/adapter.rs:32 base::Res
- [tested] src/desktop/doctor/adapter.rs:38 base::Res
- [tested] src/desktop/doctor/adapter.rs:78 base::Res
- [tested] src/desktop/doctor/ux_accept.rs:86 base::Res [test]
- [tested] src/desktop/doctor/ux_accept.rs:89 base::Res [test]
- [tested] src/desktop/doctor/ux_accept.rs:92 base::Res [test]
- [tested] src/desktop/doctor/ux_accept.rs:99 base::Res [test]
- [tested] src/desktop/live.rs:6 base
- [tested] src/desktop/live.rs:6 base::Failure
- [tested] src/desktop/live.rs:6 base::Res
- [tested] src/desktop/live.rs:297 base::Failure::new
- [tested] src/desktop/live.rs:633 base::Failure::new
- [tested] src/desktop/live.rs:1472 base::Failure::new
- [tested] src/desktop/live.rs:1674 base::Failure::new
- [tested] src/desktop/live.rs:1892 base::Failure::new
- [tested] src/desktop/live.rs:1990 base::now_iso
- [tested] src/desktop/live.rs:2003 base::now_iso
- [tested] src/desktop/live.rs:2370 base::Failure::new
- [tested] src/desktop/live.rs:3741 base::proc::cmd [test]
- [tested] src/desktop/live.rs:5777 base::resolve_command [test]
- [tested] src/desktop/live/accept.rs:299 base::proc::cmd [test]
- [tested] src/desktop/live/activity.rs:3 base::Res
- [tested] src/desktop/live/board.rs:3 base::Failure
- [tested] src/desktop/live/board.rs:3 base::Res
- [tested] src/desktop/live/board.rs:37 base::Failure::new
- [tested] src/desktop/live/board.rs:44 base::Failure::new
- [tested] src/desktop/live/board.rs:52 base::Failure::new
- [tested] src/desktop/live/quota.rs:2 base
- [tested] src/desktop/live/quota.rs:2 base::Failure
- [tested] src/desktop/live/quota.rs:2 base::Res
- [tested] src/desktop/live/quota.rs:43 base::Failure::new [test]
- [tested] src/desktop/live/quota.rs:46 base::resolve_command [test]
- [tested] src/desktop/live/quota.rs:48 base::resolve_command [test]
- [tested] src/desktop/mini.rs:3 base::Failure
- [tested] src/desktop/mini.rs:3 base::Res
- [tested] src/desktop/mini.rs:80 base::Failure::new
- [tested] src/desktop/mod.rs:98 base::axiom_home
- [tested] src/desktop/mod.rs:100 base::axiom_home
- [tested] src/desktop/mod.rs:232 base::axiom_home
- [tested] src/desktop/model.rs:3 base::Failure
- [tested] src/desktop/model.rs:3 base::Res
- [tested] src/desktop/model.rs:469 base::Failure::new
- [tested] src/desktop/model.rs:471 base::Failure::new
- [tested] src/desktop/model.rs:472 base::Failure::new
- [tested] src/desktop/model.rs:485 base::Failure::new
- [tested] src/desktop/model.rs:486 base::Failure::new
- [tested] src/desktop/model.rs:585 base::Failure::new
- [tested] src/desktop/model/facade/settings.rs:20 base::axiom_home
- [tested] src/desktop/model/facade/settings.rs:21 base::resolve_command
- [tested] src/desktop/model/facade/settings.rs:22 base::on_path
- [tested] src/desktop/model/facade/settings.rs:667 base::atomic_write
- [tested] src/desktop/model/facade/settings.rs:711 base::axiom_home
- [tested] src/desktop/model/facade/settings.rs:946 base::Res
- [tested] src/desktop/model/facade/usage.rs:2 base::Res
- [tested] src/desktop/model/facade/work.rs:5 base
- [tested] src/desktop/model/facade/work.rs:419 base::proc::cmd
- [tested] src/desktop/model/facade/work.rs:530 base::proc::cmd
- [tested] src/desktop/model/facade/work.rs:549 base::proc::capture
- [tested] src/desktop/model/facade/work.rs:641 base::atomic_write
- [tested] src/desktop/paper/mod.rs:2 base::Res
- [tested] src/desktop/research/actions_accept.rs:176 base::Res [test]
- [tested] src/desktop/research/actions_accept.rs:193 base::Res [test]
- [tested] src/desktop/research/adapter.rs:55 base::Failure
- [tested] src/desktop/research/adapter.rs:55 base::Res
- [tested] src/desktop/research/adapter.rs:152 base::Failure::new
- [tested] src/desktop/research/adapter.rs:803 base::Failure::new
- [tested] src/desktop/research/adapter.rs:809 base::Failure::new
- [tested] src/desktop/research/adapter.rs:811 base::Failure::new
- [tested] src/desktop/research/adapter.rs:934 base::Failure::new
- [tested] src/desktop/research/adapter.rs:970 base::Failure::new
- [tested] src/desktop/research/adapter.rs:972 base::Failure::new
- [tested] src/desktop/research/adapter.rs:1148 base::Failure::new
- [tested] src/desktop/research/adapter.rs:1153 base::Failure::new
- [tested] src/desktop/research/adapter.rs:1155 base::Failure::new
- [tested] src/desktop/research/adapter/accept.rs:292 base::Res [test]
- [tested] src/desktop/research/adapter/actions.rs:2 base::Res
- [tested] src/desktop/research/adapter/dataset.rs:2 base::Res
- [tested] src/desktop/research/adapter/exports.rs:3 base::Failure
- [tested] src/desktop/research/adapter/exports.rs:3 base::Res
- [tested] src/desktop/research/adapter/exports.rs:94 base::Failure::new
- [tested] src/desktop/research/mod.rs:20 base::Failure [test]
- [tested] src/desktop/shell.rs:2204 base::Res [test]
- [tested] src/desktop/shell.rs:2207 base::Res [test]
- [tested] src/desktop/shell.rs:2210 base::Res [test]
- [tested] src/desktop/shell.rs:2214 base::Res [test]
- [tested] src/desktop/shell.rs:2217 base::Res [test]
- [tested] src/desktop/shell.rs:2220 base::Res [test]
- [tested] src/desktop/shell.rs:2223 base::Res [test]
- [tested] src/desktop/shell.rs:2226 base::Res [test]
- [tested] src/desktop/shell.rs:2229 base::Res [test]
- [tested] src/desktop/shell/accept.rs:154 base::Res [test]
- [tested] src/desktop/shell/accept.rs:155 base::Res [test]
- [tested] src/desktop/shell/accept.rs:156 base::Res [test]
- [tested] src/desktop/shell/accept.rs:157 base::Res [test]
- [tested] src/desktop/shell/accept.rs:158 base::Res [test]
- [tested] src/desktop/shell/accept.rs:159 base::Res [test]
- [tested] src/desktop/shell/accept.rs:160 base::Res [test]
- [tested] src/desktop/shell/accept.rs:161 base::Res [test]
- [tested] src/desktop/shell/accept.rs:162 base::Res [test]
- [tested] src/desktop/shell/accept.rs:163 base::Res [test]
- [tested] src/desktop/shell/ux_accept.rs:43 base::Res [test]
- [tested] src/desktop/shell/ux_accept.rs:109 base::Res [test]
- [tested] src/desktop/superswitch.rs:99 base::resolve_command
- [tested] src/desktop/superswitch.rs:100 base::resolve_command
- [tested] src/desktop/ux/accept.rs:176 base::Failure [test]
- [tested] src/desktop/ux/accept.rs:185 base::Failure::new [test]
- [tested] src/desktop/ux/real/approvals.rs:2 base::Failure
- [tested] src/desktop/ux/real/approvals.rs:2 base::Res
- [tested] src/desktop/ux/real/approvals.rs:174 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:182 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:184 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:189 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:225 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:257 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:263 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:264 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:280 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:283 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:290 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:292 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:301 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:304 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:308 base::Failure::new
- [tested] src/desktop/ux/real/approvals.rs:312 base::Failure::new
- [tested] src/desktop/ux/real/approvals_accept.rs:38 base::Res [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:44 base::Failure::new [test]
- [tested] src/desktop/ux/real/background.rs:3 base::Failure
- [tested] src/desktop/ux/real/background.rs:3 base::Res
- [tested] src/desktop/ux/real/background.rs:38 base::Failure::new
- [tested] src/desktop/ux/real/background_accept.rs:24 base::proc::cmd [test]
- [tested] src/desktop/ux/real/extreme.rs:4 base::Res
- [tested] src/desktop/ux/real/extreme_accept.rs:33 base::proc::cmd [test]
- [tested] src/desktop/ux/real/interjections.rs:1 base
- [tested] src/desktop/ux/real/interjections.rs:1 base::Failure
- [tested] src/desktop/ux/real/interjections.rs:1 base::Res
- [tested] src/desktop/ux/real/interjections.rs:33 base::Failure::new
- [tested] src/desktop/ux/real/interjections.rs:75 base::Failure::new
- [tested] src/desktop/ux/real/interjections.rs:156 base::Failure::new
- [tested] src/desktop/ux/real/interjections.rs:162 base::atomic_write
- [tested] src/desktop/ux/real/interjections_accept.rs:3 base::Failure [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:3 base::Res [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:44 base::proc::cmd [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:214 base::Failure::new [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:222 base::Failure::new [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:227 base::Failure::new [test]
- [tested] src/desktop/ux/real/mod.rs:36 base::Failure
- [tested] src/desktop/ux/real/mod.rs:36 base::Res
- [tested] src/desktop/ux/real/mod.rs:41 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:3 base
- [tested] src/desktop/ux/real/modes.rs:3 base::Failure
- [tested] src/desktop/ux/real/modes.rs:3 base::Res
- [tested] src/desktop/ux/real/modes.rs:69 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:159 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:162 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:184 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:191 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:192 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:199 base::atomic_write
- [tested] src/desktop/ux/real/modes.rs:201 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:203 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:273 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:280 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:292 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:373 base::now_iso
- [tested] src/desktop/ux/real/modes.rs:381 base::unique
- [tested] src/desktop/ux/real/modes.rs:499 base::Failure::new
- [tested] src/desktop/ux/real/modes.rs:596 base::Failure::new
- [tested] src/desktop/ux/real/modes_accept.rs:4 base::Res [test]
- [tested] src/desktop/ux/real/modes_accept.rs:377 base::proc::cmd [test]
- [tested] src/desktop/ux/real/paper.rs:3 base
- [tested] src/desktop/ux/real/paper.rs:3 base::Failure
- [tested] src/desktop/ux/real/paper.rs:3 base::Res
- [tested] src/desktop/ux/real/paper.rs:347 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:355 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:362 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:363 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:364 base::atomic_write
- [tested] src/desktop/ux/real/paper.rs:365 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:378 base::data_home
- [tested] src/desktop/ux/real/paper.rs:384 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:388 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:402 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:404 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:412 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:421 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:434 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:455 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:474 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:484 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:509 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:570 base::resolve_command
- [tested] src/desktop/ux/real/paper.rs:571 base::resolve_command
- [tested] src/desktop/ux/real/paper.rs:592 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:603 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:620 base::resolve_command
- [tested] src/desktop/ux/real/paper.rs:621 base::proc::cmd
- [tested] src/desktop/ux/real/paper.rs:625 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:638 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:639 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:652 base::Failure::new
- [tested] src/desktop/ux/real/paper.rs:665 base::Failure::new
- [tested] src/desktop/ux/real/paper_accept.rs:3 base::Failure [test]
- [tested] src/desktop/ux/real/paper_accept.rs:145 base::Failure::new [test]
- [tested] src/desktop/ux/real/paper_accept.rs:314 base::on_path [test]
- [tested] src/desktop/ux/real/paper_accept.rs:503 base::on_path [test]
- [tested] src/desktop/ux/real/routines.rs:2 base::Failure
- [tested] src/desktop/ux/real/routines.rs:2 base::Res
- [tested] src/desktop/ux/real/routines.rs:5 base::Failure::new
- [tested] src/desktop/ux/real/sessions.rs:2 base::Failure
- [tested] src/desktop/ux/real/sessions.rs:2 base::Res
- [tested] src/desktop/ux/real/sessions.rs:45 base::Failure::new [test]
- [tested] src/desktop/ux/real/sessions.rs:49 base::Failure::new [test]
- [tested] src/desktop/ux/real/sessions.rs:260 base::Failure::new
- [tested] src/desktop/ux/real/sessions.rs:307 base::Failure::new
- [tested] src/desktop/ux/real/sessions.rs:311 base::Failure::new
- [tested] src/desktop/ux/real/storage.rs:4 base::Failure
- [tested] src/desktop/ux/real/storage.rs:4 base::Res
- [tested] src/desktop/ux/real/storage.rs:176 base::Failure::new
- [tested] src/desktop/ux/real/storage.rs:178 base::Failure::new
- [tested] src/desktop/ux/real/storage.rs:256 base::Failure::new
- [tested] src/desktop/ux/real/unit_actions.rs:4 base
- [tested] src/desktop/ux/real/unit_actions.rs:4 base::Failure
- [tested] src/desktop/ux/real/unit_actions.rs:4 base::Res
- [tested] src/desktop/ux/real/unit_actions.rs:30 base::Failure::new
- [tested] src/desktop/ux/real/unit_actions.rs:32 base::Failure::new
- [tested] src/desktop/ux/real/unit_actions.rs:43 base::Failure::new
- [tested] src/desktop/ux/real/unit_actions.rs:45 base::Failure::new
- [tested] src/desktop/ux/real/unit_actions.rs:46 base::Failure::new
- [tested] src/desktop/ux/real/unit_actions.rs:46 base::atomic_write
- [tested] src/desktop/ux/real/unit_actions.rs:54 base::Failure::new
- [tested] src/desktop/ux/real/unit_actions.rs:302 base::Failure::new
- [tested] src/desktop/ux/real/wiring.rs:14 base::Res
- [tested] src/desktop/ux/seams/approvals.rs:1 base::Failure
- [tested] src/desktop/ux/seams/approvals.rs:1 base::Res
- [tested] src/desktop/ux/seams/approvals.rs:110 base::Failure::new
- [tested] src/desktop/ux/seams/approvals.rs:112 base::Failure::new
- [tested] src/desktop/ux/seams/background.rs:1 base::Failure
- [tested] src/desktop/ux/seams/background.rs:1 base::Res
- [tested] src/desktop/ux/seams/background.rs:13 base::Failure::new
- [tested] src/desktop/ux/seams/background.rs:43 base::Failure::new
- [tested] src/desktop/ux/seams/background.rs:53 base::Failure::new
- [tested] src/desktop/ux/seams/extreme.rs:1 base::Res
- [tested] src/desktop/ux/seams/interjection.rs:1 base::Failure
- [tested] src/desktop/ux/seams/interjection.rs:1 base::Res
- [tested] src/desktop/ux/seams/interjection.rs:148 base::Failure::new
- [tested] src/desktop/ux/seams/interjection.rs:151 base::Failure::new
- [tested] src/desktop/ux/seams/interjection.rs:237 base::Failure::new
- [tested] src/desktop/ux/seams/modes.rs:1 base::Failure
- [tested] src/desktop/ux/seams/modes.rs:1 base::Res
- [tested] src/desktop/ux/seams/modes.rs:331 base::Failure::new
- [tested] src/desktop/ux/seams/modes.rs:336 base::Failure::new
- [tested] src/desktop/ux/seams/modes.rs:363 base::Failure::new
- [tested] src/desktop/ux/seams/optimizer.rs:1 base::Failure
- [tested] src/desktop/ux/seams/optimizer.rs:1 base::Res
- [tested] src/desktop/ux/seams/optimizer.rs:39 base::Failure::new
- [tested] src/desktop/ux/seams/paper.rs:1 base::Failure
- [tested] src/desktop/ux/seams/paper.rs:1 base::Res
- [tested] src/desktop/ux/seams/paper.rs:91 base::Failure::new
- [tested] src/desktop/ux/seams/paper.rs:299 base::Failure::new
- [tested] src/desktop/ux/seams/paper.rs:329 base::Failure::new
- [tested] src/desktop/ux/seams/paper.rs:333 base::Failure::new
- [tested] src/desktop/ux/seams/paper.rs:352 base::Failure::new
- [tested] src/desktop/ux/seams/paper.rs:389 base::Failure::new
- [tested] src/desktop/ux/seams/research.rs:2 base::Res
- [tested] src/desktop/ux/seams/research.rs:302 base::Failure
- [tested] src/desktop/ux/seams/routines.rs:1 base::Res
- [tested] src/desktop/ux/seams/sessions.rs:1 base::Failure
- [tested] src/desktop/ux/seams/sessions.rs:1 base::Res
- [tested] src/desktop/ux/seams/sessions.rs:142 base::Failure::new
- [tested] src/desktop/ux/seams/sessions.rs:167 base::Failure::new
- [tested] src/desktop/ux/seams/sessions.rs:172 base::Failure::new
- [tested] src/desktop/ux/seams/sessions.rs:186 base::Failure::new
- [tested] src/desktop/ux/seams/sessions.rs:192 base::Failure::new
- [tested] src/desktop/ux/seams/sessions.rs:202 base::Failure::new
- [tested] src/desktop/ux/seams/sessions.rs:208 base::Failure::new
- [tested] src/desktop/ux/seams/sessions.rs:218 base::Failure::new
- [tested] src/desktop/ux/seams/storage.rs:1 base::Failure
- [tested] src/desktop/ux/seams/storage.rs:1 base::Res
- [tested] src/desktop/ux/seams/storage.rs:150 base::Failure::new
- [tested] src/desktop/ux/seams/storage.rs:156 base::Failure::new
- [tested] src/desktop/ux/seams/storage.rs:158 base::Failure::new
- [tested] src/desktop/ux/seams/storage.rs:178 base::Failure::new
- [tested] src/desktop/ux/seams/unit_actions.rs:1 base::Failure
- [tested] src/desktop/ux/seams/unit_actions.rs:1 base::Res
- [tested] src/desktop/ux/seams/unit_actions.rs:81 base::Failure::new
- [tested] src/desktop/ux/seams/unit_actions.rs:95 base::Failure::new
- [tested] src/desktop/ux/seams/unit_actions.rs:100 base::Failure::new
- [tested] src/desktop/wishes.rs:285 base::today

### [tested] desktop → board

- [tested] src/desktop/live.rs:89 board::Choice
- [tested] src/desktop/live.rs:90 board::Lang
- [tested] src/desktop/live.rs:95 board::Summary
- [tested] src/desktop/live.rs:153 board::TokenUse
- [tested] src/desktop/live.rs:510 board::Choice
- [tested] src/desktop/live.rs:510 board::Lang
- [tested] src/desktop/live.rs:511 board::Choice
- [tested] src/desktop/live.rs:511 board::Lang
- [tested] src/desktop/live.rs:526 board::Choice
- [tested] src/desktop/live.rs:526 board::Lang
- [tested] src/desktop/live.rs:534 board::Choice
- [tested] src/desktop/live.rs:534 board::Lang
- [tested] src/desktop/live.rs:538 board::Choice::Luna
- [tested] src/desktop/live.rs:539 board::Choice::Haiku
- [tested] src/desktop/live.rs:540 board::Choice::Off
- [tested] src/desktop/live.rs:543 board::Lang::En
- [tested] src/desktop/live.rs:544 board::Lang::ZhTw
- [tested] src/desktop/live.rs:573 board::TokenUse
- [tested] src/desktop/live.rs:592 board::TokenUse
- [tested] src/desktop/live.rs:802 board::Scheduler
- [tested] src/desktop/live.rs:803 board::Cache
- [tested] src/desktop/live.rs:804 board::Model
- [tested] src/desktop/live.rs:807 board::Choice
- [tested] src/desktop/live.rs:808 board::Lang
- [tested] src/desktop/live.rs:878 board::Scheduler::new
- [tested] src/desktop/live.rs:879 board::Cache::new
- [tested] src/desktop/live.rs:883 board::Choice::Off
- [tested] src/desktop/live.rs:884 board::Lang::ZhTw
- [tested] src/desktop/live.rs:2252 board::Choice
- [tested] src/desktop/live.rs:2252 board::Lang
- [tested] src/desktop/live.rs:2257 board::Choice::Off
- [tested] src/desktop/live.rs:2264 board::Choice::Off
- [tested] src/desktop/live.rs:2265 board::Scheduler::new
- [tested] src/desktop/live.rs:2290 board::Choice::Off
- [tested] src/desktop/live.rs:2316 board::Choice::Off
- [tested] src/desktop/live.rs:2357 board::Model
- [tested] src/desktop/live.rs:2358 board::Real::new
- [tested] src/desktop/live.rs:2400 board::Summary
- [tested] src/desktop/live.rs:3807 board::TokenUse [test]
- [tested] src/desktop/live.rs:3821 board::TokenUse [test]
- [tested] src/desktop/live.rs:3828 board::Model [test]
- [tested] src/desktop/live.rs:3834 board::TokenUse [test]
- [tested] src/desktop/live.rs:3842 board::TokenUse [test]
- [tested] src/desktop/live.rs:3866 board::Choice [test]
- [tested] src/desktop/live.rs:3871 board::Lang::En [test]
- [tested] src/desktop/live.rs:3890 board::Model [test]
- [tested] src/desktop/live.rs:3896 board::TokenUse [test]
- [tested] src/desktop/live.rs:3908 board::TokenUse [test]
- [tested] src/desktop/live.rs:3917 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:3918 board::Lang::En [test]
- [tested] src/desktop/live.rs:3931 board::Choice::Off [test]
- [tested] src/desktop/live.rs:3932 board::Lang::En [test]
- [tested] src/desktop/live.rs:3966 board::Model [test]
- [tested] src/desktop/live.rs:3972 board::TokenUse [test]
- [tested] src/desktop/live.rs:3980 board::TokenUse [test]
- [tested] src/desktop/live.rs:3989 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:3989 board::Lang::En [test]
- [tested] src/desktop/live.rs:4013 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4044 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4085 board::Choice [test]
- [tested] src/desktop/live.rs:4085 board::Lang [test]
- [tested] src/desktop/live.rs:4087 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4087 board::Lang::En [test]
- [tested] src/desktop/live.rs:4090 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4090 board::Lang::En [test]
- [tested] src/desktop/live.rs:4094 board::Choice::Haiku [test]
- [tested] src/desktop/live.rs:4094 board::Lang::En [test]
- [tested] src/desktop/live.rs:4098 board::Choice::Haiku [test]
- [tested] src/desktop/live.rs:4098 board::Lang::ZhTw [test]
- [tested] src/desktop/live.rs:4111 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4140 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4173 board::Choice::Haiku [test]
- [tested] src/desktop/live.rs:4173 board::Lang::En [test]
- [tested] src/desktop/live.rs:4178 board::Choice::Off [test]
- [tested] src/desktop/live.rs:4178 board::Lang::En [test]
- [tested] src/desktop/live.rs:4196 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4207 board::Provider::Haiku [test]
- [tested] src/desktop/live.rs:4208 board::TokenUse::default [test]
- [tested] src/desktop/live.rs:4218 board::TokenUse::default [test]
- [tested] src/desktop/live.rs:4247 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4269 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4316 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4327 board::Choice::Off [test]
- [tested] src/desktop/live.rs:4327 board::Lang::En [test]
- [tested] src/desktop/live.rs:4329 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4329 board::Lang::En [test]
- [tested] src/desktop/live.rs:4370 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4396 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4402 board::Choice::Haiku [test]
- [tested] src/desktop/live.rs:4403 board::Lang::ZhTw [test]
- [tested] src/desktop/live.rs:4428 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4432 board::Choice::Off [test]
- [tested] src/desktop/live.rs:4432 board::Lang::En [test]
- [tested] src/desktop/live.rs:4434 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4434 board::Lang::En [test]
- [tested] src/desktop/live.rs:4448 board::Choice::Luna [test]
- [tested] src/desktop/live.rs:4448 board::Lang::ZhTw [test]
- [tested] src/desktop/live.rs:4452 board::Choice::Haiku [test]
- [tested] src/desktop/live.rs:4452 board::Lang::En [test]
- [tested] src/desktop/live.rs:4456 board::Choice::Off [test]
- [tested] src/desktop/live.rs:4456 board::Lang::En [test]
- [tested] src/desktop/live/board.rs:4 board
- [tested] src/desktop/live/board.rs:4 board::Cache
- [tested] src/desktop/live/board.rs:4 board::Choice
- [tested] src/desktop/live/board.rs:4 board::Lang
- [tested] src/desktop/live/board.rs:4 board::Model
- [tested] src/desktop/live/board.rs:4 board::Request
- [tested] src/desktop/live/board.rs:4 board::Summary
- [tested] src/desktop/live/board.rs:46 board::Request::new
- [tested] src/desktop/live/board.rs:60 board::summarize

### [tested] desktop → bridge

- [tested] src/desktop/ux/real/paper.rs:5 bridge::paper_tool::ProductionMembers
- [tested] src/desktop/ux/real/paper.rs:6 bridge::server::Bridge
- [tested] src/desktop/ux/real/paper.rs:6 bridge::server::Config
- [tested] src/desktop/ux/real/paper.rs:568 bridge::server::Bridge::new
- [tested] src/desktop/ux/real/paper.rs:568 bridge::server::Config::from_env
- [tested] src/desktop/ux/real/paper.rs:573 bridge::paper_tool::ProductionMembers::new

### [tested] desktop → cli

- [tested] src/desktop/live.rs:7 cli::doctor
- [tested] src/desktop/live.rs:1699 cli::doctor::checks
- [tested] src/desktop/live.rs:2524 cli::doctor::Check

### [tested] desktop → codex

- [tested] src/desktop/doctor/extreme/accept.rs:3 codex::extreme [test]
- [tested] src/desktop/doctor/extreme/accept.rs:68 codex::extreme::set [test]
- [tested] src/desktop/doctor/extreme/accept.rs:75 codex::extreme::load [test]
- [tested] src/desktop/doctor/extreme/accept.rs:80 codex::extreme::load [test]
- [tested] src/desktop/doctor/extreme/accept.rs:85 codex::extreme::load [test]
- [tested] src/desktop/doctor/extreme/accept.rs:89 codex::extreme::path [test]
- [tested] src/desktop/doctor/extreme/accept.rs:95 codex::extreme::path [test]
- [tested] src/desktop/doctor/extreme/accept.rs:96 codex::extreme::load [test]
- [tested] src/desktop/doctor/extreme/accept.rs:140 codex::extreme::load [test]
- [tested] src/desktop/live.rs:1283 codex::slots::occupancy
- [tested] src/desktop/live/quota.rs:2 codex::AppServer
- [tested] src/desktop/live/quota.rs:27 codex::AppServer::generation
- [tested] src/desktop/live/quota.rs:49 codex::AppServer::new [test]
- [tested] src/desktop/mod.rs:98 codex::slots::home
- [tested] src/desktop/model/facade/settings.rs:17 codex::slots::DEFAULT
- [tested] src/desktop/model/facade/settings.rs:17 codex::slots::Runtime
- [tested] src/desktop/model/facade/settings.rs:17 codex::slots::load_runtime
- [tested] src/desktop/model/facade/settings.rs:17 codex::slots::parse
- [tested] src/desktop/model/facade/settings.rs:17 codex::slots::save_runtime
- [tested] src/desktop/model/facade/settings.rs:481 codex::slots::DEFAULT
- [tested] src/desktop/model/facade/settings.rs:535 codex::slots::DEFAULT
- [tested] src/desktop/model/facade/settings.rs:581 codex::slots::parse
- [tested] src/desktop/model/facade/settings.rs:945 codex::slots::Runtime
- [tested] src/desktop/model/facade/settings.rs:950 codex::slots::save_runtime
- [tested] src/desktop/ux/real/extreme.rs:5 codex::extreme
- [tested] src/desktop/ux/real/extreme.rs:35 codex::extreme::Setting
- [tested] src/desktop/ux/real/extreme.rs:35 codex::extreme::path
- [tested] src/desktop/ux/real/extreme.rs:51 codex::extreme::set
- [tested] src/desktop/ux/real/extreme_accept.rs:4 codex::AppServer [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:4 codex::RunRequest [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:4 codex::extreme [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:82 codex::AppServer::new [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:112 codex::extreme::set [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:114 codex::extreme::set [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:128 codex::extreme::set [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:141 codex::extreme::load [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:144 codex::extreme::load [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:150 codex::extreme::set [test]
- [tested] src/desktop/ux/real/extreme_accept.rs:186 codex::extreme::set [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:127 codex::extreme::load [test]

### [tested] desktop → council

- [tested] src/desktop/composer.rs:219 council::Budgets
- [tested] src/desktop/composer.rs:1397 council::budgets::tokens
- [tested] src/desktop/composer.rs:1741 council::Budgets::default [test]
- [tested] src/desktop/composer.rs:1747 council::Budgets::default [test]
- [tested] src/desktop/composer.rs:1748 council::Budgets [test]
- [tested] src/desktop/composer.rs:1751 council::Budgets::default [test]
- [tested] src/desktop/live.rs:2188 council::running::models
- [tested] src/desktop/live.rs:2190 council::ARGON_MODEL
- [tested] src/desktop/live.rs:5673 council::running::Member::start [test]
- [tested] src/desktop/live/council.rs:3 council::ClaimStatus
- [tested] src/desktop/live/council.rs:3 council::Council
- [tested] src/desktop/live/council.rs:3 council::Stance
- [tested] src/desktop/live/council.rs:3 council::Status
- [tested] src/desktop/live/council.rs:64 council::Status::Ok
- [tested] src/desktop/live/council.rs:77 council::ClaimStatus::Consensus
- [tested] src/desktop/live/council.rs:78 council::ClaimStatus::Majority
- [tested] src/desktop/live/council.rs:79 council::ClaimStatus::Disputed
- [tested] src/desktop/live/council.rs:85 council::Stance::Agree
- [tested] src/desktop/live/council.rs:85 council::Stance::Concede
- [tested] src/desktop/live/council.rs:86 council::Stance::Disagree
- [tested] src/desktop/model.rs:396 council::Budgets
- [tested] src/desktop/model/facade/settings.rs:427 council::Budgets
- [tested] src/desktop/model/facade/settings.rs:427 council::budgets::BudgetError
- [tested] src/desktop/model/facade/settings.rs:428 council::budgets::*
- [tested] src/desktop/model/facade/settings.rs:429 council::Budgets::parse
- [tested] src/desktop/model/facade/settings.rs:580 council::budgets::BudgetError
- [tested] src/desktop/model/facade/usage.rs:373 council::settings::load
- [tested] src/desktop/model/facade/usage.rs:378 council::settings::load
- [tested] src/desktop/model/facade/usage.rs:380 council::settings::save
- [tested] src/desktop/model/facade/usage.rs:383 council::budgets::ARGON_CAP
- [tested] src/desktop/model/facade/usage.rs:383 council::budgets::ASTRA_CAP
- [tested] src/desktop/model/facade/usage.rs:383 council::budgets::FABLE_CAP
- [tested] src/desktop/model/facade/usage.rs:383 council::budgets::ROUNDS
- [tested] src/desktop/model/facade/usage.rs:384 council::Budgets::parse
- [tested] src/desktop/model/facade/usage.rs:395 council::budgets::tokens
- [tested] src/desktop/ux/real/paper.rs:8 council
- [tested] src/desktop/ux/real/paper.rs:569 council::Setup::new

### [tested] desktop → engine

- [tested] src/desktop/model/facade/settings.rs:18 engine::policy::Models
- [tested] src/desktop/model/facade/settings.rs:944 engine::policy::Models
- [tested] src/desktop/model/facade/settings.rs:949 engine::policy::save_global_models
- [tested] src/desktop/ux/real/approvals.rs:6 engine::approvals
- [tested] src/desktop/ux/real/approvals.rs:6 engine::approvals::Origin
- [tested] src/desktop/ux/real/approvals.rs:7 engine::kinds::*
- [tested] src/desktop/ux/real/approvals.rs:122 engine::approvals::Action
- [tested] src/desktop/ux/real/approvals.rs:124 engine::approvals::Action
- [tested] src/desktop/ux/real/approvals.rs:183 engine::approvals::Action
- [tested] src/desktop/ux/real/approvals.rs:187 engine::approvals::digest
- [tested] src/desktop/ux/real/approvals.rs:212 engine::approvals::execute
- [tested] src/desktop/ux/real/approvals.rs:328 engine::approvals::reply
- [tested] src/desktop/ux/real/approvals.rs:336 engine::approvals::Origin::Person
- [tested] src/desktop/ux/real/approvals.rs:343 engine::approvals::execute
- [tested] src/desktop/ux/real/approvals_accept.rs:6 engine::approvals [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:6 engine::approvals::Action [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:6 engine::approvals::Origin [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:7 engine::kinds::* [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:165 engine::approvals::Origin::Model [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:165 engine::approvals::request [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:205 engine::approvals::digest [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:344 engine::approvals::Origin::Model [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:344 engine::approvals::request [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:361 engine::approvals::Origin::Model [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:361 engine::approvals::request [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:391 engine::approvals::Origin::Model [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:391 engine::approvals::request [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:411 engine::approvals::reply [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:419 engine::approvals::Origin::Person [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:435 engine::approvals::execute [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:474 engine::approvals::reply [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:482 engine::approvals::Origin::Person [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:551 engine::approvals::digest [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:613 engine::approvals::reply [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:621 engine::approvals::Origin::Model [test]
- [tested] src/desktop/ux/real/dual_core.rs:5 engine::kinds
- [tested] src/desktop/ux/real/dual_core.rs:5 engine::policy
- [tested] src/desktop/ux/real/dual_core.rs:21 engine::policy::load
- [tested] src/desktop/ux/real/dual_core.rs:28 engine::kinds::DUAL_CORE
- [tested] src/desktop/ux/real/dual_core.rs:41 engine::kinds::PERSON_REQUEST
- [tested] src/desktop/ux/real/dual_core_accept.rs:5 engine::kinds [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:5 engine::policy [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:26 engine::policy::set [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:29 engine::kinds::DUAL_CORE [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:63 engine::policy::set [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:105 engine::kinds::PERSON_REQUEST [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:5 engine::interjections [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:5 engine::interjections::Links [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:221 engine::interjections::submit [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:309 engine::interjections::classify [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:310 engine::interjections::decline [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:333 engine::interjections::classify [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:334 engine::interjections::apply [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:362 engine::interjections::classify [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:363 engine::interjections::decline [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:386 engine::interjections::classify [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:387 engine::interjections::decline [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:395 engine::interjections::submit [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:443 engine::interjections::submit [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:444 engine::interjections::classify [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:445 engine::interjections::decline [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:478 engine::interjections::submit [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:511 engine::interjections::classify [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:512 engine::interjections::apply [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:11 engine::approvals [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:11 engine::approvals::Action [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:11 engine::approvals::Origin [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:12 engine::kinds [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:12 engine::policy [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:62 engine::policy::set [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:65 engine::kinds::DUAL_CORE [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:71 engine::approvals::request [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:79 engine::approvals::Origin::Model [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:318 engine::approvals::request [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:326 engine::approvals::Origin::Model [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:356 engine::kinds::APPROVAL_EXECUTED [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:356 engine::kinds::APPROVAL_EXECUTING [test]

### [tested] desktop → evolve

- [tested] src/desktop/live.rs:9 evolve
- [tested] src/desktop/live.rs:10 evolve::digest
- [tested] src/desktop/live.rs:10 evolve::digest::Digest
- [tested] src/desktop/live.rs:684 evolve::digest::MAX_PROBLEMS
- [tested] src/desktop/live.rs:692 evolve::digest::MAX_PROBLEMS
- [tested] src/desktop/live.rs:705 evolve::digest::render
- [tested] src/desktop/live.rs:710 evolve::list_runs
- [tested] src/desktop/live.rs:711 evolve::digest::verdicts
- [tested] src/desktop/live.rs:795 evolve::Inputs
- [tested] src/desktop/live.rs:795 evolve::StartOutcome
- [tested] src/desktop/live.rs:905 evolve::start
- [tested] src/desktop/live.rs:1629 evolve::Inputs
- [tested] src/desktop/live.rs:1635 evolve::Inputs
- [tested] src/desktop/live.rs:1639 evolve::DEFAULT_SINCE_DAYS
- [tested] src/desktop/live.rs:1648 evolve::preview
- [tested] src/desktop/live.rs:1650 evolve::repo::remembered
- [tested] src/desktop/live.rs:1680 evolve::StartOutcome::NoOp
- [tested] src/desktop/live.rs:1683 evolve::StartOutcome::Ran
- [tested] src/desktop/live.rs:1688 evolve::preview
- [tested] src/desktop/model.rs:217 evolve::digest::Verdict

### [tested] desktop → goal

- [tested] src/desktop/research/adapter/actions.rs:21 goal::find_active
- [tested] src/desktop/ux/real/approvals.rs:76 goal::Goal
- [tested] src/desktop/ux/real/approvals_accept.rs:156 goal::open [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:14 goal::open [test]
- [tested] src/desktop/ux/real/foundation_accept.rs:82 goal::open [test]
- [tested] src/desktop/ux/real/interjections.rs:331 goal::load
- [tested] src/desktop/ux/real/interjections.rs:369 goal::load
- [tested] src/desktop/ux/real/interjections_accept.rs:239 goal::open [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:373 goal::load [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:431 goal::load [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:485 goal::Batch [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:490 goal::set_status_with_batch [test]
- [tested] src/desktop/ux/real/mod.rs:40 goal::load
- [tested] src/desktop/ux/real/paper.rs:383 goal::load
- [tested] src/desktop/ux/real/paper_accept.rs:30 goal::open [test]
- [tested] src/desktop/ux/real/paper_accept.rs:574 goal::open [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:31 goal::open [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:32 goal::open [test]

### [tested] desktop → graph

- [tested] src/desktop/live.rs:166 graph::desktop::GraphRef
- [tested] src/desktop/live.rs:855 graph::desktop::GraphRef
- [tested] src/desktop/live.rs:2211 graph::desktop::module_refs
- [tested] src/desktop/live.rs:2550 graph::desktop::memory_refs
- [tested] src/desktop/model.rs:352 graph::desktop::GraphRef
- [tested] src/desktop/model.rs:521 graph::desktop::GraphRef

### [tested] desktop → host

- [tested] src/desktop/live.rs:12 host::Event
- [tested] src/desktop/live.rs:1867 host::Event::Started
- [tested] src/desktop/live.rs:1870 host::Event::Text
- [tested] src/desktop/live.rs:1871 host::Event::ToolUse
- [tested] src/desktop/live.rs:1875 host::Event::ToolResult
- [tested] src/desktop/live.rs:1879 host::Event::Result
- [tested] src/desktop/live.rs:1883 host::Event::Waiting
- [tested] src/desktop/live.rs:1886 host::Event::DiskPaused
- [tested] src/desktop/live.rs:1889 host::Event::Exited
- [tested] src/desktop/live.rs:1892 host::Event::Failed
- [tested] src/desktop/live.rs:1908 host::Event::RateLimit
- [tested] src/desktop/live.rs:1926 host::Event::Started
- [tested] src/desktop/live.rs:1945 host::Event::Started
- [tested] src/desktop/live.rs:1951 host::Event::Text
- [tested] src/desktop/live.rs:1952 host::Event::ToolUse
- [tested] src/desktop/live.rs:1956 host::Event::ToolResult
- [tested] src/desktop/live.rs:1957 host::Event::Result
- [tested] src/desktop/live.rs:1966 host::Event::Result
- [tested] src/desktop/live.rs:1973 host::Event::Waiting
- [tested] src/desktop/live.rs:1981 host::Event::RateLimit
- [tested] src/desktop/live.rs:1982 host::Event::DiskPaused
- [tested] src/desktop/live.rs:1988 host::Event::Exited
- [tested] src/desktop/live.rs:2001 host::Event::Failed

### [tested] desktop → memory

- [tested] src/desktop/live.rs:13 memory::Memory
- [tested] src/desktop/live.rs:13 memory::MemoryPriorRow
- [tested] src/desktop/live.rs:1568 memory::Memory::open
- [tested] src/desktop/live.rs:1579 memory::Memory::open
- [tested] src/desktop/live.rs:1615 memory::Memory::open
- [tested] src/desktop/live.rs:2543 memory::Memory::open
- [tested] src/desktop/memory.rs:1031 memory::Memory::open [test]

### [tested] desktop → modes

- [tested] src/desktop/ux/real/modes.rs:9 modes
- [tested] src/desktop/ux/real/modes.rs:10 modes::chat::Chat
- [tested] src/desktop/ux/real/modes.rs:10 modes::chat::ChatOptions
- [tested] src/desktop/ux/real/modes.rs:11 modes::context
- [tested] src/desktop/ux/real/modes.rs:12 modes::launch::LaunchKind
- [tested] src/desktop/ux/real/modes.rs:12 modes::launch::LaunchRequest
- [tested] src/desktop/ux/real/modes.rs:12 modes::launch::Launcher
- [tested] src/desktop/ux/real/modes.rs:14 modes::plaza
- [tested] src/desktop/ux/real/modes.rs:14 modes::plaza::access
- [tested] src/desktop/ux/real/modes.rs:15 modes::plaza::pins
- [tested] src/desktop/ux/real/modes.rs:15 modes::plaza::pins::ConclusionSink
- [tested] src/desktop/ux/real/modes.rs:15 modes::plaza::pins::PinKind
- [tested] src/desktop/ux/real/modes.rs:16 modes::plaza::router::Pick
- [tested] src/desktop/ux/real/modes.rs:16 modes::plaza::router::Router
- [tested] src/desktop/ux/real/modes.rs:18 modes::promotion
- [tested] src/desktop/ux/real/modes.rs:19 modes::providers::Member
- [tested] src/desktop/ux/real/modes.rs:19 modes::providers::Provider
- [tested] src/desktop/ux/real/modes.rs:20 modes::quick::Brief
- [tested] src/desktop/ux/real/modes.rs:20 modes::quick::QuickConfig
- [tested] src/desktop/ux/real/modes.rs:20 modes::quick::QuickLauncher
- [tested] src/desktop/ux/real/modes.rs:21 modes::readonly::ReadOnly
- [tested] src/desktop/ux/real/modes.rs:22 modes::runs
- [tested] src/desktop/ux/real/modes.rs:23 modes::store::Transcript
- [tested] src/desktop/ux/real/modes.rs:24 modes::Mode
- [tested] src/desktop/ux/real/modes.rs:24 modes::Snapshot
- [tested] src/desktop/ux/real/modes.rs:39 modes::providers::Member::Opus
- [tested] src/desktop/ux/real/modes.rs:40 modes::providers::Member::Astra
- [tested] src/desktop/ux/real/modes.rs:41 modes::providers::Member::Fable
- [tested] src/desktop/ux/real/modes.rs:42 modes::providers::Member::Argon
- [tested] src/desktop/ux/real/modes.rs:47 modes::providers::Member::Opus
- [tested] src/desktop/ux/real/modes.rs:48 modes::providers::Member::Astra
- [tested] src/desktop/ux/real/modes.rs:49 modes::providers::Member::Fable
- [tested] src/desktop/ux/real/modes.rs:50 modes::providers::Member::Argon
- [tested] src/desktop/ux/real/modes.rs:57 modes::providers::Member::parse
- [tested] src/desktop/ux/real/modes.rs:66 modes::launch::Launched
- [tested] src/desktop/ux/real/modes.rs:67 modes::runs::load_session
- [tested] src/desktop/ux/real/modes.rs:70 modes::quick::QuickConfig::from_env
- [tested] src/desktop/ux/real/modes.rs:78 modes::plaza::pins::Pin
- [tested] src/desktop/ux/real/modes.rs:170 modes::runs::load_session
- [tested] src/desktop/ux/real/modes.rs:208 modes::chat::Chat::open
- [tested] src/desktop/ux/real/modes.rs:208 modes::chat::ChatOptions::default
- [tested] src/desktop/ux/real/modes.rs:213 modes::plaza::Room
- [tested] src/desktop/ux/real/modes.rs:216 modes::plaza::access::Budgets
- [tested] src/desktop/ux/real/modes.rs:217 modes::providers::Member::ALL
- [tested] src/desktop/ux/real/modes.rs:222 modes::plaza::access::Budget
- [tested] src/desktop/ux/real/modes.rs:230 modes::plaza::open
- [tested] src/desktop/ux/real/modes.rs:232 modes::plaza::resume
- [tested] src/desktop/ux/real/modes.rs:235 modes::runs::load_session
- [tested] src/desktop/ux/real/modes.rs:238 modes::readonly::ReadOnly::new
- [tested] src/desktop/ux/real/modes.rs:241 modes::store::Transcript::open
- [tested] src/desktop/ux/real/modes.rs:259 modes::store::Transcript::open
- [tested] src/desktop/ux/real/modes.rs:265 modes::context::DEFAULT_CONTEXT_BYTES
- [tested] src/desktop/ux/real/modes.rs:265 modes::context::bounded
- [tested] src/desktop/ux/real/modes.rs:274 modes::chat::Chat::resume
- [tested] src/desktop/ux/real/modes.rs:274 modes::chat::ChatOptions::default
- [tested] src/desktop/ux/real/modes.rs:281 modes::plaza::resume
- [tested] src/desktop/ux/real/modes.rs:293 modes::runs::load_run
- [tested] src/desktop/ux/real/modes.rs:296 modes::runs::load_session
- [tested] src/desktop/ux/real/modes.rs:297 modes::store::Transcript::open
- [tested] src/desktop/ux/real/modes.rs:298 modes::promotion::promote
- [tested] src/desktop/ux/real/modes.rs:302 modes::launch::LaunchKind::Wish
- [tested] src/desktop/ux/real/modes.rs:336 modes::chat::Chat::resume
- [tested] src/desktop/ux/real/modes.rs:336 modes::chat::ChatOptions::default
- [tested] src/desktop/ux/real/modes.rs:354 modes::runs::create_session
- [tested] src/desktop/ux/real/modes.rs:355 modes::Mode::Chat
- [tested] src/desktop/ux/real/modes.rs:355 modes::runs::start_run
- [tested] src/desktop/ux/real/modes.rs:356 modes::store::Transcript::open
- [tested] src/desktop/ux/real/modes.rs:371 modes::Message
- [tested] src/desktop/ux/real/modes.rs:403 modes::launch::LaunchKind::Quick
- [tested] src/desktop/ux/real/modes.rs:449 modes::store::Transcript::open
- [tested] src/desktop/ux/real/modes.rs:462 modes::plaza::protocol::mentions
- [tested] src/desktop/ux/real/modes.rs:478 modes::plaza::protocol::mentions
- [tested] src/desktop/ux/real/modes.rs:490 modes::providers::Member::ALL
- [tested] src/desktop/ux/real/modes.rs:518 modes::providers::Member::ALL
- [tested] src/desktop/ux/real/modes.rs:524 modes::providers::Member::ALL
- [tested] src/desktop/ux/real/modes.rs:536 modes::plaza::access::load
- [tested] src/desktop/ux/real/modes.rs:537 modes::plaza::access::spend
- [tested] src/desktop/ux/real/modes.rs:538 modes::providers::Member::ALL
- [tested] src/desktop/ux/real/modes.rs:549 modes::store::Transcript::open
- [tested] src/desktop/ux/real/modes.rs:573 modes::plaza::pins::pins
- [tested] src/desktop/ux/real/modes.rs:585 modes::plaza::pins::pin
- [tested] src/desktop/ux/real/modes.rs:589 modes::plaza::pins::PinKind::Decision
- [tested] src/desktop/ux/real/modes_accept.rs:7 modes::launch::LaunchRequest [test]
- [tested] src/desktop/ux/real/modes_accept.rs:7 modes::launch::Launched [test]
- [tested] src/desktop/ux/real/modes_accept.rs:7 modes::launch::Launcher [test]
- [tested] src/desktop/ux/real/modes_accept.rs:7 modes::launch::start_child [test]
- [tested] src/desktop/ux/real/modes_accept.rs:8 modes::plaza::router::Pick [test]
- [tested] src/desktop/ux/real/modes_accept.rs:8 modes::plaza::router::Router [test]
- [tested] src/desktop/ux/real/modes_accept.rs:8 modes::plaza::router::Routing [test]
- [tested] src/desktop/ux/real/modes_accept.rs:9 modes::providers::Ask [test]
- [tested] src/desktop/ux/real/modes_accept.rs:9 modes::providers::Member [test]
- [tested] src/desktop/ux/real/modes_accept.rs:9 modes::providers::Provider [test]
- [tested] src/desktop/ux/real/modes_accept.rs:9 modes::providers::Reply [test]
- [tested] src/desktop/ux/real/modes_accept.rs:10 modes::Mode [test]
- [tested] src/desktop/ux/real/modes_accept.rs:43 modes::providers::Member::Astra [test]
- [tested] src/desktop/ux/real/modes_accept.rs:297 modes::runs::session_runs [test]
- [tested] src/desktop/ux/real/modes_accept.rs:298 modes::Mode::Quick [test]
- [tested] src/desktop/ux/real/modes_accept.rs:299 modes::Mode::Wish [test]
- [tested] src/desktop/ux/real/modes_accept.rs:345 modes::runs::create_session [test]
- [tested] src/desktop/ux/real/modes_accept.rs:347 modes::Mode::Chat [test]
- [tested] src/desktop/ux/real/modes_accept.rs:347 modes::runs::start_run [test]
- [tested] src/desktop/ux/real/modes_accept.rs:349 modes::launch::LaunchKind::Quick [test]
- [tested] src/desktop/ux/real/modes_accept.rs:360 modes::runs::session_runs [test]
- [tested] src/desktop/ux/real/modes_accept.rs:363 modes::Mode::Quick [test]
- [tested] src/desktop/ux/real/wiring.rs:19 modes::runners::ModelProvider
- [tested] src/desktop/ux/real/wiring.rs:19 modes::runners::ModelRouter
- [tested] src/desktop/ux/real/wiring.rs:60 modes::runners::ModelProvider::new
- [tested] src/desktop/ux/real/wiring.rs:61 modes::runners::ModelRouter::new

### [tested] desktop → orch

- [tested] src/desktop/live/activity.rs:12 orch::events
- [tested] src/desktop/live/activity.rs:12 orch::events::Event
- [tested] src/desktop/live/activity.rs:27 orch::events::read_events
- [tested] src/desktop/live/board.rs:40 orch::digest
- [tested] src/desktop/live/events.rs:7 orch::events::Event
- [tested] src/desktop/live/feed.rs:8 orch::events::Event
- [tested] src/desktop/ux/real/approvals.rs:8 orch::events::Event
- [tested] src/desktop/ux/real/approvals.rs:8 orch::events::append_event
- [tested] src/desktop/ux/real/approvals.rs:8 orch::events::read_events
- [tested] src/desktop/ux/real/approvals.rs:9 orch::store::is_wish_id
- [tested] src/desktop/ux/real/approvals.rs:9 orch::store::wish_of_store
- [tested] src/desktop/ux/real/approvals.rs:9 orch::store::wish_stores
- [tested] src/desktop/ux/real/approvals_accept.rs:8 orch::events::read_events [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:163 orch::store_for_goal [test]
- [tested] src/desktop/ux/real/approvals_accept.rs:451 orch::events::append_event [test]
- [tested] src/desktop/ux/real/dual_core.rs:6 orch::events
- [tested] src/desktop/ux/real/dual_core.rs:25 orch::events::read_events
- [tested] src/desktop/ux/real/dual_core_accept.rs:6 orch::events [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:21 orch::store_for_goal [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:29 orch::events::append_event [test]
- [tested] src/desktop/ux/real/dual_core_accept.rs:105 orch::events::append_event [test]
- [tested] src/desktop/ux/real/foundation_accept.rs:91 orch::store_for_goal [test]
- [tested] src/desktop/ux/real/interjections.rs:5 orch::events
- [tested] src/desktop/ux/real/interjections.rs:5 orch::events::Event
- [tested] src/desktop/ux/real/interjections.rs:170 orch::events::read_events
- [tested] src/desktop/ux/real/interjections.rs:237 orch::lock_store
- [tested] src/desktop/ux/real/interjections.rs:271 orch::lock_store
- [tested] src/desktop/ux/real/interjections.rs:297 orch::lock_store
- [tested] src/desktop/ux/real/interjections.rs:371 orch::read_units
- [tested] src/desktop/ux/real/mod.rs:42 orch::store_for_goal
- [tested] src/desktop/ux/real/paper_accept.rs:37 orch::store_for_goal [test]
- [tested] src/desktop/ux/real/paper_accept.rs:581 orch::store_for_goal [test]
- [tested] src/desktop/ux/real/unit_actions.rs:6 orch
- [tested] src/desktop/ux/real/unit_actions.rs:6 orch::Evidence
- [tested] src/desktop/ux/real/unit_actions.rs:50 orch::Unit
- [tested] src/desktop/ux/real/unit_actions.rs:51 orch::read_units
- [tested] src/desktop/ux/real/unit_actions.rs:63 orch::Output
- [tested] src/desktop/ux/real/unit_actions.rs:76 orch::Output
- [tested] src/desktop/ux/real/unit_actions.rs:78 orch::run
- [tested] src/desktop/ux/real/unit_actions.rs:99 orch::CARRIED_MARK
- [tested] src/desktop/ux/real/unit_actions.rs:101 orch::review_verdict_path
- [tested] src/desktop/ux/real/unit_actions.rs:103 orch::parse_verdict
- [tested] src/desktop/ux/real/unit_actions.rs:106 orch::read_verdict
- [tested] src/desktop/ux/real/unit_actions.rs:168 orch::Unit
- [tested] src/desktop/ux/real/unit_actions.rs:169 orch::read_claims
- [tested] src/desktop/ux/real/unit_actions.rs:178 orch::read_units
- [tested] src/desktop/ux/real/unit_actions.rs:214 orch::evidence
- [tested] src/desktop/ux/real/unit_actions.rs:221 orch::read_verdict
- [tested] src/desktop/ux/real/unit_actions.rs:227 orch::CARRIED_MARK
- [tested] src/desktop/ux/real/unit_actions.rs:231 orch::review_verdict_path
- [tested] src/desktop/ux/real/unit_actions.rs:231 orch::verdict_path
- [tested] src/desktop/ux/real/unit_actions.rs:241 orch::waivers
- [tested] src/desktop/ux/real/unit_actions.rs:272 orch::evidence
- [tested] src/desktop/ux/real/unit_actions_accept.rs:5 orch [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:5 orch::Evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:15 orch::Output [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:17 orch::run [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:38 orch::store_for_goal [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:67 orch::verdict_path [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:70 orch::append_evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:71 orch::append_evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:115 orch::read_units [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:175 orch::evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:175 orch::waivers [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:183 orch::evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:212 orch::append_evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:216 orch::evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:235 orch::read_units [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:243 orch::read_units [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:266 orch::review_verdict_path [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:267 orch::append_evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:278 orch::append_evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:283 orch::evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:291 orch::append_evidence [test]
- [tested] src/desktop/ux/real/unit_actions_accept.rs:294 orch::evidence [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:14 orch [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:39 orch::store_for_goal [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:63 orch::events::append_event [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:103 orch::run [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:188 orch::read_units [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:355 orch::events::read_events [test]

### [tested] desktop → paper

- [tested] src/desktop/ux/real/paper.rs:11 paper
- [tested] src/desktop/ux/real/paper.rs:12 paper::cache::FetchMode
- [tested] src/desktop/ux/real/paper.rs:13 paper::http::CurlTransport
- [tested] src/desktop/ux/real/paper.rs:13 paper::http::HttpRequest
- [tested] src/desktop/ux/real/paper.rs:13 paper::http::HttpResponse
- [tested] src/desktop/ux/real/paper.rs:13 paper::http::Transport
- [tested] src/desktop/ux/real/paper.rs:14 paper::models
- [tested] src/desktop/ux/real/paper.rs:14 paper::models::PassModels
- [tested] src/desktop/ux/real/paper.rs:15 paper::service::PaperSession
- [tested] src/desktop/ux/real/paper.rs:15 paper::service::PaperStatus
- [tested] src/desktop/ux/real/paper.rs:16 paper::SpendEstimate
- [tested] src/desktop/ux/real/paper.rs:16 paper::Step
- [tested] src/desktop/ux/real/paper.rs:16 paper::state
- [tested] src/desktop/ux/real/paper.rs:48 paper::Quartile
- [tested] src/desktop/ux/real/paper.rs:49 paper::QuartileScheme
- [tested] src/desktop/ux/real/paper.rs:51 paper::AccessWanted
- [tested] src/desktop/ux/real/paper.rs:57 paper::Money
- [tested] src/desktop/ux/real/paper.rs:58 paper::Money
- [tested] src/desktop/ux/real/paper.rs:65 paper::Money
- [tested] src/desktop/ux/real/paper.rs:73 paper::Requirements
- [tested] src/desktop/ux/real/paper.rs:74 paper::Requirements
- [tested] src/desktop/ux/real/paper.rs:88 paper::Requirements
- [tested] src/desktop/ux/real/paper.rs:123 paper::SourceKind
- [tested] src/desktop/ux/real/paper.rs:125 paper::SourceKind::Openalex
- [tested] src/desktop/ux/real/paper.rs:126 paper::SourceKind::Sjr
- [tested] src/desktop/ux/real/paper.rs:127 paper::SourceKind::Doaj
- [tested] src/desktop/ux/real/paper.rs:128 paper::SourceKind::Crossref
- [tested] src/desktop/ux/real/paper.rs:129 paper::SourceKind::JcrImport
- [tested] src/desktop/ux/real/paper.rs:130 paper::SourceKind::OfficialPage
- [tested] src/desktop/ux/real/paper.rs:131 paper::SourceKind::Program
- [tested] src/desktop/ux/real/paper.rs:132 paper::SourceKind::Dataset
- [tested] src/desktop/ux/real/paper.rs:133 paper::SourceKind::Person
- [tested] src/desktop/ux/real/paper.rs:139 paper::Known
- [tested] src/desktop/ux/real/paper.rs:143 paper::Known::Known
- [tested] src/desktop/ux/real/paper.rs:149 paper::Known::Unknown
- [tested] src/desktop/ux/real/paper.rs:157 paper::JournalRecord
- [tested] src/desktop/ux/real/paper.rs:164 paper::Access::OpenAccess
- [tested] src/desktop/ux/real/paper.rs:165 paper::Access::Hybrid
- [tested] src/desktop/ux/real/paper.rs:166 paper::Access::Subscription
- [tested] src/desktop/ux/real/paper.rs:171 paper::Apc::NoFee
- [tested] src/desktop/ux/real/paper.rs:172 paper::Apc::Fee
- [tested] src/desktop/ux/real/paper.rs:201 paper::Shortlist
- [tested] src/desktop/ux/real/paper.rs:202 paper::Shortlist
- [tested] src/desktop/ux/real/paper.rs:207 paper::Bucket::Passes
- [tested] src/desktop/ux/real/paper.rs:208 paper::Bucket::NeedsCheck
- [tested] src/desktop/ux/real/paper.rs:335 paper::http::CurlTransport::from_env
- [tested] src/desktop/ux/real/paper.rs:361 paper::paper_dir
- [tested] src/desktop/ux/real/paper.rs:389 paper::service::PaperSession::open
- [tested] src/desktop/ux/real/paper.rs:399 paper::state::load
- [tested] src/desktop/ux/real/paper.rs:403 paper::readiness::journal_path
- [tested] src/desktop/ux/real/paper.rs:406 paper::Step::Journal
- [tested] src/desktop/ux/real/paper.rs:406 paper::state::current
- [tested] src/desktop/ux/real/paper.rs:408 paper::Step::Shortlist
- [tested] src/desktop/ux/real/paper.rs:410 paper::Step::Journal
- [tested] src/desktop/ux/real/paper.rs:426 paper::budget::estimate
- [tested] src/desktop/ux/real/paper.rs:428 paper::models::estimate_models
- [tested] src/desktop/ux/real/paper.rs:429 paper::models::load
- [tested] src/desktop/ux/real/paper.rs:480 paper::readiness::pdf_path
- [tested] src/desktop/ux/real/paper.rs:491 paper::evidence::load
- [tested] src/desktop/ux/real/paper.rs:494 paper::models::load
- [tested] src/desktop/ux/real/paper.rs:501 paper::models::save
- [tested] src/desktop/ux/real/paper.rs:527 paper::cache::FetchMode::Online
- [tested] src/desktop/ux/real/paper.rs:548 paper::budget::estimate
- [tested] src/desktop/ux/real/paper.rs:550 paper::models::estimate_models
- [tested] src/desktop/ux/real/paper.rs:551 paper::models::load
- [tested] src/desktop/ux/real/paper.rs:601 paper::figures::pages::check_pdf
- [tested] src/desktop/ux/real/paper_accept.rs:8 paper [test]
- [tested] src/desktop/ux/real/paper_accept.rs:8 paper::Chooser [test]
- [tested] src/desktop/ux/real/paper_accept.rs:8 paper::JournalChoice [test]
- [tested] src/desktop/ux/real/paper_accept.rs:8 paper::JournalRecord [test]
- [tested] src/desktop/ux/real/paper_accept.rs:8 paper::journals::matching [test]
- [tested] src/desktop/ux/real/paper_accept.rs:8 paper::service::PaperStatus [test]
- [tested] src/desktop/ux/real/paper_accept.rs:9 paper::Requirements [test]
- [tested] src/desktop/ux/real/paper_accept.rs:9 paper::Shortlist [test]
- [tested] src/desktop/ux/real/paper_accept.rs:9 paper::Step [test]
- [tested] src/desktop/ux/real/paper_accept.rs:48 paper::paper_dir [test]
- [tested] src/desktop/ux/real/paper_accept.rs:55 paper::Step::Shortlist [test]
- [tested] src/desktop/ux/real/paper_accept.rs:55 paper::readiness::record_gate [test]
- [tested] src/desktop/ux/real/paper_accept.rs:60 paper::readiness::record_journal [test]
- [tested] src/desktop/ux/real/paper_accept.rs:65 paper::Chooser::Person [test]
- [tested] src/desktop/ux/real/paper_accept.rs:72 paper::readiness::pdf_path [test]
- [tested] src/desktop/ux/real/paper_accept.rs:95 paper::journals::matching::rank [test]
- [tested] src/desktop/ux/real/paper_accept.rs:175 paper::readiness::journal_path [test]
- [tested] src/desktop/ux/real/paper_accept.rs:236 paper::models::PassModels [test]
- [tested] src/desktop/ux/real/paper_accept.rs:269 paper::models::PassModels::default [test]
- [tested] src/desktop/ux/real/paper_accept.rs:554 paper::SpendEstimate [test]
- [tested] src/desktop/ux/real/paper_accept.rs:571 paper::EvidenceBundle [test]
- [tested] src/desktop/ux/real/paper_accept.rs:571 paper::evidence [test]
- [tested] src/desktop/ux/real/paper_accept.rs:593 paper::evidence::save [test]

### [tested] desktop → research_workspace

- [tested] src/desktop/research/accept.rs:192 research_workspace::dataset::DataLayer::Extracted [test]
- [tested] src/desktop/research/actions_accept.rs:80 research_workspace::annotations::CorrectionDraft [test]
- [tested] src/desktop/research/actions_accept.rs:81 research_workspace::annotations::CorrectionDraft [test]
- [tested] src/desktop/research/actions_accept.rs:96 research_workspace::annotations::AnnotationStore::open [test]
- [tested] src/desktop/research/actions_accept.rs:104 research_workspace::annotations::Reverify [test]
- [tested] src/desktop/research/actions_accept.rs:104 research_workspace::annotations::SnapshotEntry [test]
- [tested] src/desktop/research/actions_accept.rs:104 research_workspace::annotations::register_snapshot [test]
- [tested] src/desktop/research/actions_accept.rs:148 research_workspace::annotations::Reverify::Pending [test]
- [tested] src/desktop/research/actions_accept.rs:160 research_workspace::annotations::Reverify::Passed [test]
- [tested] src/desktop/research/actions_accept.rs:161 research_workspace::annotations::Reverify::Failed [test]
- [tested] src/desktop/research/actions_accept.rs:251 research_workspace::annotations::Verdict [test]
- [tested] src/desktop/research/actions_accept.rs:251 research_workspace::read::hash_file [test]
- [tested] src/desktop/research/actions_accept.rs:276 research_workspace::annotations::Verdict::Confirm [test]
- [tested] src/desktop/research/adapter.rs:14 research_workspace::pdf::PdfiumProcess
- [tested] src/desktop/research/adapter.rs:15 research_workspace::seams::PageRenderer
- [tested] src/desktop/research/adapter.rs:15 research_workspace::seams::SnapshotConsumer
- [tested] src/desktop/research/adapter.rs:15 research_workspace::seams::VaultActions
- [tested] src/desktop/research/adapter.rs:36 research_workspace::pdf::PdfiumProcess::from_env
- [tested] src/desktop/research/adapter.rs:40 research_workspace::paper_handoff::PaperHandoff::production
- [tested] src/desktop/research/adapter.rs:539 research_workspace
- [tested] src/desktop/research/adapter.rs:540 research_workspace::dataset::DataLayer
- [tested] src/desktop/research/adapter.rs:541 research_workspace::evidence
- [tested] src/desktop/research/adapter.rs:542 research_workspace::funnel
- [tested] src/desktop/research/adapter.rs:542 research_workspace::funnel::Node
- [tested] src/desktop/research/adapter.rs:543 research_workspace::index::Index
- [tested] src/desktop/research/adapter.rs:543 research_workspace::index::Op
- [tested] src/desktop/research/adapter.rs:544 research_workspace::manifest::LocateOptions
- [tested] src/desktop/research/adapter.rs:544 research_workspace::manifest::locate
- [tested] src/desktop/research/adapter.rs:545 research_workspace::read::Limits
- [tested] src/desktop/research/adapter.rs:546 research_workspace::session::ResearchRef
- [tested] src/desktop/research/adapter.rs:546 research_workspace::session::SessionPrefs
- [tested] src/desktop/research/adapter.rs:547 research_workspace::stages
- [tested] src/desktop/research/adapter.rs:573 research_workspace::session::SessionPrefs::default
- [tested] src/desktop/research/adapter.rs:684 research_workspace::manifest::ManifestSource::File
- [tested] src/desktop/research/adapter.rs:685 research_workspace::manifest::ManifestSource::Adapter
- [tested] src/desktop/research/adapter.rs:703 research_workspace::manifest::Role::Measurements
- [tested] src/desktop/research/adapter.rs:706 research_workspace::read::Limits::default
- [tested] src/desktop/research/adapter.rs:706 research_workspace::read::read_first_rows
- [tested] src/desktop/research/adapter.rs:718 research_workspace::index::Index::build
- [tested] src/desktop/research/adapter.rs:718 research_workspace::read::Limits::default
- [tested] src/desktop/research/adapter.rs:756 research_workspace::session::remember
- [tested] src/desktop/research/adapter.rs:772 research_workspace::stages::research_map
- [tested] src/desktop/research/adapter.rs:816 research_workspace::annotations::AnnotationStore::open
- [tested] src/desktop/research/adapter.rs:839 research_workspace::annotations::Verdict::Confirm
- [tested] src/desktop/research/adapter.rs:841 research_workspace::annotations::Verdict::Dispute
- [tested] src/desktop/research/adapter.rs:848 research_workspace::annotations::CorrectionDraft
- [tested] src/desktop/research/adapter.rs:872 research_workspace::annotations::Reverify::Pending
- [tested] src/desktop/research/adapter.rs:873 research_workspace::annotations::Reverify::Passed
- [tested] src/desktop/research/adapter.rs:874 research_workspace::annotations::Reverify::Failed
- [tested] src/desktop/research/adapter.rs:938 research_workspace::repro::guard
- [tested] src/desktop/research/adapter.rs:952 research_workspace::funnel::sample
- [tested] src/desktop/research/adapter.rs:954 research_workspace::funnel::Node::Total
- [tested] src/desktop/research/adapter.rs:954 research_workspace::funnel::Node::from_key
- [tested] src/desktop/research/adapter.rs:977 research_workspace::annotations::AnnotationStore::open
- [tested] src/desktop/research/adapter.rs:991 research_workspace::annotations::CorrectionDraft
- [tested] src/desktop/research/adapter.rs:1142 research_workspace::evidence::resolve
- [tested] src/desktop/research/adapter.rs:1142 research_workspace::read::Limits::default
- [tested] src/desktop/research/adapter.rs:1143 research_workspace::evidence::Target::PdfPage
- [tested] src/desktop/research/adapter.rs:1160 research_workspace::pdf::PageCache::open
- [tested] src/desktop/research/adapter.rs:1164 research_workspace::pdf::page_image
- [tested] src/desktop/research/adapter.rs:1168 research_workspace::evidence::Locator::PdfPage
- [tested] src/desktop/research/adapter.rs:1197 research_workspace::evidence::Target::PdfPage
- [tested] src/desktop/research/adapter.rs:1207 research_workspace::evidence::Target::RawField
- [tested] src/desktop/research/adapter.rs:1302 research_workspace::session::TabView
- [tested] src/desktop/research/adapter.rs:1303 research_workspace::session::TabView
- [tested] src/desktop/research/adapter.rs:1310 research_workspace::index::Filter
- [tested] src/desktop/research/adapter.rs:1313 research_workspace::index::Op::Eq
- [tested] src/desktop/research/adapter.rs:1314 research_workspace::index::Op::Contains
- [tested] src/desktop/research/adapter.rs:1315 research_workspace::index::Op::In
- [tested] src/desktop/research/adapter.rs:1316 research_workspace::index::Op::Empty
- [tested] src/desktop/research/adapter.rs:1317 research_workspace::index::Op::NotEmpty
- [tested] src/desktop/research/adapter.rs:1323 research_workspace::index::Filter
- [tested] src/desktop/research/adapter.rs:1324 research_workspace::session::TabView
- [tested] src/desktop/research/adapter.rs:1331 research_workspace::session::TabView
- [tested] src/desktop/research/adapter.rs:1342 research_workspace::index::Op::Eq
- [tested] src/desktop/research/adapter.rs:1343 research_workspace::index::Op::Contains
- [tested] src/desktop/research/adapter.rs:1344 research_workspace::index::Op::In
- [tested] src/desktop/research/adapter.rs:1345 research_workspace::index::Op::Empty
- [tested] src/desktop/research/adapter.rs:1346 research_workspace::index::Op::NotEmpty
- [tested] src/desktop/research/adapter.rs:1352 research_workspace::funnel::Funnel
- [tested] src/desktop/research/adapter.rs:1394 research_workspace::stages::research_map
- [tested] src/desktop/research/adapter.rs:1395 research_workspace::funnel::funnel
- [tested] src/desktop/research/adapter.rs:1420 research_workspace::stages::StageState::Done
- [tested] src/desktop/research/adapter.rs:1476 research_workspace::manifest::Role::Measurements
- [tested] src/desktop/research/adapter.rs:1477 research_workspace::manifest::Role::RawMeasurements
- [tested] src/desktop/research/adapter.rs:1479 research_workspace::manifest::Role::Evidence
- [tested] src/desktop/research/adapter.rs:1502 research_workspace::funnel::funnel
- [tested] src/desktop/research/adapter.rs:1506 research_workspace::funnel::Node::from_key
- [tested] src/desktop/research/adapter.rs:1507 research_workspace::funnel::Node::Total
- [tested] src/desktop/research/adapter.rs:1508 research_workspace::funnel::rows
- [tested] src/desktop/research/adapter.rs:1521 research_workspace::funnel::Decision::Included
- [tested] src/desktop/research/adapter.rs:1522 research_workspace::funnel::Decision::Excluded
- [tested] src/desktop/research/adapter.rs:1523 research_workspace::funnel::Decision::Pending
- [tested] src/desktop/research/adapter.rs:1524 research_workspace::funnel::Decision::Failed
- [tested] src/desktop/research/adapter.rs:1525 research_workspace::funnel::Decision::Duplicate
- [tested] src/desktop/research/adapter.rs:1526 research_workspace::funnel::Decision::Unprocessed
- [tested] src/desktop/research/adapter.rs:1540 research_workspace::funnel::sample
- [tested] src/desktop/research/adapter.rs:1552 research_workspace::evidence::Layer::Raw
- [tested] src/desktop/research/adapter.rs:1554 research_workspace::evidence::Layer::Literature
- [tested] src/desktop/research/adapter.rs:1556 research_workspace::evidence::entities
- [tested] src/desktop/research/adapter.rs:1567 research_workspace::evidence::group
- [tested] src/desktop/research/adapter.rs:1602 research_workspace::evidence::item
- [tested] src/desktop/research/adapter.rs:1625 research_workspace::manifest::Capability::PdfPages
- [tested] src/desktop/research/adapter.rs:1634 research_workspace::dataset::DataLayer::Raw
- [tested] src/desktop/research/adapter.rs:1636 research_workspace::dataset::DataLayer::Extracted
- [tested] src/desktop/research/adapter.rs:1659 research_workspace::dataset::DataLayer::Raw
- [tested] src/desktop/research/adapter.rs:1708 research_workspace::read::Row
- [tested] src/desktop/research/adapter.rs:1804 research_workspace::index::Filter
- [tested] src/desktop/research/adapter.rs:1805 research_workspace::dataset::evidence_filter
- [tested] src/desktop/research/adapter.rs:1814 research_workspace::stages::ResearchMap
- [tested] src/desktop/research/adapter.rs:1840 research_workspace::session::load
- [tested] src/desktop/research/adapter.rs:1843 research_workspace::session::save
- [tested] src/desktop/research/adapter.rs:1846 research_workspace::session::load
- [tested] src/desktop/research/adapter.rs:1849 research_workspace::session::save
- [tested] src/desktop/research/adapter.rs:1904 research_workspace::session::ViewState
- [tested] src/desktop/research/adapter.rs:1919 research_workspace::session::remember
- [tested] src/desktop/research/adapter.rs:1924 research_workspace::stages::StageState
- [tested] src/desktop/research/adapter.rs:1927 research_workspace::stages::blocker
- [tested] src/desktop/research/adapter.rs:1935 research_workspace::stages::StageState::NotStarted
- [tested] src/desktop/research/adapter.rs:1936 research_workspace::stages::StageState::Paused
- [tested] src/desktop/research/adapter.rs:1937 research_workspace::stages::StageState::Blocked
- [tested] src/desktop/research/adapter.rs:1938 research_workspace::stages::StageState::Failed
- [tested] src/desktop/research/adapter.rs:1939 research_workspace::stages::StageState::RateLimited
- [tested] src/desktop/research/adapter.rs:1940 research_workspace::stages::StageState::Stalled
- [tested] src/desktop/research/adapter.rs:1941 research_workspace::stages::StageState::Done
- [tested] src/desktop/research/adapter.rs:1941 research_workspace::stages::StageState::Running
- [tested] src/desktop/research/adapter/actions.rs:5 research_workspace::annotations
- [tested] src/desktop/research/adapter/actions.rs:5 research_workspace::annotations::AnnotationStore
- [tested] src/desktop/research/adapter/actions.rs:5 research_workspace::annotations::Correction
- [tested] src/desktop/research/adapter/actions.rs:5 research_workspace::annotations::CorrectionDraft
- [tested] src/desktop/research/adapter/actions.rs:5 research_workspace::annotations::ReceiptRef
- [tested] src/desktop/research/adapter/actions.rs:5 research_workspace::annotations::Verdict
- [tested] src/desktop/research/adapter/actions.rs:6 research_workspace::index::Index
- [tested] src/desktop/research/adapter/actions.rs:7 research_workspace::manifest::Located
- [tested] src/desktop/research/adapter/actions.rs:56 research_workspace::annotations::reverify_request
- [tested] src/desktop/research/adapter/actions.rs:82 research_workspace::annotations::reverify
- [tested] src/desktop/research/adapter/actions.rs:84 research_workspace::annotations::reverify_request
- [tested] src/desktop/research/adapter/dataset.rs:6 research_workspace::dataset
- [tested] src/desktop/research/adapter/dataset.rs:6 research_workspace::dataset::Cell
- [tested] src/desktop/research/adapter/dataset.rs:6 research_workspace::dataset::Conversion
- [tested] src/desktop/research/adapter/dataset.rs:6 research_workspace::dataset::DataLayer
- [tested] src/desktop/research/adapter/dataset.rs:6 research_workspace::dataset::DatasetPage
- [tested] src/desktop/research/adapter/dataset.rs:6 research_workspace::dataset::DatasetQuery
- [tested] src/desktop/research/adapter/dataset.rs:6 research_workspace::dataset::DatasetRow
- [tested] src/desktop/research/adapter/dataset.rs:6 research_workspace::dataset::MissingRate
- [tested] src/desktop/research/adapter/dataset.rs:7 research_workspace::dataset::Validation
- [tested] src/desktop/research/adapter/dataset.rs:9 research_workspace::index::Filter
- [tested] src/desktop/research/adapter/dataset.rs:9 research_workspace::index::Index
- [tested] src/desktop/research/adapter/dataset.rs:46 research_workspace::dataset::Cell::Value
- [tested] src/desktop/research/adapter/dataset.rs:47 research_workspace::dataset::Cell::Empty
- [tested] src/desktop/research/adapter/dataset.rs:58 research_workspace::dataset::Validation::Valid
- [tested] src/desktop/research/adapter/dataset.rs:61 research_workspace::dataset::Validation::Invalid
- [tested] src/desktop/research/adapter/dataset.rs:70 research_workspace::dataset::Validation::Stale
- [tested] src/desktop/research/adapter/dataset.rs:76 research_workspace::dataset::Validation::NotRun
- [tested] src/desktop/research/adapter/dataset.rs:91 research_workspace::dataset::DataLayer::Raw
- [tested] src/desktop/research/adapter/dataset.rs:99 research_workspace::dataset::page
- [tested] src/desktop/research/adapter/dataset.rs:111 research_workspace::dataset::validation
- [tested] src/desktop/research/adapter/dataset.rs:112 research_workspace::dataset::missing_rates
- [tested] src/desktop/research/adapter/dataset.rs:117 research_workspace::dataset::Conversion::NotConvertible
- [tested] src/desktop/research/adapter/dataset.rs:120 research_workspace::dataset::Conversion::Converted
- [tested] src/desktop/research/adapter/exports.rs:6 research_workspace::dataset
- [tested] src/desktop/research/adapter/exports.rs:6 research_workspace::dataset::DataLayer
- [tested] src/desktop/research/adapter/exports.rs:6 research_workspace::dataset::DatasetQuery
- [tested] src/desktop/research/adapter/exports.rs:7 research_workspace::export
- [tested] src/desktop/research/adapter/exports.rs:7 research_workspace::export::Delivery
- [tested] src/desktop/research/adapter/exports.rs:7 research_workspace::export::Exported
- [tested] src/desktop/research/adapter/exports.rs:7 research_workspace::export::HandOff
- [tested] src/desktop/research/adapter/exports.rs:8 research_workspace::index::Index
- [tested] src/desktop/research/adapter/exports.rs:9 research_workspace::manifest::Located
- [tested] src/desktop/research/adapter/exports.rs:10 research_workspace::repro::ReproStatus
- [tested] src/desktop/research/adapter/exports.rs:11 research_workspace::session::TabView
- [tested] src/desktop/research/adapter/exports.rs:47 research_workspace::export::Delivery::Delivered
- [tested] src/desktop/research/adapter/exports.rs:48 research_workspace::export::Delivery::Unwired
- [tested] src/desktop/research/adapter/exports.rs:57 research_workspace::export::Delivery::Failed
- [tested] src/desktop/research/adapter/exports.rs:64 research_workspace::dataset::DataLayer::Raw
- [tested] src/desktop/research/adapter/exports.rs:66 research_workspace::dataset::DataLayer::Extracted
- [tested] src/desktop/research/adapter/exports.rs:84 research_workspace::dataset::page
- [tested] src/desktop/research/adapter/exports.rs:104 research_workspace::repro::ReproStatus::Pass
- [tested] src/desktop/research/adapter/exports.rs:105 research_workspace::repro::ReproStatus::Fail
- [tested] src/desktop/research/adapter/exports.rs:108 research_workspace::repro::ReproStatus::NotApplicable
- [tested] src/desktop/research/adapter/exports.rs:151 research_workspace::export::check_dest
- [tested] src/desktop/research/adapter/exports.rs:155 research_workspace::dataset::DataLayer::Raw
- [tested] src/desktop/research/adapter/exports.rs:156 research_workspace::dataset::DataLayer::Extracted
- [tested] src/desktop/research/adapter/exports.rs:158 research_workspace::export::export_csv
- [tested] src/desktop/research/adapter/exports.rs:165 research_workspace::export::export_evidence_bundle
- [tested] src/desktop/research/adapter/exports.rs:174 research_workspace::export::snapshot
- [tested] src/desktop/research/adapter/exports.rs:175 research_workspace::read::hash_file
- [tested] src/desktop/research/adapter/exports.rs:176 research_workspace::export::hand_off
- [tested] src/desktop/research/adapter/map_format.rs:4 research_workspace::repro::ReproResult
- [tested] src/desktop/research/adapter/map_format.rs:4 research_workspace::repro::ReproStatus
- [tested] src/desktop/research/adapter/map_format.rs:6 research_workspace::stages::Engineering
- [tested] src/desktop/research/adapter/map_format.rs:6 research_workspace::stages::GateNotRun
- [tested] src/desktop/research/adapter/map_format.rs:6 research_workspace::stages::GateResult
- [tested] src/desktop/research/adapter/map_format.rs:6 research_workspace::stages::ResearchMap
- [tested] src/desktop/research/adapter/map_format.rs:6 research_workspace::stages::ResearchStatus
- [tested] src/desktop/research/adapter/map_format.rs:6 research_workspace::stages::Retry
- [tested] src/desktop/research/adapter/map_format.rs:6 research_workspace::stages::StageState
- [tested] src/desktop/research/adapter/map_format.rs:7 research_workspace::stages::StaleCause
- [tested] src/desktop/research/adapter/map_format.rs:7 research_workspace::stages::Staleness
- [tested] src/desktop/research/adapter/map_format.rs:72 research_workspace::stages::Retry::Unknown
- [tested] src/desktop/research/adapter/map_format.rs:77 research_workspace::stages::Retry::At
- [tested] src/desktop/research/adapter/map_format.rs:86 research_workspace::stages::StageState::NotStarted
- [tested] src/desktop/research/adapter/map_format.rs:87 research_workspace::stages::StageState::Running
- [tested] src/desktop/research/adapter/map_format.rs:88 research_workspace::stages::StageState::Paused
- [tested] src/desktop/research/adapter/map_format.rs:89 research_workspace::stages::StageState::Blocked
- [tested] src/desktop/research/adapter/map_format.rs:90 research_workspace::stages::StageState::RateLimited
- [tested] src/desktop/research/adapter/map_format.rs:91 research_workspace::stages::StageState::Stalled
- [tested] src/desktop/research/adapter/map_format.rs:92 research_workspace::stages::StageState::Done
- [tested] src/desktop/research/adapter/map_format.rs:93 research_workspace::stages::StageState::Failed
- [tested] src/desktop/research/adapter/map_format.rs:98 research_workspace::stages::ResearchStatus::Passed
- [tested] src/desktop/research/adapter/map_format.rs:99 research_workspace::stages::ResearchStatus::InProgress
- [tested] src/desktop/research/adapter/map_format.rs:100 research_workspace::stages::ResearchStatus::Paused
- [tested] src/desktop/research/adapter/map_format.rs:101 research_workspace::stages::ResearchStatus::Blocked
- [tested] src/desktop/research/adapter/map_format.rs:102 research_workspace::stages::ResearchStatus::RateLimited
- [tested] src/desktop/research/adapter/map_format.rs:103 research_workspace::stages::ResearchStatus::Stalled
- [tested] src/desktop/research/adapter/map_format.rs:104 research_workspace::stages::ResearchStatus::Stale
- [tested] src/desktop/research/adapter/map_format.rs:105 research_workspace::stages::ResearchStatus::NotStarted
- [tested] src/desktop/research/adapter/map_format.rs:110 research_workspace::stages::StaleCause::InputChanged
- [tested] src/desktop/research/adapter/map_format.rs:119 research_workspace::stages::StaleCause::CodeChanged
- [tested] src/desktop/research/adapter/map_format.rs:122 research_workspace::stages::StaleCause::PromptChanged
- [tested] src/desktop/research/adapter/map_format.rs:135 research_workspace::stages::GateNotRun::ArtifactUnreadable
- [tested] src/desktop/research/adapter/map_format.rs:140 research_workspace::stages::GateNotRun::MissingSetting
- [tested] src/desktop/research/adapter/map_format.rs:143 research_workspace::stages::GateNotRun::MissingThreshold
- [tested] src/desktop/research/adapter/map_format.rs:144 research_workspace::stages::GateNotRun::MissingPointer
- [tested] src/desktop/research/adapter/map_format.rs:147 research_workspace::stages::GateNotRun::NonNumeric
- [tested] src/desktop/research/adapter/map_format.rs:155 research_workspace::stages::StageState::Done
- [tested] src/desktop/research/adapter/map_format.rs:156 research_workspace::stages::StageState::Running
- [tested] src/desktop/research/adapter/map_format.rs:157 research_workspace::stages::StageState::NotStarted
- [tested] src/desktop/research/adapter/map_format.rs:166 research_workspace::stages::GateResult::Passed
- [tested] src/desktop/research/adapter/map_format.rs:167 research_workspace::stages::GateResult::Failed
- [tested] src/desktop/research/adapter/map_format.rs:168 research_workspace::stages::GateResult::NotRun
- [tested] src/desktop/research/adapter/map_format.rs:173 research_workspace::stages::GateResult::NotDeclared
- [tested] src/desktop/research/adapter/map_format.rs:204 research_workspace::repro::ReproStatus::Pass
- [tested] src/desktop/research/adapter/map_format.rs:205 research_workspace::repro::ReproStatus::Fail
- [tested] src/desktop/research/adapter/map_format.rs:210 research_workspace::repro::ReproStatus::NotApplicable
- [tested] src/desktop/research/dataset_accept.rs:7 research_workspace::dataset::Cell [test]
- [tested] src/desktop/research/dataset_accept.rs:7 research_workspace::dataset::Conversion [test]
- [tested] src/desktop/research/dataset_accept.rs:7 research_workspace::dataset::DataLayer [test]
- [tested] src/desktop/research/dataset_accept.rs:7 research_workspace::dataset::Validation [test]
- [tested] src/desktop/research/dataset_accept.rs:8 research_workspace::index::Filter [test]
- [tested] src/desktop/research/dataset_accept.rs:8 research_workspace::index::Index [test]
- [tested] src/desktop/research/dataset_accept.rs:8 research_workspace::index::Op [test]
- [tested] src/desktop/research/dataset_accept.rs:9 research_workspace::manifest::LocateOptions [test]
- [tested] src/desktop/research/dataset_accept.rs:9 research_workspace::manifest::locate [test]
- [tested] src/desktop/research/dataset_accept.rs:10 research_workspace::read::Limits [test]
- [tested] src/desktop/research/dataset_accept.rs:25 research_workspace::index::Index::build [test]
- [tested] src/desktop/research/dataset_accept.rs:25 research_workspace::read::Limits::default [test]
- [tested] src/desktop/research/dataset_accept.rs:47 research_workspace::dataset::Cell::Value [test]
- [tested] src/desktop/research/dataset_accept.rs:48 research_workspace::dataset::Cell::Value [test]
- [tested] src/desktop/research/dataset_accept.rs:49 research_workspace::dataset::Cell::Empty [test]
- [tested] src/desktop/research/dataset_accept.rs:53 research_workspace::dataset::Cell::Empty [test]
- [tested] src/desktop/research/dataset_accept.rs:61 research_workspace::dataset::Validation::Valid [test]
- [tested] src/desktop/research/dataset_accept.rs:68 research_workspace::dataset::Validation::Invalid [test]
- [tested] src/desktop/research/dataset_accept.rs:76 research_workspace::dataset::Validation::Stale [test]
- [tested] src/desktop/research/dataset_accept.rs:84 research_workspace::dataset::Validation::NotRun [test]
- [tested] src/desktop/research/dataset_accept.rs:97 research_workspace::dataset::DataLayer::Extracted [test]
- [tested] src/desktop/research/dataset_accept.rs:112 research_workspace::index::Op::Contains [test]
- [tested] src/desktop/research/dataset_accept.rs:114 research_workspace::dataset::DataLayer::Extracted [test]
- [tested] src/desktop/research/dataset_accept.rs:119 research_workspace::dataset::Conversion::NotConvertible [test]
- [tested] src/desktop/research/dataset_accept.rs:123 research_workspace::dataset::DataLayer::Raw [test]
- [tested] src/desktop/research/dataset_accept.rs:135 research_workspace::dataset::DataLayer::Raw [test]
- [tested] src/desktop/research/dataset_accept.rs:144 research_workspace::dataset::DataLayer::Raw [test]
- [tested] src/desktop/research/dataset_accept.rs:167 research_workspace::dataset::DataLayer::Extracted [test]
- [tested] src/desktop/research/evidence_accept.rs:7 research_workspace::index::Index [test]
- [tested] src/desktop/research/evidence_accept.rs:8 research_workspace::manifest::LocateOptions [test]
- [tested] src/desktop/research/evidence_accept.rs:8 research_workspace::manifest::locate [test]
- [tested] src/desktop/research/evidence_accept.rs:9 research_workspace::read::Limits [test]
- [tested] src/desktop/research/evidence_accept.rs:40 research_workspace::index::Index::build [test]
- [tested] src/desktop/research/evidence_accept.rs:40 research_workspace::read::Limits::default [test]
- [tested] src/desktop/research/exports_accept.rs:5 research_workspace::dataset::DataLayer [test]
- [tested] src/desktop/research/exports_accept.rs:5 research_workspace::dataset::DatasetQuery [test]
- [tested] src/desktop/research/exports_accept.rs:6 research_workspace::export::Delivery [test]
- [tested] src/desktop/research/exports_accept.rs:7 research_workspace::index::Filter [test]
- [tested] src/desktop/research/exports_accept.rs:7 research_workspace::index::Index [test]
- [tested] src/desktop/research/exports_accept.rs:7 research_workspace::index::Op [test]
- [tested] src/desktop/research/exports_accept.rs:8 research_workspace::manifest::LocateOptions [test]
- [tested] src/desktop/research/exports_accept.rs:8 research_workspace::manifest::locate [test]
- [tested] src/desktop/research/exports_accept.rs:9 research_workspace::read::Limits [test]
- [tested] src/desktop/research/exports_accept.rs:10 research_workspace::session::TabView [test]
- [tested] src/desktop/research/exports_accept.rs:26 research_workspace::index::Index::build [test]
- [tested] src/desktop/research/exports_accept.rs:26 research_workspace::read::Limits::default [test]
- [tested] src/desktop/research/exports_accept.rs:30 research_workspace::dataset::DataLayer::Extracted [test]
- [tested] src/desktop/research/exports_accept.rs:40 research_workspace::export::Delivery::Delivered [test]
- [tested] src/desktop/research/exports_accept.rs:42 research_workspace::export::Delivery::Delivered [test]
- [tested] src/desktop/research/exports_accept.rs:47 research_workspace::export::Delivery::Failed [test]
- [tested] src/desktop/research/exports_accept.rs:56 research_workspace::export::Delivery::Unwired [test]
- [tested] src/desktop/research/exports_accept.rs:57 research_workspace::export::Delivery::Unwired [test]
- [tested] src/desktop/research/exports_accept.rs:61 research_workspace::export::Delivery::Unwired [test]
- [tested] src/desktop/research/exports_accept.rs:65 research_workspace::export::Delivery::Unwired [test]
- [tested] src/desktop/research/exports_accept.rs:69 research_workspace::export::Delivery::Unwired [test]
- [tested] src/desktop/research/exports_accept.rs:72 research_workspace::session::TabView::default [test]
- [tested] src/desktop/research/exports_accept.rs:73 research_workspace::dataset::DataLayer::Extracted [test]
- [tested] src/desktop/research/exports_accept.rs:75 research_workspace::dataset::DataLayer::Raw [test]
- [tested] src/desktop/research/exports_accept.rs:77 research_workspace::dataset::DataLayer::Extracted [test]
- [tested] src/desktop/research/exports_accept.rs:85 research_workspace::index::Op::Eq [test]
- [tested] src/desktop/research/exports_accept.rs:91 research_workspace::dataset::DataLayer::Raw [test]
- [tested] src/desktop/research/exports_accept.rs:102 research_workspace::index::Op::Eq [test]
- [tested] src/desktop/research/exports_accept.rs:111 research_workspace::index::Op::Eq [test]
- [tested] src/desktop/research/exports_accept.rs:206 research_workspace::index::Index::build [test]
- [tested] src/desktop/research/exports_accept.rs:206 research_workspace::read::Limits::default [test]
- [tested] src/desktop/research/map_accept.rs:5 research_workspace::repro::ReproResult [test]
- [tested] src/desktop/research/map_accept.rs:5 research_workspace::repro::ReproStatus [test]
- [tested] src/desktop/research/map_accept.rs:7 research_workspace::stages::Engineering [test]
- [tested] src/desktop/research/map_accept.rs:7 research_workspace::stages::GateNotRun [test]
- [tested] src/desktop/research/map_accept.rs:7 research_workspace::stages::GateResult [test]
- [tested] src/desktop/research/map_accept.rs:7 research_workspace::stages::Progress [test]
- [tested] src/desktop/research/map_accept.rs:7 research_workspace::stages::ResearchMap [test]
- [tested] src/desktop/research/map_accept.rs:7 research_workspace::stages::ResearchStatus [test]
- [tested] src/desktop/research/map_accept.rs:7 research_workspace::stages::Retry [test]
- [tested] src/desktop/research/map_accept.rs:8 research_workspace::stages::StageState [test]
- [tested] src/desktop/research/map_accept.rs:8 research_workspace::stages::StageView [test]
- [tested] src/desktop/research/map_accept.rs:8 research_workspace::stages::StaleCause [test]
- [tested] src/desktop/research/map_accept.rs:8 research_workspace::stages::Staleness [test]
- [tested] src/desktop/research/map_accept.rs:53 research_workspace::stages::ResearchStatus::Paused [test]
- [tested] src/desktop/research/map_accept.rs:81 research_workspace::stages::GateResult::NotDeclared [test]
- [tested] src/desktop/research/map_accept.rs:81 research_workspace::stages::StageState::Done [test]
- [tested] src/desktop/research/map_accept.rs:96 research_workspace::stages::GateResult::Passed [test]
- [tested] src/desktop/research/map_accept.rs:101 research_workspace::stages::ResearchStatus::Passed [test]
- [tested] src/desktop/research/map_accept.rs:104 research_workspace::stages::GateResult::NotDeclared [test]
- [tested] src/desktop/research/map_accept.rs:109 research_workspace::stages::GateResult::NotDeclared [test]
- [tested] src/desktop/research/map_accept.rs:109 research_workspace::stages::StageState::Done [test]
- [tested] src/desktop/research/map_accept.rs:112 research_workspace::stages::StaleCause::InputChanged [test]
- [tested] src/desktop/research/map_accept.rs:130 research_workspace::stages::StageState::Paused [test]
- [tested] src/desktop/research/map_accept.rs:136 research_workspace::stages::StageState::RateLimited [test]
- [tested] src/desktop/research/map_accept.rs:137 research_workspace::stages::Retry::Unknown [test]
- [tested] src/desktop/research/map_accept.rs:139 research_workspace::stages::GateResult::NotDeclared [test]
- [tested] src/desktop/research/map_accept.rs:148 research_workspace::stages::ResearchStatus::RateLimited [test]
- [tested] src/desktop/research/map_accept.rs:149 research_workspace::stages::Retry::At [test]
- [tested] src/desktop/research/map_accept.rs:157 research_workspace::repro::ReproStatus::Fail [test]
- [tested] src/desktop/research/map_accept.rs:163 research_workspace::repro::ReproStatus::Pass [test]
- [tested] src/desktop/research/map_accept.rs:165 research_workspace::repro::ReproStatus::NotApplicable [test]
- [tested] src/desktop/research/map_accept.rs:175 research_workspace::stages::StageState::NotStarted [test]
- [tested] src/desktop/research/map_accept.rs:176 research_workspace::stages::StageState::Running [test]
- [tested] src/desktop/research/map_accept.rs:177 research_workspace::stages::StageState::Paused [test]
- [tested] src/desktop/research/map_accept.rs:178 research_workspace::stages::StageState::Blocked [test]
- [tested] src/desktop/research/map_accept.rs:179 research_workspace::stages::StageState::RateLimited [test]
- [tested] src/desktop/research/map_accept.rs:180 research_workspace::stages::Retry::Unknown [test]
- [tested] src/desktop/research/map_accept.rs:182 research_workspace::stages::StageState::Stalled [test]
- [tested] src/desktop/research/map_accept.rs:183 research_workspace::stages::StageState::Done [test]
- [tested] src/desktop/research/map_accept.rs:184 research_workspace::stages::StageState::Failed [test]
- [tested] src/desktop/research/map_accept.rs:187 research_workspace::stages::GateResult::NotDeclared [test]
- [tested] src/desktop/research/map_accept.rs:206 research_workspace::stages::GateNotRun::ArtifactUnreadable [test]
- [tested] src/desktop/research/map_accept.rs:213 research_workspace::stages::GateNotRun::MissingSetting [test]
- [tested] src/desktop/research/map_accept.rs:220 research_workspace::stages::GateNotRun::MissingThreshold [test]
- [tested] src/desktop/research/map_accept.rs:225 research_workspace::stages::GateNotRun::MissingPointer [test]
- [tested] src/desktop/research/map_accept.rs:232 research_workspace::stages::GateNotRun::NonNumeric [test]
- [tested] src/desktop/research/map_accept.rs:238 research_workspace::stages::GateResult::NotRun [test]
- [tested] src/desktop/research/map_accept.rs:238 research_workspace::stages::StageState::NotStarted [test]
- [tested] src/desktop/research/mod.rs:23 research_workspace::manifest::LocateOptions [test]
- [tested] src/desktop/research/mod.rs:23 research_workspace::manifest::locate [test]
- [tested] src/desktop/research/mod.rs:24 research_workspace::read::Limits [test]
- [tested] src/desktop/research/mod.rs:115 research_workspace::index::Index [test]

### [tested] desktop → seams

- [tested] src/desktop/research/actions_accept.rs:127 seams::FakeClock::new [test]
- [tested] src/desktop/research/actions_accept.rs:155 seams::FakeClock::new [test]
- [tested] src/desktop/research/actions_accept.rs:208 seams::FakeClock::new [test]
- [tested] src/desktop/research/actions_accept.rs:243 seams::FakeClock::new [test]
- [tested] src/desktop/research/actions_accept.rs:277 seams::FakeClock::new [test]
- [tested] src/desktop/research/adapter.rs:4 seams::Clock
- [tested] src/desktop/research/adapter.rs:6 seams::Clock::now_ms
- [tested] src/desktop/research/adapter.rs:830 seams::FakeClock::new
- [tested] src/desktop/research/adapter.rs:998 seams::SystemClock
- [tested] src/desktop/research/adapter.rs:1044 seams::SystemClock
- [tested] src/desktop/research/adapter.rs:1394 seams::Clock::now_ms
- [tested] src/desktop/research/adapter.rs:1394 seams::SystemClock
- [tested] src/desktop/research/adapter.rs:1766 seams::SystemClock
- [tested] src/desktop/research/adapter/actions.rs:9 seams::Clock
- [tested] src/desktop/research/adapter/exports.rs:13 seams::Clock
- [tested] src/desktop/research/exports_accept.rs:131 seams::FakeClock::new [test]
- [tested] src/desktop/ux/real/paper.rs:18 seams::SystemClock
- [tested] src/desktop/ux/real/paper.rs:18 seams::sha256_hex

### [tested] desktop → service

- [tested] src/desktop/live.rs:14 service
- [tested] src/desktop/live.rs:14 service::Client
- [tested] src/desktop/live.rs:14 service::Subscription
- [tested] src/desktop/live.rs:284 service::Client::connect
- [tested] src/desktop/live.rs:362 service::Client::connect
- [tested] src/desktop/live.rs:1441 service::StartRequest
- [tested] src/desktop/live.rs:1708 service::Snapshot
- [tested] src/desktop/live.rs:1713 service::Client::connect_or_spawn
- [tested] src/desktop/live.rs:1715 service::Client::connect
- [tested] src/desktop/live.rs:1751 service::Snapshot
- [tested] src/desktop/live.rs:1850 service::WireEvent
- [tested] src/desktop/live.rs:3724 service::Server [test]
- [tested] src/desktop/live.rs:3724 service::ServerOptions [test]
- [tested] src/desktop/live.rs:3724 service::login [test]
- [tested] src/desktop/live.rs:3724 service::tray [test]
- [tested] src/desktop/live.rs:3750 service::Server::start [test]
- [tested] src/desktop/live.rs:3758 service::tray::Recording::new [test]
- [tested] src/desktop/live.rs:3759 service::tray::Recording::new [test]
- [tested] src/desktop/live.rs:3760 service::login::Recording::new [test]
- [tested] src/desktop/live/accept.rs:310 service::Server [test]
- [tested] src/desktop/live/accept.rs:310 service::ServerOptions [test]
- [tested] src/desktop/live/accept.rs:310 service::login [test]
- [tested] src/desktop/live/accept.rs:310 service::tray [test]
- [tested] src/desktop/live/accept.rs:318 service::Server::start [test]
- [tested] src/desktop/live/accept.rs:326 service::tray::Recording::new [test]
- [tested] src/desktop/live/accept.rs:327 service::tray::Recording::new [test]
- [tested] src/desktop/live/accept.rs:328 service::login::Recording::new [test]
- [tested] src/desktop/live/accept.rs:474 service::Server [test]
- [tested] src/desktop/live/accept.rs:474 service::ServerOptions [test]
- [tested] src/desktop/live/accept.rs:474 service::login [test]
- [tested] src/desktop/live/accept.rs:474 service::tray [test]
- [tested] src/desktop/live/accept.rs:482 service::Server::start [test]
- [tested] src/desktop/live/accept.rs:490 service::tray::Recording::new [test]
- [tested] src/desktop/live/accept.rs:491 service::tray::Recording::new [test]
- [tested] src/desktop/live/accept.rs:492 service::login::Recording::new [test]
- [tested] src/desktop/ux/real/background.rs:5 service::client::Client
- [tested] src/desktop/ux/real/background.rs:20 service::client::Client::connect
- [tested] src/desktop/ux/real/background_accept.rs:6 service::Server [test]
- [tested] src/desktop/ux/real/background_accept.rs:6 service::ServerOptions [test]
- [tested] src/desktop/ux/real/background_accept.rs:6 service::client::Client [test]
- [tested] src/desktop/ux/real/background_accept.rs:6 service::login [test]
- [tested] src/desktop/ux/real/background_accept.rs:6 service::tray [test]
- [tested] src/desktop/ux/real/background_accept.rs:15 service::RunningService [test]
- [tested] src/desktop/ux/real/background_accept.rs:33 service::Server::start [test]
- [tested] src/desktop/ux/real/background_accept.rs:48 service::tray::Recording::new [test]
- [tested] src/desktop/ux/real/background_accept.rs:49 service::tray::Recording::new [test]
- [tested] src/desktop/ux/real/background_accept.rs:50 service::login::Recording::new [test]
- [tested] src/desktop/ux/real/background_accept.rs:74 service::client::Client::connect [test]
- [tested] src/desktop/ux/real/background_accept.rs:76 service::StartRequest [test]
- [tested] src/desktop/ux/real/interjections.rs:27 service::Snapshot
- [tested] src/desktop/ux/real/interjections.rs:37 service::Client::connect
- [tested] src/desktop/ux/real/interjections.rs:42 service::Client::connect
- [tested] src/desktop/ux/real/interjections.rs:394 service::Snapshot [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:6 service::RunningService [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:6 service::Server [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:6 service::ServerOptions [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:6 service::StartRequest [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:6 service::client::Client [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:6 service::login [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:6 service::tray [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:53 service::Server::start [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:63 service::tray::Recording::new [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:64 service::tray::Recording::new [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:65 service::login::Recording::new [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:126 service::client::Client::connect [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:168 service::client::Client::connect [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:192 service::client::Client::connect [test]
- [tested] src/desktop/ux/real/modes.rs:26 service::launcher::ServiceLauncher
- [tested] src/desktop/ux/real/modes_accept.rs:13 service::launcher::ServiceLauncher [test]
- [tested] src/desktop/ux/real/modes_accept.rs:13 service::launcher::StartPath [test]
- [tested] src/desktop/ux/real/modes_accept.rs:13 service::launcher::Unavailable [test]
- [tested] src/desktop/ux/real/modes_accept.rs:14 service::StartRequest [test]
- [tested] src/desktop/ux/real/sessions.rs:6 service::Snapshot
- [tested] src/desktop/ux/real/sessions.rs:6 service::WireEvent
- [tested] src/desktop/ux/real/sessions.rs:6 service::client::Client
- [tested] src/desktop/ux/real/sessions.rs:186 service::client::Client::connect
- [tested] src/desktop/ux/real/sessions_accept.rs:4 service::RunningService [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:4 service::Server [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:4 service::ServerOptions [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:4 service::StartRequest [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:4 service::client::Client [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:4 service::login [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:4 service::tray [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:40 service::Server::start [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:42 service::login::Recording::new [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:42 service::tray::Recording::new [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:62 service::client::Client::connect [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:86 service::client::Client::connect [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:153 service::client::Client::connect [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:245 service::Snapshot [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:245 service::WireEvent [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:288 service::Snapshot [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:288 service::WireEvent [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:330 service::Snapshot [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:354 service::Snapshot [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:379 service::Snapshot [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:403 service::Snapshot [test]
- [tested] src/desktop/ux/real/wiring.rs:21 service::launcher::ServiceLauncher
- [tested] src/desktop/ux/real/wiring.rs:21 service::launcher::StartPath
- [tested] src/desktop/ux/real/wiring.rs:22 service::Client
- [tested] src/desktop/ux/real/wiring.rs:22 service::StartRequest
- [tested] src/desktop/ux/real/wiring.rs:33 service::Client::connect
- [tested] src/desktop/ux/real/wiring_accept.rs:3 service::launcher::StartPath [test]

### [tested] desktop → session

- [tested] src/desktop/doctor/adapter_quota.rs:20 session::local_offset_secs
- [tested] src/desktop/live.rs:15 session
- [tested] src/desktop/live.rs:15 session::Config
- [tested] src/desktop/live.rs:446 session::Config::from_env
- [tested] src/desktop/live.rs:557 session::Config::from_env
- [tested] src/desktop/live.rs:2605 session::local_offset_secs
- [tested] src/desktop/live.rs:2605 session::log_stamp
- [tested] src/desktop/model/facade/usage.rs:25 session::log_stamp
- [tested] src/desktop/model/facade/usage_accept.rs:33 session::log_stamp [test]
- [tested] src/desktop/model/facade/work.rs:407 session::local_offset_secs
- [tested] src/desktop/model/facade/work_accept.rs:14 session::local_offset_secs [test]
- [tested] src/desktop/ux/real/background_accept.rs:7 session [test]
- [tested] src/desktop/ux/real/background_accept.rs:7 session::Config [test]
- [tested] src/desktop/ux/real/background_accept.rs:46 session::Clock::system [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:7 session [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:7 session::Config [test]
- [tested] src/desktop/ux/real/interjections_accept.rs:61 session::Clock::system [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:5 session [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:5 session::Config [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:42 session::Clock::system [test]

### [tested] desktop → storage

- [tested] src/desktop/ux/real/interjections_accept.rs:26 storage::dir [test]
- [tested] src/desktop/ux/real/sessions_accept.rs:19 storage::dir [test]
- [tested] src/desktop/ux/real/storage.rs:12 storage::preflight
- [tested] src/desktop/ux/real/storage.rs:13 storage::retention
- [tested] src/desktop/ux/real/storage.rs:13 storage::retention::Action
- [tested] src/desktop/ux/real/storage.rs:13 storage::retention::AuditRecord
- [tested] src/desktop/ux/real/storage.rs:13 storage::retention::Mode
- [tested] src/desktop/ux/real/storage.rs:13 storage::retention::Planned
- [tested] src/desktop/ux/real/storage.rs:14 storage::Entry
- [tested] src/desktop/ux/real/storage.rs:14 storage::Ledger
- [tested] src/desktop/ux/real/storage.rs:14 storage::Policy
- [tested] src/desktop/ux/real/storage.rs:49 storage::retention::is_reclaimable
- [tested] src/desktop/ux/real/storage.rs:109 storage::retention::audit_log
- [tested] src/desktop/ux/real/storage.rs:118 storage::Ledger::open
- [tested] src/desktop/ux/real/storage.rs:119 storage::Policy::load
- [tested] src/desktop/ux/real/storage.rs:134 storage::Ledger::open
- [tested] src/desktop/ux/real/storage.rs:135 storage::Policy::load
- [tested] src/desktop/ux/real/storage.rs:138 storage::retention::Mode::Routine
- [tested] src/desktop/ux/real/storage.rs:138 storage::retention::plan
- [tested] src/desktop/ux/real/storage.rs:141 storage::retention::Action::Delete
- [tested] src/desktop/ux/real/storage.rs:184 storage::Ledger::open
- [tested] src/desktop/ux/real/storage.rs:188 storage::Policy::load
- [tested] src/desktop/ux/real/storage.rs:190 storage::retention::Mode::Routine
- [tested] src/desktop/ux/real/storage.rs:190 storage::retention::plan
- [tested] src/desktop/ux/real/storage.rs:191 storage::retention::Plan::default
- [tested] src/desktop/ux/real/storage.rs:198 storage::retention::Action::Delete
- [tested] src/desktop/ux/real/storage.rs:235 storage::retention::execute
- [tested] src/desktop/ux/real/storage.rs:238 storage::retention::audit_log
- [tested] src/desktop/ux/real/storage.rs:260 storage::retention::audit_log
- [tested] src/desktop/ux/real/storage.rs:309 storage::preflight::os_probe
- [tested] src/desktop/ux/real/storage_accept.rs:8 storage::Class [test]
- [tested] src/desktop/ux/real/storage_accept.rs:8 storage::Ledger [test]
- [tested] src/desktop/ux/real/storage_accept.rs:8 storage::Owner [test]
- [tested] src/desktop/ux/real/storage_accept.rs:29 storage::Ledger::open [test]
- [tested] src/desktop/ux/real/storage_accept.rs:31 storage::Class::Scratch [test]
- [tested] src/desktop/ux/real/storage_accept.rs:74 storage::Ledger::open [test]
- [tested] src/desktop/ux/real/storage_accept.rs:145 storage::Ledger::open [test]
- [tested] src/desktop/ux/real/storage_accept.rs:156 storage::retention::AuditRecord [test]
- [tested] src/desktop/ux/real/storage_accept.rs:157 storage::retention::audit_log [test]
- [tested] src/desktop/ux/real/storage_accept.rs:188 storage::Ledger::open [test]
- [tested] src/desktop/ux/real/storage_accept.rs:209 storage::retention::remove_entry [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:15 storage::Class [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:15 storage::Ledger [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:15 storage::Owner [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:84 storage::Ledger::open [test]
- [tested] src/desktop/ux/real/wiring_accept.rs:88 storage::Class::Scratch [test]

### [tested] desktop → usage

- [tested] src/desktop/demo.rs:59 usage::price::CodexUsage
- [tested] src/desktop/demo.rs:60 usage::price::codex_usd
- [tested] src/desktop/demo.rs:303 usage::quota::ProviderQuota
- [tested] src/desktop/demo.rs:303 usage::quota::Quotas
- [tested] src/desktop/demo.rs:303 usage::quota::Window
- [tested] src/desktop/demo.rs:303 usage::quota::WindowKind
- [tested] src/desktop/demo.rs:304 usage::quota::WindowKind::FiveHour
- [tested] src/desktop/demo.rs:304 usage::quota::WindowKind::Weekly
- [tested] src/desktop/demo.rs:319 usage::quota::WindowKind::FiveHour
- [tested] src/desktop/demo.rs:319 usage::quota::WindowKind::Weekly
- [tested] src/desktop/demo.rs:320 usage::quota::WindowKind::Weekly
- [tested] src/desktop/demo.rs:406 usage::quota::Window
- [tested] src/desktop/demo.rs:406 usage::quota::WindowKind
- [tested] src/desktop/demo.rs:409 usage::quota::WindowKind::FiveHour
- [tested] src/desktop/demo.rs:460 usage::quota::Freshness [test]
- [tested] src/desktop/demo.rs:460 usage::quota::Level [test]
- [tested] src/desktop/demo.rs:460 usage::quota::Quotas [test]
- [tested] src/desktop/demo.rs:460 usage::quota::Window [test]
- [tested] src/desktop/demo.rs:460 usage::quota::WindowKind [test]
- [tested] src/desktop/demo.rs:460 usage::quota::freshness [test]
- [tested] src/desktop/demo.rs:460 usage::quota::level [test]
- [tested] src/desktop/demo.rs:480 usage::quota::Freshness::Fresh [test]
- [tested] src/desktop/demo.rs:491 usage::quota::Freshness::Fresh [test]
- [tested] src/desktop/demo.rs:499 usage::quota::Freshness::Stale [test]
- [tested] src/desktop/demo.rs:508 usage::quota::Freshness::Fresh [test]
- [tested] src/desktop/demo.rs:509 usage::quota::WindowKind::FiveHour [test]
- [tested] src/desktop/demo.rs:509 usage::quota::WindowKind::Weekly [test]
- [tested] src/desktop/demo.rs:526 usage::quota::Level::Low [test]
- [tested] src/desktop/demo.rs:527 usage::quota::Freshness::Fresh [test]
- [tested] src/desktop/demo.rs:537 usage::quota::Level::Exhausted [test]
- [tested] src/desktop/demo.rs:538 usage::quota::Freshness::Fresh [test]
- [tested] src/desktop/demo.rs:550 usage::quota::Freshness::Stale [test]
- [tested] src/desktop/demo.rs:556 usage::quota::WindowKind::FiveHour [test]
- [tested] src/desktop/demo.rs:557 usage::quota::Freshness::Stale [test]
- [tested] src/desktop/demo.rs:590 usage::price::CodexUsage [test]
- [tested] src/desktop/demo.rs:590 usage::price::codex_usd [test]
- [tested] src/desktop/doctor/adapter_quota.rs:3 usage::pools::Pool
- [tested] src/desktop/doctor/adapter_quota.rs:3 usage::pools::PoolStatus
- [tested] src/desktop/doctor/adapter_quota.rs:3 usage::pools::PoolStrip
- [tested] src/desktop/doctor/adapter_quota.rs:3 usage::pools::Remaining
- [tested] src/desktop/doctor/adapter_quota.rs:9 usage::pools::Pool::ALL
- [tested] src/desktop/doctor/adapter_quota.rs:10 usage::pools::Remaining::Unknown
- [tested] src/desktop/live.rs:16 usage
- [tested] src/desktop/live.rs:16 usage::Ledger
- [tested] src/desktop/live.rs:16 usage::Locations
- [tested] src/desktop/live.rs:16 usage::Warning
- [tested] src/desktop/live.rs:31 usage::quota::Provider
- [tested] src/desktop/live.rs:31 usage::quota::ProviderQuota
- [tested] src/desktop/live.rs:31 usage::quota::Quotas
- [tested] src/desktop/live.rs:178 usage::pools::PoolStatus
- [tested] src/desktop/live.rs:408 usage::Locations::from_env
- [tested] src/desktop/live.rs:441 usage::Locations::from_env
- [tested] src/desktop/live.rs:815 usage::pools::PoolStatus
- [tested] src/desktop/live.rs:890 usage::quota::Quotas::default
- [tested] src/desktop/live.rs:1231 usage::quota::Provider::Codex
- [tested] src/desktop/live.rs:1232 usage::quota::parse_codex_read
- [tested] src/desktop/live.rs:1245 usage::quota::Provider::Codex
- [tested] src/desktop/live.rs:1246 usage::quota::parse_codex_update
- [tested] src/desktop/live.rs:1278 usage::quota::Provider::Claude
- [tested] src/desktop/live.rs:1897 usage::quota::Window
- [tested] src/desktop/live.rs:1897 usage::quota::WindowKind
- [tested] src/desktop/live.rs:1914 usage::quota::WindowKind::FiveHour
- [tested] src/desktop/live.rs:1915 usage::quota::WindowKind::Weekly
- [tested] src/desktop/live.rs:1981 usage::quota::Provider::Claude
- [tested] src/desktop/live.rs:2112 usage::ledger
- [tested] src/desktop/live.rs:3076 usage::price::codex_usd
- [tested] src/desktop/live.rs:3078 usage::price::CodexUsage
- [tested] src/desktop/live.rs:3208 usage::price::codex_usd
- [tested] src/desktop/live.rs:3210 usage::price::CodexUsage
- [tested] src/desktop/live.rs:3277 usage::Warning::ContextHigh
- [tested] src/desktop/live.rs:3287 usage::Warning::CacheRewritesAfterGap
- [tested] src/desktop/live.rs:3299 usage::Warning::LargeFileRead
- [tested] src/desktop/live.rs:3311 usage::Warning::CopiedHistoryNotSeparable
- [tested] src/desktop/live.rs:3537 usage::pools [test]
- [tested] src/desktop/live.rs:3537 usage::pools::Pool [test]
- [tested] src/desktop/live.rs:3537 usage::pools::PoolStrip [test]
- [tested] src/desktop/live.rs:3571 usage::pools::HYDROGEN_XHIGH [test]
- [tested] src/desktop/live.rs:3571 usage::pools::charge [test]
- [tested] src/desktop/live.rs:3579 usage::pools::Pool::HydrogenFlash [test]
- [tested] src/desktop/live.rs:3591 usage::pools::HYDROGEN_XHIGH [test]
- [tested] src/desktop/live.rs:3595 usage::pools::charge [test]
- [tested] src/desktop/live.rs:3602 usage::pools::Pool::HydrogenFlash [test]
- [tested] src/desktop/live.rs:3603 usage::pools::Pool::Argon [test]
- [tested] src/desktop/live.rs:3605 usage::pools::charge [test]
- [tested] src/desktop/live.rs:3608 usage::pools::Pool::HydrogenFlash [test]
- [tested] src/desktop/live.rs:3609 usage::pools::Pool::Argon [test]
- [tested] src/desktop/live.rs:3618 usage::pools::HYDROGEN_XHIGH [test]
- [tested] src/desktop/live.rs:3618 usage::pools::charge [test]
- [tested] src/desktop/live.rs:3620 usage::pools::Pool::HydrogenFlash [test]
- [tested] src/desktop/live.rs:3623 usage::pools::HYDROGEN_XHIGH [test]
- [tested] src/desktop/live.rs:3623 usage::pools::charge [test]
- [tested] src/desktop/live.rs:3628 usage::pools::Pool::HydrogenFlash [test]
- [tested] src/desktop/live.rs:3629 usage::pools::Pool::Argon [test]
- [tested] src/desktop/live.rs:3637 usage::pools::HYDROGEN_XHIGH [test]
- [tested] src/desktop/live.rs:3637 usage::pools::charge [test]
- [tested] src/desktop/live.rs:3643 usage::pools::Pool::HydrogenFlash [test]
- [tested] src/desktop/live.rs:3655 usage::pools::HYDROGEN_XHIGH [test]
- [tested] src/desktop/live.rs:3655 usage::pools::charge [test]
- [tested] src/desktop/live.rs:3658 usage::pools::Pool::HydrogenFlash [test]
- [tested] src/desktop/live.rs:3691 usage::pools::HYDROGEN_XHIGH [test]
- [tested] src/desktop/live.rs:3691 usage::pools::charge [test]
- [tested] src/desktop/live.rs:3698 usage::pools::status [test]
- [tested] src/desktop/live.rs:3700 usage::pools::Pool::HydrogenFlash [test]
- [tested] src/desktop/live.rs:4814 usage::ledger [test]
- [tested] src/desktop/live.rs:4815 usage::Locations [test]
- [tested] src/desktop/live.rs:4889 usage::ledger [test]
- [tested] src/desktop/live.rs:4890 usage::Locations [test]
- [tested] src/desktop/live.rs:4936 usage::ledger [test]
- [tested] src/desktop/live.rs:4937 usage::Locations [test]
- [tested] src/desktop/live.rs:5029 usage::ledger [test]
- [tested] src/desktop/live.rs:5030 usage::Locations [test]
- [tested] src/desktop/live.rs:5111 usage::ledger [test]
- [tested] src/desktop/live.rs:5112 usage::Locations [test]
- [tested] src/desktop/live.rs:5164 usage::ledger [test]
- [tested] src/desktop/live.rs:5165 usage::Locations [test]
- [tested] src/desktop/live.rs:5474 usage::quota::WindowKind [test]
- [tested] src/desktop/live.rs:5477 usage::quota::Window [test]
- [tested] src/desktop/live.rs:5478 usage::quota::Window [test]
- [tested] src/desktop/live.rs:5492 usage::quota::WindowKind::FiveHour [test]
- [tested] src/desktop/live/quota.rs:11 usage::pools::PoolStatus
- [tested] src/desktop/live/quota.rs:12 usage::pools::status
- [tested] src/desktop/live/quota.rs:15 usage::pools::PoolStatus
- [tested] src/desktop/live/quota.rs:16 usage::pools::PoolStrip
- [tested] src/desktop/live/quota.rs:92 usage::pools [test]
- [tested] src/desktop/live/quota.rs:92 usage::pools::Pool [test]
- [tested] src/desktop/live/quota.rs:92 usage::pools::Remaining [test]
- [tested] src/desktop/live/quota.rs:94 usage::pools::charge [test]
- [tested] src/desktop/live/quota.rs:95 usage::pools::Pool::Argon [test]
- [tested] src/desktop/live/quota.rs:95 usage::pools::mark_exhausted [test]
- [tested] src/desktop/live/quota.rs:103 usage::pools::Pool::ALL [test]
- [tested] src/desktop/live/quota.rs:107 usage::pools::Remaining::Unknown [test]
- [tested] src/desktop/mod.rs:431 usage::quota::Quotas::default [test]
- [tested] src/desktop/model.rs:203 usage::price
- [tested] src/desktop/model.rs:203 usage::price::CallUsage
- [tested] src/desktop/model.rs:203 usage::price::CodexUsage
- [tested] src/desktop/model.rs:204 usage::price::CallUsage::default
- [tested] src/desktop/model.rs:204 usage::price::CodexUsage::default
- [tested] src/desktop/model.rs:204 usage::price::codex_usd
- [tested] src/desktop/model.rs:204 usage::price::usd
- [tested] src/desktop/model.rs:513 usage::quota::Quotas
- [tested] src/desktop/model/accept.rs:3 usage::quota::Level [test]
- [tested] src/desktop/model/accept.rs:3 usage::quota::Quotas [test]
- [tested] src/desktop/model/accept.rs:3 usage::quota::freshness [test]
- [tested] src/desktop/model/accept.rs:3 usage::quota::level [test]
- [tested] src/desktop/model/accept.rs:260 usage::quota::Level::Exhausted [test]
- [tested] src/desktop/model/accept.rs:260 usage::quota::Level::Low [test]
- [tested] src/desktop/model/accept.rs:271 usage::quota::Quotas::default [test]
- [tested] src/desktop/model/facade/usage.rs:9 usage::pools::Pool
- [tested] src/desktop/model/facade/usage.rs:9 usage::pools::PoolStatus
- [tested] src/desktop/model/facade/usage.rs:9 usage::pools::Remaining
- [tested] src/desktop/model/facade/usage.rs:10 usage::quota
- [tested] src/desktop/model/facade/usage.rs:10 usage::quota::Freshness
- [tested] src/desktop/model/facade/usage.rs:10 usage::quota::Level
- [tested] src/desktop/model/facade/usage.rs:10 usage::quota::ProviderQuota
- [tested] src/desktop/model/facade/usage.rs:10 usage::quota::Quotas
- [tested] src/desktop/model/facade/usage.rs:10 usage::quota::Window
- [tested] src/desktop/model/facade/usage.rs:10 usage::quota::WindowKind
- [tested] src/desktop/model/facade/usage.rs:23 usage::CONTEXT_WARN
- [tested] src/desktop/model/facade/usage.rs:61 usage::pools::Remaining::Known
- [tested] src/desktop/model/facade/usage.rs:62 usage::pools::Remaining::Unknown
- [tested] src/desktop/model/facade/usage.rs:69 usage::pools::Pool::ALL
- [tested] src/desktop/model/facade/usage.rs:82 usage::pools::status
- [tested] src/desktop/model/facade/usage.rs:113 usage::quota::WindowKind::FiveHour
- [tested] src/desktop/model/facade/usage.rs:114 usage::quota::WindowKind::Weekly
- [tested] src/desktop/model/facade/usage.rs:224 usage::quota::Freshness::Stale
- [tested] src/desktop/model/facade/usage.rs:224 usage::quota::freshness
- [tested] src/desktop/model/facade/usage.rs:225 usage::quota::level
- [tested] src/desktop/model/facade/usage.rs:226 usage::quota::Level::Normal
- [tested] src/desktop/model/facade/usage.rs:227 usage::quota::Level::Low
- [tested] src/desktop/model/facade/usage.rs:228 usage::quota::Level::Exhausted
- [tested] src/desktop/model/facade/usage.rs:251 usage::quota::freshness
- [tested] src/desktop/model/facade/usage.rs:252 usage::quota::Freshness::Stale
- [tested] src/desktop/model/facade/usage.rs:260 usage::quota::Freshness::Fresh
- [tested] src/desktop/model/facade/usage.rs:266 usage::quota::Freshness::Stale
- [tested] src/desktop/model/facade/usage.rs:266 usage::quota::freshness
- [tested] src/desktop/model/facade/usage.rs:270 usage::quota::level
- [tested] src/desktop/model/facade/usage.rs:271 usage::quota::Level::Exhausted
- [tested] src/desktop/model/facade/usage.rs:300 usage::quota::STALE_AFTER_S
- [tested] src/desktop/model/facade/usage.rs:305 usage::quota::Freshness::Fresh
- [tested] src/desktop/model/facade/usage.rs:305 usage::quota::freshness
- [tested] src/desktop/model/facade/usage.rs:307 usage::quota::WindowKind::FiveHour
- [tested] src/desktop/model/facade/usage.rs:308 usage::quota::WindowKind::Weekly
- [tested] src/desktop/model/facade/usage.rs:349 usage::quota::WindowKind::FiveHour
- [tested] src/desktop/model/facade/usage.rs:350 usage::quota::WindowKind::Weekly
- [tested] src/desktop/model/facade/usage.rs:353 usage::quota::Window::left
- [tested] src/desktop/model/facade/usage_accept.rs:24 usage::CONTEXT_WARN [test]
- [tested] src/desktop/model/facade/usage_accept.rs:58 usage::pools::mark_exhausted [test]
- [tested] src/desktop/model/facade/usage_accept.rs:60 usage::pools::Pool::Argon [test]
- [tested] src/desktop/model/facade/usage_accept.rs:89 usage::quota::ProviderQuota [test]
- [tested] src/desktop/model/facade/usage_accept.rs:89 usage::quota::Quotas [test]
- [tested] src/desktop/model/facade/usage_accept.rs:89 usage::quota::Window [test]
- [tested] src/desktop/model/facade/usage_accept.rs:89 usage::quota::WindowKind [test]
- [tested] src/desktop/model/facade/usage_accept.rs:103 usage::quota::WindowKind::FiveHour [test]
- [tested] src/desktop/model/facade/usage_accept.rs:104 usage::quota::WindowKind::Weekly [test]
- [tested] src/desktop/model/facade/usage_accept.rs:109 usage::quota::WindowKind::FiveHour [test]
- [tested] src/desktop/quota.rs:187 usage::quota [test]
- [tested] src/desktop/quota.rs:187 usage::quota::Quotas [test]
- [tested] src/desktop/quota.rs:190 usage::quota::Quotas::default [test]
- [tested] src/desktop/quota.rs:191 usage::quota::parse_codex_read [test]
- [tested] src/desktop/quota.rs:196 usage::quota::STALE_AFTER_S [test]
- [tested] src/desktop/usage.rs:141 usage::CONTEXT_WARN
- [tested] src/desktop/ux/real/paper_accept.rs:270 usage::pools::HYDROGEN_XHIGH [test]
- [tested] src/desktop/ux/real/unit_actions.rs:7 usage::price
- [tested] src/desktop/ux/real/unit_actions.rs:7 usage::price::CodexUsage
- [tested] src/desktop/ux/real/unit_actions.rs:156 usage::price::codex_usd

### [tested] engine → base

- [tested] src/engine/adjudicator.rs:8 base
- [tested] src/engine/adjudicator.rs:8 base::Failure
- [tested] src/engine/adjudicator.rs:8 base::Res
- [tested] src/engine/adjudicator.rs:120 base::Failure::new
- [tested] src/engine/adjudicator.rs:125 base::Failure::new
- [tested] src/engine/adjudicator.rs:127 base::Failure::new
- [tested] src/engine/adjudicator.rs:270 base::Failure::new
- [tested] src/engine/adjudicator.rs:274 base::Failure::new
- [tested] src/engine/adjudicator.rs:288 base::require_slug
- [tested] src/engine/adjudicator.rs:320 base::Failure::new
- [tested] src/engine/adjudicator.rs:340 base::Failure::new
- [tested] src/engine/adjudicator.rs:342 base::Failure::new
- [tested] src/engine/adjudicator.rs:347 base::Failure::new
- [tested] src/engine/adjudicator.rs:349 base::Failure::new
- [tested] src/engine/adjudicator.rs:376 base::Failure::new
- [tested] src/engine/approvals.rs:1 base::Failure
- [tested] src/engine/approvals.rs:1 base::Res
- [tested] src/engine/approvals.rs:46 base::Failure::new
- [tested] src/engine/approvals.rs:258 base::proc::cmd
- [tested] src/engine/approvals.rs:265 base::Failure::new
- [tested] src/engine/budgets.rs:3 base::Failure
- [tested] src/engine/budgets.rs:3 base::Res
- [tested] src/engine/budgets.rs:47 base::Failure::new
- [tested] src/engine/budgets.rs:96 base::Failure::new
- [tested] src/engine/budgets.rs:113 base::Failure::new
- [tested] src/engine/calls.rs:6 base
- [tested] src/engine/calls.rs:6 base::Failure
- [tested] src/engine/calls.rs:6 base::Res
- [tested] src/engine/calls.rs:69 base::Failure::new
- [tested] src/engine/calls.rs:86 base::resolve_command
- [tested] src/engine/calls.rs:124 base::proc::cmd [test]
- [tested] src/engine/dual_core.rs:7 base::Failure
- [tested] src/engine/dual_core.rs:7 base::Res
- [tested] src/engine/dual_core.rs:71 base::Failure::new
- [tested] src/engine/dual_core.rs:85 base::Failure::new
- [tested] src/engine/dual_core.rs:131 base::Failure::new
- [tested] src/engine/finding_verification.rs:7 base
- [tested] src/engine/finding_verification.rs:7 base::Failure
- [tested] src/engine/finding_verification.rs:7 base::Family
- [tested] src/engine/finding_verification.rs:7 base::Res
- [tested] src/engine/finding_verification.rs:105 base::Failure::new
- [tested] src/engine/finding_verification.rs:181 base::Family::OpenAi
- [tested] src/engine/finding_verification.rs:183 base::family_of
- [tested] src/engine/finding_verification.rs:205 base::Family::Anthropic
- [tested] src/engine/finding_verification.rs:220 base::Family::OpenAi
- [tested] src/engine/finding_verification.rs:222 base::Failure::new
- [tested] src/engine/finding_verification.rs:261 base::Failure::new
- [tested] src/engine/finding_verification.rs:311 base::now_iso
- [tested] src/engine/finding_verification.rs:344 base::Failure::new
- [tested] src/engine/interjections.rs:2 base::Failure
- [tested] src/engine/interjections.rs:2 base::Res
- [tested] src/engine/interjections.rs:28 base::Failure::new
- [tested] src/engine/interjections.rs:34 base::Failure::new
- [tested] src/engine/interjections.rs:40 base::Failure::new
- [tested] src/engine/interjections.rs:42 base::Failure::new
- [tested] src/engine/mod.rs:1 base
- [tested] src/engine/mod.rs:209 base::atomic_write
- [tested] src/engine/mod.rs:260 base::Res
- [tested] src/engine/mod.rs:276 base::Failure::new
- [tested] src/engine/mod.rs:287 base::Res
- [tested] src/engine/mod.rs:300 base::Failure::new
- [tested] src/engine/mod.rs:303 base::Failure::new
- [tested] src/engine/mod.rs:306 base::Failure::new
- [tested] src/engine/policy.rs:2 base
- [tested] src/engine/policy.rs:2 base::Failure
- [tested] src/engine/policy.rs:2 base::Res
- [tested] src/engine/policy.rs:56 base::Failure::new
- [tested] src/engine/policy.rs:74 base::Failure::new
- [tested] src/engine/policy.rs:89 base::Failure::new
- [tested] src/engine/policy.rs:91 base::atomic_write
- [tested] src/engine/policy.rs:92 base::Failure::new
- [tested] src/engine/policy.rs:325 base::Failure::new
- [tested] src/engine/policy.rs:370 base::Failure::new
- [tested] src/engine/policy.rs:371 base::Failure::new
- [tested] src/engine/policy.rs:371 base::atomic_write
- [tested] src/engine/self_check.rs:2 base::Failure
- [tested] src/engine/self_check.rs:2 base::Res
- [tested] src/engine/self_check.rs:199 base::Failure::new
- [tested] src/engine/self_check.rs:244 base::Failure::new
- [tested] src/engine/self_check.rs:246 base::proc::cmd
- [tested] src/engine/self_check.rs:250 base::Failure::new
- [tested] src/engine/self_check.rs:252 base::Failure::new
- [tested] src/engine/self_check.rs:282 base::Failure::new
- [tested] src/engine/self_check.rs:292 base::Failure::new
- [tested] src/engine/self_check.rs:295 base::Failure::new
- [tested] src/engine/self_check.rs:300 base::proc::cmd
- [tested] src/engine/self_check.rs:312 base::Failure::new
- [tested] src/engine/self_check.rs:314 base::Failure::new
- [tested] src/engine/self_check.rs:325 base::Failure::new
- [tested] src/engine/self_check.rs:341 base::Failure::new
- [tested] src/engine/self_check.rs:353 base::atomic_write
- [tested] src/engine/self_check.rs:354 base::Failure::new
- [tested] src/engine/self_check.rs:357 base::atomic_write
- [tested] src/engine/self_check.rs:359 base::Failure::new
- [tested] src/engine/self_check.rs:361 base::Failure::new
- [tested] src/engine/self_check.rs:370 base::now_iso
- [tested] src/engine/self_check.rs:390 base::Failure::new
- [tested] src/engine/self_check.rs:403 base::Failure::new
- [tested] src/engine/self_check.rs:414 base::Failure::new
- [tested] src/engine/self_check.rs:452 base::Failure::new
- [tested] src/engine/self_check.rs:464 base::Failure::new
- [tested] src/engine/self_check.rs:475 base::Failure::new
- [tested] src/engine/self_check.rs:485 base::Failure::new

### [tested] engine → codex

- [tested] src/engine/adjudicator.rs:9 codex::AppServer
- [tested] src/engine/calls.rs:7 codex::AppServer
- [tested] src/engine/calls.rs:7 codex::RunRequest
- [tested] src/engine/dual_core.rs:8 codex::AppServer
- [tested] src/engine/finding_verification.rs:8 codex::AppServer
- [tested] src/engine/policy.rs:80 codex::routing::routed_store
- [tested] src/engine/policy.rs:283 codex::routing::parse_tier
- [tested] src/engine/policy.rs:284 codex::routing::Tier::Luna
- [tested] src/engine/policy.rs:291 codex::routing::parse_effort
- [tested] src/engine/self_check.rs:3 codex::AppServer
- [tested] src/engine/self_check.rs:3 codex::RunRequest

### [tested] engine → council

- [tested] src/engine/calls.rs:8 council
- [tested] src/engine/calls.rs:87 council::claude_call
- [tested] src/engine/dual_core.rs:9 council
- [tested] src/engine/dual_core.rs:127 council::FABLE_MODEL

### [tested] engine → goal

- [tested] src/engine/interjections.rs:3 goal
- [tested] src/engine/interjections.rs:3 goal::Goal
- [tested] src/engine/interjections.rs:39 goal::load
- [tested] src/engine/interjections.rs:48 goal::load
- [tested] src/engine/interjections.rs:53 goal::interject
- [tested] src/engine/interjections.rs:75 goal::load
- [tested] src/engine/interjections.rs:76 goal::classify

### [tested] engine → memory

- [tested] src/engine/approvals.rs:3 memory::Memory
- [tested] src/engine/approvals.rs:3 memory::Record
- [tested] src/engine/approvals.rs:208 memory::Memory::open

### [tested] engine → orch

- [tested] src/engine/adjudicator.rs:11 orch
- [tested] src/engine/adjudicator.rs:12 orch::events
- [tested] src/engine/adjudicator.rs:12 orch::events::Event
- [tested] src/engine/adjudicator.rs:108 orch::events::append_event
- [tested] src/engine/adjudicator.rs:150 orch::events::read_events
- [tested] src/engine/adjudicator.rs:221 orch::events::append_event
- [tested] src/engine/adjudicator.rs:289 orch::read_verdict
- [tested] src/engine/adjudicator.rs:315 orch::events::read_events
- [tested] src/engine/adjudicator.rs:336 orch::read_units
- [tested] src/engine/adjudicator.rs:341 orch::standing_unit
- [tested] src/engine/adjudicator.rs:343 orch::evidence
- [tested] src/engine/adjudicator.rs:348 orch::read_verdict
- [tested] src/engine/adjudicator.rs:350 orch::waivers
- [tested] src/engine/adjudicator.rs:357 orch::append_evidence
- [tested] src/engine/adjudicator.rs:360 orch::waive_row
- [tested] src/engine/adjudicator.rs:368 orch::evidence::update_unit_state
- [tested] src/engine/adjudicator.rs:372 orch::events::read_events
- [tested] src/engine/adjudicator.rs:381 orch::events::append_event
- [tested] src/engine/approvals.rs:4 orch::events::Event
- [tested] src/engine/approvals.rs:4 orch::events::append_event
- [tested] src/engine/approvals.rs:4 orch::events::append_if
- [tested] src/engine/approvals.rs:4 orch::events::read_events
- [tested] src/engine/approvals.rs:5 orch::store::wish_of_store
- [tested] src/engine/approvals.rs:6 orch::store_for
- [tested] src/engine/approvals.rs:6 orch::unit_brief
- [tested] src/engine/budgets.rs:4 orch::events
- [tested] src/engine/budgets.rs:4 orch::events::Event
- [tested] src/engine/budgets.rs:64 orch::events::read_events
- [tested] src/engine/budgets.rs:89 orch::events::append_event
- [tested] src/engine/budgets.rs:115 orch::events::append_event
- [tested] src/engine/calls.rs:111 orch::events [test]
- [tested] src/engine/calls.rs:203 orch::events::read_events [test]
- [tested] src/engine/calls.rs:257 orch::events::read_events [test]
- [tested] src/engine/dual_core.rs:10 orch::events
- [tested] src/engine/dual_core.rs:104 orch::events::append_event
- [tested] src/engine/dual_core.rs:134 orch::events::append_event
- [tested] src/engine/dual_core.rs:147 orch::events::append_event
- [tested] src/engine/finding_verification.rs:9 orch
- [tested] src/engine/finding_verification.rs:9 orch::Evidence
- [tested] src/engine/finding_verification.rs:9 orch::Finding
- [tested] src/engine/finding_verification.rs:9 orch::Severity
- [tested] src/engine/finding_verification.rs:9 orch::events
- [tested] src/engine/finding_verification.rs:47 orch::events::read_events
- [tested] src/engine/finding_verification.rs:99 orch::CARRIED_MARK
- [tested] src/engine/finding_verification.rs:101 orch::review_verdict_path
- [tested] src/engine/finding_verification.rs:103 orch::parse_verdict
- [tested] src/engine/finding_verification.rs:112 orch::waivers
- [tested] src/engine/finding_verification.rs:117 orch::review_id
- [tested] src/engine/finding_verification.rs:131 orch::Severity::Blocker
- [tested] src/engine/finding_verification.rs:132 orch::Severity::Major
- [tested] src/engine/finding_verification.rs:133 orch::Severity::Minor
- [tested] src/engine/finding_verification.rs:159 orch::evidence
- [tested] src/engine/finding_verification.rs:178 orch::CARRIED_MARK
- [tested] src/engine/finding_verification.rs:206 orch::events::read_events
- [tested] src/engine/finding_verification.rs:208 orch::events::read_events
- [tested] src/engine/finding_verification.rs:255 orch::events::append_event
- [tested] src/engine/finding_verification.rs:296 orch::CHECKED_KIND
- [tested] src/engine/finding_verification.rs:303 orch::append_evidence
- [tested] src/engine/finding_verification.rs:307 orch::CHECKED_KIND
- [tested] src/engine/finding_verification.rs:321 orch::evidence
- [tested] src/engine/interjections.rs:5 orch
- [tested] src/engine/interjections.rs:6 orch::events
- [tested] src/engine/interjections.rs:6 orch::events::Event
- [tested] src/engine/interjections.rs:32 orch::StoreLock
- [tested] src/engine/interjections.rs:35 orch::lock_store
- [tested] src/engine/interjections.rs:41 orch::store_for_goal
- [tested] src/engine/interjections.rs:52 orch::lock_store
- [tested] src/engine/interjections.rs:57 orch::events::append_event
- [tested] src/engine/interjections.rs:58 orch::events::append_event
- [tested] src/engine/interjections.rs:74 orch::lock_store
- [tested] src/engine/interjections.rs:78 orch::events::append_event
- [tested] src/engine/interjections.rs:86 orch::events::append_event
- [tested] src/engine/interjections.rs:115 orch::lock_store
- [tested] src/engine/interjections.rs:116 orch::events::read_events
- [tested] src/engine/interjections.rs:125 orch::events::append_event
- [tested] src/engine/interjections.rs:140 orch::lock_store
- [tested] src/engine/interjections.rs:141 orch::events::read_events
- [tested] src/engine/interjections.rs:142 orch::events::append_event
- [tested] src/engine/interjections.rs:153 orch::events::read_events
- [tested] src/engine/interjections.rs:185 orch::events::read_events
- [tested] src/engine/self_check.rs:5 orch
- [tested] src/engine/self_check.rs:46 orch::SelfCheckState
- [tested] src/engine/self_check.rs:61 orch::Evidence
- [tested] src/engine/self_check.rs:65 orch::summary::test_counts
- [tested] src/engine/self_check.rs:87 orch::unit_brief
- [tested] src/engine/self_check.rs:88 orch::evidence
- [tested] src/engine/self_check.rs:90 orch::Evidence
- [tested] src/engine/self_check.rs:132 orch::read_units
- [tested] src/engine/self_check.rs:143 orch::accept_output_path
- [tested] src/engine/self_check.rs:202 orch::unit_brief
- [tested] src/engine/self_check.rs:211 orch::evidence
- [tested] src/engine/self_check.rs:236 orch::unit_brief
- [tested] src/engine/self_check.rs:237 orch::snapshot
- [tested] src/engine/self_check.rs:242 orch::snapshot
- [tested] src/engine/self_check.rs:275 orch::unit_lane
- [tested] src/engine/self_check.rs:293 orch::snapshot
- [tested] src/engine/self_check.rs:322 orch::parse::covers
- [tested] src/engine/self_check.rs:323 orch::snapshot
- [tested] src/engine/self_check.rs:349 orch::evidence
- [tested] src/engine/self_check.rs:362 orch::append_evidence
- [tested] src/engine/self_check.rs:365 orch::Evidence
- [tested] src/engine/self_check.rs:388 orch::record_verify
- [tested] src/engine/self_check.rs:395 orch::lifecycle::final_matrix
- [tested] src/engine/self_check.rs:448 orch::read_units
- [tested] src/engine/self_check.rs:454 orch::current_attempt
- [tested] src/engine/self_check.rs:455 orch::selfcheck_state
- [tested] src/engine/self_check.rs:456 orch::SelfCheckState::NotRequired
- [tested] src/engine/self_check.rs:456 orch::SelfCheckState::Passed
- [tested] src/engine/self_check.rs:459 orch::unit_brief
- [tested] src/engine/self_check.rs:460 orch::read_claims
- [tested] src/engine/self_check.rs:462 orch::parse::overlaps
- [tested] src/engine/self_check.rs:469 orch::evidence
- [tested] src/engine/self_check.rs:470 orch::derive_state
- [tested] src/engine/self_check.rs:470 orch::needs_accept
- [tested] src/engine/self_check.rs:480 orch::snapshot
- [tested] src/engine/self_check.rs:492 orch::lifecycle::final_matrix
- [tested] src/engine/self_check.rs:494 orch::selfcheck_state
- [tested] src/engine/self_check.rs:495 orch::SelfCheckState::NotRequired
- [tested] src/engine/self_check.rs:495 orch::SelfCheckState::Passed

### [tested] engine → storage

- [tested] src/engine/mod.rs:227 storage::Owner
- [tested] src/engine/mod.rs:228 storage::Owner
- [tested] src/engine/mod.rs:229 storage::SYSTEM_PROJECT
- [tested] src/engine/mod.rs:248 storage::dir
- [tested] src/engine/mod.rs:261 storage::Class
- [tested] src/engine/mod.rs:261 storage::Lease
- [tested] src/engine/mod.rs:261 storage::Ledger
- [tested] src/engine/mod.rs:264 storage::Ledger::open
- [tested] src/engine/mod.rs:267 storage::Class::EngineCopy
- [tested] src/engine/mod.rs:272 storage::ledger::normalize
- [tested] src/engine/mod.rs:287 storage::retention::AuditRecord
- [tested] src/engine/mod.rs:288 storage
- [tested] src/engine/mod.rs:288 storage::Class
- [tested] src/engine/mod.rs:288 storage::EntryState
- [tested] src/engine/mod.rs:288 storage::Ledger
- [tested] src/engine/mod.rs:289 storage::Ledger::open
- [tested] src/engine/mod.rs:291 storage::ledger::normalize
- [tested] src/engine/mod.rs:292 storage::ledger::normalize
- [tested] src/engine/mod.rs:312 storage::ledger::normalize
- [tested] src/engine/mod.rs:321 storage::EntryState::Deleted
- [tested] src/engine/mod.rs:325 storage::Class::EngineCopy
- [tested] src/engine/mod.rs:337 storage::Class::EngineCopy
- [tested] src/engine/mod.rs:369 storage::retention::remove_entry

### [tested] engine → usage

- [tested] src/engine/budgets.rs:125 usage::pools::check
- [tested] src/engine/budgets.rs:139 usage::pools::charge
- [tested] src/engine/calls.rs:9 usage::price
- [tested] src/engine/calls.rs:9 usage::price::CodexUsage
- [tested] src/engine/calls.rs:49 usage::price::codex_usd

### [tested] evolve → base

- [tested] src/evolve/collect.rs:3 base::Failure
- [tested] src/evolve/collect.rs:3 base::Res
- [tested] src/evolve/collect.rs:258 base::Failure::new
- [tested] src/evolve/collect.rs:266 base::Failure::new
- [tested] src/evolve/golden/mod.rs:2 base::Failure
- [tested] src/evolve/golden/mod.rs:2 base::Res
- [tested] src/evolve/golden/mod.rs:2 base::atomic_write
- [tested] src/evolve/golden/mod.rs:82 base::Failure::new
- [tested] src/evolve/golden/mod.rs:462 base::proc::cmd
- [tested] src/evolve/history.rs:1 base
- [tested] src/evolve/history.rs:1 base::Failure
- [tested] src/evolve/history.rs:1 base::Res
- [tested] src/evolve/history.rs:54 base::unique
- [tested] src/evolve/history.rs:59 base::Failure::new
- [tested] src/evolve/history.rs:65 base::Failure::new
- [tested] src/evolve/history.rs:70 base::atomic_write
- [tested] src/evolve/lint.rs:3 base
- [tested] src/evolve/lint.rs:3 base::Failure
- [tested] src/evolve/lint.rs:3 base::Res
- [tested] src/evolve/lint.rs:36 base::slug_for_dir
- [tested] src/evolve/lint.rs:74 base::Failure::new
- [tested] src/evolve/mod.rs:22 base::Failure
- [tested] src/evolve/mod.rs:22 base::Res
- [tested] src/evolve/mod.rs:42 base::Failure::new
- [tested] src/evolve/mod.rs:86 base::Failure::new
- [tested] src/evolve/mod.rs:170 base::Failure::new
- [tested] src/evolve/mod.rs:203 base::axiom_home
- [tested] src/evolve/receipts.rs:1 base
- [tested] src/evolve/receipts.rs:1 base::Failure
- [tested] src/evolve/receipts.rs:1 base::Res
- [tested] src/evolve/receipts.rs:39 base::Failure::new
- [tested] src/evolve/receipts.rs:45 base::Failure::new
- [tested] src/evolve/receipts.rs:59 base::atomic_write
- [tested] src/evolve/repo.rs:1 base
- [tested] src/evolve/repo.rs:1 base::Failure
- [tested] src/evolve/repo.rs:1 base::Res
- [tested] src/evolve/repo.rs:17 base::Failure::new
- [tested] src/evolve/repo.rs:21 base::proc::cmd
- [tested] src/evolve/repo.rs:32 base::Failure::new
- [tested] src/evolve/repo.rs:75 base::Failure::new
- [tested] src/evolve/repo.rs:78 base::Failure::new
- [tested] src/evolve/repo.rs:83 base::Failure::new
- [tested] src/evolve/repo.rs:90 base::Failure::new
- [tested] src/evolve/repo.rs:96 base::Failure::new
- [tested] src/evolve/repo.rs:102 base::Failure::new
- [tested] src/evolve/repo.rs:108 base::Failure::new
- [tested] src/evolve/repo.rs:126 base::Failure::new
- [tested] src/evolve/repo.rs:146 base::Failure::new
- [tested] src/evolve/repo.rs:159 base::atomic_write
- [tested] src/evolve/repo.rs:167 base::Failure::new

### [tested] evolve → engine

- [tested] src/evolve/receipts.rs:97 engine::build_id

### [tested] evolve → goal

- [tested] src/evolve/collect.rs:4 goal::Goal
- [tested] src/evolve/mod.rs:23 goal
- [tested] src/evolve/mod.rs:174 goal::load
- [tested] src/evolve/receipts.rs:113 goal::load

### [tested] evolve → memory

- [tested] src/evolve/lint.rs:4 memory::lint
- [tested] src/evolve/lint.rs:4 memory::lint::Problem
- [tested] src/evolve/lint.rs:140 memory::lint::check_quotes
- [tested] src/evolve/lint.rs:167 memory::lint::normalize
- [tested] src/evolve/lint.rs:185 memory::lint::check_quotes

### [tested] evolve → orch

- [tested] src/evolve/collect.rs:5 orch::handoff::Handoff
- [tested] src/evolve/collect.rs:663 orch::wish_stores
- [tested] src/evolve/receipts.rs:116 orch::store_for_goal
- [tested] src/evolve/receipts.rs:117 orch::receipts::read_runs

### [tested] evolve → session

- [tested] src/evolve/mod.rs:23 session
- [tested] src/evolve/mod.rs:80 session::Config
- [tested] src/evolve/mod.rs:143 session::wait::run_observing
- [tested] src/evolve/mod.rs:151 session::run::Launch::default

### [tested] evolve → storage

- [tested] src/evolve/collect.rs:74 storage::archive::list
- [tested] src/evolve/collect.rs:145 storage::archive::archived_path
- [tested] src/evolve/collect.rs:209 storage::archive::read
- [tested] src/evolve/collect.rs:231 storage::archive::read
- [tested] src/evolve/collect.rs:306 storage::archive::exists
- [tested] src/evolve/collect.rs:311 storage::archive::exists
- [tested] src/evolve/collect.rs:378 storage::archive::exists
- [tested] src/evolve/collect.rs:481 storage::archive::read_to_string
- [tested] src/evolve/collect.rs:603 storage::archive::exists
- [tested] src/evolve/collect.rs:672 storage::archive::exists
- [tested] src/evolve/collect.rs:676 storage::archive::read_to_string

### [tested] evolve → usage

- [tested] src/evolve/collect.rs:6 usage
- [tested] src/evolve/collect.rs:6 usage::Warning
- [tested] src/evolve/collect.rs:265 usage::DAY_MS
- [tested] src/evolve/collect.rs:273 usage::Locations
- [tested] src/evolve/collect.rs:278 usage::chronos_period
- [tested] src/evolve/collect.rs:302 usage::transcript_dir_name
- [tested] src/evolve/collect.rs:322 usage::Warning::ContextHigh
- [tested] src/evolve/collect.rs:335 usage::Warning::CacheRewritesAfterGap
- [tested] src/evolve/collect.rs:349 usage::Warning::LargeFileRead
- [tested] src/evolve/collect.rs:363 usage::Warning::CopiedHistoryNotSeparable
- [tested] src/evolve/collect.rs:675 usage::chronos_sessions
- [tested] src/evolve/digest.rs:2 usage
- [tested] src/evolve/digest.rs:147 usage::Period
- [tested] src/evolve/mod.rs:23 usage
- [tested] src/evolve/mod.rs:53 usage::chronos_period
- [tested] src/evolve/mod.rs:54 usage::Locations
- [tested] src/evolve/mod.rs:204 usage::Locations::from_env

### [tested] goal → base

- [tested] src/goal/batch.rs:1 base::Failure
- [tested] src/goal/batch.rs:1 base::Res
- [tested] src/goal/batch.rs:1 base::proc
- [tested] src/goal/batch.rs:66 base::Failure::new
- [tested] src/goal/batch.rs:73 base::Failure::new
- [tested] src/goal/batch.rs:118 base::proc::pid_alive
- [tested] src/goal/mod.rs:1 base
- [tested] src/goal/mod.rs:1 base::Failure
- [tested] src/goal/mod.rs:1 base::Res
- [tested] src/goal/mod.rs:78 base::Failure::new
- [tested] src/goal/mod.rs:86 base::Failure::new
- [tested] src/goal/mod.rs:93 base::Failure::new
- [tested] src/goal/mod.rs:107 base::atomic_write
- [tested] src/goal/mod.rs:117 base::Failure::new
- [tested] src/goal/mod.rs:135 base::slug_for_dir
- [tested] src/goal/mod.rs:274 base::Failure::new
- [tested] src/goal/mod.rs:285 base::Failure::new
- [tested] src/goal/mod.rs:289 base::Failure::new
- [tested] src/goal/mod.rs:336 base::Failure::new
- [tested] src/goal/mod.rs:371 base::Failure::new
- [tested] src/goal/mod.rs:395 base::Failure::new
- [tested] src/goal/mod.rs:425 base::Failure::new
- [tested] src/goal/mod.rs:444 base::Failure::new
- [tested] src/goal/mod.rs:452 base::Failure::new
- [tested] src/goal/mod.rs:497 base::Failure::new
- [tested] src/goal/mod.rs:503 base::Failure::new
- [tested] src/goal/mod.rs:509 base::Failure::new
- [tested] src/goal/mod.rs:516 base::Failure::new
- [tested] src/goal/mod.rs:526 base::Failure::new
- [tested] src/goal/mod.rs:548 base::Failure::new

### [tested] goal → orch

- [tested] src/goal/mod.rs:110 orch::StoreLock
- [tested] src/goal/mod.rs:113 orch::lock_store
- [tested] src/goal/mod.rs:291 orch::store_for_goal
- [tested] src/goal/mod.rs:292 orch::events::append_event
- [tested] src/goal/mod.rs:533 orch::done_gate
- [tested] src/goal/mod.rs:534 orch::store_for_goal
- [tested] src/goal/mod.rs:542 orch::store_for_goal
- [tested] src/goal/mod.rs:543 orch::pending_handoffs
- [tested] src/goal/mod.rs:546 orch::stalled_out
- [tested] src/goal/mod.rs:550 orch::handoff_blocker
- [tested] src/goal/mod.rs:556 orch::handoff_path
- [tested] src/goal/mod.rs:830 orch::store_for_goal [test]
- [tested] src/goal/mod.rs:831 orch::events::read_events [test]
- [tested] src/goal/mod.rs:838 orch::events::read_events [test]
- [tested] src/goal/progress.rs:29 orch::store_for_goal

### [tested] goal → storage

- [tested] src/goal/mod.rs:225 storage::preflight::REASON
- [tested] src/goal/mod.rs:236 storage::preflight::REASON
- [tested] src/goal/mod.rs:259 storage::preflight::Probe
- [tested] src/goal/mod.rs:261 storage::Policy
- [tested] src/goal/mod.rs:261 storage::preflight
- [tested] src/goal/mod.rs:267 storage::preflight::REASON
- [tested] src/goal/mod.rs:275 storage::Policy::load
- [tested] src/goal/mod.rs:276 storage::preflight::need
- [tested] src/goal/mod.rs:278 storage::preflight::Kind::Wish
- [tested] src/goal/mod.rs:283 storage::preflight::Kind::Wish
- [tested] src/goal/mod.rs:283 storage::preflight::check
- [tested] src/goal/mod.rs:285 storage::preflight::REASON
- [tested] src/goal/mod.rs:287 storage::preflight::Kind::Wish
- [tested] src/goal/mod.rs:287 storage::preflight::check
- [tested] src/goal/mod.rs:289 storage::preflight::REASON
- [tested] src/goal/mod.rs:294 storage::preflight::EVENT_DISK_RESUMED
- [tested] src/goal/mod.rs:664 storage::preflight::REASON
- [tested] src/goal/mod.rs:666 storage::preflight::REASON
- [tested] src/goal/mod.rs:692 storage::preflight [test]
- [tested] src/goal/mod.rs:692 storage::preflight::Probe [test]
- [tested] src/goal/mod.rs:833 storage::preflight::EVENT_DISK_RESUMED [test]

### [tested] graph → base

- [tested] src/graph/aliases.rs:1 base::Failure
- [tested] src/graph/aliases.rs:1 base::Res
- [tested] src/graph/aliases.rs:21 base::Failure::new
- [tested] src/graph/aliases.rs:29 base::Failure::new
- [tested] src/graph/code/index/files.rs:91 base::proc::cmd
- [tested] src/graph/code/index/sync.rs:3 base::Failure
- [tested] src/graph/code/index/sync.rs:3 base::Res
- [tested] src/graph/code/index/sync.rs:68 base::Failure::new
- [tested] src/graph/conflicts.rs:2 base::Failure
- [tested] src/graph/conflicts.rs:2 base::Res
- [tested] src/graph/conflicts.rs:48 base::Failure::new
- [tested] src/graph/constraints.rs:9 base::Failure
- [tested] src/graph/constraints.rs:9 base::Res
- [tested] src/graph/constraints.rs:70 base::Failure::new
- [tested] src/graph/constraints.rs:76 base::Failure::new
- [tested] src/graph/desktop.rs:2 base::Failure
- [tested] src/graph/desktop.rs:2 base::Res
- [tested] src/graph/desktop.rs:65 base::Failure::new
- [tested] src/graph/desktop.rs:73 base::Failure::new
- [tested] src/graph/desktop.rs:122 base::Failure::new
- [tested] src/graph/desktop.rs:123 base::Failure::new
- [tested] src/graph/desktop.rs:124 base::Failure::new
- [tested] src/graph/desktop.rs:147 base::Failure::new
- [tested] src/graph/desktop.rs:148 base::Failure::new
- [tested] src/graph/desktop.rs:149 base::Failure::new
- [tested] src/graph/desktop.rs:160 base::Failure::new
- [tested] src/graph/dream/mod.rs:2 base
- [tested] src/graph/dream/mod.rs:2 base::Failure
- [tested] src/graph/dream/mod.rs:2 base::Res
- [tested] src/graph/dream/mod.rs:43 base::Failure::new
- [tested] src/graph/dream/mod.rs:124 base::Failure::new
- [tested] src/graph/dream/mod.rs:235 base::require_slug
- [tested] src/graph/dream/mod.rs:241 base::Failure::new
- [tested] src/graph/dream/mod.rs:752 base::require_slug
- [tested] src/graph/dream/mod.rs:755 base::axiom_home
- [tested] src/graph/feedback.rs:4 base::Failure
- [tested] src/graph/feedback.rs:4 base::Res
- [tested] src/graph/feedback.rs:32 base::Failure::new
- [tested] src/graph/feedback.rs:72 base::Failure::new
- [tested] src/graph/feedback.rs:200 base::Failure::new
- [tested] src/graph/ingest/mod.rs:7 base::Failure
- [tested] src/graph/ingest/mod.rs:7 base::Res
- [tested] src/graph/ingest/mod.rs:77 base::Failure::new
- [tested] src/graph/ingest/mod.rs:78 base::Failure::new
- [tested] src/graph/ingest/mod.rs:82 base::Failure::new
- [tested] src/graph/ingest/orch.rs:11 base::proc::cmd
- [tested] src/graph/ingest/research.rs:92 base::require_slug
- [tested] src/graph/launch.rs:11 base::Failure
- [tested] src/graph/launch.rs:11 base::Res
- [tested] src/graph/launch.rs:30 base::Failure::new
- [tested] src/graph/lint.rs:6 base::Failure
- [tested] src/graph/lint.rs:6 base::Res
- [tested] src/graph/lint.rs:14 base::Failure::new
- [tested] src/graph/measure.rs:3 base::Failure
- [tested] src/graph/measure.rs:3 base::Res
- [tested] src/graph/measure.rs:67 base::Failure::new
- [tested] src/graph/measure.rs:170 base::Failure::new
- [tested] src/graph/query.rs:7 base::Failure
- [tested] src/graph/query.rs:7 base::Res
- [tested] src/graph/query.rs:77 base::Failure::new
- [tested] src/graph/store.rs:2 base::Failure
- [tested] src/graph/store.rs:2 base::Res
- [tested] src/graph/store.rs:11 base::Failure::new
- [tested] src/graph/store.rs:14 base::Failure::new
- [tested] src/graph/store.rs:30 base::proc::cmd

### [tested] graph → codex

- [tested] src/graph/dream/mod.rs:3 codex::AppServer
- [tested] src/graph/dream/mod.rs:3 codex::RunRequest

### [tested] graph → council

- [tested] src/graph/feedback.rs:5 council::Council

### [tested] graph → engine

- [tested] src/graph/feedback.rs:6 engine::kinds
- [tested] src/graph/feedback.rs:115 engine::kinds::INTERJECTION_APPLIED
- [tested] src/graph/feedback.rs:116 engine::kinds::INTERJECTION_DECLINED
- [tested] src/graph/feedback.rs:117 engine::kinds::ADJUDICATION_OVERTURNED
- [tested] src/graph/feedback.rs:127 engine::kinds::INTERJECTION_APPLIED
- [tested] src/graph/feedback.rs:127 engine::kinds::INTERJECTION_DECLINED
- [tested] src/graph/feedback.rs:138 engine::kinds::INTERJECTION_RECEIVED
- [tested] src/graph/feedback.rs:154 engine::kinds::ADJUDICATION_OVERTURNED
- [tested] src/graph/feedback.rs:167 engine::kinds::INTERJECTION_APPLIED

### [tested] graph → goal

- [tested] src/graph/conflicts.rs:446 goal::load
- [tested] src/graph/feedback.rs:7 goal::Goal
- [tested] src/graph/ingest/research.rs:68 goal::Goal
- [tested] src/graph/launch.rs:183 goal::Goal

### [tested] graph → memory

- [tested] src/graph/dream/mod.rs:5 memory::lint
- [tested] src/graph/dream/mod.rs:443 memory::lint::normalize
- [tested] src/graph/dream/mod.rs:444 memory::lint::normalize
- [tested] src/graph/dream/mod.rs:445 memory::lint::normalize
- [tested] src/graph/dream/mod.rs:510 memory::lint::check_quotes
- [tested] src/graph/lint.rs:7 memory::lint::Problem
- [tested] src/graph/measure.rs:10 memory::Memory
- [tested] src/graph/measure.rs:10 memory::Record
- [tested] src/graph/measure.rs:146 memory::Memory::open
- [tested] src/graph/store.rs:144 memory::Memory::open

### [tested] graph → orch

- [tested] src/graph/conflicts.rs:4 orch
- [tested] src/graph/conflicts.rs:170 orch::Module
- [tested] src/graph/conflicts.rs:266 orch::Module
- [tested] src/graph/conflicts.rs:277 orch::Module
- [tested] src/graph/conflicts.rs:278 orch::Module
- [tested] src/graph/conflicts.rs:287 orch::Module
- [tested] src/graph/conflicts.rs:288 orch::Module
- [tested] src/graph/conflicts.rs:297 orch::Module
- [tested] src/graph/conflicts.rs:298 orch::Module
- [tested] src/graph/conflicts.rs:434 orch::is_wish_id
- [tested] src/graph/conflicts.rs:464 orch::Module
- [tested] src/graph/conflicts.rs:465 orch::Module
- [tested] src/graph/feedback.rs:8 orch
- [tested] src/graph/feedback.rs:108 orch::events::read_events
- [tested] src/graph/feedback.rs:191 orch::wish_store
- [tested] src/graph/feedback.rs:244 orch::wish_stores
- [tested] src/graph/feedback.rs:245 orch::wish_of_store
- [tested] src/graph/feedback.rs:249 orch::read_units
- [tested] src/graph/feedback.rs:250 orch::evidence
- [tested] src/graph/feedback.rs:251 orch::findings::waivers
- [tested] src/graph/feedback.rs:255 orch::findings::read_verdict
- [tested] src/graph/ingest/orch.rs:3 orch
- [tested] src/graph/ingest/orch.rs:123 orch::read_units
- [tested] src/graph/ingest/orch.rs:124 orch::read_claims
- [tested] src/graph/ingest/orch.rs:134 orch::parse_map
- [tested] src/graph/ingest/orch.rs:180 orch::covers
- [tested] src/graph/ingest/orch.rs:236 orch::evidence
- [tested] src/graph/ingest/orch.rs:237 orch::waivers
- [tested] src/graph/ingest/orch.rs:350 orch::read_verdict
- [tested] src/graph/ingest/orch.rs:422 orch::read_handoff
- [tested] src/graph/ingest/orch.rs:423 orch::handoff_path
- [tested] src/graph/ingest/orch.rs:435 orch::read_handoff
- [tested] src/graph/launch.rs:187 orch::store_for_goal
- [tested] src/graph/measure.rs:11 orch
- [tested] src/graph/measure.rs:117 orch::wish_store
- [tested] src/graph/measure.rs:119 orch::wish_store
- [tested] src/graph/measure.rs:202 orch::wish_store

### [tested] graph → usage

- [tested] src/graph/dream/mod.rs:6 usage::CodexTokens

### [tested] hook → base

- [tested] src/hook/mod.rs:2 base
- [tested] src/hook/mod.rs:337 base::require_slug
- [tested] src/hook/mod.rs:346 base::Failure::new
- [tested] src/hook/mod.rs:347 base::atomic_write
- [tested] src/hook/mod.rs:348 base::Failure::new
- [tested] src/hook/mod.rs:379 base::atomic_write
- [tested] src/hook/mod.rs:448 base::Failure::new
- [tested] src/hook/mod.rs:449 base::atomic_write
- [tested] src/hook/mod.rs:450 base::Failure::new
- [tested] src/hook/mod.rs:707 base::atomic_write
- [tested] src/hook/mod.rs:1216 base::data_home
- [tested] src/hook/review.rs:4 base
- [tested] src/hook/review.rs:68 base::require_slug

### [tested] hook → engine

- [tested] src/hook/mod.rs:2 engine
- [tested] src/hook/mod.rs:773 engine::interjections::submit
- [tested] src/hook/mod.rs:865 engine::budgets::role_for_agent
- [tested] src/hook/mod.rs:871 engine::budgets::check
- [tested] src/hook/mod.rs:916 engine::policy::load
- [tested] src/hook/mod.rs:1173 engine::check_plugin

### [tested] hook → goal

- [tested] src/hook/mod.rs:3 goal
- [tested] src/hook/mod.rs:3 goal::Goal
- [tested] src/hook/mod.rs:758 goal::load
- [tested] src/hook/mod.rs:760 goal::open
- [tested] src/hook/mod.rs:776 goal::load
- [tested] src/hook/mod.rs:777 goal::interject
- [tested] src/hook/mod.rs:790 goal::load
- [tested] src/hook/mod.rs:820 goal::load
- [tested] src/hook/mod.rs:824 goal::progress::block_stop
- [tested] src/hook/mod.rs:867 goal::load
- [tested] src/hook/mod.rs:884 goal::load
- [tested] src/hook/mod.rs:890 goal::load
- [tested] src/hook/mod.rs:916 goal::load
- [tested] src/hook/mod.rs:955 goal::load
- [tested] src/hook/mod.rs:1116 goal::mark_asked
- [tested] src/hook/mod.rs:1127 goal::mark_dispatched
- [tested] src/hook/review.rs:4 goal
- [tested] src/hook/review.rs:228 goal::load

### [tested] hook → graph

- [tested] src/hook/mod.rs:766 graph::launch::inject_once

### [tested] hook → orch

- [tested] src/hook/mod.rs:4 orch::Handoff
- [tested] src/hook/mod.rs:214 orch::pending_handoffs
- [tested] src/hook/mod.rs:219 orch::handoff_blocker
- [tested] src/hook/mod.rs:229 orch::done_gate
- [tested] src/hook/mod.rs:338 orch::pack_path
- [tested] src/hook/mod.rs:341 orch::with_lock
- [tested] src/hook/mod.rs:361 orch::store_for
- [tested] src/hook/mod.rs:365 orch::read_units
- [tested] src/hook/mod.rs:372 orch::with_lock
- [tested] src/hook/mod.rs:390 orch::store_for
- [tested] src/hook/mod.rs:393 orch::store_for_goal
- [tested] src/hook/mod.rs:403 orch::parse_map
- [tested] src/hook/mod.rs:427 orch::parse_brief
- [tested] src/hook/mod.rs:438 orch::covers
- [tested] src/hook/mod.rs:440 orch::with_lock
- [tested] src/hook/mod.rs:454 orch::read_units
- [tested] src/hook/mod.rs:471 orch::covers
- [tested] src/hook/mod.rs:476 orch::covers
- [tested] src/hook/mod.rs:535 orch::resume_text
- [tested] src/hook/mod.rs:556 orch::map_modules
- [tested] src/hook/mod.rs:590 orch::pending_handoffs
- [tested] src/hook/mod.rs:620 orch::stalled_out
- [tested] src/hook/mod.rs:632 orch::handoff_text
- [tested] src/hook/mod.rs:637 orch::digest
- [tested] src/hook/mod.rs:643 orch::MAX_RESUME
- [tested] src/hook/mod.rs:648 orch::anchor_text
- [tested] src/hook/mod.rs:650 orch::Anchor
- [tested] src/hook/mod.rs:660 orch::offer_handoff
- [tested] src/hook/mod.rs:672 orch::pending_handoffs
- [tested] src/hook/mod.rs:681 orch::handoff_header
- [tested] src/hook/mod.rs:683 orch::take_delivered
- [tested] src/hook/mod.rs:709 orch::anchor_text
- [tested] src/hook/mod.rs:711 orch::Anchor
- [tested] src/hook/mod.rs:899 orch::pending_handoffs
- [tested] src/hook/mod.rs:902 orch::lifecycle::scheduler::claimed_modules
- [tested] src/hook/mod.rs:975 orch::review_verdict_path
- [tested] src/hook/mod.rs:1002 orch::pack_path
- [tested] src/hook/review.rs:6 orch
- [tested] src/hook/review.rs:7 orch::summary
- [tested] src/hook/review.rs:7 orch::summary::Next
- [tested] src/hook/review.rs:7 orch::summary::Outcome
- [tested] src/hook/review.rs:89 orch::summary::one_line
- [tested] src/hook/review.rs:96 orch::review_verdict_path
- [tested] src/hook/review.rs:98 orch::parse_verdict
- [tested] src/hook/review.rs:99 orch::evidence
- [tested] src/hook/review.rs:100 orch::pack_path
- [tested] src/hook/review.rs:104 orch::passes
- [tested] src/hook/review.rs:105 orch::record_review
- [tested] src/hook/review.rs:119 orch::run
- [tested] src/hook/review.rs:137 orch::review_verdict_path
- [tested] src/hook/review.rs:139 orch::parse_verdict
- [tested] src/hook/review.rs:140 orch::read_units
- [tested] src/hook/review.rs:158 orch::pack_path
- [tested] src/hook/review.rs:164 orch::summary::Next::Wait
- [tested] src/hook/review.rs:164 orch::summary::next_for
- [tested] src/hook/review.rs:166 orch::summary::verdict_counts
- [tested] src/hook/review.rs:192 orch::Severity::Blocker

### [tested] hook → usage

- [tested] src/hook/context.rs:105 usage::call_usage

### [tested] host → base

- [tested] src/host/mod.rs:3 base::Failure
- [tested] src/host/mod.rs:3 base::Res
- [tested] src/host/mod.rs:157 base::Failure::new
- [tested] src/host/mod.rs:160 base::Failure::new
- [tested] src/host/mod.rs:233 base::Failure::new
- [tested] src/host/mod.rs:238 base::Failure::new
- [tested] src/host/mod.rs:240 base::Failure::new
- [tested] src/host/mod.rs:243 base::Failure::new
- [tested] src/host/mod.rs:260 base::Failure::new
- [tested] src/host/mod.rs:261 base::Failure::new
- [tested] src/host/mod.rs:307 base::proc::cmd [test]

### [tested] host → council

- [tested] src/host/mod.rs:23 council::Budgets

### [tested] host → session

- [tested] src/host/mod.rs:4 session
- [tested] src/host/mod.rs:4 session::Config
- [tested] src/host/mod.rs:4 session::Writer
- [tested] src/host/mod.rs:4 session::content_text
- [tested] src/host/mod.rs:4 session::tool_label
- [tested] src/host/mod.rs:165 session::wish_text
- [tested] src/host/mod.rs:166 session::Launch
- [tested] src/host/mod.rs:171 session::Launch::default
- [tested] src/host/mod.rs:173 session::spawn_with
- [tested] src/host/mod.rs:191 session::resume_target
- [tested] src/host/mod.rs:192 session::spawn
- [tested] src/host/mod.rs:195 session::Spawned
- [tested] src/host/mod.rs:204 session::drive
- [tested] src/host/mod.rs:243 session::send

### [tested] host → storage

- [tested] src/host/mod.rs:134 storage::preflight::EVENT_DISK_PAUSE

### [tested] host → usage

- [tested] src/host/mod.rs:35 usage::quota::ProviderQuota
- [tested] src/host/mod.rs:127 usage::quota::parse_claude_event
- [tested] src/host/mod.rs:284 usage::quota::Window [test]
- [tested] src/host/mod.rs:284 usage::quota::WindowKind [test]
- [tested] src/host/mod.rs:414 usage::quota::WindowKind::FiveHour [test]
- [tested] src/host/mod.rs:424 usage::quota::WindowKind::Weekly [test]

### [tested] laya → base

- [tested] src/laya/curate/mod.rs:2 base::Failure
- [tested] src/laya/curate/mod.rs:2 base::Res
- [tested] src/laya/curate/mod.rs:29 base::Failure::new
- [tested] src/laya/curate/mod.rs:32 base::Failure::new
- [tested] src/laya/curate/mod.rs:36 base::Failure::new
- [tested] src/laya/curate/mod.rs:363 base::atomic_write
- [tested] src/laya/curate/mod.rs:367 base::atomic_write
- [tested] src/laya/curate/mod.rs:393 base::atomic_write
- [tested] src/laya/infer/mod.rs:4 base::Failure
- [tested] src/laya/infer/mod.rs:4 base::Res
- [tested] src/laya/infer/mod.rs:39 base::Failure::new
- [tested] src/laya/infer/mod.rs:98 base::Failure::new
- [tested] src/laya/infer/mod.rs:128 base::Failure::new
- [tested] src/laya/infer/mod.rs:163 base::Failure::new
- [tested] src/laya/infer/mod.rs:176 base::Failure::new
- [tested] src/laya/infer/mod.rs:257 base::Failure::new
- [tested] src/laya/infer/mod.rs:298 base::Failure::new
- [tested] src/laya/infer/mod.rs:304 base::Failure::new
- [tested] src/laya/infer/mod.rs:305 base::Failure::new
- [tested] src/laya/infer/mod.rs:313 base::Failure::new
- [tested] src/laya/infer/mod.rs:338 base::Failure::new
- [tested] src/laya/infer/mod.rs:357 base::Failure::new
- [tested] src/laya/mod.rs:13 base::data_home
- [tested] src/laya/ort/artifacts.rs:1 base::Failure
- [tested] src/laya/ort/artifacts.rs:1 base::Res
- [tested] src/laya/ort/artifacts.rs:1 base::atomic_write
- [tested] src/laya/ort/artifacts.rs:22 base::Failure::new
- [tested] src/laya/ort/artifacts.rs:42 base::Failure::new
- [tested] src/laya/ort/artifacts.rs:44 base::Failure::new
- [tested] src/laya/ort/artifacts.rs:61 base::Failure::new
- [tested] src/laya/ort/artifacts.rs:68 base::Failure::new
- [tested] src/laya/ort/artifacts.rs:74 base::Failure::new
- [tested] src/laya/ort/artifacts.rs:95 base::Failure::new
- [tested] src/laya/ort/artifacts.rs:126 base::Failure::new
- [tested] src/laya/ort/artifacts.rs:128 base::Failure::new
- [tested] src/laya/ort/runtime.rs:5 base::Failure
- [tested] src/laya/ort/runtime.rs:5 base::Res
- [tested] src/laya/ort/runtime.rs:63 base::Failure::new
- [tested] src/laya/ort/runtime.rs:82 base::Failure::new
- [tested] src/laya/ort/runtime.rs:91 base::Failure::new
- [tested] src/laya/ort/runtime.rs:95 base::Failure::new
- [tested] src/laya/ort/runtime.rs:108 base::Failure::new
- [tested] src/laya/ort/runtime.rs:115 base::Failure::new
- [tested] src/laya/ort/session.rs:5 base::Failure
- [tested] src/laya/ort/session.rs:5 base::Res
- [tested] src/laya/ort/session.rs:44 base::Failure::new
- [tested] src/laya/pipeline.rs:1 base::Failure
- [tested] src/laya/pipeline.rs:1 base::Res
- [tested] src/laya/pipeline.rs:276 base::Failure::new
- [tested] src/laya/pipeline.rs:281 base::Failure::new
- [tested] src/laya/pipeline.rs:321 base::today
- [tested] src/laya/pipeline.rs:331 base::Failure::new
- [tested] src/laya/pipeline.rs:382 base::today
- [tested] src/laya/pipeline.rs:386 base::Failure::new
- [tested] src/laya/router/record.rs:1 base::Failure
- [tested] src/laya/router/record.rs:1 base::Res
- [tested] src/laya/router/record.rs:92 base::Failure::new
- [tested] src/laya/router/record.rs:97 base::Failure::new
- [tested] src/laya/router/record.rs:106 base::Failure::new
- [tested] src/laya/router/record.rs:107 base::atomic_write
- [tested] src/laya/router/record.rs:129 base::Failure::new
- [tested] src/laya/shadow/mod.rs:2 base::Failure
- [tested] src/laya/shadow/mod.rs:2 base::Res
- [tested] src/laya/shadow/mod.rs:20 base::Failure::new
- [tested] src/laya/shadow/mod.rs:23 base::Failure::new
- [tested] src/laya/shadow/mod.rs:194 base::Failure::new
- [tested] src/laya/shadow/mod.rs:201 base::atomic_write
- [tested] src/laya/shadow/mod.rs:251 base::atomic_write
- [tested] src/laya/shadow/mod.rs:271 base::Failure::new
- [tested] src/laya/shadow/mod.rs:277 base::Failure::new
- [tested] src/laya/shadow/mod.rs:283 base::Failure::new
- [tested] src/laya/shadow/mod.rs:291 base::Failure::new
- [tested] src/laya/shadow/mod.rs:293 base::Failure::new
- [tested] src/laya/tokenizer/mod.rs:9 base::Failure
- [tested] src/laya/tokenizer/mod.rs:9 base::Res
- [tested] src/laya/tokenizer/mod.rs:16 base::Failure::new
- [tested] src/laya/tokenizer/mod.rs:19 base::Failure::new
- [tested] src/laya/tokenizer/normalize.rs:2 base::Res
- [tested] src/laya/tokenizer/pretokenize.rs:2 base::Res
- [tested] src/laya/train/mod.rs:2 base::Failure
- [tested] src/laya/train/mod.rs:2 base::Res
- [tested] src/laya/train/mod.rs:2 base::proc
- [tested] src/laya/train/mod.rs:63 base::Failure::new
- [tested] src/laya/train/mod.rs:94 base::Failure::new
- [tested] src/laya/train/mod.rs:150 base::proc::kill_tree
- [tested] src/laya/train/mod.rs:151 base::Failure::new
- [tested] src/laya/train/mod.rs:154 base::proc::kill_tree
- [tested] src/laya/train/mod.rs:155 base::Failure::new
- [tested] src/laya/train/mod.rs:161 base::proc::kill_tree
- [tested] src/laya/train/mod.rs:176 base::proc::command
- [tested] src/laya/train/mod.rs:181 base::proc::spawn_group
- [tested] src/laya/train/mod.rs:212 base::proc::command
- [tested] src/laya/train/mod.rs:217 base::proc::spawn_group
- [tested] src/laya/train/mod.rs:236 base::Failure::new
- [tested] src/laya/train/mod.rs:283 base::Failure::new
- [tested] src/laya/train/mod.rs:290 base::proc::command
- [tested] src/laya/train/mod.rs:294 base::proc::spawn_group
- [tested] src/laya/train/mod.rs:333 base::Failure::new

### [tested] laya → engine

- [tested] src/laya/router/observer.rs:83 engine::build_id

### [tested] laya → evolve

- [tested] src/laya/shadow/mod.rs:298 evolve::repo::check
- [tested] src/laya/shadow/mod.rs:304 evolve::repo::create_branch

### [tested] laya → goal

- [tested] src/laya/router/observer.rs:201 goal::load

### [tested] laya → orch

- [tested] src/laya/curate/mod.rs:40 orch::store::lock_store
- [tested] src/laya/router/observer.rs:214 orch::Verdict
- [tested] src/laya/router/observer.rs:227 orch::Severity::Blocker
- [tested] src/laya/router/observer.rs:228 orch::Severity::Major
- [tested] src/laya/router/observer.rs:229 orch::Severity::Minor
- [tested] src/laya/router/observer.rs:232 orch::Needs::Smoke
- [tested] src/laya/router/observer.rs:233 orch::Needs::Manual
- [tested] src/laya/router/record.rs:128 orch::store::lock_store
- [tested] src/laya/shadow/mod.rs:301 orch::store::lock_store
- [tested] src/laya/shadow/mod.rs:331 orch::store::lock_store

### [tested] laya → usage

- [tested] src/laya/pipeline.rs:137 usage::laya::record
- [tested] src/laya/pipeline.rs:309 usage::laya::cli_text
- [tested] src/laya/router/observer.rs:97 usage::laya::UsageEvent
- [tested] src/laya/router/observer.rs:107 usage::laya::record
- [tested] src/laya/train/mod.rs:4 usage::laya::UsageEvent

### [tested] linux → base

- [tested] src/linux/mod.rs:1 base
- [tested] src/linux/mod.rs:1 base::Failure
- [tested] src/linux/mod.rs:1 base::Res
- [tested] src/linux/mod.rs:21 base::require_directory
- [tested] src/linux/mod.rs:23 base::Failure::new
- [tested] src/linux/mod.rs:43 base::proc::command
- [tested] src/linux/mod.rs:49 base::Failure::new
- [tested] src/linux/mod.rs:67 base::proc::kill_tree
- [tested] src/linux/mod.rs:69 base::Failure::new
- [tested] src/linux/mod.rs:75 base::proc::kill_tree
- [tested] src/linux/mod.rs:76 base::Failure::new

### [tested] memory → base

- [tested] src/memory/mod.rs:2 base
- [tested] src/memory/mod.rs:2 base::Failure
- [tested] src/memory/mod.rs:2 base::Res
- [tested] src/memory/mod.rs:38 base::Failure::new
- [tested] src/memory/mod.rs:143 base::require_slug
- [tested] src/memory/mod.rs:152 base::Failure::new
- [tested] src/memory/mod.rs:159 base::Failure::new
- [tested] src/memory/mod.rs:163 base::Failure::new
- [tested] src/memory/mod.rs:181 base::Failure::new
- [tested] src/memory/mod.rs:187 base::Failure::new
- [tested] src/memory/mod.rs:201 base::Failure::new
- [tested] src/memory/mod.rs:207 base::Failure::new
- [tested] src/memory/mod.rs:214 base::Failure::new
- [tested] src/memory/mod.rs:290 base::Failure::new
- [tested] src/memory/mod.rs:325 base::Failure::new
- [tested] src/memory/mod.rs:367 base::Failure::new
- [tested] src/memory/mod.rs:377 base::Failure::new
- [tested] src/memory/mod.rs:392 base::Failure::new
- [tested] src/memory/mod.rs:401 base::Failure::new
- [tested] src/memory/mod.rs:404 base::Failure::new
- [tested] src/memory/mod.rs:433 base::Failure::new
- [tested] src/memory/mod.rs:439 base::require_slug
- [tested] src/memory/mod.rs:453 base::today
- [tested] src/memory/mod.rs:476 base::require_slug
- [tested] src/memory/mod.rs:546 base::Failure::new

### [tested] memory → graph

- [tested] src/memory/mod.rs:127 graph::store::migrate
- [tested] src/memory/mod.rs:139 graph::TypedWrite
- [tested] src/memory/mod.rs:142 graph::TypedWrite
- [tested] src/memory/mod.rs:250 graph::store::apply_typed
- [tested] src/memory/mod.rs:270 graph::store::apply_typed
- [tested] src/memory/mod.rs:528 graph::lint::check
- [tested] src/memory/mod.rs:529 graph::GraphStore::open_existing

### [tested] memory → orch

- [tested] src/memory/mod.rs:3 orch::covers
- [tested] src/memory/mod.rs:3 orch::read_units
- [tested] src/memory/mod.rs:3 orch::store_for
- [tested] src/memory/mod.rs:3 orch::unit_brief

### [tested] modes → base

- [tested] src/modes/api.rs:2 base::Res
- [tested] src/modes/chat.rs:12 base::Failure
- [tested] src/modes/chat.rs:12 base::Res
- [tested] src/modes/chat.rs:118 base::Failure::new
- [tested] src/modes/launch.rs:2 base::Res
- [tested] src/modes/plaza/access.rs:2 base
- [tested] src/modes/plaza/access.rs:2 base::Failure
- [tested] src/modes/plaza/access.rs:2 base::Res
- [tested] src/modes/plaza/access.rs:31 base::Failure::new
- [tested] src/modes/plaza/access.rs:34 base::require_slug
- [tested] src/modes/plaza/access.rs:38 base::atomic_write
- [tested] src/modes/plaza/access.rs:67 base::Failure::new
- [tested] src/modes/plaza/access.rs:82 base::atomic_write
- [tested] src/modes/plaza/mod.rs:8 base
- [tested] src/modes/plaza/mod.rs:8 base::Failure
- [tested] src/modes/plaza/mod.rs:8 base::Res
- [tested] src/modes/plaza/mod.rs:52 base::require_slug
- [tested] src/modes/plaza/mod.rs:58 base::Failure::new
- [tested] src/modes/plaza/mod.rs:68 base::Failure::new
- [tested] src/modes/plaza/mod.rs:166 base::Failure::new
- [tested] src/modes/plaza/mod.rs:172 base::Failure::new
- [tested] src/modes/plaza/mod.rs:276 base::Failure::new
- [tested] src/modes/plaza/mod.rs:311 base::Failure::new
- [tested] src/modes/plaza/pins.rs:3 base
- [tested] src/modes/plaza/pins.rs:3 base::Failure
- [tested] src/modes/plaza/pins.rs:3 base::Res
- [tested] src/modes/plaza/pins.rs:49 base::Failure::new
- [tested] src/modes/plaza/pins.rs:53 base::require_slug
- [tested] src/modes/plaza/pins.rs:93 base::Failure::new
- [tested] src/modes/plaza/pins.rs:119 base::unique
- [tested] src/modes/plaza/pins.rs:128 base::now_iso
- [tested] src/modes/plaza/pins.rs:159 base::require_slug
- [tested] src/modes/plaza/router.rs:2 base::Failure
- [tested] src/modes/plaza/router.rs:2 base::Res
- [tested] src/modes/plaza/router.rs:26 base::Failure::new
- [tested] src/modes/plaza/router.rs:37 base::Failure::new
- [tested] src/modes/promotion.rs:8 base::Failure
- [tested] src/modes/promotion.rs:8 base::Res
- [tested] src/modes/promotion.rs:33 base::Failure::new
- [tested] src/modes/providers.rs:2 base::Res
- [tested] src/modes/quick.rs:8 base
- [tested] src/modes/quick.rs:8 base::Failure
- [tested] src/modes/quick.rs:8 base::Res
- [tested] src/modes/quick.rs:30 base::Failure::new
- [tested] src/modes/quick.rs:89 base::proc::cmd
- [tested] src/modes/quick.rs:93 base::Failure::new
- [tested] src/modes/quick.rs:95 base::Failure::new
- [tested] src/modes/quick.rs:112 base::Failure::new
- [tested] src/modes/quick.rs:115 base::proc::cmd
- [tested] src/modes/quick.rs:119 base::Failure::new
- [tested] src/modes/quick.rs:155 base::resolve_command
- [tested] src/modes/quick.rs:161 base::axiom_home
- [tested] src/modes/quick.rs:195 base::Failure::new
- [tested] src/modes/quick.rs:219 base::Failure::new
- [tested] src/modes/quick.rs:241 base::Failure::new
- [tested] src/modes/quick.rs:288 base::Failure::new
- [tested] src/modes/quick.rs:353 base::Failure::new
- [tested] src/modes/readonly.rs:2 base::Failure
- [tested] src/modes/readonly.rs:2 base::Res
- [tested] src/modes/readonly.rs:23 base::Failure::new
- [tested] src/modes/readonly.rs:26 base::Failure::new
- [tested] src/modes/readonly.rs:60 base::Failure::new
- [tested] src/modes/receipts.rs:4 base
- [tested] src/modes/receipts.rs:4 base::Failure
- [tested] src/modes/receipts.rs:4 base::Res
- [tested] src/modes/receipts.rs:4 base::require_slug
- [tested] src/modes/receipts.rs:123 base::Failure::new
- [tested] src/modes/receipts.rs:138 base::atomic_write
- [tested] src/modes/receipts.rs:146 base::Failure::new
- [tested] src/modes/routine/mod.rs:7 base
- [tested] src/modes/routine/mod.rs:7 base::Failure
- [tested] src/modes/routine/mod.rs:7 base::Res
- [tested] src/modes/routine/mod.rs:49 base::Failure::new
- [tested] src/modes/routine/mod.rs:59 base::Failure::new
- [tested] src/modes/routine/mod.rs:61 base::require_slug
- [tested] src/modes/routine/mod.rs:68 base::Failure::new
- [tested] src/modes/routine/mod.rs:76 base::Failure::new
- [tested] src/modes/routine/mod.rs:188 base::atomic_write
- [tested] src/modes/routine/triggers.rs:1 base::Failure
- [tested] src/modes/routine/triggers.rs:1 base::Res
- [tested] src/modes/routine/triggers.rs:23 base::Failure::new
- [tested] src/modes/runners.rs:2 base
- [tested] src/modes/runners.rs:2 base::Failure
- [tested] src/modes/runners.rs:2 base::Res
- [tested] src/modes/runners.rs:32 base::resolve_command
- [tested] src/modes/runners.rs:36 base::resolve_command
- [tested] src/modes/runners.rs:37 base::resolve_command
- [tested] src/modes/runners.rs:68 base::Failure::new
- [tested] src/modes/runners.rs:71 base::Failure::new
- [tested] src/modes/runners.rs:85 base::on_path
- [tested] src/modes/runners.rs:88 base::Failure::new
- [tested] src/modes/runners.rs:123 base::unique
- [tested] src/modes/runners.rs:125 base::Failure::new
- [tested] src/modes/runners.rs:169 base::Failure::new
- [tested] src/modes/runners.rs:208 base::Failure::new
- [tested] src/modes/runners.rs:225 base::Failure::new
- [tested] src/modes/runners.rs:225 base::schema::validate
- [tested] src/modes/runners.rs:309 base::Failure::new
- [tested] src/modes/runners.rs:342 base::Failure::new
- [tested] src/modes/runners.rs:358 base::slug_for_dir
- [tested] src/modes/runners.rs:372 base::Failure::new
- [tested] src/modes/runners.rs:376 base::Failure::new
- [tested] src/modes/runners.rs:416 base::Failure::new
- [tested] src/modes/runs.rs:3 base
- [tested] src/modes/runs.rs:3 base::Failure
- [tested] src/modes/runs.rs:3 base::Res
- [tested] src/modes/runs.rs:13 base::Failure::new
- [tested] src/modes/runs.rs:18 base::Failure::new
- [tested] src/modes/runs.rs:28 base::atomic_write
- [tested] src/modes/runs.rs:43 base::require_slug
- [tested] src/modes/runs.rs:51 base::require_slug
- [tested] src/modes/runs.rs:56 base::Failure::new
- [tested] src/modes/runs.rs:62 base::unique
- [tested] src/modes/runs.rs:63 base::now_iso
- [tested] src/modes/runs.rs:85 base::unique
- [tested] src/modes/runs.rs:89 base::now_iso
- [tested] src/modes/runs.rs:100 base::Failure::new
- [tested] src/modes/runs.rs:102 base::now_iso
- [tested] src/modes/runs.rs:144 base::Failure::new
- [tested] src/modes/store.rs:2 base
- [tested] src/modes/store.rs:2 base::Failure
- [tested] src/modes/store.rs:2 base::Res
- [tested] src/modes/store.rs:12 base::Failure::new
- [tested] src/modes/store.rs:52 base::require_slug
- [tested] src/modes/store.rs:96 base::Failure::new
- [tested] src/modes/store.rs:99 base::now_iso

### [tested] modes → codex

- [tested] src/modes/quick.rs:9 codex
- [tested] src/modes/quick.rs:9 codex::AppServer
- [tested] src/modes/quick.rs:9 codex::RunRequest
- [tested] src/modes/quick.rs:156 codex::slots::home
- [tested] src/modes/quick.rs:157 codex::AppServer::new
- [tested] src/modes/quick.rs:243 codex::AppServer::new
- [tested] src/modes/runners.rs:3 codex
- [tested] src/modes/runners.rs:3 codex::AppServer
- [tested] src/modes/runners.rs:3 codex::RunRequest
- [tested] src/modes/runners.rs:28 codex::slots::load_runtime
- [tested] src/modes/runners.rs:177 codex::AppServer::new
- [tested] src/modes/runs.rs:4 codex::slots
- [tested] src/modes/runs.rs:140 codex::slots::Slot
- [tested] src/modes/runs.rs:142 codex::slots::Wait::default
- [tested] src/modes/runs.rs:142 codex::slots::acquire

### [tested] modes → council

- [tested] src/modes/runners.rs:4 council
- [tested] src/modes/runners.rs:95 council::FABLE_MODEL
- [tested] src/modes/runners.rs:96 council::ARGON_MODEL
- [tested] src/modes/runners.rs:103 council::claude_call
- [tested] src/modes/runners.rs:126 council::ask_agy
- [tested] src/modes/runners.rs:139 council::Status::Ok
- [tested] src/modes/runners.rs:143 council::Status::Quota
- [tested] src/modes/runners.rs:301 council::Status
- [tested] src/modes/runners.rs:303 council::Status::Missing
- [tested] src/modes/runners.rs:304 council::Status::Quota
- [tested] src/modes/runners.rs:305 council::Status::BudgetCut
- [tested] src/modes/runners.rs:306 council::Status::Malformed

### [tested] modes → engine

- [tested] src/modes/runners.rs:5 engine::budgets
- [tested] src/modes/runners.rs:5 engine::budgets::Role
- [tested] src/modes/runners.rs:99 engine::budgets::check_model
- [tested] src/modes/runners.rs:239 engine::budgets::record_model
- [tested] src/modes/runners.rs:241 engine::budgets::record
- [tested] src/modes/runners.rs:365 engine::budgets::Role::Core
- [tested] src/modes/runners.rs:367 engine::budgets::Role::CouncilMember
- [tested] src/modes/runners.rs:412 engine::budgets::Role::Dispatcher

### [tested] modes → memory

- [tested] src/modes/readonly.rs:3 memory::Memory
- [tested] src/modes/readonly.rs:84 memory::Memory::open
- [tested] src/modes/readonly.rs:94 memory::Memory::open

### [tested] modes → orch

- [tested] src/modes/quick.rs:10 orch
- [tested] src/modes/quick.rs:45 orch::parse_brief
- [tested] src/modes/quick.rs:191 orch::run
- [tested] src/modes/quick.rs:239 orch::begin_unit
- [tested] src/modes/quick.rs:240 orch::Begin::Run
- [tested] src/modes/quick.rs:241 orch::Begin::Reused
- [tested] src/modes/quick.rs:264 orch::finish_unit
- [tested] src/modes/runners.rs:358 orch::store_for

### [tested] modes → paper

- [tested] src/modes/runners.rs:97 paper::models::DEFAULT_ASTRA_MODEL

### [tested] modes → review

- [tested] src/modes/quick.rs:128 review::run
- [tested] src/modes/quick.rs:129 review::Config::from_env
- [tested] src/modes/quick.rs:134 review::Outcome::Reviewed

### [tested] modes → usage

- [tested] src/modes/receipts.rs:5 usage::price::CodexUsage
- [tested] src/modes/receipts.rs:5 usage::price::codex_usd
- [tested] src/modes/runners.rs:12 usage::pools
- [tested] src/modes/runners.rs:154 usage::pools::mark_exhausted
- [tested] src/modes/runners.rs:156 usage::pools::Pool::Argon
- [tested] src/modes/runners.rs:242 usage::pools::charge

### [tested] orch → base

- [tested] src/orch/commands.rs:2 base
- [tested] src/orch/commands.rs:2 base::Failure
- [tested] src/orch/commands.rs:2 base::Res
- [tested] src/orch/commands.rs:65 base::Failure::new
- [tested] src/orch/commands.rs:283 base::Failure::new
- [tested] src/orch/commands.rs:406 base::Failure::new
- [tested] src/orch/commands.rs:423 base::Failure::new
- [tested] src/orch/commands.rs:445 base::Failure::new
- [tested] src/orch/commands.rs:454 base::Failure::new
- [tested] src/orch/commands.rs:464 base::atomic_write
- [tested] src/orch/commands.rs:465 base::Failure::new
- [tested] src/orch/commands.rs:499 base::Failure::new
- [tested] src/orch/commands.rs:554 base::Failure::new
- [tested] src/orch/events.rs:1 base
- [tested] src/orch/events.rs:1 base::Failure
- [tested] src/orch/events.rs:1 base::Res
- [tested] src/orch/events.rs:33 base::Failure::new
- [tested] src/orch/events.rs:36 base::Failure::new
- [tested] src/orch/events.rs:89 base::now_iso
- [tested] src/orch/events.rs:370 base::now_iso
- [tested] src/orch/evidence.rs:1 base
- [tested] src/orch/evidence.rs:108 base::family_of
- [tested] src/orch/evidence.rs:136 base::Failure
- [tested] src/orch/evidence.rs:136 base::Res
- [tested] src/orch/evidence.rs:136 base::proc::ShellRun
- [tested] src/orch/evidence.rs:163 base::Failure::new
- [tested] src/orch/evidence.rs:166 base::Failure::new
- [tested] src/orch/evidence.rs:204 base::require_slug
- [tested] src/orch/evidence.rs:214 base::require_slug
- [tested] src/orch/evidence.rs:250 base::atomic_write
- [tested] src/orch/evidence.rs:272 base::atomic_write
- [tested] src/orch/evidence.rs:275 base::proc::cmd
- [tested] src/orch/evidence.rs:297 base::unique
- [tested] src/orch/evidence.rs:300 base::proc::cmd
- [tested] src/orch/evidence.rs:352 base::Failure::new
- [tested] src/orch/evidence.rs:364 base::now_iso
- [tested] src/orch/evidence.rs:372 base::proc::cmd
- [tested] src/orch/evidence.rs:420 base::Failure::new
- [tested] src/orch/evidence.rs:508 base::Failure::new
- [tested] src/orch/evidence.rs:560 base::Failure::new
- [tested] src/orch/evidence.rs:588 base::proc::scratch_env
- [tested] src/orch/evidence.rs:600 base::proc::run_shell_env
- [tested] src/orch/evidence.rs:606 base::Failure::new
- [tested] src/orch/evidence.rs:616 base::Failure::new
- [tested] src/orch/evidence.rs:629 base::unique
- [tested] src/orch/evidence.rs:638 base::atomic_write
- [tested] src/orch/evidence.rs:727 base::Failure::new
- [tested] src/orch/evidence.rs:754 base::unique
- [tested] src/orch/evidence.rs:764 base::atomic_write
- [tested] src/orch/evidence.rs:811 base::unique
- [tested] src/orch/evidence.rs:853 base::Failure::new
- [tested] src/orch/evidence.rs:876 base::unique
- [tested] src/orch/evidence.rs:877 base::atomic_write
- [tested] src/orch/evidence.rs:925 base::Failure::new
- [tested] src/orch/evidence.rs:930 base::family_of
- [tested] src/orch/evidence.rs:933 base::Failure::new
- [tested] src/orch/evidence.rs:949 base::Failure::new
- [tested] src/orch/evidence.rs:993 base::family_of
- [tested] src/orch/evidence.rs:994 base::Family::OpenAi
- [tested] src/orch/evidence.rs:995 base::Family::Anthropic
- [tested] src/orch/evidence.rs:996 base::Family::Google
- [tested] src/orch/evidence.rs:997 base::Family::Unknown
- [tested] src/orch/evidence.rs:1066 base::Family::OpenAi
- [tested] src/orch/evidence.rs:1066 base::family_of
- [tested] src/orch/evidence.rs:1069 base::Failure::new
- [tested] src/orch/evidence.rs:1077 base::Failure::new
- [tested] src/orch/evidence.rs:1083 base::Failure::new
- [tested] src/orch/evidence.rs:1086 base::Failure::new
- [tested] src/orch/evidence.rs:1097 base::Failure::new
- [tested] src/orch/evidence.rs:1108 base::Failure::new
- [tested] src/orch/evidence.rs:1115 base::Failure::new
- [tested] src/orch/evidence.rs:1130 base::Failure::new
- [tested] src/orch/evidence.rs:1180 base::Failure::new
- [tested] src/orch/evidence.rs:1233 base::unique
- [tested] src/orch/evidence.rs:1247 base::Failure::new
- [tested] src/orch/findings.rs:2 base::Failure
- [tested] src/orch/findings.rs:2 base::Res
- [tested] src/orch/findings.rs:2 base::now_iso
- [tested] src/orch/findings.rs:81 base::Failure::new
- [tested] src/orch/findings.rs:87 base::Failure::new
- [tested] src/orch/findings.rs:93 base::Failure::new
- [tested] src/orch/findings.rs:117 base::Failure::new
- [tested] src/orch/findings.rs:150 base::Failure::new
- [tested] src/orch/handoff.rs:7 base
- [tested] src/orch/handoff.rs:7 base::Failure
- [tested] src/orch/handoff.rs:7 base::Res
- [tested] src/orch/handoff.rs:207 base::Failure::new
- [tested] src/orch/handoff.rs:210 base::Failure::new
- [tested] src/orch/handoff.rs:229 base::require_slug
- [tested] src/orch/handoff.rs:301 base::now_iso
- [tested] src/orch/handoff.rs:329 base::atomic_write
- [tested] src/orch/handoff.rs:337 base::require_slug
- [tested] src/orch/handoff.rs:368 base::require_slug
- [tested] src/orch/handoff.rs:418 base::atomic_write
- [tested] src/orch/lifecycle.rs:7 base
- [tested] src/orch/lifecycle.rs:7 base::Failure
- [tested] src/orch/lifecycle.rs:7 base::Res
- [tested] src/orch/lifecycle.rs:72 base::Failure::new
- [tested] src/orch/lifecycle.rs:73 base::Failure::new
- [tested] src/orch/lifecycle.rs:74 base::Failure::new
- [tested] src/orch/lifecycle.rs:78 base::now_iso
- [tested] src/orch/lifecycle.rs:89 base::Failure::new
- [tested] src/orch/lifecycle.rs:90 base::Failure::new
- [tested] src/orch/lifecycle.rs:91 base::Failure::new
- [tested] src/orch/lifecycle.rs:104 base::now_iso
- [tested] src/orch/lifecycle.rs:113 base::Failure::new
- [tested] src/orch/lifecycle.rs:114 base::Failure::new
- [tested] src/orch/lifecycle.rs:115 base::Failure::new
- [tested] src/orch/lifecycle.rs:115 base::atomic_write
- [tested] src/orch/lifecycle.rs:152 base::Failure::new
- [tested] src/orch/lifecycle.rs:158 base::Failure::new
- [tested] src/orch/lifecycle.rs:159 base::Failure::new
- [tested] src/orch/lifecycle.rs:160 base::Failure::new
- [tested] src/orch/lifecycle.rs:162 base::now_iso
- [tested] src/orch/lifecycle.rs:226 base::proc::cmd
- [tested] src/orch/lifecycle.rs:236 base::Failure::new
- [tested] src/orch/lifecycle.rs:331 base::Failure::new
- [tested] src/orch/lifecycle.rs:332 base::Failure::new
- [tested] src/orch/lifecycle.rs:603 base::Failure::new
- [tested] src/orch/lifecycle.rs:613 base::proc::pid_alive
- [tested] src/orch/lifecycle.rs:614 base::Failure::new
- [tested] src/orch/lifecycle.rs:619 base::Failure::new
- [tested] src/orch/lifecycle.rs:623 base::Failure::new
- [tested] src/orch/lifecycle.rs:625 base::Failure::new
- [tested] src/orch/lifecycle.rs:627 base::Failure::new
- [tested] src/orch/lifecycle.rs:634 base::now_iso
- [tested] src/orch/lifecycle.rs:649 base::Failure::new
- [tested] src/orch/lifecycle.rs:653 base::Failure::new
- [tested] src/orch/lifecycle.rs:662 base::Failure::new
- [tested] src/orch/lifecycle.rs:673 base::Failure::new
- [tested] src/orch/lifecycle.rs:696 base::Failure::new
- [tested] src/orch/lifecycle.rs:711 base::Failure::new
- [tested] src/orch/lifecycle.rs:722 base::Failure::new
- [tested] src/orch/lifecycle.rs:728 base::unique
- [tested] src/orch/lifecycle.rs:739 base::now_iso
- [tested] src/orch/lifecycle.rs:745 base::Failure::new
- [tested] src/orch/lifecycle.rs:746 base::now_iso
- [tested] src/orch/lifecycle.rs:772 base::Failure::new
- [tested] src/orch/lifecycle.rs:784 base::Failure::new
- [tested] src/orch/lifecycle.rs:786 base::Failure::new
- [tested] src/orch/lifecycle.rs:813 base::Failure::new
- [tested] src/orch/lifecycle.rs:815 base::Failure::new
- [tested] src/orch/lifecycle.rs:816 base::Failure::new
- [tested] src/orch/lifecycle.rs:817 base::Failure::new
- [tested] src/orch/lifecycle.rs:819 base::now_iso
- [tested] src/orch/lifecycle.rs:836 base::Failure::new
- [tested] src/orch/lifecycle.rs:846 base::Failure::new
- [tested] src/orch/lifecycle.rs:924 base::Failure::new
- [tested] src/orch/lifecycle.rs:954 base::Failure::new
- [tested] src/orch/lifecycle.rs:956 base::Failure::new
- [tested] src/orch/lifecycle.rs:1060 base::proc::cmd
- [tested] src/orch/lifecycle.rs:1096 base::Failure::new
- [tested] src/orch/lifecycle.rs:1102 base::Failure::new
- [tested] src/orch/lifecycle.rs:1110 base::Failure::new
- [tested] src/orch/lifecycle.rs:1111 base::Failure::new
- [tested] src/orch/lifecycle.rs:1155 base::now_iso
- [tested] src/orch/lifecycle.rs:1166 base::atomic_write
- [tested] src/orch/lifecycle.rs:1174 base::Failure::new
- [tested] src/orch/lifecycle.rs:1178 base::Failure::new
- [tested] src/orch/lifecycle.rs:1179 base::atomic_write
- [tested] src/orch/lifecycle.rs:1180 base::Failure::new
- [tested] src/orch/lifecycle.rs:1189 base::atomic_write
- [tested] src/orch/lifecycle.rs:1235 base::Failure::new
- [tested] src/orch/lifecycle.rs:1236 base::atomic_write
- [tested] src/orch/lifecycle.rs:1237 base::Failure::new
- [tested] src/orch/lifecycle.rs:1270 base::proc::scratch_env
- [tested] src/orch/lifecycle.rs:1271 base::Failure::new
- [tested] src/orch/lifecycle.rs:1275 base::proc::run_shell_env
- [tested] src/orch/lifecycle.rs:1283 base::atomic_write
- [tested] src/orch/lifecycle.rs:1284 base::Failure::new
- [tested] src/orch/lifecycle.rs:1331 base::atomic_write
- [tested] src/orch/lifecycle.rs:1345 base::Failure::new
- [tested] src/orch/lifecycle.rs:1362 base::now_iso
- [tested] src/orch/lifecycle.rs:1376 base::Failure::new
- [tested] src/orch/lifecycle.rs:1377 base::Failure::new
- [tested] src/orch/lifecycle.rs:1380 base::Failure::new
- [tested] src/orch/lifecycle.rs:1381 base::Failure::new
- [tested] src/orch/lifecycle.rs:1384 base::proc::ShellRun
- [tested] src/orch/lifecycle.rs:1388 base::Failure::new
- [tested] src/orch/lifecycle.rs:1388 base::proc::scratch_env
- [tested] src/orch/lifecycle.rs:1392 base::proc::run_shell_env
- [tested] src/orch/lifecycle.rs:1399 base::atomic_write
- [tested] src/orch/lifecycle.rs:1400 base::Failure::new
- [tested] src/orch/lifecycle.rs:1430 base::Failure::new
- [tested] src/orch/lifecycle.rs:1437 base::Failure::new
- [tested] src/orch/lifecycle.rs:1448 base::Failure::new
- [tested] src/orch/lifecycle.rs:1451 base::now_iso
- [tested] src/orch/lifecycle.rs:1453 base::Failure::new
- [tested] src/orch/lifecycle.rs:1457 base::Failure::new
- [tested] src/orch/lifecycle.rs:1461 base::Failure::new
- [tested] src/orch/lifecycle.rs:1462 base::atomic_write
- [tested] src/orch/lifecycle.rs:1463 base::Failure::new
- [tested] src/orch/lifecycle.rs:1470 base::Failure::new
- [tested] src/orch/lifecycle.rs:1474 base::now_iso
- [tested] src/orch/lifecycle.rs:1476 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:2 base::Failure
- [tested] src/orch/lifecycle/scheduler.rs:2 base::Res
- [tested] src/orch/lifecycle/scheduler.rs:46 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:48 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:51 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:66 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:70 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:74 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:200 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:202 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:205 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:214 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:226 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:239 base::Failure::new
- [tested] src/orch/lifecycle/scheduler.rs:257 base::Failure::new
- [tested] src/orch/receipts.rs:1 base
- [tested] src/orch/receipts.rs:1 base::Failure
- [tested] src/orch/receipts.rs:1 base::Res
- [tested] src/orch/receipts.rs:18 base::Failure::new
- [tested] src/orch/receipts.rs:21 base::Failure::new
- [tested] src/orch/receipts.rs:264 base::atomic_write
- [tested] src/orch/report.rs:2 base
- [tested] src/orch/report.rs:2 base::Failure
- [tested] src/orch/report.rs:2 base::Res
- [tested] src/orch/report.rs:18 base::Failure::new
- [tested] src/orch/report.rs:29 base::Failure::new
- [tested] src/orch/report.rs:36 base::Failure::new
- [tested] src/orch/report.rs:43 base::Failure::new
- [tested] src/orch/report.rs:51 base::require_slug
- [tested] src/orch/report.rs:64 base::proc::cmd
- [tested] src/orch/report.rs:68 base::Failure::new
- [tested] src/orch/report.rs:70 base::Failure::new
- [tested] src/orch/report.rs:218 base::atomic_write
- [tested] src/orch/report.rs:239 base::Failure::new
- [tested] src/orch/report.rs:274 base::Failure::new
- [tested] src/orch/report.rs:284 base::Failure::new
- [tested] src/orch/report.rs:408 base::atomic_write
- [tested] src/orch/report.rs:467 base::Failure::new
- [tested] src/orch/report.rs:512 base::Failure::new
- [tested] src/orch/report.rs:695 base::Failure::new
- [tested] src/orch/restore.rs:382 base::Res
- [tested] src/orch/restore.rs:383 base::Failure
- [tested] src/orch/restore.rs:385 base::Failure::new
- [tested] src/orch/restore.rs:394 base::Failure::new
- [tested] src/orch/restore.rs:395 base::Failure::new
- [tested] src/orch/restore.rs:397 base::Failure::new
- [tested] src/orch/restore.rs:428 base::Res
- [tested] src/orch/restore.rs:435 base::Failure::new
- [tested] src/orch/restore.rs:505 base::Failure::new
- [tested] src/orch/store.rs:1 base
- [tested] src/orch/store.rs:1 base::Failure
- [tested] src/orch/store.rs:1 base::Res
- [tested] src/orch/store.rs:38 base::Failure::new
- [tested] src/orch/store.rs:67 base::require_slug
- [tested] src/orch/store.rs:81 base::require_slug
- [tested] src/orch/store.rs:104 base::require_slug
- [tested] src/orch/store.rs:166 base::axiom_home
- [tested] src/orch/store.rs:178 base::Failure::new
- [tested] src/orch/store.rs:181 base::Failure::new
- [tested] src/orch/store.rs:212 base::atomic_write
- [tested] src/orch/store.rs:320 base::Failure::new
- [tested] src/orch/store.rs:325 base::Failure::new
- [tested] src/orch/store.rs:432 base::now_iso
- [tested] src/orch/store.rs:533 base::proc::pid_alive
- [tested] src/orch/store.rs:600 base::Failure::new
- [tested] src/orch/store.rs:794 base::Failure::new
- [tested] src/orch/store.rs:825 base::Failure::new
- [tested] src/orch/store.rs:844 base::Failure::new
- [tested] src/orch/store.rs:936 base::Failure::new
- [tested] src/orch/store.rs:955 base::Failure::new
- [tested] src/orch/store.rs:977 base::Failure::new
- [tested] src/orch/store.rs:978 base::Failure::new
- [tested] src/orch/store.rs:989 base::Failure::new
- [tested] src/orch/store.rs:1026 base::Failure::new
- [tested] src/orch/store.rs:1033 base::Failure::new
- [tested] src/orch/store.rs:1050 base::Failure::new
- [tested] src/orch/store.rs:1119 base::now_iso
- [tested] src/orch/store.rs:1131 base::unique
- [tested] src/orch/store.rs:1648 base::now_iso
- [tested] src/orch/store.rs:1724 base::require_slug
- [tested] src/orch/store.rs:1737 base::Failure::new
- [tested] src/orch/store.rs:1743 base::Failure::new
- [tested] src/orch/store.rs:1752 base::Failure::new
- [tested] src/orch/store.rs:1757 base::Failure::new
- [tested] src/orch/store.rs:1763 base::Failure::new
- [tested] src/orch/store.rs:1766 base::Failure::new
- [tested] src/orch/store.rs:1772 base::Failure::new
- [tested] src/orch/store.rs:1863 base::now_iso
- [tested] src/orch/store.rs:1880 base::atomic_write
- [tested] src/orch/store.rs:1886 base::atomic_write
- [tested] src/orch/store.rs:1893 base::atomic_write
- [tested] src/orch/store.rs:1954 base::Failure::new
- [tested] src/orch/store.rs:1998 base::Failure::new
- [tested] src/orch/store.rs:2075 base::now_iso
- [tested] src/orch/store.rs:2185 base::Failure::new
- [tested] src/orch/store.rs:2287 base::Failure::new
- [tested] src/orch/store.rs:2294 base::Failure::new
- [tested] src/orch/store.rs:2389 base::proc::cmd [test]
- [tested] src/orch/store.rs:2472 base::proc::cmd [test]
- [tested] src/orch/store.rs:2612 base::proc::cmd [test]
- [tested] src/orch/summary.rs:1 base::Failure
- [tested] src/orch/summary.rs:1 base::Res
- [tested] src/orch/summary.rs:188 base::Failure::new
- [tested] src/orch/summary.rs:518 base::Failure::new
- [tested] src/orch/summary.rs:519 base::Failure::new

### [tested] orch → bridge

- [tested] src/orch/summary.rs:273 bridge::call_body [test]

### [tested] orch → codex

- [tested] src/orch/evidence.rs:1202 codex::routing::read_snapshot
- [tested] src/orch/lifecycle.rs:55 codex::routing::RoutingSnapshot
- [tested] src/orch/lifecycle.rs:155 codex::routing::RoutingSnapshot
- [tested] src/orch/lifecycle.rs:720 codex::routing::routed_store
- [tested] src/orch/parse.rs:436 codex::routing
- [tested] src/orch/parse.rs:436 codex::routing::Routing
- [tested] src/orch/parse.rs:436 codex::routing::Tier
- [tested] src/orch/parse.rs:452 codex::routing::parse_tier
- [tested] src/orch/parse.rs:453 codex::routing::parse_effort
- [tested] src/orch/parse.rs:454 codex::routing::Risk
- [tested] src/orch/parse.rs:457 codex::routing::Tier::Luna
- [tested] src/orch/parse.rs:461 codex::routing::check_rubric
- [tested] src/orch/report.rs:556 codex::role_matches
- [tested] src/orch/report.rs:717 codex::slots::from_env
- [tested] src/orch/store.rs:917 codex::routing::FixRecord
- [tested] src/orch/store.rs:929 codex::routing::Effort
- [tested] src/orch/store.rs:929 codex::routing::Tier
- [tested] src/orch/store.rs:933 codex::routing
- [tested] src/orch/store.rs:933 codex::routing::Escalation
- [tested] src/orch/store.rs:933 codex::routing::FixRecord
- [tested] src/orch/store.rs:933 codex::routing::Risk
- [tested] src/orch/store.rs:933 codex::routing::Routing
- [tested] src/orch/store.rs:933 codex::routing::Rule
- [tested] src/orch/store.rs:961 codex::routing::read_snapshot
- [tested] src/orch/store.rs:986 codex::routing::Rule::ExplicitModel
- [tested] src/orch/store.rs:994 codex::routing::parse_tier
- [tested] src/orch/store.rs:995 codex::routing::parse_effort
- [tested] src/orch/store.rs:1025 codex::routing::check_rubric
- [tested] src/orch/store.rs:1028 codex::routing::Rule::PlanException
- [tested] src/orch/store.rs:1030 codex::routing::escalate
- [tested] src/orch/store.rs:1031 codex::routing::Escalation::Next
- [tested] src/orch/store.rs:1031 codex::routing::Rule::FixEscalation
- [tested] src/orch/store.rs:1032 codex::routing::Escalation::Saturated
- [tested] src/orch/store.rs:1045 codex::routing::parse_tier
- [tested] src/orch/store.rs:1047 codex::routing::parse_effort
- [tested] src/orch/store.rs:1762 codex::routing::parse_tier
- [tested] src/orch/store.rs:1765 codex::routing::Tier::Luna
- [tested] src/orch/store.rs:1771 codex::routing::parse_effort
- [tested] src/orch/store.rs:1836 codex::routing
- [tested] src/orch/store.rs:1848 codex::routing::fix_record_path
- [tested] src/orch/store.rs:1867 codex::routing::write_fix

### [tested] orch → council

- [tested] src/orch/report.rs:713 council::stage_note_at

### [tested] orch → engine

- [tested] src/orch/commands.rs:83 engine::policy::load
- [tested] src/orch/commands.rs:84 engine::policy::set
- [tested] src/orch/evidence.rs:769 engine::policy::load
- [tested] src/orch/evidence.rs:771 engine::policy::ReviewerMode
- [tested] src/orch/evidence.rs:773 engine::policy::ReviewerMode::Claude
- [tested] src/orch/evidence.rs:774 engine::policy::ReviewerMode::Both
- [tested] src/orch/evidence.rs:774 engine::policy::ReviewerMode::Claude
- [tested] src/orch/evidence.rs:777 engine::policy::ReviewerMode::AstraMax
- [tested] src/orch/evidence.rs:777 engine::policy::ReviewerMode::Both
- [tested] src/orch/evidence.rs:1036 engine::kinds::REVIEW_RECORDED
- [tested] src/orch/lifecycle/scheduler.rs:54 engine::interjections::paused
- [tested] src/orch/restore.rs:9 engine::FILES

### [tested] orch → goal

- [tested] src/orch/evidence.rs:681 goal::load
- [tested] src/orch/evidence.rs:719 goal::disk_pause
- [tested] src/orch/lifecycle/scheduler.rs:3 goal
- [tested] src/orch/lifecycle/scheduler.rs:75 goal::accept_hold
- [tested] src/orch/store.rs:119 goal::Goal
- [tested] src/orch/store.rs:137 goal::Goal

### [tested] orch → graph

- [tested] src/orch/lifecycle/scheduler.rs:4 graph::conflicts
- [tested] src/orch/lifecycle/scheduler.rs:178 graph::conflicts::blocking
- [tested] src/orch/lifecycle/scheduler.rs:238 graph::conflicts::blocking
- [tested] src/orch/lifecycle/scheduler.rs:344 graph::conflicts::blocking

### [tested] orch → laya

- [tested] src/orch/commands.rs:427 laya::router::observe_verdict

### [tested] orch → research_program

- [tested] src/orch/evidence.rs:1086 research_program::gate

### [tested] orch → seams

- [tested] src/orch/lifecycle.rs:153 seams::sha256_hex
- [tested] src/orch/lifecycle.rs:626 seams::sha256_hex
- [tested] src/orch/lifecycle.rs:746 seams::sha256_hex

### [tested] orch → setup

- [tested] src/orch/commands.rs:179 setup::start
- [tested] src/orch/commands.rs:180 setup::status
- [tested] src/orch/commands.rs:181 setup::keep
- [tested] src/orch/commands.rs:182 setup::cancel

### [tested] orch → storage

- [tested] src/orch/evidence.rs:172 storage::archive::read_to_string
- [tested] src/orch/evidence.rs:217 storage::archive::restore
- [tested] src/orch/evidence.rs:244 storage::ensure_dir
- [tested] src/orch/evidence.rs:247 storage::Class::Evidence
- [tested] src/orch/evidence.rs:266 storage::ensure_dir
- [tested] src/orch/evidence.rs:269 storage::Class::Evidence
- [tested] src/orch/evidence.rs:549 storage::lane::Lane
- [tested] src/orch/evidence.rs:551 storage::lane::acquire
- [tested] src/orch/evidence.rs:564 storage::lane::Lane
- [tested] src/orch/evidence.rs:585 storage::Class::Scratch
- [tested] src/orch/evidence.rs:585 storage::ensure_dir
- [tested] src/orch/evidence.rs:586 storage::Ledger::open
- [tested] src/orch/evidence.rs:591 storage::worktree::worker_env
- [tested] src/orch/evidence.rs:604 storage::retention::remove_scratch
- [tested] src/orch/evidence.rs:632 storage::ensure_dir
- [tested] src/orch/evidence.rs:635 storage::Class::Evidence
- [tested] src/orch/evidence.rs:655 storage::Policy
- [tested] src/orch/evidence.rs:655 storage::preflight
- [tested] src/orch/evidence.rs:686 storage::preflight::REASON
- [tested] src/orch/evidence.rs:699 storage::Policy::load
- [tested] src/orch/evidence.rs:700 storage::preflight::need
- [tested] src/orch/evidence.rs:702 storage::preflight::Kind::Wish
- [tested] src/orch/evidence.rs:709 storage::preflight::guard
- [tested] src/orch/evidence.rs:711 storage::preflight::os_probe
- [tested] src/orch/evidence.rs:714 storage::preflight::Kind::Wish
- [tested] src/orch/evidence.rs:721 storage::preflight::notify_paused
- [tested] src/orch/evidence.rs:723 storage::preflight::EVENT_DISK_PAUSE
- [tested] src/orch/evidence.rs:727 storage::preflight::REASON
- [tested] src/orch/evidence.rs:758 storage::ensure_dir
- [tested] src/orch/evidence.rs:761 storage::Class::Evidence
- [tested] src/orch/evidence.rs:870 storage::ensure_dir
- [tested] src/orch/evidence.rs:873 storage::Class::Evidence
- [tested] src/orch/lifecycle.rs:1122 storage::Owner
- [tested] src/orch/lifecycle.rs:1125 storage::retention::remove_scratch
- [tested] src/orch/lifecycle.rs:1139 storage::ensure_dir
- [tested] src/orch/lifecycle.rs:1142 storage::Class::Scratch
- [tested] src/orch/lifecycle.rs:1164 storage::Class::Evidence
- [tested] src/orch/lifecycle.rs:1164 storage::ensure_dir
- [tested] src/orch/lifecycle.rs:1262 storage::ensure_dir
- [tested] src/orch/lifecycle.rs:1265 storage::Class::Scratch
- [tested] src/orch/lifecycle.rs:1269 storage::Ledger::open
- [tested] src/orch/lifecycle.rs:1387 storage::Class::Scratch
- [tested] src/orch/lifecycle.rs:1387 storage::ensure_dir
- [tested] src/orch/lifecycle.rs:1391 storage::Ledger::open
- [tested] src/orch/lifecycle.rs:1395 storage::retention::remove_scratch
- [tested] src/orch/lifecycle.rs:1398 storage::Class::Evidence
- [tested] src/orch/lifecycle.rs:1398 storage::ensure_dir
- [tested] src/orch/receipts.rs:39 storage::archive::read
- [tested] src/orch/receipts.rs:55 storage::archive::restore
- [tested] src/orch/report.rs:22 storage::archive::read_to_string
- [tested] src/orch/report.rs:387 storage::archive::read_to_string
- [tested] src/orch/report.rs:436 storage::archive::read_to_string
- [tested] src/orch/store.rs:144 storage::Owner
- [tested] src/orch/store.rs:167 storage::Owner
- [tested] src/orch/store.rs:1688 storage::Class::UnitStore
- [tested] src/orch/store.rs:1688 storage::ensure_dir
- [tested] src/orch/store.rs:1690 storage::ensure_dir
- [tested] src/orch/store.rs:1693 storage::Class::Evidence

### [tested] paper → base

- [tested] src/paper/bibliography.rs:2 base::Res
- [tested] src/paper/bibliography.rs:28 base::Failure
- [tested] src/paper/bibliography.rs:29 base::Failure::new
- [tested] src/paper/budget.rs:1 base::Failure
- [tested] src/paper/budget.rs:1 base::Res
- [tested] src/paper/budget.rs:72 base::Failure::new
- [tested] src/paper/budget.rs:81 base::Failure::new
- [tested] src/paper/cache.rs:2 base::Failure
- [tested] src/paper/cache.rs:2 base::Res
- [tested] src/paper/cache.rs:138 base::Failure::new
- [tested] src/paper/cache.rs:140 base::Failure::new
- [tested] src/paper/cache.rs:143 base::Failure::new
- [tested] src/paper/cache.rs:147 base::Failure::new
- [tested] src/paper/cache.rs:188 base::Failure::new
- [tested] src/paper/cache.rs:196 base::Failure::new
- [tested] src/paper/cache.rs:223 base::Failure::new
- [tested] src/paper/cache.rs:242 base::Failure::new
- [tested] src/paper/cache.rs:265 base::Failure::new
- [tested] src/paper/cache.rs:267 base::Failure::new
- [tested] src/paper/cache.rs:268 base::atomic_write
- [tested] src/paper/cache.rs:269 base::Failure::new
- [tested] src/paper/citations.rs:2 base::Res
- [tested] src/paper/crossref.rs:2 base::Failure
- [tested] src/paper/crossref.rs:2 base::Res
- [tested] src/paper/crossref.rs:15 base::Failure::new
- [tested] src/paper/crossref.rs:23 base::Failure::new
- [tested] src/paper/crossref.rs:27 base::Failure::new
- [tested] src/paper/csv.rs:1 base::Failure
- [tested] src/paper/csv.rs:1 base::Res
- [tested] src/paper/csv.rs:11 base::Failure::new
- [tested] src/paper/csv.rs:56 base::Failure::new
- [tested] src/paper/csv.rs:64 base::Failure::new
- [tested] src/paper/csv.rs:78 base::Failure::new
- [tested] src/paper/disclosure.rs:2 base::Failure
- [tested] src/paper/disclosure.rs:2 base::Res
- [tested] src/paper/disclosure.rs:12 base::Failure::new
- [tested] src/paper/disclosure.rs:15 base::Failure::new
- [tested] src/paper/disclosure.rs:46 base::Failure::new
- [tested] src/paper/disclosure.rs:48 base::Failure::new
- [tested] src/paper/disclosure.rs:54 base::Failure::new
- [tested] src/paper/disclosure.rs:65 base::Failure::new
- [tested] src/paper/evidence.rs:3 base::Failure
- [tested] src/paper/evidence.rs:3 base::Res
- [tested] src/paper/evidence.rs:3 base::atomic_write
- [tested] src/paper/evidence.rs:33 base::Failure::new
- [tested] src/paper/evidence.rs:43 base::Failure::new
- [tested] src/paper/evidence.rs:48 base::Failure::new
- [tested] src/paper/evidence.rs:118 base::Failure::new
- [tested] src/paper/evidence.rs:126 base::Failure::new
- [tested] src/paper/evidence.rs:150 base::Failure::new
- [tested] src/paper/evidence.rs:186 base::Failure::new
- [tested] src/paper/evidence.rs:206 base::Failure::new
- [tested] src/paper/evidence.rs:213 base::Failure::new
- [tested] src/paper/evidence.rs:219 base::Failure::new
- [tested] src/paper/evidence.rs:245 base::Failure::new
- [tested] src/paper/evidence.rs:247 base::Failure::new
- [tested] src/paper/evidence.rs:248 base::Failure::new
- [tested] src/paper/evidence.rs:254 base::Failure::new
- [tested] src/paper/evidence.rs:256 base::Failure::new
- [tested] src/paper/evidence.rs:260 base::Failure::new
- [tested] src/paper/evidence.rs:263 base::Failure::new
- [tested] src/paper/evidence.rs:265 base::Failure::new
- [tested] src/paper/evidence.rs:271 base::Failure::new
- [tested] src/paper/evidence.rs:273 base::Failure::new
- [tested] src/paper/evidence.rs:279 base::Failure::new
- [tested] src/paper/evidence.rs:299 base::Failure::new
- [tested] src/paper/evidence.rs:301 base::Failure::new
- [tested] src/paper/figures/fonts.rs:2 base::Failure
- [tested] src/paper/figures/fonts.rs:2 base::Res
- [tested] src/paper/figures/fonts.rs:78 base::Failure::new
- [tested] src/paper/figures/fonts.rs:86 base::Failure::new
- [tested] src/paper/figures/fonts.rs:135 base::Failure::new
- [tested] src/paper/figures/pages.rs:2 base::Res
- [tested] src/paper/figures/plot.rs:7 base::Failure
- [tested] src/paper/figures/plot.rs:7 base::Res
- [tested] src/paper/figures/plot.rs:15 base::Failure::new
- [tested] src/paper/figures/plot.rs:134 base::Failure::new
- [tested] src/paper/figures/presets.rs:1 base::Failure
- [tested] src/paper/figures/presets.rs:1 base::Res
- [tested] src/paper/figures/presets.rs:29 base::Failure::new
- [tested] src/paper/figures/presets.rs:32 base::Failure::new
- [tested] src/paper/figures/presets.rs:38 base::Failure::new
- [tested] src/paper/http.rs:2 base::Failure
- [tested] src/paper/http.rs:2 base::Res
- [tested] src/paper/http.rs:35 base::resolve_command
- [tested] src/paper/http.rs:42 base::proc::command
- [tested] src/paper/http.rs:59 base::Failure::new
- [tested] src/paper/http.rs:61 base::Failure::new
- [tested] src/paper/http.rs:71 base::Failure::new
- [tested] src/paper/http.rs:78 base::Failure::new
- [tested] src/paper/http.rs:80 base::Failure::new
- [tested] src/paper/http.rs:115 base::Failure::new
- [tested] src/paper/http.rs:128 base::Failure::new
- [tested] src/paper/http.rs:147 base::Failure::new
- [tested] src/paper/http.rs:149 base::Failure::new
- [tested] src/paper/http.rs:170 base::Failure::new
- [tested] src/paper/http.rs:173 base::Failure::new
- [tested] src/paper/http.rs:213 base::on_path [test]
- [tested] src/paper/integrity.rs:6 base::Res
- [tested] src/paper/journals/doaj.rs:2 base::Failure
- [tested] src/paper/journals/doaj.rs:2 base::Res
- [tested] src/paper/journals/doaj.rs:35 base::Failure::new
- [tested] src/paper/journals/jcr.rs:3 base::Failure
- [tested] src/paper/journals/jcr.rs:3 base::Res
- [tested] src/paper/journals/jcr.rs:3 base::atomic_write
- [tested] src/paper/journals/jcr.rs:60 base::Failure::new
- [tested] src/paper/journals/jcr.rs:62 base::Failure::new
- [tested] src/paper/journals/jcr.rs:64 base::Failure::new
- [tested] src/paper/journals/jcr.rs:100 base::Failure::new
- [tested] src/paper/journals/jcr.rs:179 base::now_iso
- [tested] src/paper/journals/jcr.rs:187 base::Failure::new
- [tested] src/paper/journals/jcr.rs:190 base::Failure::new
- [tested] src/paper/journals/jcr.rs:192 base::Failure::new
- [tested] src/paper/journals/jcr.rs:194 base::Failure::new
- [tested] src/paper/journals/jcr.rs:201 base::Failure::new
- [tested] src/paper/journals/jcr.rs:205 base::Failure::new
- [tested] src/paper/journals/jcr.rs:209 base::Failure::new
- [tested] src/paper/journals/jcr.rs:211 base::Failure::new
- [tested] src/paper/journals/matching.rs:2 base::Res
- [tested] src/paper/journals/matching.rs:40 base::now_iso
- [tested] src/paper/journals/openalex.rs:2 base::Failure
- [tested] src/paper/journals/openalex.rs:2 base::Res
- [tested] src/paper/journals/openalex.rs:91 base::Failure::new
- [tested] src/paper/journals/openalex.rs:99 base::Failure::new
- [tested] src/paper/journals/openalex.rs:124 base::Failure::new
- [tested] src/paper/journals/openalex.rs:136 base::Failure::new
- [tested] src/paper/journals/openalex.rs:140 base::Failure::new
- [tested] src/paper/journals/openalex.rs:186 base::Failure::new
- [tested] src/paper/journals/openalex.rs:269 base::Failure::new
- [tested] src/paper/journals/requirements.rs:2 base::Failure
- [tested] src/paper/journals/requirements.rs:2 base::Res
- [tested] src/paper/journals/requirements.rs:12 base::Failure::new
- [tested] src/paper/journals/requirements.rs:15 base::Failure::new
- [tested] src/paper/journals/requirements.rs:27 base::Failure::new
- [tested] src/paper/journals/sjr.rs:2 base::Failure
- [tested] src/paper/journals/sjr.rs:2 base::Res
- [tested] src/paper/journals/sjr.rs:28 base::Failure::new
- [tested] src/paper/journals/xlsx.rs:2 base::Failure
- [tested] src/paper/journals/xlsx.rs:2 base::Res
- [tested] src/paper/journals/xlsx.rs:8 base::Failure::new
- [tested] src/paper/latex.rs:2 base::Failure
- [tested] src/paper/latex.rs:2 base::Res
- [tested] src/paper/latex.rs:69 base::Failure::new
- [tested] src/paper/latex.rs:77 base::Failure::new
- [tested] src/paper/latex.rs:82 base::Failure::new
- [tested] src/paper/latex.rs:102 base::Failure::new
- [tested] src/paper/latex.rs:108 base::Failure::new
- [tested] src/paper/latex.rs:122 base::Failure::new
- [tested] src/paper/latex.rs:133 base::Failure::new
- [tested] src/paper/latex.rs:170 base::Failure::new
- [tested] src/paper/model.rs:1 base::Failure
- [tested] src/paper/model.rs:1 base::Res
- [tested] src/paper/model.rs:142 base::schema::validate
- [tested] src/paper/model.rs:147 base::Failure::new
- [tested] src/paper/model.rs:148 base::Failure::new
- [tested] src/paper/models.rs:2 base::Failure
- [tested] src/paper/models.rs:2 base::Res
- [tested] src/paper/models.rs:2 base::atomic_write
- [tested] src/paper/models.rs:47 base::Failure::new
- [tested] src/paper/models.rs:60 base::Failure::new
- [tested] src/paper/models.rs:63 base::Failure::new
- [tested] src/paper/models.rs:71 base::Failure::new
- [tested] src/paper/models.rs:72 base::Failure::new
- [tested] src/paper/models.rs:74 base::Failure::new
- [tested] src/paper/provenance.rs:2 base::Failure
- [tested] src/paper/provenance.rs:2 base::Res
- [tested] src/paper/provenance.rs:29 base::Failure::new
- [tested] src/paper/provenance.rs:35 base::Failure::new
- [tested] src/paper/provenance.rs:37 base::Failure::new
- [tested] src/paper/provenance.rs:39 base::Failure::new
- [tested] src/paper/provenance.rs:41 base::Failure::new
- [tested] src/paper/provenance.rs:47 base::Failure::new
- [tested] src/paper/provenance.rs:50 base::Failure::new
- [tested] src/paper/provenance.rs:52 base::Failure::new
- [tested] src/paper/provenance.rs:58 base::Failure::new
- [tested] src/paper/provenance.rs:65 base::Failure::new
- [tested] src/paper/provenance.rs:68 base::Failure::new
- [tested] src/paper/provenance.rs:71 base::Failure::new
- [tested] src/paper/quantities.rs:5 base::Failure
- [tested] src/paper/quantities.rs:5 base::Res
- [tested] src/paper/quantities.rs:173 base::Failure::new
- [tested] src/paper/readiness.rs:8 base::Failure
- [tested] src/paper/readiness.rs:8 base::Res
- [tested] src/paper/readiness.rs:8 base::atomic_write
- [tested] src/paper/readiness.rs:65 base::Failure::new
- [tested] src/paper/readiness.rs:73 base::Failure::new
- [tested] src/paper/readiness.rs:79 base::Failure::new
- [tested] src/paper/readiness.rs:96 base::Failure::new
- [tested] src/paper/readiness.rs:137 base::Failure::new
- [tested] src/paper/review.rs:6 base::Failure
- [tested] src/paper/review.rs:6 base::Res
- [tested] src/paper/review.rs:6 base::atomic_write
- [tested] src/paper/review.rs:6 base::now_iso
- [tested] src/paper/review.rs:6 base::schema
- [tested] src/paper/review.rs:29 base::Failure::new
- [tested] src/paper/review.rs:56 base::Failure::new
- [tested] src/paper/review.rs:92 base::Failure::new
- [tested] src/paper/review.rs:96 base::Failure::new
- [tested] src/paper/review.rs:103 base::Failure::new
- [tested] src/paper/review.rs:117 base::Failure::new
- [tested] src/paper/review.rs:131 base::Failure::new
- [tested] src/paper/review.rs:159 base::Failure::new
- [tested] src/paper/review.rs:162 base::Failure::new
- [tested] src/paper/review.rs:171 base::Failure::new
- [tested] src/paper/review.rs:172 base::Failure::new
- [tested] src/paper/review.rs:172 base::schema::validate
- [tested] src/paper/review.rs:173 base::Failure::new
- [tested] src/paper/review.rs:176 base::Failure::new
- [tested] src/paper/review.rs:191 base::Failure::new
- [tested] src/paper/runner.rs:2 base::Failure
- [tested] src/paper/runner.rs:2 base::Res
- [tested] src/paper/runner.rs:2 base::atomic_write
- [tested] src/paper/runner.rs:2 base::now_iso
- [tested] src/paper/runner.rs:2 base::schema
- [tested] src/paper/runner.rs:31 base::Failure::new
- [tested] src/paper/runner.rs:35 base::Failure::new
- [tested] src/paper/runner.rs:39 base::Failure::new
- [tested] src/paper/runner.rs:40 base::Failure::new
- [tested] src/paper/runner.rs:57 base::Failure::new
- [tested] src/paper/runner.rs:67 base::Failure::new
- [tested] src/paper/runner.rs:185 base::Failure::new
- [tested] src/paper/runner.rs:187 base::Failure::new
- [tested] src/paper/runner.rs:236 base::Failure::new
- [tested] src/paper/runner.rs:252 base::Failure::new
- [tested] src/paper/runner.rs:313 base::schema::validate
- [tested] src/paper/service.rs:26 base
- [tested] src/paper/service.rs:26 base::Failure
- [tested] src/paper/service.rs:26 base::Res
- [tested] src/paper/service.rs:156 base::Failure::new
- [tested] src/paper/service.rs:183 base::Failure::new
- [tested] src/paper/service.rs:185 base::Failure::new
- [tested] src/paper/service.rs:188 base::Failure::new
- [tested] src/paper/service.rs:248 base::Failure::new
- [tested] src/paper/service.rs:251 base::Failure::new
- [tested] src/paper/service.rs:258 base::Failure::new
- [tested] src/paper/service.rs:268 base::Failure::new
- [tested] src/paper/service.rs:293 base::Failure::new
- [tested] src/paper/service.rs:295 base::Failure::new
- [tested] src/paper/service.rs:321 base::Failure::new
- [tested] src/paper/service.rs:375 base::unique
- [tested] src/paper/service.rs:390 base::Failure::new
- [tested] src/paper/service.rs:435 base::Failure::new
- [tested] src/paper/service.rs:677 base::Failure::new
- [tested] src/paper/service.rs:680 base::Failure::new
- [tested] src/paper/service.rs:684 base::atomic_write
- [tested] src/paper/service.rs:713 base::Failure::new
- [tested] src/paper/service.rs:737 base::Failure::new
- [tested] src/paper/state.rs:2 base::Failure
- [tested] src/paper/state.rs:2 base::Res
- [tested] src/paper/state.rs:2 base::atomic_write
- [tested] src/paper/state.rs:2 base::now_iso
- [tested] src/paper/state.rs:10 base::Failure::new
- [tested] src/paper/state.rs:12 base::Failure::new
- [tested] src/paper/state.rs:17 base::Failure::new
- [tested] src/paper/state.rs:19 base::Failure::new
- [tested] src/paper/state.rs:20 base::Failure::new
- [tested] src/paper/state.rs:72 base::unique
- [tested] src/paper/tables.rs:2 base::Failure
- [tested] src/paper/tables.rs:2 base::Res
- [tested] src/paper/tables.rs:24 base::Failure::new
- [tested] src/paper/tables.rs:50 base::Failure::new
- [tested] src/paper/tables.rs:70 base::Failure::new
- [tested] src/paper/tectonic.rs:1 base
- [tested] src/paper/tectonic.rs:1 base::Failure
- [tested] src/paper/tectonic.rs:1 base::Res
- [tested] src/paper/tectonic.rs:27 base::on_path
- [tested] src/paper/tectonic.rs:28 base::Failure::new
- [tested] src/paper/tectonic.rs:38 base::resolve_command
- [tested] src/paper/tectonic.rs:42 base::Failure::new
- [tested] src/paper/tectonic.rs:44 base::Failure::new
- [tested] src/paper/tectonic.rs:47 base::Failure::new
- [tested] src/paper/tectonic.rs:49 base::Failure::new
- [tested] src/paper/tectonic.rs:58 base::resolve_command
- [tested] src/paper/tectonic.rs:63 base::resolve_command
- [tested] src/paper/tectonic.rs:65 base::on_path
- [tested] src/paper/tectonic.rs:69 base::on_path
- [tested] src/paper/tectonic.rs:89 base::Failure::new
- [tested] src/paper/tectonic.rs:91 base::Failure::new
- [tested] src/paper/tectonic.rs:94 base::Failure::new
- [tested] src/paper/tectonic.rs:100 base::Failure::new
- [tested] src/paper/tectonic.rs:106 base::Failure::new
- [tested] src/paper/tectonic.rs:110 base::proc::command
- [tested] src/paper/tectonic.rs:121 base::Failure::new
- [tested] src/paper/tectonic.rs:121 base::proc::spawn_group
- [tested] src/paper/tectonic.rs:122 base::proc::capture
- [tested] src/paper/tectonic.rs:128 base::Failure::new
- [tested] src/paper/tectonic.rs:200 base::Failure::new
- [tested] src/paper/tectonic.rs:212 base::Failure::new
- [tested] src/paper/templates.rs:2 base::Failure
- [tested] src/paper/templates.rs:2 base::Res
- [tested] src/paper/templates.rs:37 base::Failure::new
- [tested] src/paper/templates.rs:51 base::Failure::new
- [tested] src/paper/templates.rs:60 base::Failure::new
- [tested] src/paper/templates.rs:62 base::Failure::new

### [tested] paper → council

- [tested] src/paper/disclosure.rs:62 council::Status::Ok
- [tested] src/paper/model.rs:47 council::Status
- [tested] src/paper/model.rs:99 council::Status
- [tested] src/paper/models.rs:21 council::FABLE_MODEL
- [tested] src/paper/models.rs:23 council::FABLE_MODEL
- [tested] src/paper/review.rs:7 council::Status
- [tested] src/paper/review.rs:161 council::Status::Ok
- [tested] src/paper/runner.rs:3 council::Status
- [tested] src/paper/runner.rs:201 council::Status::Failed
- [tested] src/paper/runner.rs:223 council::Status::BudgetCut
- [tested] src/paper/runner.rs:291 council::Status::Ok
- [tested] src/paper/service.rs:77 council::DEFAULT_FABLE_CAP_USD

### [tested] paper → engine

- [tested] src/paper/budget.rs:2 engine::budgets
- [tested] src/paper/budget.rs:2 engine::budgets::Role
- [tested] src/paper/budget.rs:46 engine::budgets::Role::Reviewer
- [tested] src/paper/budget.rs:48 engine::budgets::Role::CouncilMember
- [tested] src/paper/budget.rs:87 engine::budgets::check_model
- [tested] src/paper/budget.rs:100 engine::budgets::record_model
- [tested] src/paper/disclosure.rs:11 engine::asset
- [tested] src/paper/figures/presets.rs:28 engine::asset
- [tested] src/paper/review.rs:116 engine::asset
- [tested] src/paper/runner.rs:238 engine::asset
- [tested] src/paper/runner.rs:242 engine::asset
- [tested] src/paper/style.rs:24 engine::asset
- [tested] src/paper/style.rs:29 engine::asset
- [tested] src/paper/style.rs:32 engine::asset

### [tested] paper → research_program

- [tested] src/paper/budget.rs:4 research_program::budget::Budget
- [tested] src/paper/budget.rs:4 research_program::history
- [tested] src/paper/budget.rs:11 research_program::history::estimate
- [tested] src/paper/budget.rs:61 research_program::budget::Budget::open
- [tested] src/paper/budget.rs:118 research_program::history::append
- [tested] src/paper/evidence.rs:4 research_program
- [tested] src/paper/evidence.rs:4 research_program::dossier
- [tested] src/paper/evidence.rs:119 research_program::program_dir
- [tested] src/paper/evidence.rs:135 research_program::dossier::read
- [tested] src/paper/evidence.rs:146 research_program::dossier::read
- [tested] src/paper/members.rs:3 research_program::investigation::MemberCall
- [tested] src/paper/members.rs:3 research_program::investigation::MemberReply
- [tested] src/paper/members.rs:3 research_program::investigation::ResearchMember
- [tested] src/paper/model.rs:2 research_program::dossier::Confidence
- [tested] src/paper/review.rs:8 research_program::investigation::MemberCall
- [tested] src/paper/review.rs:8 research_program::investigation::ResearchMember
- [tested] src/paper/runner.rs:10 research_program::investigation::MemberCall

### [tested] paper → seams

- [tested] src/paper/budget.rs:5 seams::sha256_hex
- [tested] src/paper/cache.rs:7 seams::Clock
- [tested] src/paper/cache.rs:7 seams::sha256_hex
- [tested] src/paper/evidence.rs:5 seams::sha256_hex
- [tested] src/paper/http.rs:3 seams::FakeClock
- [tested] src/paper/journals/jcr.rs:11 seams::sha256_hex
- [tested] src/paper/journals/matching.rs:16 seams::sha256_hex
- [tested] src/paper/journals/requirements.rs:7 seams::sha256_hex
- [tested] src/paper/model.rs:128 seams::sha256_hex
- [tested] src/paper/readiness.rs:9 seams::sha256_hex
- [tested] src/paper/review.rs:9 seams::sha256_hex
- [tested] src/paper/runner.rs:11 seams::sha256_hex
- [tested] src/paper/service.rs:27 seams::Clock
- [tested] src/paper/service.rs:27 seams::sha256_hex

### [tested] paper → usage

- [tested] src/paper/models.rs:22 usage::pools::HYDROGEN_XHIGH

### [tested] provenance → base

- [tested] src/provenance/mod.rs:5 base
- [tested] src/provenance/mod.rs:5 base::proc
- [tested] src/provenance/mod.rs:52 base::proc::command
- [tested] src/provenance/mod.rs:62 base::proc::capture
- [tested] src/provenance/mod.rs:161 base::resolve_command

### [tested] provenance → engine

- [tested] src/provenance/mod.rs:6 engine
- [tested] src/provenance/mod.rs:135 engine::plugin_version
- [tested] src/provenance/mod.rs:140 engine::differing_files
- [tested] src/provenance/mod.rs:148 engine::binary_id
- [tested] src/provenance/mod.rs:149 engine::build_id

### [tested] research_program → base

- [tested] src/research_program/adjudication.rs:6 base
- [tested] src/research_program/adjudication.rs:6 base::Failure
- [tested] src/research_program/adjudication.rs:6 base::Res
- [tested] src/research_program/adjudication.rs:6 base::schema
- [tested] src/research_program/adjudication.rs:76 base::Failure::new
- [tested] src/research_program/adjudication.rs:80 base::Failure::new
- [tested] src/research_program/adjudication.rs:94 base::unique
- [tested] src/research_program/adjudication.rs:96 base::Failure::new
- [tested] src/research_program/adjudication.rs:100 base::Failure::new
- [tested] src/research_program/adjudication.rs:105 base::Failure::new
- [tested] src/research_program/adjudication.rs:113 base::Failure::new
- [tested] src/research_program/adjudication.rs:120 base::Failure::new
- [tested] src/research_program/adjudication.rs:121 base::Failure::new
- [tested] src/research_program/adjudication.rs:121 base::schema::validate
- [tested] src/research_program/adjudication.rs:128 base::Failure::new
- [tested] src/research_program/adjudication.rs:133 base::Failure::new
- [tested] src/research_program/adjudication.rs:140 base::Failure::new
- [tested] src/research_program/budget.rs:1 base::Failure
- [tested] src/research_program/budget.rs:1 base::Res
- [tested] src/research_program/budget.rs:1 base::atomic_write
- [tested] src/research_program/budget.rs:1 base::now_iso
- [tested] src/research_program/budget.rs:40 base::Failure::new
- [tested] src/research_program/budget.rs:43 base::Failure::new
- [tested] src/research_program/budget.rs:45 base::Failure::new
- [tested] src/research_program/budget.rs:52 base::Failure::new
- [tested] src/research_program/budget.rs:55 base::Failure::new
- [tested] src/research_program/budget.rs:69 base::Failure::new
- [tested] src/research_program/budget.rs:72 base::Failure::new
- [tested] src/research_program/budget.rs:111 base::Failure::new
- [tested] src/research_program/budget.rs:124 base::Failure::new
- [tested] src/research_program/budget.rs:130 base::Failure::new
- [tested] src/research_program/budget.rs:134 base::Failure::new
- [tested] src/research_program/budget.rs:148 base::Failure::new
- [tested] src/research_program/dossier.rs:1 base::Failure
- [tested] src/research_program/dossier.rs:1 base::Res
- [tested] src/research_program/dossier.rs:167 base::Failure::new
- [tested] src/research_program/dossier.rs:168 base::Failure::new
- [tested] src/research_program/dossier.rs:171 base::Failure::new
- [tested] src/research_program/dossier.rs:172 base::Failure::new
- [tested] src/research_program/history.rs:1 base::Failure
- [tested] src/research_program/history.rs:1 base::Res
- [tested] src/research_program/history.rs:32 base::Failure::new
- [tested] src/research_program/history.rs:38 base::Failure::new
- [tested] src/research_program/investigation.rs:1 base::Failure
- [tested] src/research_program/investigation.rs:1 base::Res
- [tested] src/research_program/investigation.rs:1 base::schema
- [tested] src/research_program/investigation.rs:66 base::Failure::new
- [tested] src/research_program/investigation.rs:89 base::Failure::new
- [tested] src/research_program/investigation.rs:105 base::Failure::new
- [tested] src/research_program/investigation.rs:144 base::Failure::new
- [tested] src/research_program/investigation.rs:163 base::schema::validate
- [tested] src/research_program/investigation.rs:178 base::Failure::new
- [tested] src/research_program/investigation.rs:209 base::Failure::new
- [tested] src/research_program/runner.rs:12 base
- [tested] src/research_program/runner.rs:12 base::Failure
- [tested] src/research_program/runner.rs:12 base::Res
- [tested] src/research_program/runner.rs:12 base::schema
- [tested] src/research_program/runner.rs:93 base::Failure::new
- [tested] src/research_program/runner.rs:97 base::atomic_write
- [tested] src/research_program/runner.rs:101 base::Failure::new
- [tested] src/research_program/runner.rs:108 base::Failure::new
- [tested] src/research_program/runner.rs:129 base::Failure::new
- [tested] src/research_program/runner.rs:176 base::schema::validate
- [tested] src/research_program/runner.rs:228 base::atomic_write
- [tested] src/research_program/runner.rs:234 base::Failure::new
- [tested] src/research_program/runner.rs:237 base::Failure::new
- [tested] src/research_program/runner.rs:250 base::Failure::new
- [tested] src/research_program/runner.rs:251 base::Failure::new
- [tested] src/research_program/runner.rs:251 base::schema::validate
- [tested] src/research_program/runner.rs:313 base::Failure::new
- [tested] src/research_program/runner.rs:317 base::Failure::new
- [tested] src/research_program/runner.rs:335 base::now_iso
- [tested] src/research_program/runner.rs:357 base::Failure::new
- [tested] src/research_program/runner.rs:357 base::schema::validate
- [tested] src/research_program/runner.rs:391 base::atomic_write
- [tested] src/research_program/runner.rs:392 base::atomic_write
- [tested] src/research_program/runner.rs:408 base::Failure::new
- [tested] src/research_program/runner.rs:420 base::Failure::new
- [tested] src/research_program/runner.rs:477 base::Failure::new
- [tested] src/research_program/runner.rs:527 base::Failure::new
- [tested] src/research_program/runner.rs:531 base::Failure::new
- [tested] src/research_program/runner.rs:572 base::Failure::new
- [tested] src/research_program/runner.rs:629 base::Failure::new
- [tested] src/research_program/runner.rs:641 base::Failure::new
- [tested] src/research_program/runner.rs:673 base::Failure::new
- [tested] src/research_program/runner.rs:686 base::Failure::new
- [tested] src/research_program/state.rs:2 base::Failure
- [tested] src/research_program/state.rs:2 base::Res
- [tested] src/research_program/state.rs:2 base::atomic_write
- [tested] src/research_program/state.rs:39 base::Failure::new
- [tested] src/research_program/state.rs:41 base::Failure::new
- [tested] src/research_program/state.rs:47 base::Failure::new
- [tested] src/research_program/state.rs:49 base::Failure::new
- [tested] src/research_program/state.rs:51 base::Failure::new
- [tested] src/research_program/state.rs:64 base::Failure::new
- [tested] src/research_program/state.rs:83 base::Failure::new
- [tested] src/research_program/state.rs:94 base::Failure::new

### [tested] research_program → council

- [tested] src/research_program/adjudication.rs:7 council::Status
- [tested] src/research_program/adjudication.rs:107 council::Status::Ok
- [tested] src/research_program/adjudication.rs:108 council::Status::Malformed
- [tested] src/research_program/budget.rs:193 council::settings::parse_argon_every_round
- [tested] src/research_program/budget.rs:194 council::budgets::env_value
- [tested] src/research_program/budget.rs:194 council::settings::ARGON_EVERY_ROUND_ENV
- [tested] src/research_program/budget.rs:195 council::settings::load
- [tested] src/research_program/budget.rs:197 council::Budgets::from_env
- [tested] src/research_program/investigation.rs:2 council::Status
- [tested] src/research_program/investigation.rs:158 council::Status::Ok
- [tested] src/research_program/investigation.rs:184 council::Status::Malformed
- [tested] src/research_program/runner.rs:13 council
- [tested] src/research_program/runner.rs:13 council::Status
- [tested] src/research_program/runner.rs:39 council::Setup
- [tested] src/research_program/runner.rs:40 council::CrossReply
- [tested] src/research_program/runner.rs:40 council::CrossRequest
- [tested] src/research_program/runner.rs:53 council::Setup
- [tested] src/research_program/runner.rs:64 council::run_with_events
- [tested] src/research_program/runner.rs:66 council::Request
- [tested] src/research_program/runner.rs:160 council::Status::BudgetCut
- [tested] src/research_program/runner.rs:171 council::Status::Ok
- [tested] src/research_program/runner.rs:178 council::Status::Malformed
- [tested] src/research_program/runner.rs:236 council::Status::Ok
- [tested] src/research_program/runner.rs:238 council::Status::BudgetCut
- [tested] src/research_program/runner.rs:240 council::Status::Malformed
- [tested] src/research_program/runner.rs:258 council::Status::Ok
- [tested] src/research_program/runner.rs:259 council::Status::Ok
- [tested] src/research_program/runner.rs:542 council::Status::Ok
- [tested] src/research_program/runner.rs:713 council::DIGEST_MAX_CHARS
- [tested] src/research_program/runner.rs:716 council::DIGEST_MAX_CHARS

### [tested] research_program → orch

- [tested] src/research_program/runner.rs:14 orch
- [tested] src/research_program/runner.rs:393 orch::record_stage

### [tested] research_program → seams

- [tested] src/research_program/budget.rs:3 seams::ApprovalRequest
- [tested] src/research_program/budget.rs:3 seams::Decision
- [tested] src/research_program/budget.rs:3 seams::PersonApproval
- [tested] src/research_program/budget.rs:3 seams::sha256_hex
- [tested] src/research_program/budget.rs:160 seams::Decision::Denied
- [tested] src/research_program/runner.rs:15 seams::sha256_hex

### [tested] research_workspace → base

- [tested] src/research_workspace/annotations.rs:7 base::Failure
- [tested] src/research_workspace/annotations.rs:7 base::Res
- [tested] src/research_workspace/annotations.rs:104 base::Failure::new
- [tested] src/research_workspace/annotations.rs:124 base::Failure::new
- [tested] src/research_workspace/annotations.rs:126 base::Failure::new
- [tested] src/research_workspace/annotations.rs:141 base::Failure::new
- [tested] src/research_workspace/annotations.rs:144 base::Failure::new
- [tested] src/research_workspace/annotations.rs:145 base::Failure::new
- [tested] src/research_workspace/annotations.rs:162 base::Failure::new
- [tested] src/research_workspace/annotations.rs:166 base::Failure::new
- [tested] src/research_workspace/annotations.rs:170 base::Failure::new
- [tested] src/research_workspace/annotations.rs:271 base::Failure::new
- [tested] src/research_workspace/annotations.rs:279 base::Failure::new
- [tested] src/research_workspace/annotations.rs:311 base::Failure::new
- [tested] src/research_workspace/dataset.rs:6 base::Failure
- [tested] src/research_workspace/dataset.rs:6 base::Res
- [tested] src/research_workspace/dataset.rs:84 base::Failure::new
- [tested] src/research_workspace/dataset.rs:87 base::Failure::new
- [tested] src/research_workspace/dataset.rs:91 base::Failure::new
- [tested] src/research_workspace/dataset.rs:92 base::Failure::new
- [tested] src/research_workspace/dataset.rs:203 base::Failure::new
- [tested] src/research_workspace/dataset.rs:263 base::Failure::new
- [tested] src/research_workspace/evidence.rs:6 base::Failure
- [tested] src/research_workspace/evidence.rs:6 base::Res
- [tested] src/research_workspace/evidence.rs:143 base::Failure::new
- [tested] src/research_workspace/evidence.rs:146 base::Failure::new
- [tested] src/research_workspace/evidence.rs:147 base::Failure::new
- [tested] src/research_workspace/evidence.rs:148 base::Failure::new
- [tested] src/research_workspace/evidence.rs:160 base::Failure::new
- [tested] src/research_workspace/evidence.rs:184 base::Failure::new
- [tested] src/research_workspace/evidence.rs:217 base::Failure::new
- [tested] src/research_workspace/evidence.rs:231 base::Failure::new
- [tested] src/research_workspace/evidence.rs:264 base::Failure::new
- [tested] src/research_workspace/evidence.rs:267 base::Failure::new
- [tested] src/research_workspace/evidence.rs:305 base::Failure::new
- [tested] src/research_workspace/evidence.rs:325 base::Failure::new
- [tested] src/research_workspace/evidence.rs:344 base::Failure::new
- [tested] src/research_workspace/evidence.rs:348 base::Failure::new
- [tested] src/research_workspace/export.rs:12 base::Failure
- [tested] src/research_workspace/export.rs:12 base::Res
- [tested] src/research_workspace/export.rs:32 base::Failure::new
- [tested] src/research_workspace/export.rs:78 base::Failure::new
- [tested] src/research_workspace/export.rs:145 base::Failure::new
- [tested] src/research_workspace/export.rs:204 base::Failure::new
- [tested] src/research_workspace/export.rs:260 base::Failure::new
- [tested] src/research_workspace/export.rs:386 base::Failure::new
- [tested] src/research_workspace/funnel.rs:5 base::Failure
- [tested] src/research_workspace/funnel.rs:5 base::Res
- [tested] src/research_workspace/funnel.rs:108 base::Failure::new
- [tested] src/research_workspace/funnel.rs:113 base::Failure::new
- [tested] src/research_workspace/index.rs:5 base::Failure
- [tested] src/research_workspace/index.rs:5 base::Res
- [tested] src/research_workspace/index.rs:182 base::Failure::new
- [tested] src/research_workspace/index.rs:189 base::Failure::new
- [tested] src/research_workspace/index.rs:205 base::Failure::new
- [tested] src/research_workspace/index.rs:211 base::Failure::new
- [tested] src/research_workspace/index.rs:265 base::Failure::new
- [tested] src/research_workspace/index.rs:271 base::Failure::new
- [tested] src/research_workspace/index.rs:281 base::Failure::new
- [tested] src/research_workspace/index.rs:289 base::Failure::new
- [tested] src/research_workspace/index.rs:318 base::Failure::new
- [tested] src/research_workspace/index.rs:347 base::Failure::new
- [tested] src/research_workspace/index.rs:493 base::Failure::new
- [tested] src/research_workspace/index.rs:501 base::Failure::new
- [tested] src/research_workspace/manifest.rs:2 base::Failure
- [tested] src/research_workspace/manifest.rs:2 base::Res
- [tested] src/research_workspace/manifest.rs:205 base::Failure::new
- [tested] src/research_workspace/manifest.rs:225 base::Failure::new
- [tested] src/research_workspace/manifest.rs:232 base::Failure::new
- [tested] src/research_workspace/manifest.rs:242 base::Failure::new
- [tested] src/research_workspace/manifest.rs:271 base::Failure::new
- [tested] src/research_workspace/manifest.rs:274 base::Failure::new
- [tested] src/research_workspace/manifest.rs:276 base::Failure::new
- [tested] src/research_workspace/manifest.rs:279 base::Failure::new
- [tested] src/research_workspace/manifest.rs:286 base::Failure::new
- [tested] src/research_workspace/manifest.rs:298 base::Failure::new
- [tested] src/research_workspace/manifest.rs:308 base::Failure::new
- [tested] src/research_workspace/manifest.rs:313 base::require_slug
- [tested] src/research_workspace/manifest.rs:314 base::Failure::new
- [tested] src/research_workspace/manifest.rs:316 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:8 base
- [tested] src/research_workspace/paper_handoff.rs:8 base::Failure
- [tested] src/research_workspace/paper_handoff.rs:8 base::Res
- [tested] src/research_workspace/paper_handoff.rs:73 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:76 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:151 base::resolve_command
- [tested] src/research_workspace/paper_handoff.rs:156 base::on_path
- [tested] src/research_workspace/paper_handoff.rs:159 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:167 base::data_home
- [tested] src/research_workspace/paper_handoff.rs:179 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:187 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:189 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:192 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:197 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:201 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:214 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:222 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:227 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:244 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:268 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:332 base::Failure::new
- [tested] src/research_workspace/paper_handoff.rs:333 base::atomic_write
- [tested] src/research_workspace/pdf.rs:7 base
- [tested] src/research_workspace/pdf.rs:7 base::Failure
- [tested] src/research_workspace/pdf.rs:7 base::Res
- [tested] src/research_workspace/pdf.rs:64 base::Failure::new
- [tested] src/research_workspace/pdf.rs:148 base::atomic_write
- [tested] src/research_workspace/pdf.rs:200 base::Failure::new
- [tested] src/research_workspace/pdf.rs:208 base::atomic_write
- [tested] src/research_workspace/pdf.rs:210 base::atomic_write
- [tested] src/research_workspace/pdf.rs:290 base::proc::command
- [tested] src/research_workspace/pdf.rs:306 base::resolve_command
- [tested] src/research_workspace/pdf.rs:335 base::atomic_write
- [tested] src/research_workspace/pdf.rs:336 base::proc::command
- [tested] src/research_workspace/pdf.rs:350 base::Failure::new
- [tested] src/research_workspace/pdf.rs:351 base::proc::capture
- [tested] src/research_workspace/pdf.rs:353 base::Failure::new
- [tested] src/research_workspace/pdf.rs:360 base::Failure::new
- [tested] src/research_workspace/pdf.rs:372 base::Failure::new
- [tested] src/research_workspace/pdf.rs:378 base::Failure::new
- [tested] src/research_workspace/pdf.rs:380 base::Failure::new
- [tested] src/research_workspace/pdf.rs:408 base::Failure::new
- [tested] src/research_workspace/pdf.rs:412 base::Failure::new
- [tested] src/research_workspace/pdf.rs:415 base::Failure::new
- [tested] src/research_workspace/pdf.rs:427 base::Failure::new
- [tested] src/research_workspace/read.rs:2 base::Failure
- [tested] src/research_workspace/read.rs:2 base::Res
- [tested] src/research_workspace/read.rs:13 base::Failure::new
- [tested] src/research_workspace/read.rs:671 base::proc::cmd [test]
- [tested] src/research_workspace/rram.rs:2 base::Failure
- [tested] src/research_workspace/rram.rs:2 base::Res
- [tested] src/research_workspace/rram.rs:224 base::Failure::new
- [tested] src/research_workspace/rram.rs:229 base::Failure::new
- [tested] src/research_workspace/rram.rs:231 base::require_slug
- [tested] src/research_workspace/rram.rs:232 base::Failure::new
- [tested] src/research_workspace/seams.rs:1 base::Failure
- [tested] src/research_workspace/seams.rs:1 base::Res
- [tested] src/research_workspace/seams.rs:55 base::Failure::new
- [tested] src/research_workspace/seams.rs:181 base::Failure::new
- [tested] src/research_workspace/seams.rs:181 base::atomic_write
- [tested] src/research_workspace/session.rs:3 base
- [tested] src/research_workspace/session.rs:3 base::Failure
- [tested] src/research_workspace/session.rs:3 base::Res
- [tested] src/research_workspace/session.rs:56 base::Failure::new
- [tested] src/research_workspace/session.rs:57 base::Failure::new
- [tested] src/research_workspace/session.rs:58 base::atomic_write
- [tested] src/research_workspace/session.rs:59 base::Failure::new

### [tested] research_workspace → paper

- [tested] src/research_workspace/paper_handoff.rs:10 paper::evidence::BundleInputs
- [tested] src/research_workspace/paper_handoff.rs:11 paper::http::CurlTransport
- [tested] src/research_workspace/paper_handoff.rs:11 paper::http::Transport
- [tested] src/research_workspace/paper_handoff.rs:12 paper::service::PaperSession
- [tested] src/research_workspace/paper_handoff.rs:168 paper::http::CurlTransport::from_env
- [tested] src/research_workspace/paper_handoff.rs:314 paper::service::PaperSession::open

### [tested] research_workspace → research_program

- [tested] src/research_workspace/paper_handoff.rs:15 research_program
- [tested] src/research_workspace/paper_handoff.rs:16 research_program::dossier
- [tested] src/research_workspace/paper_handoff.rs:16 research_program::dossier::Confidence
- [tested] src/research_workspace/paper_handoff.rs:16 research_program::dossier::Dossier
- [tested] src/research_workspace/paper_handoff.rs:16 research_program::dossier::DossierItem
- [tested] src/research_workspace/paper_handoff.rs:16 research_program::dossier::SourceRef
- [tested] src/research_workspace/paper_handoff.rs:239 research_program::dossier::Confidence::Medium
- [tested] src/research_workspace/paper_handoff.rs:241 research_program::dossier::Confidence::Low
- [tested] src/research_workspace/paper_handoff.rs:278 research_program::program_dir
- [tested] src/research_workspace/paper_handoff.rs:279 research_program::dossier::write
- [tested] src/research_workspace/paper_handoff.rs:280 research_program::program_dir

### [tested] research_workspace → seams

- [tested] src/research_workspace/annotations.rs:8 seams::Clock
- [tested] src/research_workspace/annotations.rs:8 seams::sha256_hex
- [tested] src/research_workspace/export.rs:13 seams::Clock
- [tested] src/research_workspace/export.rs:13 seams::sha256_hex
- [tested] src/research_workspace/manifest.rs:287 seams::sha256_hex
- [tested] src/research_workspace/manifest.rs:297 seams::sha256_hex
- [tested] src/research_workspace/manifest.rs:391 seams::sha256_hex [test]
- [tested] src/research_workspace/paper_handoff.rs:18 seams::Clock
- [tested] src/research_workspace/paper_handoff.rs:18 seams::SystemClock
- [tested] src/research_workspace/paper_handoff.rs:18 seams::sha256_hex
- [tested] src/research_workspace/pdf.rs:129 seams::sha256_hex
- [tested] src/research_workspace/pdf.rs:331 seams::sha256_hex
- [tested] src/research_workspace/pdf.rs:685 seams::sha256_hex [test]
- [tested] src/research_workspace/rram.rs:785 seams::sha256_hex [test]

### [tested] review → base

- [tested] src/review/mod.rs:8 base
- [tested] src/review/mod.rs:8 base::Failure
- [tested] src/review/mod.rs:8 base::Family
- [tested] src/review/mod.rs:8 base::Res
- [tested] src/review/mod.rs:8 base::schema
- [tested] src/review/mod.rs:64 base::resolve_command
- [tested] src/review/mod.rs:65 base::resolve_command
- [tested] src/review/mod.rs:68 base::axiom_home
- [tested] src/review/mod.rs:181 base::Failure::new
- [tested] src/review/mod.rs:314 base::family_of
- [tested] src/review/mod.rs:315 base::Family::OpenAi
- [tested] src/review/mod.rs:316 base::Family::Google
- [tested] src/review/mod.rs:317 base::Family::Anthropic
- [tested] src/review/mod.rs:318 base::Family::Unknown
- [tested] src/review/mod.rs:374 base::schema::validate
- [tested] src/review/mod.rs:383 base::Failure::new
- [tested] src/review/mod.rs:397 base::Failure::new
- [tested] src/review/mod.rs:423 base::atomic_write
- [tested] src/review/roles.rs:2 base
- [tested] src/review/roles.rs:2 base::Failure
- [tested] src/review/roles.rs:2 base::Res
- [tested] src/review/roles.rs:28 base::require_slug
- [tested] src/review/roles.rs:105 base::require_slug
- [tested] src/review/roles.rs:112 base::Failure::new
- [tested] src/review/roles.rs:114 base::Failure::new
- [tested] src/review/roles.rs:117 base::Failure::new
- [tested] src/review/roles.rs:159 base::Failure::new
- [tested] src/review/roles.rs:167 base::Failure::new
- [tested] src/review/roles.rs:176 base::Failure::new
- [tested] src/review/roles.rs:180 base::Failure::new
- [tested] src/review/roles.rs:180 base::atomic_write

### [tested] review → codex

- [tested] src/review/mod.rs:9 codex::AppServer
- [tested] src/review/mod.rs:9 codex::RunRequest
- [tested] src/review/mod.rs:344 codex::AppServer::new
- [tested] src/review/roles.rs:3 codex::AppServer
- [tested] src/review/roles.rs:3 codex::RunRequest

### [tested] review → council

- [tested] src/review/mod.rs:10 council
- [tested] src/review/mod.rs:10 council::AGY_PROMPT_LIMIT
- [tested] src/review/mod.rs:10 council::Status
- [tested] src/review/mod.rs:425 council::ask_agy
- [tested] src/review/mod.rs:435 council::Status::Ok

### [tested] review → engine

- [tested] src/review/roles.rs:5 engine
- [tested] src/review/roles.rs:6 engine::budgets
- [tested] src/review/roles.rs:6 engine::budgets::Role
- [tested] src/review/roles.rs:7 engine::calls::EngineCall
- [tested] src/review/roles.rs:8 engine::finding_verification
- [tested] src/review/roles.rs:9 engine::policy
- [tested] src/review/roles.rs:9 engine::policy::ReviewerMode
- [tested] src/review/roles.rs:29 engine::policy::load
- [tested] src/review/roles.rs:42 engine::policy::ReviewerMode::Both
- [tested] src/review/roles.rs:42 engine::policy::ReviewerMode::Claude
- [tested] src/review/roles.rs:94 engine::policy::load
- [tested] src/review/roles.rs:95 engine::policy::ReviewerMode::AstraMax
- [tested] src/review/roles.rs:95 engine::policy::ReviewerMode::Both
- [tested] src/review/roles.rs:119 engine::policy::effective_models
- [tested] src/review/roles.rs:121 engine::budgets::Role::Reviewer
- [tested] src/review/roles.rs:127 engine::asset
- [tested] src/review/roles.rs:132 engine::budgets::check
- [tested] src/review/roles.rs:157 engine::budgets::record
- [tested] src/review/roles.rs:188 engine::finding_verification::verify_review

### [tested] review → orch

- [tested] src/review/mod.rs:11 orch::report::git
- [tested] src/review/mod.rs:11 orch::report::pack_diffs
- [tested] src/review/roles.rs:11 orch
- [tested] src/review/roles.rs:30 orch::evidence
- [tested] src/review/roles.rs:57 orch::CARRIED_MARK
- [tested] src/review/roles.rs:66 orch::evidence::review_passes
- [tested] src/review/roles.rs:71 orch::pack_path
- [tested] src/review/roles.rs:72 orch::review_verdict_path
- [tested] src/review/roles.rs:100 orch::selfcheck_state
- [tested] src/review/roles.rs:101 orch::SelfCheckState::NotRequired
- [tested] src/review/roles.rs:101 orch::SelfCheckState::Passed
- [tested] src/review/roles.rs:103 orch::selfcheck_required
- [tested] src/review/roles.rs:106 orch::evidence
- [tested] src/review/roles.rs:113 orch::pack_path
- [tested] src/review/roles.rs:115 orch::unit_brief
- [tested] src/review/roles.rs:116 orch::snapshot
- [tested] src/review/roles.rs:177 orch::parse_verdict
- [tested] src/review/roles.rs:179 orch::review_verdict_path
- [tested] src/review/roles.rs:181 orch::record_review
- [tested] src/review/roles.rs:185 orch::passes
- [tested] src/review/roles.rs:189 orch::evidence::update_unit_state

### [tested] review → usage

- [tested] src/review/roles.rs:12 usage::price
- [tested] src/review/roles.rs:12 usage::price::CodexUsage
- [tested] src/review/roles.rs:152 usage::price::codex_usd

### [tested] routines → base

- [tested] src/routines/mod.rs:4 base::Failure
- [tested] src/routines/mod.rs:4 base::Res
- [tested] src/routines/mod.rs:109 base::Failure::new
- [tested] src/routines/mod.rs:112 base::Failure::new
- [tested] src/routines/mod.rs:119 base::Failure::new
- [tested] src/routines/mod.rs:125 base::Failure::new
- [tested] src/routines/runner.rs:6 base::Failure
- [tested] src/routines/runner.rs:6 base::Res
- [tested] src/routines/runner.rs:96 base::Failure::new
- [tested] src/routines/store.rs:2 base::Failure
- [tested] src/routines/store.rs:2 base::Res
- [tested] src/routines/store.rs:2 base::atomic_write
- [tested] src/routines/store.rs:36 base::Failure::new
- [tested] src/routines/store.rs:57 base::Failure::new
- [tested] src/routines/store.rs:65 base::Failure::new

### [tested] routines → seams

- [tested] src/routines/runner.rs:7 seams::ApprovalRequest
- [tested] src/routines/runner.rs:7 seams::Clock
- [tested] src/routines/runner.rs:7 seams::Decision
- [tested] src/routines/runner.rs:7 seams::PersonApproval
- [tested] src/routines/runner.rs:7 seams::sha256_hex
- [tested] src/routines/runner.rs:104 seams::Decision::Denied
- [tested] src/routines/runner.rs:105 seams::Decision::Approved

### [tested] service → base

- [tested] src/service/client.rs:3 base::ipc
- [tested] src/service/client.rs:3 base::ipc::Conn
- [tested] src/service/client.rs:3 base::ipc::Endpoint
- [tested] src/service/client.rs:4 base::Failure
- [tested] src/service/client.rs:4 base::Res
- [tested] src/service/client.rs:21 base::Failure::new
- [tested] src/service/client.rs:21 base::ipc::endpoint_for
- [tested] src/service/client.rs:31 base::Failure::new
- [tested] src/service/client.rs:33 base::Failure::new
- [tested] src/service/client.rs:44 base::Failure::new
- [tested] src/service/client.rs:45 base::proc::cmd
- [tested] src/service/client.rs:57 base::Failure::new
- [tested] src/service/client.rs:64 base::Failure::new
- [tested] src/service/client.rs:73 base::ipc::Conn::connect
- [tested] src/service/client.rs:74 base::Failure::new
- [tested] src/service/client.rs:75 base::ipc::write_json
- [tested] src/service/client.rs:76 base::ipc::read_json
- [tested] src/service/client.rs:77 base::Failure::new
- [tested] src/service/client.rs:81 base::Failure::new
- [tested] src/service/client.rs:98 base::Failure::new
- [tested] src/service/client.rs:102 base::Failure::new
- [tested] src/service/client.rs:132 base::ipc::Conn::connect
- [tested] src/service/client.rs:133 base::ipc::write_json
- [tested] src/service/client.rs:136 base::ipc::read_json
- [tested] src/service/client.rs:137 base::Failure::new
- [tested] src/service/client.rs:139 base::Failure::new
- [tested] src/service/client.rs:145 base::Failure::new
- [tested] src/service/client.rs:149 base::ipc::read_json
- [tested] src/service/client.rs:152 base::Failure::new
- [tested] src/service/client.rs:185 base::Failure::new
- [tested] src/service/launcher.rs:5 base::Failure
- [tested] src/service/launcher.rs:5 base::Res
- [tested] src/service/launcher.rs:42 base::Failure::new
- [tested] src/service/launcher.rs:50 base::Failure::new
- [tested] src/service/launcher.rs:53 base::Failure::new
- [tested] src/service/launcher.rs:82 base::Failure::new
- [tested] src/service/lock.rs:1 base::Failure
- [tested] src/service/lock.rs:1 base::Res
- [tested] src/service/lock.rs:10 base::Failure::new
- [tested] src/service/lock.rs:13 base::Failure::new
- [tested] src/service/lock.rs:20 base::Failure::new
- [tested] src/service/lock.rs:23 base::ipc::endpoint_for
- [tested] src/service/lock.rs:25 base::atomic_write
- [tested] src/service/lock.rs:29 base::Failure::new
- [tested] src/service/lock.rs:37 base::Failure::new
- [tested] src/service/lock.rs:45 base::Failure::new
- [tested] src/service/login.rs:2 base
- [tested] src/service/login.rs:2 base::Failure
- [tested] src/service/login.rs:2 base::Res
- [tested] src/service/login.rs:40 base::Failure::new
- [tested] src/service/login.rs:41 base::proc::cmd
- [tested] src/service/login.rs:50 base::Failure::new
- [tested] src/service/login.rs:54 base::Failure::new
- [tested] src/service/login.rs:153 base::Failure::new
- [tested] src/service/login.rs:185 base::Failure::new
- [tested] src/service/login.rs:188 base::Failure::new
- [tested] src/service/login.rs:189 base::atomic_write
- [tested] src/service/login.rs:193 base::Failure::new
- [tested] src/service/login.rs:199 base::Failure::new
- [tested] src/service/mod.rs:42 base::axiom_home
- [tested] src/service/recover.rs:2 base
- [tested] src/service/recover.rs:2 base::Failure
- [tested] src/service/recover.rs:2 base::Res
- [tested] src/service/recover.rs:28 base::Failure::new
- [tested] src/service/recover.rs:31 base::Failure::new
- [tested] src/service/recover.rs:35 base::Failure::new
- [tested] src/service/recover.rs:36 base::atomic_write
- [tested] src/service/recover.rs:37 base::Failure::new
- [tested] src/service/scheduler.rs:6 base::Res
- [tested] src/service/server.rs:10 base
- [tested] src/service/server.rs:11 base::ipc
- [tested] src/service/server.rs:11 base::ipc::Conn
- [tested] src/service/server.rs:11 base::ipc::Endpoint
- [tested] src/service/server.rs:11 base::ipc::Listener
- [tested] src/service/server.rs:12 base::Failure
- [tested] src/service/server.rs:12 base::Res
- [tested] src/service/server.rs:101 base::Failure::new
- [tested] src/service/server.rs:124 base::ipc::endpoint_for
- [tested] src/service/server.rs:137 base::ipc::Listener::bind
- [tested] src/service/server.rs:208 base::atomic_write
- [tested] src/service/server.rs:364 base::Failure::new
- [tested] src/service/server.rs:410 base::Failure::new
- [tested] src/service/server.rs:425 base::Failure::new
- [tested] src/service/server.rs:462 base::Failure::new
- [tested] src/service/server.rs:516 base::now_iso
- [tested] src/service/server.rs:522 base::now_iso
- [tested] src/service/server.rs:560 base::Failure::new
- [tested] src/service/server.rs:566 base::Failure::new
- [tested] src/service/server.rs:573 base::Failure::new
- [tested] src/service/server.rs:582 base::Failure::new
- [tested] src/service/server.rs:600 base::Failure::new
- [tested] src/service/server.rs:610 base::Failure::new
- [tested] src/service/server.rs:620 base::atomic_write
- [tested] src/service/server.rs:628 base::Failure::new
- [tested] src/service/server.rs:636 base::ipc::read_json
- [tested] src/service/server.rs:648 base::ipc::write_json
- [tested] src/service/server.rs:652 base::ipc::write_json
- [tested] src/service/server.rs:671 base::ipc::write_json
- [tested] src/service/server.rs:676 base::ipc::write_json
- [tested] src/service/server.rs:699 base::ipc::write_json
- [tested] src/service/tray.rs:3 base::Failure
- [tested] src/service/tray.rs:3 base::Res
- [tested] src/service/tray.rs:73 base::proc::cmd
- [tested] src/service/tray.rs:87 base::Failure::new
- [tested] src/service/tray.rs:102 base::Failure::new

### [tested] service → goal

- [tested] src/service/recover.rs:3 goal
- [tested] src/service/recover.rs:43 goal::interrupt
- [tested] src/service/server.rs:193 goal::load

### [tested] service → host

- [tested] src/service/server.rs:14 host
- [tested] src/service/server.rs:73 host::Wish
- [tested] src/service/server.rs:196 host::Wish::resume
- [tested] src/service/server.rs:368 host::Options
- [tested] src/service/server.rs:376 host::Wish::start
- [tested] src/service/server.rs:413 host::Wish::resume
- [tested] src/service/server.rs:415 host::Options
- [tested] src/service/server.rs:423 host::Wish::start
- [tested] src/service/server.rs:485 host::Event::Started
- [tested] src/service/server.rs:492 host::Event::Text
- [tested] src/service/server.rs:493 host::Event::ToolUse
- [tested] src/service/server.rs:496 host::Event::ToolResult
- [tested] src/service/server.rs:499 host::Event::Result
- [tested] src/service/server.rs:502 host::Event::Waiting
- [tested] src/service/server.rs:507 host::Event::DiskPaused
- [tested] src/service/server.rs:512 host::Event::Exited
- [tested] src/service/server.rs:520 host::Event::Failed
- [tested] src/service/server.rs:526 host::Event::RateLimit

### [tested] service → modes

- [tested] src/service/launcher.rs:7 modes::context
- [tested] src/service/launcher.rs:7 modes::context::DEFAULT_CONTEXT_BYTES
- [tested] src/service/launcher.rs:8 modes::launch::LaunchKind
- [tested] src/service/launcher.rs:8 modes::launch::LaunchRequest
- [tested] src/service/launcher.rs:8 modes::launch::Launched
- [tested] src/service/launcher.rs:8 modes::launch::Launcher
- [tested] src/service/launcher.rs:8 modes::launch::start_child
- [tested] src/service/launcher.rs:9 modes::plaza::router::Router
- [tested] src/service/launcher.rs:9 modes::plaza::router::Routing
- [tested] src/service/launcher.rs:10 modes::providers::Ask
- [tested] src/service/launcher.rs:10 modes::providers::Provider
- [tested] src/service/launcher.rs:10 modes::providers::Reply
- [tested] src/service/launcher.rs:11 modes::runs
- [tested] src/service/launcher.rs:41 modes::launch::LaunchKind::Wish
- [tested] src/service/launcher.rs:47 modes::runs::load_session
- [tested] src/service/launcher.rs:51 modes::runs::load_run
- [tested] src/service/launcher.rs:60 modes::context::bounded

### [tested] service → routines

- [tested] src/service/launcher.rs:13 routines::LaunchRequest
- [tested] src/service/launcher.rs:13 routines::WishLauncher
- [tested] src/service/scheduler.rs:7 routines
- [tested] src/service/scheduler.rs:7 routines::WishLauncher
- [tested] src/service/scheduler.rs:7 routines::store::Store
- [tested] src/service/scheduler.rs:48 routines::store::Store::open
- [tested] src/service/scheduler.rs:87 routines::store::Store::open
- [tested] src/service/scheduler.rs:88 routines::runner::tick_while

### [tested] service → seams

- [tested] src/service/scheduler.rs:8 seams
- [tested] src/service/scheduler.rs:8 seams::ApprovalRequest
- [tested] src/service/scheduler.rs:8 seams::Decision
- [tested] src/service/scheduler.rs:8 seams::PersonApproval
- [tested] src/service/scheduler.rs:18 seams::Clock
- [tested] src/service/scheduler.rs:26 seams::SystemClock
- [tested] src/service/scheduler.rs:53 seams::Decision::Approved
- [tested] src/service/scheduler.rs:55 seams::Decision::Denied

### [tested] service → session

- [tested] src/service/mod.rs:48 session::Config::from_env
- [tested] src/service/server.rs:14 session
- [tested] src/service/server.rs:28 session::Config
- [tested] src/service/server.rs:81 session::Config

### [tested] service → usage

- [tested] src/service/server.rs:527 usage::quota::Window

### [tested] session → base

- [tested] src/session/launch.rs:2 base
- [tested] src/session/launch.rs:2 base::Failure
- [tested] src/session/launch.rs:2 base::Res
- [tested] src/session/launch.rs:37 base::Failure::new
- [tested] src/session/launch.rs:45 base::Failure::new
- [tested] src/session/launch.rs:51 base::Failure::new
- [tested] src/session/launch.rs:56 base::Failure::new
- [tested] src/session/launch.rs:103 base::proc::command
- [tested] src/session/launch.rs:114 base::proc::spawn_group
- [tested] src/session/launch.rs:115 base::Failure::new
- [tested] src/session/launch.rs:124 base::atomic_write
- [tested] src/session/launch.rs:133 base::Failure::new
- [tested] src/session/launch.rs:135 base::Failure::new
- [tested] src/session/launch.rs:140 base::proc::kill_tree
- [tested] src/session/launch.rs:163 base::Failure::new
- [tested] src/session/launch.rs:195 base::proc::kill_pid_tree
- [tested] src/session/render.rs:3 base
- [tested] src/session/render.rs:3 base::Failure
- [tested] src/session/render.rs:3 base::Res
- [tested] src/session/render.rs:42 base::resolve_command
- [tested] src/session/render.rs:43 base::axiom_home
- [tested] src/session/render.rs:61 base::Failure::new
- [tested] src/session/run.rs:4 base
- [tested] src/session/run.rs:4 base::Failure
- [tested] src/session/run.rs:4 base::Res
- [tested] src/session/run.rs:90 base::Failure::new
- [tested] src/session/run.rs:260 base::Failure::new
- [tested] src/session/run.rs:262 base::Failure::new
- [tested] src/session/run.rs:273 base::Failure::new
- [tested] src/session/run.rs:313 base::Failure::new
- [tested] src/session/run.rs:315 base::Failure::new
- [tested] src/session/run.rs:326 base::Failure::new
- [tested] src/session/run.rs:620 base::require_slug
- [tested] src/session/run.rs:629 base::Failure::new
- [tested] src/session/run.rs:637 base::Failure::from
- [tested] src/session/run.rs:718 base::proc::command
- [tested] src/session/run.rs:746 base::Failure::new
- [tested] src/session/run.rs:957 base::proc::kill_pid_tree
- [tested] src/session/run.rs:1764 base::proc::kill_tree
- [tested] src/session/stage.rs:1 base::Failure
- [tested] src/session/stage.rs:1 base::Res
- [tested] src/session/stage.rs:47 base::Failure::new
- [tested] src/session/stage.rs:87 base::Failure::new
- [tested] src/session/stage.rs:91 base::Failure::new
- [tested] src/session/stage.rs:100 base::Failure::new
- [tested] src/session/stage.rs:113 base::Failure::new
- [tested] src/session/wait.rs:6 base::Failure
- [tested] src/session/wait.rs:6 base::Res
- [tested] src/session/wait.rs:138 base::Failure::new
- [tested] src/session/wait.rs:382 base::Failure::new
- [tested] src/session/wait.rs:384 base::Failure::new
- [tested] src/session/wait.rs:390 base::Failure::new
- [tested] src/session/wait.rs:552 base::proc::cmd [test]

### [tested] session → codegraph

- [tested] src/session/render.rs:4 codegraph
- [tested] src/session/render.rs:71 codegraph::TOOL
- [tested] src/session/render.rs:94 codegraph::claude_config
- [tested] src/session/run.rs:5 codegraph
- [tested] src/session/run.rs:656 codegraph::enabled

### [tested] session → codex

- [tested] src/session/run.rs:637 codex::slots::parse
- [tested] src/session/run.rs:638 codex::slots::from_env
- [tested] src/session/run.rs:722 codex::slots::ENV

### [tested] session → council

- [tested] src/session/run.rs:5 council
- [tested] src/session/run.rs:571 council::Budgets
- [tested] src/session/run.rs:641 council::switch_remembered
- [tested] src/session/run.rs:645 council::Budgets::from_env
- [tested] src/session/run.rs:663 council::TOOL
- [tested] src/session/run.rs:667 council::SYSTEM_PROMPT
- [tested] src/session/run.rs:729 council::ENV
- [tested] src/session/run.rs:733 council::ENV
- [tested] src/session/run.rs:1253 council::remember_switch

### [tested] session → engine

- [tested] src/session/run.rs:2 engine::budgets
- [tested] src/session/run.rs:2 engine::budgets::Role
- [tested] src/session/run.rs:5 engine
- [tested] src/session/run.rs:530 engine::budgets::Role::Core
- [tested] src/session/run.rs:530 engine::budgets::check
- [tested] src/session/run.rs:623 engine::budgets::Role::Core
- [tested] src/session/run.rs:623 engine::budgets::check
- [tested] src/session/run.rs:650 engine::plugin_dir
- [tested] src/session/run.rs:1296 engine::budgets::record
- [tested] src/session/run.rs:1298 engine::budgets::Role::Core
- [tested] src/session/run.rs:1317 engine::budgets::Role::Core
- [tested] src/session/run.rs:1317 engine::budgets::check
- [tested] src/session/run.rs:1566 engine::kinds [test]
- [tested] src/session/run.rs:1566 engine::policy [test]
- [tested] src/session/run.rs:1600 engine::policy::set [test]
- [tested] src/session/run.rs:1606 engine::kinds::BUDGET_EXCEEDED [test]
- [tested] src/session/run.rs:1610 engine::policy::set [test]
- [tested] src/session/run.rs:1612 engine::policy::set [test]
- [tested] src/session/run.rs:1633 engine::kinds::BUDGET_EXCEEDED [test]
- [tested] src/session/run.rs:1661 engine::kinds::ROLE_SPEND [test]
- [tested] src/session/run.rs:1668 engine::kinds::BUDGET_EXCEEDED [test]
- [tested] src/session/run.rs:1675 engine::policy::set [test]
- [tested] src/session/stage.rs:1 engine::kinds
- [tested] src/session/stage.rs:1 engine::policy
- [tested] src/session/stage.rs:40 engine::policy::effective_models
- [tested] src/session/stage.rs:44 engine::policy::Models
- [tested] src/session/stage.rs:51 engine::policy::CoreModels::default
- [tested] src/session/stage.rs:125 engine::kinds::ROLE_SPEND

### [tested] session → goal

- [tested] src/session/launch.rs:3 goal
- [tested] src/session/launch.rs:55 goal::load
- [tested] src/session/launch.rs:76 goal::disk_pause
- [tested] src/session/launch.rs:77 goal::set_other
- [tested] src/session/run.rs:5 goal
- [tested] src/session/run.rs:245 goal::reopen
- [tested] src/session/run.rs:259 goal::load
- [tested] src/session/run.rs:279 goal::resume_disk_space
- [tested] src/session/run.rs:282 goal::reopen
- [tested] src/session/run.rs:312 goal::load
- [tested] src/session/run.rs:396 goal::load
- [tested] src/session/run.rs:397 goal::reopen
- [tested] src/session/run.rs:442 goal::record_need
- [tested] src/session/run.rs:443 goal::disk_pause
- [tested] src/session/run.rs:444 goal::load
- [tested] src/session/run.rs:482 goal::resume_disk_space
- [tested] src/session/run.rs:635 goal::record_need
- [tested] src/session/run.rs:680 goal::load
- [tested] src/session/run.rs:924 goal::load
- [tested] src/session/run.rs:951 goal::load
- [tested] src/session/run.rs:960 goal::disk_pause
- [tested] src/session/run.rs:1206 goal::progress::idle_limit
- [tested] src/session/run.rs:1211 goal::record_need
- [tested] src/session/run.rs:1342 goal::cut_off
- [tested] src/session/run.rs:1365 goal::load
- [tested] src/session/run.rs:1368 goal::progress::idle_continues
- [tested] src/session/run.rs:1384 goal::interrupt
- [tested] src/session/run.rs:1529 goal::interrupt
- [tested] src/session/stage.rs:1 goal
- [tested] src/session/stage.rs:18 goal::load
- [tested] src/session/stage.rs:37 goal::load
- [tested] src/session/stage.rs:122 goal::load
- [tested] src/session/wait.rs:7 goal
- [tested] src/session/wait.rs:7 goal::Batch
- [tested] src/session/wait.rs:7 goal::BatchEnd
- [tested] src/session/wait.rs:7 goal::Goal
- [tested] src/session/wait.rs:129 goal::load
- [tested] src/session/wait.rs:169 goal::wait_for_batch
- [tested] src/session/wait.rs:173 goal::sleep_unless_stopped
- [tested] src/session/wait.rs:243 goal::batch_ended
- [tested] src/session/wait.rs:253 goal::BatchEnd::Finished
- [tested] src/session/wait.rs:256 goal::BatchEnd::Died
- [tested] src/session/wait.rs:381 goal::load

### [tested] session → hook

- [tested] src/session/run.rs:5 hook
- [tested] src/session/run.rs:248 hook::stop_reason_in
- [tested] src/session/run.rs:1367 hook::stop_reason_in

### [tested] session → modes

- [tested] src/session/wait.rs:345 modes::runs::record_launch

### [tested] session → orch

- [tested] src/session/launch.rs:3 orch
- [tested] src/session/launch.rs:79 orch::store_for_goal
- [tested] src/session/run.rs:5 orch
- [tested] src/session/run.rs:445 orch::store_for_goal
- [tested] src/session/run.rs:915 orch::events::close_open_activities
- [tested] src/session/run.rs:925 orch::store_for_goal
- [tested] src/session/run.rs:961 orch::store_for_goal
- [tested] src/session/run.rs:1008 orch::events::heartbeat
- [tested] src/session/stage.rs:1 orch
- [tested] src/session/stage.rs:20 orch::store_for_goal
- [tested] src/session/stage.rs:22 orch::read_units
- [tested] src/session/stage.rs:27 orch::store::run
- [tested] src/session/stage.rs:38 orch::store_for_goal
- [tested] src/session/stage.rs:123 orch::store_for_goal
- [tested] src/session/stage.rs:124 orch::events::read_events

### [tested] session → provenance

- [tested] src/session/run.rs:5 provenance
- [tested] src/session/run.rs:547 provenance::Provenance
- [tested] src/session/run.rs:710 provenance::of_session
- [tested] src/session/run.rs:726 provenance::ENV

### [tested] session → setup

- [tested] src/session/run.rs:5 setup
- [tested] src/session/run.rs:916 setup::cancel_all

### [tested] session → storage

- [tested] src/session/launch.rs:5 storage
- [tested] src/session/launch.rs:6 storage::preflight
- [tested] src/session/launch.rs:6 storage::preflight::Check
- [tested] src/session/launch.rs:6 storage::preflight::Probe
- [tested] src/session/launch.rs:7 storage::Class
- [tested] src/session/launch.rs:7 storage::Ledger
- [tested] src/session/launch.rs:7 storage::Owner
- [tested] src/session/launch.rs:7 storage::Policy
- [tested] src/session/launch.rs:20 storage::preflight::Kind
- [tested] src/session/launch.rs:43 storage::preflight::Kind::Batch
- [tested] src/session/launch.rs:43 storage::preflight::Kind::CacheBuild
- [tested] src/session/launch.rs:43 storage::preflight::Kind::Unpack
- [tested] src/session/launch.rs:60 storage::Policy::load
- [tested] src/session/launch.rs:61 storage::preflight::need
- [tested] src/session/launch.rs:62 storage::preflight::reserve
- [tested] src/session/launch.rs:80 storage::preflight::notify_paused
- [tested] src/session/launch.rs:82 storage::preflight::EVENT_PREFLIGHT_PAUSED
- [tested] src/session/launch.rs:95 storage::SYSTEM_PROJECT
- [tested] src/session/launch.rs:99 storage::ensure_dir
- [tested] src/session/launch.rs:126 storage::Ledger::open
- [tested] src/session/run.rs:6 storage
- [tested] src/session/run.rs:6 storage::Class
- [tested] src/session/run.rs:6 storage::Owner
- [tested] src/session/run.rs:6 storage::Policy
- [tested] src/session/run.rs:6 storage::preflight
- [tested] src/session/run.rs:6 storage::retention
- [tested] src/session/run.rs:279 storage::preflight::os_probe
- [tested] src/session/run.rs:401 storage::preflight::REASON
- [tested] src/session/run.rs:420 storage::preflight::Check
- [tested] src/session/run.rs:420 storage::preflight::Need
- [tested] src/session/run.rs:421 storage::Policy::load
- [tested] src/session/run.rs:422 storage::preflight::need
- [tested] src/session/run.rs:424 storage::preflight::Kind::Wish
- [tested] src/session/run.rs:429 storage::preflight::guard
- [tested] src/session/run.rs:431 storage::preflight::os_probe
- [tested] src/session/run.rs:434 storage::preflight::Kind::Wish
- [tested] src/session/run.rs:440 storage::preflight::Check
- [tested] src/session/run.rs:447 storage::preflight::notify_paused
- [tested] src/session/run.rs:449 storage::preflight::EVENT_PREFLIGHT_PAUSED
- [tested] src/session/run.rs:482 storage::preflight::os_probe
- [tested] src/session/run.rs:483 storage::preflight::REASON
- [tested] src/session/run.rs:629 storage::preflight::REASON
- [tested] src/session/run.rs:675 storage::SYSTEM_PROJECT
- [tested] src/session/run.rs:678 storage::Class::Logs
- [tested] src/session/run.rs:678 storage::ensure_dir
- [tested] src/session/run.rs:682 storage::SYSTEM_PROJECT
- [tested] src/session/run.rs:686 storage::worktree::is_linked_worktree
- [tested] src/session/run.rs:687 storage::worktree::register
- [tested] src/session/run.rs:938 storage::Policy::load
- [tested] src/session/run.rs:939 storage::preflight::os_probe
- [tested] src/session/run.rs:940 storage::preflight::low_disk
- [tested] src/session/run.rs:946 storage::retention::pressure_cleanup
- [tested] src/session/run.rs:963 storage::preflight::notify_paused
- [tested] src/session/run.rs:965 storage::preflight::EVENT_DISK_PAUSE
- [tested] src/session/run.rs:1004 storage::worktree::announce_merged

### [tested] setup → base

- [tested] src/setup/mod.rs:1 base
- [tested] src/setup/mod.rs:1 base::Failure
- [tested] src/setup/mod.rs:1 base::Res
- [tested] src/setup/mod.rs:1 base::proc
- [tested] src/setup/mod.rs:39 base::Failure::new
- [tested] src/setup/mod.rs:42 base::Failure::new
- [tested] src/setup/mod.rs:135 base::require_slug
- [tested] src/setup/mod.rs:189 base::atomic_write
- [tested] src/setup/mod.rs:317 base::proc::scratch_env
- [tested] src/setup/mod.rs:319 base::proc::cmd
- [tested] src/setup/mod.rs:337 base::proc::spawn_group
- [tested] src/setup/mod.rs:341 base::now_iso
- [tested] src/setup/mod.rs:342 base::now_iso
- [tested] src/setup/mod.rs:351 base::now_iso
- [tested] src/setup/mod.rs:354 base::proc::terminate_tree
- [tested] src/setup/mod.rs:401 base::proc::terminate_tree
- [tested] src/setup/mod.rs:410 base::proc::terminate_tree
- [tested] src/setup/mod.rs:430 base::now_iso
- [tested] src/setup/mod.rs:444 base::atomic_write
- [tested] src/setup/mod.rs:468 base::proc::pid_alive
- [tested] src/setup/mod.rs:495 base::now_iso
- [tested] src/setup/mod.rs:497 base::proc::pid_alive
- [tested] src/setup/mod.rs:499 base::proc::kill_pid_tree
- [tested] src/setup/mod.rs:509 base::proc::wait_pid_exit
- [tested] src/setup/mod.rs:510 base::Failure::new
- [tested] src/setup/mod.rs:546 base::Failure::new
- [tested] src/setup/mod.rs:565 base::Failure::new

### [tested] setup → orch

- [tested] src/setup/mod.rs:2 orch::scratch_dir
- [tested] src/setup/mod.rs:261 orch::store::storage_context
- [tested] src/setup/mod.rs:517 orch::store::storage_context

### [tested] setup → storage

- [tested] src/setup/mod.rs:262 storage::Policy::load
- [tested] src/setup/mod.rs:264 storage::preflight::Kind::CacheBuild
- [tested] src/setup/mod.rs:266 storage::preflight::Kind::SetupStep
- [tested] src/setup/mod.rs:269 storage::preflight::need
- [tested] src/setup/mod.rs:270 storage::preflight::os_probe
- [tested] src/setup/mod.rs:271 storage::preflight::reserve
- [tested] src/setup/mod.rs:286 storage::ensure_dir
- [tested] src/setup/mod.rs:289 storage::Class::Evidence
- [tested] src/setup/mod.rs:292 storage::preflight::notify_paused
- [tested] src/setup/mod.rs:294 storage::preflight::EVENT_PREFLIGHT_PAUSED
- [tested] src/setup/mod.rs:307 storage::register_quiet
- [tested] src/setup/mod.rs:310 storage::Class::BuildCache
- [tested] src/setup/mod.rs:315 storage::Class::Scratch
- [tested] src/setup/mod.rs:315 storage::ensure_dir
- [tested] src/setup/mod.rs:316 storage::Ledger::open
- [tested] src/setup/mod.rs:318 storage::worktree::worker_env
- [tested] src/setup/mod.rs:383 storage::Lease
- [tested] src/setup/mod.rs:384 storage::preflight::Reservation
- [tested] src/setup/mod.rs:519 storage::ledger::normalize
- [tested] src/setup/mod.rs:520 storage::ledger::normalize
- [tested] src/setup/mod.rs:525 storage::Ledger::open
- [tested] src/setup/mod.rs:528 storage::EntryState::Deleted
- [tested] src/setup/mod.rs:531 storage::Ledger::open
- [tested] src/setup/mod.rs:533 storage::Class::Scratch
- [tested] src/setup/mod.rs:542 storage::retention::remove_scratch
- [tested] src/setup/mod.rs:550 storage::retention::remove_scratch

### [tested] storage → base

- [tested] src/storage/archive.rs:2 base
- [tested] src/storage/archive.rs:2 base::Failure
- [tested] src/storage/archive.rs:2 base::Res
- [tested] src/storage/archive.rs:61 base::atomic_write
- [tested] src/storage/archive.rs:101 base::Failure::new
- [tested] src/storage/archive.rs:114 base::unique
- [tested] src/storage/lane.rs:13 base
- [tested] src/storage/lane.rs:13 base::Failure
- [tested] src/storage/lane.rs:13 base::Res
- [tested] src/storage/lane.rs:50 base::Failure::new
- [tested] src/storage/lane.rs:56 base::require_slug
- [tested] src/storage/lane.rs:169 base::Failure::new
- [tested] src/storage/lane.rs:204 base::Failure::new
- [tested] src/storage/lane.rs:278 base::proc::cmd
- [tested] src/storage/lane.rs:291 base::Failure::new
- [tested] src/storage/lane.rs:304 base::Failure::new
- [tested] src/storage/ledger.rs:1 base
- [tested] src/storage/ledger.rs:1 base::Failure
- [tested] src/storage/ledger.rs:1 base::Res
- [tested] src/storage/ledger.rs:93 base::Failure::new
- [tested] src/storage/ledger.rs:285 base::require_slug
- [tested] src/storage/ledger.rs:292 base::Failure::new
- [tested] src/storage/ledger.rs:421 base::Failure::new
- [tested] src/storage/ledger.rs:470 base::require_slug
- [tested] src/storage/ledger.rs:511 base::proc::pid_alive
- [tested] src/storage/ledger.rs:588 base::require_slug
- [tested] src/storage/mod.rs:1 base::Failure
- [tested] src/storage/mod.rs:1 base::Res
- [tested] src/storage/mod.rs:41 base::Failure::new
- [tested] src/storage/policy.rs:1 base::Failure
- [tested] src/storage/policy.rs:1 base::Res
- [tested] src/storage/policy.rs:53 base::Failure::new
- [tested] src/storage/policy.rs:56 base::Failure::new
- [tested] src/storage/preflight.rs:3 base
- [tested] src/storage/preflight.rs:3 base::Failure
- [tested] src/storage/preflight.rs:3 base::Res
- [tested] src/storage/preflight.rs:72 base::Failure::new
- [tested] src/storage/preflight.rs:75 base::Failure::new
- [tested] src/storage/preflight.rs:78 base::Failure::new
- [tested] src/storage/preflight.rs:414 base::proc::pid_alive
- [tested] src/storage/retention.rs:3 base
- [tested] src/storage/retention.rs:3 base::Failure
- [tested] src/storage/retention.rs:3 base::Res
- [tested] src/storage/retention.rs:60 base::Failure::new
- [tested] src/storage/retention.rs:308 base::now_iso
- [tested] src/storage/retention.rs:470 base::now_iso
- [tested] src/storage/retention.rs:493 base::now_iso
- [tested] src/storage/usage.rs:2 base::Res
- [tested] src/storage/worktree.rs:7 base
- [tested] src/storage/worktree.rs:7 base::Failure
- [tested] src/storage/worktree.rs:7 base::Res
- [tested] src/storage/worktree.rs:56 base::Failure::new
- [tested] src/storage/worktree.rs:63 base::proc::cmd
- [tested] src/storage/worktree.rs:71 base::proc::capture
- [tested] src/storage/worktree.rs:73 base::Failure::new
- [tested] src/storage/worktree.rs:93 base::Failure::new
- [tested] src/storage/worktree.rs:225 base::slug_for_dir
- [tested] src/storage/worktree.rs:426 base::slug_for_dir
- [tested] src/storage/worktree.rs:474 base::now_iso
- [tested] src/storage/worktree.rs:495 base::Failure::new
- [tested] src/storage/worktree.rs:497 base::Failure::new
- [tested] src/storage/worktree.rs:514 base::Failure::new

### [tested] storage → engine

- [tested] src/storage/retention.rs:231 engine::build_id

### [tested] storage → goal

- [tested] src/storage/worktree.rs:8 goal::Goal

### [tested] storage → orch

- [tested] src/storage/preflight.rs:4 orch::events
- [tested] src/storage/preflight.rs:580 orch::events::append_event
- [tested] src/storage/worktree.rs:9 orch::events
- [tested] src/storage/worktree.rs:9 orch::store
- [tested] src/storage/worktree.rs:463 orch::store::wish_store
- [tested] src/storage/worktree.rs:465 orch::events::append_event

### [tested] usage → base

- [tested] src/usage/extensions.rs:1 base::Failure
- [tested] src/usage/extensions.rs:1 base::Res
- [tested] src/usage/extensions.rs:55 base::Failure::new
- [tested] src/usage/extensions.rs:62 base::Failure::new
- [tested] src/usage/laya.rs:1 base::Failure
- [tested] src/usage/laya.rs:1 base::Res
- [tested] src/usage/laya.rs:41 base::Failure::new
- [tested] src/usage/laya.rs:48 base::Failure::new
- [tested] src/usage/laya.rs:107 base::Failure::new
- [tested] src/usage/laya.rs:170 base::Failure::new
- [tested] src/usage/mod.rs:21 base
- [tested] src/usage/mod.rs:21 base::Failure
- [tested] src/usage/mod.rs:21 base::Res
- [tested] src/usage/mod.rs:284 base::axiom_home
- [tested] src/usage/mod.rs:318 base::Failure::new
- [tested] src/usage/mod.rs:403 base::require_slug
- [tested] src/usage/mod.rs:412 base::Failure::new
- [tested] src/usage/mod.rs:419 base::Failure::new
- [tested] src/usage/mod.rs:837 base::Failure::new
- [tested] src/usage/mod.rs:844 base::Failure::new
- [tested] src/usage/pools.rs:3 base::Failure
- [tested] src/usage/pools.rs:3 base::Res
- [tested] src/usage/pools.rs:94 base::Failure::new
- [tested] src/usage/pools.rs:97 base::Failure::new
- [tested] src/usage/pools.rs:237 base::Failure::new
- [tested] src/usage/review_stats.rs:1 base::Failure
- [tested] src/usage/review_stats.rs:1 base::Res
- [tested] src/usage/review_stats.rs:63 base::require_slug
- [tested] src/usage/review_stats.rs:429 base::Failure::new
- [tested] src/usage/review_stats.rs:434 base::Failure::new
- [tested] src/usage/scan.rs:2 base::Failure
- [tested] src/usage/scan.rs:2 base::Res
- [tested] src/usage/scan.rs:426 base::Failure::new

### [tested] usage → hook

- [tested] src/usage/scan.rs:323 hook::MAX_READ_LINES

### [tested] usage → laya

- [tested] src/usage/laya.rs:45 laya::laya_dir
- [tested] src/usage/laya.rs:59 laya::laya_dir

### [tested] usage → orch

- [tested] src/usage/laya.rs:47 orch::store::lock_store
- [tested] src/usage/review_stats.rs:2 orch
- [tested] src/usage/review_stats.rs:2 orch::events::Event
- [tested] src/usage/review_stats.rs:74 orch::read_units
- [tested] src/usage/review_stats.rs:76 orch::events::read_events
- [tested] src/usage/review_stats.rs:120 orch::receipts::read_routing
- [tested] src/usage/review_stats.rs:139 orch::events::UNIT_STATE
- [tested] src/usage/review_stats.rs:158 orch::wish_store
- [tested] src/usage/review_stats.rs:159 orch::wish_stores
- [tested] src/usage/review_stats.rs:267 orch::events::read_events
- [tested] src/usage/review_stats.rs:332 orch::read_units
- [tested] src/usage/review_stats.rs:333 orch::evidence
- [tested] src/usage/review_stats.rs:336 orch::parse_brief
- [tested] src/usage/review_stats.rs:342 orch::FIXES_KIND
- [tested] src/usage/review_stats.rs:343 orch::receipts::parse_timestamp
- [tested] src/usage/review_stats.rs:418 orch::wish_store
- [tested] src/usage/review_stats.rs:422 orch::wish_stores
- [tested] src/usage/review_stats.rs:436 orch::wish_stores
- [tested] src/usage/review_stats.rs:484 orch::is_wish_id

### [tested] usage → session

- [tested] src/usage/report.rs:2 session::render::comma

### [tested] usage → storage

- [tested] src/usage/mod.rs:307 storage::archive::archived_path
- [tested] src/usage/mod.rs:322 storage::archive::list
- [tested] src/usage/mod.rs:333 storage::archive::exists
- [tested] src/usage/mod.rs:350 storage::archive::exists
- [tested] src/usage/mod.rs:384 storage::archive::read
- [tested] src/usage/mod.rs:475 storage::archive::read
- [tested] src/usage/scan.rs:427 storage::archive::read
- [tested] src/usage/scan.rs:444 storage::archive::read
- [tested] src/usage/scan.rs:462 storage::archive::read

### [tested] workshop → base

- [tested] src/workshop/api.rs:7 base
- [tested] src/workshop/api.rs:7 base::Failure
- [tested] src/workshop/api.rs:7 base::Res
- [tested] src/workshop/api.rs:60 base::Failure::new
- [tested] src/workshop/api.rs:63 base::Failure::new
- [tested] src/workshop/api.rs:100 base::atomic_write
- [tested] src/workshop/api.rs:114 base::Failure::new
- [tested] src/workshop/api.rs:151 base::now_iso
- [tested] src/workshop/api.rs:159 base::now_iso
- [tested] src/workshop/api.rs:310 base::proc::command
- [tested] src/workshop/api.rs:345 base::Failure::new
- [tested] src/workshop/approval.rs:2 base
- [tested] src/workshop/approval.rs:2 base::Failure
- [tested] src/workshop/approval.rs:2 base::Res
- [tested] src/workshop/approval.rs:48 base::Failure::new
- [tested] src/workshop/approval.rs:57 base::now_iso
- [tested] src/workshop/approval.rs:59 base::Failure::new
- [tested] src/workshop/approval.rs:61 base::Failure::new
- [tested] src/workshop/approval.rs:62 base::Failure::new
- [tested] src/workshop/approval.rs:62 base::atomic_write
- [tested] src/workshop/host.rs:7 base
- [tested] src/workshop/host.rs:7 base::Failure
- [tested] src/workshop/host.rs:7 base::Res
- [tested] src/workshop/host.rs:7 base::proc
- [tested] src/workshop/host.rs:78 base::Failure::new
- [tested] src/workshop/host.rs:100 base::atomic_write
- [tested] src/workshop/host.rs:116 base::proc::pid_alive
- [tested] src/workshop/host.rs:165 base::Failure::new
- [tested] src/workshop/host.rs:193 base::proc::pid_alive
- [tested] src/workshop/host.rs:194 base::Failure::new
- [tested] src/workshop/host.rs:204 base::proc::pid_alive
- [tested] src/workshop/host.rs:205 base::Failure::new
- [tested] src/workshop/host.rs:212 base::proc::kill_pid_tree
- [tested] src/workshop/host.rs:237 base::require_slug
- [tested] src/workshop/host.rs:253 base::Failure::new
- [tested] src/workshop/host.rs:256 base::Failure::new
- [tested] src/workshop/host.rs:269 base::proc::command
- [tested] src/workshop/host.rs:275 base::Failure::new
- [tested] src/workshop/host.rs:293 base::proc::command
- [tested] src/workshop/host.rs:302 base::Failure::new
- [tested] src/workshop/host.rs:302 base::proc::spawn_group
- [tested] src/workshop/host.rs:318 base::now_iso
- [tested] src/workshop/host.rs:323 base::proc::kill_tree
- [tested] src/workshop/host.rs:433 base::proc::pid_alive
- [tested] src/workshop/host.rs:444 base::proc::wait_pid_exit
- [tested] src/workshop/host.rs:481 base::proc::pid_alive
- [tested] src/workshop/host.rs:487 base::proc::wait_pid_exit
- [tested] src/workshop/manifest.rs:2 base
- [tested] src/workshop/manifest.rs:2 base::Failure
- [tested] src/workshop/manifest.rs:2 base::Res
- [tested] src/workshop/manifest.rs:38 base::Failure::new
- [tested] src/workshop/manifest.rs:41 base::require_slug
- [tested] src/workshop/manifest.rs:68 base::Failure::new
- [tested] src/workshop/manifest.rs:73 base::Failure::new
- [tested] src/workshop/manifest.rs:76 base::Failure::new
- [tested] src/workshop/permissions.rs:2 base::Failure
- [tested] src/workshop/permissions.rs:2 base::Res
- [tested] src/workshop/permissions.rs:26 base::Failure::new
- [tested] src/workshop/permissions.rs:125 base::Failure::new
- [tested] src/workshop/permissions.rs:182 base::Failure::new
- [tested] src/workshop/permissions.rs:245 base::Failure::new
- [tested] src/workshop/router.rs:6 base::Failure
- [tested] src/workshop/router.rs:6 base::Res
- [tested] src/workshop/router.rs:63 base::Failure::new
- [tested] src/workshop/router.rs:74 base::Failure::new
- [tested] src/workshop/router.rs:76 base::Failure::new
- [tested] src/workshop/services.rs:3 base
- [tested] src/workshop/services.rs:3 base::Failure
- [tested] src/workshop/services.rs:3 base::Res
- [tested] src/workshop/services.rs:41 base::Failure::new
- [tested] src/workshop/services.rs:67 base::Failure::new
- [tested] src/workshop/services.rs:98 base::Failure::new
- [tested] src/workshop/services.rs:120 base::Failure::new
- [tested] src/workshop/services.rs:131 base::Failure::new
- [tested] src/workshop/services.rs:179 base::Failure::new
- [tested] src/workshop/services.rs:201 base::Failure::new
- [tested] src/workshop/services.rs:212 base::proc::command
- [tested] src/workshop/services.rs:216 base::Failure::new
- [tested] src/workshop/services.rs:219 base::Failure::new
- [tested] src/workshop/services.rs:253 base::Failure::new
- [tested] src/workshop/services.rs:253 base::proc::spawn_group
- [tested] src/workshop/services.rs:273 base::proc::kill_tree
- [tested] src/workshop/services.rs:275 base::Failure::new
- [tested] src/workshop/services.rs:277 base::Failure::new
- [tested] src/workshop/services.rs:284 base::proc::kill_tree
- [tested] src/workshop/services.rs:285 base::Failure::new
- [tested] src/workshop/services.rs:295 base::proc::kill_pid_tree

### [tested] workshop → codex

- [tested] src/workshop/services.rs:4 codex
- [tested] src/workshop/services.rs:72 codex::slots::acquire
- [tested] src/workshop/services.rs:158 codex::AppServer
- [tested] src/workshop/services.rs:163 codex::RunRequest

### [tested] workshop → laya

- [tested] src/workshop/router.rs:7 laya::router
- [tested] src/workshop/router.rs:82 laya::router::observe_routing

### [tested] workshop → seams

- [tested] src/workshop/api.rs:8 seams::sha256_hex
- [tested] src/workshop/approval.rs:3 seams::ApprovalRequest
- [tested] src/workshop/approval.rs:3 seams::Decision
- [tested] src/workshop/approval.rs:3 seams::PersonApproval
- [tested] src/workshop/approval.rs:47 seams::Decision::Approved
- [tested] src/workshop/host.rs:8 seams::PersonApproval
- [tested] src/workshop/permissions.rs:3 seams::sha256_hex

### [tested] workshop → usage

- [tested] src/workshop/api.rs:9 usage::extensions
- [tested] src/workshop/api.rs:9 usage::extensions::ExtRecord
- [tested] src/workshop/api.rs:167 usage::extensions::read
- [tested] src/workshop/api.rs:168 usage::extensions::by_module
- [tested] src/workshop/api.rs:283 usage::extensions::append
- [tested] src/workshop/router.rs:8 usage::extensions
- [tested] src/workshop/router.rs:8 usage::extensions::ExtRecord
- [tested] src/workshop/router.rs:62 usage::extensions::append
