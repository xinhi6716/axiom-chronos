<!-- mode: tutorial -->

# Chronos 快速入門

[English](README.md) · **繁體中文**

## Chronos 能做什麼

把想修改的內容交給 Chronos。它請 Astra 規劃、交由 Codex 實作，並在檢查後報告哪些項目已通過、哪些遇到阻礙。Chronos 適合能描述預期變更，並能執行專案檢查的開發者。

<a id="the-work"></a>

## 一個願望怎麼跑

<picture>
  <source media="(prefers-color-scheme: dark) and (max-width: 600px)" srcset="assets/chronos-process-zh-TW-dark-mobile.svg" />
  <source media="(max-width: 600px)" srcset="assets/chronos-process-zh-TW-mobile.svg" />
  <source media="(prefers-color-scheme: dark)" srcset="assets/chronos-process-zh-TW-dark.svg" />
  <img src="assets/chronos-process-zh-TW.svg" width="1200" alt="Astra 規劃，規劃審查員檢查方案，架構師拆分較大的變更，Codex 實作，審查員檢查單元，以專案檢查與報告結案。" />
</picture>

核心先裁決規劃審查結果，再開始實作。較大的變更由架構師訂出模組規格與檢查方式，排程器等相依模組通過後再放行。你可以在執行報告查看結果，並在提交前檢查 diff。

<a id="begin"></a>

## 安裝

先安裝並登入 Claude Code 與 Codex CLI，確認兩者都在 PATH 上。從 [GitHub Releases](https://github.com/xinhi6716/axiom-chronos/releases) 下載適用於你的平台的安裝包並解壓縮。

**Windows x64** 安裝包含 CLI 與桌面應用程式。在解壓後的資料夾開啟 PowerShell。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
```

**Linux x64** 安裝包含 CLI。在解壓後的資料夾開啟終端機。

```sh
sh ./install.sh
```

如果 PATH 上有 `claude`，安裝程式會安裝或更新 Chronos 插件。若終端機找不到安裝後的指令，請參照安裝包內的 `INSTALL.txt` 查看安裝目錄及 PATH 設定方式。執行 `axiom doctor` 檢查設定。

## 許下第一個願望

在能執行專案檢查的 Git 儲存庫中開啟終端機。從一個小改動開始，說清楚預期結果。

```sh
axiom wish "替 CLI 加一個空輸入檔案的測試"
```

願望可以修改專案檔案，並將專案內容送到你設定的模型服務。CLI 接受輸入時，輸入訊息並按 Enter 就能插話（interjection）。也可以在 Claude Code 使用插件指令 `/chronos:wish` 開始。

<a id="desktop-app"></a>

## 桌面應用程式

在 Windows 的開始功能表開啟 **Axiom Chronos**，或執行 `chronos`。按 Ctrl+N 選擇專案並開始許願。

在 Run 選取單元後，可以查看工作簡報、報告、驗證輸出與審查結果。Usage 顯示記錄的 token 與費用。Settings 可切換英文、繁體中文及深淺色主題。

關閉視窗後，背景服務託管的願望會繼續執行。升級前，請在 Windows 系統匣選擇 **Quit**。詳見[桌面應用程式指南](docs/app-design.md#closing-the-window)。

## 議會與額外費用

進階研究須主動開啟。預設每輪由 Astra、Fable、Argon 依序發言。本草稿對應的版本透過 `agy` CLI 執行 Argon。成員失敗時會留下席次降級紀錄，未解的分歧由核心裁決。

議會為每位成員計量模型、已快取與未快取的輸入 token、輸出 token 及美元費用。無法定價時記為 `unknown`。議會不設上限。每位成員可以唯讀方式讀取授權證據，且不得讀取其他成員的工作目錄。Astra 也以唯讀方式讀取授權證據。

`AXIOM_COUNCIL_ROUNDS` 預設讓每個對話階段至多跑三輪。若要將單次願望的每階段上限設為兩輪，可執行下列指令。

```sh
axiom wish --advanced-research --council-rounds 2 "替 CLI 加一個空輸入檔案的測試"
```

議會會在願望之外增加模型用量。[議會指南](engine/research/COUNCIL.md)說明各階段及計量方式。

## 狀態

| 項目 | 3.0 文件草稿 |
| --- | --- |
| CLI | 願望與研究流程，以及狀態、儲存空間與用量指令。 |
| 桌面應用程式 | Windows 安裝包，正式版截圖待補。 |
| 規劃中（3.1） | 見[版本說明的 3.1 清單](docs/releases/3.0.0.md#planned-for-31)。 |

原生程式碼索引以 `syn` 處理 Rust，安裝包無須 tree-sitter。Codex 共用並行槽以 `AXIOM_CODEX_MAX_PARALLEL` 設定，預設 48 槽。

[文件索引](docs/README.md) · [3.0 版本說明草稿](docs/releases/3.0.0.md) · [3.0.0-beta.1 版本說明](docs/releases/3.0.0-beta.1.md) · [MIT 授權](LICENSE)
