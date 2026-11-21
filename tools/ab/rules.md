# A/B 操作規則

1. `manual_resumes`：同一 module 的 `module_claimed` 有先前較早的 `module_claimed`，且本次之前沒有 `module_verified`、本次 `data.by != "supervisor"`，每次計一次；缺少 by 也計入。另加 `interventions.jsonl` 中每一行 `kind == "resume"`。不因 release、attempt 或 TSV superseded 狀態額外計數。
2. `intervention_minutes`：事件計得的每次 manual resume 計 2.0 分鐘，再加 `interventions.jsonl` 每一行的 `minutes`，省略時預設 2.0；明列 0 就加 0。日誌 resume 已包含在每一行分鐘中，不再額外加一次 2.0。
3. 操作者必須在 `interventions.jsonl` 記錄：傳給執行中 wish 的任何人工訊息、任何手動重啟、任何主機重啟。每行為 JSON，包含 `ts_ms`、`kind`，可含 `minutes`、`note`；resume 用 `kind: "resume"`，其他種類也都計分鐘。記錄實際操作，不隱藏失敗或取消。
4. Arm A 與 Arm B 必須在同一主機依序執行（one after the other），不並跑；固定切片、驗收命令、資源限制與計價方式。兩臂使用同一個 `score.py`。
5. Pilots 僅供診斷，永不計分；開發、調參或診斷使用過的資料不能充作獨立驗收。正式評估資料與隔離方式須在建模／調參前固定。
6. 依 Pstack `skills/benchmark-checklist` 檢查 limiter（瓶頸證據）、tuning（兩臂生產設定一致且適當）、errors（錯誤、重試及輸出正確性）、repeat runs（交替重複執行與變異）及 end-to-end relevance（完整使用者等待路徑）。診斷 profiling 不計入正式成績；缺少證據不得宣稱速度提升。此引用不取代 `scoring.md` 已固定的門檻與重跑規則。

## Plan B 核定修正（ruling.md D6、Astra B6；build-plan-final 5.1）

Plan B core 依 PB-42 授權簽署下列門檻，見 `decisions.md` 的 AM-2026-11-21-48。變更須經新的簽署裁決並重新凍結。

```json
{
  "stop_rule": {
    "signed_by_owner": true,
    "arms": ["A", "B"],
    "progress_event_kinds": ["unit_state", "module_verified", "module_released"],
    "no_progress_s": 15000,
    "no_module_progress_s": 66000
  }
}
```

套用已凍結的 intervention 後，Arm A、Arm B 各自以相同規則執行。任一條件成立時，該 arm 停止並標為 unfinished。

- T1（`no_progress_s`）衡量全程相鄰進度事件的最大間隔。全程無新進度達 T1 即停止。
- T2（`no_module_progress_s`）衡量同一模組內相鄰進度事件的最大間隔，取所有有相鄰觀察的模組中的最大值。仍在執行的模組無新進度達 T2 即停止。

依 AM-2026-11-21-44，3.0 以 `events.jsonl` 的 `ts_ms` 排序，採用 `unit_state`、`module_verified`、`module_released` 作為進度。Heartbeat、執行中的程序或模型 turn，以及 `activity_start`、`activity_finish` 均不重設計時。

`freeze.py --verify` 驗證 fin-store、政策雜湊、manifest 的 `stop_rule` 與目前平台的 Python 版本和執行檔 SHA256，並列出 T1、T2 門檻及其實測間隔。`freeze.py --force` 更新當前平台的 Python 紀錄，保留既有的其他平台紀錄。門檻低於實測間隔、證據不足或 `signed_by_owner` 未簽署時，任一 arm 皆不得啟動。Arm A unfinished 時 F5 為 NOT PASSED，停止時的比率與 B 絕對目標僅供診斷，由 owner 決定是否發布。Arm B unfinished 永遠失敗。

Arm-B miss loop：公布 miss 與分類原因；只能修復引擎缺陷，且須有不使用 A/B 題目、在 stub tree 上失敗的獨立 regression test；完整題目只重跑 Arm B 一次；保留並報告所有 B runs，明示題目已見過。10-point 配對重跑規則維持不變。

## 封存與盲測

刪除任一 arm 的 worktree、store 或 target 前，使用 `archive.py` 將 store（含 events、receipts、reports、interventions 及 sessions）、所有 Claude stream-json 與 Codex session logs、ACCEPT outputs、完整凍結設定、tariff 及涵蓋所有 candidate commits 的 git bundle 保存至指定 archive。以 `archive-manifest.json` 記錄每個檔案的 sha256。`archive.py --verify <archive>` 必須通過，並從封存資料重算與 `results.json` 逐 byte 相同，才可清除可重建資料；保留 fin-store copy 與 frozen manifest。工具不執行刪除。封存中的 unknown_usage 仍然 unknown，封存通過不代表 A/B 成績通過。

封存建立：`python tools/ab/archive.py --store <store> --logs <logs> --out <archive> --tariff <tariff> --configuration <frozen-config-dir> --accept <accept-output-dir> --repo <repo> --candidate-commit <sha>`；多個 commits 重複最後一個選項。所有來源必須獨立於目的地；既有 archive 拒絕覆寫。

PL-032：候選者可見的 prompt 與路徑透過 `freeze.py --candidate-prompt <file> --candidate-path <visible-path>` 檢查（路徑可重複）。拒絕 eval、test、judge、experiment、rubric、score、compare、benchmark、candidate、arena，不區分大小寫。呼叫端必須提供全部可見路徑；scorer 與 judge 僅用中性 arm 標籤，不暴露模型對應。
