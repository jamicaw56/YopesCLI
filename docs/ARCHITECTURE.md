# Architecture

YopesCLI is a single-binary terminal UI. One `App` owns all state, one event
loop owns all I/O, and rendering is a pure function of `App`.

## Module map

| Module | Responsibility |
| --- | --- |
| `main.rs` | CLI subcommand dispatch, the `tokio::select!` event loop, `dispatch` (turns an `Action` into a spawned task). |
| `clipboard.rs` | Platform-gated clipboard reads (image first, then text). |
| `terminal.rs` | `TerminalGuard` (raw mode, alternate screen, RAII restore) and the Ctrl+C interrupt future. |
| `app/` | The state machine. `mod.rs` holds `App` and the live-request state; `action.rs` holds `Action` and the report types, `commands.rs` the slash-command table, `delegate.rs` the subagent run records and `/agents` handling, `input.rs` the composer buffer, `keys.rs` key routing, `turn.rs` the turn lifecycle, `options.rs` the `/set` handlers and settings commands, `providers.rs` provider connect/disconnect bookkeeping, `stream.rs` streaming events, `mentions.rs` the `@path` completion and attachment, `connect/` the `/provider connect` wizard (`state.rs` the stage machine, `keys.rs`/`text.rs`/`finish.rs` its handlers), plus `pickers.rs`, `palette.rs`, `images.rs`, `format.rs`, and `mode.rs`. |
| `ui/` | Rendering only. `mod.rs` holds the frame layout and `draw`; `style.rs` the palette roles, `blend`, glass surfaces and panel rims, `text.rs` width measurement and wrapping, `animate.rs` the breathing dot and shimmer, `backdrop.rs` the aurora wash, sky and their glyphs; `transcript.rs` the conversation, `landing.rs` the empty-session page and its wordmark hero, `composer.rs` the prompt field, and `header.rs`/`tabs.rs`/`progress.rs`/`footer.rs` one chrome row each; `turn.rs` the turn header and folded reasoning; `agents.rs` (the subagent sidebar, `/agents` picker, and run viewer), `pickers.rs`, `approval.rs`, `connect.rs`, and `help.rs` draw one panel each; `markdown/` renders Markdown (`mod.rs` blocks, `inline.rs` spans, `table.rs` tables). |
| `theme.rs` | The color system: thirteen built-in palettes, each defining `muted`, `dim`, `accent`, `accent2`, `error`, `added`, `removed`, `warning`, `text` and `code`. The active palette is an atomic index every draw call reads lock-free; `auto` instead blends nine local-hour keyframes on every read, and `daylight()` tells the backdrop how far into the day the clock has rolled. |
| `perf.rs` | The decoration governor: every drawn frame reports its cost, and `motion()` returns `Full`, `Calm` or `Still` as the average rises and falls. The draw code asks it before animating (the selection band, the glow rule, the sky's fall, the breathing status dot), and `App::ticker_wanted` stops asking the ticker for frames whose only job was motion. `YOPES_TRACE=1` prints the level with the frame timings. |
| `backend/` | HTTP client for OpenAI-compatible and Ollama endpoints: `mod.rs` (`Backend`, `StreamEvent`), `messages.rs` request bodies, `retry.rs` backoff, `sse.rs` stream parsing. |
| `config/` | CLI arguments (`cli.rs`), `Config` and the provider types (`mod.rs`), the saved-config JSON and persistence (`saved.rs`). |
| `credentials.rs` | Sealing and opening API keys (argon2 + chacha20poly1305). |
| `discord.rs` | Rich Presence: named-pipe IPC, handshake, `SET_ACTIVITY` on a worker thread, on by default through the shared application in `SHARED_CLIENT_ID`, inert after `/set discord off`. |
| `hooks.rs` | User hooks from `~/.yopes/hooks.json` (`PreToolUse`, `PostToolUse`, `Stop`), run through the shell runner with a timeout. |
| `usage.rs` | The machine-wide spend ledger in `~/.yopes/usage.json`, one row per local day carrying the models that spent it; `/stats` reads it for this month's bill, the totals, the 13-week heatmap and the per-model split. Prices come from the connection's catalog, then the built-in table in `models.rs`; a model neither prices is reported as unpriced, never as `$0.00`. |
| `image_api.rs` | `/generate`: an OpenAI-compatible `/images/generations` call (`/set image-endpoint` overrides the URL), base64 or URL replies, the provider's own reason on a refusal, and the `image-<stamp>.<ext>` name that never overwrites an earlier image. |
| `assets/` | The icon set (`icon-128`/`256`/`512`/`1024`, `icon.ico`), generated on a 16×16 pixel grid; `icon-512.png` is uploaded once to the shared Discord application as `yopes_logo`. |
| `model_api.rs` | Fetching model IDs from user-configured OpenAI-compatible endpoints. |
| `session.rs` | `Session`, `Message`, `ToolCall`, save/load, token estimation, compaction. |
| `diff.rs` | Line diffing, hunks, and side-by-side rows. |
| `skills.rs` | `SKILL.md` discovery, frontmatter parsing, slash expansion (`.yopes/skills/`, `.yopes/commands/`, and the Claude Code locations). |
| `tools/` | The tool surface: `definitions.rs` schemas, `policy.rs` approval rules and system prompt, `preview.rs` change previews, `mod.rs` registry and execution, `ignore.rs` the `.yopesignore` filter that `glob`, `grep`, `list_dir` and `multi_read` apply, one module per family (`files`, `search`, `shell`, `web`, `todo`, `computer`), and `custom.rs` the `.yopes/tools/*.json` tools that run a command template. `delegate` is dispatched by `main.rs`, which owns the backend the subagent streams through. |
| `update.rs` | `yopes update` self-update. |

## Data flow

```
terminal event ──► App::handle_key ──► Action
                                        │
                                   dispatch()  (main.rs)
                                        │
                        ┌───────────────┼───────────────┐
                        ▼               ▼               ▼
                   Backend::stream   tools::execute   model_api::fetch_models
                        │               │               │
                        ▼               ▼               ▼
                   StreamEvent      ToolEvent        model list
                        └───────────────┼───────────────┘
                                        ▼
                              App::on_stream_event
                              App::on_tool_result
                              App::on_catalog
                                        │
                                        ▼
                                     Action ──► dispatch() again
```

`App` never performs I/O. It returns an `Action`; `main` performs the work on a
task and feeds the result back through a channel. This keeps the UI thread free
and makes every state transition testable without a terminal.

## Redraw policy

Redrawing re-lays-out the whole transcript, so streaming text redraws at a fixed
cadence (`STREAM_REDRAW_MILLIS`) while user input and lifecycle events get an
immediate frame. See the loop in `main.rs`.

## Where to add things

- **A tool** — see [ADDING-A-TOOL.md](ADDING-A-TOOL.md).
- **A custom tool for one project** — a `.yopes/tools/<name>.json` file; no Rust and no rebuild (see [ADDING-A-TOOL.md](ADDING-A-TOOL.md#without-rust)).
- **A slash command** — add a `CommandSpec` to the palette table in
  `app/commands.rs`, then handle it in `App::handle_key`'s command branch in
  `app/keys.rs`.
- **A provider** — `ProviderKind` in `config/mod.rs`, then the request/parse
  branch in `backend/`.
- **A UI panel** — a `draw_*` function in the matching `ui/` module, called
  from `ui::draw` in `ui/mod.rs`. Rendering helpers shared between panels live
  in `ui/style.rs`, `ui/text.rs` and `ui/animate.rs`; submodules reach them
  through `use super::*`.

Both `app/`, `ui/`, `backend/`, `config/`, and `tools/` follow one rule:
shared types, constants, and imports stay in the folder's `mod.rs`, and each
submodule imports them with `use super::*`. New methods on `App` are
`pub(crate)`; free functions in a submodule are `pub(super)` unless nothing
outside that module calls them.

## Testing

Every module except `main.rs` and `ui/`'s drawing layer carries `#[cfg(test)]`
unit tests. `main.rs` is the event loop and is exercised by hand; the `ui/`
tests cover the pure helpers (wrapping, diff layout, frame widths).

CI runs `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` on
Linux and Windows. Agents must not compile on the host machine — see
[AGENTS.md](../AGENTS.md).
