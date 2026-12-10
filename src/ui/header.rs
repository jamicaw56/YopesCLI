//! The app bar: the workspace on the left (the brand too, on the landing
//! page), the live model and spend on the right.

use super::*;

pub(super) fn draw_header(frame: &mut Frame, app: &mut App, area: Rect) {
    let inner = padded(area, 2);
    if inner.width < 12 {
        return;
    }
    // The app bar: the product and the workspace on the left, the live model
    // and spend on the right. The old header was one right-aligned line with
    // an empty left half, so the most valuable row on screen said the least.
    let right = header_right(
        app.backend.provider_label(),
        app.backend.model_display(),
        &app.spent_cost(),
        usize::from(inner.width).saturating_sub(9),
    );
    let right_width = UnicodeWidthStr::width(right.as_str()) as u16;
    // The brand belongs to the landing page, whose hero already carries it.
    // Once a conversation starts the bar speaks about the work instead.
    let mut spans: Vec<Span> = Vec::new();
    let mut used: u16 = 0;
    if app.session.messages.is_empty() {
        spans.push(Span::styled("◆ ", Style::default().fg(accent2())));
        spans.extend(gradient("yopes", accent2(), accent(), true));
        used = 7; // "◆ yopes"
    }
    // The workspace drops before the model does: where you are matters, but
    // which model answers matters more while a turn runs.
    let room = inner.width.saturating_sub(used + right_width + 3);
    if room >= 8 {
        let workspace = truncate(&workspace_label(app.working_dir()), usize::from(room));
        if !spans.is_empty() {
            used += 2;
            spans.push(Span::styled("  ", Style::default()));
        }
        used += UnicodeWidthStr::width(workspace.as_str()) as u16;
        spans.push(Span::styled(workspace, Style::default().fg(dim())));
    }
    if !right.is_empty() {
        // One line, right-aligned by hand: two paragraphs over one row would
        // fight over the same cells on a narrow terminal.
        let gap = inner.width.saturating_sub(used + right_width);
        spans.push(Span::raw(" ".repeat(usize::from(gap))));
        spans.push(Span::styled(right, Style::default().fg(muted())));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), inner);
}

/// The header's right side: provider, model and spend.
///
/// The context load lives at the bottom right, next to the message count, so
/// the header's right side stays short. A narrow terminal drops the least
/// useful segments from the front, the model name first.
pub(super) fn header_right(provider: &str, model: &str, cost: &str, budget: usize) -> String {
    let mut segments: Vec<String> = Vec::new();
    if !provider.is_empty() {
        segments.push(provider.to_owned());
    }
    if !model.is_empty() {
        segments.push(model.to_owned());
    }
    // A provider that bills nothing it can price sends an empty cost: the
    // segment is dropped, so no dash placeholder reaches the row.
    if !cost.is_empty() {
        segments.push(cost.to_owned());
    }
    let joined = |segments: &[String]| segments.join(" · ");
    while segments.len() > 2 && UnicodeWidthStr::width(joined(&segments).as_str()) > budget {
        segments.remove(0);
    }
    joined(&segments)
}
