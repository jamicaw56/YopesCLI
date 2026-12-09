#![cfg(test)]
//! Mockup renders: the real `ui::draw` on a `TestBackend`, written to
//! `C:\Users\rosMa\Temp\yopes-mockups` so the new UI can be looked at without
//! running the app. Run with:
//!
//! ```text
//! YOPES_MOCKUPS=1 cargo test mockups -- --nocapture
//! ```
//!
//! Without the variable each test returns at once: these scenes are for a
//! human to read, not a CI assertion.

use crate::app::{App, TextSelection};
use crate::session::{Message, Role, ToolCall};
use ratatui::{Terminal, backend::TestBackend};

/// Where the captures land, created on demand.
fn out_dir() -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(r"C:\Users\rosMa\Temp\yopes-mockups");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// The frame as text: one line per screen row, trailing blanks trimmed.
fn capture(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|row| {
            (0..width)
                .map(|column| buffer[(column, row)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<String>>()
        .join("\n")
}

fn enabled() -> bool {
    std::env::var("YOPES_MOCKUPS").is_ok()
}

fn write(name: &str, body: &str) {
    let path = out_dir().join(format!("{name}.txt"));
    let _ = std::fs::write(&path, format!("{body}\n"));
    println!("\n===== {name} =====\n{body}\n");
    println!("written: {}", path.display());
}

fn tool_message(id: &str, name: &str, content: &str) -> (Message, Message) {
    let mut assistant = Message::new(Role::Assistant, "");
    assistant.tool_calls = Some(vec![ToolCall::new(id, name, "{}")]);
    let result = Message {
        role: Role::Tool,
        content: content.to_owned(),
        reasoning: String::new(),
        reasoning_ms: None,
        tool_calls: None,
        tool_call_id: Some(id.to_owned()),
        usage: None,
        images: Vec::new(),
        error: None,
    };
    (assistant, result)
}

/// A working session: a reply with thinking, a folded tool result, a diff, a
/// running tool and the live footer.
#[test]
fn mockup_a_working_session() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.session
        .messages
        .push(Message::new(Role::User, "make the transcript selectable"));
    let mut thinking = Message::new(Role::Assistant, "");
    thinking.reasoning = "The terminal swallows the mouse, so the app has to paint\nits own selection and copy the cells it highlighted.".to_owned();
    app.session.messages.push(thinking);
    let (assistant, result) = tool_message(
        "call_read",
        "read_file",
        "src/ui/transcript.rs (1305 lines)\nlines 1-400 of 1305",
    );
    app.session.messages.push(assistant);
    app.session.messages.push(result);
    app.session.messages.push(Message::new(
        Role::Assistant,
        "The transcript now paints its own selection. Drag across a reply and \
         the highlighted cells go to the clipboard on release; a plain click \
         still opens a tool result.",
    ));
    app.session
        .messages
        .push(Message::new(Role::User, "now fix the retry countdown"));
    let (assistant, result) = tool_message(
        "call_shell",
        "run_command",
        "error: could not compile `yopes`\n  --> src/ui/connect.rs:257:13\n   |\n257|   .unwrap_or(\"tab next\")\n   |    ^^^^^^^^^ expected `&str`, found `String`",
    );
    app.session.messages.push(assistant);
    app.session.messages.push(result);
    app.session.messages.push(Message::new(
        Role::Assistant,
        "The footer counted the wait from its own copy of the delay, so the \
         number never moved. It now counts down from when the retry was \
         raised.",
    ));
    app.running_tool = Some(crate::app::RunningTool {
        call: ToolCall::new("call_1", "grep", "{}"),
        started: std::time::Instant::now(),
        before: None,
        existed: false,
        targets: Vec::new(),
    });
    app.input
        .set("and make the tool output a rail instead of a box".to_owned());
    app.spinner = 5;
    let body = capture(&mut app, 100, 34);
    write("01-working-session", &body);
}

/// The same conversation with a drag: the highlighted run and the copy.
#[test]
fn mockup_b_selection() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.session
        .messages
        .push(Message::new(Role::User, "what changed in the transcript?"));
    app.session.messages.push(Message::new(
        Role::Assistant,
        "The transcript now paints its own selection.\nDrag across a reply and it copies on release.\nA plain click still opens a tool result.",
    ));
    // Draw once so the transcript publishes its area, then select two rows.
    let mut terminal = Terminal::new(TestBackend::new(88, 20)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, &mut app))
        .unwrap();
    let area = app.transcript_area.expect("area");
    app.text_selection = Some(TextSelection {
        anchor: (app.scroll + 4, 0),
        head: (app.scroll + 5, area.width.saturating_sub(1)),
    });
    let body = capture(&mut app, 88, 20);
    write("02-selection", &body);
    println!("copied selection: {:?}", app.selection_text);
}

/// The connect dialog as the docked box, on the provider stage.
#[test]
fn mockup_c_connect_box() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.session
        .messages
        .push(Message::new(Role::User, "connect my own endpoint"));
    app.session.messages.push(Message::new(
        Role::Assistant,
        "Run /provider connect: the box opens above the composer and the \
         conversation stays visible while you pick a provider.",
    ));
    app.begin_connect();
    let body = capture(&mut app, 96, 28);
    write("03-connect-providers", &body);
}

/// The connect box on the three-field add-provider form.
#[test]
fn mockup_d_connect_add_provider() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.begin_connect();
    if let Some(connect) = app.connect_state_mut() {
        connect.stage = crate::app::ConnectStage::AddProvider;
        connect.custom_name = "local-vllm".to_owned();
        connect.custom_endpoint = "http://127.0.0.1:8000/v1".to_owned();
        connect.custom_token = "sk-local".to_owned();
        connect.add_provider_field = crate::app::AddProviderField::CompletionUrl;
    }
    let body = capture(&mut app, 96, 28);
    write("04-connect-add-provider", &body);
}

/// A failed request counting its retry down.
#[test]
fn mockup_e_retry_footer() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.session
        .messages
        .push(Message::new(Role::User, "summarize the diff"));
    app.retry = Some(crate::app::RetryNotice {
        attempt: 2,
        delay_secs: 9,
        reason: "provider returned 502: upstream temporarily unavailable".to_owned(),
        since: std::time::Instant::now() - std::time::Duration::from_secs(6),
    });
    let body = capture(&mut app, 96, 14);
    write("05-retry-footer", &body);
}

/// Full and compact music layouts alongside the real prompt/footer.
#[test]
fn mockup_f_music_layouts() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.music_enabled = true;
    app.music.open = true;
    app.music.focused = true;
    app.music.state = crate::music::PlaybackState::Paused;
    app.music.current = Some(crate::music::Track {
        title: "A late night listening session".to_owned(),
        path: std::path::PathBuf::new(),
        duration_secs: Some(245),
    });
    app.music.queue.extend([
        "Nujabes - Feather".to_owned(),
        "Khruangbin - Friday Morning".to_owned(),
        "Bonobo - Cirrus".to_owned(),
    ]);
    app.input.set("Keep the music separate from this prompt.");
    for (name, width, height) in [
        ("06-music-desktop", 140, 36),
        ("07-music-medium", 100, 24),
        ("08-music-compact", 86, 16),
    ] {
        let body = capture(&mut app, width, height);
        write(name, &body);
    }
}

/// Protocol/auth form at desktop and short-terminal sizes.
#[test]
fn mockup_g_provider_selectors() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.begin_connect();
    let connect = app.connect_state_mut().unwrap();
    connect.stage = crate::app::ConnectStage::AddProvider;
    connect.custom_name = "Example API".to_owned();
    connect.custom_endpoint = "https://example.test/v1".to_owned();
    connect.custom_protocol = crate::config::Protocol::Responses;
    connect.custom_auth = crate::config::AuthKind::XApiKey;
    connect.custom_token = "example-key".to_owned();
    connect.add_provider_field = crate::app::AddProviderField::Protocol;
    for (name, width, height) in [
        ("09-provider-protocol", 120, 32),
        ("10-provider-short", 80, 18),
    ] {
        if height < 20 {
            app.connect_state_mut().unwrap().add_provider_field =
                crate::app::AddProviderField::Authentication;
        }
        let body = capture(&mut app, width, height);
        write(name, &body);
    }
}

/// Reading history: the footer rule carries the "↓ N more · ctrl+end" hint.
#[test]
fn mockup_h_scrolled_back() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    for index in 0..30 {
        app.session.messages.push(Message::new(
            Role::User,
            format!("step {index}: keep going on the transcript perf work"),
        ));
        app.session.messages.push(Message::new(
            Role::Assistant,
            "Done — the window now only materializes the rows it shows.",
        ));
    }
    app.follow_tail = false;
    app.scroll = 20;
    let body = capture(&mut app, 96, 24);
    write("11-scrolled-back", &body);
}

/// The same kind of screen with the decoration governed down: the rule above
/// the prompt goes flat and the selected row holds one color.
#[test]
fn mockup_i_governed_frame() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.session.messages.push(Message::new(
        Role::User,
        "what does the slow path look like?",
    ));
    app.session.messages.push(Message::new(
        Role::Assistant,
        "The rule above the prompt goes flat, the selected row holds one color, and the sky stops sliding.",
    ));
    // The settings popup always has rows, so its selected row shows the flat
    // highlight a governed frame draws.
    app.command("/settings");
    app.settings_index = 2;
    let body = crate::perf::with_motion(crate::perf::Motion::Calm, || capture(&mut app, 96, 24));
    write("12-governed-frame", &body);
}

/// The post-update changelog popup on the shipped changelog.
#[test]
fn mockup_j_changelog() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.changelog = crate::app::ChangeLogView::for_current_version();
    let body = capture(&mut app, 100, 34);
    write("13-changelog", &body);
}

/// The landing page: identity, state, and the keys that start a session.
#[test]
fn mockup_k_landing() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    let body = capture(&mut app, 100, 30);
    write("14-landing", &body);
}

/// The help window, now drawn by the shared modal component.
#[test]
fn mockup_l_help() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.show_help = true;
    let body = capture(&mut app, 100, 30);
    write("15-help", &body);
}

/// `/stats`: the spend ledger in the same window shape as the other modals.
#[test]
fn mockup_m_stats() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.command("/stats");
    let body = capture(&mut app, 100, 30);
    write("16-stats", &body);
}

/// A narrow terminal: the app bar, the status row and the prompt all have to
/// shed segments without overlapping.
#[test]
fn mockup_n_narrow() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.session.messages.push(Message::new(
        crate::session::Role::User,
        "summarize the last commit in one line",
    ));
    app.session.messages.push(Message::new(
        crate::session::Role::Assistant,
        "The parser now keeps hunk headers on an insertion or deletion.",
    ));
    app.retry = Some(crate::app::RetryNotice {
        attempt: 2,
        delay_secs: 9,
        reason: "provider returned 502: upstream temporarily unavailable".to_owned(),
        since: std::time::Instant::now(),
    });
    let body = capture(&mut app, 58, 18);
    write("17-narrow", &body);
}

/// A conversation with the thinking it took: the raw lines while it streams,
/// then one line naming the duration.
#[test]
fn mockup_q_thought_duration() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.session.messages.push(Message::new(
        Role::User,
        "why is the retry countdown stuck?",
    ));
    let mut reply = Message::new(
        Role::Assistant,
        "The footer counted the wait from its own copy of the delay, so the number never moved.",
    );
    reply.reasoning =
        "The footer shows a countdown, so it must read the retry notice.\nLet me check what it owns."
            .to_owned();
    reply.reasoning_ms = Some(20_400);
    app.session.messages.push(reply);
    let body = capture(&mut app, 96, 18);
    write("20-thought-duration", &body);
}

/// The settings popup with the network rows: HTTP/2, proxy, custom CA and
/// extra headers under the two connection rows.
#[test]
fn mockup_r_network_settings() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.command("/settings");
    app.open_settings_page(crate::app::SettingsPage::Connection);
    app.settings_index = 4;
    let body = capture(&mut app, 96, 32);
    write("21-network-settings", &body);
}

/// The behavior page and the integrations page, so both read at a glance.
#[test]
fn mockup_t_behavior_and_integrations() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.command("/settings");
    app.open_settings_page(crate::app::SettingsPage::Behavior);
    app.settings_index = 4;
    let body = capture(&mut app, 96, 26);
    write("23-behavior-settings", &body);
    app.open_settings_page(crate::app::SettingsPage::Integrations);
    app.settings_index = 1;
    let body = capture(&mut app, 96, 26);
    write("24-integrations-settings", &body);
}

/// The typed-value editor over the settings popup, mid-edit.
#[test]
fn mockup_s_setting_editor() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.command("/settings");
    app.open_settings_page(crate::app::SettingsPage::Connection);
    app.settings_index = 2;
    app.handle_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Enter,
        crossterm::event::KeyModifiers::NONE,
    ));
    if let Some(edit) = app.setting_edit.as_mut() {
        edit.input.set("https://ai.coffeevps.com/rp/v1".to_owned());
    }
    let body = capture(&mut app, 100, 30);
    write("22-setting-editor", &body);
}

/// The color editor `/settings` → Customize opens, with two roles edited.
#[test]
fn mockup_p_customize() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.open_customize();
    crate::theme::set_custom("accent", ratatui::style::Color::Rgb(247, 160, 114));
    crate::theme::set_custom("accent2", ratatui::style::Color::Rgb(140, 220, 200));
    app.customize_index = 1;
    let body = capture(&mut app, 100, 30);
    write("19-customize", &body);
    crate::theme::load_custom(&std::collections::BTreeMap::new());
}

/// The command palette docked above the prompt, and the progress panel with
/// live tasks: the two rows the dock owns in the new shell.
#[test]
fn mockup_o_palette_and_tasks() {
    if !enabled() {
        return;
    }
    let mut app = crate::app::test_app();
    app.session.messages.push(Message::new(
        crate::session::Role::User,
        "rebuild the transcript windowing",
    ));
    app.input.set("/".to_owned());
    app.session.tasks = (0..3)
        .map(|index| crate::session::TaskState {
            text: format!("task {} of the redesign", index + 1),
            done: index == 0,
        })
        .collect();
    let body = capture(&mut app, 96, 30);
    write("18-palette-tasks", &body);
}
