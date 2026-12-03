<!-- mode: tutorial -->

# Chronos 快速入門

[English](README.md) · **繁體中文**

## Chronos 能做什麼

把 Git 儲存庫中想做的改動交給 Chronos。它會整理計畫、啟動 Codex 工作者，並以專案測試檢查改動。開發者可以追蹤進度，在提交前查看驗證與審查紀錄。

<a id="the-work"></a>

## 一個願望怎麼跑

<picture>
  <source media="(prefers-color-scheme: dark) and (max-width: 600px)" srcset="assets/chronos-process-zh-TW-dark-mobile.svg" />
  <source media="(max-width: 600px)" srcset="assets/chronos-process-zh-TW-mobile.svg" />
  <source media="(prefers-color-scheme: dark)" srcset="assets/chronos-process-zh-TW-dark.svg" />
  <img src="assets/chronos-process-zh-TW.svg" width="1200" alt="Astra 規劃，critic 審查計畫，架構師定義模組契約，Codex 工作者預設使用 Sol，單元經審查與驗收後以報告結案。" />
</picture>

每次 wish 都先由 Astra 規劃，`chronos:critic` 審查計畫，核心裁決後才開始建置。

工作跨模組時，架構師比較不同模型家族提出的候選模組圖，並記錄跨家族裁決。模組圖定義契約與驗收檢查。排程器在相依項目通過後放行模組，每位寫入者有獨立的 worktree。

工程師角色預設將 Codex 工作分配給 Sol。指派 Astra 須有裁決紀錄，或有兩輪 Sol 失敗的證據。工作者先寫測試，Chronos 記錄失敗斷言，接著執行驗證與自我檢查。介面工作須有操作流程證據。

在有路由的願望中（architect 會為每份模組圖設定路由），單元審查預設交給 Codex 上的 Astra 審查員，除非政策設定了 `reviewer`（`claude`、`astra-max` 或 `both`）。Astra 的 blocker 與 major 發現會由 Claude 複核一次。Claude 的 blocker 與 major 發現由 Codex 複核。`chronos:critic`（Claude）審查計畫，Haiku 敘述員依引擎摘要與核心裁決撰寫最終報告。

<a id="begin"></a>

## 安裝

3.0.0 只支援 Windows。Linux 支援規劃於 3.1。

先安裝並登入 Claude Code 與 Codex CLI，確認兩者都在 PATH 上。從 [GitHub Releases](https://github.com/xinhi6716/axiom-chronos/releases) 下載 axiom-chronos-3.0.0-windows-x64.zip。安裝包內有 `axiom.exe` 與 `chronos.exe`。解壓縮後，在該資料夾開啟 PowerShell。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
```

安裝程式會將程式加入使用者 PATH，並在找到 `claude` 時安裝或更新 Chronos 插件。開啟新的終端機，執行 `axiom doctor` 檢查設定。安裝選項見安裝包內的 `INSTALL.txt`。

從 2.0.1 升級前，請先關閉 `axiom.exe` 和 `chronos.exe`。從 3.0.0-beta.1 升級前，請先在 Windows 系統匣選擇 **Quit**。接著執行安裝程式原地升級。更新插件後請重新啟動 Claude Code。

## 許下第一個願望

在能執行專案檢查的 Git 儲存庫中開啟終端機。從一個小改動開始，說清楚預期結果。

```powershell
axiom wish "替 CLI 加一個空輸入檔案的測試"
```

願望可以修改專案檔案，並將專案內容送到你設定的模型服務。CLI 接受輸入時，輸入訊息並按 Enter 就能插話（interjection）。也可以在 Claude Code 使用插件指令 `/chronos:wish` 開始。

<a id="desktop-app"></a>

## 桌面應用程式

在 Windows 的開始功能表開啟 **Axiom Chronos**，或執行 `chronos`。按 Ctrl+N 選擇專案並開始許願。

在 Run 選取單元後，可以查看工作簡報、報告、驗證輸出與審查結果。迷你視窗以緊湊版面呈現進度。底欄顯示新鮮方案快照中的額度視窗，並以天體向量圖符呈現各模型即時並行數。迷你視窗空間不足時顯示並行總數。

Usage 顯示記錄的 token 與費用。Settings 可切換英文、繁體中文與深淺色主題。

摘要面板預設使用 Codex luna，失敗時改用 Haiku。你也可以直接選用 Haiku 或關閉摘要。

關閉視窗後，背景服務託管的願望會繼續執行。詳見[桌面應用程式指南](docs/app-design.md#closing-the-window)。

## 議會與額外費用

開啟進階研究後，議會會在規劃前討論。預設每輪由 Astra、Fable、Argon 參與。Argon 預設以 `GEMINI_API_KEY` 使用 Gemini API。個人 Antigravity 的 `agy` 須另行開啟，請先閱讀 [Antigravity FAQ 的警告](https://antigravity.google/docs/faq)。成員失敗時會留下席次降級紀錄。

議會為每位成員計量模型、已快取與未快取的輸入 token、輸出 token 及美元費用。缺少用量或定價時記為 `unknown`。議會的 token 與費用不設上限。每位成員可以唯讀方式讀取授權證據，且不得讀取其他成員的工作目錄。Astra 也以唯讀方式讀取授權證據。

`AXIOM_COUNCIL_ROUNDS` 預設讓每個對話階段至多跑三輪。若要將單次願望的每階段上限設為兩輪，可執行下列指令。

```powershell
axiom wish --advanced-research --council-rounds 2 "替 CLI 加一個空輸入檔案的測試"
```

議會會在願望之外增加模型用量。[議會指南](engine/research/COUNCIL.md)說明各階段及計量方式。

## 狀態

| 項目 | 3.0.0 |
| --- | --- |
| CLI | 願望與研究流程，以及狀態、儲存空間與用量指令。 |
| 桌面應用程式 | Windows x64。 |
| 規劃中（3.1） | 見[版本說明的 3.1 清單](docs/releases/3.0.0.md#planned-for-31)。 |

原生程式碼索引以 `syn` 處理 Rust，安裝包無須 tree-sitter。Codex 共用並行槽以 `AXIOM_CODEX_MAX_PARALLEL` 設定，預設 48 槽。

[文件索引](docs/README.md) · [3.0.0 版本說明](docs/releases/3.0.0.md) · [先前版本說明](docs/releases/3.0.0-beta.1.md) · [MIT 授權](LICENSE)
