//! The quiet motion vocabulary: a breathing dot, a light sweep across a
//! status word, and the blinking caret. Nothing here reflows a row.

use ratatui::{style::Style, text::Line};

use super::*;

/// The one live-status glyph: a filled dot whose color breathes. Nothing
/// spins and nothing reflows, so a status row keeps its width while it moves.
pub(super) const LIVE_DOT: &str = "●";

/// A breathing color on the 100ms ticker: from `base` to `bright` and back
/// over about a second.
///
/// This is what replaced the braille spinner: a live row reads as alive from
/// its light, not from a rotating glyph that drags the eye to the left edge
/// of every line it touches.
///
/// A governed frame holds the breath at its brightest instead of stepping it:
/// the row still points at what is running, without asking for a repaint.
pub(super) fn breathe(step: usize, base: Color, bright: Color) -> Style {
    if motion() >= Motion::Calm {
        return Style::default().fg(blend(base, bright, 70));
    }
    let phase = (step % 14) as f32 / 14.0 * std::f32::consts::TAU;
    let wave = (phase.sin() * 0.5 + 0.5) * 100.0;
    Style::default().fg(blend(base, bright, wave as usize))
}

/// A sweep of light crossing `text`, one pass every couple of seconds: each
/// glyph is blended toward `bright` by how close it sits to a head that
/// travels the string.
///
/// The words stay where they are and only their color moves, so a thinking
/// line has momentum without the spinner's churn.
pub(super) fn shimmer(text: &str, step: usize, base: Color, bright: Color) -> Vec<Span<'static>> {
    // A governed frame paints the label flat: same words, one span, no blend
    // per character.
    if motion() >= Motion::Calm {
        return vec![Span::styled(text.to_owned(), Style::default().fg(base))];
    }
    // Four quiet cells ahead of the text, so the sweep starts off the first
    // glyph instead of lighting it up from nothing.
    let lead = 4usize;
    let length = text.chars().count();
    let period = length + lead + 6;
    let head = (step / 2) % period;
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(length);
    let mut run = String::new();
    let mut run_style = Style::default().fg(base);
    for (index, character) in text.chars().enumerate() {
        let distance = (index + lead).abs_diff(head);
        // A three-cell gradient: full, two thirds, one third, then back to
        // the base color, which keeps the sweep cheap to blend per frame.
        let style = match distance {
            0 => Style::default().fg(bright),
            1 => Style::default().fg(blend(base, bright, 66)),
            2 => Style::default().fg(blend(base, bright, 33)),
            _ => Style::default().fg(base),
        };
        if style != run_style && !run.is_empty() {
            spans.push(Span::styled(std::mem::take(&mut run), run_style));
        }
        run_style = style;
        run.push(character);
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, run_style));
    }
    spans
}

/// A shimmering status prefix: the breathing dot and a swept label.
pub(super) fn live_label(
    label: &str,
    step: usize,
    base: Color,
    bright: Color,
) -> Vec<Span<'static>> {
    let mut spans = vec![
        Span::styled(LIVE_DOT, breathe(step, base, bright)),
        Span::styled(" ", Style::default().fg(base)),
    ];
    spans.extend(shimmer(label, step, base, bright));
    spans
}

/// The streaming caret alternates on a ~300ms cadence driven by the 100ms
/// ticker, so a quiet stretch of tokens still reads as alive. A governed frame
/// keeps the caret drawn instead of blinking it away, so the row never goes
/// empty while tokens arrive.
pub(super) fn caret(spinner: usize) -> &'static str {
    if perf::motion() >= perf::Motion::Calm {
        return "▌";
    }
    if (spinner / 3) % 2 == 0 { "▌" } else { "" }
}

/// The live "thinking" row: a breathing rail mark and the swept word.
///
/// This is what a stream with no text yet shows instead of a blinking cursor
/// on its own line: the row says what is happening, and its light says the
/// process is alive.
pub(super) fn thinking_line(step: usize) -> Line<'static> {
    let mut spans = vec![Span::styled("▍", breathe(step, dim(), accent()))];
    spans.push(Span::styled(" ", Style::default().fg(dim())));
    spans.extend(shimmer("thinking", step, muted(), accent2()));
    Line::from(spans)
}
