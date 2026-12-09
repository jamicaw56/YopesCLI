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
    let brand_width: u16 = 7; // "◆ yopes"
    let mut spans = vec![Span::styled("◆ ", Style::default().fg(accent2()))];
    spans.extend(gradient("yopes", accent2(), accent(), true));
    let mut used = brand_width;
    // The workspace drops before the model does: where you are matters, but
    // which model answers matters more while a turn runs.
    let room = inner.width.saturating_sub(brand_width + right_width + 3);
    if room >= 8 {
        let workspace = truncate(&workspace_label(app.working_dir()), usize::from(room));
        used += 2 + UnicodeWidthStr::width(workspace.as_str()) as u16;
        spans.push(Span::styled("  ", Style::default()));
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

/// The permission badge: the word and the color the footer shows for the
/// current `/set tools` mode.
fn permission_badge(mode: ToolsMode) -> (&'static str, Style) {
    match mode {
        ToolsMode::On => ("[ON]", Style::default().fg(dim())),
        ToolsMode::Ask => ("[ASK]", Style::default().fg(dim())),
        ToolsMode::Off => ("[OFF]", Style::default().fg(dim())),
        ToolsMode::Auto => (
            "[YOLO]",
            Style::default().fg(warning()).add_modifier(Modifier::BOLD),
        ),
        ToolsMode::Dangerous => (
            "[DANGER]",
            Style::default().fg(error()).add_modifier(Modifier::BOLD),
        ),
    }
}

/// The header's right side: provider, model and spend.
///
/// The context load lives at the bottom right, next to the message count, so
/// the header's right side stays short. A narrow terminal drops the least
/// useful segments from the front, the model name first.
fn header_right(provider: &str, model: &str, cost: &str, budget: usize) -> String {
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

/// The context load as `ctx used/window`, for the footer's right side.
fn context_label(context: u64, window: u64) -> String {
    if context == 0 {
        return String::new();
    }
    format!("ctx {}/{}", format_context(context), format_context(window))
}

/// The color `blend%` of the way from `from` to `to`, per channel.
pub(super) fn blend(from: Color, to: Color, blend: usize) -> Color {
    let (Color::Rgb(fr, fg, fb), Color::Rgb(tr, tg, tb)) = (from, to) else {
        return to;
    };
    let mix = |f: u8, t: u8| {
        // Widened math: the target channel can sit below the source, so the
        // interpolation runs in i32 before clamping back into a byte.
        let f = i32::from(f);
        let t = i32::from(t);
        (f + (t - f) * blend as i32 / 100).clamp(0, 255) as u8
    };
    Color::Rgb(mix(fr, tr), mix(fg, tg), mix(fb, tb))
}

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
    let bg = surface(7);
    let pulse = matches!(app.send_pulse, Some(mark) if app.spinner.saturating_sub(mark) < 5);
    let border = if app.tools_mode == ToolsMode::Auto {
        // The armed permission mode colors the frame: the one cue that matters
        // before the next keystroke runs commands.
        warning()
    } else if pulse {
        // Input registered, turn running: the frame flashes for half a second.
        blend(accent2(), text(), 50)
    } else if app.is_busy() {
        muted()
    } else {
        accent2()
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

/// The native progress panel: the session's task checklist above the composer.
///
/// The window follows the first unfinished task, so a run that completes a row
/// scrolls the checklist by itself; the mouse wheel sets an explicit offset.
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

/// The session tabs, on their own row under the header.
///
/// The row belongs to the tabs alone: the permission badge and the context
/// load stay in the footer, so a bar full of sessions never squeezes them.
pub(super) fn draw_tab_bar(frame: &mut Frame, app: &mut App, area: Rect) {
    let inner = padded(area, 2);
    if inner.width < 12 {
        return;
    }
    let sep_w: u16 = 3; // " │ " between two tabs
    let close_w: u16 = 2; // " ×" after each tab label
    let plus_w: u16 = 3; // " +" opens a tab
    let prefix_w: u16 = 2; // the active rail, blank on the other tabs

    let tab_count = app.tab_count();
    let markers: Vec<String> = (0..tab_count)
        .map(|index| {
            if app.tab_streaming(index) {
                format!("{LIVE_DOT} ")
            } else if app.tab_busy(index) {
                "! ".to_owned()
            } else {
                String::new()
            }
        })
        .collect();
    let labels: Vec<String> = (0..tab_count)
        .map(|index| format!("{} {}", index + 1, app.tab_title(index)))
        .collect();
    let marker_w = |index: usize| UnicodeWidthStr::width(markers[index].as_str()) as u16;
    let tab_w = |index: usize, label: &str| -> u16 {
        prefix_w + marker_w(index) + UnicodeWidthStr::width(label) as u16 + close_w
    };
    let seps = sep_w * tab_count.saturating_sub(1) as u16;
    let full: u16 = (0..tab_count)
        .map(|index| tab_w(index, &labels[index]))
        .sum::<u16>()
        + seps;
    let smallest: u16 = (0..tab_count).map(|index| tab_w(index, "9")).sum::<u16>() + seps;

    // The labels shrink to the tab numbers before any tab drops from the row.
    // The active tab earns twice the share, so its title stays readable.
    let active = app.tab_index();
    let mut labels = labels;
    let budget = inner.width.saturating_sub(plus_w);
    if full > budget {
        let shareable = budget.saturating_sub(smallest);
        let per_tab = if tab_count > 0 {
            usize::from(shareable / tab_count as u16)
        } else {
            0
        };
        for (index, label) in labels.iter_mut().enumerate() {
            let cells = if index == active {
                per_tab.saturating_mul(2)
            } else {
                per_tab
            };
            *label = truncate(label, cells.max(1));
        }
    }

    // Fit the tabs left to right, dropping the last ones when even the shrunk
    // labels do not fit: a `+N` count names what went. The widths add up to the
    // row, so the hit-boxes below land on real screen columns.
    let mut shown = tab_count;
    let mut used = 0u16;
    for (index, label) in labels.iter().enumerate() {
        let sep = if index > 0 { sep_w } else { 0 };
        let w = sep + tab_w(index, label);
        if used + w > budget {
            shown = index;
            break;
        }
        used += w;
    }
    let overflow = tab_count - shown;

    // Session tabs: a turning ring while a tab streams, `!` when it wants a
    // decision. Click or Alt+1..9 to switch; the active one is accent + bold.
    app.tab_hits.clear();
    app.tab_close_hits.clear();
    app.tab_new_hit = None;
    let row = inner.y;
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut cursor = inner.x;
    for index in 0..shown {
        if index > 0 {
            spans.push(Span::styled(" │ ", Style::default().fg(dim())));
            cursor += sep_w;
        }
        // The active session owns a rail instead of a brighter word alone: a
        // tab row reads as a set of chips, one of them lit.
        let prefix = if index == active { "▌ " } else { "  " };
        spans.push(Span::styled(
            prefix,
            Style::default().fg(if index == active { accent() } else { dim() }),
        ));
        cursor += prefix_w;
        if !markers[index].is_empty() {
            let marker_style = if app.tab_busy(index) && !app.tab_streaming(index) {
                Style::default().fg(warning()).add_modifier(Modifier::BOLD)
            } else if app.tab_streaming(index) {
                // A streaming tab breathes instead of spinning: the tab row
                // never reflows while requests run in the background.
                breathe(app.spinner, dim(), accent())
            } else {
                Style::default().fg(accent())
            };
            spans.push(Span::styled(markers[index].clone(), marker_style));
            cursor += marker_w(index);
        }
        let style = if index == active {
            Style::default().fg(accent()).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(muted())
        };
        let label_w = UnicodeWidthStr::width(labels[index].as_str()) as u16;
        spans.push(Span::styled(labels[index].clone(), style));
        app.tab_hits.push((cursor, cursor + label_w, row, index));
        cursor += label_w;
        // `×` after each label: mouse users close that tab without switching.
        spans.push(Span::styled(" ×", Style::default().fg(dim())));
        app.tab_close_hits
            .push((cursor, cursor + close_w, row, index));
        cursor += close_w;
    }
    if shown == tab_count {
        spans.push(Span::styled(
            " +",
            Style::default().fg(accent()).add_modifier(Modifier::BOLD),
        ));
        let start = cursor;
        app.tab_new_hit = Some((start + 1, start + plus_w, row));
    } else {
        // Hidden tabs are never silent: the count says what did not fit, and
        // Alt+1..9 still reaches every one of them.
        spans.push(Span::styled(
            format!(" +{overflow}"),
            Style::default().fg(dim()),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), inner);
}

/// The billed tokens as `↑12.3k ↓4.5k`, for the footer beside the context
/// load. Empty until a provider reports usage, so no estimate poses as a
/// bill.
fn token_label(spent: Option<(u64, u64)>) -> String {
    match spent {
        Some((prompt, completion)) if prompt + completion > 0 => {
            format!("↑{} ↓{}", format_tokens(prompt), format_tokens(completion))
        }
        _ => String::new(),
    }
}

pub(super) fn footer_height(app: &mut App, width: u16, height: u16) -> u16 {
    // The row is padded two columns on each side, and the right group keeps
    // its own width: what is left is where the status text wraps.
    let inner_width = width.saturating_sub(4);
    let right = footer_right(app, inner_width).width;
    let left_width = inner_width.saturating_sub(right.saturating_add(2)).max(1);
    let live: String = footer_live(app, app.spinner)
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    let rows = wrapped_line_count(&live, left_width) as u16;
    // Six rows at most: a long provider error reads in full, and the
    // transcript keeps the rest of a short terminal.
    rows.clamp(1, 6).min(height.saturating_sub(6).max(1))
}

pub(super) fn draw_footer(frame: &mut Frame, app: &mut App, area: Rect) {
    // One status row under the prompt band: the live turn on the left, the
    // mode, permission and load on the right. The old footer carried its own
    // rule on top of the separator rule, so two hairlines bracketed one input.
    let inner = padded(area, 2);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    app.tail_hint_area = None;
    let right = footer_right(app, inner.width);
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(2),
            Constraint::Length(right.width),
        ])
        .split(inner);
    if let Some((_, hint_width)) = &right.hint {
        app.tail_hint_area = Some(Rect::new(columns[2].x, columns[2].y, *hint_width, 1));
    }
    frame.render_widget(Paragraph::new(Line::from(right.spans)), columns[2]);
    // The live row wraps onto the rows above the prompt band: a long error is
    // readable instead of being cut off at the frame's edge.
    let step = app.spinner;
    let live = footer_live(app, step);
    frame.render_widget(
        Paragraph::new(Text::from(vec![Line::from(live)])).wrap(Wrap { trim: false }),
        columns[0],
    );
}

/// The right side of the status row: mode, permission badge and the load
/// numbers, fitted to the room they have. Pure, so the row's height can be
/// measured before anything is drawn.
struct FooterRight {
    spans: Vec<Span<'static>>,
    width: u16,
    /// The scroll-back hint and the width it fills, for its click area.
    hint: Option<(String, u16)>,
}

fn footer_right(app: &mut App, inner_width: u16) -> FooterRight {
    let context = app.context_tokens();
    let window = app
        .model_context_window()
        .map(|w| w.max(context))
        .unwrap_or_else(|| DEFAULT_CONTEXT_WINDOW.max(context));
    let ctx = context_label(context, window);
    let tokens = token_label(app.display_tokens());
    let (badge, badge_style) = permission_badge(app.tools_mode);
    let badge_w = UnicodeWidthStr::width(badge) as u16;
    let gap: u16 = 3; // " · " between the three groups
    let ctx_w = UnicodeWidthStr::width(ctx.as_str()) as u16;
    let ctx_cost = if ctx.is_empty() { 0 } else { gap + ctx_w };
    let tokens_w = UnicodeWidthStr::width(tokens.as_str()) as u16;
    let tokens_cost = if tokens.is_empty() { 0 } else { gap + tokens_w };
    let mode = format!("{} {}", app.mode.icon(), app.mode.label());
    let mode_w = UnicodeWidthStr::width(mode.as_str()) as u16;
    // A goal carries its progress beside the permission badge: the checklist
    // from todo_write is the only honest measure of how close the goal is.
    let goal = app.goal_progress_label();
    let goal_cost = goal
        .as_ref()
        .map(|label| gap + UnicodeWidthStr::width(label.as_str()) as u16)
        .unwrap_or(0);
    // Scrolled away from the live output: the way back joins the right side
    // of the row. It outranks the load numbers — the reader came here for the
    // history, not for the context meter — but never the mode or the
    // permission badge: those say what the next keypress may run.
    let hint = app
        .scrolled_back()
        .then(|| format!("↓ {} more · ctrl+end", app.hidden_below))
        .filter(|hint| UnicodeWidthStr::width(hint.as_str()) as u16 + 12 < inner_width);
    let hint_width = hint
        .as_ref()
        .map(|hint| UnicodeWidthStr::width(hint.as_str()) as u16)
        .unwrap_or(0);
    let hint_cost = if hint.is_some() { hint_width + gap } else { 0 };
    // The mode and the badge never drop. The token arrows outrank the goal and
    // the context load, and the narrow-terminal squeeze takes the goal, then
    // the context load, in that order.
    let base = mode_w + gap + badge_w + hint_cost;
    let keep_goal = goal_cost > 0 && base + goal_cost <= inner_width;
    let keep_tokens = tokens_cost > 0
        && base + if keep_goal { goal_cost } else { 0 } + tokens_cost <= inner_width;
    let keep_ctx = ctx_cost > 0
        && base
            + if keep_goal { goal_cost } else { 0 }
            + if keep_tokens { tokens_cost } else { 0 }
            + ctx_cost
            <= inner_width;
    let width = (base
        + if keep_goal { goal_cost } else { 0 }
        + if keep_tokens { tokens_cost } else { 0 }
        + if keep_ctx { ctx_cost } else { 0 })
    .min(inner_width);

    let mut spans: Vec<Span<'static>> = vec![];
    if let Some(hint) = &hint {
        spans.push(Span::styled(
            hint.clone(),
            Style::default().fg(accent2()).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(" · ", Style::default().fg(dim())));
    }
    spans.extend([
        Span::styled(
            mode,
            Style::default()
                .fg(app.mode.color())
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(" · ", Style::default().fg(dim())),
        Span::styled(badge, badge_style),
    ]);
    if keep_goal && let Some(goal) = goal {
        spans.push(Span::styled(" · ", Style::default().fg(dim())));
        spans.push(Span::styled(goal, Style::default().fg(accent2())));
    }
    if keep_tokens {
        spans.push(Span::styled(" · ", Style::default().fg(dim())));
        spans.push(Span::styled(tokens, Style::default().fg(muted())));
    }
    if keep_ctx {
        spans.push(Span::styled(" · ", Style::default().fg(dim())));
        spans.push(Span::styled(ctx, Style::default().fg(muted())));
    }
    FooterRight {
        spans,
        width,
        hint: hint.map(|hint| (hint, hint_width)),
    }
}

/// The left side of the status row: what is happening now. Pure, so the row's
/// height can be measured before it is drawn.
fn footer_live(app: &App, step: usize) -> Vec<Span<'static>> {
    // The live row animates by light, not by a spinning glyph: the status
    // word is swept and the dot beside it breathes, so nothing on this row
    // reflows while a turn runs.
    let mut live: Vec<Span<'static>> = Vec::new();
    if app.approval.is_some() {
        live.push(Span::styled(
            "approval needed · enter run · a always allow · shift+tab yolo · esc deny · v diff",
            Style::default().fg(accent()),
        ));
    } else if let Some(retry) = &app.retry {
        // A retry in flight: the wait counts down on the ticker, so a slow
        // provider neither looks like a hang nor a frozen number.
        live.extend(live_label("retrying", step, error(), warning()));
        live.push(Span::styled(
            format!(
                " in {}s · attempt {} · {}",
                retry.remaining_secs(),
                retry.attempt,
                retry.reason
            ),
            Style::default().fg(error()),
        ));
    } else if let Some(running) = &app.running_tool {
        let elapsed = app.running_tool_elapsed().unwrap_or_default();
        live.extend(live_label("running", step, accent2(), accent()));
        live.push(Span::styled(
            format!(" {} · {elapsed:.1}s", running.call.function.name),
            Style::default().fg(accent2()),
        ));
    } else if let Some(elapsed) = app.elapsed_seconds() {
        // Compaction is a request of its own: say so instead of "thinking".
        if app.compaction_active() {
            live.extend(live_label("compacting context", step, warning(), accent2()));
            live.push(Span::styled(
                format!(" · {elapsed:.1}s · esc stop"),
                Style::default().fg(warning()),
            ));
        } else if let Some(notice) = &app.notice {
            // A command typed mid-turn confirms itself here: the "thinking"
            // line would otherwise bury its notice for as long as the stream
            // runs, and the notice expires unseen.
            let color = match notice.kind {
                NoticeKind::Info => muted(),
                NoticeKind::Error => error(),
            };
            live.push(Span::styled(LIVE_DOT, breathe(step, dim(), color)));
            live.push(Span::styled(
                format!(" {} · {elapsed:.1}s · esc stop", notice.message),
                Style::default().fg(color),
            ));
        } else {
            let progress = match app.stream_tool_progress() {
                Some((name, detail, bytes)) => {
                    let size = format_bytes(bytes);
                    if detail.is_empty() {
                        format!("{name} · {size}")
                    } else {
                        format!("{name} {detail} · {size}")
                    }
                }
                None => String::new(),
            };
            if progress.is_empty() {
                live.extend(live_label("thinking", step, muted(), accent2()));
            } else {
                live.push(Span::styled(LIVE_DOT, breathe(step, dim(), accent())));
                live.extend(shimmer(&progress, step, accent2(), text_idle()));
            }
            let mut tail = format!(" · {elapsed:.1}s");
            if let Some((_, out_tokens)) = app.stream_tokens() {
                if out_tokens > 0 {
                    // The footer's ↑↓ arrows already carry the token counts;
                    // this row only adds the pace they arrive at.
                    let rate = out_tokens as f64 / elapsed.max(0.2);
                    tail.push_str(&format!(" · {rate:.0} t/s"));
                }
            }
            tail.push_str(" · esc stop");
            live.push(Span::styled(tail, Style::default().fg(accent2())));
        }
    } else if app.fetching_models {
        live.extend(live_label("fetching models", step, muted(), accent()));
        live.push(Span::styled(" · esc stop", Style::default().fg(accent())));
    } else if app.generating_image {
        // An image model takes a minute: say what is being waited on instead
        // of sitting on an idle row. There is no interrupt to offer: the
        // request is a detached task that ends when the endpoint answers.
        live.extend(live_label("generating image", step, muted(), accent()));
    } else if let Some(notice) = &app.notice {
        live.push(Span::styled(
            notice.message.clone(),
            Style::default().fg(match notice.kind {
                NoticeKind::Info => muted(),
                NoticeKind::Error => error(),
            }),
        ));
    }
    // An idle row teaches the two keys that open everything else instead of
    // staying blank: the status row is always on screen, so it is the one
    // place a hint never costs the conversation a line.
    if live.is_empty() {
        // The keys carry the accent and the words that say what they do stay
        // quiet: the idle row points at the three ways in instead of reading
        // as one more gray sentence.
        for (index, part) in ["enter", " send · ", "/", " commands · ", "F1", " help"]
            .into_iter()
            .enumerate()
        {
            let color = if index % 2 == 0 { accent2() } else { dim() };
            live.push(Span::styled(part, Style::default().fg(color)));
        }
    }
    // The caller wraps this over the footer's rows: a long message reads in
    // full instead of stopping at an ellipsis.
    live
}

/// The color a swept status word peaks at: plain text where the theme has an
/// RGB one, the secondary accent for the themes that leave `text` to the
/// terminal, so the sweep always has two RGB ends to blend between.
fn text_idle() -> Color {
    match crate::theme::current().text {
        Color::Reset => accent2(),
        text => text,
    }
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
            header.trim_start().starts_with("◆ yopes"),
            "the app bar lost its identity: {header}"
        );
        assert!(!header.chars().any(|c| "▁▃▅█".contains(c)), "{header}");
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
