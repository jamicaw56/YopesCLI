//! The landing page: identity, the state that needs fixing, and the keys that
//! open everything else. It is the whole transcript while a session is empty.

use super::*;

/// One two-column landing-page hint. These labels are ASCII, so fixed-width
/// formatting keeps both columns aligned without another layout pass.
fn landing_hint_row(
    left_key: &'static str,
    left_action: &'static str,
    right_key: &'static str,
    right_action: &'static str,
) -> Line<'static> {
    let mut spans = key_chip(left_key, 11);
    spans.push(Span::styled(
        format!("{left_action:<15}"),
        Style::default().fg(muted()),
    ));
    spans.extend(key_chip(right_key, 12));
    spans.push(Span::styled(
        format!("{right_action:<14}"),
        Style::default().fg(muted()),
    ));
    Line::from(spans)
}

/// How many servers the landing page names before the rest move to `/mcp`.
const MAX_MCP_ROWS: usize = 4;

/// The hero wordmark: block letters, one string per row. The landing page is
/// the one place the brand can be large without competing with a conversation.
const WORDMARK: [&str; 6] = [
    "██╗   ██╗ ██████╗ ██████╗ ███████╗███████╗",
    "╚██╗ ██╔╝██╔═══██╗██╔══██╗██╔════╝██╔════╝",
    " ╚████╔╝ ██║   ██║██████╔╝█████╗  ███████╗",
    "  ╚██╔╝  ██║   ██║██╔═══╝ ██╔══╝  ╚════██║",
    "   ██║   ╚██████╔╝██║     ███████╗███████║",
    "   ╚═╝    ╚═════╝ ╚═╝     ╚══════╝╚══════╝",
];

/// The wordmark at the size the canvas can hold: block letters when there is
/// room for the hero, a one-line mark when the terminal is short or narrow.
fn wordmark(width: u16, height: u16) -> Vec<Line<'static>> {
    if width >= 52 && height >= 22 {
        WORDMARK
            .iter()
            .map(|row| Line::from(gradient(row, accent2(), accent(), true)))
            .collect()
    } else {
        vec![Line::from(gradient("yopes", accent2(), accent(), true))]
    }
}

/// The command that fixes an empty state, and what it does: the arrow and the
/// command carry the accent, the explanation stays quiet.
fn landing_action(command: &'static str, description: &'static str) -> Line<'static> {
    Line::from(vec![
        Span::styled("→ ", Style::default().fg(accent())),
        Span::styled(
            command,
            Style::default().fg(accent2()).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {description}"), Style::default().fg(muted())),
    ])
}

/// The landing page's MCP block: one row per configured server with the state
/// it reached. Read-only: the client snapshot never starts a server here.
///
/// The block is centred line by line, so every row is padded to one width;
/// otherwise a long failure message would drag its columns left of the others.
fn mcp_rows(width: u16) -> Vec<Line<'static>> {
    let report = crate::mcp::report();
    if report.servers.is_empty() && report.problems.is_empty() {
        return Vec::new();
    }
    // Names line up in one column, as long as the longest one stays short.
    let name_width = report
        .servers
        .iter()
        .map(|server| server.name.chars().count())
        .max()
        .unwrap_or(4)
        .clamp(4, 18);
    // What a state may say before it would run past the terminal.
    let tail_width = usize::from(width)
        .saturating_sub(11 + name_width + 2)
        .max(16);
    let mut rows: Vec<(String, String, String, bool)> = Vec::new();
    for (index, server) in report.servers.iter().take(MAX_MCP_ROWS).enumerate() {
        rows.push((
            if index == 0 {
                "mcp".to_owned()
            } else {
                String::new()
            },
            server.name.clone(),
            clip_to(&server.detail(), tail_width),
            server.is_failure(),
        ));
    }
    let hidden = report.servers.len().saturating_sub(MAX_MCP_ROWS);
    if hidden > 0 {
        rows.push((
            String::new(),
            String::new(),
            format!("+{hidden} more · /mcp"),
            false,
        ));
    }
    // A broken config file has to speak for itself: no server row can carry it.
    if let Some(problem) = report.problems.first() {
        rows.push((
            if report.servers.is_empty() {
                "mcp".to_owned()
            } else {
                String::new()
            },
            String::new(),
            format!(
                "config · {}",
                clip_to(problem, tail_width.saturating_sub(9))
            ),
            true,
        ));
    }
    let tail_width = rows
        .iter()
        .map(|(_, _, tail, _)| tail.chars().count())
        .max()
        .unwrap_or(1);
    rows.into_iter()
        .map(|(label, name, tail, failure)| {
            Line::from(vec![
                Span::styled(
                    format!("{label:<11}"),
                    Style::default().fg(accent2()).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{name:<name_width$}", name_width = name_width),
                    Style::default().fg(text()),
                ),
                Span::styled(
                    format!("  {tail:<tail_width$}"),
                    Style::default().fg(if failure { error() } else { muted() }),
                ),
            ])
        })
        .collect()
}

/// One line, at most `width` characters, with an ellipsis when it was cut.
fn clip_to(text: &str, width: usize) -> String {
    let flat = text.replace(['\r', '\n'], " ");
    let mut characters = flat.chars();
    let mut result = characters.by_ref().take(width).collect::<String>();
    if characters.next().is_some() {
        result.pop();
        result.push('…');
    }
    result
}

/// Draw the landing page in the transcript's inner area and publish that area:
/// the ambient sky gets its canvas, and a click lands where it reads.
pub(super) fn draw_landing(frame: &mut Frame, app: &mut App, inner: Rect) {
    app.transcript_area = Some(inner);
    // The landing page has a shape: the brand, the live configuration, then
    // either the one action still missing or the keys that start a session.
    // The old version opened on the model name and hung six hint rows off it,
    // so an unconfigured install read as prose instead of a next step.
    let model = app.backend.model_display();
    let provider = app.backend.provider_label();
    let heading = match (model.is_empty(), provider.is_empty()) {
        (false, _) => Some(model.to_owned()),
        (true, false) => Some(provider.to_owned()),
        (true, true) => None,
    };
    let hero = wordmark(inner.width, inner.height);
    let hero_rows = hero.len();
    let mut welcome = hero;
    welcome.push(Line::raw(""));
    welcome.push(Line::styled(
        "A quiet place to think out loud.",
        Style::default().fg(text()),
    ));
    welcome.push(Line::raw(""));
    if let Some(heading) = heading {
        welcome.push(Line::from(gradient(&heading, accent2(), accent(), true)));
    }
    welcome.push(Line::styled(
        workspace_label(app.working_dir()),
        Style::default().fg(dim()),
    ));
    // Servers the config lists, with the state each one reached: the landing
    // page is where a failed connection shows up without a command.
    let mcp = mcp_rows(inner.width);
    if !mcp.is_empty() {
        welcome.push(Line::raw(""));
        welcome.extend(mcp);
    }
    welcome.push(Line::raw(""));
    // One state line, then the command that fixes it: an empty state that only
    // describes the problem makes the reader hunt for the fix.
    if !app.backend.is_configured() {
        welcome.push(Line::styled(
            "● no provider configured",
            Style::default().fg(warning()).add_modifier(Modifier::BOLD),
        ));
        welcome.push(landing_action("/provider connect", "add your own endpoint"));
    } else if app.backend.model().is_empty() {
        welcome.push(Line::styled(
            "● no model selected",
            Style::default().fg(warning()).add_modifier(Modifier::BOLD),
        ));
        welcome.push(landing_action("/models", "choose a model"));
    } else {
        welcome.push(Line::styled(
            "Type a message to begin.",
            Style::default().fg(muted()),
        ));
    }
    welcome.push(Line::raw(""));
    welcome.push(Line::styled(
        "quick keys",
        Style::default().fg(accent2()).add_modifier(Modifier::BOLD),
    ));
    welcome.extend([
        landing_hint_row("Alt+H", "sessions", "/", "commands"),
        landing_hint_row("Enter", "send", "Alt+Enter", "new line"),
        landing_hint_row("Tab", "mode", "Shift+Tab", "permissions"),
        landing_hint_row("Ctrl+T", "new tab", "Alt+1-9", "switch tabs"),
        landing_hint_row("Ctrl+N", "new session", "Ctrl+R", "rename"),
        landing_hint_row("Ctrl+G", "paste image", "F1", "all shortcuts"),
    ]);
    // A full hero needs six rows; on a canvas that cannot hold the page it
    // folds back to the one-line mark before the hints start clipping.
    if welcome.len() > usize::from(inner.height) && hero_rows > 1 {
        welcome.splice(
            ..hero_rows,
            [Line::from(gradient("yopes", accent2(), accent(), true))],
        );
    }
    // Centred in the canvas rather than pinned to its top: the start screen is
    // a page, and a page floating above a void reads as a rendering bug.
    let top = usize::from(inner.height).saturating_sub(welcome.len()) / 2;
    let mut block = vec![Line::raw(""); top];
    block.extend(welcome);
    frame.render_widget(Paragraph::new(block).alignment(Alignment::Center), inner);
}

#[cfg(test)]
mod tests {
    use super::wordmark;

    /// The hero needs six rows and (just over) fifty columns; anything less
    /// gets the one-line mark so the hints never fall off the page.
    #[test]
    fn the_hero_folds_to_one_line_when_the_canvas_is_short() {
        assert_eq!(wordmark(96, 40).len(), 6);
        assert_eq!(wordmark(96, 12).len(), 1);
        assert_eq!(wordmark(40, 40).len(), 1);
    }
}
