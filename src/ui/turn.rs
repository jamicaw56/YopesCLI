//! One turn's chrome: the rule that separates speakers, the folded reasoning
//! line, and the reply tail that keeps the viewport on the newest text.

use super::*;

/// The stats a finished reply carries: tokens out, then how long.
pub(super) fn usage_label(usage: Usage) -> String {
    let mut text = format!("out {}", format_tokens(usage.completion_tokens));
    let seconds = usage.elapsed_ms as f64 / 1000.0;
    if usage.elapsed_ms > 0 {
        text.push_str(&format!(" · {seconds:.1}s"));
    }
    if usage.ttft_ms > 0 {
        text.push_str(&format!(" · rtt {}", format_rtt(usage.ttft_ms)));
    }
    if let Some(rate) = usage.tokens_per_second() {
        text.push_str(&format!(" · {rate:.0} t/s"));
    }
    text
}

/// A hairline that fades from `from` to `to` along its length, drawn in a
/// dozen bands: a rule that stops dead at the edge reads as a wall, one that
/// sinks into the backdrop reads as light.
pub(super) fn fade_rule(fill: usize, from: Color, to: Color) -> Vec<Span<'static>> {
    const BANDS: usize = 12;
    if fill == 0 {
        return Vec::new();
    }
    let bands = fill.min(BANDS);
    let mut spans = Vec::with_capacity(bands);
    let mut used = 0usize;
    for band in 1..=bands {
        let cells = fill * band / bands - used;
        used += cells;
        let style = Style::default().fg(blend(from, to, band * 100 / bands));
        spans.push(Span::styled("─".repeat(cells), style));
    }
    spans
}

/// A turn header: the speaker's rail, the name, then a rule that runs to the
/// edge. A finished reply's stats ride the rule's right end, where they belong
/// to the turn instead of floating under it as one more faint line.
///
/// The rule replaces the blank row that used to separate turns: the same
/// amount of screen, but the boundary between one voice and the next is now
/// visible at a glance.
pub(super) fn turn_header(
    role: &str,
    width: u16,
    rail: Color,
    meta: Option<String>,
) -> Line<'static> {
    let role_width = UnicodeWidthStr::width(role);
    let head = 2 + role_width + 1; // "▌ " + role + " "
    let meta =
        meta.filter(|meta| UnicodeWidthStr::width(meta.as_str()) + head + 6 <= usize::from(width));
    let meta_cost = meta
        .as_ref()
        .map(|meta| 1 + UnicodeWidthStr::width(meta.as_str()))
        .unwrap_or(0);
    let fill = usize::from(width).saturating_sub(head + meta_cost);
    let mut spans = vec![
        Span::styled("▌ ", Style::default().fg(rail)),
        Span::styled(
            role.to_owned(),
            Style::default().fg(text()).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ", Style::default().fg(dim())),
    ];
    if fill > 0 {
        spans.extend(fade_rule(
            fill,
            dim(),
            backdrop_base(&crate::theme::current()),
        ));
    }
    if let Some(meta) = meta {
        spans.push(Span::styled(" ", Style::default().fg(dim())));
        spans.push(Span::styled(meta, Style::default().fg(muted())));
    }
    Line::from(spans)
}

/// Lines of thinking shown while streaming; older lines collapse into a
/// summary so long reasoning does not re-wrap the whole transcript per frame.
const STREAMING_REASONING_LINES: usize = 24;

/// Reply characters parsed for markdown while the message streams. The
/// viewport follows the tail while a reply streams, so the earlier text sits
/// above the fold anyway; re-parsing it on every frame is the lag.
const STREAMING_MARKDOWN_CHARS: usize = 8000;

/// The tail of a streaming reply, cut forward to a character boundary.
pub(super) fn streaming_tail(content: &str) -> &str {
    if content.len() <= STREAMING_MARKDOWN_CHARS {
        return content;
    }
    let mut cut = content.len() - STREAMING_MARKDOWN_CHARS;
    while !content.is_char_boundary(cut) {
        cut += 1;
    }
    &content[cut..]
}

/// Thinking above a reply: every dim line while streaming or expanded, and
/// after the reply a single summary that the expand set can open back up.
pub(super) fn reasoning_lines(
    message: &Message,
    streaming: bool,
    expanded: bool,
) -> Vec<Line<'static>> {
    let lines: Vec<&str> = message
        .reasoning
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return Vec::new();
    }
    if streaming || expanded {
        let style = Style::default().fg(muted());
        let hidden = lines.len().saturating_sub(STREAMING_REASONING_LINES);
        let show_hidden = streaming && hidden > 0 && !expanded;
        let start = if show_hidden { hidden } else { 0 };
        let mut output: Vec<Line<'static>> = Vec::new();
        if show_hidden {
            output.push(Line::from(vec![
                Span::styled("│ ", Style::default().fg(muted())),
                Span::styled(format!("… {hidden} earlier lines of thinking"), style),
            ]));
        }
        // A fenced block in the thinking is drawn as a code box instead of raw
        // backticks, so a model that sketches code mid-thought reads as code.
        let mut in_code = false;
        for line in &lines[start..] {
            if let Some(language) = line.trim_start().strip_prefix("```") {
                let opening = !in_code;
                in_code = opening;
                let language = language.trim();
                let head = match (opening, language.is_empty()) {
                    (true, true) => "╭─ code".to_owned(),
                    (true, false) => format!("╭─ {language}"),
                    (false, _) => "╰─".to_owned(),
                };
                output.push(Line::from(vec![
                    Span::styled("│ ", Style::default().fg(muted())),
                    Span::styled(head, Style::default().fg(code())),
                ]));
                continue;
            }
            let mut spans = vec![Span::styled("│ ", Style::default().fg(muted()))];
            if in_code {
                spans.push(Span::styled("│ ", Style::default().fg(dim())));
                spans.push(Span::styled(
                    (*line).to_owned(),
                    Style::default().fg(code()),
                ));
            } else {
                spans.push(Span::styled((*line).to_owned(), style));
            }
            output.push(Line::from(spans));
        }
        return output;
    }
    // A finished reply folds the whole thought into one line: the reader asked
    // for the time it took, not for the transcript of the deliberation.
    let label = thought_label(message.reasoning_ms);
    let text = if lines.len() > 2 {
        format!("{label} · {} lines", lines.len())
    } else {
        format!("{label} · {}", lines.join(" "))
    };
    vec![Line::from(vec![
        Span::styled("▸ ", Style::default().fg(muted())),
        Span::styled(text, Style::default().fg(muted())),
    ])]
}

/// `Thought for 20s`, or `Thought` when the duration was not recorded (a
/// session saved before timings existed).
pub(super) fn thought_label(ms: Option<u64>) -> String {
    let Some(ms) = ms else {
        return "Thought".to_owned();
    };
    let secs = (ms / 1000).max(1);
    if secs < 60 {
        format!("Thought for {secs}s")
    } else {
        format!("Thought for {}m {}s", secs / 60, secs % 60)
    }
}
