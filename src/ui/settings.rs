use super::*;

/// The `/settings` popup: one row per `/set` key, the current value on the
/// right, changed with the arrow keys. A row that opens a page of its own
/// shows an arrow and no value.
pub(super) fn draw_settings(frame: &mut Frame, app: &App, area: Rect) {
    let rows = app.settings_rows();
    // Wide enough for the longest label and value on this screen: the old
    // fixed 54 columns cut "Customize colors" and "Reasoning effort" mid-word
    // as soon as a long value (a chat endpoint) claimed the rest of the row.
    let label_max = rows
        .iter()
        .map(|row| UnicodeWidthStr::width(row.label))
        .max()
        .unwrap_or(0);
    let value_max = rows
        .iter()
        .map(|row| UnicodeWidthStr::width(app.setting_value(row.key).as_str()))
        .max()
        .unwrap_or(0);
    // Two for the marker, one between the columns, four for the arrows.
    let wanted = (label_max + value_max + 9) as u16;
    let width = wanted.min(area.width).max(54_u16.min(area.width));
    // Four rows of frame: two borders and the one-row padding above and below.
    let height = (rows.len() as u16).saturating_add(4);
    let popup = dialog_area(area, width, height, 24);
    // The page names itself, and says that Esc goes back up instead of out.
    let title = match app.settings_page {
        Some(page) => format!("settings · {}", page.label().to_lowercase()),
        None => "settings".to_owned(),
    };
    let hints = if app.settings_page.is_some() {
        " ↑↓ row · ←→ change · enter type · esc back "
    } else {
        " ↑↓ row · ←→ change · enter open · esc close "
    };
    let inner = dialog(frame, popup, &title, hints);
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
    for (offset, row) in rows.iter().skip(start).take(visible).enumerate() {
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
        // A page row has no value to cycle: it shows the way in instead, and
        // the arrow stays visible on every row so a page is discoverable
        // without stepping onto it first. The value column is padded out so
        // every arrow lands in the same column.
        let (value, arrows) = match row.page {
            Some(_) => (" ".repeat(value_width), "→  "),
            None => (
                fit_to(&app.setting_value(row.key), value_width),
                if chosen { "‹ ›" } else { "   " },
            ),
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(marker, Style::default().fg(glow)),
                Span::styled(fit_to(row.label, label_width), label_style),
                Span::styled(" ", Style::default()),
                Span::styled(value, value_style),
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
    /// instead of cutting a name to keep a value's columns.
    #[test]
    fn the_settings_popup_widens_instead_of_cutting_labels() {
        let mut app = crate::app::test_app();
        app.command("/set chat-endpoint https://ai.coffeevps.com/rp/v1");
        app.command("/settings");
        // Each row is drawn on the screen it belongs to, so a row added to a
        // page later is covered without editing this test.
        let screens: Vec<(Option<crate::app::SettingsPage>, &'static str)> =
            std::iter::once((None, "Permission"))
                .chain(
                    [
                        crate::app::SettingsPage::Appearance,
                        crate::app::SettingsPage::Connection,
                    ]
                    .into_iter()
                    .map(|page| (Some(page), page.rows()[0].label)),
                )
                .collect();
        for (page, anchor) in screens {
            for width in [78u16, 96] {
                app.settings_page = page;
                app.settings_index = 0;
                let mut terminal = Terminal::new(TestBackend::new(width, 26)).unwrap();
                terminal
                    .draw(|frame| crate::ui::draw(frame, &mut app))
                    .unwrap();
                let buffer = terminal.backend().buffer();
                let screen: String = (0..26)
                    .map(|row| {
                        (0..width)
                            .map(|column| buffer[(column, row)].symbol().to_string())
                            .collect::<String>()
                    })
                    .collect::<Vec<String>>()
                    .join("\n");
                let rows = page.map_or(&crate::app::SETTING_ROWS[..], |page| page.rows());
                for label in std::iter::once(anchor).chain(rows.iter().map(|row| row.label)) {
                    assert!(
                        screen.contains(label),
                        "{label} was cut at {width}: {screen}"
                    );
                }
            }
        }
    }

    /// The popup draws every top-level row with its live value, and the
    /// selected row is the one the arrows act on.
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
        assert!(screen.contains("Reasoning effort"), "{screen}");
        assert!(screen.contains("Auto compact"), "{screen}");
        assert!(screen.contains("Diff view"), "{screen}");
        // The two pages show as rows of their own.
        assert!(screen.contains("Appearance"), "{screen}");
        assert!(screen.contains("Connection"), "{screen}");
        assert!(
            screen.contains("off"),
            "auto compact is off in the test app: {screen}"
        );
    }

    /// A page row opens a screen of its own, titled with the page, listing
    /// only that page's settings with their live values.
    #[test]
    fn the_appearance_page_draws_its_own_rows() {
        let mut app = crate::app::test_app();
        app.command("/settings");
        app.open_settings_page(crate::app::SettingsPage::Appearance);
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
        assert!(screen.contains("settings · appearance"), "{screen}");
        assert!(screen.contains("Theme"), "{screen}");
        assert!(screen.contains("Customize colors"), "{screen}");
        assert!(screen.contains("Frame style"), "{screen}");
        assert!(screen.contains("Animation"), "{screen}");
        // The values come from the live state, not from a stale copy.
        assert!(screen.contains(crate::theme::current_name()), "{screen}");
        assert!(screen.contains(crate::theme::border_name()), "{screen}");
        // The top level's rows are not on this page.
        assert!(!screen.contains("Session mode"), "{screen}");
        assert!(screen.contains("esc back"), "{screen}");
    }
}
