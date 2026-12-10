use std::{path::PathBuf, time::SystemTime};

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Clear, Padding, Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    app::{
        App, COMMANDS, ChangeReport, ConnectStage, ConnectState, DEFAULT_CONTEXT_WINDOW, Input,
        ListPicker, ListRow, ModelRow, NoticeKind, Suggestion, ToolApproval, ToolsMode,
        format_bytes, format_context, format_rtt, format_tokens, list_row_of,
    },
    diff::{ChangeKind, DiffLine, FileDiff},
    perf::{self, Motion, motion},
    session::{Message, Role, Usage},
    tools,
};

mod agents;
mod animate;
mod approval;
mod backdrop;
mod changelog;
mod composer;
mod connect;
mod dialog;
mod footer;
mod glow;
mod header;
mod help;
mod landing;
mod markdown;
mod mockups;
mod music;
mod pickers;
mod progress;
mod settings;
mod skill;
mod stats;
mod style;
mod tabs;
mod text;
mod transcript;
mod turn;

use self::{
    agents::*, animate::*, approval::*, backdrop::*, changelog::*, composer::*, connect::*,
    dialog::*, footer::*, glow::*, header::*, help::*, landing::*, music::*, pickers::*,
    progress::*, settings::*, skill::*, stats::*, style::*, tabs::*, text::*, transcript::*,
    turn::*,
};

/// How a `read_file` result surfaces in the transcript: quiet. The header and
/// range lines render instead of the contents; a click still expands it.
fn read_result_summary(result: &str) -> Option<(String, Vec<String>)> {
    let first = result.lines().next()?;
    let open = first.rfind(" (")?;
    let path = first[..open].trim();
    if path.is_empty() {
        return None;
    }
    let count = first.get(open + 2..)?.strip_suffix(" lines)")?;
    count.trim().parse::<usize>().ok()?;
    let mut summary = vec![first.trim().to_owned()];
    if let Some(range) = result
        .lines()
        .nth(1)
        .filter(|line| line.starts_with("lines "))
    {
        summary.push(range.trim().to_owned());
    }
    Some((path.to_owned(), summary))
}

/// Tools whose call and result stay out of the transcript: their effect is
/// already visible in the progress panel.
fn is_hidden_tool(name: &str) -> bool {
    matches!(name, "todo_write")
}

/// Rows of command text shown in the approval prompt before it stops.
const MAX_APPROVAL_LINES: usize = 4;
/// Tool output rows shown before the rest is collapsed. Kept short: a run of
/// folded results must not out-weigh the reply between them, and a click
/// still opens the whole result.
const TOOL_OUTPUT_PREVIEW_LINES: usize = 3;
/// Rows of the command palette shown before it scrolls: the list never eats
/// more than this many transcript rows.
const MAX_PALETTE_ROWS: usize = 10;

pub(super) fn responsive_palette_width(area_width: u16) -> u16 {
    (area_width.saturating_sub(4) * 85 / 100)
        .clamp(60, 110)
        .min(area_width.saturating_sub(2))
}

/// The workspace path with the user's home directory shortened to `~`.
fn workspace_label(path: &std::path::Path) -> String {
    let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    if let Some(home) = home {
        if let Ok(rest) = path.strip_prefix(&home) {
            return if rest.as_os_str().is_empty() {
                "~".to_owned()
            } else {
                // Windows paths read as `~\Desktop\...` otherwise, which looks
                // like an escape sequence in the app bar.
                format!("~/{}", rest.display()).replace('\\', "/")
            };
        }
    }
    path.display().to_string().replace('\\', "/")
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    // RGB mode's hue walks one step per frame, so the rainbow moves with the
    // ticker the same way every other animation does.
    crate::theme::advance_frame();
    let area = frame.area();
    draw_backdrop(frame, area);
    if area.width < 28 || area.height < 8 {
        app.output_rows.clear();
        frame.render_widget(
            Paragraph::new("Terminal too small")
                .alignment(Alignment::Center)
                .style(Style::default().fg(muted())),
            area,
        );
        return;
    }

    let picker = app.model_picker.clone();
    let session_picker = app.session_picker.clone();
    let revert_picker = app.revert_picker.clone();
    let timeline_picker = app.timeline_picker.clone();
    let agents_picker = app.agents_picker.clone();
    let connect_open = app.connect_open();
    // A full-window modal covers the dock, so the prompt steps out from under
    // it: a frame's corners left showing beside a dialog read as a broken box.
    let covered = app.show_help
        || app.changelog.is_some()
        || app.approval.is_some()
        || app.settings_open
        || app.customize_open
        || app.stats.is_some()
        || session_picker.is_some()
        || app.subagent_view.is_some();
    // The progress panel steps aside once every task is done: a finished
    // checklist means finished work, not a panel parked over the composer.
    let tasks = app.session.tasks.iter().any(|task| !task.done);
    let palette = if app.show_help
        || app.changelog.is_some()
        || app.connect_open()
        || app.skill_form_open()
        || app.approval.is_some()
        || picker.is_some()
        || session_picker.is_some()
        || revert_picker.is_some()
        || timeline_picker.is_some()
        || agents_picker.is_some()
        || app.settings_open
        || app.customize_open
        || app.stats.is_some()
        || app.subagent_view.is_some()
    {
        Vec::new()
    } else {
        app.palette_matches()
    };
    // A long match list scrolls inside the bordered popup instead of taking
    // the transcript's rows.
    let palette_height = if palette.is_empty() {
        0
    } else {
        (palette.len().clamp(1, MAX_PALETTE_ROWS) as u16).saturating_add(2)
    };
    let picker_height = if picker.is_some() {
        // A long list scrolls inside the bordered popup instead of growing.
        (app.model_picker_count().clamp(1, 12) as u16).saturating_add(2)
    } else {
        0
    };
    let revert_height = if revert_picker.is_some() {
        (app.revert_picker_count().clamp(1, 12) as u16).saturating_add(2)
    } else {
        0
    };
    let timeline_height = if timeline_picker.is_some() {
        (app.timeline_picker_count().clamp(1, 12) as u16).saturating_add(2)
    } else {
        0
    };
    let agents_height = if agents_picker.is_some() {
        (app.agents_picker_count().clamp(1, 12) as u16).saturating_add(2)
    } else {
        0
    };
    // The connect dialog is a docked box in the same slot as the palette: it
    // used to be a full-screen window over the session it was changing.
    let connect_height = connect_height(app);
    let skill_height = skill_form_height(app);
    // Room for the box and its two borders. A short terminal gives the list
    // up to the transcript rather than pushing the composer off the screen.
    let popup_height =
        palette_height + picker_height + revert_height + timeline_height + agents_height;
    let dock_height = popup_height.max(connect_height).max(skill_height);
    let composer_height = composer_height(app, area.width, area.height);
    let progress_height = if tasks {
        if app.progress_collapsed {
            1
        } else {
            (app.session.tasks.len().min(6) as u16) + 2
        }
    } else {
        app.progress_row = None;
        0
    };

    // The shell: an app bar, the session tabs, the conversation, then one
    // dock (prompt band plus status row) at the bottom. No rule sandwiches
    // the input: the prompt's own tint separates it from the canvas, so an
    // empty prompt costs two rows instead of six.
    let mut constraints = vec![
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(2),
    ];
    if dock_height > 0 {
        constraints.push(Constraint::Length(dock_height));
    }
    if progress_height > 0 {
        constraints.push(Constraint::Length(progress_height));
    }
    constraints.push(Constraint::Length(composer_height));
    // The status row grows to keep a long notice readable: wrapped over up to
    // four rows instead of cut off at the frame's edge.
    constraints.push(Constraint::Length(footer_height(
        app,
        area.width,
        area.height,
    )));

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    draw_header(frame, app, chunks[0]);
    let mut index = 1;
    draw_tab_bar(frame, app, chunks[index]);
    index += 1;
    // The sidebar of subagent runs takes the transcript's right edge while
    // anything still streams, and steps aside once every run has finished —
    // a finished run means finished work, not a panel parked over the
    // transcript. `/agents` or the viewer still reach every run afterwards.
    // Narrower terminals keep the sidebar: its rows and badge truncate to
    // the box instead of the panel vanishing.
    let show_agents = app.any_subagent_running() && area.width >= SIDEBAR_MIN_WIDTH;
    let show_music = app.music_enabled && app.music.open && area.width >= MUSIC_SIDEBAR_MIN_WIDTH;
    let transcript_area = if show_agents || show_music {
        let width = if show_music {
            MUSIC_SIDEBAR_WIDTH.max(SIDEBAR_WIDTH)
        } else {
            SIDEBAR_WIDTH
        };
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(20), Constraint::Length(width)])
            .split(chunks[index]);
        if show_agents && show_music {
            let stack = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
                .split(columns[1]);
            draw_agents_sidebar(frame, app, stack[0]);
            draw_music_sidebar(frame, app, stack[1]);
        } else if show_agents {
            app.music.area = None;
            app.music.focused = false;
            app.music.button_hits.clear();
            draw_agents_sidebar(frame, app, columns[1]);
        } else {
            app.sidebar_hits.clear();
            app.sidebar_area = None;
            draw_music_sidebar(frame, app, columns[1]);
        }
        columns[0]
    } else {
        app.sidebar_hits.clear();
        app.sidebar_area = None;
        app.music.area = None;
        app.music.focused = false;
        app.music.button_hits.clear();
        chunks[index]
    };
    draw_transcript(frame, app, transcript_area);

    index += 1;
    if let Some(form) = app.skill_form.as_ref() {
        draw_skill_form(frame, form, chunks[index]);
        index += 1;
    } else if connect_open {
        if let Some(connect) = app.connect_state() {
            draw_connect(frame, app, connect, app.spinner, chunks[index]);
        }
        index += 1;
    } else if popup_height > 0 {
        if let Some(revert_picker) = &revert_picker {
            draw_revert_picker(frame, app, revert_picker, chunks[index]);
        } else if let Some(timeline_picker) = &timeline_picker {
            draw_timeline_picker(frame, app, timeline_picker, chunks[index]);
        } else if let Some(agents_picker) = &agents_picker {
            draw_agents_picker(frame, app, agents_picker, chunks[index]);
        } else if let Some(picker) = &picker {
            draw_model_picker(frame, app, picker, chunks[index]);
        } else {
            draw_palette(frame, app, &palette, chunks[index]);
        }
        index += 1;
    }
    if progress_height > 0 {
        draw_progress(frame, app, chunks[index]);
        index += 1;
    }
    if covered {
        app.composer_area = None;
    } else {
        draw_composer(frame, app, chunks[index]);
    }
    draw_footer(frame, app, chunks[index + 1]);

    let spinner = app.spinner;
    let sides = app.diff_sides;
    if let Some(approval) = app.approval.as_mut() {
        draw_approval(frame, approval, sides, spinner, area);
    } else if app.changelog.is_some() {
        draw_changelog(frame, app, area);
    } else if app.stats.is_some() {
        draw_stats(frame, app, area);
    } else if app.show_help {
        draw_help(frame, app, area);
    } else if app.customize_open {
        draw_customize(frame, app, area);
    } else if app.settings_open {
        draw_settings(frame, app, area);
    } else if let Some(session_picker) = &session_picker {
        draw_session_picker(frame, app, session_picker, area);
    } else if app.subagent_view.is_some() {
        draw_agents_viewer(frame, app, area);
    }
    // The typed-value editor lands on top of the popup it was opened from:
    // the row stays visible behind it, so the reader knows where the value
    // will be saved.
    if let Some(edit) = app.setting_edit.as_ref() {
        draw_setting_edit(frame, edit, area);
    }
    // The ambient sky stays in the conversation canvas: the chrome is solid,
    // and a row that carries text is never decorated.
    draw_backdrop_glyphs(frame, area, transcript_area, app.spinner);
}

fn padded(area: Rect, horizontal: u16) -> Rect {
    Rect {
        x: area.x.saturating_add(horizontal),
        width: area.width.saturating_sub(horizontal.saturating_mul(2)),
        ..area
    }
}

#[cfg(test)]
mod tests {
    use super::{pad_to, reasoning_lines, tree_lines, wrapped_line_count};
    use crate::session::{Message, Role};
    use ratatui::{style::Color, text::Line};

    /// A static theme paints no decoration glyph at all: only the wash sits
    /// behind the conversation. The weather and star glyphs stay, but only
    /// theme `auto` turns them on.
    #[test]
    fn a_static_theme_paints_no_backdrop_glyphs() {
        use crate::weather::Weather;

        for y in 0..40 {
            for x in 0..120 {
                assert!(
                    super::backdrop_glyph(false, Weather::Unknown, 0, 0, Color::Reset, x, y, 10)
                        .is_none(),
                    "a glyph came back at {x},{y}"
                );
            }
        }
        // `auto` keeps its sky: that switch is the one place glyphs belong.
        assert!(
            (0..60).any(|y| (0..60).any(|x| super::backdrop_glyph(
                true,
                Weather::Clear,
                100,
                0,
                Color::Reset,
                x,
                y,
                10
            )
            .is_some())),
            "the star field stopped drawing"
        );
    }

    /// A finished reply folds its thinking into one line that names how long
    /// it took, and an old session without timings still reads.
    #[test]
    fn a_finished_thought_reports_its_duration() {
        use super::{reasoning_lines, thought_label};

        let mut message = Message::new(Role::Assistant, "the answer");
        message.reasoning = "first line\nsecond line".to_owned();
        message.reasoning_ms = Some(20_400);
        let lines = reasoning_lines(&message, false, false);
        assert_eq!(
            text_of(&lines[0]),
            "▸ Thought for 20s · first line second line"
        );
        assert_eq!(thought_label(Some(65_000)), "Thought for 1m 5s");
        assert_eq!(thought_label(None), "Thought");
        // A session saved before the timing existed keeps its line.
        message.reasoning_ms = None;
        assert!(text_of(&reasoning_lines(&message, false, false)[0]).starts_with("▸ Thought"));
        // While the model is still thinking, the lines themselves are shown.
        let streaming = reasoning_lines(&message, true, false);
        assert!(text_of(&streaming[0]).contains("first line"));
    }

    fn text_of(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    /// A turn header fills its width exactly, and a narrow one drops the meta
    /// instead of wrapping the rule onto a second row.
    #[test]
    fn turn_headers_fill_the_row_and_drop_the_meta_when_narrow() {
        use super::turn_header;

        let theme = crate::theme::current();
        let wide = turn_header(
            "gpt-4o",
            60,
            theme.accent,
            Some("out 1.2k · 4.2s".to_owned()),
        );
        let text = text_of(&wide);
        assert_eq!(text.chars().count(), 60, "{text}");
        assert!(text.starts_with("▌ gpt-4o ─"), "{text}");
        assert!(text.ends_with("out 1.2k · 4.2s"), "{text}");

        let narrow = turn_header("gpt-4o", 20, theme.accent, Some("out 1.2k".to_owned()));
        let text = text_of(&narrow);
        assert_eq!(text.chars().count(), 20, "{text}");
        assert!(
            !text.contains("out"),
            "the meta still crowds the row: {text}"
        );
    }

    /// A turn rule fades into the backdrop: each band sits closer to the
    /// canvas than the one before it, so the rule has no visible end.
    #[test]
    fn a_turn_rule_fades_toward_the_canvas() {
        use super::{backdrop_base, dim, fade_rule};

        let base = backdrop_base(&crate::theme::current());
        let spans = fade_rule(24, dim(), base);
        let cells: usize = spans.iter().map(|span| span.content.chars().count()).sum();
        assert_eq!(cells, 24, "the rule must still fill its row");
        let Color::Rgb(br, bg, bb) = base else {
            panic!("the backdrop base is a color");
        };
        let distance = |color: Color| match color {
            Color::Rgb(r, g, b) => {
                (i32::from(r) - i32::from(br)).abs()
                    + (i32::from(g) - i32::from(bg)).abs()
                    + (i32::from(b) - i32::from(bb)).abs()
            }
            other => panic!("a band lost its color: {other:?}"),
        };
        let bands: Vec<i32> = spans
            .iter()
            .map(|span| distance(span.style.fg.expect("a band color")))
            .collect();
        assert!(
            bands.windows(2).all(|pair| pair[0] >= pair[1]),
            "the fade runs backwards: {bands:?}"
        );
        assert_eq!(bands.last().copied(), Some(0), "the edge is not the canvas");
    }

    /// A long error in a narrow terminal wraps over the status row's extra
    /// rows instead of being cut off: what the footer says must be readable.
    #[test]
    fn a_long_notice_wraps_instead_of_being_cut_off() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        app.error(
            "Could not reach the provider: the connection timed out while waiting for the \
             first byte of the reply",
        );
        assert_eq!(
            super::footer_height(&mut app, 120, 20),
            1,
            "a wide terminal keeps the one row"
        );
        let narrow = super::footer_height(&mut app, 46, 20);
        assert!(narrow > 1, "a narrow terminal grows the row: {narrow}");

        let width = 46u16;
        let mut terminal = Terminal::new(TestBackend::new(width, 20)).unwrap();
        terminal.draw(|frame| super::draw(frame, &mut app)).unwrap();
        let rows: Vec<String> = (0..20u16)
            .map(|row| {
                (0..width)
                    .map(|column| {
                        terminal.backend().buffer()[(column, row)]
                            .symbol()
                            .to_string()
                    })
                    .collect::<String>()
            })
            .collect();
        let painted: String = rows
            .join("\n")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            painted.contains("waiting for the first byte of the reply"),
            "the end of the error is on screen: {painted}"
        );
    }

    #[test]
    fn approvals_render_the_diff_of_a_change() {
        use super::approval_lines;
        use crate::app::ToolApproval;
        use crate::diff::FileDiff;
        use crate::session::ToolCall;

        let call = ToolCall::new(
            "call_1",
            "write_file",
            r#"{"path":"hello.txt","content":"hi"}"#,
        );
        let approval = ToolApproval {
            call,
            note: Some("old_text was not found; the edit will fail.".to_owned()),
            diffs: vec![FileDiff::new("hello.txt", "", "hi\n", true)],
            scroll: 0,
            page_height: 0,
            popup_area: std::cell::Cell::new(ratatui::layout::Rect::default()),
        };
        let lines = approval_lines(&approval, 60, false);
        let text = lines.iter().map(text_of).collect::<Vec<_>>().join("\n");
        assert!(text.contains("hello.txt"), "{text}");
        assert!(text.contains("+1"), "{text}");
        assert!(!text.contains("$"), "{text}");
        assert!(text.contains("old_text was not found"), "{text}");
    }

    #[test]
    fn quiet_read_summaries_skip_the_contents() {
        use super::read_result_summary;
        let (path, summary) = read_result_summary(
            "src/main.rs (1014 lines)\nlines 1-400 of 1014\nfn main() {\n    ...",
        )
        .unwrap();
        assert_eq!(path, "src/main.rs");
        assert_eq!(summary[0], "src/main.rs (1014 lines)");
        assert_eq!(summary[1], "lines 1-400 of 1014");
        assert_eq!(summary.len(), 2);

        // A full read keeps only the header line.
        let (path, summary) =
            read_result_summary("todo.md (12 lines)\n- [x] ready\n- [ ] go").unwrap();
        assert_eq!(path, "todo.md");
        assert_eq!(summary.len(), 1);

        // Directory listings and unplanned shapes stay visible in full.
        assert!(read_result_summary("./\nnote.txt  2 B\nnested/\n").is_none());
        assert!(read_result_summary("src/missing.txt (10 lines) nope").is_none());
    }

    #[test]
    fn streaming_reasoning_shows_recent_lines_with_a_summary() {
        let mut message = Message::new(Role::Assistant, "");
        message.reasoning = (0..40)
            .map(|i| format!("thought {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = reasoning_lines(&message, true, false);
        assert_eq!(lines.len(), 25);
        assert_eq!(text_of(&lines[0]), "│ … 16 earlier lines of thinking");
        assert_eq!(text_of(&lines[1]), "│ thought 16");
        assert_eq!(text_of(&lines[24]), "│ thought 39");
        // Expanding keeps every line.
        assert_eq!(reasoning_lines(&message, true, true).len(), 40);
        assert_eq!(reasoning_lines(&message, false, false).len(), 1);
    }

    #[test]
    fn fenced_code_in_thinking_draws_a_code_box() {
        let mut message = Message::new(Role::Assistant, "");
        message.reasoning = "plan:\n```rust\nlet x = 1;\n```\ndone".to_owned();
        let lines = reasoning_lines(&message, true, false);
        let text = lines.iter().map(text_of).collect::<Vec<_>>().join("\n");
        assert!(text.contains("│ ╭─ rust"), "{text}");
        assert!(text.contains("│ │ let x = 1;"), "{text}");
        assert!(text.contains("│ ╰─"), "{text}");
        assert!(!text.contains("```"), "the fence markers leaked: {text}");
        // The code line carries the code color, the prose stays muted.
        let code_line = lines
            .iter()
            .find(|line| text_of(line).contains("let x = 1;"))
            .expect("code line");
        assert_eq!(
            code_line.spans.last().map(|span| span.style.fg),
            Some(Some(crate::theme::current().code))
        );
    }

    #[test]
    fn tool_output_hangs_under_the_call_row() {
        let body = vec![Line::raw("1 match"), Line::raw("src/theme.rs")];
        let lines = tree_lines(body, Color::Reset, true);
        assert_eq!(lines.len(), 2);
        // The first row is the connector under `→ tool …`, the rest indent
        // under it: no head label, no closing rule, no box.
        assert_eq!(text_of(&lines[0]), "  ╰ 1 match");
        assert_eq!(text_of(&lines[1]), "    src/theme.rs");
        for line in &lines {
            let text = text_of(line);
            assert!(
                !text.contains('│') && !text.contains('╭') && !text.contains('╮'),
                "the tree drew a box: {text}"
            );
        }
    }

    /// Two results from the same turn join into one rail: the first keeps a
    /// joint and a running rail, the last closes it.
    #[test]
    fn a_second_result_keeps_the_connector_rail() {
        let body = vec![Line::raw("out"), Line::raw("more")];
        let lines = tree_lines(body, Color::Reset, false);
        assert_eq!(text_of(&lines[0]), "  ├ out");
        assert_eq!(text_of(&lines[1]), "  │ more");
    }

    #[test]
    fn the_tree_sanitizes_tabs_and_keeps_span_styles() {
        use ratatui::style::Style;
        use ratatui::text::Span;
        let line = Line::from(vec![
            Span::styled("1 ", Style::default().fg(Color::DarkGray)),
            Span::styled("+ ", Style::default().fg(Color::Green)),
            Span::styled("new line", Style::default().fg(Color::Green)),
        ]);
        let lines = tree_lines(vec![Line::raw("col\tnext\r"), line], Color::Reset, true);
        for line in &lines {
            let text = text_of(line);
            assert!(!text.contains('\t'), "{text:?}");
            assert!(!text.contains('\r'), "{text:?}");
        }
        // Spans land past the four-cell marker, colors intact.
        let body_row = &lines[1];
        assert_eq!(body_row.spans[1].style.fg, Some(Color::DarkGray));
        assert_eq!(body_row.spans[2].style.fg, Some(Color::Green));
        assert_eq!(body_row.spans[3].style.fg, Some(Color::Green));
    }

    #[test]
    fn padding_counts_display_columns_not_chars() {
        // A CJK char is two columns; char-count padding would under-pad it.
        assert_eq!(pad_to("a", 4), "a   ");
        assert_eq!(pad_to("汉", 4), "汉  ");
        assert_eq!(pad_to("汉汉", 4), "汉汉");
        assert_eq!(pad_to("too long here", 4), "too long here");
    }

    /// The palette is truncated to a fixed window and scrolls to follow the
    /// selection, so a long match list never eats the transcript's rows.
    #[test]
    fn the_command_palette_scrolls_instead_of_growing() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut app = crate::app::test_app();
        app.input.set("/".to_owned());
        let palette = app.palette_matches();
        assert!(palette.len() > 4, "not enough commands to need scrolling");

        // A popup only four rows tall: the window follows the selection
        // instead of drawing past the border.
        let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
        let text = |terminal: &Terminal<TestBackend>| {
            (0..6)
                .map(|row| {
                    (0..40)
                        .map(|column| {
                            terminal.backend().buffer()[(column, row)]
                                .symbol()
                                .to_string()
                        })
                        .collect::<String>()
                })
                .collect::<Vec<String>>()
                .join("\n")
        };
        let draw_palette = |terminal: &mut Terminal<TestBackend>, app: &crate::app::App| {
            let palette = app.palette_matches();
            terminal
                .draw(|frame| {
                    super::pickers::draw_palette(frame, app, &palette, frame.area());
                })
                .unwrap();
        };
        draw_palette(&mut terminal, &app);
        let first = text(&terminal);
        assert!(first.contains(" commands 1/"), "{first}");
        assert!(first.contains(&palette[0].label), "{first}");

        // The last command scrolls into the window and the first scrolls out.
        for _ in 1..palette.len() {
            app.palette_move(true);
        }
        draw_palette(&mut terminal, &app);
        let last = text(&terminal);
        assert!(
            last.contains(&format!(" commands {0}/{0} ", palette.len())),
            "{last}"
        );
        assert!(
            !last.contains(&palette[0].label),
            "the first row did not scroll away: {last}"
        );
    }

    /// RGB mode actually reaches the frame: the drawn chrome carries the
    /// wheel's colors, and two frames apart they differ.
    #[test]
    fn rgb_mode_paints_the_frame_and_moves_it() {
        use ratatui::{Terminal, backend::TestBackend, style::Color};

        // The palette is process-wide: hold it still for this case.
        let _guard = crate::theme::lock();
        assert!(crate::theme::set("rgb"));
        let mut app = crate::app::test_app();
        app.session.messages.push(Message::new(Role::User, "hello"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "rainbow"));

        let foregrounds = |app: &mut crate::app::App| {
            let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
            terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
            let buffer = terminal.backend().buffer();
            (0..20u16)
                .flat_map(|row| (0..80u16).map(move |column| (column, row)))
                .map(|(column, row)| buffer[(column, row)].fg)
                .filter(|color| matches!(color, Color::Rgb(..)))
                .collect::<Vec<Color>>()
        };

        let first = foregrounds(&mut app);
        assert!(!first.is_empty(), "the chrome is painted in rgb");
        // The wheel turns frame by frame, so the colors are not frozen.
        let second = foregrounds(&mut app);
        assert_ne!(first, second, "the rainbow holds still");

        // A palette paints the terminal's colors again.
        assert!(crate::theme::set("dark"));
        let plain = foregrounds(&mut app);
        assert_ne!(plain, second);
    }

    /// The aurora glass reaches the frame: the landing canvas is a vertical
    /// gradient, the wordmark carries an accent, and the prompt rim glows.
    #[test]
    fn the_aurora_layer_reaches_the_frame() {
        use ratatui::{Terminal, backend::TestBackend, style::Color};

        // The palette is process-wide: hold it still for this case.
        let _guard = crate::theme::lock();
        assert!(crate::theme::set("dark"));
        let mut app = crate::app::test_app();
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let cell_at = |symbol: &str, min_row: u16| {
            (min_row..30)
                .flat_map(|row| (0..100u16).map(move |column| (column, row)))
                .find(|(column, row)| buffer[(*column, *row)].symbol() == symbol)
                .unwrap_or_else(|| panic!("no {symbol} below row {min_row}"))
        };

        // The canvas is lit from above, not a flat fill.
        let top = buffer[(1, 4)].bg;
        let bottom = buffer[(1, 24)].bg;
        assert!(matches!(top, Color::Rgb(..)), "unpainted backdrop: {top:?}");
        assert_ne!(top, bottom, "the backdrop is flat");

        // The hero is block letters in an RGB accent, not the terminal's ink.
        let hero = cell_at("█", 0);
        assert!(matches!(buffer[hero].fg, Color::Rgb(..)));

        // An idle prompt wears the bright glass rim.
        let prompt = cell_at("╭", 20);
        assert_eq!(buffer[prompt].fg, super::panel_glow());
    }

    #[test]
    fn the_workspace_line_shortens_home_to_a_tilde() {
        use super::workspace_label;

        let Some(home) = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf())
        else {
            return;
        };
        assert_eq!(workspace_label(&home), "~");
        let nested = home.join("Desktop").join("YopesCLI");
        let label = workspace_label(&nested);
        assert!(label.starts_with('~'), "{label}");
        assert!(label.ends_with("YopesCLI"), "{label}");
        assert!(
            !label.contains(home.display().to_string().as_str()),
            "home was not shortened: {label}"
        );
        // A path outside home renders in full.
        let elsewhere = std::path::Path::new("/opt/somewhere");
        assert_eq!(workspace_label(elsewhere), elsewhere.display().to_string());
    }

    #[test]
    fn wrapped_counts_include_words_and_explicit_newlines() {
        assert_eq!(wrapped_line_count("", 10), 1);
        assert_eq!(wrapped_line_count("one\ntwo", 10), 2);
        assert_eq!(wrapped_line_count("aaaaaa aaaaaa aaaaaa", 10), 3);
    }

    #[test]
    fn wrapped_counts_hold_for_long_text() {
        // One 600-char word: it splits across rows, no panic, no truncation.
        let word = "x".repeat(600);
        let single = wrapped_line_count(&word, 60);
        assert_eq!(wrapped_line_count(&word, 60), single, "stable per call");

        // 500+ chars of prose wrap greedily: rows stay within the width.
        let prose = "lorem ipsum ".repeat(50);
        let count = wrapped_line_count(prose.trim(), 60);
        assert!((10..=12).contains(&count), "greedy rows: {count}");

        // Long multi-line text keeps every explicit line plus its wraps.
        let text = format!("{}\n{}\n{}", "a".repeat(300), "", "b".repeat(250));
        let total = wrapped_line_count(&text, 60);
        assert_eq!(
            total,
            wrapped_line_count(&"a".repeat(300), 60) + 1 + wrapped_line_count(&"b".repeat(250), 60),
            "lines add up independently"
        );
    }

    /// The estimate must equal what `Paragraph` paints, because the scroll
    /// offset, the click map and the "N more lines" counts all come from it.
    /// Whitespace-only lines are the case that used to drift: counting one
    /// extra row per blank line scrolled past the tail and left a page of
    /// blank rows under an expanded tool result.
    #[test]
    fn wrapped_counts_match_what_the_renderer_paints() {
        use ratatui::{
            Terminal,
            backend::TestBackend,
            text::Text,
            widgets::{Paragraph, Wrap},
        };

        // Rows painted for `text`: a run of `M`s marks where it ends.
        fn painted(text: &str, width: u16) -> usize {
            let mut terminal = Terminal::new(TestBackend::new(width, 200)).unwrap();
            let mut lines: Vec<Line<'static>> = text
                .split('\n')
                .map(|line| Line::raw(line.to_owned()))
                .collect();
            lines.push(Line::raw("M".repeat(40)));
            terminal
                .draw(|frame| {
                    frame.render_widget(
                        Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false }),
                        frame.area(),
                    )
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            (0..200u16)
                .find(|row| {
                    (0..width)
                        .map(|column| buffer[(column, *row)].symbol().to_string())
                        .collect::<String>()
                        .contains("MMMM")
                })
                .map_or(200, usize::from)
        }

        let shapes = [
            String::new(),
            " ".to_owned(),
            "   ".to_owned(),
            "line\n\n".to_owned(),
            "hello".to_owned() + &" ".repeat(80),
            "word ".repeat(40) + &" ".repeat(30),
            " ".repeat(200),
            "汉".repeat(40),
            "a".repeat(200),
        ];
        for text in shapes {
            for width in [20u16, 41, 80] {
                assert_eq!(
                    wrapped_line_count(&text, width),
                    painted(&text, width),
                    "text {text:?} at width {width}"
                );
            }
        }
    }

    /// Wide (CJK) text doubles its column count per char.
    #[test]
    fn wrapped_counts_hold_for_wide_text() {
        let cjk = "汉".repeat(260);
        assert_eq!(
            wrapped_line_count(&cjk, 60),
            wrapped_line_count(&"x".repeat(520), 60),
            "CJK width matches twice the char count"
        );
    }
}
