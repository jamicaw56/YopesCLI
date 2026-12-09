//! Text measurement and reshaping: every panel counts cells with the same
//! rules the renderer uses, so hit boxes, scroll offsets and hints agree with
//! what actually lands on screen.

use ratatui::text::Span;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(crate) fn spans_width(spans: &[Span<'_>]) -> usize {
    spans
        .iter()
        .map(|span| UnicodeWidthStr::width(span.content.as_ref()))
        .sum()
}

/// Cut `text` to `width` display columns, ending on an ellipsis when it no
/// longer fits. Grapheme-aware, so CJK and emoji are never split mid-glyph.
pub(super) fn truncate(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(text) <= width {
        return text.to_owned();
    }
    let mut result = String::new();
    let mut used = 0usize;
    for grapheme in text.graphemes(true) {
        let cells = UnicodeWidthStr::width(grapheme);
        if used + cells + 1 > width {
            break;
        }
        result.push_str(grapheme);
        used += cells;
    }
    result.push('…');
    result
}

// ponytail: 4-space tab stops; add configurable tab size if user settings support it.
/// Tabs become spaces and carriage returns are stripped: ratatui has no tab stops
/// and raw `\r` desyncs cursor position in terminal cells.
pub(super) fn normalize_line(line: &str) -> String {
    let mut output = String::with_capacity(line.len());
    let mut column = 0;
    for ch in line.chars() {
        if ch == '\r' {
            continue;
        }
        if ch == '\t' {
            let spaces = 4 - column % 4;
            output.push_str(&" ".repeat(spaces));
            column += spaces;
        } else {
            output.push(ch);
            column += UnicodeWidthChar::width(ch).unwrap_or(0);
        }
    }
    output
}

/// Pad `text` with spaces to `width` display columns, so CJK and emoji
/// align like ASCII does.
#[cfg(test)]
pub(super) fn pad_to(text: &str, width: usize) -> String {
    let display = UnicodeWidthStr::width(text);
    if display >= width {
        text.to_owned()
    } else {
        format!("{text}{}", " ".repeat(width - display))
    }
}

/// Fit `text` to exactly `width` columns: truncates with ellipsis if longer,
/// pads with spaces if shorter.
pub(super) fn fit_to(text: &str, width: usize) -> String {
    let truncated = truncate(text, width);
    let display = UnicodeWidthStr::width(truncated.as_str());
    if display >= width {
        truncated
    } else {
        format!("{truncated}{}", " ".repeat(width - display))
    }
}

pub(super) fn wrapped_line_count(text: &str, width: u16) -> usize {
    let width = usize::from(width).max(1);
    text.split('\n').map(|line| wrapped_rows(line, width)).sum()
}

/// The cell width ratatui gives one grapheme; see ratatui-core's `CellWidth`.
fn grapheme_width(grapheme: &str) -> usize {
    let width = grapheme.width();
    // Halfwidth katakana dakuten/handakuten are zero-width by Unicode but a
    // cell each in a terminal, and ratatui widens them to match.
    let marks = grapheme
        .chars()
        .filter(|character| matches!(character, '\u{FF9E}' | '\u{FF9F}'))
        .count();
    width + marks
}

/// Whether ratatui's wrapper treats a grapheme as whitespace. A zero-width
/// space counts, a no-break space does not.
fn grapheme_is_whitespace(grapheme: &str) -> bool {
    grapheme == "\u{200b}" || grapheme.chars().all(char::is_whitespace) && grapheme != "\u{00a0}"
}

/// Rows ratatui's `WordWrapper { trim: false }` renders for one logical line.
///
/// A port of `process_input` from ratatui-core's `reflow`: greedy word wrap,
/// with a word longer than the width split across rows. Every caller in this
/// crate wraps with `trim: false`, which is the only mode ported here. The
/// transcript's scroll offset, its click map and its "N more lines" counts all
/// come from this number, so it has to equal what `Paragraph` actually paints
/// — a small disagreement leaves the tail floating above the prompt with blank
/// rows under it. `wrapped_counts_match_what_the_renderer_paints` holds it to
/// that.
fn wrapped_rows(line: &str, width: usize) -> usize {
    let width = width.max(1);
    // Control characters never reach the wrapper: `Span::styled_graphemes`
    // drops the graphemes that contain them, so they cost no width here.
    let graphemes: Vec<&str> = line
        .graphemes(true)
        .filter(|grapheme| !grapheme.contains(char::is_control))
        .collect();
    let mut rows = 0usize;
    let mut line_width = 0usize;
    let mut word_width = 0usize;
    let mut whitespace_width = 0usize;
    // The wrapper's own buffers, kept as counts: the graphemes themselves
    // only matter for their widths once the row count is the only question.
    let mut pending_line = 0usize;
    let mut pending_word = 0usize;
    let mut pending_whitespace: std::collections::VecDeque<usize> =
        std::collections::VecDeque::new();
    let mut non_whitespace_previous = false;

    for grapheme in graphemes {
        let is_whitespace = grapheme_is_whitespace(grapheme);
        let symbol_width = grapheme_width(grapheme);
        if symbol_width > width {
            continue;
        }

        let word_found = non_whitespace_previous && is_whitespace;
        let untrimmed_overflow =
            pending_line == 0 && word_width + whitespace_width + symbol_width > width;
        if word_found || untrimmed_overflow {
            // `trim` is false, so the whitespace before a word always lands on
            // the line the word is measured on.
            pending_line += pending_whitespace.len();
            line_width += whitespace_width;
            pending_line += pending_word;
            line_width += word_width;
            pending_whitespace.clear();
            whitespace_width = 0;
            word_width = 0;
            pending_word = 0;
        }

        let line_full = line_width >= width;
        let pending_word_overflow =
            symbol_width > 0 && line_width + whitespace_width + word_width >= width;
        if line_full || pending_word_overflow {
            rows += 1;
            let mut remaining = width.saturating_sub(line_width);
            line_width = 0;
            pending_line = 0;
            // Whitespace that still fits the row that just ended is spent on
            // it; the rest wraps to the next row.
            while let Some(&front) = pending_whitespace.front() {
                if front > remaining {
                    break;
                }
                whitespace_width -= front;
                remaining -= front;
                pending_whitespace.pop_front();
            }
            if is_whitespace && pending_whitespace.is_empty() {
                continue;
            }
        }

        if is_whitespace {
            whitespace_width += symbol_width;
            pending_whitespace.push_back(symbol_width);
        } else {
            word_width += symbol_width;
            pending_word += 1;
        }
        non_whitespace_previous = !is_whitespace;
    }

    // The rest of the line: its pending whitespace and last word. The wrapper
    // pushes that as one final row, and pushes a single empty row when the
    // line had nothing to paint at all.
    let total = rows + usize::from(pending_line + pending_whitespace.len() + pending_word > 0);
    total.max(1)
}
