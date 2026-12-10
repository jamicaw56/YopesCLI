use super::*;

pub(super) fn draw_help(frame: &mut Frame, app: &mut App, area: Rect) {
    // Wide enough for the longest key line: the old 68-column window cut
    // descriptions mid-word instead of wrapping or ellipsizing.
    let width = area.width.min(88);
    // Never flush with the screen edges: the app bar, the tabs and the status
    // row stay readable around it, so the help is a window, not a takeover.
    let height = area.height.saturating_sub(4).min(32);
    // The version lives in the help title: `/set` has no room for a command
    // that exists only to print one number.
    let inner = dialog(
        frame,
        dialog_area(area, width, height, 24),
        &format!("help · v{}", crate::update::current_version()),
        " esc close · ↑↓ scroll ",
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines = vec![
        help_section("keys"),
        help_row("enter", "send message"),
        help_row("alt+enter", "new line"),
        help_row("/", "open command palette"),
        help_row("tab", "cycle mode: build · plan · chat / complete command"),
        help_row("shift+tab", "cycle permission: on · yolo · ask"),
        help_row(
            "set tools",
            "permission mode; `dangerous` drops every approval prompt",
        ),
        help_row(
            "/settings",
            "all settings: behavior, appearance, connection, integrations",
        ),
        help_row("↑ ↓", "palette, conversation, or diff"),
        help_row("ctrl+end", "jump back to the newest output"),
        help_row("esc", "stop streaming / interrupt tools / close"),
        help_row("enter", "run the pending tool"),
        help_row("a", "always allow that tool this session"),
        help_row("v", "toggle unified / side-by-side diffs"),
        help_row("drag", "select transcript text; release copies it"),
        help_row("ctrl+v", "paste image / text"),
        help_row("@path", "attach a file to the message"),
        help_row("ctrl+g", "grab image from the clipboard"),
        help_row("right-click", "paste image / text"),
        help_row("click run", "open a subagent's response in the viewer"),
        help_row("ctrl+p", "fold / unfold the progress panel"),
        help_row("ctrl+r", "rename this session"),
        help_row("ctrl+n", "new session"),
        help_row("alt+h", "browse saved sessions"),
        help_row("ctrl+u", "clear input"),
        help_row("ctrl+w", "delete previous word"),
        help_row("ctrl+t", "new tab"),
        help_row("alt+w", "close tab"),
        help_row("alt+←/→", "switch tab"),
        help_row("alt+1-9", "jump to tab"),
        help_row("ctrl+c", "save and quit"),
        Line::raw(""),
        help_section("commands"),
    ];
    for command in COMMANDS {
        // /music is listed only once the player is turned on.
        if command.name == "/music" && !app.music_enabled {
            continue;
        }
        lines.push(help_row(command.display_name(), command.description));
    }
    // The popup scrolls on a short terminal instead of clipping silently.
    let visible = usize::from(inner.height.max(1));
    let max_scroll = lines.len().saturating_sub(visible);
    app.help_scroll = app.help_scroll.min(max_scroll);
    frame.render_widget(
        Paragraph::new(lines).scroll((app.help_scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

pub(super) fn help_section(title: &'static str) -> Line<'static> {
    Line::styled(
        title.to_owned(),
        Style::default()
            .fg(crate::theme::current().accent2)
            .add_modifier(Modifier::BOLD),
    )
}

pub(super) fn help_row(key: impl Into<String>, description: &'static str) -> Line<'static> {
    let key = key.into();
    let mut spans = key_chip(&key, 14);
    spans.push(Span::styled(description, Style::default().fg(muted())));
    Line::from(spans)
}
