//! The `/skills add` form: one boxed field at a time, in the dock slot above
//! the composer so the conversation it will shape stays visible.

use super::*;
use crate::app::SkillField;

/// Inner rows the box needs, borders excluded: two per text box, the
/// instructions' label and its three rows, the Save button, the hint.
const INNER_ROWS: u16 = 2 + 2 + 1 + 3 + 1 + 1;

/// Height the form takes in the dock. Zero when it is closed.
pub(super) fn skill_form_height(app: &App) -> u16 {
    if app.skill_form_open() {
        INNER_ROWS + 2
    } else {
        0
    }
}

pub(super) fn draw_skill_form(frame: &mut Frame, form: &crate::app::SkillForm, area: Rect) {
    let width = responsive_palette_width(area.width).max(46);
    let height = (INNER_ROWS + 2).min(area.height);
    if width < 34 || height < 6 || area.width < width {
        return;
    }
    let popup = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y,
        width,
        height,
    );
    shadow(frame, popup);
    frame.render_widget(Clear, popup);
    let block = Block::bordered()
        .border_type(crate::theme::border())
        .border_style(Style::default().fg(dim()))
        .title_top(Line::from(vec![
            Span::styled(
                " new skill ",
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "· writes .yopes/skills/<name>/SKILL.md ",
                Style::default().fg(muted()),
            ),
        ]))
        .title_bottom(Line::styled(
            " tab / arrows next · enter continues · esc cancels ",
            Style::default().fg(dim()),
        ))
        .padding(Padding::new(2, 2, 0, 0));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height < 3 {
        return;
    }
    let width = usize::from(inner.width);

    let field = |label: SkillField, value: &str| -> Vec<Line<'static>> {
        let on = form.field == label;
        let mut spans = vec![
            Span::styled("   ", Style::default()),
            Span::styled(
                truncate(value, width.saturating_sub(6)),
                Style::default().fg(if on { text() } else { muted() }),
            ),
        ];
        if on {
            spans.push(Span::styled("▌", Style::default().fg(accent())));
        }
        let used = spans_width(&spans);
        spans.push(Span::styled(
            " ".repeat(width.saturating_sub(used)),
            Style::default().fg(if on { accent() } else { dim() }),
        ));
        vec![
            Line::from(vec![
                Span::styled(if on { "› " } else { "  " }, Style::default().fg(accent())),
                Span::styled(
                    label.label().to_owned(),
                    if on {
                        Style::default().fg(accent()).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(muted())
                    },
                ),
            ]),
            Line::from(spans),
        ]
    };

    let mut lines = Vec::with_capacity(INNER_ROWS as usize);
    lines.extend(field(SkillField::Name, &form.name));
    lines.extend(field(SkillField::Description, &form.description));
    // The instructions keep the three rows they last wrapped into: the tail is
    // what was just typed, so the box scrolls with the text.
    let on = form.field == SkillField::Body;
    lines.push(Line::from(vec![
        Span::styled(if on { "› " } else { "  " }, Style::default().fg(accent())),
        Span::styled(
            SkillField::Body.label().to_owned(),
            if on {
                Style::default().fg(accent()).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(muted())
            },
        ),
        Span::styled("  (enter = new line)", Style::default().fg(dim())),
    ]));
    let body: Vec<&str> = form.body.lines().collect();
    let tail = &body[body.len().saturating_sub(3)..];
    for offset in 0..3 {
        let row = match tail
            .len()
            .checked_sub(3 - offset)
            .and_then(|at| tail.get(at))
        {
            Some(line) => truncate(line, width.saturating_sub(4)),
            None => String::new(),
        };
        let mut spans = vec![Span::styled("   ".to_owned(), Style::default())];
        spans.push(Span::styled(
            row,
            Style::default().fg(if on { text() } else { muted() }),
        ));
        if on && offset == tail.len().saturating_sub(1) {
            spans.push(Span::styled("▌", Style::default().fg(accent())));
        }
        lines.push(Line::from(spans));
    }

    let save_on = form.field == SkillField::Save;
    let save_label = if save_on {
        " ›  Save skill  ‹ "
    } else {
        "   Save skill     "
    };
    lines.push(Line::from(vec![
        Span::styled(
            save_label.to_owned(),
            if save_on {
                Style::default()
                    .fg(Color::Black)
                    .bg(accent())
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(text()).add_modifier(Modifier::BOLD)
            },
        ),
        Span::styled(
            " ".repeat(width.saturating_sub(save_label.len())),
            Style::default(),
        ),
    ]));
    let footer = form.error.as_deref().map_or_else(
        || "the description is what the model reads when picking a skill".to_owned(),
        |error| format!("✗ {error}"),
    );
    lines.push(Line::styled(
        truncate(&footer, width),
        if form.error.is_some() {
            Style::default().fg(crate::theme::current().error)
        } else {
            Style::default().fg(dim())
        },
    ));
    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    /// The frame as text, so a box that draws nothing is caught here.
    fn screen(app: &mut crate::app::App) -> String {
        let form = app.skill_form.as_ref().expect("the form is open");
        let mut terminal = Terminal::new(TestBackend::new(90, 26)).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                draw_skill_form(frame, form, area);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..26)
            .map(|row| {
                (0..90)
                    .map(|column| buffer[(column, row)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<String>>()
            .join("\n")
    }

    #[test]
    fn the_form_draws_its_boxes_the_button_and_the_error() {
        let mut app = crate::app::test_app();
        app.open_skill_form();
        let form = app.skill_form.as_mut().expect("open");
        form.name = "deploy".to_owned();
        form.description = "Deploy the app".to_owned();
        form.field = SkillField::Save;
        let text = screen(&mut app);
        assert!(text.contains("new skill"), "{text}");
        assert!(text.contains("Skill name"), "{text}");
        assert!(text.contains("deploy"), "{text}");
        assert!(text.contains("Deploy the app"), "{text}");
        assert!(text.contains("Save skill"), "{text}");

        app.skill_form.as_mut().expect("open").error = Some("Name: letters only".to_owned());
        let text = screen(&mut app);
        assert!(text.contains("✗ Name: letters only"), "{text}");
    }
}
