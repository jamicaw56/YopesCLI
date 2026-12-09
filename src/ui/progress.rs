//! The task checklist above the prompt. The window follows the first
//! unfinished task; the mouse wheel sets an explicit offset.

use super::*;

pub(super) fn draw_progress(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.width < 20 {
        return;
    }
    app.progress_row = Some(area.y);
    app.progress_area = Some((area.x, area.y, area.width, area.height));
    let inner = padded(area, 2);
    let marker = if app.progress_collapsed { "▸" } else { "▾" };
    let total = app.session.tasks.len();
    let done = app.session.tasks.iter().filter(|task| task.done).count();

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut scrolled = false;
    if !app.progress_collapsed {
        if area.height < 3 {
            return;
        }
        let visible = usize::from(inner.height).saturating_sub(1).max(1);
        let active = app
            .session
            .tasks
            .iter()
            .position(|task| !task.done)
            .unwrap_or(total.saturating_sub(1));
        let maximum = total.saturating_sub(visible);
        let start = match app.progress_scroll {
            Some(offset) => offset.min(maximum),
            None => active
                .saturating_add(1)
                .saturating_sub(visible)
                .min(maximum),
        };
        app.progress_start = start;
        scrolled = maximum > 0;
        for (index, task) in app
            .session
            .tasks
            .iter()
            .enumerate()
            .skip(start)
            .take(visible)
        {
            let (mark, mark_color) = if task.done {
                ("✓", added())
            } else if index == active {
                ("▶", accent2())
            } else {
                ("○", accent())
            };
            lines.push(Line::from(vec![
                Span::styled(format!("{mark} "), Style::default().fg(mark_color)),
                Span::styled(
                    task.text.clone(),
                    Style::default().fg(if task.done { muted() } else { text() }),
                ),
            ]));
        }
    }

    // The title row carries a tiny progress meter: done and open boxes side
    // by side, so the ratio reads at a glance before the words.
    let meter = {
        let done_boxes = "■".repeat(done.min(6));
        let open_boxes = "□".repeat(total.min(6).saturating_sub(done));
        let mut spans = Vec::new();
        if !done_boxes.is_empty() {
            spans.push(Span::styled(done_boxes, Style::default().fg(added())));
        }
        if !open_boxes.is_empty() {
            spans.push(Span::styled(open_boxes, Style::default().fg(dim())));
        }
        if total > 6 {
            spans.push(Span::styled(
                format!(" +{}", total - 6),
                Style::default().fg(muted()),
            ));
        }
        spans
    };
    let mut title = vec![
        Span::styled(format!("{marker} "), Style::default().fg(dim())),
        Span::styled(
            "progress ",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("{done}/{total}"),
            Style::default().fg(text()).add_modifier(Modifier::BOLD),
        ),
    ];
    if !meter.is_empty() {
        title.push(Span::styled("  ", Style::default()));
        title.extend(meter);
    }
    title.push(Span::styled(
        if scrolled {
            " · wheel to scroll · click to fold"
        } else {
            " · click to fold"
        },
        Style::default().fg(dim()),
    ));
    lines.insert(0, Line::from(title));
    frame.render_widget(Paragraph::new(lines), inner);
}
