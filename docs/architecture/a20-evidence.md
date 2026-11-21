# A20 架構證據

## Baseline

基準為 8ac27f4b（beta.1）加 b36b0dbb（council-read）。本文件的整合版測量對象為 deddcbde6f8935f15b71820280b9488f14b70e75。beta.1 的完整 SHA 由 metrics-8ac27f4b.json 的 commit 欄位記錄。

現行量測由 Rust `axiom::slop::edges` 讀取指定 Git commit。歷史資料的產製流程見 refs/planb/round2/README.md 的「How it was made」。`cargo test --locked --offline --test arch_gates` 會重量測並核對 Q4 及 R4 證據。

refs/planb/ruling.md「Corrections the investigate module applies before round 3」第 4 項指出，早期 m-deddcbde.json 的 commit 是 "unknown"。目前兩份記錄的 commit 欄位皆已標記來源。

PO-108（Potato 採用表 C27–C29）。`deddcbde` 的 `src/**/*.rs` 共 533 個 Git blob、177,706 行。重算法為用 `git ls-tree -rz deddcbde -- src` 列出 `.rs` 檔案的物件 ID，以 `git cat-file --batch` 讀取 blob，逐檔加總 LF 位元組數。C28 的 34 個公開頂層模組見下方 `pub_mods`。C29 的 token 總量、每日 token 及耗時均未驗證。

以下計數由本次未存入 repo 的 Python 標準函式庫 one-off 直接讀取兩份 JSON 重算。陣列項目數用 len；test-only edges 用 sum(e['test_only'] for e in edges)；fan-out 用 len(fan_out[module])。檔案行數直接取 big_files[].lines；line_comments 是量測器已產生的整數，不另掃原始碼。

`docs/architecture/data/metrics-8ac27f4b.json`：commit = `8ac27f4bd518298ec26a3275a2df2663eefcad0c`。

- `top_modules`: 34
- `edges`: 218
- `cycles`: 21
- `sccs`: 2
- `sccs[] sizes`: 20, 2
- `edges[].test_only = true`: 1
- `fan_out.desktop`: 22
- `fan_out.cli`: 23
- `fan_out.orch`: 12
- `fan_out.bridge`: 16
- `big_files`: 24
- `ignored`: 34
- `group_skips`: 12
- `pub_mods`: 34
- `domain_edges`: 3
- `bin_uses`: 4
- `reexports`: 8
- `line_comments`: 1155

`docs/architecture/data/metrics-deddcbde.json`：commit = `deddcbde6f8935f15b71820280b9488f14b70e75`。

- `top_modules`: 34
- `edges`: 218
- `cycles`: 21
- `sccs`: 2
- `sccs[] sizes`: 20, 2
- `edges[].test_only = true`: 1
- `fan_out.desktop`: 22
- `fan_out.cli`: 23
- `fan_out.orch`: 12
- `fan_out.bridge`: 16
- `big_files`: 25
- `ignored`: 34
- `group_skips`: 12
- `pub_mods`: 34
- `domain_edges`: 3
- `bin_uses`: 4
- `reexports`: 8
- `line_comments`: 1195

主張與裁定來源為 refs/planb/investigation.md §5.1–5.3；修正優先依 refs/planb/ruling.md。Fix 使用 refs/planb/modules.md 與 build-plan-final.md 的 module id。下文 confirmed 對既有問題表示證據成立；對 X 類提案表示已採納的要求，不表示實作或效益已驗收。partial 保留原報告的限制，或標明後續裁定造成的差異。

Pstack 來源為 refs/pstack/skills/principle-explain-the-number/SKILL.md、principle-encode-lessons-in-structure/SKILL.md 與 poteto-mode/playbooks/investigation.md。採用可追查的數字與結構性檢查；調整 investigation 的交付格式以符合本模組 CONTRACT。本次只寫證據文件，不實作修正。

Owner rule: no caps; independent modules start in parallel, contract-first。帳務 circuit breaker 改為用量計量、無進展暫停與告警。各節的 Fix 是責任歸屬，不代表串行啟動的依賴。

### K1

保留防作弊 TDD 狀態機

Evidence: refs/planb/investigation.md:276；engine/DISPATCH.md:32。既有守門測試為 tests/test_first.rs:182 red_then_implement_order、:203 red_compile_error_invalid、:219 red_tampered。這是原始碼證據，本次未執行 Rust 測試。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adapt, 保留防竄改機制，以 continuation 與 characterization row 修正拒絕合法工作的路徑。
Fix: orch-core（refs/planb/modules.md；build-plan-final.md §5.3）。
Owner rule: 契約優先；既有程式可用 continuation rows，不以新增 RED 阻斷已完成工作。

### K2

保留 prompt 與 context 大小檢查

Evidence: refs/planb/investigation.md:277；tests/prompt_size.rs:8 prompt_sizes_stay_within_caps、:29 cap_check_rejects_one_byte_over 是既有守門測試。原報告的位元組數屬當時 checkout，不宣稱為本次重測。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adapt, 大小檢查由 registry 維護，保留可檢查的 context 組裝規則。
Fix: prompts, registry, briefs。
Owner rule: no caps：context 組裝限制不得變成刪除工作或提早停止的上限；不以大小檢查主張任務已完成。

### K3

保留誠實 A/B 紀錄

Evidence: refs/planb/investigation.md:278；docs/graph-ab.md 的 Protocol、Metrics 與 Current status。既有守門測試 tests/graph_ab_live.rs:275 unset_is_not_measured、:404 failed_sessions_never_measure_zero_usage、:499 transcript_usage_preserves_unreported_classes，分別保留未測量及未知用量狀態。
Verdict: confirmed
Pstack: principle-explain-the-number, adopt, 保留原始量測與失敗結果，未知用量不記為零。
Fix: ab-freeze, ab-run。
Owner rule: 凍結驗收門檻與評估資料，不以開發資料當獨立驗收，也不為結果改門檻。

### K4

保留 wish store、lock timeout 與 resume

Evidence: refs/planb/investigation.md:279；src/orch/store.rs:372 的 LOCK_WAIT。既有測試 tests/wish_store.rs:21 consecutive_wishes_isolate_store_and_resume、tests/resume_attempts.rs:138 kill_mid_worker_resumes_same_attempt、src/orch/store.rs:2626 the_lock_file_names_its_holder_and_waiters_report_it。refs/planb/ruling.md「Astra B3」修正 events.lock 仍可能無限等待，不能從 store timeout 推論所有鎖都安全。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adapt, 保留隔離與恢復測試，將遺漏的 events lock 納入有期限的檢查。
Fix: orch-core；investigate 捕捉掛起原因。
Owner rule: 契約優先；鎖定診斷依 council delta 裁定，不猜測 fin 掛起的觸發原因。

### P1

同一工作有重複路徑

Evidence: refs/planb/investigation.md:280；src/codegraph/ 與 graph::code 並存，cli、codex、session 是前者的 callers。src/desktop/live.rs:265、:442 的私有 background 與 docs/seams.md:12 的 wired background 並存。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 由單一服務路徑與可驗證的邊界消除重複機制。
Fix: arch-core-cycles, supervise, core-session, arch-live, arch-close。
Owner rule: 各模組 start in parallel, contract-first；修正歸屬不新增不必要的 DEPENDS。

### P2

被略過的 gates

Evidence: `docs/architecture/data/metrics-deddcbde.json` 的 ignored = 34 項、group_skips = 12 項；`docs/architecture/data/metrics-8ac27f4b.json` 同名 keys 的項目數相同。group_skips[].group 列出 deps 與 tokens 的 mini、modes、overlays、panels、run、wishes。refs/planb/investigation.md:281。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 用 registry 與不可略過的 gates 取代提醒。
Fix: arch-ignores, desk-gates, desk-mini, desk-modes, desk-overlays, desk-panels, desk-run, desk-wishes。
Owner rule: 不放寬斷言；移除 skips 後以原門檻驗收。

### P3

self-check 是否阻擋 review

Evidence: refs/planb/investigation.md:282；src/orch/evidence.rs:916–920 與 src/review/roles.rs:99–104 會在 self-check 未通過時拒絕記錄 review。但 Claude reviewer 已先執行，beta.1 事件 seq 639、1036、1434 顯示 review 通過後仍無法記錄。
Verdict: partial
Pstack: principle-encode-lessons-in-structure, adopt, 將 proof gate 放在 reviewer 啟動點，讓檢查先於花費。
Fix: proof-receipts, supervise。
Owner rule: no caps；先做必要的證據檢查，不能以帳務上限代替狀態修正。

### P4

產品 AST lint 與非文件註解

Evidence: refs/planb/investigation.md:283 記錄產品 AST lint 缺口。`docs/architecture/data/metrics-8ac27f4b.json` 的 line_comments = 1155；`docs/architecture/data/metrics-deddcbde.json` 的 line_comments = 1195。原文件聲稱 994（同一 investigation 列引述），不是目前實測值。
Verdict: confirmed
Pstack: principle-explain-the-number, adopt, 使用量測器的非 doc 行註解定義，分開歷史說法與版本數值。
Fix: slop-lint（新增行）, evolve-loop（Gardener trial）。
Owner rule: 不順手重寫既有產品碼；lint 的適用範圍依模組契約。

### P5

固定 pipeline

Evidence: refs/planb/investigation.md:284；engine/DISPATCH.md:32 固定 RED、implement、VERIFY matrix、self-check；該次 source 調查未找到 src/ 的 playbook routing。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 將 playbook 選擇做成可測機制。
Fix: playbook-router。
Owner rule: contract-first；路由依任務需要，不另加阻擋獨立模組啟動的流程。

### P6

缺少 benchmark arithmetic 與 restate

Evidence: refs/planb/investigation.md:285：src/ 與 tools/ 未找到 Amdahl check，prompts 未有 restate 步驟。這是調查時的缺口，不是任何效能提升的證據。
Verdict: confirmed
Pstack: principle-explain-the-number, adopt, 先定義會改變決策的量測，再解釋限制因素。
Fix: bench, briefs（orch::premise）。
Owner rule: 先固定評估與隔離方式；不得以未量測的改善宣稱通過。

### P7

缺少 PROOF、LIMITS 與 missing-check 狀態

Evidence: refs/planb/investigation.md:286：src/ 無 blocked_missing_check；evidence rows 已有 E01 tree、E03 command/exit，E02 RED 僅部分存在，E04 PROOF 與 E05 LIMITS 缺少。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 以 receipt schema 與 gate 表達缺證據狀態。
Fix: proof-receipts, verify-harness。
Owner rule: 缺檢查必須阻擋完成；不可將 NOT_RUN 當成通過。

### S1

雙向依賴與 SCC

Evidence: `docs/architecture/data/metrics-deddcbde.json` 的 cycles = 21 組；sccs = 2 個非平凡 SCC，大小由各 sccs[] 的 len 得出。edges = 218，其中 edges[].test_only 為 true 的項目有 1 個。refs/planb/investigation.md:287 與 §5.1；refs/planb/round2/inputs/xcheck-deddcbde.txt 獨立交叉核對。
Verdict: confirmed
Pstack: principle-explain-the-number, adopt, 交代掃描定義、test-only 邊與獨立交叉核對；不沿用未交代方法的數字。
Fix: arch-metrics, council-gate, arch-core-cycles, arch-layers, arch-close。
Owner rule: E1 起同時守住 pair 與 SCC；不把只拆已列 pairs 當成 DAG 驗收。

Pairs (engine/arch/baseline.json): 21
- bridge <-> orch
- cli <-> desktop
- codex <-> council
- codex <-> engine
- codex <-> orch
- council <-> engine
- council <-> orch
- council <-> paper
- council <-> research_program
- engine <-> orch
- engine <-> storage
- goal <-> orch
- goal <-> storage
- graph <-> memory
- graph <-> orch
- hook <-> usage
- laya <-> orch
- laya <-> usage
- orch <-> research_program
- orch <-> setup
- orch <-> storage
SCC sizes: 20, 2
- SCC 1: bridge, codex, council, engine, evolve, goal, graph, hook, laya, memory, modes, orch, paper, provenance, research_program, review, session, setup, storage, usage
- SCC 2: cli, desktop

原文件的 13 組是 refs/planb/investigation.md §5.1 引述的舊數字，方法未交代。該節與獨立 xcheck 記錄：只掃單行 `use crate::X` 會找到 1 組。這說明掃描方式會漏算；不能據此認定 13 的實際計算方法。

唯一 test-only edge 為 orch -> bridge；`docs/architecture/data/metrics-deddcbde.json` 的 uses 中對應 src/orch/summary.rs:273 bridge::call_body。移除 edges[].test_only 的邊後，再篩 cycles 中兩個方向皆存在的 pair，得 20 組 production-only pairs。大 SCC 因此失去 bridge；見 refs/planb/round2/layer-proposal.json 的 sccs_non_test 與獨立 xcheck。

E1 合併起，tests/arch_gates.rs 的 ratchet 同時要求：不得新增 pair；任何模組不得加入 baseline 時不屬於它的 SCC。依據 refs/planb/build-plan-final.md §7.5。只擋雙向 pair 會漏掉較長的環，不能取代 SCC 規則。

### S2

Fan-out

Evidence: `docs/architecture/data/metrics-deddcbde.json` 的 fan_out.desktop、fan_out.cli、fan_out.orch、fan_out.bridge 陣列長度依序為 22, 23, 12, 16；`docs/architecture/data/metrics-8ac27f4b.json` 同名 keys 相同。原文件為 18、14、11、8，見 refs/planb/investigation.md:288。
Verdict: confirmed
Pstack: principle-explain-the-number, adopt, 使用完整目標集合的長度，記錄舊數字低估，不只比較總數。
Fix: council-gate（目標集合）, arch-close。
Owner rule: E1 ratchet 不准 fan-out 增加原 baseline 沒有的模組；最終目標由 council 裁定。

### S3

orch 與 bridge 的 domain 依賴

Evidence: `docs/architecture/data/metrics-deddcbde.json` 的 domain_edges = 3 項，test_only 均為 false；`docs/architecture/data/metrics-8ac27f4b.json` 的 domain_edges 相同。refs/planb/investigation.md:289。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 將研究 domain 邊界落在 seam，並以來源檔案守門。
Fix: accept-gate, council-followup（seams::domain）, arch-close。
Owner rule: 契約優先；先定 seam，獨立模組可用 fakes 平行驗證。

- bridge -> paper: src/bridge/paper_tool.rs
- bridge -> research_program: src/bridge/council_tool.rs, src/bridge/paper_tool.rs
- orch -> research_program: src/orch/evidence.rs

### S4

超過檔案行數門檻

Evidence: `docs/architecture/data/metrics-8ac27f4b.json` 的 big_files 有 24 項；`docs/architecture/data/metrics-deddcbde.json` 的 big_files 有 25 項。新增項目為 src/council/member.rs；其行數及下列每個行數均直接來自後者 big_files[].lines。門檻是 src/ 下每個 .rs 檔超過 1,000 行，依 refs/planb/ruling.md D5；refs/planb/investigation.md:290。
Verdict: confirmed
Pstack: principle-explain-the-number, adopt, 按版本列出所有超標檔案，不用 salvage 的檔案大小替代基準。
Fix: arch-split-mesh, arch-split-wishes, arch-split-run, arch-split-panels, arch-split-research, arch-split-shell, arch-split-overlays, arch-live, council-followup, arch-close；其餘檔案由 arch-close 依 PATHS 協調。
Owner rule: 拆檔不改行為；驗收門檻維持 D5，不因現有檔案過大而放寬。

- src/bridge/codex_tool.rs: 1076 lines
- src/council/member.rs: 1416 lines
- src/council/mod.rs: 1595 lines
- src/desktop/composer.rs: 1991 lines
- src/desktop/control.rs: 1824 lines
- src/desktop/detail.rs: 2529 lines
- src/desktop/live.rs: 6704 lines
- src/desktop/memory.rs: 1066 lines
- src/desktop/mesh.rs: 3672 lines
- src/desktop/model.rs: 1356 lines
- src/desktop/ornament.rs: 1020 lines
- src/desktop/palette.rs: 1830 lines
- src/desktop/research/adapter.rs: 1944 lines
- src/desktop/run_view.rs: 2589 lines
- src/desktop/shell.rs: 2500 lines
- src/desktop/todo.rs: 2364 lines
- src/desktop/usage.rs: 1815 lines
- src/desktop/wishes.rs: 1337 lines
- src/hook/mod.rs: 1227 lines
- src/orch/evidence.rs: 1254 lines
- src/orch/lifecycle.rs: 1482 lines
- src/orch/store.rs: 2765 lines
- src/paper/citations.rs: 1688 lines
- src/research_workspace/index.rs: 1115 lines
- src/session/run.rs: 1772 lines

### S5

Desktop layer 違規數

Evidence: refs/planb/investigation.md:291：2,971 是歷史聲稱；tests/desktop_architecture.rs:1–18 的 baseline 註解分列 tokens 與 deps，調查加總為 554 + 2,415 = 2,969。這些不是 deddcbde 的執行結果。deddcbde 的當前違規數為 NOT_RUN，需建置後執行 group gates。
Verdict: partial
Pstack: poteto-mode/playbooks/investigation.md, adapt, 保留可查的歷史證據與未知當前值，按模組 CONTRACT 的格式交付。
Fix: desk-mini, desk-modes, desk-overlays, desk-panels, desk-run, desk-wishes 的首單元；desk-gates。
Owner rule: 未執行即 NOT_RUN；各 group 使用 --include-ignored，斷言與驗收門檻不變。

### S6

私有 ServiceBackground

Evidence: refs/planb/investigation.md:292；src/desktop/live.rs:265 定義私有 struct，:442 建構；wired 實作在 src/desktop/ux/real/background.rs:11，docs/seams.md:12 說明並存。`docs/architecture/data/metrics-deddcbde.json` 的 private_service_background 是名稱出現位置，包含使用處，不能當成 struct 定義數。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 將 background 所有權與唯一實作要求交由結構檢查。
Fix: arch-live, arch-close。
Owner rule: 保留必要服務行為；不可只刪除名稱出現處就聲稱唯一實作成立。

### S7

公開模組與 binary facade

Evidence: `docs/architecture/data/metrics-deddcbde.json` 的 pub_mods = 34 項；`docs/architecture/data/metrics-8ac27f4b.json` 同名 key 相同。src/lib.rs 的公開宣告與 refs/planb/investigation.md:293 相符，原文件的 31 是低估。`docs/architecture/data/metrics-deddcbde.json` 的 bin_uses = 4 項，位置如下；reexports = 8 項，key 記錄 file、line、from、to、symbol。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adapt, 縮小內部可見性時保留 binaries 必要的 facade，並納入 re-export 路徑。
Fix: council-gate（D2 facade）, arch-close。
Owner rule: 不把 pub(crate) 當成 crate 內部隔離保證；facade 依 council 裁定。

- src/bin/chronos.rs:9 cli::main
- src/bin/chronos.rs:11 desktop::parse_options
- src/bin/chronos.rs:12 desktop::run
- src/main.rs:2 cli::main

refs/planb/ruling.md 修正第 3 項確認 `axiom::` 路徑確實存在。以上 cli 與 desktop 路徑來自 binary crates，兩者需要對 binaries 保留公開入口。reexports 的來源位置為 src/desktop/model.rs:217、src/desktop/model/facade/settings.rs:17、:18 與 src/paper/model.rs:2（metrics-deddcbde.json 的 reexports[].file/line）；不可把 re-export 當成沒有依賴。

### X1

分層 DAG 與 Cargo workspace

Evidence: refs/planb/investigation.md:294 採納 layered DAG；refs/planb/ruling.md D2 指定 layer order 是 council round 2 的裁定。refs/planb/round2/README.md 與 layer-proposal.json 提供本模組的輸入提案，並非該裁定。D4 與「Cargo workspace split」將實體 workspace split 延至 3.1.0。
Verdict: partial
Pstack: principle-encode-lessons-in-structure, adapt, 採納 DAG 與 Rust AST 棘輪。Workspace split 依 D4 延後，Cargo 層級的隔離仍待拆分。
Fix: council-gate, shared-types, arch-layers, arch-close。
Owner rule: Workspace 延後是 owner 須 acknowledge 的 recorded deviation；D4 明定不阻擋其他工作，本文件不捏造已簽認的紀錄。

layer-proposal.json 的 layers 提案依序為 base、infra、services、domain、orchestration、hosts、research、desktop、cli；各模組歸屬以該 key 為準。upward 與 edges[].direction 使用該提案分層，因此也是 council 輸入，不能當成 ruled upward-edge list。

refs/planb/investigation.md §5.3 提供拆邊符號：storage/preflight.rs 等處使用 orch::events；graph/conflicts.rs:170 使用 orch::Module，:434 使用 orch::is_wish_id；engine/calls.rs:87 使用 council::claude_call；engine/dual_core.rs:127 使用 council::FABLE_MODEL。refs/planb/ruling.md D3 已准許 shared-types 將 orch::events 及其 helpers 放入 base，舊路徑保留 re-export。其他 sinks 與拆邊責任依 round 2 裁定，不能把符號命名推導的 heuristic 當成決策。

Workspace deferral 的條件為：scaffold sinks 落地、每次 merge 守住 ruled layer order、另查 same-layer SCC、覆蓋 unresolved 與相對路徑及 re-export、在 structure.workspace 記為 "deferred" 並保留 crate map。這是已記錄且向 owner 揭露的偏離；公開可見性的限制仍存在。

### X2

VERIFY 前的 slop lint

Evidence: refs/planb/investigation.md:295 採納 lint；refs/planb/ruling.md D5 固定 src/ 下每個 .rs 檔的行數門檻為 1,000。P4 記錄當時缺口。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 以 VERIFY 前的可測 lint 執行規則。
Fix: slop-lint。
Owner rule: 不提高既定門檻；只按契約處理新增行與檔案大小規則。

### X3

Review 前 proof gate 與 receipts

Evidence: refs/planb/investigation.md:296 採納 E01–E05 receipts；同文:282 記錄部分 self-check 已存在。refs/planb/ruling.md「Fable B1」要求唯一 reviewer-start call site 先執行 proof::gate，避免先花 reviewer tokens 才拒絕記錄。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 將 proof gate 放在實際啟動點並保留缺證據狀態。
Fix: proof-receipts, supervise, verify-harness。
Owner rule: 缺檢查的 follow-up row 仍阻擋完成，不可轉移後視為已通過。

### X4

AOS roles

Evidence: refs/planb/investigation.md:297：engine/roles/ 無 coordinator.md 或 gardener.md；verifier.md 是 finding verifier，不能據同名檔案推論 AOS Verifier 已具備。採納 mechanisms 與 role files。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 角色須有可測機制，不能只增加 prompt 文字。
Fix: pstack-skills, verify-harness, pstack-gates, evolve-loop。
Owner rule: 角色分工依契約；independent modules start in parallel，不先加單一模組 pilot 障礙。

### X5

Laya distillation

Evidence: refs/planb/investigation.md:298：無 laya distill；採納以獨立 ECE 檢查為條件的蒸餾。refs/planb/ruling.md「Astra B4」規定 calibration 與 test 分離，wish 與 fix chain 不可跨集合；engine/environment failures 不得成為 model capability 標籤。改善幅度 unknown，未執行評估。
Verdict: confirmed
Pstack: principle-explain-the-number, adapt, 校準與最終判斷使用隔離資料，不能以相同 held-out split 同時調參與驗收。
Fix: laya-distill。
Owner rule: 建模前固定 seed 與 assignment hash；fit 只讀 calibration，ECE 與 --apply 只讀獨立 test。

### X6

IPC、用量與 billing breaker

Evidence: refs/planb/investigation.md:299；docs/seams.md:14 的 Controller::Refused 表示 attach/steer/release 協定缺口；src/usage/pools.rs 只命名 pools，不是 Gemini usage parser。採納 IPC 與 parsing；billing breaker 依 owner no-caps 規則調整。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adapt, 將用量與無進展狀態做成機制，不能以帳務上限切斷工作。
Fix: serve-steer, watch；council 負責其成員計量。
Owner rule: no caps：billing circuit breaker becomes metering plus a no-progress pause and alert；未知用量不得記為零。

### X7

OS 唯讀 sandbox

Evidence: refs/planb/investigation.md:300：src/base/proc.rs:375–381 的 job object 僅處理程序生命週期；src/workshop/services.rs:167 依靠 Codex read-only flag 與 Claude disallowedTools，不能當成 OS 層唯讀隔離。採納 ro-sandbox，未宣稱已實作。
Verdict: confirmed
Pstack: principle-encode-lessons-in-structure, adopt, 用作業系統邊界與負向測試落實唯讀角色。
Fix: ro-sandbox。
Owner rule: 依授權與契約提供唯讀邊界；不把 prompt 限制當成 OS 隔離的驗收證據。

## E2：第二輪裁定後的量測與棘輪

來源仍為 `deddcbde6f8935f15b71820280b9488f14b70e75` 的 git archive。修正模組匯入之後的 `orch::X`、群組匯入、別名與區域解析後，完整記錄為 `docs/architecture/data/metrics-r2-deddcbde.json`；原先兩份歷史量測保留。新的跨模組 uses 為 5,664 筆（同一 file、line、symbol 去重），edges 仍為 218、pairs 仍為 21，SCC 大小仍為 20、2。

`docs/architecture/data/layer-proposal-r2.json` 與 `.md` 使用正式 `ruled_anchor.json`，其 SHA256 記在 JSON 的 inputs.anchors_sha256。結果為 24 條向上邊、88 筆向上 uses、12 條同層邊、0 個同層 SCC。每條邊都有完整 uses；每條向上邊另附 symbols 與 ruling（裁定方法、拆邊方向、importer owners）。原 heuristic proposal 欄位只保留作診斷；ruling 欄位才是 R2-3 的責任與方法。這份 E2 輸出取代 X1 所述的歷史 council 輸入，並非新的分層提案。

`engine/arch/baseline.json` 記錄正式 layers、原始 24 條向上邊及 owners，以及 34 個模組的 fan_out_targets。債務解除後手動移除向上邊或 bypass 列，或調低已減少的 uses。Rust 棘輪以參考基準驗證這些變更只縮減債務。owners 與 owner_files 的延伸依裁定更新。`AXIOM_ARCH_MERGING_MODULES` 指定合併的 owner，多 owner 的邊依 owner_files 逐檔確認向上 import 已移除。`AXIOM_ARCH_FINAL=1` 要求完整 DAG 及最終 fan-out。

整合器與 Linux 佇列必須匯出 `AXIOM_ARCH_BASELINE`，讓 `tests/arch_gates.rs` 讀取目前整合基準的獨立副本。`AXIOM_ARCH_MERGING_MODULES` 以逗號分隔本次合併的 owner，`AXIOM_ARCH_FINAL=1` 啟用最終檢查。指定至少一個 owner 或啟用最終檢查時，缺少副本就會失敗。

本地單獨執行且未提供副本時，測試讀取 HEAD 與 `AXIOM_ARCH_BASE_REF`（預設 `r13/official`）的 Git 共同祖先所保存的 `engine/arch/baseline.json`。共同祖先可能保留整合分支在分岔後已清除的債務，因此本地檢查較弱。無法取得基準時檢查會報錯。量測取自 HEAD，若 `src/` 或 `tests/` 的 Rust 檔案有暫存、未暫存或未追蹤的變更，會回報 `dirty_source_tree` 與涉及的路徑。

Fan-out 投影先移除 24 條裁定向上邊，再加入裁定需要的 sink、trait implementation 與搬移程式碼之目標，最後對目標集合去重，包含 base 與 seams。除了呼叫 seam 的 orch、engine、memory、laya，也計入實作 seam 的 graph、council、evolve；cli 加入 setup，service 加入 doctor 的依賴。依據為 R2-3 第 15、16、18、19、20、23、24 項及 `metrics-r2-deddcbde.json` 中 src/cli/doctor.rs 的 uses：base、codegraph、codex、engine、graph、provenance。只刪舊邊會漏算搬移端與實作端，因此不能作為最終目標。

目標集合及每個數字保存在 E2 proposal 的 ruling.fan_out_targets／fan_out；desktop 21、cli 24、orch 4、bridge 16，service 13、graph 9、evolve 9、council 7。尚未拆完時，檢查允許「最終目標數 + 尚存向上邊數」，完成後即收斂至最終數；E1 的四個 guarded fan-out 集合只額外允許這些明列的目標。這些是結構目標，並非已完成拆邊的宣稱。

完整符號檢查另找到 `goal::accept_hold`（src/orch/lifecycle/scheduler.rs:75）與 `engine::interjections::paused`（同檔 :54）。兩者都是行為，不能當 base sink。前者的 importer 已由 R2-3 第 14 項交給 scheduler，結果可按 from-side pass-as-data 處理。第 13 項原只列 orch-core／accept-gate，ruling-r3「Edge 13 owners」已補上：scheduler 擁有 src/orch/lifecycle/scheduler.rs:54（`engine::interjections::paused`，由較高層呼叫者以資料傳入暫停狀態），briefs 擁有 src/orch/restore.rs:9（`engine::FILES` 只有在其閉包僅含 base 時才下移到 base，否則以資料傳入）。`goal::accept_hold`（:75）仍屬 scheduler 的第 14 項，結果以資料傳入；錯誤與 hold 的優先順序不變。PB-46 另將 scaffold 新增的 `src/orch/ext.rs`（`engine::arena` 與 `engine::pstack` 命令分支）歸入第 13 項 `orch-core` 的 `owner_files`，由 `orch-core` 依 `src/cli/compose.rs` 掛鉤方式拆邊，不放寬棘輪。以上皆已寫入 baseline.json 與 ruled_r2.json 的 owners 及 owner_files，`unassigned_files` 已清空，Rust 棘輪逐檔檢查合併中的 owner，拒絕未分配的 importer、重加已解除的向上入口或擴大既有負擔。向上邊仍保留並阻擋 final。

驗證命令為 `cargo test --locked --offline --no-fail-fast --test arch_gates`。完整命令輸出、RED commit 與失敗斷言另存交接 report；本模組不執行其他 K／S5 的產品測試或效能量測。

## Q4：Rust 量測遷移與 Round 4 Potato 邊界分類

依 `supreme-review.md` §arch-metrics（Q4、Departure 10）、`ruling-r4.md` Part (b) 與 `AM-2026-11-21-83`，`tests/arch_gates.rs` 改由 Rust `axiom::slop::edges`（基於 `syn` AST）與 `tools/arch/{ratchet,validate,bypass}.rs` 執行量測與棘輪檢查，並刪除 `tools/arch/*.py`。

Parity 驗證（`rust_tool_matches_measure_py_on_deddcbde`、`rust_tool_matches_ruled_baseline`）：於 `deddcbde6f8935f15b71820280b9488f14b70e75` 上，`slop::edges` 與 `docs/architecture/data/metrics-r2-deddcbde.json` 在 `version`、`commit`、`top_modules`（34）、`edges`（218，含 `files` 與 `test_only`）、`cycles`（21）、`fan_out`、`domain_edges`（3）、`pub_mods`（34）、`group_skips`（12）、`line_comments`（1,195）、`sccs`（20、2）、`bin_uses`（4）、`reexports`（8）、`big_files`（>1,000 行的 25 個檔案；`slop::edges` 另依 PD8 列出 801–1,000 行的 11 個檔案）及全部 5,664 筆 `(from, to, file, line, symbol)` 用法完全一致。僅 6 筆 `test_only` 旗標（`src/desktop/live/quota.rs:43,46,48,49` 與 `src/desktop/ux/real/sessions.rs:45,49`）因舊版詞法掃描器將 `#[cfg(test)]` 結構欄位外洩至後續生產 `impl` 區塊而與 AST 不同。依 `tools/arch/ruled_r2.json` 計算得 24 條向上邊、88 筆向上 uses（Fable B1 別名解析後；原 `ruling-r2.md` 別名修正前為 56）、12 條同層邊、0 個同層 SCC。

基準讀取（`gate_reads_base_tree_baseline_without_env`）：未設定任何 `AXIOM_ARCH_*` 環境變數時，棘輪透過 `git merge-base` 與 `git show <base>:engine/arch/baseline.json` 讀取基底樹基準並比對候選基準，不得靜默略過；無法解析基底參照時一律 fail closed。

Round 4 Potato 邊界分類（`tools/arch/ruled_r4.json`，基準 `9e991c9c59b54fdd7c78a7b4d175f131a7a16815`）：
- `presentation_bypass`：44 條邊（24 cli、20 desktop）、161 個 `(from, to, file)` 列；排除 `base`、`seams` 與定義或轉匯自 `service/protocol.rs`、`service/client.rs` 之符號。每個檔案具唯一 owner，`unassigned_files` 為空。
- `research_bypass`：15 條邊（7 條出邊、8 條入邊）、43 個 `(from, to, file)` 列；排除研究三模組互指、`base`、`seams`、`workshop` 協定檔案與 `src/cli/compose.rs` 根組裝呼叫。與 `presentation_bypass` 重疊列具相同單一 owner。
- `fan_out_targets` 依 `ruling-r4.md` 同步調降：`desktop` 與 `cli` 為 `["base", "seams", "service"]`，`paper` 為 `["base", "research_program", "seams"]`，`research_program` 為 `["base", "seams"]`。兩項分類與 targets 僅能單調縮減，`--final` 要求兩者皆為空。

R4 依引用的定義檔逐筆套用 layer 0，並保留 service／workshop host 的原層級。研究模組只引用 workshop 協定時，該協定可列入最終 fan-out。混用 host 後則按實際 workshop 層級及 bypass 規則檢查。正式入口要求候選基準明列兩種 bypass，即使整合參考早於 R4。

協定解析會追蹤 crate 內可見的轉匯，包含 glob 匯入拉入的 host 符號。`--final` 至多允許協定檔引用 `base` 與同一套協定，對量測到的其他外部引用回報 `protocol_dependency`。同一頂層模組內指向 host 的引用需由共享量測器提供，已列入 R4 整合待辦。

Q4 歷史覆核也比對 `private_service_background` 的七筆共同 file:line，以及 `ignored` 的 31 筆共同列（含理由）。舊記錄另有一筆 `src/desktop/live/accept.rs:547`，是 Rust 量測尚未走訪的 `assert_eq!` 參數。Rust AST 另辨識八筆 TeX 條件式 `cfg_attr(..., ignore)`，而 Python 記錄中三筆來自未展開的巨集樣板。巨集產生的測試跳過仍由 `group_skips` 記錄。

R4 裁定所用的 `acafdfa0` 與此基準之間移除了兩條邊。

- `desktop -> routines` 在 `f367e0e5` 消失，`src/desktop/ux/real/routines.rs` 改由 `service::scheduler::controls::RoutineControls` 操作。
- `orch -> research_program` 在 `f03cb61d` 消失，`src/orch/evidence.rs` 改透過 `seams::domain` 調用。

`r4_evidence_rebuilds_from_measured_commit_and_owner_rules` 從量測重新建立兩份設定並核對每列的 owner、uses、test_only 與檔案。`ruled_metadata_matches_recorded_evidence` 檢查手動維護的 `engine/arch/baseline.json` 仍在 R4 原始例外範圍內。棘輪同時檢查現有程式的 uses 和候選基準的 uses，各自以對應的參考上限為準。

## Limits

量測器使用 `syn` AST 辨認 `crate::`、跨頂層的 `super::`、binary 的 `axiom::` 與轉匯路徑，並依屬性標記 test_only。巨集以可辨認的 token 計入，量測不展開巨集或執行編譯器的型別解析。無法解析的相依路徑會回報錯誤。

Binary-crate 的 crate:: 與 super:: 路徑解析於該 binary，沒有建模為 library edges。bin_uses 只記錄 binary 指向 library 的入口。pub(crate) 不阻擋同一 crate 內的耦合。

S5 在 deddcbde 的當前 desktop layer violation count 為 NOT_RUN。本次只執行本模組的 arch_gates Rust 測試，未執行 K 類或 S5 的 Rust 測試。歷史 group 數值不能替代當前結果。Laya 效益仍 unknown；本文件沒有模型執行或獨立評估結果。

歷史 layer proposal 的 heuristic owners 與 methods 不是裁定；E2 已直接記錄 R2-1／R2-3 的 order、methods 與 importer owners。D4 的 owner acknowledgement 仍須讀取正式記錄，不能從本文件推測。此驗收限 Windows；Linux 交由 lead 的 pre-queue 驗證。
