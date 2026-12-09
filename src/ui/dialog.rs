//! The modal window component: one geometry, one frame, one place for the
//! title and the key hints.
//!
//! Before this, each popup picked its own width, height, border color and
//! title styling, so `/settings`, `F1` and the changelog read as three
//! different applications. A window here is centred, sits on a lifted surface,
//! carries a one-cell shadow and names its keys on the bottom edge.

use super::*;

/// Sink one cell color toward the backdrop, leaving palette-named colors
/// alone: they cannot be blended without knowing the terminal's own palette.
fn scrimmed(color: Color, base: Color) -> Color {
    match color {
        Color::Rgb(..) => blend(color, base, 55),
        other => other,
    }
}

/// Dim everything on screen outside `popup`, so an open modal is the only
/// live surface. Text takes the `DIM` modifier as well, which reaches the
/// terminal's default foreground that no blend can touch.
pub(super) fn scrim(frame: &mut Frame, popup: Rect) {
    let area = frame.area();
    let base = backdrop_base(&crate::theme::current());
    let inside = |x: u16, y: u16| {
        popup.width > 0
            && x >= popup.x
            && x < popup.x.saturating_add(popup.width)
            && y >= popup.y
            && y < popup.y.saturating_add(popup.height)
    };
    let buffer = frame.buffer_mut();
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            if inside(x, y) {
                continue;
            }
            let Some(cell) = buffer.cell_mut((x, y)) else {
                continue;
            };
            // A blended color is already sunk; the modifier is only needed for
            // colors a blend cannot reach, such as the terminal's default ink.
            let blendable = matches!(cell.fg, Color::Rgb(..));
            cell.fg = scrimmed(cell.fg, base);
            cell.bg = scrimmed(cell.bg, base);
            if !blendable {
                cell.modifier |= Modifier::DIM;
            }
        }
    }
}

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

/// A one-cell shadow on the right and bottom edges of `popup`: a panel lifts
/// off the conversation instead of dissolving into it.
pub(super) fn shadow(frame: &mut Frame, popup: Rect) {
    let area = frame.area();
    let shade = blend(surface(12), Color::Rgb(0, 0, 0), 55);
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

/// Fill and frame a modal: the shadow first, then the surface, then the accent
/// border with the title on the top edge and the key hints on the bottom one.
/// Returns the padded body, or `Rect::default()` when the popup does not fit.
pub(super) fn dialog(frame: &mut Frame, popup: Rect, title: &str, hints: &str) -> Rect {
    if popup.width == 0 || popup.height == 0 {
        return Rect::default();
    }
    // The conversation steps back before the panel lands: dimmed, not covered,
    // so the reader keeps their place and the modal is the only lit surface.
    scrim(frame, popup);
    shadow(frame, popup);
    frame.render_widget(Clear, popup);
    let block = Block::bordered()
        .border_type(crate::theme::border())
        .border_style(Style::default().fg(lit(accent(), 18)))
        .style(Style::default().bg(surface(12)))
        .title_top(Line::from(gradient(
            &format!(" {title} "),
            accent(),
            accent2(),
            true,
        )))
        .title_bottom(Line::styled(hints.to_owned(), Style::default().fg(dim())))
        .padding(Padding::new(2, 2, 1, 1));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    inner
}

#[cfg(test)]
mod tests {
    use super::{dialog_area, scrim};
    use ratatui::{
        Terminal,
        backend::TestBackend,
        layout::Rect,
        style::{Color, Modifier, Style},
        widgets::{Clear, Paragraph},
    };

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

    /// An open modal leaves its own window lit and sinks everything around it,
    /// so two bright surfaces never compete for the reader's eye.
    #[test]
    fn the_scrim_dims_the_screen_around_the_window_only() {
        let lit = Style::default()
            .fg(Color::Rgb(240, 240, 240))
            .bg(Color::Rgb(32, 34, 48));
        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                for row in 0..area.height {
                    frame.render_widget(
                        Paragraph::new("x".repeat(usize::from(area.width))).style(lit),
                        Rect::new(area.x, row, area.width, 1),
                    );
                }
                let popup = Rect::new(10, 4, 20, 4);
                scrim(frame, popup);
                frame.render_widget(Clear, popup);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let outside = buffer[(2, 2)].clone();
        assert_ne!(
            outside.fg,
            Color::Rgb(240, 240, 240),
            "the screen stayed lit"
        );
        // The window itself is cleared, never dimmed: a modal is the lit one.
        assert_eq!(buffer[(15, 5)].fg, Color::Reset);
        assert!(
            !outside.modifier.contains(Modifier::DIM),
            "a blended color does not need the modifier too"
        );
    }

    /// Terminal-default ink cannot be blended, so the scrim dims it with the
    /// modifier instead.
    #[test]
    fn the_scrim_dims_terminal_default_text() {
        let mut terminal = Terminal::new(TestBackend::new(20, 8)).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(Paragraph::new("plain"), Rect::new(0, 0, 20, 1));
                scrim(frame, Rect::new(8, 3, 4, 2));
            })
            .unwrap();
        let cell = terminal.backend().buffer()[(0, 0)].clone();
        assert_eq!(cell.fg, Color::Reset);
        assert!(
            cell.modifier.contains(Modifier::DIM),
            "default ink stayed bright"
        );
    }

    /// The top edge names the window in a gradient: the first glyph of the
    /// title is not the color of the last one.
    #[test]
    fn the_modal_title_is_painted_as_a_gradient() {
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
        terminal
            .draw(|frame| {
                super::dialog(frame, Rect::new(4, 2, 40, 8), "stats", " esc close ");
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        // " stats " sits on the top border, one cell in from the corner.
        let first = buffer[(5, 2)].fg;
        let last = buffer[(11, 2)].fg;
        assert_ne!(first, last, "the title came out one flat color");
    }
}
