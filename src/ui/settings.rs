use super::*;

/// The `/settings` popup: one row per `/set` key, the current value on the
/// right, changed with the arrow keys.
pub(super) fn draw_settings(frame: &mut Frame, app: &App, area: Rect) {
    // Wide enough for the longest label and value: the old fixed 54 columns
    // cut "Customize colors" and "Reasoning effort" mid-word as soon as a long
    // value (a chat endpoint) claimed the rest of the row.
    let label_max = SETTING_ROWS
        .iter()
        .map(|row| UnicodeWidthStr::width(row.label))
        .max()
        .unwrap_or(0);
    let value_max = SETTING_ROWS
        .iter()
        .map(|row| UnicodeWidthStr::width(app.setting_value(row.key).as_str()))
        .max()
        .unwrap_or(0);
    // Two for the marker, one between the columns, four for the arrows.
    let wanted = (label_max + value_max + 9) as u16;
    let width = wanted.min(area.width).max(54_u16.min(area.width));
    // Four rows of frame: two borders and the one-row padding above and below.
    let height = (SETTING_ROWS.len() as u16).saturating_add(4);
    let popup = dialog_area(area, width, height, 24);
    let inner = dialog(
        frame,
        popup,
        "settings",
        " ↑↓ row · ←→ change · enter customize · esc close ",
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    // The labels keep their room first; only a value too long for what is left
    // is cut, because the label is how the row is found and the value is not.
    let room = usize::from(inner.width);
    let value_width = value_max.clamp(4, room.saturating_sub(label_max + 7));
    let label_width = room.saturating_sub(value_width + 7);
    // A list taller than the popup shows a window of rows that moves with the
    // selection, so no row is unreachable on a short terminal.
    let visible = usize::from(inner.height);
    let start = app.settings_index.saturating_sub(visible.saturating_sub(1));
    for (offset, row) in SETTING_ROWS.iter().skip(start).take(visible).enumerate() {
        let index = start + offset;
        let chosen = index == app.settings_index;
        let line = Rect::new(inner.x, inner.y + offset as u16, inner.width, 1);
        let marker = if chosen { "› " } else { "  " };
        // The selected row walks the palette: the "cool colors" the high-end
        // settings popup gets, while the plain lists only glow.
        let glow = cycling(app.spinner);
        let label_style = if chosen {
            Style::default().fg(text()).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(text())
        };
        let value_style = if chosen {
            Style::default().fg(glow).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(muted())
        };
        let arrows = if chosen { "‹ ›" } else { "   " };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(marker, Style::default().fg(glow)),
                Span::styled(fit_to(row.label, label_width), label_style),
                Span::styled(" ", Style::default()),
                Span::styled(
                    fit_to(&app.setting_value(row.key), value_width),
                    value_style,
                ),
                Span::styled(format!(" {arrows}"), Style::default().fg(dim())),
            ])),
            line,
        );
        if chosen {
            highlight(frame, line, app.spinner);
        }
    }
}

/// The color editor `/settings` opens: one swatch row per palette role, then a
/// preview line the live palette paints. Every arrow press changes the theme
/// the whole screen is drawn with, so the chrome behind the window moves too.
pub(super) fn draw_customize(frame: &mut Frame, app: &App, area: Rect) {
    let width = area.width.saturating_sub(8).clamp(24, 82);
    // The body is one row per role, a blank row, then the six-row preview:
    // the window is sized to them instead of parking empty rows underneath.
    let roles = crate::theme::CUSTOM_ROLES;
    let height = (roles.len() as u16 + 11).min(area.height.saturating_sub(4));
    let popup = dialog_area(area, width, height, 24);
    let title = format!("customize · {}", crate::theme::current_name());
    let inner = dialog(
        frame,
        popup,
        &title,
        " ↑↓ role · ←→ hue · shift+←→ light · r reset · enter save · esc back ",
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let theme = crate::theme::current();
    let visible = usize::from(inner.height).min(roles.len());
    let start = app
        .customize_index
        .saturating_sub(visible.saturating_sub(1));
    for (offset, role) in roles.iter().skip(start).take(visible).enumerate() {
        let index = start + offset;
        let chosen = index == app.customize_index;
        let line = Rect::new(inner.x, inner.y + offset as u16, inner.width, 1);
        // Rows show the color in force, override or palette: the swatch is
        // what the theme will paint with on the next keypress, and a color the
        // terminal names says so instead of printing a made-up hex.
        let inked = crate::theme::role(&theme, index);
        let color = crate::theme::editable(inked);
        let hex = match inked {
            Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
            _ => "terminal".to_owned(),
        };
        let marker = if chosen { "› " } else { "  " };
        let label = if chosen {
            Style::default().fg(text()).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(text())
        };
        let mut spans = vec![
            Span::styled(marker, Style::default().fg(accent())),
            Span::styled(format!("{role:<9}"), label),
            Span::styled("██████", Style::default().fg(color)),
            Span::styled(format!("  {hex}"), Style::default().fg(muted())),
        ];
        if crate::theme::custom(role).is_some() {
            spans.push(Span::styled("  edited", Style::default().fg(accent2())));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), line);
        if chosen {
            highlight(frame, line, app.spinner);
        }
    }
    // The preview: real chrome painted with the same roles the editor nudges.
    let top = visible as u16 + 1;
    if inner.height > top + 4 {
        let area = Rect::new(inner.x, inner.y + top, inner.width, inner.height - top);
        let mut lines = vec![
            Line::styled(
                "preview",
                Style::default().fg(accent2()).add_modifier(Modifier::BOLD),
            ),
            Line::from(gradient("◆ yopes", theme.accent2, theme.accent, true)),
            turn_header("you", inner.width, theme.accent, None),
            Line::from(vec![
                Span::styled("● running grep", Style::default().fg(muted())),
                Span::styled(" · 0.2s", Style::default().fg(theme.accent2)),
            ]),
        ];
        lines.push(Line::from(vec![
            Span::styled("+ added line", Style::default().fg(theme.added)),
            Span::styled("   - removed line", Style::default().fg(theme.removed)),
        ]));
        lines.push(Line::from(vec![
            Span::styled("▲ warning", Style::default().fg(theme.warning)),
            Span::styled("   ✕ error", Style::default().fg(theme.error)),
            Span::styled("   code()", Style::default().fg(theme.code)),
        ]));
        lines.truncate(usize::from(area.height));
        frame.render_widget(Paragraph::new(lines), area);
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    /// The color editor lists a swatch row per role, names the live theme and
    /// shows the preview the arrows repaint.
    #[test]
    fn the_customize_screen_lists_every_role_with_a_swatch() {
        let mut app = crate::app::test_app();
        app.open_customize();
        app.customize_index = 1;
        let mut terminal = Terminal::new(TestBackend::new(96, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let screen: String = (0..30)
            .map(|row| {
                (0..96)
                    .map(|column| buffer[(column, row)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<String>>()
            .join("\n");
        assert!(screen.contains("customize · "), "{screen}");
        assert!(screen.contains(crate::theme::current_name()), "{screen}");
        for role in crate::theme::CUSTOM_ROLES {
            assert!(screen.contains(role), "{role} is missing: {screen}");
        }
        assert!(screen.contains('#'), "no hex value on any row: {screen}");
        assert!(screen.contains("preview"), "{screen}");
        crate::theme::load_custom(&std::collections::BTreeMap::new());
    }

    /// Every label is readable in full: the window widens for the longest row
    /// instead of cutting a name to keep a URL's columns.
    #[test]
    fn the_settings_popup_widens_instead_of_cutting_labels() {
        let mut app = crate::app::test_app();
        app.command("/set chat-endpoint https://ai.coffeevps.com/rp/v1");
        app.command("/settings");
        let mut terminal = Terminal::new(TestBackend::new(78, 26)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let screen: String = (0..26)
            .map(|row| {
                (0..78)
                    .map(|column| buffer[(column, row)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<String>>()
            .join("\n");
        for label in ["Customize colors", "Reasoning effort", "Discord presence"] {
            assert!(screen.contains(label), "{label} was cut: {screen}");
        }
    }

    /// The popup draws every `/set` row with its live value, and the selected
    /// row is the one the arrows act on.
    #[test]
    fn the_settings_popup_lists_every_row_with_its_value() {
        let mut app = crate::app::test_app();
        app.command("/settings");
        app.settings_index = 1;
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let screen: String = (0..24)
            .map(|row| {
                (0..80)
                    .map(|column| buffer[(column, row)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<String>>()
            .join("\n");
        assert!(screen.contains(" settings "), "{screen}");
        assert!(screen.contains("Permission"), "{screen}");
        assert!(screen.contains("Session mode"), "{screen}");
        assert!(screen.contains("Theme"), "{screen}");
        assert!(screen.contains("Reasoning effort"), "{screen}");
        assert!(screen.contains("Auto compact"), "{screen}");
        assert!(screen.contains("Diff view"), "{screen}");
        // The values come from the live state, not from a stale copy.
        assert!(screen.contains(crate::theme::current_name()), "{screen}");
        assert!(
            screen.contains("off"),
            "auto compact is off in the test app: {screen}"
        );
    }
}
