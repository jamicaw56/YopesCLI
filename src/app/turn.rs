use super::*;
use chacha20poly1305::aead::{OsRng, rand_core::RngCore};

fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
}

/// Whether the context is due for compaction: certain past the window, and a
/// rising random chance above ~80% of it — about half the turns near 90%,
/// every turn at 100%. A deterministic threshold would compact on the exact
/// same turn every time; the roll spreads it out instead.
fn compaction_due(total: u64, window: u64) -> bool {
    if total >= window {
        return true;
    }
    let mut bytes = [0u8; 8];
    OsRng.fill_bytes(&mut bytes);
    compaction_chance(total, window, u64::from_le_bytes(bytes))
}

/// The chance decision with the roll pinned, so tests can check the ramp.
/// The chance rises linearly from 0 at `start` to 1 at the window itself.
fn compaction_chance(total: u64, window: u64, roll: u64) -> bool {
    let start = window / COMPACT_CHANCE_FRAC * (COMPACT_CHANCE_FRAC - 1);
    if total < start {
        return false;
    }
    let span = window.saturating_sub(start).max(1);
    let progress = total - start;
    roll / (u64::MAX / span) < progress
}

/// Whether a command can run while the model is still answering.
///
/// Commands that only read state or change a setting are safe: they do not
/// touch the turn in flight. The ones that would swap the session, the
/// provider or the conversation are not.
fn command_is_safe_while_streaming(prompt: &str) -> bool {
    let mut words = prompt.split_whitespace();
    let name = words.next().unwrap_or_default();
    // Only the rename half of `/session` touches nothing but the title; the
    // rest swaps, closes or opens what the turn is answering in.
    if name == "/session" {
        return words.next() == Some("rename");
    }
    // An immediate compaction is a request of its own; the rest of `/set`
    // only changes what the next request sends.
    if name == "/set" {
        let key = words.next().unwrap_or_default();
        let value = words.next().unwrap_or_default();
        return !key.eq_ignore_ascii_case("compact") || matches!(value, "on" | "off");
    }
    // `/settings` and the read-only commands change nothing about the turn.
    matches!(
        name,
        "/help"
            | "/agents"
            | "/skills"
            | "/tools"
            | "/mcp"
            | "/quit"
            | "/settings"
            | "/goal"
            | "/export"
            | "/copy"
            | "/stats"
            | "/generate"
            | "/timeline"
    )
}

/// What `/init` sends: a normal turn, so the usual approvals guard the write.
const INIT_PROMPT: &str = "Draft AGENTS.md for this workspace. First inspect it: build files, \
    README, CI config, any existing AGENTS.md or CLAUDE.md, and the source layout. Then write \
    AGENTS.md at the workspace root with the commands to build, test and lint, the code style \
    and conventions, a short map of the layout, and anything non-obvious. Improve an existing \
    file instead of replacing it. State only facts you verified in the files, and keep it under \
    60 lines. If you cannot write files, print the draft instead.";

/// The largest transcript `/export` puts on the clipboard: the Windows clipboard
/// write rides a command line capped near 32k characters, and base64 grows the
/// text by a third. Anything bigger is saved to a file instead.
const EXPORT_CLIPBOARD_BYTES: usize = 20_000;

fn normalize_endpoint_url(url: &str) -> (String, &str) {
    let url = url.trim().trim_end_matches('/');
    if let Some((scheme, rest)) = url.split_once("://") {
        if let Some((host, path)) = rest.split_once('/') {
            (
                format!(
                    "{}://{}",
                    scheme.to_ascii_lowercase(),
                    host.to_ascii_lowercase()
                ),
                path,
            )
        } else {
            (
                format!(
                    "{}://{}",
                    scheme.to_ascii_lowercase(),
                    rest.to_ascii_lowercase()
                ),
                "",
            )
        }
    } else {
        (url.to_ascii_lowercase(), "")
    }
}

fn endpoints_match(a: &str, b: &str) -> bool {
    normalize_endpoint_url(a) == normalize_endpoint_url(b)
}

impl App {
    pub(crate) fn scroll_up(&mut self, amount: usize) {
        self.follow_tail = false;
        self.scroll = self.scroll.saturating_sub(amount);
    }

    pub(crate) fn scroll_down(&mut self, amount: usize) {
        self.scroll = self.scroll.saturating_add(amount);
    }

    /// Whether the transcript is scrolled away from the newest output. The
    /// footer says so and offers the way back, so a reader who scrolled up to
    /// check something knows that a reply did land while they read.
    pub(crate) fn scrolled_back(&self) -> bool {
        !self.follow_tail && self.hidden_below > 0
    }

    /// `Ctrl+End`: back to the newest output, and follow it from here on.
    pub(crate) fn jump_to_tail(&mut self) {
        self.follow_tail = true;
        self.scroll = usize::MAX;
        self.hidden_below = 0;
    }

    /// Whether the reply in flight is still thinking: reasoning has arrived and
    /// no answer token has, so its CoT is what the stream is producing.
    pub(crate) fn streaming_reasoning(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.compacting.is_none() && active.reasoning_start.is_some())
    }

    pub(crate) fn submit(&mut self) -> Action {
        let steering = self.is_streaming();
        // A pending approval still owns the keyboard; a running tool does not.
        if self.approval.is_some() {
            self.info("Approve or deny the pending tool first.");
            return Action::None;
        }
        let tool_busy = self.running_tool.is_some()
            || !self.pending_tools.is_empty()
            // Parallel subagents keep the turn waiting: a message sent while
            // they run queues for the post-tool continuation instead of
            // starting an overlapping turn their results would land inside.
            || !self.running_delegates.is_empty();
        if steering
            && self
                .active
                .as_ref()
                .is_some_and(|active| active.compacting.is_some())
        {
            self.info("Wait for compaction to finish.");
            return Action::None;
        }
        let mut value = self.input.take();
        self.reset_palette();
        let prompt = value.trim().to_owned();
        if prompt.is_empty() && self.attachments.is_empty() {
            return Action::None;
        }
        if prompt.starts_with('!') {
            let cmd = prompt.trim_start_matches('!').trim();
            if cmd.is_empty() {
                self.info("Usage: !<command>");
                return Action::None;
            }
            if tool_busy {
                self.input.set(prompt);
                self.info("Finish or stop the tool before running that command.");
                return Action::None;
            }
            if steering {
                self.stop_streaming();
            }
            return self.run_user_command(cmd);
        }
        if prompt.starts_with('/') {
            // Builtins never lose their name to a skill of the same spelling.
            if COMMANDS
                .iter()
                .any(|command| prompt.split_whitespace().next() == Some(command.name))
            {
                // A command that only reads or changes a setting is safe to
                // run while the model is answering or a tool is running; the
                // ones that would disturb the turn are not.
                if tool_busy && !command_is_safe_while_streaming(&prompt) {
                    self.input.set(prompt);
                    self.info("Finish or stop the tool before running that command.");
                    return Action::None;
                }
                if steering && !command_is_safe_while_streaming(&prompt) {
                    self.stop_streaming();
                }
                return self.command(&prompt);
            }
            let expanded = skills::expand(&prompt, self.working_dir());
            match expanded {
                // A skill invocation becomes a normal turn that carries the
                // skill body, so it works with tools off too.
                Some(expanded) => value = expanded,
                None => {
                    if tool_busy && !command_is_safe_while_streaming(&prompt) {
                        self.input.set(prompt);
                        self.info("Finish or stop the tool before running that command.");
                        return Action::None;
                    }
                    if steering && !command_is_safe_while_streaming(&prompt) {
                        self.stop_streaming();
                    }
                    return self.command(&prompt);
                }
            }
        }
        if !self.backend.is_configured() {
            self.input.set(value);
            self.error("No provider connected. Run /provider connect to get started.");
            return Action::None;
        }
        if self.backend.model().trim().is_empty() {
            self.input.set(value);
            self.error(
                "No model selected. Run /provider models or /provider connect to choose a model.",
            );
            return Action::None;
        }
        if self.backend.base_url().trim().is_empty() {
            self.input.set(value);
            self.error(
                "No endpoint URL configured. Run /provider connect to configure this provider.",
            );
            return Action::None;
        }
        if self.backend.auth().requires_token() && self.backend.api_key().is_none() {
            self.input.set(value);
            self.error(
                "No API key configured for this provider. Run /provider connect to enter a key.",
            );
            return Action::None;
        }

        self.notice = None;
        // A new user turn starts with a fresh stream-resume budget and a
        // fresh continuation budget.
        self.resume_attempts = 0;
        self.continue_attempts = 0;
        self.send_pulse = Some(self.spinner);
        self.session.update_title(&prompt);
        self.prompt_started = Some(Instant::now());
        // A message the user sent is the one thing that snaps the transcript
        // back to the tail: streaming events, tool calls and results no longer
        // yank a scrolled-up view (see `follow_tail`).
        self.follow_tail = true;
        // Swap `[Image N]` placeholders back to their real paths: the model
        // and the transcript see the path, the composer never did.
        value = self.resolve_image_placeholders(value);
        // `@path` mentions carry the file itself: one round trip saved per
        // mentioned file, and what was attached is named in the transcript.
        let (expanded, attached) = mentions::expand(&value, &self.working_dir);
        if !attached.is_empty() {
            value = expanded;
            self.info(format!("Attached: {}", attached.join(", ")));
        }
        // Tool calls the model already asked for keep their place: their
        // results must follow the assistant turn that asked for them, so a
        // message typed now queues for the continuation instead of landing
        // between the tool calls and their results. A steer is a message like
        // any other — it must not throw away a write the user is waiting on,
        // which is what discarding the pending calls did.
        if !self.running_delegates.is_empty() || (steering && !self.pending_tools.is_empty()) {
            let images = std::mem::take(&mut self.attachments);
            self.queued_message = match self.queued_message.take() {
                Some(existing) => Some(format!("{existing}\n\n{value}")),
                None => Some(value),
            };
            self.queued_images.extend(images);
            self.info(if self.running_delegates.is_empty() {
                "Queued — it sends when the running tools finish."
            } else {
                "Queued — it sends when the running agents finish."
            });
            return Action::None;
        }
        // A reply still thinking is not interrupted: cutting the stream mid-reasoning
        // throws away the thinking the answer was being built on, so the steer waits
        // for the model to finish and starts the next turn with it.
        if steering && self.streaming_reasoning() {
            let images = std::mem::take(&mut self.attachments);
            self.queued_message = match self.queued_message.take() {
                Some(existing) => Some(format!("{existing}\n\n{value}")),
                None => Some(value),
            };
            self.queued_images.extend(images);
            self.info("Queued — it sends when the model finishes thinking.");
            return Action::None;
        }
        if steering {
            // Nothing the model asked for is waiting, so a steer still
            // interrupts: drop the blank reply the interrupted request left
            // behind, then fold the steer into the conversation and restart
            // the turn.
            self.remove_empty_response();
            // Several steers before the model answered read as one message
            // block, not one bubble per line.
            if let Some(last) = self
                .session
                .messages
                .last_mut()
                .filter(|message| message.role == Role::User)
            {
                if !last.content.trim().is_empty() && !value.trim().is_empty() {
                    last.content.push_str("\n\n");
                }
                last.content.push_str(&value);
                last.images.extend(std::mem::take(&mut self.attachments));
                return self.begin_turn();
            }
        }
        // Reports parked while the tab was busy come before the new message.
        if !steering && !tool_busy {
            self.flush_parked_messages();
        }
        let mut message = Message::new(Role::User, value);
        message.images = std::mem::take(&mut self.attachments);
        self.session.messages.push(message);
        // Chat during a tool run queues the message: the post-tool
        // continuation sends it together with the tool result.
        if tool_busy {
            self.save_session();
            return Action::None;
        }
        self.begin_turn()
    }

    /// Start the next turn: the context load decides whether older turns are
    /// summarized first, then the real request is sent.
    pub(crate) fn begin_turn(&mut self) -> Action {
        self.begin_turn_after_compaction(0)
    }

    /// The turn, with `attempts` compaction rounds already behind it. A
    /// compaction retry rolls again here, and the cap keeps a provider that
    /// answers empty (or a summary that never shrinks the load) from looping
    /// the turn forever.
    pub(crate) fn begin_turn_after_compaction(&mut self, attempts: u32) -> Action {
        let total = Session::estimate_tokens(&self.session.messages);
        let window = self
            .model_context_window()
            .unwrap_or(DEFAULT_CONTEXT_WINDOW);
        let keep = window / COMPACTION_KEEP_FRAC;
        if self.auto_compact && attempts < MAX_COMPACTION_ATTEMPTS {
            if let Some(split) = self.session.compaction_split(keep) {
                if split > 0 && compaction_due(total, window) {
                    return self.begin_compaction(split, attempts);
                }
            }
        }
        let messages = self.session.messages.clone();
        self.begin_request(messages, None)
    }

    /// Summarize everything before `split`, then continue with the turn.
    pub(crate) fn begin_compaction(&mut self, split: usize, attempts: u32) -> Action {
        let mut messages = self.session.messages[..split].to_vec();
        messages.push(Message::new(
            Role::User,
            "Summarize the conversation above for an assistant taking over: what the user wants, decisions made, files changed, and anything still unfinished. Reply with the summary only.",
        ));
        self.begin_request(
            messages,
            Some(Compaction {
                split,
                text: String::new(),
                attempts,
            }),
        )
    }

    pub(crate) fn begin_request(
        &mut self,
        messages: Vec<Message>,
        compacting: Option<Compaction>,
    ) -> Action {
        // A compaction request streams into its own buffer, not the transcript,
        // so no reply placeholder is pushed.
        if compacting.is_none() {
            self.session
                .messages
                .push(Message::new(Role::Assistant, ""));
        }
        self.next_request_id = self.next_request_id.wrapping_add(1);
        let request_id = self.next_request_id;
        let prompt = self.mode.prompt(self.tools_mode);
        // The system note: the mode's instruction, then the delegation
        // ledger. The ledger is rebuilt here from the session's records, so
        // every request carries the true state of every delegated run, even
        // after compaction dropped the messages that mentioned them. A chat
        // turn leaves the ledger out: it is tool state, and chat has none.
        let mut notes: Vec<String> = Vec::new();
        // The goal rides first: it outranks the mode and the ledger.
        if let Some(goal) = self.session.goal.as_deref() {
            notes.push(format!(
                "GOAL — the user's objective for this session, to be achieved no matter what. Do not stop early, do not hand it back as a question, and do not call it done until you have checked the result:\n{goal}"
            ));
        }
        if let Some(instruction) = self.mode.instruction(self.tools_mode) {
            notes.push(instruction.to_owned());
        }
        if !prompt.chat()
            && let Some(ledger) = self.delegate_ledger_note()
        {
            notes.push(ledger);
        }
        let mode_note = (!notes.is_empty()).then(|| {
            notes.join(
                "

",
            )
        });
        let prompt_chars = tools::system_prompt(prompt, self.working_dir())
            .chars()
            .count()
            + self
                .backend
                .system_prompt()
                .map_or(0, |prompt| prompt.chars().count() + 2)
            + mode_note
                .as_ref()
                .map_or(0, |note| note.chars().count() + 2)
            + messages
                .iter()
                .map(|message| {
                    message.content.chars().count()
                        + message.tool_calls.as_ref().map_or(0, |calls| {
                            calls
                                .iter()
                                .map(|call| {
                                    call.function.name.chars().count()
                                        + call.function.arguments.chars().count()
                                })
                                .sum::<usize>()
                        })
                })
                .sum::<usize>();
        self.active = Some(ActiveRequest {
            id: request_id,
            started: Instant::now(),
            prompt_tokens: prompt_chars as u64 / 4,
            usage: None,
            tool_progress: None,
            reasoning_start: None,
            ttft_ms: None,
            recovered: false,
            compacting,
        });
        // The request is in flight now: the saved file says so until the turn
        // chain finishes, which is what makes `yopes --resume` continue it.
        self.session.interrupted = true;
        self.save_session();
        Action::Start {
            request_id,
            messages,
            prompt,
            mode_note,
        }
    }

    /// Name the session by hand: the title the header tab, the tab strip and
    /// `/sessions` show. A manual name also stops the auto-namer from
    /// replacing it after the first reply.
    pub(crate) fn rename_session(&mut self, title: &str) {
        let title: String = title.trim().chars().take(48).collect();
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        self.session.title = title.to_owned();
        self.session.auto_named = true;
        self.save_session();
        self.info(format!("Session renamed to {title}"));
    }

    pub(crate) fn command(&mut self, command: &str) -> Action {
        let mut parts = command.split_whitespace();
        match parts.next().unwrap_or_default() {
            "/help" => self.show_help = true,
            "/new" => self.new_session(),
            "/session" => match parts
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "" | "list" => self.open_session_picker(),
                "search" | "find" => {
                    let query = parts.collect::<Vec<_>>().join(" ");
                    self.open_session_search(&query);
                }
                "new" => self.new_session(),
                "tab" => self.open_tab(),
                "close" => self.close_tab(),
                "next" => self.cycle_tab(1),
                "prev" | "previous" => self.cycle_tab(-1),
                "rename" => {
                    let title = parts.collect::<Vec<_>>().join(" ");
                    if title.trim().is_empty() {
                        let current = self.session.title.clone();
                        self.info(format!("Session: {current} · /session rename <title>"));
                    } else {
                        self.rename_session(&title);
                    }
                }
                other => match other.parse::<usize>() {
                    Ok(index) if index >= 1 => self.select_tab(index - 1),
                    _ => self.error(
                        "Usage: /session list|search <words>|new|tab|rename <title>|close|next|prev|1-9",
                    ),
                },
            },
            "/provider" => match parts
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "" | "connect" => return self.begin_connect(),
                "disconnect" => {
                    let target = parts.collect::<Vec<_>>().join(" ");
                    if target.is_empty() {
                        let active_endpoint = self.backend.base_url().to_owned();
                        if active_endpoint.is_empty()
                            || self.backend.provider_kind() == ProviderKind::Unconfigured
                        {
                            self.info("No provider currently connected.");
                        } else {
                            self.disconnect_endpoint(&active_endpoint);
                        }
                    } else {
                        self.disconnect_named_provider(&target);
                    }
                }
                "models" => self.switch_model(&parts.collect::<Vec<_>>().join(" ")),
                _ => self.error("Usage: /provider connect|disconnect [name]|models [name]"),
            },
            "/models" => self.switch_model(&parts.collect::<Vec<_>>().join(" ")),
            "/run" => {
                let cmd = parts.collect::<Vec<_>>().join(" ");
                if cmd.is_empty() {
                    self.info("Usage: /run <command>");
                } else {
                    return self.run_user_command(&cmd);
                }
            }
            "/cd" => {
                let path = parts.collect::<Vec<_>>().join(" ");
                self.change_directory(&path);
            }
            "/set" => {
                let key = parts.next().unwrap_or_default().to_ascii_lowercase();
                let value = parts.collect::<Vec<_>>().join(" ");
                match key.as_str() {
                    "tools" | "permission" | "permissions" => self.set_tools_mode(&value),
                    "theme" => self.set_theme(&value),
                    "border" | "frame" => self.set_border(&value),
                    "motion" | "animation" => self.set_motion(&value),
                    "weather" => self.set_weather(&value),
                    "system" | "prompt" => self.set_custom_system_prompt(&value),
                    "effort" | "reasoning" => self.set_effort(&value),
                    "compact" => return self.set_compact(&value),
                    "discord" => self.set_discord(&value),
                    "music" => self.set_music(&value),
                    "image-endpoint" | "image" | "images" => self.set_image_endpoint(&value),
                    "chat-endpoint" | "chat" => self.set_chat_endpoint(&value),
                    "http2" => self.set_http2(&value),
                    "proxy" => self.set_proxy(&value),
                    "ca" | "cert" | "ca-bundle" => self.set_custom_ca(&value),
                    "header" | "headers" => self.set_header(&value),
                    "" => self.show_settings(),
                    other => self.error(format!("Unknown setting `{other}` · /set {SET_KEYS}")),
                }
            }
            "/settings" => self.open_settings(),
            "/music" => {
                let args = parts.collect::<Vec<_>>().join(" ");
                self.handle_music_command(&args);
            }
            "/stats" => self.open_stats(),
            "/generate" => {
                let prompt = parts.collect::<Vec<_>>().join(" ");
                return self.generate_image(&prompt);
            }
            "/agents" => self.open_agents_picker(),
            "/skills" => self.show_skills(),
            "/tools" => self.info(tools::custom_tools_summary()),
            "/mcp" => match parts
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "" | "list" => self.info(crate::mcp::summary()),
                "reload" => {
                    // Reloading restarts every server off this thread, so the
                    // answer is immediate and the landing page follows along.
                    if crate::mcp::reload() {
                        self.info("Reloading MCP servers…");
                    } else {
                        self.info("MCP servers are already loading.");
                    }
                }
                other => self.error(format!("Usage: /mcp [list|reload], not `{other}`")),
            },
            "/revert" => self.open_revert_picker(),
            "/timeline" => self.open_timeline_picker(),
            "/goal" => {
                let goal = parts.collect::<Vec<_>>().join(" ");
                self.set_goal(&goal);
            }
            "/compact" => return self.set_compact("now"),
            "/copy" => return self.copy_reply(parts.next().unwrap_or_default()),
            "/export" => return self.export_session(&parts.collect::<Vec<_>>().join(" ")),
            "/fork" => self.fork_session(),
            "/init" => {
                // A normal turn: the input path runs the provider checks and
                // the tool approvals like any message the user typed.
                self.input.set(INIT_PROMPT);
                return self.submit();
            }
            "/quit" => {
                self.should_quit = true;
                return Action::Quit;
            }
            unknown => self.error(format!(
                "Unknown command `{unknown}`. Type / to see commands."
            )),
        }
        Action::None
    }

    /// `/models [name]` and `/provider models [name]`: open the picker, or
    /// switch to the named model.
    fn switch_model(&mut self, model: &str) {
        let model = model.trim();
        if model.is_empty() {
            self.open_model_picker();
        } else {
            self.backend.set_model(model.to_owned());
            self.persist_model(model);
            self.info(format!("Model changed to {model}"));
        }
    }

    /// `/copy [n]`: the newest assistant reply, or the nth one back, as the
    /// plain text that was written — no Markdown chrome from the transcript.
    fn copy_reply(&mut self, argument: &str) -> Action {
        let back = match argument.trim() {
            "" => 1,
            other => match other.parse::<usize>() {
                Ok(value) if value >= 1 => value,
                _ => {
                    self.error("Usage: /copy [n] · n counts back from the newest reply");
                    return Action::None;
                }
            },
        };
        let replies: Vec<&Message> = self
            .session
            .messages
            .iter()
            .filter(|message| message.role == Role::Assistant && !message.content.trim().is_empty())
            .collect();
        let Some(reply) = replies
            .len()
            .checked_sub(back)
            .and_then(|at| replies.get(at))
        else {
            if replies.is_empty() {
                self.info("No replies to copy yet.");
            } else {
                self.error(format!(
                    "Only {} repl{} in this session · /copy {} copies the newest",
                    replies.len(),
                    if replies.len() == 1 { "y" } else { "ies" },
                    replies.len()
                ));
            }
            return Action::None;
        };
        let text = reply.content.trim().to_owned();
        self.info(format!(
            "Reply copied ({} lines, {} characters){}",
            text.lines().count(),
            text.chars().count(),
            if back == 1 {
                String::new()
            } else {
                format!(" · {back} back")
            }
        ));
        Action::CopyClipboard(text)
    }

    /// `/export [file]`: the transcript as Markdown. With no file it goes to
    /// the clipboard, so it pastes into another session; a transcript too big
    /// for the clipboard, or a named file, is written to disk instead (never
    /// over an existing file), and `@file` attaches it elsewhere.
    fn export_session(&mut self, file: &str) -> Action {
        if self.session.messages.is_empty() {
            self.info("Nothing to export yet.");
            return Action::None;
        }
        let markdown = self.session.to_markdown();
        let file = file.trim();
        if file.is_empty() && markdown.len() <= EXPORT_CLIPBOARD_BYTES {
            self.info(format!(
                "Transcript copied as Markdown ({} lines) · paste it into another session",
                markdown.lines().count()
            ));
            return Action::CopyClipboard(markdown);
        }
        let path = if file.is_empty() {
            crate::temp::temp_root().join(format!("yopes-export-{}.md", self.session.id))
        } else {
            self.working_dir.join(file)
        };
        if path.exists() {
            self.error(format!(
                "{} already exists; pick a new name.",
                path.display()
            ));
            return Action::None;
        }
        match fs::write(&path, &markdown) {
            Ok(()) if file.is_empty() => self.info(format!(
                "Transcript is too big for the clipboard: saved to {} · attach it with @{}",
                path.display(),
                path.display()
            )),
            Ok(()) => self.info(format!("Transcript saved to {}", path.display())),
            Err(error) => self.error(format!("Could not write {}: {error}", path.display())),
        }
        Action::None
    }

    /// `/fork`: copy this conversation into a new tab, to try another
    /// direction without losing this one.
    fn fork_session(&mut self) {
        if self.is_busy() {
            self.info("Finish the current turn before forking.");
            return;
        }
        if self.session.messages.is_empty() {
            self.info("Nothing to fork yet.");
            return;
        }
        let fork = self.session.fork();
        let (tools_mode, mode) = (self.tools_mode, self.mode);
        let tabs = self.tab_count();
        self.open_tab();
        if self.tab_count() == tabs {
            // The tab limit refused; open_tab already said so.
            return;
        }
        self.session = fork;
        self.tools_mode = tools_mode;
        self.mode = mode;
        self.save_session();
        self.info(format!(
            "Forked into tab {} · the original stays in tab {}",
            self.tab_index() + 1,
            tabs
        ));
    }

    /// The goal's progress for the footer: `goal 3/7 · 43%`, or plain `goal`
    /// while the checklist is empty. The checklist is the only measure, so no
    /// number is invented when the model never wrote one.
    pub(crate) fn goal_progress_label(&self) -> Option<String> {
        self.session.goal.as_ref()?;
        let total = self.session.tasks.len();
        if total == 0 {
            return Some("goal".to_owned());
        }
        let done = self.session.tasks.iter().filter(|task| task.done).count();
        let percent = done * 100 / total;
        Some(format!("goal {done}/{total} · {percent}%"))
    }

    /// `/goal`: the objective the model is told to reach, carried in every
    /// request's system note so compaction cannot drop it. `/goal clear` drops
    /// it; `clear`, `off` and `none` are reserved words, not goals.
    fn set_goal(&mut self, goal: &str) {
        let goal = goal.trim();
        let lowered = goal.to_ascii_lowercase();
        if goal.is_empty() {
            match self.session.goal.clone() {
                Some(current) => self.info(format!("Goal: {current} · /goal clear to drop it")),
                None => self.info("Usage: /goal <what the model must achieve>"),
            }
        } else if matches!(lowered.as_str(), "clear" | "off" | "none") {
            if self.session.goal.take().is_some() {
                self.save_session();
                self.info("Goal cleared.");
            } else {
                self.info("No goal set.");
            }
        } else {
            self.session.goal = Some(goal.to_owned());
            self.save_session();
            self.info("Goal set: it rides in every request until /goal clear.");
        }
    }

    /// `/set` with no key: every setting and its current value on one line,
    /// so the keys are discoverable without a manual.
    fn show_settings(&mut self) {
        let effort = self
            .backend
            .reasoning_effort()
            .unwrap_or("default")
            .to_owned();
        let system = self.backend.system_prompt().map_or_else(
            || "none".to_owned(),
            |prompt| prompt.chars().take(40).collect::<String>(),
        );
        let auto_compact = if self.auto_compact { "on" } else { "off" };
        let diff = if self.diff_sides {
            "side-by-side"
        } else {
            "unified"
        };
        let message = format!(
            "Settings · tools {} · mode {} · theme {} · effort {effort} · \
             auto compact {auto_compact} · diff {diff} · system {system} · image {} · chat {} · /set {SET_KEYS}",
            self.tools_mode.label(),
            self.mode.label(),
            crate::theme::current_name(),
            self.backend.image_url().unwrap_or("provider default"),
            self.backend.chat_url().unwrap_or("provider default"),
        );
        self.info(message);
    }

    /// `/set tools <mode>`: the permission mode Shift+Tab cycles.
    pub(crate) fn set_tools_mode(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Tools: {} — {} · /set tools on|yolo|ask|off|dangerous",
                self.tools_mode.label(),
                self.tools_mode.detail()
            ));
            return;
        }
        let Some(mode) = ToolsMode::parse(&value) else {
            self.error("Usage: /set tools on|yolo|ask|off|dangerous");
            return;
        };
        self.tools_mode = mode;
        self.persist_permission();
        let suffix = if mode.advertised()
            && !matches!(
                self.backend.provider_kind(),
                ProviderKind::OpenAi
                    | ProviderKind::Custom
                    | ProviderKind::Anthropic
                    | ProviderKind::Gemini
            ) {
            " · tools require an OpenAI, Anthropic, or Gemini provider"
        } else {
            ""
        };
        self.info(format!(
            "Tools: {} — {}{suffix}",
            mode.label(),
            mode.detail()
        ));
        if mode == ToolsMode::Dangerous {
            // Approval is off for everything, so name what that means before
            // the first automated click or command lands.
            self.info(
                "Dangerous: no tool asks for approval, computer_use included. \
                 /set tools on restores the prompts; Shift+Tab leaves this mode.",
            );
        }
    }

    /// `/set theme [name]`: the color theme, saved to the config.
    pub(crate) fn set_theme(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Theme: {} · /set theme <name> · {}",
                crate::theme::current_name(),
                crate::theme::names()
            ));
        } else if crate::theme::set(&value) {
            if let Err(error) = config::save_theme(&self.config_path, &value) {
                self.error(format!("Could not save the theme: {error:#}"));
            }
            // The forecast is only fetched while `auto` is the theme.
            crate::weather::follow(
                config::load_weather(&self.config_path).as_ref(),
                crate::theme::current_name() == "auto",
            );
            self.info(format!("Theme: {}", crate::theme::current_name()));
        } else {
            self.error(format!("Usage: /set theme <{}>", crate::theme::names()));
        }
    }

    /// `/set border [rounded|square|double|thick]`: the shape every panel's
    /// frame is drawn with.
    pub(crate) fn set_border(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Frame style: {} · /set border <{}>",
                crate::theme::border_name(),
                crate::theme::BORDER_NAMES.join(" · ")
            ));
            return;
        }
        if !crate::theme::set_border(&value) {
            self.error(format!(
                "Usage: /set border <{}>, not `{value}`",
                crate::theme::BORDER_NAMES.join(" · ")
            ));
            return;
        }
        if let Err(error) = config::save_border(&self.config_path, crate::theme::border_name()) {
            self.error(format!("Could not save the frame style: {error:#}"));
            return;
        }
        self.info(format!("Frame style: {}", crate::theme::border_name()));
    }

    /// `/set motion [auto|full|calm|still]`: how much of a frame may move. The
    /// frame-cost governor picks on its own under `auto`.
    pub(crate) fn set_motion(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Animation: {} · /set motion <{}>",
                crate::perf::pin_name(),
                crate::perf::motion_choices().join(" · ")
            ));
            return;
        }
        if !crate::perf::pin_by_name(&value) {
            self.error(format!(
                "Usage: /set motion <{}>, not `{value}`",
                crate::perf::motion_choices().join(" · ")
            ));
            return;
        }
        if let Err(error) = config::save_motion(&self.config_path, crate::perf::pin_name()) {
            self.error(format!("Could not save the animation level: {error:#}"));
            return;
        }
        self.info(format!(
            "Animation: {} · auto lets the frame cost decide",
            crate::perf::pin_name()
        ));
    }

    /// `/set http2 [on|off]`: whether provider clients may speak HTTP/2.
    pub(crate) fn set_http2(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        let on = match value.as_str() {
            "" => {
                self.info(format!(
                    "HTTP/2: {} · /set http2 on|off",
                    if config::load_network(&self.config_path).http2 {
                        "on"
                    } else {
                        "off"
                    }
                ));
                return;
            }
            "on" | "true" | "yes" => true,
            "off" | "false" | "no" => false,
            other => {
                self.error(format!("Usage: /set http2 on|off, not `{other}`"));
                return;
            }
        };
        if let Err(error) = config::save_http2(&self.config_path, on) {
            self.error(format!("Could not save HTTP/2: {error:#}"));
            return;
        }
        self.reload_network();
        self.info(format!(
            "HTTP/2: {} — clients rebuilt",
            if on { "on" } else { "off, HTTP/1.1" }
        ));
    }

    /// `/set proxy <url|off>`: a proxy for every outbound client. `off` hands
    /// the choice back to the environment's own `HTTPS_PROXY`.
    pub(crate) fn set_proxy(&mut self, value: &str) {
        let value = value.trim();
        let from_env = value.is_empty()
            || value.eq_ignore_ascii_case("off")
            || value.eq_ignore_ascii_case("env");
        if !from_env
            && !(value.starts_with("http://")
                || value.starts_with("https://")
                || value.starts_with("socks5://"))
        {
            self.error("Usage: /set proxy <http://host:port|off>");
            return;
        }
        let saved = if from_env {
            None
        } else {
            Some(value.to_owned())
        };
        if let Err(error) = config::save_proxy(&self.config_path, saved.clone()) {
            self.error(format!("Could not save the proxy: {error:#}"));
            return;
        }
        self.reload_network();
        match saved {
            Some(proxy) => self.info(format!("Proxy: {proxy} — clients rebuilt")),
            None => {
                self.info("Proxy: environment · HTTPS_PROXY / ALL_PROXY / NO_PROXY are honored")
            }
        }
    }

    /// `/set ca <path|off>`: an extra root certificate bundle for a gateway
    /// that re-signs TLS.
    pub(crate) fn set_custom_ca(&mut self, value: &str) {
        let value = value.trim();
        let cleared = value.is_empty() || value.eq_ignore_ascii_case("off");
        let saved = if cleared {
            None
        } else {
            Some(value.to_owned())
        };
        if let Some(path) = &saved
            && !std::path::Path::new(path).is_file()
        {
            self.error(format!("No certificate bundle at {path}"));
            return;
        }
        if let Err(error) = config::save_ca_bundle(&self.config_path, saved.clone()) {
            self.error(format!("Could not save the certificate bundle: {error:#}"));
            return;
        }
        self.reload_network();
        match (saved, crate::net::warning()) {
            (Some(path), None) => self.info(format!("Extra roots: {path}")),
            (Some(_), Some(warning)) => self.error(warning),
            (None, _) => self.info("Extra roots: off — the system trust store only"),
        }
    }

    /// `/set header <Name: Value>`: one extra header on every provider
    /// request. `Name off` removes it, `off` clears them all.
    pub(crate) fn set_header(&mut self, value: &str) {
        let value = value.trim();
        let mut headers = config::load_network(&self.config_path).headers;
        if value.is_empty() {
            self.info(format!(
                "Extra headers: {} · /set header Name: Value · /set header Name off · /set header off",
                if headers.is_empty() {
                    "none".to_owned()
                } else {
                    headers.keys().cloned().collect::<Vec<_>>().join(", ")
                }
            ));
            return;
        }
        if value.eq_ignore_ascii_case("off") {
            if let Err(error) = config::clear_headers(&self.config_path) {
                self.error(format!("Could not clear the headers: {error:#}"));
                return;
            }
            self.reload_network();
            self.info("Extra headers: none");
            return;
        }
        // "Name off" removes one; "Name: Value" sets one.
        if let Some(name) = value
            .strip_suffix(" off")
            .or_else(|| value.strip_suffix(" OFF"))
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            headers.remove(name);
            if let Err(error) = config::save_headers(&self.config_path, &headers) {
                self.error(format!("Could not save the headers: {error:#}"));
                return;
            }
            self.reload_network();
            self.info(format!("Removed header {name}"));
            return;
        }
        let Some((name, header)) = value.split_once(':') else {
            self.error("Usage: /set header Name: Value");
            return;
        };
        let (name, header) = (name.trim(), header.trim());
        if name.is_empty() || header.is_empty() {
            self.error("Usage: /set header Name: Value");
            return;
        }
        if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err()
            || reqwest::header::HeaderValue::from_str(header).is_err()
        {
            self.error(format!("`{name}: {header}` is not a valid HTTP header"));
            return;
        }
        headers.insert(name.to_owned(), header.to_owned());
        if let Err(error) = config::save_headers(&self.config_path, &headers) {
            self.error(format!("Could not save the headers: {error:#}"));
            return;
        }
        self.reload_network();
        self.info(format!("Header set: {name} · {} in total", headers.len()));
    }

    /// Re-read the network settings and hand the provider a fresh client, so a
    /// `/set` takes effect on the next request instead of the next run.
    fn reload_network(&mut self) {
        let network = config::load_network(&self.config_path);
        crate::net::configure(
            network.http2,
            network.proxy.clone(),
            network.ca_bundle.clone(),
            &network.headers,
        );
        if let Err(error) = self.backend.reload_client() {
            self.error(format!("Could not rebuild the HTTP client: {error:#}"));
        }
        if let Some(warning) = crate::net::warning() {
            self.error(warning);
        }
    }

    /// `/set weather [city|off]`: opt in to weather in theme `auto`. The saved
    /// coordinates are the only thing sent to Open-Meteo, and only while
    /// `auto` is the theme.
    pub(crate) fn set_weather(&mut self, value: &str) {
        let value = value.trim();
        let auto = crate::theme::current_name() == "auto";
        let hint = if auto {
            ""
        } else {
            " · shows under /set theme auto"
        };
        if value.is_empty() {
            match config::load_weather(&self.config_path) {
                Some(place) => self.info(format!(
                    "Weather: {} · {} · /set weather off{hint}",
                    place.name,
                    crate::weather::current().label()
                )),
                None => self.info("Weather: off · /set weather <city> to follow the forecast"),
            }
        } else if matches!(value.to_ascii_lowercase().as_str(), "off" | "none") {
            if let Err(error) = config::save_weather(&self.config_path, None) {
                self.error(format!("Could not save the weather: {error:#}"));
            }
            crate::weather::stop();
            self.info("Weather: off");
        } else {
            match crate::weather::locate(value) {
                Ok(place) => {
                    if let Err(error) = config::save_weather(&self.config_path, Some(place.clone()))
                    {
                        self.error(format!("Could not save the weather: {error:#}"));
                    }
                    crate::weather::follow(Some(&place), auto);
                    self.info(format!("Weather: {}{hint}", place.name));
                }
                Err(error) => self.error(format!("Weather: {error:#} · /set weather <city>")),
            }
        }
    }

    /// `/set system [text]`: the custom system prompt, or `off` to clear it.
    pub(crate) fn set_custom_system_prompt(&mut self, value: &str) {
        let value = value.trim().to_owned();
        let current = self.backend.system_prompt().map(str::to_owned);
        if value.is_empty() {
            if let Some(current) = current {
                self.info(format!("Custom system prompt: {current}"));
            } else {
                self.info(
                    "No custom system prompt · /set system <text> to set one, \
                     /set system off to remove it",
                );
            }
        } else if matches!(value.as_str(), "off" | "clear" | "none") {
            self.backend.set_system_prompt(None);
            self.persist_system_prompt(None);
            self.info("Custom system prompt removed");
        } else {
            self.backend.set_system_prompt(Some(value.clone()));
            self.persist_system_prompt(Some(value));
            self.info("Custom system prompt set");
        }
    }

    /// `/set discord [on|off|<application id>]`: Rich Presence, on out of the
    /// box through the shared application in `discord::SHARED_CLIENT_ID`, so
    /// nobody uploads an asset. `off` saves the switch as off; an id points the
    /// card at the user's own application instead.
    pub(crate) fn set_discord(&mut self, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            match &self.discord_client_id {
                Some(id) => self.info(format!(
                    "Discord presence: on · {} {id} · /set discord off to stop",
                    Self::discord_application_kind(id)
                )),
                None => self.info("Discord presence: off · /set discord on to show the card again"),
            }
            return;
        }
        if matches!(value.to_ascii_lowercase().as_str(), "off" | "none") {
            if let Err(error) = config::save_discord_client_id(&self.config_path, None) {
                self.error(format!("Could not save the Discord setting: {error:#}"));
                return;
            }
            self.discord_client_id = None;
            self.info("Discord presence: off");
            return;
        }
        if matches!(
            value.to_ascii_lowercase().as_str(),
            "on" | "shared" | "default"
        ) {
            if let Err(error) = config::enable_discord(&self.config_path) {
                self.error(format!("Could not save the Discord setting: {error:#}"));
                return;
            }
            let id = config::load_discord_client_id(&self.config_path)
                .unwrap_or_else(|| crate::discord::SHARED_CLIENT_ID.to_owned());
            self.discord_client_id = Some(id.clone());
            self.info(format!(
                "Discord presence: on · {} {id}",
                Self::discord_application_kind(&id)
            ));
            return;
        }
        // A Discord application id is a long decimal number; anything else is
        // a typo worth naming instead of failing silently inside the socket.
        if !value.chars().all(|character| character.is_ascii_digit()) || value.len() < 15 {
            self.error(
                "Discord presence: the application id is the numeric Client ID from the Discord \
                 developer portal · /set discord off",
            );
            return;
        }
        if let Err(error) =
            config::save_discord_client_id(&self.config_path, Some(value.to_owned()))
        {
            self.error(format!("Could not save the Discord setting: {error:#}"));
            return;
        }
        self.discord_client_id = Some(value.to_owned());
        self.info(format!(
            "Discord presence: on · own application {value} · upload `yopes_logo` under \
             Rich Presence → Art Assets, or /set discord on for the shared one"
        ));
    }

    /// Which application the card is drawn with, for the one-line reports.
    fn discord_application_kind(id: &str) -> &'static str {
        if id == crate::discord::SHARED_CLIENT_ID {
            "shared application"
        } else {
            "own application"
        }
    }

    /// `/set effort [level]`: the reasoning effort, or `off` for the backend
    /// default.
    pub(crate) fn set_effort(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            match self.backend.reasoning_effort() {
                Some(effort) => {
                    self.info(format!("Reasoning effort: {effort} · {EFFORT_CHOICES}"));
                }
                None => self.info(format!(
                    "Reasoning effort: backend default · {EFFORT_CHOICES}"
                )),
            }
        } else if matches!(value.as_str(), "off" | "none") {
            self.persist_reasoning_effort(None);
            self.backend.set_reasoning_effort(None);
            self.info("Reasoning effort off — the backend default applies");
        } else if matches!(value.as_str(), "low" | "medium" | "high" | "max") {
            self.persist_reasoning_effort(Some(value.clone()));
            self.backend.set_reasoning_effort(Some(value.clone()));
            self.info(format!("Reasoning effort set to {value}"));
        } else {
            self.error(format!("Usage: {EFFORT_CHOICES}"));
        }
    }

    /// `/set compact [on|off|now]`: auto compaction, or summarize right now.
    pub(crate) fn set_compact(&mut self, value: &str) -> Action {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() || value == "now" {
            let keep = self
                .model_context_window()
                .map(|window| window / COMPACTION_KEEP_FRAC)
                .unwrap_or(DEFAULT_CONTEXT_WINDOW / COMPACTION_KEEP_FRAC);
            if !self.backend.is_configured() {
                self.error("No provider connected. Run /provider connect to get started.");
            } else if self.backend.model().trim().is_empty() {
                self.error("No model selected. Run /provider models or /provider connect.");
            } else if let Some(split) = self
                .session
                .compaction_split(keep)
                .filter(|split| *split > 0)
                // A manual compaction runs whenever there is an earlier turn
                // to fold, even when the whole transcript fits the budget.
                .or_else(|| self.session.forced_compaction_split())
            {
                return self.begin_compaction(split, 0);
            } else {
                self.info(format!(
                    "Nothing to compact: no earlier turn to summarize · auto compact {} · \
                     /set compact on|off|now",
                    if self.auto_compact { "on" } else { "off" }
                ));
            }
        } else if matches!(value.as_str(), "on" | "off") {
            self.auto_compact = value == "on";
            self.persist_auto_compact(self.auto_compact);
            self.info(if self.auto_compact {
                "Auto compact on — older turns summarize once the context fills".to_owned()
            } else {
                "Auto compact off — the full history is sent; /set compact now summarizes it \
                 manually"
                    .to_owned()
            });
        } else {
            self.error("Usage: /set compact on|off|now");
        }
        Action::None
    }

    pub(crate) fn set_music(&mut self, value: &str) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            self.info(format!(
                "Music player: {} · /set music on|off",
                if self.music_enabled { "on" } else { "off" }
            ));
            return;
        }
        match value.as_str() {
            "on" => {
                if !crate::music::yt_dlp_available() {
                    self.error(
                        "yt-dlp is not installed or not on PATH — install yt-dlp to enable the music player.",
                    );
                    return;
                }
                self.music_enabled = true;
                if let Err(err) = config::save_music(&self.config_path, true) {
                    self.error(format!("Could not save music setting: {err}"));
                    return;
                }
                self.info("Music player enabled — press Alt+M or /music to open the sidebar.");
            }
            "off" => {
                self.music_enabled = false;
                self.music.stop();
                self.music.open = false;
                self.music.focused = false;
                if let Err(err) = config::save_music(&self.config_path, false) {
                    self.error(format!("Could not save music setting: {err}"));
                    return;
                }
                self.info("Music player disabled.");
            }
            _ => self.error("Usage: /set music on|off"),
        }
    }

    pub(crate) fn handle_music_command(&mut self, args: &str) {
        if !self.music_enabled {
            self.info("Music player is disabled · enable it in /settings or /set music on");
            return;
        }
        let trimmed = args.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "" => {
                self.music.open = !self.music.open;
                self.music.focused = self.music.open;
            }
            "pause" | "resume" | "toggle" => {
                self.music.toggle_pause();
            }
            "stop" => {
                self.music.stop();
            }
            "next" | "skip" => {
                self.music.next();
            }
            "close" | "hide" => {
                self.music.open = false;
                self.music.focused = false;
            }
            _ => {
                self.music.open = true;
                self.music.play_or_queue(trimmed.to_owned());
            }
        }
    }

    /// List what is installed, one line per skill, including where it came
    /// from. Nothing here reads files; discovery only checks names.
    pub(crate) fn show_skills(&mut self) {
        let message = skills::summary(self.working_dir()).unwrap_or_else(|| {
            "No skills installed · add Skill.md files under ~/.yopes/skills/<name>/ \
             or .yopes/skills/<name>/"
                .to_owned()
        });
        self.info(message);
    }

    /// Switch this tab's working directory, so every path-based tool in the
    /// tab resolves from there. Other tabs keep their own directory and the
    /// process working directory never changes.
    pub(crate) fn change_directory(&mut self, value: &str) {
        let value = value.trim();
        if value.is_empty() {
            self.info(format!("Working directory: {}", self.working_dir.display()));
            return;
        }
        let expanded = if let Some(rest) = value
            .strip_prefix("~/")
            .or_else(|| value.strip_prefix("~\\"))
        {
            home_dir().map(|home| home.join(rest))
        } else if value == "~" {
            home_dir()
        } else {
            Some(PathBuf::from(value))
        };
        let Some(path) = expanded else {
            self.error("Could not resolve the home directory.");
            return;
        };
        let path = if path.is_absolute() {
            path
        } else {
            self.working_dir.join(path)
        };
        let path = match path.canonicalize() {
            Ok(path) => path,
            Err(error) => {
                self.error(format!("Could not open {}: {error}", path.display()));
                return;
            }
        };
        if !path.is_dir() {
            self.error(format!("{} is not a directory.", path.display()));
            return;
        }
        self.working_dir = path.clone();
        self.scroll = 0;
        self.follow_tail = true;
        self.info(format!("Working directory: {}", path.display()));
    }

    /// Run a shell command in the workspace directly for the user.
    /// Run a command the user typed (`!cmd` or `/run cmd`). The command runs
    /// in the background through `Action::RunUserCommand`, so a long build
    /// cannot soft-lock the event loop; the result lands as its own message.
    pub(crate) fn run_user_command(&mut self, command: &str) -> Action {
        let command = command.trim();
        if command.is_empty() {
            self.info("Usage: /run <command> or !<command>");
            return Action::None;
        }
        if self.user_command_running {
            self.input.set(format!("!{command}"));
            self.info("A command is still running; Esc interrupts it.");
            return Action::None;
        }
        self.notice = None;
        self.user_command_running = true;
        let user_msg = Message::new(Role::User, format!("$ {command}"));
        self.session.messages.push(user_msg);
        self.follow_tail = true;
        self.save_session();
        Action::RunUserCommand {
            command: command.to_owned(),
        }
    }

    /// A background user command finished: record its output where the `$ cmd`
    /// message sits.
    pub(crate) fn on_user_command_result(&mut self, result: Result<String, String>) -> Action {
        self.user_command_running = false;
        let output = match result {
            Ok(output) => output,
            Err(error) => format!("Command failed: {error:#}"),
        };
        let mut tool_msg = Message::new(Role::Tool, output);
        tool_msg.tool_call_id = Some(format!("user-cmd-{}", self.session.messages.len()));
        self.session.messages.push(tool_msg);
        self.follow_tail = true;
        self.save_session();
        // A subagent that finished while the command ran reports now.
        if !self.is_busy() && self.flush_parked_messages() {
            return self.begin_turn();
        }
        Action::None
    }

    /// A background bash job finished (or timed out): record the outcome
    /// where the model can read it, so it never needs to poll `bash_output`.
    pub(crate) fn on_bash_notice(&mut self, notice: crate::tools::BashNotice) {
        let mut msg = Message::new(Role::Tool, notice.output);
        msg.tool_call_id = Some(format!("bash-job-{}", notice.job_id));
        self.session.messages.push(msg);
        self.follow_tail = true;
        self.save_session();
    }

    /// Esc while a command or tool runs: kill this session's foreground
    /// commands and discard the queued tools, so a long run cannot hold the
    /// turn hostage — and other tabs' running commands stay untouched.
    pub(crate) fn interrupt_tools(&mut self) -> Action {
        self.discard_pending_tools("The user interrupted before this tool could run.");
        if self.user_command_running {
            self.user_command_running = false;
        }
        // The delegated runs this session started stop too: an interrupt that
        // leaves them burning tokens in the background is not an interrupt.
        // They end with what they have and report as cancelled.
        let cancelled = self.cancel_owned_runs();
        self.info(if cancelled > 0 {
            format!(
                "Interrupted. Running commands were stopped and {cancelled} agent run(s) cancelled."
            )
        } else {
            "Interrupted. Running commands were stopped.".to_owned()
        });
        self.save_session();
        // The kill goes through the event loop: the registry is keyed by
        // session id, so only this tab's commands die.
        Action::KillCommands(self.session.id)
    }

    /// Ask every active run this session owns to stop, and flag them so the
    /// UI shows what happened before the reports land. Returns how many.
    pub(crate) fn cancel_owned_runs(&mut self) -> usize {
        let runs = self.active_runs_in_owner();
        if runs.is_empty() {
            return 0;
        }
        for run in &runs {
            if let Some(agent) = self.subagents.iter_mut().find(|agent| agent.id == *run) {
                agent.cancel_requested = true;
            }
        }
        let cancelled = tools::cancel_runs(&runs);
        // Those runs report as cancelled rather than as a fresh turn: the
        // interrupt must not be answered by the model announcing success.
        self.cancelling_runs.extend(runs);
        cancelled
    }

    /// Forget the key stored for one endpoint, resetting the session when it is
    /// the provider in use.
    pub(crate) fn disconnect_endpoint(&mut self, target: &str) {
        if self.is_busy() {
            self.info("Finish the current turn before disconnecting.");
            return;
        }
        match config::disconnect_provider(&self.config_path, target) {
            Ok(()) => {
                // The active connection goes with it: the app is unconfigured
                // until the user connects another endpoint.
                if self.backend.base_url().trim_end_matches('/') == target.trim_end_matches('/') {
                    self.backend.reset_connection();
                }
                self.custom_providers = config::load_custom_providers(&self.config_path);
                if let Some(connect) = self.connect.as_mut() {
                    // The row loses its tick immediately.
                    connect.saved_custom = self.custom_providers.clone();
                    connect.active_base_url = self.backend.base_url().to_owned();
                    connect.error = None;
                }
                self.info("Disconnected. The key is asked for again next time.");
            }
            Err(error) => self.error(format!("Could not disconnect: {error:#}")),
        }
    }

    /// Remove a saved custom provider, resetting the session when it is the
    /// provider in use.
    pub(crate) fn delete_custom_provider(&mut self, id: &str) {
        if self.is_busy() {
            self.info("Finish the current turn before removing a provider.");
            return;
        }
        let target_endpoint = self
            .custom_providers
            .iter()
            .find(|provider| provider.id == id)
            .map(|provider| provider.base_url.trim_end_matches('/').to_owned());
        match config::delete_custom_provider(&self.config_path, id) {
            Ok(()) => {
                if let Some(target) = target_endpoint {
                    if self.backend.base_url().trim_end_matches('/') == target {
                        self.backend.reset_connection();
                    }
                }
                self.custom_providers = config::load_custom_providers(&self.config_path);
                if let Some(connect) = self.connect.as_mut() {
                    connect.saved_custom = self.custom_providers.clone();
                    connect.active_base_url = self.backend.base_url().to_owned();
                    connect.error = None;
                }
                self.info("Provider removed.");
            }
            Err(error) => self.error(format!("Could not remove provider: {error:#}")),
        }
    }

    /// Rename a saved custom provider, updating active backend if it matches.
    pub(crate) fn rename_custom_provider(&mut self, id: &str, new_name: &str) {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            self.connect_error("Provider name cannot be empty.");
            return;
        }
        let target_endpoint = self
            .custom_providers
            .iter()
            .find(|provider| provider.id == id)
            .map(|provider| provider.base_url.trim_end_matches('/').to_owned());
        match config::rename_custom_provider(&self.config_path, id, new_name) {
            Ok(()) => {
                if let Some(target) = target_endpoint {
                    if self.backend.base_url().trim_end_matches('/') == target {
                        self.backend.set_provider_label(new_name.to_owned());
                    }
                }
                self.custom_providers = config::load_custom_providers(&self.config_path);
                if let Some(connect) = self.connect.as_mut() {
                    connect.saved_custom = self.custom_providers.clone();
                    connect.custom_name = new_name.to_owned();
                    connect.error = None;
                    connect.stage = ConnectStage::CustomModels;
                }
                self.info(format!("Provider renamed to {new_name}."));
            }
            Err(error) => self.connect_error(format!("Could not rename provider: {error:#}")),
        }
    }

    /// Disconnect a provider by name, provider id, or endpoint.
    // ponytail: linear scan over providers; fast enough for typical <20 saved endpoints.
    pub(crate) fn disconnect_named_provider(&mut self, target: &str) {
        let needle = target.trim().to_ascii_lowercase();
        if let Some(custom) = self
            .custom_providers
            .iter()
            .find(|p| p.id.to_ascii_lowercase() == needle || p.name.to_ascii_lowercase() == needle)
        {
            let id = custom.id.clone();
            self.delete_custom_provider(&id);
            return;
        }
        let connected = config::load_connected_providers(&self.config_path);
        if let Some(provider) = connected.iter().find(|p| {
            p.provider_id
                .as_ref()
                .is_some_and(|id| id.to_ascii_lowercase() == needle)
                || p.name.to_ascii_lowercase() == needle
                || endpoints_match(&p.base_url, target)
        }) {
            let endpoint = provider.base_url.clone();
            self.disconnect_endpoint(&endpoint);
            return;
        }
        if self.backend.provider_label().to_ascii_lowercase() == needle
            || endpoints_match(self.backend.base_url(), target)
        {
            let endpoint = self.backend.base_url().to_owned();
            self.disconnect_endpoint(&endpoint);
            return;
        }
        self.info(format!("No saved provider matches '{target}'."));
    }

    /// Store the model of the active connection, so the choice survives a
    /// restart.
    pub(crate) fn persist_model(&mut self, model: &str) {
        if let Err(error) = config::save_model(&self.config_path, model) {
            self.error(format!("Could not save the model: {error:#}"));
        }
    }

    pub(crate) fn begin_connect(&mut self) -> Action {
        if self.is_busy() {
            self.info("Finish the current turn before connecting a provider.");
            return Action::None;
        }
        self.palette_hidden = true;
        let mut connect = ConnectState::loading();
        connect.saved_custom = self.custom_providers.clone();
        connect.active_base_url = self.backend.base_url().to_owned();
        if self.backend.provider_kind() == ProviderKind::Custom {
            connect.custom_endpoint = self.backend.base_url().to_owned();
            connect.custom_auth = self.backend.auth();
            connect.custom_models = self.backend.saved_models().to_vec();
            if let Some(matched) = self
                .custom_providers
                .iter()
                .find(|provider| provider.base_url == connect.custom_endpoint)
            {
                connect.custom_provider_id = Some(matched.id.clone());
                connect.custom_name = matched.name.clone();
                connect.custom_token = matched.token.clone().unwrap_or_default();
            }
        }
        self.connect = Some(connect);
        Action::None
    }

    pub(crate) fn new_session(&mut self) {
        if self.is_busy() {
            self.info("Finish the current turn before starting a new session.");
            return;
        }
        self.markdown_cache.clear();
        self.tool_frames.clear();
        self.session = Session::new();
        // Future saves land in a fresh file, so this one keeps its history.
        if let Some(dir) = &self.sessions_dir {
            let stamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_millis() as u64);
            self.session_path = Some(dir.join(format!("session-{stamp}.json")));
        }
        self.reset_session_view();
        self.save_session();
    }

    pub(crate) fn stop_streaming(&mut self) -> Action {
        let Some(active) = self.active.take() else {
            return Action::None;
        };
        self.prompt_started = None;
        if active.compacting.is_some() {
            // The queued turn never started, so there is nothing to finish.
            self.info("Compaction stopped. Send another message to continue.");
            // The user asked to stop: no turn is owed, so a resume must not
            // continue this session on its own.
            self.session.interrupted = false;
            self.save_session();
            return Action::Cancel(active.id);
        }
        self.discard_pending_tools("The user stopped the response before this tool could run.");
        self.remove_empty_response();
        self.info("Response stopped. Partial output was kept.");
        // Stopping is a decision, not an interruption to recover from.
        self.session.interrupted = false;
        self.save_session();
        // A message the user queued while the model streamed is still theirs to
        // send: it goes now instead of waiting for a turn that never comes.
        if self.flush_queued_message() {
            return self.begin_turn();
        }
        // A subagent that finished while the turn streamed reports now.
        if !self.is_busy() && self.flush_parked_messages() {
            return self.begin_turn();
        }
        Action::Cancel(active.id)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::{AuthKind, Config, ProviderKind};
    use crate::session::ToolCall;
    use std::time::Instant;

    pub(crate) fn test_app() -> App {
        let config = Config {
            provider: ProviderKind::OpenAi,
            protocol: crate::config::Protocol::ChatCompletions,
            provider_label: "OpenAI".to_owned(),
            model: "gpt-4o".to_owned(),
            base_url: "https://api.openai.com/v1".to_owned(),
            api_key: Some("test-key".to_owned()),
            auth: AuthKind::Bearer,
            models: Vec::new(),
            system_prompt: None,
            custom_providers: Vec::new(),
            session_path: None,
            sessions_dir: None,
            config_path: PathBuf::new(),
            tavily_api_key: None,
            auto_compact: false,
            reasoning_effort: None,
            theme: "dark".to_owned(),
            permission: None,
            diff_sides: None,
            music: false,
            image_url: None,
            http2: true,
            proxy: None,
            ca_bundle: None,
            headers: Default::default(),
            chat_url: None,
        };
        let backend = Backend::new(&config).expect("backend");
        App::new(
            Session::new(),
            backend,
            None,
            None,
            PathBuf::new(),
            Vec::new(),
            None,
            false,
        )
    }

    #[test]
    fn a_mention_is_attached_to_the_sent_message() {
        let root = crate::temp::unique_dir("yopes-mention-submit");
        std::fs::write(root.join("a.rs"), "fn main() {}\n").unwrap();
        let mut app = test_app();
        app.working_dir = root.clone();
        app.input.set("explain @a.rs");
        let action = app.submit();
        assert!(matches!(action, Action::Start { .. }), "the turn starts");
        let sent = app
            .session
            .messages
            .iter()
            .filter(|message| message.role == Role::User)
            .next_back()
            .expect("a user message");
        assert!(
            sent.content.starts_with("explain @a.rs"),
            "{}",
            sent.content
        );
        assert!(sent.content.contains("fn main() {}"), "{}", sent.content);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_custom_command_becomes_a_turn_carrying_its_body() {
        let root = crate::temp::unique_dir("yopes-custom-command");
        std::fs::create_dir_all(root.join(".yopes/commands")).unwrap();
        std::fs::write(
            root.join(".yopes/commands/ship.md"),
            "---\ndescription: Ship the app\n---\nShip $ARGUMENTS now.",
        )
        .unwrap();
        let mut app = test_app();
        app.working_dir = root.clone();
        // A name no builtin takes runs the file, with the words substituted.
        app.input.set("/ship staging".to_owned());
        let action = app.submit();
        assert!(matches!(action, Action::Start { .. }), "a turn starts");
        let sent = app
            .session
            .messages
            .iter()
            .rfind(|message| message.role == Role::User)
            .expect("a user message");
        assert!(
            sent.content.contains("Ship staging now."),
            "{}",
            sent.content
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn export_writes_a_new_file_and_refuses_to_overwrite_one() {
        let root = crate::temp::unique_dir("yopes-export-test");
        let mut app = test_app();
        app.working_dir = root.clone();
        app.session.messages.push(Message::new(Role::User, "hello"));
        app.command("/export out.md");
        let written = std::fs::read_to_string(root.join("out.md")).unwrap();
        assert!(written.contains("hello"), "{written}");
        app.command("/export out.md");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("already exists")),
            "a second export must not clobber the first"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_small_transcript_goes_to_the_clipboard_instead_of_a_file() {
        let mut app = test_app();
        app.session.messages.push(Message::new(Role::User, "hello"));
        let action = app.command("/export");
        assert!(
            matches!(action, Action::CopyClipboard(ref text) if text.contains("hello")),
            "a short transcript is pasted, not saved"
        );
    }

    #[test]
    fn a_manual_compact_runs_even_when_the_transcript_fits_the_budget() {
        let mut app = test_app();
        app.session.messages.push(Message::new(Role::User, "first"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "one"));
        app.session
            .messages
            .push(Message::new(Role::User, "second"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "two"));
        // Two turns of a few tokens: nothing needed compacting, but the user
        // asked for it, so the older turn is summarized.
        let action = app.command("/compact");
        assert!(
            matches!(action, Action::Start { .. }),
            "a manual compact runs"
        );
        let split = app
            .active
            .as_ref()
            .and_then(|active| active.compacting.as_ref())
            .map(|compaction| compaction.split)
            .expect("a compaction request in flight");
        assert_eq!(split, 2);
        assert!(
            app.notice
                .as_ref()
                .is_none_or(|notice| !notice.message.contains("Nothing to compact")),
            "a forced compaction must not refuse"
        );
    }

    #[test]
    fn compact_with_nothing_to_summarize_explains_itself() {
        let mut app = test_app();
        let action = app.command("/compact");
        assert!(matches!(action, Action::None));
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("Nothing to compact")),
        );
    }

    #[test]
    fn fork_copies_the_conversation_into_a_new_tab() {
        let mut app = test_app();
        app.session.messages.push(Message::new(Role::User, "hi"));
        let original = app.session.id;
        app.command("/fork");
        assert_eq!(app.tab_count(), 2);
        assert_eq!(app.tab_index(), 1);
        assert_ne!(app.session.id, original);
        assert!(
            app.session.title.ends_with("(fork)"),
            "{}",
            app.session.title
        );
        assert_eq!(app.session.messages.len(), 1);
    }

    #[test]
    fn the_compaction_chance_ramps_to_certain() {
        let window = 100_000u64;
        let quarter = u64::MAX / 4;
        let three_quarters = u64::MAX / 4 * 3;
        // Below the 80% start: never, whatever the roll.
        assert!(!compaction_chance(60_000, window, 0));
        // At 80%: the chance just begins; nothing compacts yet.
        assert!(!compaction_chance(80_000, window, 0));
        // At 90%: about half the rolls compact.
        assert!(compaction_chance(90_000, window, quarter));
        assert!(!compaction_chance(90_000, window, three_quarters));
        // At 99%: most rolls compact.
        assert!(compaction_chance(99_000, window, quarter));
        // Past the window: always, whatever the roll.
        assert!(compaction_chance(150_000, window, u64::MAX));
    }

    #[test]
    fn submit_during_tool_run_queues_message_and_blocks_unsafe_commands() {
        let mut app = test_app();
        app.running_tool = Some(RunningTool {
            call: ToolCall::new("call-1", "test_tool", "{}"),
            started: Instant::now(),
            before: None,
            existed: false,
            targets: Vec::new(),
        });

        // Unsafe command while tool runs is blocked and restored to input
        app.input.set("/session new");
        let action = app.submit();
        assert!(matches!(action, Action::None));
        assert_eq!(app.input.value, "/session new");
        assert!(app.notice.is_some());

        // A read-only setting command runs while the tool is busy.
        app.input.set("/settings");
        app.submit();
        assert!(app.settings_open);
        app.settings_open = false;

        // Chat message while tool runs is queued into session messages
        app.input.set("queued turn");
        let action = app.submit();
        assert!(matches!(action, Action::None));
        assert_eq!(app.session.messages.len(), 1);
        assert_eq!(app.session.messages[0].content, "queued turn");
        assert_eq!(app.session.messages[0].role, Role::User);
        assert!(app.follow_tail);

        // Approval gate blocks submit
        let mut app_approval = test_app();
        app_approval.approval = Some(ToolApproval {
            call: ToolCall::new("call-2", "test_tool", "{}"),
            note: None,
            diffs: Vec::new(),
            scroll: 0,
            page_height: 0,
            popup_area: std::cell::Cell::new(ratatui::layout::Rect::default()),
        });
        app_approval.input.set("blocked while waiting approval");
        let action = app_approval.submit();
        assert!(matches!(action, Action::None));
        assert!(app_approval.session.messages.is_empty());
    }

    #[test]
    fn submit_command_while_model_streaming_stops_stream_and_runs_command() {
        let mut app = test_app();
        app.active = Some(ActiveRequest {
            id: 1,
            started: Instant::now(),
            prompt_tokens: 10,
            usage: None,
            tool_progress: None,
            reasoning_start: None,
            ttft_ms: None,
            recovered: false,
            compacting: None,
        });
        assert!(app.is_streaming());

        app.input.set("!echo hello_active");
        let action = app.submit();
        assert!(matches!(action, Action::RunUserCommand { .. }));
        assert!(!app.is_streaming());
        assert!(app.user_command_running);
        assert_eq!(app.session.messages.len(), 1);
        assert_eq!(app.session.messages[0].content, "$ echo hello_active");
        // The result lands through the background channel.
        app.on_user_command_result(Ok("hello_active\n".to_owned()));
        assert!(!app.user_command_running);
        assert_eq!(app.session.messages.len(), 2);
        assert!(app.session.messages[1].content.contains("hello_active"));
    }

    /// A reply in flight that has already asked for one write: the shape a
    /// steer lands in when the model decides to change a file.
    fn streaming_with_a_pending_write(app: &mut App) {
        app.active = Some(ActiveRequest {
            id: 7,
            started: Instant::now(),
            prompt_tokens: 10,
            usage: None,
            tool_progress: None,
            reasoning_start: None,
            ttft_ms: None,
            recovered: false,
            compacting: None,
        });
        app.session
            .messages
            .push(Message::new(Role::User, "add a tab bar"));
        let call = ToolCall::new(
            "call-write",
            "write_file",
            r#"{"path":"ui.rs","content":"fn tabs() {}\n"}"#,
        );
        let mut assistant = Message::new(Role::Assistant, "");
        assistant.tool_calls = Some(vec![call.clone()]);
        app.session.messages.push(assistant);
        app.pending_tools.push_back(call);
    }

    /// Steering used to discard the tool calls the model had already asked
    /// for, so a write the user was waiting on vanished. The steer now queues
    /// and the call keeps its place in the turn.
    #[test]
    fn a_steer_keeps_the_pending_write_and_queues_the_message() {
        let mut app = test_app();
        streaming_with_a_pending_write(&mut app);
        assert!(app.is_streaming());

        app.input.set("actually put it on the left");
        assert!(
            matches!(app.submit(), Action::None),
            "the turn is not restarted"
        );

        assert_eq!(app.pending_tools.len(), 1, "the write still runs");
        assert_eq!(app.pending_tools[0].id, "call-write");
        assert_eq!(
            app.queued_message.as_deref(),
            Some("actually put it on the left")
        );
        assert!(
            !app.session
                .messages
                .iter()
                .any(|message| message.role == Role::Tool),
            "no tool call was cancelled"
        );
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("running tools")),
            "the user is told the steer waits for the tools"
        );
    }

    /// A steer typed while the model is still thinking waits instead of
    /// cutting the reply: the thinking it was in the middle of survives, and
    /// the message starts the next turn once the answer is complete.
    #[test]
    fn a_steer_while_the_model_thinks_waits_for_the_reply() {
        let mut app = test_app();
        app.active = Some(ActiveRequest {
            id: 9,
            started: Instant::now(),
            prompt_tokens: 10,
            usage: None,
            tool_progress: None,
            reasoning_start: Some(Instant::now()),
            ttft_ms: None,
            recovered: false,
            compacting: None,
        });
        app.session
            .messages
            .push(Message::new(Role::User, "explain the scheduler"));
        let mut thinking = Message::new(Role::Assistant, "");
        thinking.reasoning = "weighing two designs".to_owned();
        app.session.messages.push(thinking);
        assert!(app.streaming_reasoning());

        app.input.set("also mention the timer wheel");
        assert!(
            matches!(app.submit(), Action::None),
            "the reply keeps running"
        );
        assert!(app.is_streaming(), "the request was not interrupted");
        assert_eq!(
            app.queued_message.as_deref(),
            Some("also mention the timer wheel")
        );
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("finishes thinking")),
            "the user is told the steer waits for the thinking"
        );

        // Once the reply is done the queued steer starts the next turn.
        let action = app.on_stream_event(StreamEvent::Done { request_id: 9 });
        assert!(matches!(action, Action::Start { .. }), "the steer is sent");
        assert!(app.queued_message.is_none(), "the queue is drained");
        assert!(
            app.session.messages.iter().any(
                |message| message.role == Role::User && message.content.contains("timer wheel")
            ),
            "the steer reached the conversation"
        );
    }

    /// The queued steer is not lost when the user stops the reply: it becomes
    /// the next turn once the interrupted one is out of the way.
    #[test]
    fn stopping_the_stream_after_a_steer_sends_the_queued_message() {
        let mut app = test_app();
        streaming_with_a_pending_write(&mut app);
        app.input.set("different approach: keep the old bar");
        assert!(matches!(app.submit(), Action::None));

        let action = app.stop_streaming();
        assert!(
            matches!(action, Action::Start { .. }),
            "the steer starts the next turn"
        );
        assert!(app.queued_message.is_none(), "the queue is drained");
        assert!(app.pending_tools.is_empty(), "the stopped call is gone");
        let sent = app
            .session
            .messages
            .iter()
            .rev()
            .find(|message| message.role == Role::User)
            .expect("the steer reached the conversation");
        assert_eq!(sent.content, "different approach: keep the old bar");
    }

    #[test]
    fn user_can_run_commands_via_slash_run_and_exclamation() {
        let mut app = test_app();
        app.input.set("!echo hello_bang");
        let action = app.submit();
        assert!(matches!(action, Action::RunUserCommand { .. }));
        assert_eq!(app.session.messages.len(), 1);
        assert_eq!(app.session.messages[0].role, Role::User);
        assert_eq!(app.session.messages[0].content, "$ echo hello_bang");
        app.on_user_command_result(Ok("hello_bang\n".to_owned()));
        assert_eq!(app.session.messages.len(), 2);
        assert_eq!(app.session.messages[1].role, Role::Tool);
        assert!(app.session.messages[1].content.contains("hello_bang"));

        app.input.set("/run echo hello_slash");
        let action = app.submit();
        assert!(matches!(action, Action::RunUserCommand { .. }));
        assert_eq!(app.session.messages.len(), 3);
        assert_eq!(app.session.messages[2].role, Role::User);
        assert_eq!(app.session.messages[2].content, "$ echo hello_slash");
        app.on_user_command_result(Ok("hello_slash\n".to_owned()));
        assert_eq!(app.session.messages.len(), 4);
        assert_eq!(app.session.messages[3].role, Role::Tool);
        assert!(app.session.messages[3].content.contains("hello_slash"));
    }

    #[test]
    fn connect_custom_provider_without_models() {
        let temp = crate::temp::unique_dir("config-test");
        let config_path = temp.join("config.json");
        let mut app = test_app();
        app.config_path = config_path;
        app.begin_connect();
        if let Some(connect) = app.connect.as_mut() {
            connect.stage = ConnectStage::AddProvider;
            connect.custom_name = "Ollama".to_owned();
            connect.custom_endpoint = "http://localhost:11434/v1".to_owned();
            connect.custom_auth = AuthKind::None;
            connect.custom_model_id = String::new();
            connect.custom_model_name = String::new();
        }
        let action = app.submit_add_provider();
        assert!(matches!(action, Action::None));
        assert!(app.connect.is_none());
        assert_eq!(app.backend.provider_label(), "Ollama");
        assert_eq!(app.backend.base_url(), "http://localhost:11434/v1");
        assert_eq!(app.backend.model(), "");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|n| n.message.contains("Connected to Ollama"))
        );
    }

    #[test]
    fn submit_with_empty_model_warns_and_keeps_input() {
        let mut app = test_app();
        app.backend.set_model(String::new());
        app.input.set("test message".to_owned());
        let action = app.submit();
        assert!(matches!(action, Action::None));
        assert_eq!(app.input.value, "test message");
        assert!(app.session.messages.is_empty());
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|n| n.message.contains("No model selected"))
        );
    }

    #[test]
    fn endpoint_url_matching_preserves_path_case() {
        assert!(endpoints_match(
            "https://Example.COM/v1/chat",
            "https://example.com/v1/chat/"
        ));
        assert!(!endpoints_match(
            "https://example.com/v1/Chat",
            "https://example.com/v1/chat"
        ));
    }

    #[test]
    fn shift_tab_cycles_permission_modes() {
        let mut app = test_app();
        assert_eq!(app.tools_mode, ToolsMode::On);

        // Press Shift+Tab (BackTab) -> Auto (yolo)
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::BackTab,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert_eq!(app.tools_mode, ToolsMode::Auto);
        assert_eq!(app.tools_mode.label(), "yolo");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|n| n.message.contains("yolo"))
        );

        // Press Shift+Tab (Tab with SHIFT) -> Ask
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Tab,
            crossterm::event::KeyModifiers::SHIFT,
        ));
        assert_eq!(app.tools_mode, ToolsMode::Ask);
        assert_eq!(app.tools_mode.label(), "ask");

        // Press Shift+Tab again -> On
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::BackTab,
            crossterm::event::KeyModifiers::SHIFT,
        ));
        assert_eq!(app.tools_mode, ToolsMode::On);
        assert_eq!(app.tools_mode.label(), "on");
    }

    #[test]
    fn alt_h_toggles_sessions_from_landing_and_conversation() {
        let mut app = test_app();
        let dir = crate::temp::unique_dir("alt-h-sessions");
        let path = dir.join("current.json");
        app.sessions_dir = Some(dir.clone());
        app.session_path = Some(path.clone());
        app.session.save(&path).unwrap();
        let alt_h = || {
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('h'),
                crossterm::event::KeyModifiers::ALT,
            )
        };

        // One saved session still gets the browser, including on the landing page.
        app.handle_key(alt_h());
        assert!(app.session_picker.is_some());
        // Session JSON is loaded incrementally by the existing tick handler.
        app.step_session_load();
        assert_eq!(app.session_picker_count(), 1);
        app.handle_key(alt_h());
        assert!(app.session_picker.is_none());

        app.session.messages.push(Message::new(Role::User, "hello"));
        app.handle_key(alt_h());
        assert!(app.session_picker.is_some());
        app.handle_key(alt_h());
        assert!(app.session_picker.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ctrl_r_prefills_the_rename_command_with_the_current_title() {
        let mut app = test_app();
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('r'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        // An unnamed session seeds an empty title: the command and a space.
        assert_eq!(app.input.value, "/session rename ");
        assert_eq!(app.input.cursor, app.input.value.len());

        app.session.title = "Refactor the parser".to_owned();
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('R'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        assert_eq!(app.input.value, "/session rename Refactor the parser");
    }

    #[test]
    fn rename_command_sets_the_title_and_keeps_the_auto_namer_off() {
        let mut app = test_app();
        app.command("/session rename  parser refactor ");
        assert_eq!(app.session.title, "parser refactor");
        // The generated name must not overwrite a name the user chose.
        assert!(app.session.auto_named);

        // Bare `/session rename` reports the title instead of clearing it.
        app.command("/session rename");
        assert_eq!(app.session.title, "parser refactor");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("parser refactor"))
        );
    }

    #[test]
    fn shift_tab_during_approval_enables_yolo_and_approves() {
        let mut app = test_app();
        app.approval = Some(ToolApproval {
            call: ToolCall::new(
                "call-1",
                "run_command",
                r#"{"command":"cargo test","risk":true}"#,
            ),
            note: None,
            diffs: Vec::new(),
            scroll: 0,
            page_height: 0,
            popup_area: std::cell::Cell::new(ratatui::layout::Rect::default()),
        });
        app.pending_tools.push_back(ToolCall::new(
            "call-1",
            "run_command",
            r#"{"command":"cargo test","risk":true}"#,
        ));

        // Press Shift+Tab (BackTab) during approval
        let action = app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::BackTab,
            crossterm::event::KeyModifiers::empty(),
        ));
        assert!(matches!(action, Action::RunTool { .. }));
        assert_eq!(app.tools_mode, ToolsMode::Auto);
        assert!(app.approval.is_none());
        assert!(app.running_tool.is_some());
    }

    #[test]
    fn the_session_picker_reads_the_directory_once_not_per_frame() {
        let dir = crate::temp::unique_dir("yopes-session-cache");
        let session = crate::session::Session::new();
        let first = dir.join("session-1.json");
        let second = dir.join("session-2.json");
        session.save(&first).unwrap();
        session.save(&second).unwrap();

        let mut app = test_app();
        app.sessions_dir = Some(dir.clone());
        app.session_path = Some(first.clone());
        app.command("/session");
        assert_eq!(app.session_picker_count(), 0);
        assert_eq!(app.session_load_progress(), Some((0, 2)));

        // One JSON file loads per tick so opening `/session` never blocks the TUI.
        app.tick();
        assert_eq!(app.session_picker_count(), 1);
        assert_eq!(app.session_load_progress(), Some((1, 2)));

        app.tick();
        assert_eq!(app.session_picker_count(), 2);
        assert_eq!(app.session_load_progress(), None);

        // A file that disappears after loading finished stays in the cache.
        std::fs::remove_file(&second).unwrap();
        assert_eq!(app.session_picker_count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dangerous_mode_skips_every_approval_including_desktop_control() {
        let mut app = test_app();
        app.command("/set tools dangerous");
        assert_eq!(app.tools_mode, ToolsMode::Dangerous);
        // The one call that always asks in every other mode runs unattended.
        let desktop = ToolCall::new(
            "call-cu",
            "computer_use",
            r#"{"action":"open the menu","actions":[{"type":"click","x":4,"y":5}]}"#,
        );
        assert!(tools::requires_approval(&desktop));
        assert!(!app.tools_mode.needs_approval(&desktop, &HashSet::new()));
        // Turning it off is one command away and restores the prompt.
        app.command("/set tools on");
        assert!(app.tools_mode.needs_approval(&desktop, &HashSet::new()));
    }

    #[test]
    fn model_end_sse_shows_elapsed_time_since_prompt() {
        let mut app = test_app();
        app.input.set("hello assistant");
        let action = app.submit();
        assert!(matches!(action, Action::Start { .. }));
        assert!(app.prompt_started.is_some());

        // Backdate prompt_started to simulate 500ms elapsed since prompt
        let prompt_time = Instant::now() - std::time::Duration::from_millis(500);
        app.prompt_started = Some(prompt_time);

        let req_id = app.active_request_id().unwrap();
        app.on_stream_event(StreamEvent::Delta {
            request_id: req_id,
            text: "Hello there!".to_owned(),
        });
        app.on_stream_event(StreamEvent::Done { request_id: req_id });

        assert!(app.prompt_started.is_none());
        let last_message = app.session.messages.last().expect("assistant message");
        assert_eq!(last_message.role, Role::Assistant);
        let usage = last_message.usage.expect("usage recorded");
        assert!(usage.elapsed_ms >= 500);
    }

    #[test]
    fn a_finished_turn_clears_the_interrupted_marker_a_resume_reads() {
        let mut app = test_app();
        app.input.set("finish the task");
        assert!(matches!(app.submit(), Action::Start { .. }));
        // In flight: a process that dies here leaves a file that says so, and
        // that is what `yopes --resume` continues from.
        assert!(app.session.interrupted);

        let req_id = app.active_request_id().unwrap();
        app.on_stream_event(StreamEvent::Done { request_id: req_id });
        assert!(!app.session.interrupted);
    }

    /// A failure the turn recovered from is not the state of the turn: once
    /// the reply streams again, the error block and the retry line go.
    #[test]
    fn a_streaming_reply_drops_the_error_it_recovered_from() {
        let mut app = test_app();
        app.input.set("first try");
        assert!(matches!(app.submit(), Action::Start { .. }));
        let failed = app.active_request_id().unwrap();
        app.on_stream_event(StreamEvent::Error {
            request_id: failed,
            message: "provider API failed after 5 attempts".to_owned(),
        });
        assert!(
            app.session
                .messages
                .iter()
                .any(|message| message.error.is_some()),
            "the failure was not recorded"
        );

        // The next turn reaches the provider and starts answering.
        app.input.set("second try");
        assert!(matches!(app.submit(), Action::Start { .. }));
        let request = app.active_request_id().unwrap();
        app.retry = Some(RetryNotice {
            attempt: 3,
            delay_secs: 8,
            reason: "overloaded".to_owned(),
            since: Instant::now(),
        });
        app.error("Connection refused".to_owned());
        app.on_stream_event(StreamEvent::Delta {
            request_id: request,
            text: "Here it is".to_owned(),
        });

        assert!(
            !app.session
                .messages
                .iter()
                .any(|message| message.error.is_some()),
            "the stale error block survived: {:?}",
            app.session.messages
        );
        assert_eq!(
            app.session
                .messages
                .last()
                .map(|message| message.content.as_str()),
            Some("Here it is")
        );
        assert!(app.retry.is_none(), "the retry line survived");
        assert!(
            app.notice.is_none(),
            "the error notice survived: {:?}",
            app.notice.as_ref().map(|notice| notice.message.clone())
        );
    }

    /// An error the model answered past is history: once a successful reply
    /// sits below it, a later stream leaves it alone.
    #[test]
    fn an_older_error_stays_in_the_transcript() {
        let mut app = test_app();
        app.session
            .messages
            .push(Message::new(Role::User, "first question"));
        app.session
            .messages
            .push(Message::provider_error("provider API failed"));
        // The retry answered, so the failure above it is part of the record.
        app.session
            .messages
            .push(Message::new(Role::Assistant, "the answer that worked"));

        app.input.set("second question");
        assert!(matches!(app.submit(), Action::Start { .. }));
        let request = app.active_request_id().unwrap();
        app.on_stream_event(StreamEvent::Delta {
            request_id: request,
            text: "another answer".to_owned(),
        });

        assert!(
            app.session
                .messages
                .iter()
                .any(|message| message.error.is_some()),
            "history was rewritten: {:?}",
            app.session.messages
        );
    }

    #[test]
    fn stopping_a_response_clears_the_interrupted_marker() {
        let mut app = test_app();
        app.input.set("write the long version");
        assert!(matches!(app.submit(), Action::Start { .. }));
        assert!(app.session.interrupted);

        app.stop_streaming();
        // Stopping is a decision, not a crash to recover from.
        assert!(!app.session.interrupted);
    }

    #[test]
    fn a_capped_reply_continues_itself_until_the_budget_runs_out() {
        let mut app = test_app();
        app.input.set("write the long version");
        let mut action = app.submit();
        assert!(matches!(&action, Action::Start { .. }));

        let mut caps = 0;
        while let Action::Start { request_id, .. } = action {
            action = app.on_stream_event(StreamEvent::OutputLimit { request_id });
            caps += 1;
            assert!(
                caps <= MAX_AUTO_CONTINUES + 1,
                "the continuation cap must end the loop"
            );
        }

        // Every cap before the budget was spent starts another request; the
        // last one reports the limit instead of a fourth request.
        assert_eq!(caps, MAX_AUTO_CONTINUES + 1);
        assert!(matches!(action, Action::None));
        assert!(
            app.session
                .messages
                .last()
                .is_some_and(|message| message.error.is_some()),
            "the reported cap lands in the reply block"
        );
    }

    #[test]
    fn model_end_sse_with_intermediate_tools_measures_full_turn_elapsed() {
        let mut app = test_app();
        app.input.set("check files");
        app.submit();

        let prompt_time = Instant::now() - std::time::Duration::from_millis(1000);
        app.prompt_started = Some(prompt_time);

        let req_id = app.active_request_id().unwrap();
        // Step 1: Model calls tool
        app.on_stream_event(StreamEvent::ToolCalls {
            request_id: req_id,
            calls: vec![ToolCall::new("call-1", "read_file", r#"{"path":"foo"}"#)],
        });
        app.on_stream_event(StreamEvent::Done { request_id: req_id });

        // Intermediate Done does NOT consume prompt_started because tools are pending
        assert_eq!(app.prompt_started, Some(prompt_time));

        // Advance tools to pop and start the tool
        app.advance_tools();
        assert!(app.running_tool.is_some());

        // Tool completes
        app.on_tool_result(ToolEvent {
            call: ToolCall::new("call-1", "read_file", r#"{"path":"foo"}"#),
            result: Ok("file content".to_owned()),
        });

        // Continue after tools starts new request
        let req2_id = app.active_request_id().unwrap();
        app.on_stream_event(StreamEvent::Delta {
            request_id: req2_id,
            text: "done reading".to_owned(),
        });
        app.on_stream_event(StreamEvent::Done {
            request_id: req2_id,
        });

        // Final response end SSE consumes prompt_started and reflects total elapsed
        assert!(app.prompt_started.is_none());
        let last = app.session.messages.last().unwrap();
        let usage = last.usage.expect("usage on final message");
        assert!(usage.elapsed_ms >= 1000);
    }

    #[test]
    fn revert_lists_prompts_newest_first_and_truncates_to_the_pick() {
        let mut app = test_app();
        app.session
            .messages
            .push(Message::new(Role::User, "first prompt"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "first reply"));
        app.session
            .messages
            .push(Message::new(Role::User, "second prompt"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "second reply"));

        app.command("/revert");
        assert!(app.revert_picker.is_some());
        let matches = app.revert_matches();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0], (2, "second prompt".to_owned()));
        assert_eq!(matches[1], (0, "first prompt".to_owned()));

        // Enter on the newest prompt: the session truncates back to it, the
        // composer refills with its text, and the reply after it is gone.
        app.handle_revert_picker_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.revert_picker.is_none());
        assert_eq!(app.session.messages.len(), 2);
        assert_eq!(app.session.messages[0].content, "first prompt");
        assert_eq!(app.input.value, "second prompt");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("Editing message 3 of 4"))
        );
    }

    #[test]
    fn revert_filters_and_requeues_pasted_images() {
        let mut app = test_app();
        let mut first = Message::new(Role::User, "first prompt");
        first.images = vec![crate::session::ImageAttachment {
            name: "shot.png".to_owned(),
            data: "not-base64".to_owned(),
            thumbnail: false,
        }];
        app.session.messages.push(first);
        app.session
            .messages
            .push(Message::new(Role::Assistant, "reply"));
        app.session
            .messages
            .push(Message::new(Role::User, "second prompt"));

        app.command("/revert");
        app.handle_revert_picker_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
        assert_eq!(app.revert_matches().len(), 1, "filter keeps first only");
        app.handle_revert_picker_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        // The picked prompt is the oldest: everything after it leaves, and
        // its pasted image returns to the composer as a placeholder.
        assert!(app.session.messages.is_empty());
        assert_eq!(app.attachments.len(), 1);
        assert_eq!(app.attachments[0].name, "paste-0.png");
        assert_eq!(app.input.value, "first prompt[Image 1]");
    }

    #[test]
    fn revert_with_no_prompts_shows_an_info_notice() {
        let mut app = test_app();
        app.command("/revert");
        assert!(app.revert_picker.is_none());
        assert!(app.notice.is_some());
    }

    #[test]
    fn a_background_command_does_not_keep_the_ticker_alive() {
        let mut app = test_app();
        app.session
            .messages
            .push(Message::new(Role::User, "$ echo hi"));
        app.user_command_running = true;
        assert!(
            !app.ticker_wanted(),
            "a queued or background command draws nothing animated"
        );
    }

    /// A governed frame stills the decoration, so the reasons that exist only
    /// to move a highlight stop asking for frames. A timer keeps them: the
    /// notice expires on its own whatever the level is.
    #[test]
    fn a_governed_frame_stops_ticking_for_decoration_but_not_for_timers() {
        use crate::perf::{Motion, with_motion};

        let mut app = test_app();
        app.session.messages.push(Message::new(Role::User, "hello"));
        // An open list is a decoration reason: it animates its selection.
        app.command("/settings");
        assert!(app.ticker_wanted(), "an open popup animates its selection");
        with_motion(Motion::Calm, || {
            assert!(
                !app.ticker_wanted(),
                "a governed popup holds its selection still"
            );

            // A notice is a timer: it disappears on its own, so the ticker has
            // to keep running to fire that check.
            app.info("saved");
            assert!(app.ticker_wanted(), "a notice still needs its expiry tick");
        });
        assert!(
            app.ticker_wanted(),
            "the real level is handed back to the open popup"
        );
    }

    #[test]
    fn visible_animations_keep_the_ticker_alive() {
        let mut app = test_app();
        app.session.messages.push(Message::new(Role::User, "hello"));
        assert!(!app.ticker_wanted(), "an idle session does not tick");

        // A running tool ticks its footer spinner.
        app.user_command_running = false;
        app.running_tool = Some(RunningTool {
            call: crate::session::ToolCall::new("call_1", "read_file", "{}"),
            started: Instant::now(),
            before: None,
            existed: false,
            targets: Vec::new(),
        });
        assert!(app.ticker_wanted(), "a running tool animates the footer");

        // The submitted-prompt flash animates for a few ticks on its own.
        app.running_tool = None;
        app.send_pulse = Some(app.spinner);
        assert!(app.ticker_wanted(), "the send flash animates");
        app.spinner = app.spinner.wrapping_add(6);
        assert!(!app.ticker_wanted(), "the flash ends after a few ticks");

        // RGB mode's hue turns once per frame, so an idle session keeps
        // drawing while it is on — otherwise the rainbow would freeze.
        let _guard = crate::theme::lock();
        assert!(crate::theme::set("rgb"));
        assert!(app.ticker_wanted(), "the rgb walk needs frames");
        assert!(crate::theme::set("dark"));
        assert!(!app.ticker_wanted(), "a palette lets the idle session rest");
    }

    #[test]
    fn a_chat_turn_asks_for_the_plain_prompt_and_leaves_the_ledger_home() {
        let mut app = test_app();
        app.mode = Mode::Chat;
        // A finished delegate run: its ledger would ride an agent turn.
        app.session
            .delegations
            .push(crate::delegation::DelegationRecord {
                run: 1,
                call_id: "call_1".to_owned(),
                label: "the parser".to_owned(),
                kind: crate::delegation::TaskKind::Change,
                state: crate::delegation::RunState::Completed,
                reasons: Vec::new(),
                files: Vec::new(),
                started_unix: 0,
                finished_unix: Some(1),
            });
        app.input.set("how are you");
        let Action::Start {
            prompt, mode_note, ..
        } = app.submit()
        else {
            panic!("the chat turn starts");
        };
        assert_eq!(prompt, tools::Prompt::Chat);
        // A chat turn carries no system note: not the mode's, not the ledger's.
        assert_eq!(mode_note, None);

        // Build mode asks for the tool prompt again.
        app.mode = Mode::Build;
        app.input.set("fix it");
        let Action::Start { prompt, .. } = app.submit() else {
            panic!("the build turn starts");
        };
        assert_eq!(prompt, tools::Prompt::Tools);
    }

    #[test]
    fn the_goal_rides_in_every_request_until_cleared() {
        let mut app = test_app();
        app.command("/goal ship the release");
        app.input.set("start on it");
        let Action::Start { mode_note, .. } = app.submit() else {
            panic!("the goal turn starts");
        };
        let note = mode_note.expect("the goal note rides the request");
        assert!(note.contains("no matter what"));
        assert!(note.contains("ship the release"));

        // Clearing drops it from the next request.
        app.command("/goal clear");
        assert!(app.session.goal.is_none());
        app.input.set("keep going");
        let Action::Start { mode_note, .. } = app.submit() else {
            panic!("the second turn starts");
        };
        assert!(!mode_note.unwrap_or_default().contains("ship the release"));
    }

    #[test]
    fn the_goal_footer_reports_checklist_progress() {
        let mut app = test_app();
        // No goal: nothing in the footer.
        assert_eq!(app.goal_progress_label(), None);
        app.command("/goal ship the release");
        // Goal without a checklist: no invented percentage.
        assert_eq!(app.goal_progress_label().as_deref(), Some("goal"));
        app.session.tasks = vec![
            TaskState {
                text: "one".to_owned(),
                done: true,
            },
            TaskState {
                text: "two".to_owned(),
                done: true,
            },
            TaskState {
                text: "three".to_owned(),
                done: false,
            },
        ];
        assert_eq!(app.goal_progress_label().as_deref(), Some("goal 2/3 · 66%"));
    }

    #[test]
    fn new_command_starts_a_new_session() {
        let mut app = test_app();
        app.session.messages.push(Message::new(Role::User, "hello"));
        let previous_id = app.session.id.clone();

        app.command("/new");

        assert_ne!(app.session.id, previous_id);
        assert!(app.session.messages.is_empty());
    }

    #[test]
    fn timeline_lists_prompts_and_jumps_without_truncating() {
        let mut app = test_app();
        app.session
            .messages
            .push(Message::new(Role::User, "first prompt"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "first reply"));
        app.session
            .messages
            .push(Message::new(Role::User, "second prompt"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "second reply"));

        app.command("/timeline");
        assert!(app.timeline_picker.is_some());
        assert_eq!(
            app.timeline_matches(),
            vec![
                (2, "second prompt".to_owned()),
                (0, "first prompt".to_owned()),
            ]
        );

        // Move down to "first prompt" and press Enter.
        app.handle_timeline_picker_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        app.handle_timeline_picker_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert!(app.timeline_picker.is_none());
        assert_eq!(app.pending_scroll_to_message, Some(0));
        assert!(!app.follow_tail);
        // History is untouched.
        assert_eq!(app.session.messages.len(), 4);
    }

    #[test]
    fn timeline_with_no_prompts_shows_an_info_notice() {
        let mut app = test_app();
        app.command("/timeline");
        assert!(app.timeline_picker.is_none());
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|n| n.message.contains("no prompts"))
        );
    }
}
