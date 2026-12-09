//! Music sidebar: a track summary, labeled controls, search, and up next.

use crate::music::{MusicButton, PlaybackState, format_mm_ss};

use super::*;

pub(super) const MUSIC_SIDEBAR_WIDTH: u16 = 34;
pub(super) const MUSIC_SIDEBAR_MIN_WIDTH: u16 = 86;

pub(super) fn draw_music_sidebar(frame: &mut Frame, app: &mut App, area: Rect) {
    app.music.button_hits.clear();
    app.music.area = None;
    if area.width < 20 || area.height < 8 {
        return;
    }
    app.music.area = Some((area.x, area.y, area.width, area.height));

    let focused = app.music.focused;
    let block = Block::bordered()
        .border_type(crate::theme::border())
        .style(Style::default().bg(blend(backdrop_base(&crate::theme::current()), accent(), 4)))
        .border_style(Style::default().fg(if focused { accent() } else { dim() }))
        .title_top(Line::styled(
            " music ",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ))
        .title_top(Line::styled(" × ", Style::default().fg(muted())).right_aligned())
        .title_bottom(Line::styled(
            if focused {
                " esc prompt · ↑↓ vol "
            } else {
                " alt+m focus "
            },
            Style::default().fg(muted()),
        ));
    let inner = padded(block.inner(area), 1);
    frame.render_widget(block, area);
    // The visible × and its hit target share the same border cells.
    app.music.button_hits.push((
        area.y,
        area.right() - 4,
        area.right() - 1,
        MusicButton::Close,
    ));

    let compact = inner.height < 14;
    let state_color = match app.music.state {
        PlaybackState::Playing => accent(),
        PlaybackState::Paused => warning(),
        PlaybackState::Loading(_) => accent2(),
        PlaybackState::Error(_) => error(),
        PlaybackState::Idle => muted(),
    };
    let title = match &app.music.state {
        PlaybackState::Idle => "Your listening space",
        PlaybackState::Loading(query) => query,
        PlaybackState::Error(message) => message,
        PlaybackState::Playing | PlaybackState::Paused => app
            .music
            .current
            .as_ref()
            .map_or("Unknown track", |track| track.title.as_str()),
    };
    let status = match app.music.state {
        PlaybackState::Idle => "ready when you are",
        PlaybackState::Loading(_) => "finding your track…",
        PlaybackState::Error(_) => "playback error",
        PlaybackState::Playing => "now playing",
        PlaybackState::Paused => app.music.status_label(),
    };

    if compact {
        row(
            frame,
            inner,
            0,
            Line::styled(status, Style::default().fg(state_color)),
        );
        row(
            frame,
            inner,
            1,
            Line::styled(
                truncate(title, usize::from(inner.width)),
                Style::default().fg(text()).add_modifier(Modifier::BOLD),
            ),
        );
    } else {
        let icon = app.music.material_icon(app.spinner);
        let title_width = usize::from(inner.width).saturating_sub(7);
        let title_lines = track_lines(title, title_width);
        for (offset, glyph) in icon.into_iter().enumerate() {
            let (label, style) = if offset == 0 {
                (
                    truncate(status, title_width),
                    Style::default().fg(state_color),
                )
            } else {
                (
                    title_lines[offset - 1].clone(),
                    Style::default().fg(text()).add_modifier(Modifier::BOLD),
                )
            };
            row(
                frame,
                inner,
                offset as u16,
                Line::from(vec![
                    Span::styled(glyph, Style::default().fg(state_color)),
                    Span::raw("  "),
                    Span::styled(label, style),
                ]),
            );
        }
        let time = if matches!(
            app.music.state,
            PlaybackState::Playing | PlaybackState::Paused
        ) {
            let elapsed = format_mm_ss(app.music.elapsed().as_secs());
            match app
                .music
                .current
                .as_ref()
                .and_then(|track| track.duration_secs)
            {
                Some(total) => format!("{elapsed} / {}", format_mm_ss(total)),
                None => elapsed,
            }
        } else if matches!(app.music.state, PlaybackState::Loading(_)) {
            "fetching audio via yt-dlp".to_owned()
        } else {
            "search a song or paste a URL".to_owned()
        };
        row(
            frame,
            inner,
            3,
            Line::styled(
                truncate(&time, usize::from(inner.width)),
                Style::default().fg(muted()),
            ),
        );
        let filled = progress_cells(app, usize::from(inner.width));
        row(
            frame,
            inner,
            4,
            Line::from(vec![
                Span::styled("━".repeat(filled), Style::default().fg(state_color)),
                Span::styled(
                    "─".repeat(usize::from(inner.width) - filled),
                    Style::default().fg(dim()),
                ),
            ]),
        );
        section(frame, inner, 5, "playback");
    }

    // On short panels, controls and search take priority over artwork/queue.
    let controls_y = if compact { 2 } else { 6 };
    let can_pause = matches!(
        app.music.state,
        PlaybackState::Playing | PlaybackState::Paused
    );
    let play_label = if app.music.state == PlaybackState::Playing {
        "[pause]"
    } else {
        "[play]"
    };
    let stop_enabled = !matches!(app.music.state, PlaybackState::Idle);
    let controls = [
        (play_label, MusicButton::TogglePause, can_pause),
        ("[stop]", MusicButton::Stop, stop_enabled),
        ("[next]", MusicButton::Next, !app.music.queue.is_empty()),
    ];
    let mut x = inner.x;
    for (label, button, enabled) in controls {
        let color = if enabled { accent() } else { dim() };
        button_at(
            frame, app, inner, controls_y, x, label, button, color, enabled,
        );
        x += UnicodeWidthStr::width(label) as u16 + 1;
    }

    let volume_y = controls_y + 1;
    row(
        frame,
        inner,
        volume_y,
        Line::styled(
            format!("vol      {:>3}%", (app.music.volume * 100.0).round() as u8),
            Style::default().fg(muted()),
        ),
    );
    button_at(
        frame,
        app,
        inner,
        volume_y,
        inner.x + 4,
        "[−]",
        MusicButton::VolDown,
        muted(),
        true,
    );
    button_at(
        frame,
        app,
        inner,
        volume_y,
        inner.x + 14,
        "[+]",
        MusicButton::VolUp,
        muted(),
        true,
    );

    let search_y = if compact { 4 } else { 8 };
    let queuing = matches!(
        app.music.state,
        PlaybackState::Playing | PlaybackState::Paused | PlaybackState::Loading(_)
    );
    section(
        frame,
        inner,
        search_y,
        if queuing {
            "add to queue"
        } else {
            "play a track"
        },
    );
    let input_width = usize::from(inner.width).saturating_sub(2);
    let (input, input_color) = if app.music.input.is_empty() && !focused {
        (truncate("song title or URL…", input_width), muted())
    } else {
        let value = if focused {
            format!("{}▏", app.music.input)
        } else {
            app.music.input.clone()
        };
        (tail(&value, input_width), text())
    };
    row(
        frame,
        inner,
        search_y + 1,
        Line::from(vec![
            Span::styled(
                "› ",
                Style::default().fg(if focused { accent() } else { muted() }),
            ),
            Span::styled(input, Style::default().fg(input_color)),
        ]),
    );
    if !compact {
        row(
            frame,
            inner,
            search_y + 2,
            Line::styled(
                if queuing && app.music.input.is_empty() {
                    "type to queue · space pause"
                } else if queuing {
                    "enter queue · esc prompt"
                } else {
                    "enter play · song or URL"
                },
                Style::default().fg(muted()),
            ),
        );
    }

    let queue_y = if compact { 6 } else { 11 };
    if queue_y < inner.height {
        section(
            frame,
            inner,
            queue_y,
            &format!("up next · {}", app.music.queue.len()),
        );
        let available = usize::from(inner.height.saturating_sub(queue_y + 1));
        if app.music.queue.is_empty() {
            row(
                frame,
                inner,
                queue_y + 1,
                Line::styled("No tracks queued", Style::default().fg(muted())),
            );
        } else {
            let shown = if app.music.queue.len() > available {
                available.saturating_sub(1)
            } else {
                available
            };
            for (index, query) in app.music.queue.iter().take(shown).enumerate() {
                let prefix = format!("{:02}  ", index + 1);
                row(
                    frame,
                    inner,
                    queue_y + 1 + index as u16,
                    Line::from(vec![
                        Span::styled(prefix.clone(), Style::default().fg(dim())),
                        Span::styled(
                            truncate(query, usize::from(inner.width).saturating_sub(prefix.len())),
                            Style::default().fg(text()),
                        ),
                    ]),
                );
            }
            if shown < app.music.queue.len() && available > 0 {
                row(
                    frame,
                    inner,
                    queue_y + 1 + shown as u16,
                    Line::styled(
                        format!("+{} more queued", app.music.queue.len() - shown),
                        Style::default().fg(muted()),
                    ),
                );
            }
        }
    }
}

fn row(frame: &mut Frame, inner: Rect, offset: u16, line: Line<'_>) {
    if offset < inner.height {
        frame.render_widget(
            Paragraph::new(line),
            Rect::new(inner.x, inner.y + offset, inner.width, 1),
        );
    }
}

fn section(frame: &mut Frame, inner: Rect, offset: u16, label: &str) {
    let title = truncate(label, usize::from(inner.width).saturating_sub(2));
    let rest = usize::from(inner.width).saturating_sub(UnicodeWidthStr::width(title.as_str()) + 2);
    row(
        frame,
        inner,
        offset,
        Line::from(vec![
            Span::styled(title, Style::default().fg(muted())),
            Span::styled(
                format!("  {}", "─".repeat(rest)),
                Style::default().fg(dim()),
            ),
        ]),
    );
}

#[allow(clippy::too_many_arguments)]
fn button_at(
    frame: &mut Frame,
    app: &mut App,
    inner: Rect,
    offset: u16,
    x: u16,
    label: &str,
    button: MusicButton,
    color: Color,
    enabled: bool,
) {
    let width = UnicodeWidthStr::width(label) as u16;
    if offset >= inner.height || x + width > inner.right() {
        return;
    }
    frame.render_widget(
        Paragraph::new(label).style(Style::default().fg(color)),
        Rect::new(x, inner.y + offset, width, 1),
    );
    if enabled {
        app.music
            .button_hits
            .push((inner.y + offset, x, x + width, button));
    }
}

fn progress_cells(app: &App, width: usize) -> usize {
    if !matches!(
        app.music.state,
        PlaybackState::Playing | PlaybackState::Paused
    ) {
        return 0;
    }
    app.music
        .current
        .as_ref()
        .and_then(|track| track.duration_secs)
        .filter(|&total| total > 0)
        .map_or(0, |total| {
            ((app.music.elapsed().as_secs_f64() / total as f64).clamp(0.0, 1.0) * width as f64)
                .round() as usize
        })
}

/// Two readable title lines; the second uses an ellipsis for any remainder.
fn track_lines(title: &str, width: usize) -> [String; 2] {
    let clean = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if UnicodeWidthStr::width(clean.as_str()) <= width {
        return [clean, String::new()];
    }
    let mut cells = 0;
    let end = clean
        .grapheme_indices(true)
        .take_while(|(_, glyph)| {
            cells += UnicodeWidthStr::width(*glyph);
            cells <= width
        })
        .map(|(offset, glyph)| offset + glyph.len())
        .last()
        .unwrap_or(0);
    let split = clean[..end]
        .rfind(' ')
        .filter(|&offset| offset > 0)
        .unwrap_or(end);
    [
        clean[..split].to_owned(),
        truncate(clean[split..].trim_start(), width),
    ]
}

/// Tail clipping uses display cells, not chars, for CJK and emoji URLs/titles.
fn tail(value: &str, width: usize) -> String {
    let mut cells = 0;
    let mut start = value.len();
    for (offset, glyph) in value.grapheme_indices(true).rev() {
        let next = UnicodeWidthStr::width(glyph);
        if cells + next > width {
            break;
        }
        cells += next;
        start = offset;
    }
    value[start..].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::Track;
    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::{Terminal, backend::TestBackend};

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn player() -> App {
        let mut app = crate::app::test_app();
        app.music_enabled = true;
        app.music.open = true;
        app
    }

    #[test]
    fn music_sections_are_visible_in_the_full_layout() {
        let mut app = player();
        for (width, height) in [(86, 24), (100, 30), (160, 45)] {
            let screen = render(&mut app, width, height);
            for label in [
                "Your listening",
                "playback",
                "[play]",
                "[stop]",
                "[next]",
                "vol",
                "play a track",
                "song title or URL",
                "up next · 0",
                "No tracks queued",
            ] {
                assert!(
                    screen.contains(label),
                    "{width}x{height} missing {label}:\n{screen}"
                );
            }
            assert!(app.music.area.is_some());
        }
    }

    #[test]
    fn short_panels_prioritize_search_and_only_publish_visible_buttons() {
        let mut app = player();
        let screen = render(&mut app, 100, 16);
        for label in [
            "ready when you are",
            "[play]",
            "play a track",
            "song title or URL",
        ] {
            assert!(screen.contains(label), "missing {label}:\n{screen}");
        }
        let (x, y, width, height) = app.music.area.unwrap();
        for &(row, left, right, _) in &app.music.button_hits {
            assert!(row >= y && row < y + height);
            assert!(left >= x && right <= x + width);
        }
        render(&mut app, 70, 24);
        assert!(app.music.area.is_none());
        assert!(app.music.button_hits.is_empty());
        assert!(!app.music.focused);
    }

    #[test]
    fn player_states_and_queue_overflow_have_clear_labels() {
        let mut app = player();
        for (state, label) in [
            (PlaybackState::Idle, "ready when you are"),
            (
                PlaybackState::Loading("quiet piano".to_owned()),
                "finding your track",
            ),
            (
                PlaybackState::Error("connection refused".to_owned()),
                "playback error",
            ),
            (PlaybackState::Playing, "now playing"),
            (PlaybackState::Paused, "paused"),
        ] {
            app.music.state = state;
            let screen = render(&mut app, 100, 30);
            assert!(screen.contains(label), "missing {label}:\n{screen}");
        }
        app.music.current = Some(Track {
            title: "A late night listening session".to_owned(),
            path: std::path::PathBuf::new(),
            duration_secs: Some(245),
        });
        app.music
            .queue
            .extend((1..=20).map(|n| format!("Queued track {n}")));
        let screen = render(&mut app, 100, 24);
        for label in [
            "A late night",
            "listening",
            "session",
            "0:00 / 4:05",
            "add to queue",
            "up next · 20",
            "more queued",
        ] {
            assert!(screen.contains(label), "missing {label}:\n{screen}");
        }
    }

    #[test]
    fn music_input_queue_and_close_keep_their_existing_interactions() {
        let mut app = player();
        app.music.state = PlaybackState::Paused;
        app.music.focused = true;
        render(&mut app, 100, 24);
        for c in "lofi beats".chars() {
            app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(app.music.input, "lofi beats");
        app.handle_paste(" mix\r\n");
        assert_eq!(app.music.input, "lofi beats mix");
        assert!(app.input.value.is_empty());
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(
            app.music.queue.front().map(String::as_str),
            Some("lofi beats mix")
        );
        assert!(app.music.input.is_empty());
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.music.focused);
        let (row, left, right, _) = app
            .music
            .button_hits
            .iter()
            .find(|hit| hit.3 == MusicButton::Close)
            .copied()
            .unwrap();
        assert_eq!(right - left, 3);
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: left + 1,
            row,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!app.music.open);
        assert!(!app.music.focused);
    }

    #[test]
    fn long_unicode_titles_and_search_tails_fit_display_cells() {
        for value in [
            "a long song title that needs wrapping",
            "夜の音楽 🎧 café",
            "e\u{301}e\u{301}e\u{301} nightly mix",
        ] {
            for width in 0..20 {
                for line in track_lines(value, width) {
                    assert!(
                        UnicodeWidthStr::width(line.as_str()) <= width,
                        "{width}: {line}"
                    );
                }
                let clipped = tail(value, width);
                assert!(value.ends_with(&clipped));
                assert!(UnicodeWidthStr::width(clipped.as_str()) <= width);
            }
        }
    }
}
