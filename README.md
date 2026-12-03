<!-- mode: tutorial -->

# Get started with Axiom Chronos

**English** · [繁體中文](README.zh-TW.md)

## What Chronos does

Give Chronos a change to make in your Git repository. It turns the request into a plan, runs Codex workers and checks the resulting changes against your project's tests. Developers can follow the work and inspect the verification and review records before committing.

<a id="the-work"></a>

## How a wish runs

<picture>
  <source media="(prefers-color-scheme: dark) and (max-width: 600px)" srcset="assets/chronos-process-dark-mobile.svg" />
  <source media="(max-width: 600px)" srcset="assets/chronos-process-mobile.svg" />
  <source media="(prefers-color-scheme: dark)" srcset="assets/chronos-process-dark.svg" />
  <img src="assets/chronos-process.svg" width="1200" alt="Astra plans, the critic reviews the plan, the architect defines module contracts, Codex workers use Sol by default, reviewers check the units, and acceptance checks and a report close the wish." />
</picture>

Note: Every wish starts with Astra: Astra plans the change, `chronos:critic` reviews the plan, and the core rules on it before any unit is built.

For work spanning modules, the architect compares candidate maps from different model families and records a cross-family judgment. The map specifies contracts and acceptance checks. The scheduler releases modules when their dependencies pass and gives each writer a separate worktree.

The engineer role routes Codex workers to Sol by default. An Astra route needs a recorded judgment or two failed Sol rounds with evidence. Workers write tests first. Chronos records the failed assertion, runs verification and self-check, and requires a journey proof for UI work.

In routed wishes (the architect routes every map), unit reviews go to the Astra reviewer on Codex unless policy sets `reviewer` (`claude`, `astra-max` or `both`). Claude makes one verification pass for Astra's blocker and major findings. Codex verifies blocker and major findings from Claude. `chronos:critic` (Claude) reviews the plan, and a Haiku narrator writes the final report from the engine digest and the core's rulings.

<a id="begin"></a>

## Install

3.0.0 supports Windows only. The 3.1 plan includes Linux support.

Install and sign in to Claude Code and the Codex CLI, then check that both are on PATH. Download axiom-chronos-3.0.0-windows-x64.zip from [GitHub Releases](https://github.com/xinhi6716/axiom-chronos/releases). It contains `axiom.exe` and `chronos.exe`. Extract the archive and open PowerShell in that folder.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
```

The installer adds the programs to your user PATH and installs or updates the Chronos plugin when `claude` is available. Open a new terminal and run `axiom doctor` to check your setup. See `INSTALL.txt` for installation options.

Before upgrading from 2.0.1, close both `axiom.exe` and `chronos.exe`. Before upgrading from 3.0.0-beta.1, choose **Quit** in the Windows system tray. Run the installer over your existing installation. Restart Claude Code after a plugin update.

## Make your first wish

Open a terminal in a Git repository where you can run the project's checks. Start with a small request and name the outcome you want.

```powershell
axiom wish "Add a test for an empty input file in the CLI"
```

The wish can edit project files and send project context to your configured model providers. While the CLI is accepting input, type a message and press Enter to send an interjection. You can also start a wish from the Claude Code plugin with `/chronos:wish`.

<a id="desktop-app"></a>

## Desktop app

On Windows, open **Axiom Chronos** from the Start menu or run `chronos`. Press Ctrl+N to choose a project and start a wish.

In Run, select a unit to see its brief, report, verification output and review. Mini shows the run in a compact window. The bottom strip shows quota windows from fresh plan snapshots and uses celestial vector glyphs for live per-model concurrency. Mini shows the parallel total when space is short.

Usage shows recorded tokens and cost. Settings offers English and Traditional Chinese and light and dark themes. The summary board defaults to Codex luna with a Haiku fallback. In Settings you can choose Haiku or turn summaries off.

Closing the window leaves service-hosted wishes running. See the [desktop guide](docs/app-design.md#closing-the-window).

## Council and optional costs

Enable advanced research to add a council before planning. Astra, Fable and Argon take part in each round by default. Argon uses the Gemini API with `GEMINI_API_KEY`. Personal Antigravity via `agy` requires explicit opt-in. Read the [Antigravity FAQ warning](https://antigravity.google/docs/faq) before enabling it. A failed seat is recorded as degraded.

The council keeps a metering record for each member. It includes the model, cached and uncached input tokens, output tokens and USD cost. Missing usage or pricing is recorded as `unknown`. The council has no caps on tokens or dollars.

Each member reads authorized evidence read-only and never reads another member's work directory. Astra reads authorized evidence read-only.

The round setting `AXIOM_COUNCIL_ROUNDS` defaults to three per dialogue phase. To ask for two rounds at most for a wish, run:

```powershell
axiom wish --advanced-research --council-rounds 2 "Add a test for an empty input file in the CLI"
```

Council calls consume model usage in addition to the wish. The [council guide](engine/research/COUNCIL.md) explains the phases and how usage is recorded.

## Status

| Area | 3.0.0 |
| --- | --- |
| CLI | Wish and research workflows, status, storage and usage commands. |
| Desktop | Windows x64. |
| Planned (3.1) | See the [3.1 list in the release notes](docs/releases/3.0.0.md#planned-for-31). |

The native code index uses `syn` for Rust and ships without a tree-sitter dependency. The shared Codex concurrency setting is `AXIOM_CODEX_MAX_PARALLEL`, with a default of 48 slots.

[Documentation](docs/README.md) · [3.0.0 release notes](docs/releases/3.0.0.md) · [Earlier release notes](docs/releases/3.0.0-beta.1.md) · [MIT license](LICENSE)
