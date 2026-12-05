<p align="center">
  <img src="assets/icon-256.png" width="96" alt="YopesCLI icon">
</p>

# YopesCLI

**An AI coding agent that lives in your terminal.** YopesCLI is a fast, session-first CLI written in Rust: chat with an LLM, let it read and edit your files, run commands, and drive your desktop — with every risky step waiting for your approval.

[![Repo size](https://img.shields.io/github/repo-size/Jamicaw56/YopesCLI)](https://github.com/Jamicaw56/YopesCLI)
[![NPM Downloads](https://img.shields.io/npm/dm/@jamicaw56/yopes)](https://www.npmjs.com/package/@jamicaw56/yopes)
[![License](https://img.shields.io/github/license/Jamicaw56/YopesCLI)](LICENSE)

Works on **Windows x64** and **Linux x64**, with any **OpenAI-compatible API** — hosted models or a local **Ollama** server.

## What it does

Open `yopes` in a project folder and type what you want. The agent has tools: it reads files, greps the codebase, writes and patches code, runs shell commands, searches the web, and reviews the diff with you before anything lands. Each tool call is a card you can approve, auto-approve for the session, or reject — so you stay the one holding the keyboard.

It is a TUI, not a chat window bolted onto a shell. Sessions and tabs persist across restarts, long-running work streams in place, and subagents run in parallel on the side.

## Highlights

- **Bring your own model.** Streaming over any OpenAI-compatible endpoint (`--provider openai`, `--base-url`) or a local Ollama (`--provider ollama`). Keys are stored encrypted per endpoint, so reconnecting never asks again.
- **You approve the tools.** Diff viewer for edits, per-tool approval, and five modes: `ask`, `on` (default), `yolo`, `off`, and `dangerous` for fully unattended runs.
- **Subagents in parallel.** `delegate` hands a self-contained subtask to a subagent, streams it live in the sidebar, and keeps the answer readable with `/agents`.
- **Desktop control.** `computer_use` points, clicks and types on a real Windows desktop using a visible, click-through agent cursor — your own mouse never moves.
- **Real sessions.** Tabs, `Alt+1..9` switching, `Alt+H` session browser, `/session search <words>` to find an old conversation, `yopes --resume` to pick up the last one.
- **Make it yours.** Thirteen themes plus `auto`, which shifts the palette with your local clock. Popout command palette, custom system prompt, hooks, and `SKILL.md` procedure packs.
- **MCP and custom tools.** Connect Model Context Protocol servers with `/mcp`, or drop your own tool definitions in `.yopes/tools`.
- **Extras that earn their keep.** Image paste with `Ctrl+G`, `/generate` for images, token usage heatmap in `/stats`, optional music sidebar, Discord presence, `yopes update` for one-command self-updates.

## Install

Pick whichever fits your machine.

**npm** (Node 16+) — downloads the release binary for your platform, verifies its checksum, installs the `yopes` command:

```sh
npm install -g @jamicaw56/yopes
```

**One-liner — Windows (PowerShell):**

```powershell
irm https://raw.githubusercontent.com/Jamicaw56/YopesCLI/main/install.ps1 | iex
```

**One-liner — Linux:**

```sh
curl -fsSL https://raw.githubusercontent.com/Jamicaw56/YopesCLI/main/install.sh | sh
```

**Manual:** grab `yopes-Windows-X64.zip` or `yopes-Linux-X64.tar.gz` from [Releases](https://github.com/Jamicaw56/YopesCLI/releases).

The installers fetch the latest release, check its `SHA256SUMS` checksum, and put `yopes` in a user directory (`%LOCALAPPDATA%\Programs\yopes` on Windows, `~/.local/bin` on Linux) on your `PATH`.

## First run

> **Custom endpoints only.** YopesCLI has no built-in provider directory. You connect your own API endpoint and model.

1. Run `yopes`.
2. `/provider connect` — paste your endpoint URL, model name, and API key. YopesCLI discovers the model list when the endpoint offers one.
3. Ask for something: *"add a retry to the upload function, then run the tests."*
4. Approve tools as they come: `Enter` allows one call, `a` allows the rest of the session, `Esc` denies.
5. Press `/` for the command palette, `F1` for every key binding. `/set theme nord` (or any of `dark`, `midnight`, `nord`, `gruvbox`, `dracula`, `tokyo`, `rose`, `catppuccin`, `one-dark`, `solarized`, `everforest`, `kanagawa`, `light`, `auto`) changes the look.

## Common commands

| Command | What it does |
| --- | --- |
| `yopes` | Start the interactive agent in the current folder |
| `yopes run "<task>"` | Headless run: one task, the reply on stdout, exit when the agent is idle (good for scripts and CI). `--json` prints one object instead |
| `yopes --resume` | Continue the most recent session |
| `yopes update` | Check for a new release, install it, restart |
| `yopes --model <name> --base-url <url>` | Point one run at a specific model or endpoint |

Useful flags: `--provider`, `--model`, `--base-url`, `--session <path>`, `--no-save`, `--system-prompt`. Every flag works after `yopes run` too. A headless run prints the reply as plain text (no color, no bell), or `{ok, reply, error, model, provider, session, usage}` with `--json`, and exits non-zero on a provider failure.

Inside the TUI, `/provider`, `/models`, `/set`, `/session`, `/agents`, `/skills`, `/tools`, `/mcp`, `/stats`, `/generate`, `/run`, `/cd` and `/revert` cover most of the day. Prompt went sideways? `/revert` picks a previous prompt so you can edit and re-run it.

## Tools the agent gets

`read_file`, `multi_read`, `read_all`, `read_image`, `list_dir`, `glob`, `grep`, `write_file`, `edit_file`, `multi_edit`, `apply_patch`, `run_command`, `bash_background`, `bash_output`, `bash_kill`, `web_search`, `web_fetch`, `todo_write`, `delegate`, `message_subagent`, `stop_subagent`, `check_session`, `talk_to`, `computer_use`, plus any MCP server or `.yopes/tools` definition you add. `.yopesignore` keeps files out of sweeps, the same way `.gitignore` does for git.

## Docs

The [wiki](https://github.com/Jamicaw56/YopesCLI/wiki) holds the detail:

- [Commands](https://github.com/Jamicaw56/YopesCLI/wiki/Commands) — every slash command.
- [Keys](https://github.com/Jamicaw56/YopesCLI/wiki/Keys) — the full keyboard and mouse map.
- [Connect](https://github.com/Jamicaw56/YopesCLI/wiki/Connect) — providers, key storage, `/disconnect`.
- [Tools](https://github.com/Jamicaw56/YopesCLI/wiki/Tools) — the tool surface, approval modes, plan mode.
- [Skills](https://github.com/Jamicaw56/YopesCLI/wiki/Skills) — `SKILL.md` procedure packs.
- [Configuration](https://github.com/Jamicaw56/YopesCLI/wiki/Configuration) — flags, environment, config file schema.
- [Troubleshooting](https://github.com/Jamicaw56/YopesCLI/wiki/Troubleshooting) — common problems.
- [Architecture](https://github.com/Jamicaw56/YopesCLI/wiki/Architecture) — the module map.

In this repo: [Architecture](docs/ARCHITECTURE.md), [Adding a tool](docs/ADDING-A-TOOL.md), [Changelog](CHANGELOG.md), [Security policy](SECURITY.md).

## FAQ

**Does it need a paid API key?** No. Anything speaking the OpenAI chat-completions API works, including a local Ollama model — nothing leaves your machine in that setup.

**Does it edit files without asking?** Only if you tell it to. The default mode approves edits but asks before risky shell commands; `ask` makes every risky call wait for you.

**Can I paste screenshots?** Yes, with **`Ctrl+G`**. `Ctrl+V` in Windows Terminal sends text only, so a clipboard image arrives as nothing.

**What lives in my repo?** Only what you choose: `.yopesignore` for files the agent skips, and `.yopes/tools/<name>.json` for project-local tools. Sessions, keys and hooks stay in your user data directory — hooks are deliberately global so a cloned repo cannot run commands on you.

**Is it really one binary?** Yes — Rust, Ratatui for the TUI, Tokio for the async backend, no runtime to install.

## Tests

Before a pull request, run `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`. CI runs the same checks on Linux and Windows. See [CONTRIBUTING.md](CONTRIBUTING.md#tests).

## License

Distributed under GPL-3.0-only. See [LICENSE](LICENSE).
