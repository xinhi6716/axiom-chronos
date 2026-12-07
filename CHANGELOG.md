# Changelog

## 3.0.1

Windows x64 fix release. Close Claude Code sessions and both programs before upgrading. Windows x64 修正版。升級前請關閉 Claude Code 工作階段與兩個程式。

- **Coverage waivers can be answered.** The owner can now reply `waive` or `block` to a self-check coverage waiver request with `axiom wish --resume`. In 3.0.0 the engine raised this request and then refused every reply. 自我檢查覆蓋豁免的請求現在可以由人回覆。
- **A waive without its reasons is asked again.** A waive ruling that comes without a why answer gets one more request for that answer before the case goes to the owner. 裁決選擇豁免卻沒附理由時，會再要求一次理由，之後才轉給人。

See [3.0.1 release notes / 發行說明](docs/releases/3.0.1.md).

## 3.0.0

Windows x64 release with `axiom.exe` and `chronos.exe`. Before upgrading from 2.0.1, close both programs. Before upgrading from 3.0.0-beta.1, choose **Quit** in the Windows system tray. Windows x64 正式版，含 CLI 與桌面應用程式。從 2.0.1 升級前，請先關閉兩個程式。從 3.0.0-beta.1 升級前，請先在 Windows 系統匣選擇 **Quit**。

- **Wish execution.** The map arena compares candidate plans for multi-module work. Codex workers use Sol by default and build in separate worktrees. UI work requires a journey proof. 跨模組工作透過模組圖競技場比較方案。Codex 工作者預設使用 Sol，各自在獨立 worktree 實作。介面工作須有操作流程證據。
- **Pstack 0.15.48.** Core stages default to Opus at xhigh. The Gemini Neon xhigh seat is available, and `axiom reframe` prints a problem-framing prompt. 核心階段預設使用 Opus xhigh，支援 Gemini Neon xhigh，並加入 `axiom reframe`。
- **Research.** The opt-in council uses the Gemini API by default for its Argon seat and records usage and cost for each member. 進階研究需主動開啟。Argon 預設透過 Gemini API 執行，議會逐席記錄用量與費用。
- **Desktop limitations.** Before-and-after screenshots and pixel parity evidence move to 3.1. Frame timing and idle CPU use with many wishes still need verification on 3.0.0. A rare one-time freeze of about 300 ms is under investigation. 桌面修正的前後截圖與像素比對證據延至 3.1。3.0.0 的畫面更新耗時及首頁有大量願望時的閒置 CPU 使用率仍待驗證。偶發一次約 300 毫秒的畫面停頓仍在調查。

See [3.0.0 release notes / 發行說明](docs/releases/3.0.0.md).

## 3.0.0-beta.1

GitHub pre-release of 3.0. Data in `~/.axiom` from 2.0.x stays readable, and a wish stopped under 2.0.1 resumes without running or charging its verified units again. 3.0 的 GitHub 預先發行版；2.0.x 資料仍可讀取，2.0.1 的願望可接續且不重跑已驗證單元。

- **Unit cycle.** `codex_run` with `cycle: true` runs Codex, VERIFY, ACCEPT and the review pack in one call; a hook records the verdict. Bounded `orch module-context` (16,384 bytes), capped tool replies with full output in files, and an `orch map --repo` lint before dispatch. Per-wish stores, private scratch for workers and VERIFY, refusal of a second dispatch of a running or verified unit, and a resumable turn-limit stop with exit code 3. 單元的施工、驗證、驗收與審查包在一次呼叫內完成；每個願望有獨立 store。
- **Scheduling.** `orch schedule next|claim|release` starts a module as soon as its dependencies are verified, while others run, and holds one that conflicts with a running module in the code graph. Setup steps from `.axiom/setup.json` overlap planning; heartbeats record liveness; `orch report` writes run receipts. The headless driver no longer turns off background tasks, so dispatcher completions reach the core. 模組在依賴驗證後立即開工，不再整批等待。
- **Routing and test-first units.** Astra assigns tier (`terra`, `sol`, `astra`) and effort per unit, written into the map and recorded per attempt. `terra` is the floor (luna refused with `model_floor`), no default pins a worker model, and a fix unit climbs one step. CONTRACT and TEST_MATRIX in briefs, a separate RED turn with recorded evidence, and a self-check after VERIFY. Core stages default to Opus and Sonnet and are configurable without a restart. 依路由指定模型等級，terra 為下限；先寫失敗測試，再實作與自我檢查。
- **Review and autonomy.** In routed stores unit reviews default to the Astra reviewer (`reviewer`: `claude`, `astra-max`, `both`); blocker and major findings get one quick Claude check before a fix unit. Off by default: the Astra adjudicator (5 rulings, $5), the PM/QA reviewer, dual-core mode and per-role budgets. Person-only approvals (`axiom approval`), `axiom adjudication overturn`, interjection receipts and `axiom stats`.
- **Background service and storage.** `axiom serve` keeps wishes running after the window closes; the desktop reattaches; Windows tray Open, Pause all and Quit; Start at login off by default. Storage ledger, `axiom storage` (list, `clean --yes`, `worktrees`), retention per class with an audit log, compression instead of deletion for logs and evidence, one shared Cargo build cache per repository, and a disk guard that pauses a wish with a `disk_space` reason; `--need-space` overrides the estimate. 關閉視窗後願望在背景服務繼續；磁碟不足時暫停，騰出空間後接續。
- **Graph.** Native code and memory graph (syn for Rust, hand-written lexers for Python, TypeScript and JavaScript), `graph_explore`, `axiom graph refresh|explore`, `axiom dream`, `CONSTRAINTS.md`, aliases and a launch context packet. Graph-built briefs missed their A/B acceptance and are not used for unit briefs; word-level query seeding is in.
- **Modes.** `axiom do` quick tasks, `axiom modes`, chat, a read-only plaza with at most three members, opt-in routines run by the background service, promotion to quick task or wish, and receipts that say `cost unknown` when usage or pricing is missing. 新增快速任務、聊天、廣場與例行工作。
- **Research and paper.** Research workbench over `research-manifest.json`, read-only, with source funnel, evidence, dataset table, spot-checks and exports. Write paper: four passes (Astra, Fable, Gemini Hydrogen, Fable) with per-pass models, journal matching from OpenAlex, SJR, DOAJ and optional JCR CSV/XLSX, Crossref citation checks, elsarticle and IEEEtran templates through Tectonic, TikZ vector figures, integrity gates for fake citations and unsourced numbers, a style pass that keeps claims, quantities and citations, a disclosure statement, and a Windows PDF preview. 研究稽核與論文撰寫工作台。
- **Council and quotas.** Argon speaks in every council round by default (`argon_every_round`, `AXIOM_COUNCIL_ARGON_EVERY_ROUND`); separate Hydrogen/Flash and Argon quota pools; a research program before planning; `axiom research-budget estimate|raise`. Argon 預設參與每一輪議會。
- **Platform.** Workshop host with module API v1 (`axiom workshop`); Laya in shadow mode only (`axiom laya`, off by default); evolve failure classes and receipts; `axiom extreme on|off|status` for Codex's fast service tier.
- **Desktop.** Storage, Research, Write paper, Chat, Quick task, Plaza, Routine and live session pages; live stages, heartbeats, plain-language events, turn-limit and degraded-council notices; redrawn council and dual-core view; read and archive marks; per-wish Usage with comparison; New wish templates, optimizer and GitHub issue import. The move to the shared component, data and facade layers is partial in this pre-release. 桌面新增多個頁面；元件架構移轉尚未完成。
- **Fixes.** Store-lock waits inside one process have a deadline; a module ACCEPT that passes after its units' reviews counts as verified; released modules are claimed again automatically once ready; the hook rejects string values for `run_in_background`; `orch module-context` is faster. Also: cross-track supersede when the replacement is verified, usage and evolve read archived transcripts, cancelled Codex turns always report the server's interruption, and Linux `pid_alive` handles PIDs above `i32::MAX`. 引擎修正：store 鎖等待設有期限、模組驗證順序、已釋放模組自動認領、拒絕字串布林值、module-context 加速。

See [3.0.0-beta.1 release notes / 發行說明](docs/releases/3.0.0-beta.1.md).

## 2.0.1

- The desktop strip hides quota windows absent from fresh plan snapshots and draws live per-model concurrency as celestial vectors, including Mini and dense layouts. 桌面底欄隱藏新鮮方案快照未提供的額度視窗，並以天體向量圖符顯示各模型即時並行數，支援迷你與密集模式。

- `AXIOM_CODEX_MAX_PARALLEL` defaults to 48 shared Codex turns across Chronos processes, using crash-safe OS slots with cancellable waits; wishes export it, Settings persists it, and the quota strip and doctor show occupancy. 全機 Codex 並行預設 48，跨程序共用並支援等待取消、桌面設定及使用量顯示。

- Configurable advanced research budgets in the environment, CLI and persisted desktop Settings, with shared validation and effective-cap notices. The council stays off by default; dollar/token defaults remain $5, 200k, 400k.
- Three phases: ordered Astra/Fable planning, exactly one Argon review, and ordered replies only to objections. Each dialogue phase has a configurable positive round cap (default 3); phase/turn provenance, open disputes and degraded accounting survive for the core.
- The New wish dialog shows budgets and a Settings link when research is enabled. Inline errors prevent invalid advanced wishes.
- 進階研究預算可由環境變數、CLI 與桌面設定調整，使用共用驗證並顯示實際上限；議會預設關閉，金額／token 預設維持 $5、200k、400k。
- 議會改為 Astra／Fable 有序規劃、Argon 單次審查、有異議才答辯；兩個對話階段各預設最多 3 輪，保存未解爭議與來源供核心裁決。許願視窗顯示預算與設定連結，無效值以行內錯誤阻止啟動。

See [2.0.1 release notes / 發行說明](docs/releases/2.0.1.md).

## 2.0.0

Chronos 2.0 adds a Windows desktop app, install packages and engine changes that reduce repeated context and stop more kinds of failure. Data in `~/.axiom` from 1.0.0 stays readable.

### Install packages

- Extract `axiom-chronos-2.0.0-windows-x64.zip`, then run `powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1`. It installs `axiom.exe` and `chronos.exe` to `%LOCALAPPDATA%\Programs\Axiom Chronos`, updates the user PATH and adds a Start menu shortcut. `-Prefix`, `-NoPath`, `-NoShortcut` and `-NoPlugin` control those steps. Close both programs before upgrading 1.0.0 in place. `uninstall.ps1` removes the files, PATH entry and shortcut while keeping `~/.axiom` and the Claude plugin.
- Extract `axiom-chronos-2.0.0-linux-x64.tar.gz`, then run `sh ./install.sh`. It installs `axiom` to `~/.local/bin`; use `--prefix DIR` or `--no-plugin`. Add the folder to PATH if needed.
- Both installers add or refresh the `xinhi6716/axiom-chronos` marketplace and install or update `chronos` when `claude` is available, unless opted out. Both print `axiom doctor`; a failed health check does not fail the install. Bare binaries remain attached, and `SHA256SUMS` covers all release payloads.
- Rust alternative: `cargo install --git https://github.com/xinhi6716/axiom-chronos --tag v2.0.0 --locked --bin axiom`; on Windows, `cargo install --git https://github.com/xinhi6716/axiom-chronos --tag v2.0.0 --locked --features app --bin chronos` adds the desktop app.

### What is optional and what costs money

- **Optional:** the desktop app (a separate program, `chronos`), the advanced research council, the agy backup reviewer and the code graph. Chronos runs without all four.
- **Costs money:** the advanced research council. It is off unless you turn it on with `--advanced-research` or the switch in the New wish dialog. It brings Fable into the planning discussion, and Fable is capped at $5 by default. A council member that has spent its cap starts no new request. Argon has a small quota of its own.
- The summary board, Haiku narrator and optional plain-words translation also make model calls and use your services' quota. Usage dollars are API-price equivalents, not subscription charges.

### The desktop app

- `chronos` is a native Windows window for making a wish, watching it, steering it and reading what happened, with no terminal. Builds with the `app` feature also accept `axiom app`.
- Screens: **Run** (a checklist of goals, modules and units, a live graph of the run, and a detail panel with each unit's brief, report, verify output and review), **Wishes**, **Memory**, **Usage** and **Settings**.
- It shows what is true. A figure that is not known shows a dash, and "wish fulfilled" appears only when everything is verified and the full test passed.
- New wish dialog with a project picker, `@` to point at files, and the advanced research switch (off every time the dialog opens). Ctrl+K searches runs and commands, and `?` lists the shortcuts.
- You can correct or delete a memory entry, say something to a running wish, and follow file references straight into your editor.
- A remaining-quota strip shows Claude and Codex, with an hourglass for each quota window. Missing or stale readings are labelled.
- A mini window can stay always on top. Focus mode and comfortable or dense layouts let you adjust the full window.
- Right-click menus, undo, tooltips and keyboard access cover the controls; the `?` overlay lists the keys.
- A summary board uses Codex luna, falling back to Claude Haiku; you can select Haiku or turn summaries off. Facts, counts and states come from recorded data. A Haiku narrator writes the final report from the engine digest and core rulings; an optional plain-words translation explains technical text.
- The Auto-evolve button previews recent problems and starts a self-improvement pass only after confirmation.
- Closing the window shuts the engine down cleanly. The app reads the same `~/.axiom` records as the command line, so a wish started in a terminal shows up in it, view only.
- Interface in Traditional Chinese or English. Windows builds are attached to the release as `chronos.exe`.

### Cutting token use

- **One dispatcher per module.** Each module gets its own dispatcher, so no single session carries the whole project.
- **Handoff at 150k.** A soft warning appears at 80% of the handoff limit. At 150,000 tokens, a dispatcher hands off to a fresh one, keeping run state on disk. A module that hands off repeatedly with no unit progress is stopped instead of looping. `AXIOM_HANDOFF_TOKENS` changes the limit, and `0` turns handoffs off.
- **Report digest.** The core reads a bounded digest of the run instead of every unit report.
- **Review packs.** The reviewer gets one pack per unit with its contract and diff, instead of searching the tree.
- **Hot memory.** Memory for a brief is a bounded digest of what matters, with deterministic checks for stale entries, duplicates and quotes that no longer match the file.
- **Cache TTL.** Claude sessions ask for the one-hour prompt cache, so waiting between units does not throw the cache away.
- A long batch of your own programs is waited on without a model (`axiom wait`), and Codex reviews stay on the diff, with a raisable token cap.
- Rarely used prompt sections, including the batch and research-council instructions, load only when needed.

### Reliability and safety

- **Races and locks.** The store lock waits its turn and takes over a dead holder's lock one process at a time, even if the process that was cleaning up also died. Goal updates, concurrent memory appends and inbox drains are serialised.
- **Symlink guard.** Opening a file from the app, memory quotes and other path checks refuse links that lead out of the project.
- **Verdicts bound to the reviewed tree.** A review counts only for the files it saw, and a verified unit goes stale when those files change. A stale unit state or a running attempt can no longer pass the done gate, and a CI failure counts as a failed full test.
- **Review carry.** Review results carry forward across sibling fixes when the evidence permits it; `AXIOM_REVIEW_CARRY=0` turns this off. A fix chain stops after two rounds so the core can rule on findings with `orch waive` and a reason, or block the wish.
- **Reviewer-owned verdicts.** Reviewers write their own verdict files with a blocker/major/minor severity rubric. Reports list `needs: smoke/manual` findings for checks a library test cannot reach.
- **Compaction and notes.** Binding rules and the module contract are restored verbatim after compaction. Handoff notes are checked for instructions to hide problems; unit states are derived from evidence, not notes.
- **No-progress stop.** `AXIOM_IDLE_CONTINUES` defaults to 3. A wish with that many unchanged continuations stops instead of being re-prompted.
- **Bounded child processes.** Output captured from child processes is size-limited and time-limited, and the whole process tree is killed, including descendants that hold the output open. Child console windows stay hidden on Windows.
- **Mismatch stop.** A wish stops if the plugin and the binary are different versions.
- **Codex check.** Chronos compares the installed Codex CLI with the versions it was tested against, and `axiom doctor` reports the result.
- **Honest finish.** A wish that has finished says so once. A unit that a later unit replaces can be marked superseded only when the later one covers all of its scope.

### New commands and options

- `axiom review <git range>`: a second opinion on a diff from another model family. Codex reviews first. `--diff-only` sends only the diff, and `--json` prints a machine-readable result. `AXIOM_REVIEW_TOKEN_CAP` raises the token cap (default 400,000).
- `axiom lint`: checks a project's memory for quotes that no longer match, stale entries and duplicates.
- `axiom usage`: a per-run ledger of tokens and cost, with `--session <id>` and `--json`. The desktop Usage screen shows per-model token counts and Codex cost at the official API rates recorded in this release. These are API-price equivalents, not subscription charges; unknown prices stay unknown.
- `axiom evolve --dry-run`: a self-improvement digest of Chronos's own logs for the last seven days. Review it, then explicitly run `axiom evolve --repo PATH` against the Chronos source repository. This weekly pass is on demand, not scheduled. The desktop requires confirmation; the CLI start command does not prompt.
- `axiom wait <session-id>`: picks up a wish that is waiting on a batch, for example after Ctrl-C.
- `--advanced-research`: an opt-in joint discussion by Astra, Fable and Argon before the plan. This is the paid option.
- `--resume <session-id> [text]`: continue a stopped wish with a first message. When Claude reports a usage limit, `axiom wish` waits for the reset and resumes by itself.
- Briefs may carry optional `EFFORT` and `TIER` lines, and `orch unit supersede`, `orch verify` and `orch waive` are new.

### The backup reviewer, agy

- `axiom review` can fall back to agy (Gemini) when Codex is missing or has no quota or login left. It never blocks: a missing, slow or broken agy ends in `skipped` and a normal exit.
- agy is optional and Chronos does not install it. The unit gate still uses `chronos:reviewer`.

### Optional code graph

If a `codegraph` program is on `PATH` and the project has a `.codegraph/` folder, runs use it to cut code reading. Nothing is installed or configured for you.

### Known limits

- `autoCompactWindow` is set in the agent definitions, but its effect has not yet been observed in a real run.
- The handoff-note guard has not yet been seen working in a real run. It is a pattern list and can miss paraphrases. Unit states come from evidence, not notes.
- The desktop app is Windows only. Protocol tests use scripted stand-ins; live-model results vary by project.

## 1.0.0

First release after 0.2.0: Astra plans every wish, Claude reviews and Codex builds, real progress during long Codex turns, and stricter gates in the binary. See [docs/releases/1.0.0.md](docs/releases/1.0.0.md).
