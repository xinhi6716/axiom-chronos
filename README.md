<!-- mode: tutorial -->

# Get started with Axiom Chronos

**English** · [繁體中文](README.zh-TW.md)

## What Chronos does

Give Chronos a change to make in your repository. It plans with Astra, builds with Codex and checks the work before reporting what passed or what blocked it. Chronos is for developers who can describe the change they want and run their project's checks.

<a id="the-work"></a>

## How a wish runs

<picture>
  <source media="(prefers-color-scheme: dark) and (max-width: 600px)" srcset="assets/chronos-process-dark-mobile.svg" />
  <source media="(max-width: 600px)" srcset="assets/chronos-process-mobile.svg" />
  <source media="(prefers-color-scheme: dark)" srcset="assets/chronos-process-dark.svg" />
  <img src="assets/chronos-process.svg" width="1200" alt="Astra plans, a critic reviews the plan, the architect splits larger changes, Codex builds, the reviewer checks each unit, and project checks and a report close the wish." />
</picture>

The core rules on the plan review before work starts. For larger changes, the architect defines module contracts and checks. The scheduler releases modules when their dependencies pass. You can follow the result in the run report and review the diff before committing.

<a id="begin"></a>

## Install

Install and sign in to Claude Code and the Codex CLI, and make sure they are on PATH. Download and extract the archive for your platform from [GitHub Releases](https://github.com/xinhi6716/axiom-chronos/releases).

**Windows x64** includes the CLI and desktop app. Open PowerShell in the extracted folder.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
```

**Linux x64** includes the CLI. Open a terminal in the extracted folder.

```sh
sh ./install.sh
```

The installers set up the Chronos plugin if `claude` is on PATH. If the shell cannot find the installed command, see `INSTALL.txt` in the archive for the installation directory and PATH instructions. Run `axiom doctor` to check your setup.

## Make your first wish

Open a terminal in a Git repository where you can run the project's checks. Start with a small request and name the outcome you want.

```sh
axiom wish "Add a test for an empty input file in the CLI"
```

The wish can edit project files and send project context to your configured model providers. While the CLI is accepting input, type a message and press Enter to send an interjection. You can also start a wish from the Claude Code plugin with `/chronos:wish`.

<a id="desktop-app"></a>

## Desktop app

On Windows, open **Axiom Chronos** from the Start menu or run `chronos`. Press Ctrl+N to choose a project and start a wish.

In Run, select a unit to see its brief, report, verification output and review. Usage shows recorded tokens and cost. Settings offers English and Traditional Chinese and light and dark themes.

Closing the window leaves service-hosted wishes running. Use **Quit** in the Windows system tray before upgrading the app. See the [desktop guide](docs/app-design.md#closing-the-window).

## Council and optional costs

Advanced research is opt-in. By default, Astra, Fable and Argon take part in every council round in that order. This draft's build runs Argon through the `agy` CLI. If a member fails, the run records the degraded seat and the core handles unresolved disagreements.

The council keeps a metering record for each member. It includes the model, cached and uncached input tokens, output tokens and USD cost. Unavailable pricing is recorded as `unknown`. The council has no caps on tokens or dollars.

Each member reads authorized evidence read-only and never reads another member's work directory. Astra reads authorized evidence read-only.

The round setting `AXIOM_COUNCIL_ROUNDS` defaults to three per dialogue phase. To ask for two rounds at most for a wish, run:

```sh
axiom wish --advanced-research --council-rounds 2 "Add a test for an empty input file in the CLI"
```

Council calls consume model usage in addition to the wish. The [council guide](engine/research/COUNCIL.md) explains the phases and how usage is recorded.

## Status

| Area | 3.0 documentation draft |
| --- | --- |
| CLI | Wish and research workflows, status, storage and usage commands. |
| Desktop | Windows package, with final release captures pending. |
| Planned (3.1) | See the [3.1 list in the release notes](docs/releases/3.0.0.md#planned-for-31). |

The native code index uses `syn` for Rust and ships without a tree-sitter dependency. The shared Codex concurrency setting is `AXIOM_CODEX_MAX_PARALLEL`, with a default of 48 slots.

[Documentation](docs/README.md) · [3.0 release draft](docs/releases/3.0.0.md) · [3.0.0-beta.1 notes](docs/releases/3.0.0-beta.1.md) · [MIT license](LICENSE)
