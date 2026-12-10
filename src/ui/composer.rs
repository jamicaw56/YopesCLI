use super::*;

pub(super) fn composer_height(app: &App, width: u16, height: u16) -> u16 {
    let content_width = width.saturating_sub(6).max(1);
    let lines = wrapped_line_count(&app.input.with_cursor(), content_width);
    // A short terminal keeps its transcript rows: the composer shrinks first.
    let max = (height.saturating_sub(10) / 2).clamp(1, 6);
    // Two rows are the frame the text sits in.
    (lines as u16).clamp(1, max) + 2
}

pub(super) fn draw_composer(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.width < 8 || area.height < 3 {
        return;
    }
    // The prompt is the one box the reader types inside, so it wears the same
    // rounded frame and two-column gutter as every other box: one border, one
    // place the text starts, and no rail to explain.
    let bg = surface(8);
    let pulse = matches!(app.send_pulse, Some(mark) if app.spinner.saturating_sub(mark) < 5);
    let border = if app.tools_mode == ToolsMode::Auto {
        // The armed permission mode colors the frame: the one cue that matters
        // before the next keystroke runs commands.
        warning()
    } else if pulse {
        // Input registered, turn running: the frame flashes for half a second.
        blend(panel_glow(), accent(), 55)
    } else if app.is_busy() {
        // The rim settles to the quiet glass edge while a turn streams; the
        // live row underneath carries the motion.
        panel_edge()
    } else {
        panel_glow()
    };
    let block = Block::bordered()
        .border_type(crate::theme::border())
        .border_style(Style::default().fg(border))
        .style(Style::default().bg(bg))
        .padding(Padding::new(2, 2, 0, 0));
    // The frame sits on the shell's two-column margin, so the prompt lines up
    // with the transcript and the status row instead of touching both edges.
    let field = Rect {
        x: area.x.saturating_add(2),
        width: area.width.saturating_sub(4),
        ..area
    };
    let target = block.inner(field);
    frame.render_widget(block, field);
    app.composer_area = Some(target);
    if target.width == 0 || target.height == 0 {
        return;
    }
    // A cursor after a trailing newline sits on a fresh row the wrap count
    // folds into the last one; keep that row inside the viewport.
    let mut before = wrapped_line_count(app.input.before_cursor(), target.width).saturating_sub(1);
    if app.input.before_cursor().ends_with('\n') {
        before += 1;
    }
    let height = usize::from(target.height);
    if before < app.input_scroll {
        app.input_scroll = before;
    } else if before >= app.input_scroll.saturating_add(height) {
        app.input_scroll = before.saturating_add(1).saturating_sub(height);
    }
    // An empty prompt teaches the two keys that open everything else, instead
    // of showing a lone caret on an empty band.
    let text = if app.input.value.is_empty() && !app.is_busy() {
        Text::from(Line::from(vec![
            typing_caret(app.spinner, app.typing_tick()),
            Span::styled("  Ask anything", Style::default().fg(dim())),
        ]))
    } else {
        render_composer_text(&app.input, typing_caret(app.spinner, app.typing_tick()))
    };
    frame.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .scroll((app.input_scroll.min(u16::MAX as usize) as u16, 0)),
        target,
    );
}

/// The composer caret: a steady bar at rest, and a bright bar that throbs and
/// shifts width for a few ticks after each keystroke, so typing reads as
/// motion without the whole composer repainting.
fn typing_caret(step: usize, elapsed: Option<usize>) -> Span<'static> {
    let accent = crate::theme::current().accent2;
    let Some(elapsed) = elapsed.filter(|_| perf::motion() == perf::Motion::Full) else {
        return Span::styled("▌", Style::default().fg(accent));
    };
    let full = crate::app::App::TYPING_TICKS;
    let glow = (full - elapsed) * 100 / full;
    let color = blend(accent, crate::theme::current().text, glow);
    let glyph = if step % 2 == 0 { "▌" } else { "▍" };
    Span::styled(glyph, Style::default().fg(color))
}

fn render_composer_text(input: &Input, caret: Span<'static>) -> Text<'static> {
    let sel = input.selection();
    let sel_style = Style::default().add_modifier(Modifier::REVERSED);
    let norm_style = Style::default().fg(text());
    let style_at = |start: usize| match &sel {
        Some(range) if start >= range.start && start < range.end => sel_style,
        _ => norm_style,
    };

    enum Seg {
        // One styled byte range, emitted as a single span.
        Run(usize, usize, Style),
        Cursor,
        Break,
    }

    // Slice-based runs: one span per styled range instead of a chunk per char.
    let mut segs: Vec<Seg> = Vec::new();
    let mut run: Option<(usize, Style)> = None;
    for (offset, ch) in input.value.char_indices() {
        if offset == input.cursor {
            if let Some((start, style)) = run.take() {
                segs.push(Seg::Run(start, offset, style));
            }
            segs.push(Seg::Cursor);
        }
        if ch == '\n' {
            if let Some((start, style)) = run.take() {
                segs.push(Seg::Run(start, offset, style));
            }
            segs.push(Seg::Break);
            continue;
        }
        let style = style_at(offset);
        match run {
            Some((_, run_style)) if run_style == style => {}
            Some((start, run_style)) => {
                segs.push(Seg::Run(start, offset, run_style));
                run = Some((offset, style));
            }
            None => run = Some((offset, style)),
        }
    }
    if let Some((start, style)) = run {
        segs.push(Seg::Run(start, input.value.len(), style));
    }
    if input.cursor == input.value.len() {
        segs.push(Seg::Cursor);
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut spans: Vec<Span<'static>> = Vec::new();
    for seg in segs {
        match seg {
            Seg::Run(start, end, style) => {
                spans.push(Span::styled(input.value[start..end].to_owned(), style));
            }
            Seg::Cursor => spans.push(caret.clone()),
            Seg::Break => lines.push(Line::from(std::mem::take(&mut spans))),
        }
    }
    lines.push(Line::from(spans));

    Text::from(lines)
}

#[cfg(test)]
mod tests {
    use super::{context_label, header_right, token_label};
    /// The composer caret animates only while a keystroke is fresh: a glowing
    /// narrower bar that settles back into the steady caret.
    #[test]
    fn the_composer_caret_throbs_after_a_keystroke() {
        let rest = super::typing_caret(0, None);
        assert_eq!(rest.content, "▌");

        let live = super::typing_caret(0, Some(0));
        assert_eq!(live.content, "▌");
        assert_ne!(live.style.fg, Some(crate::theme::current().accent2));

        // Alternate ticks swap the glyph, so the caret pulses in width too.
        assert_eq!(super::typing_caret(1, Some(1)).content, "▍");

        let mut app = crate::app::test_app();
        app.typing_pulse = Some(app.spinner);
        assert_eq!(app.typing_tick(), Some(0));
        for _ in 0..crate::app::App::TYPING_TICKS {
            app.spinner = app.spinner.wrapping_add(1);
        }
        assert_eq!(app.typing_tick(), None, "the caret never settles");
    }

    #[test]
    fn the_token_label_names_both_directions() {
        assert_eq!(token_label(Some((12_300, 4_500))), "↑12.3k ↓4.5k");
        // Nothing billed yet, or a provider that reports no usage: no row.
        assert_eq!(token_label(None), "");
        assert_eq!(token_label(Some((0, 0))), "");
    }

    #[test]
    fn header_right_shows_provider_model_and_spend() {
        // Full width: everything shows.
        let wide = header_right("anthropic", "claude-sonnet-4", "$0.12", 200);
        assert_eq!(wide, "anthropic · claude-sonnet-4 · $0.12");
        // Narrow: the provider name drops first, the model and spend survive.
        let narrow = header_right("anthropic", "claude-sonnet-4", "$0.12", 20);
        assert_eq!(narrow, "claude-sonnet-4 · $0.12");
        // A provider with no price drops the spend segment: no dangling
        // separator where it used to sit.
        assert_eq!(header_right("p", "m", "", 200), "p · m");
    }

    /// Reading history says how much is below, and Ctrl+End comes back.
    #[test]
    fn a_scrolled_up_view_says_how_much_is_below_and_ctrl_end_returns() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut app = crate::app::test_app();
        for index in 0..40 {
            app.session.messages.push(crate::session::Message::new(
                crate::session::Role::User,
                format!("line {index}"),
            ));
        }
        assert!(!app.scrolled_back(), "the tail is followed by default");
        app.scroll_up(12);
        // The hint reads the count the next draw publishes.
        app.hidden_below = 12;
        assert!(app.scrolled_back());

        app.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::CONTROL));
        assert!(app.follow_tail, "Ctrl+End follows the tail again");
        assert_eq!(app.hidden_below, 0);
        assert!(!app.scrolled_back(), "the hint goes away");
    }

    #[test]
    fn header_has_no_signal_meter_after_a_timed_reply() {
        use crate::session::{Message, Role, Usage};
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        let expected = super::header_right(
            app.backend.provider_label(),
            app.backend.model_display(),
            &app.spent_cost(),
            96,
        );
        let mut reply = Message::new(Role::Assistant, "Ready");
        reply.usage = Some(Usage {
            ttft_ms: 200,
            ..Usage::default()
        });
        app.session.messages.push(reply);
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let header = screen_row(&terminal, 0);
        assert!(
            header.trim_end().ends_with(&expected),
            "the model line closes the app bar: {header}"
        );
        assert!(
            !header.contains("yopes"),
            "the brand leaves the bar once a session starts: {header}"
        );
        assert!(!header.chars().any(|c| "▁▃▅█".contains(c)), "{header}");
    }

    /// The landing page keeps the brand in the bar; its hero is the big one.
    #[test]
    fn the_app_bar_keeps_the_brand_on_the_landing_page() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let header = screen_row(&terminal, 0);
        assert!(
            header.trim_start().starts_with("◆ yopes"),
            "the landing bar lost its identity: {header}"
        );
    }

    #[test]
    fn the_footer_names_the_context_load_and_its_window() {
        assert_eq!(context_label(12_800, 128_000), "ctx 12.8K/128K");
        // A million-token window reads as `1M`, not five digits.
        assert_eq!(context_label(383_000, 1_000_000), "ctx 383K/1M");
        // An empty transcript shows no context row at all.
        assert_eq!(context_label(0, 128_000), "");
        // A malformed window of 0 still renders instead of panicking.
        assert_eq!(context_label(500, 0), "ctx 500/0");
    }

    /// Nine tabs with long titles must all stay visible on a terminal that
    /// cannot fit them at full width: the labels shrink to the tab numbers,
    /// no tab poofs.
    #[test]
    fn tabs_shrink_instead_of_poofing_on_a_small_terminal() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        for _ in 0..8 {
            app.open_tab();
        }
        let backend = TestBackend::new(120, 24);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let row = screen_row(&terminal, 1);
        for index in 1..=9u16 {
            assert!(
                row.contains(&index.to_string()),
                "tab {index} is missing from the tab row: {row}"
            );
        }
        // Every tab keeps a click hit-box, so switching still reaches all of them.
        assert_eq!(app.tab_hits.len(), 9);
    }

    /// The context load closes the footer row: with messages in the session it
    /// sits after the permission badge, and no tab shares that row.
    #[test]
    fn the_context_load_closes_the_footer_row() {
        use crate::session::{Message, Role};
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        app.open_tab();
        // A few hundred characters estimate to a non-zero context load, and
        // the new tab is the active one, so the message goes in after it.
        app.session
            .messages
            .push(Message::new(Role::User, "hi".repeat(200)));
        let mut terminal = Terminal::new(TestBackend::new(120, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        // The status row is the last row of the shell: no rule above it, the
        // prompt band takes that space back for the conversation.
        let footer = screen_row(&terminal, 23);
        assert!(
            footer.contains("ctx "),
            "the context load is missing from the footer: {footer}"
        );
        // Order: badge, then the context load. The tabs moved to their own row.
        let badge = footer.find("[ON]").expect("badge");
        let ctx = footer.find("ctx ").expect("context load");
        assert!(badge < ctx, "wrong order: {footer}");
        assert!(
            !footer.contains(" │ "),
            "tabs still in the footer: {footer}"
        );
    }

    #[test]
    fn the_status_footer_is_separated_from_the_prompt() {
        use ratatui::{Terminal, backend::TestBackend, style::Color};

        let mut app = crate::app::test_app();
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        // The prompt is framed and tinted; the status row under the frame is
        // not, so the two zones separate without a rule between them.
        let bottom = screen_row(&terminal, 22);
        assert!(bottom.contains('╰'), "the frame floor is missing: {bottom}");
        let prompt = screen_row(&terminal, 21);
        assert!(prompt.contains('│'), "the frame side is missing: {prompt}");
        assert_ne!(
            terminal.backend().buffer()[(5, 21)].bg,
            Color::Reset,
            "the prompt band is not tinted: {prompt}"
        );
        let footer = screen_row(&terminal, 23);
        assert_ne!(
            terminal.backend().buffer()[(5, 23)].bg,
            terminal.backend().buffer()[(5, 21)].bg,
            "the status row sits inside the prompt band"
        );
        assert!(!footer.contains("Alt+H sessions"));
        assert!(footer.contains("build"), "{footer}");
        assert!(footer.contains("[ON]"), "{footer}");
        assert!(
            footer.trim_start().starts_with("enter send"),
            "the idle status row teaches the keys: {footer}"
        );
    }

    #[test]
    fn landing_hints_and_the_centered_session_browser_are_visible() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let landing = (0..30)
            .map(|row| screen_row(&terminal, row))
            .collect::<Vec<_>>()
            .join("\n");
        for hint in [
            "quick keys",
            "Alt+Enter",
            "Shift+Tab",
            "Ctrl+N",
            "Ctrl+G",
            "all shortcuts",
        ] {
            assert!(landing.contains(hint), "missing {hint}: {landing}");
        }

        app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT));
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let title_row = (0..30)
            .find(|row| screen_row(&terminal, *row).contains("sessions · Alt+H"))
            .expect("centered session browser title");
        assert!(
            (12..=15).contains(&title_row),
            "session browser is not centered: row {title_row}"
        );
    }

    fn screen_row(terminal: &ratatui::Terminal<ratatui::backend::TestBackend>, row: u16) -> String {
        let width = terminal.backend().buffer().area.width;
        (0..width)
            .map(|column| {
                terminal.backend().buffer()[(column, row)]
                    .symbol()
                    .to_string()
            })
            .collect()
    }

    /// The prompt wears the same rounded frame as every other box, and the
    /// click map still covers the text row it draws.
    #[test]
    fn the_composer_is_a_framed_field() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        app.input.set("hello");
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let rows = (0..24)
            .map(|row| screen_row(&terminal, row))
            .collect::<Vec<_>>();
        let prompt = rows
            .iter()
            .position(|row| row.contains("hello"))
            .unwrap_or_else(|| panic!("no prompt: {rows:#?}"));
        assert!(
            prompt as u16 >= 20,
            "the prompt sits in the dock: {rows:#?}"
        );
        // The frame: corners above and below, sides on the text row.
        assert!(rows[prompt].contains('│'), "{}", rows[prompt]);
        assert!(
            rows[prompt - 1].contains('╭') && rows[prompt - 1].contains('╮'),
            "{}",
            rows[prompt - 1]
        );
        assert!(rows[prompt + 1].contains('╰'), "{}", rows[prompt + 1]);
        // The frame sits on the shell margin, the text two columns inside it.
        assert!(rows[prompt].starts_with("  │  hello"), "{}", rows[prompt]);
        // The click map covers the text row, not a border row.
        let area = app.composer_area.expect("composer area");
        assert_eq!(u16::from(area.y), prompt as u16);
    }

    #[test]
    fn the_backdrop_paints_empty_cells_without_hiding_text() {
        use ratatui::{Terminal, backend::TestBackend, style::Color};

        let mut app = crate::app::test_app();
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let cell = &terminal.backend().buffer()[(0, 0)];
        assert_ne!(cell.bg, Color::Reset, "backdrop was not drawn");
        let landing = (0..24)
            .map(|row| screen_row(&terminal, row))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(landing.contains("quick keys"), "{landing}");
    }

    /// A checklist longer than the panel follows the first unfinished task,
    /// and an explicit wheel offset scrolls it back up.
    #[test]
    fn the_progress_panel_follows_the_current_task_and_scrolls() {
        use crate::session::TaskState;
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        app.session.tasks = (0..10)
            .map(|index| TaskState {
                text: format!("task-{index}"),
                done: index < 5,
            })
            .collect();
        let mut terminal = Terminal::new(TestBackend::new(60, 5)).unwrap();
        let text = |terminal: &Terminal<TestBackend>| {
            (0..5)
                .map(|row| screen_row(terminal, row))
                .collect::<Vec<_>>()
                .join("\n")
        };
        terminal
            .draw(|frame| super::draw_progress(frame, &mut app, frame.area()))
            .unwrap();
        let followed = text(&terminal);
        assert!(
            followed.contains("task-5"),
            "current task hidden: {followed}"
        );
        assert!(
            !followed.contains("task-0"),
            "finished work crowds out the current task: {followed}"
        );
        assert!(followed.contains("progress 5/10"), "{followed}");

        app.progress_scroll = Some(0);
        terminal
            .draw(|frame| super::draw_progress(frame, &mut app, frame.area()))
            .unwrap();
        let scrolled = text(&terminal);
        assert!(
            scrolled.contains("task-0"),
            "the wheel cannot scroll up: {scrolled}"
        );
        assert!(scrolled.contains("wheel to scroll"), "{scrolled}");
    }

    /// The header keeps only the mode dot and the provider line: the
    /// permission badge lives in the footer, the tabs on their own row.
    #[test]
    fn the_header_holds_no_badge_and_no_tabs() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        app.open_tab();
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let header = screen_row(&terminal, 0);
        let tabs = screen_row(&terminal, 1);
        let footer = screen_row(&terminal, 23);
        assert!(!header.contains("[ON]"), "badge in header: {header}");
        assert!(!header.contains(" │ "), "tab separator in header: {header}");
        assert!(!header.contains("build"), "mode in header: {header}");
        assert!(tabs.contains(" │ "), "no tabs on the tab row: {tabs}");
        assert!(footer.contains("build"), "no mode in footer: {footer}");
        assert!(footer.contains("[ON]"), "no badge in footer: {footer}");
        assert!(
            !footer.contains(" │ "),
            "tabs still in the footer: {footer}"
        );
    }
}
