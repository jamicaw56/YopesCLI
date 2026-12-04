//! The modal window component: one geometry, one frame, one place for the
//! title and the key hints.
//!
//! Before this, each popup picked its own width, height, border color and
//! title styling, so `/settings`, `F1` and the changelog read as three
//! different applications. A window here is centred, sits on a lifted surface,
//! carries a one-cell shadow and names its keys on the bottom edge.

use super::*;

/// A modal's rectangle: centred in `area`, capped to it, never narrower than
/// `min_width` (the caller has already decided it should exist).
pub(super) fn dialog_area(area: Rect, width: u16, height: u16, min_width: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    if width < min_width || height < 4 {
        return Rect::default();
    }
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

/// Fill and frame a modal: the shadow first, then the surface, then the accent
/// border with the title on the top edge and the key hints on the bottom one.
/// Returns the padded body, or `Rect::default()` when the popup does not fit.
pub(super) fn dialog(frame: &mut Frame, popup: Rect, title: &str, hints: &str) -> Rect {
    if popup.width == 0 || popup.height == 0 {
        return Rect::default();
    }
    // A one-cell shadow on the right and bottom edges: the panel lifts off the
    // conversation instead of dissolving into it.
    let shade = blend(surface(10), Color::Rgb(0, 0, 0), 55);
    {
        let area = frame.area();
        let buffer = frame.buffer_mut();
        let right = popup.x.saturating_add(popup.width);
        for row in popup.y.saturating_add(1)..popup.y.saturating_add(popup.height) {
            if right < area.x.saturating_add(area.width)
                && let Some(cell) = buffer.cell_mut((right, row))
            {
                cell.set_bg(shade);
            }
        }
        let bottom = popup.y.saturating_add(popup.height);
        if bottom < area.y.saturating_add(area.height) {
            for column in popup.x.saturating_add(1)..right {
                if column < area.x.saturating_add(area.width)
                    && let Some(cell) = buffer.cell_mut((column, bottom))
                {
                    cell.set_bg(shade);
                }
            }
        }
    }
    frame.render_widget(Clear, popup);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(accent()))
        .style(Style::default().bg(surface(10)))
        .title_top(Line::styled(
            format!(" {title} "),
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Line::styled(hints.to_owned(), Style::default().fg(dim())))
        .padding(Padding::new(2, 2, 1, 1));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    inner
}

#[cfg(test)]
mod tests {
    use super::dialog_area;
    use ratatui::layout::Rect;

    /// A window is centred, clamped to the screen, and absent when there is no
    /// room for it: callers can draw without checking.
    #[test]
    fn a_dialog_is_centered_and_clamped_to_the_screen() {
        let area = Rect::new(0, 0, 100, 30);
        assert_eq!(dialog_area(area, 54, 12, 24), Rect::new(23, 9, 54, 12));
        // Taller than the screen: the screen wins.
        assert_eq!(dialog_area(area, 54, 40, 24).height, 30);
        // Narrower than the component's minimum: no window at all.
        assert_eq!(dialog_area(area, 20, 12, 24), Rect::default());
        // Not enough rows for a border, a padding row and one body row.
        assert_eq!(dialog_area(area, 54, 3, 24), Rect::default());
    }
}
