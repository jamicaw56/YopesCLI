//! The status row under the prompt: the live turn on the left, the mode,
//! permission badge and load numbers on the right.

use super::*;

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

/// The context load as `ctx used/window`, for the footer's right side.
pub(super) fn context_label(context: u64, window: u64) -> String {
    if context == 0 {
        return String::new();
    }
    format!("ctx {}/{}", format_context(context), format_context(window))
}

/// The billed tokens as `↑12.3k ↓4.5k`, for the footer beside the context
/// load. Empty until a provider reports usage, so no estimate poses as a
/// bill.
pub(super) fn token_label(spent: Option<(u64, u64)>) -> String {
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
