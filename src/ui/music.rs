//! Right-hand music player sidebar above the composer.
//!
//! Renders a custom 3-row Material-Symbols-style half-block status glyph,
//! track metadata, progress bar, clickable transport controls, inline search
//! input, and the up-next queue.

use crate::music::{MusicButton, PlaybackState, format_mm_ss};

use super::*;

pub(super) const MUSIC_SIDEBAR_WIDTH: u16 = 30;
pub(super) const MUSIC_SIDEBAR_MIN_WIDTH: u16 = 86;

pub(super) fn draw_music_sidebar(frame: &mut Frame, app: &mut App, area: Rect) {
    app.music.button_hits.clear();
    if area.width < 20 || area.height < 8 {
        app.music.area = None;
        return;
    }
    app.music.area = Some((area.x, area.y, area.width, area.height));

    let border_color = if app.music.focused { accent() } else { dim() };
    let status = app.music.status_label();
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .title_top(Line::from(vec![
            Span::styled(
                " music ",
                Style::default().fg(accent()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("· {status} "), Style::default().fg(muted())),
        ]))
        .title_bottom(Line::styled(
            if app.music.focused {
                " enter play · esc composer "
            } else {
                " alt+m focus · /music "
            },
            Style::default().fg(dim()),
        ));

    // Top-right close hit target on the border row.
    if area.width >= 6 {
        let close_x = area.x + area.width - 3;
        app.music
            .button_hits
            .push((area.y, close_x, close_x + 2, MusicButton::Close));
    }

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 12 || inner.height < 6 {
        return;
    }

    // 1. Custom 3-row Material Symbols status glyph + track info beside it.
    let icon = app.music.material_icon(app.spinner);
    let icon_style = match app.music.state {
        PlaybackState::Playing => breathe(app.spinner, accent2(), accent()),
        PlaybackState::Paused => Style::default().fg(warning()),
        PlaybackState::Loading(_) => breathe(app.spinner, dim(), accent()),
        PlaybackState::Error(_) => Style::default().fg(error()),
        PlaybackState::Idle => Style::default().fg(muted()),
    };

    let info_budget = usize::from(inner.width).saturating_sub(7);
    let (line0, line1, line2) = match &app.music.state {
        PlaybackState::Loading(q) => (
            truncate(q, info_budget),
            "fetching via yt-dlp…".to_owned(),
            String::new(),
        ),
        PlaybackState::Error(err) => (
            "playback error".to_owned(),
            truncate(err, info_budget),
            String::new(),
        ),
        PlaybackState::Idle => (
            "nothing playing".to_owned(),
            "type a song or URL".to_owned(),
            "below and hit enter".to_owned(),
        ),
        PlaybackState::Playing | PlaybackState::Paused => {
            let title = app
                .music
                .current
                .as_ref()
                .map(|t| t.title.as_str())
                .unwrap_or("Unknown");
            let elapsed = app.music.elapsed().as_secs();
            let time_str = match app.music.current.as_ref().and_then(|t| t.duration_secs) {
                Some(total) => format!("{} / {}", format_mm_ss(elapsed), format_mm_ss(total)),
                None => format_mm_ss(elapsed),
            };
            let state_tag = if app.music.state == PlaybackState::Paused {
                "paused"
            } else {
                "now playing"
            };
            (
                truncate(title, info_budget),
                truncate(state_tag, info_budget),
                truncate(&time_str, info_budget),
            )
        }
    };

    let info_lines = [
        (
            line0,
            Style::default().fg(text()).add_modifier(Modifier::BOLD),
        ),
        (
            line1,
            if matches!(app.music.state, PlaybackState::Error(_)) {
                Style::default().fg(error())
            } else {
                Style::default().fg(muted())
            },
        ),
        (line2, Style::default().fg(dim())),
    ];

    for row in 0..3u16 {
        let y = inner.y + row;
        if y >= inner.y + inner.height {
            break;
        }
        let (ref info_text, info_style) = info_lines[usize::from(row)];
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(icon[usize::from(row)], icon_style),
                Span::raw("  "),
                Span::styled(info_text.clone(), info_style),
            ])),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }

    // 2. Progress bar (row 4).
    let bar_y = inner.y + 4;
    if bar_y < inner.y + inner.height {
        let width = usize::from(inner.width);
        let filled = match (&app.music.state, &app.music.current) {
            (PlaybackState::Playing | PlaybackState::Paused, Some(track)) => {
                if let Some(total) = track.duration_secs.filter(|&d| d > 0) {
                    let ratio = (app.music.elapsed().as_secs_f64() / total as f64).clamp(0.0, 1.0);
                    (ratio * width as f64).round() as usize
                } else {
                    0
                }
            }
            _ => 0,
        };
        let done = "━".repeat(filled.min(width));
        let rest = "─".repeat(width.saturating_sub(filled.min(width)));
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(done, Style::default().fg(accent())),
                Span::styled(rest, Style::default().fg(dim())),
            ])),
            Rect::new(inner.x, bar_y, inner.width, 1),
        );
    }

    // 3. Transport & volume controls (row 5).
    let ctrl_y = inner.y + 5;
    if ctrl_y < inner.y + inner.height {
        let play_label = if app.music.state == PlaybackState::Playing {
            "[⏸]"
        } else {
            "[▶]"
        };
        let vol_pct = format!("{:>3}%", (app.music.volume * 100.0).round() as u8);
        let mut x = inner.x;
        let mut spans: Vec<Span<'static>> = Vec::new();

        let buttons: [(&str, MusicButton, Color); 5] = [
            (play_label, MusicButton::TogglePause, accent()),
            ("[■]", MusicButton::Stop, muted()),
            ("[⏭]", MusicButton::Next, muted()),
            ("[-]", MusicButton::VolDown, dim()),
            ("[+]", MusicButton::VolUp, dim()),
        ];

        for (idx, (label, btn, color)) in buttons.iter().enumerate() {
            if idx == 3 {
                spans.push(Span::raw(" "));
                x += 1;
            }
            let w = UnicodeWidthStr::width(*label) as u16;
            app.music.button_hits.push((ctrl_y, x, x + w, *btn));
            spans.push(Span::styled(
                (*label).to_owned(),
                Style::default().fg(*color),
            ));
            x += w;
            if idx == 3 {
                let vw = vol_pct.len() as u16;
                spans.push(Span::styled(vol_pct.clone(), Style::default().fg(text())));
                x += vw;
            } else if idx < 2 {
                spans.push(Span::raw(" "));
                x += 1;
            }
        }

        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(inner.x, ctrl_y, inner.width, 1),
        );
    }

    // 4. Inline search / URL input (row 7).
    let input_y = inner.y + 7;
    if input_y < inner.y + inner.height {
        let prompt_style = if app.music.focused {
            Style::default().fg(accent()).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(dim())
        };
        let max_input = usize::from(inner.width).saturating_sub(3);
        let display = if app.music.input.is_empty() && !app.music.focused {
            Span::styled(
                truncate("search or URL…", max_input),
                Style::default().fg(dim()),
            )
        } else {
            let text_str = if app.music.focused {
                format!("{}▏", app.music.input)
            } else {
                app.music.input.clone()
            };
            // Keep the tail visible when typing a long URL.
            let shown: String = if text_str.chars().count() > max_input {
                text_str
                    .chars()
                    .skip(text_str.chars().count() - max_input)
                    .collect()
            } else {
                text_str
            };
            Span::styled(shown, Style::default().fg(text()))
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled("› ", prompt_style), display])),
            Rect::new(inner.x, input_y, inner.width, 1),
        );
    }

    // 5. Queue list (row 9+).
    let queue_header_y = inner.y + 9;
    if queue_header_y < inner.y + inner.height {
        let header = if app.music.queue.is_empty() {
            "queue · empty".to_owned()
        } else {
            format!("queue · {}", app.music.queue.len())
        };
        frame.render_widget(
            Paragraph::new(Line::styled(header, Style::default().fg(muted()))),
            Rect::new(inner.x, queue_header_y, inner.width, 1),
        );
        let budget = usize::from(inner.width).saturating_sub(3);
        for (i, item) in app.music.queue.iter().enumerate() {
            let y = queue_header_y + 1 + i as u16;
            if y >= inner.y + inner.height {
                break;
            }
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(format!("{}. ", i + 1), Style::default().fg(dim())),
                    Span::styled(truncate(item, budget), Style::default().fg(text())),
                ])),
                Rect::new(inner.x, y, inner.width, 1),
            );
        }
    }
}
