# A/B 計分表

通過門檻：Arm B 的 `wall_clock_s` 與 `priced_cost_usd` 各自 <= 60% 的 Arm A；另須 `manual_resumes == 0`。任何 unfinished arm = fail，不以零用量或缺漏資料當成功。Stretch 為時間及成本各 <= 50% 的 Arm A。若 Arm A 分母為零，該比率不可判定，不能宣告通過。

10-point rerun（10 個百分點）規則：若 B/A 的時間或成本比率在對應門檻之上、不超過 10 percentage points，於 `wishes -> panels -> run -> shell -> mini` 切片 run one more pair（一組 A/B 配對），兩次結果都保留，不挑最好的一次。60% 主門檻的重跑帶為 (60%, 70%]；50% stretch 的重跑帶為 (50%, 60%]，不因此放寬門檻。

Codex 效率目標（D15）：`codex_busy_share >= 0.70`；`codex_mean_concurrency >= max(3 * 0.559, 3 * Arm A.codex_mean_concurrency)`，同時報告 3x fin 與 3x Arm A 兩個目標；`ready_to_start_p95_s <= 60 s`。依 final plan F5/G6，這些亦為必要條件，同時仍須符合時間、成本、完成與零人工恢復門檻。

## 時間與完成

輸入時間為毫秒，以下時間量除特別註明均為秒。`start` 是第一筆非 heartbeat 事件與第一筆 receipt started_ms 的最小值；`end` 是最後一筆非 heartbeat 事件與最後一筆 receipt ended_ms 的最大值；缺失資料不參與極值。`wall_clock_s = (end - start) / 1000`；兩者都沒有時為 0。未記 ended_ms 的 receipt 開到 end。heartbeat 不延長 wall。

`finished` 需要至少一個 module_claimed、每個曾被 module_claimed 的 module 都有 module_verified，且 units.tsv 每個 unit 的最後狀態皆為 verified 或 `superseded:<newunit>`；僅完成 unit 或僅驗證 module 都不足。

至少一個 receipt attempt 執行時就是 busy，不按成功狀態過濾。Eligible window 從第一筆 module_claimed 到最後一筆 module_verified；未完成則到 end。`codex_busy_share` 是 window 內 busy 聯集秒數除以 window 秒數；`slot_idle_while_eligible_share = 1 - codex_busy_share`。空 window 時兩者都為 0.0。`codex_mean_concurrency` 是所有 attempt 秒數之和除以 wall_clock_s；分母為零時回傳 0.0。重疊 attempt 在 concurrency 各自累加，但 busy 僅計一次。

`idle_split` 將 eligible window 內每一個不 busy 的秒數分給第一個符合的類別，固定優先順序如下；七項和必須等於 window 閒置秒數：

1. `wish_down`：落在相鄰任何事件（包含 heartbeat）間嚴格大於 120 秒的整段 gap。
2. `hangs`：activity 開啟超過 1800 秒之後的部分；沒有 activity_finish 時開到 end。
3. `waiting_claude`：任何 activity_start 至對應 activity_finish（未結束則 end）之間，不以 actor 過濾。
4. `accept_queue`：落在下面定義的 accept interval。
5. `builds`：同 module 的可選 build_start 到 build_finish 配對區間；缺少配對不建立區間。
6. `barriers`：當下沒有任何已 claimed 且尚未 verified/released 的 module。
7. `other`：其餘閒置秒數。

## 驗收、就緒與修復

每個 accept interval 由該 module 的 unit 最近一筆進入 built 或 verified 的 unit_state，到下一筆該 module 任一 unit 進入 accept-failed 或該 module 的 module_verified。新的 built/verified 取代較早起點；沒有起點不建立 interval，終點後需新的起點。`accept_runs` 是進入 accept-failed 的 unit_state 數加 module_verified 數，沒有 interval 的終點也計數。`accept_queue_wait_p95_s` 是所有 interval 長度的 p95；beta 沒有 queue entry 事件，因此它是 turnaround（含驗收執行時間），不是真正純排隊時間。

每個 receipt attempt 的 ready 是該 unit 所屬 module 在 started_ms 之前（含同時）最近的 phase brief `activity_finish`；finish 若未帶 phase，從對應 activity_start 取得。沒有 brief finish 則用該 module 首次 module_claimed，仍沒有就略過該 attempt。unit 所屬 module 來自 unit_state.module。每筆等待為 max(0, started_ms - ready) / 1000；`ready_to_start_p95_s` 是這些等待的 p95。兩種 p95 都用 nearest-rank：排序後取第 ceil(0.95 * n) 項，沒有樣本為 0.0。

`reviews` 是 phase review 的 activity_start 數。`fix_units` 是 `superseded:<newunit>` 所指向不同 newunit 的個數；`max_fix_chain` 是 old -> new -> newer 的最長邊數，無連結的 unit 長度為 0。由 unit_state 與最後 TSV 狀態取得連結；循環連結視為無效輸入。

## 用量與價格

所有 assistant stream-json 日誌逐行讀取，忽略 model 為 `<synthetic>` 的紀錄。以 `(session_id, message.id)` 去重，對 usage 每個欄位（含 cache_creation 子欄位）取最大值，而非只取最後一行。任何有用量而無 tariff entry 的 model 都拋出 UnknownModel；CLI 結束碼 2 並在 stderr 顯示 model，不以 0 美元代替未知模型。缺失可選檔案表示沒有資料，不是讀取錯誤。

`claude_usd_by_model` 僅計 `claude-` 開頭模型，每個去重 message 的美元為 `(input_tokens * input_uncached + cache_read_input_tokens * input_cached + cache_5m * cache_write_5m + cache_1h * cache_write_1h + output_tokens * output) / 1e6`。cache_5m/cache_1h 分別取 cache_creation.ephemeral_5m_input_tokens / ephemeral_1h_input_tokens；缺少 cache_creation breakdown 時，全部 cache_creation_input_tokens 都作 5m writes。各模型累加成字典。

Codex reports/*.json 跳過 *.changed.json，以 run_started_ms == receipt.started_ms 關聯。`codex_tokens` 對有 usage 的 report 累加 cached = cachedInputTokens、uncached = inputTokens - cachedInputTokens（inputTokens 已含 cached）、output = outputTokens。Codex 美元為 `(uncached * input_uncached + cached * input_cached + output * output) / 1e6`，逐 report 用其 model 費率。

`priced_cost_usd` 是 claude_usd_by_model 總和、Codex 美元與可選 research/program/budget.json 的 `spent.*.usd` 總和。`unknown_usage` 是 `{source, model?, reason}` 清單：usage null 的 reports、無匹配 report/session/stream usage 的 receipts，以及 budget 中 unpriced_tokens > 0 的成員。source 使用 store-relative 路徑或 logs-relative 路徑；未知部分不加入 token 或美元總額。Astra B2 修正取消缺報告豁免：即使同一 unit 後來重試，先前 attempt 仍須回收用量或列 unknown。所有 attempts（包含 superseded）仍計耗時、tokens 與成本。Arm B unknown_usage 非空時成本門檻不得通過；Arm A 以已知成本作較低分母並列出未知，不能以未知美化 B。freeze 在 unknown_usage 非空或 score 拋錯時拒絕。

無有效 report 時，讀取 `<store>/sessions/**/*.jsonl` 及 `--logs` 下的 JSONL。Codex `session_meta.payload.id` 對 receipt.session_id、`turn_context.payload.model`、`event_msg` 的 `token_count.info.total_token_usage`，或 stream `result` 的 session_id / run_started_ms、model、usage 必須明確關聯至唯一 attempt；session 橫跨多個 attempts、缺模型或沒有關聯時不猜測。重複 cumulative counters 各欄取最大值；已有 report 不重計 fallback。日誌與 session records 必須一併封存，不能依賴機器外的私人 session 目錄。

## D15 凍結新指標

每 arm 分開報告 `claude_usd_by_model`、`codex_tokens{cached,uncached,output}` 及下列 keys；不合併兩臂或挑選最佳 B run：

- `first_pass_rate`：最終 verified units 中，恰有一次 attempt、未出現 failed/accept-failed、亦非 superseded replacement 的比例。沒有 verified units 回傳 null。
- `reviews_per_verified_unit`：reviews / 最終 verified units；分母為零回傳 null。
- `gate_only_units`：receipt 對應 report 明列 `work_kind: "gate_only"` 的不同 unit 數；其他實作填 `work_kind: "implementation"`。任一 attempt 缺分類則回傳 null；不得以單元名稱猜測。
- `codex_input_per_verified_module`：已知 Codex input（含 cached）/ 不同 module_verified 數。
- `codex_uncached_per_verified_module`：已知 Codex uncached input / 不同 module_verified 數。
- `claude_tokens_per_verified_module`：去重 Claude messages 的 input、cache-read、cache-write 與 output token 總和 / 不同 module_verified 數。上述三項分母為零回傳 null；已知部分必須連同 unknown_usage 呈現。
- `idle_tokens`：明列 `decision_pending: false` 的 reports/messages 之 input（含 cached）及 output；Claude cache-write 亦計入。只要有未知用量或任一來源缺 decision_pending 分類即回傳 null，絕不把未知當 0。回收用量但缺分類時同樣為 null。

兩臂完成、B 無未知用量、B 時間與已知成本各不超過 A 已知部分的 60%、B 零人工恢復，才通過主門檻。A 分母為零或 Arm A unfinished 只報診斷；Arm B unfinished 為失敗。

F5 另須所有 D15 goals 通過：G1 的獨立 fail-first evidence 全數齊備；G3 的 Codex input/module <= 0.50 x A、uncached/module <= 0.70 x A、Claude tokens/module < A；G4 的 Claude 美元 <= 0.50 x A；G5 的 fix_units / original units <= 15%、first_pass_rate >= 85%、reviews_per_verified_unit <= 1.3、max_fix_chain < 3，並報告 gate_only_units；G6 除上述效率門檻，另須 idle_tokens == 0。缺資料的 null 不可視為通過。原始 units 為 units 集合扣除 superseded links 的 replacement targets；重試不增加原始 unit 數。報告中每個 goal 分別列出兩臂值及判定。

`manual_resumes` 計同 module 有較早 module_claimed、且本次之前沒有 module_verified、本次 data.by != "supervisor" 的 module_claimed 事件，再加 interventions.jsonl 的 kind resume 行數。`intervention_minutes` 是事件所計 manual resume 每次 2.0，加 interventions.jsonl 每一行 minutes（預設 2.0）；不是將日誌 resume 再加一次固定費。操作日誌要求見 rules.md。

tariff.json 價格單位是每 1M tokens 的 USD，採 flat-rate：no long-prompt tier、no fast mode。五個 Gemini pool 模型所有費率為 0.0 且 pooled=true，表示訂閱池，不宣稱其訂閱沒有成本。價目固定為本次 PRICES；不套用引擎其他定價邏輯。

## 證據與凍結

依 Pstack `skills/benchmark-checklist` 記錄 limiter、tuning、errors、repeat runs、end-to-end relevance 的證據：診斷瓶頸與 profiling 不計正式分數，使用生產設定，計入錯誤／重試並核對實際工作完成，保留重複配對的變異與完整使用者路徑。不以 pilots 計分，不把調參資料當獨立驗收，也不從單一切片宣稱整體提升。

After verification（驗證後），`manifest.json`、`tariff.json`、`rules.md`、`scoring.md` 只能（only）透過記錄於 `decisions.md` 的 core ruling 變更；不得為通過而重設門檻或悄改凍結雜湊。
