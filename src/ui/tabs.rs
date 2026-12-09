//! The session tab row: one chip per session, the active one lit.

use super::*;

/// The session tabs, on their own row under the header.
///
/// The row belongs to the tabs alone: the permission badge and the context
/// load stay in the footer, so a bar full of sessions never squeezes them.
pub(super) fn draw_tab_bar(frame: &mut Frame, app: &mut App, area: Rect) {
    let inner = padded(area, 2);
    if inner.width < 12 {
        return;
    }
    let sep_w: u16 = 3; // " │ " between two tabs
    let close_w: u16 = 2; // " ×" after each tab label
    let plus_w: u16 = 3; // " +" opens a tab
    let prefix_w: u16 = 2; // the active rail, blank on the other tabs

    let tab_count = app.tab_count();
    let markers: Vec<String> = (0..tab_count)
        .map(|index| {
            if app.tab_streaming(index) {
                format!("{LIVE_DOT} ")
            } else if app.tab_busy(index) {
                "! ".to_owned()
            } else {
                String::new()
            }
        })
        .collect();
    let labels: Vec<String> = (0..tab_count)
        .map(|index| format!("{} {}", index + 1, app.tab_title(index)))
        .collect();
    let marker_w = |index: usize| UnicodeWidthStr::width(markers[index].as_str()) as u16;
    let tab_w = |index: usize, label: &str| -> u16 {
        prefix_w + marker_w(index) + UnicodeWidthStr::width(label) as u16 + close_w
    };
    let seps = sep_w * tab_count.saturating_sub(1) as u16;
    let full: u16 = (0..tab_count)
        .map(|index| tab_w(index, &labels[index]))
        .sum::<u16>()
        + seps;
    let smallest: u16 = (0..tab_count).map(|index| tab_w(index, "9")).sum::<u16>() + seps;

    // The labels shrink to the tab numbers before any tab drops from the row.
    // The active tab earns twice the share, so its title stays readable.
    let active = app.tab_index();
    let mut labels = labels;
    let budget = inner.width.saturating_sub(plus_w);
    if full > budget {
        let shareable = budget.saturating_sub(smallest);
        let per_tab = if tab_count > 0 {
            usize::from(shareable / tab_count as u16)
        } else {
            0
        };
        for (index, label) in labels.iter_mut().enumerate() {
            let cells = if index == active {
                per_tab.saturating_mul(2)
            } else {
                per_tab
            };
            *label = truncate(label, cells.max(1));
        }
    }

    // Fit the tabs left to right, dropping the last ones when even the shrunk
    // labels do not fit: a `+N` count names what went. The widths add up to the
    // row, so the hit-boxes below land on real screen columns.
    let mut shown = tab_count;
    let mut used = 0u16;
    for (index, label) in labels.iter().enumerate() {
        let sep = if index > 0 { sep_w } else { 0 };
        let w = sep + tab_w(index, label);
        if used + w > budget {
            shown = index;
            break;
        }
        used += w;
    }
    let overflow = tab_count - shown;

    // Session tabs: a turning ring while a tab streams, `!` when it wants a
    // decision. Click or Alt+1..9 to switch; the active one is accent + bold.
    app.tab_hits.clear();
    app.tab_close_hits.clear();
    app.tab_new_hit = None;
    let row = inner.y;
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut cursor = inner.x;
    for index in 0..shown {
        if index > 0 {
            spans.push(Span::styled(" │ ", Style::default().fg(dim())));
            cursor += sep_w;
        }
        // The active session owns a rail instead of a brighter word alone: a
        // tab row reads as a set of chips, one of them lit.
        let prefix = if index == active { "▌ " } else { "  " };
        spans.push(Span::styled(
            prefix,
            Style::default().fg(if index == active { accent() } else { dim() }),
        ));
        cursor += prefix_w;
        if !markers[index].is_empty() {
            let marker_style = if app.tab_busy(index) && !app.tab_streaming(index) {
                Style::default().fg(warning()).add_modifier(Modifier::BOLD)
            } else if app.tab_streaming(index) {
                // A streaming tab breathes instead of spinning: the tab row
                // never reflows while requests run in the background.
                breathe(app.spinner, dim(), accent())
            } else {
                Style::default().fg(accent())
            };
            spans.push(Span::styled(markers[index].clone(), marker_style));
            cursor += marker_w(index);
        }
        let style = if index == active {
            Style::default().fg(accent()).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(muted())
        };
        let label_w = UnicodeWidthStr::width(labels[index].as_str()) as u16;
        spans.push(Span::styled(labels[index].clone(), style));
        app.tab_hits.push((cursor, cursor + label_w, row, index));
        cursor += label_w;
        // `×` after each label: mouse users close that tab without switching.
        spans.push(Span::styled(" ×", Style::default().fg(dim())));
        app.tab_close_hits
            .push((cursor, cursor + close_w, row, index));
        cursor += close_w;
    }
    if shown == tab_count {
        spans.push(Span::styled(
            " +",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ));
        let start = cursor;
        app.tab_new_hit = Some((start + 1, start + plus_w, row));
    } else {
        // Hidden tabs are never silent: the count says what did not fit, and
        // Alt+1..9 still reaches every one of them.
        spans.push(Span::styled(
            format!(" +{overflow}"),
            Style::default().fg(dim()),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), inner);
}
