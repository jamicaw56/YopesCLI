//! The ambient backdrop: a deep vertical aurora wash, the `auto` sky, its
//! stars, weather and sun. Widgets draw over it; only empty cells keep the
//! decoration.

use ratatui::buffer::CellDiffOption;

use super::*;

/// The sun's disc in cell units: center column and row, tint, strength, and
/// glow radius. A cell is about twice as tall as wide, so row distances count
/// double.
type SunGlow = Option<(f32, f32, Color, f32, f32)>;

/// One frame's backdrop: the palette, the optional sky, and the geometry every
/// cell color derives from. Shared by the fill and the glyph check so both
/// agree on what "the backdrop color" is.
struct Canvas<'a> {
    theme: &'a crate::theme::Theme,
    sky: Option<&'a crate::theme::Sky>,
    rows: usize,
    columns: usize,
    sun: SunGlow,
}

impl<'a> Canvas<'a> {
    fn new(
        theme: &'a crate::theme::Theme,
        sky: Option<&'a crate::theme::Sky>,
        area: Rect,
        sun: bool,
    ) -> Self {
        let rows = usize::from(area.height);
        let columns = usize::from(area.width);
        Self {
            theme,
            sky,
            rows,
            columns,
            sun: if sun {
                sun_glow(sky, rows, columns)
            } else {
                None
            },
        }
    }

    /// The color of one backdrop row: the sky gradient under `auto`, the
    /// theme's deep aurora wash otherwise.
    fn row(&self, y: usize) -> Color {
        let base = backdrop_base(self.theme);
        if let Some(sky) = self.sky {
            return blend(
                self.theme.accent2,
                blend(
                    sky.top,
                    sky.horizon,
                    y * 100 / self.rows.saturating_sub(1).max(1),
                ),
                95,
            );
        }
        // A cool crown fading through a violet shoulder into the deep base:
        // the canvas reads as lit from above instead of as a flat fill.
        let lift = if theme_is_light(self.theme) { 9 } else { 20 };
        let shoulder_lift = if theme_is_light(self.theme) { 6 } else { 13 };
        let crown = blend(base, self.theme.accent2, lift);
        let shoulder = blend(base, self.theme.accent, shoulder_lift);
        let position = y * 100 / self.rows.max(1);
        if position < 34 {
            blend(crown, shoulder, position * 100 / 34)
        } else if position < 72 {
            blend(shoulder, base, (position - 34) * 100 / 38)
        } else {
            base
        }
    }

    /// The row color under the aurora ribbon and the sun: unchanged away from
    /// them, tinted toward each by a falling-off glow, with a bright core.
    fn ground(&self, color: Color, x: usize, y: usize) -> Color {
        let color = if self.sky.is_none() {
            aurora_tint(color, self.theme, x, y, self.columns, self.rows)
        } else {
            color
        };
        let Some((cx, cy, tint, strength, radius)) = self.sun else {
            return color;
        };
        let (dx, dy) = (x as f32 - cx, (y as f32 - cy) * 2.0);
        let distance = (dx * dx + dy * dy).sqrt();
        if distance >= radius {
            color
        } else if distance < 1.5 {
            blend(color, Color::Rgb(255, 226, 150), (strength * 1.4) as usize)
        } else {
            let falloff = 1.0 - distance / radius;
            blend(color, tint, (strength * falloff * falloff) as usize)
        }
    }
}

fn sun_glow(sky: Option<&crate::theme::Sky>, rows: usize, columns: usize) -> SunGlow {
    sky.and_then(|sky| sky.sun.as_ref()).map(|sun| {
        let radius = (columns as f32 * 0.16).clamp(6.0, 22.0);
        (
            sun.x * columns as f32,
            sun.y * rows as f32,
            sun.color,
            sun.strength as f32,
            radius,
        )
    })
}

/// A slow diagonal curtain of light across a static theme's wash. The ribbon
/// is quantised into sixteen columns, so a row stays a handful of spans
/// instead of one per cell.
fn aurora_tint(
    color: Color,
    theme: &crate::theme::Theme,
    x: usize,
    y: usize,
    columns: usize,
    rows: usize,
) -> Color {
    const CURTAIN: [usize; 16] = [0, 0, 1, 3, 5, 7, 8, 9, 8, 6, 4, 2, 1, 0, 0, 0];
    if columns == 0 {
        return color;
    }
    let bucket = x * 16 / columns;
    // Six steps of drift over the full height: the crest runs diagonally down
    // the canvas instead of standing as a vertical stripe.
    let step = (bucket + y * 6 / rows.max(1)) % 16;
    let strength = if theme_is_light(theme) { 5 } else { 9 };
    blend(color, theme.accent2, CURTAIN[step] * strength / 9)
}

/// What an empty cell shows in front of the wash: rain or snow, a star, a grid
/// dot, or nothing.
pub(super) fn backdrop_glyph(
    sky: bool,
    weather: crate::weather::Weather,
    stars: usize,
    phase: usize,
    row: Color,
    x: usize,
    y: usize,
    position: usize,
) -> Option<(&'static str, Color)> {
    if let Some(symbol) = crate::weather::drop_at(weather, x, y, phase) {
        let ink = blend(
            if weather == crate::weather::Weather::Snow {
                Color::Rgb(220, 228, 244)
            } else {
                Color::Rgb(140, 170, 214)
            },
            row,
            45,
        );
        return Some((symbol, ink));
    }
    if sky {
        let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 13;
        if position < 70 && (h % 1000) as usize * 4 < stars {
            let symbol = if h % 7 == 0 { "*" } else { "·" };
            return Some((symbol, blend(Color::Rgb(205, 214, 255), row, 55)));
        }
    }
    None
}

/// A quiet ambient backdrop: a deep aurora wash in the active theme, with a
/// diagonal ribbon of cool light. Widgets draw over it, so empty cells stop
/// looking like a flat void without competing with the transcript.
///
/// Only the background is painted here. Its glyphs land in
/// `draw_backdrop_glyphs` after every widget: ratatui patches styles, so a
/// dot's foreground left under a later span without a color tinted that text
/// in the dot's faint color.
///
/// The sun's glow is the expensive part (a distance and a blend per cell), so
/// the bottom decoration level drops it and leaves the plain row wash.
pub(super) fn draw_backdrop(frame: &mut Frame, area: Rect) {
    let theme = crate::theme::current();
    let sky = crate::theme::sky();
    let canvas = Canvas::new(&theme, sky.as_ref(), area, motion() != Motion::Still);
    let rows = canvas.rows;
    let columns = canvas.columns;
    let mut lines = Vec::with_capacity(rows);
    for y in 0..rows {
        let color = canvas.row(y);
        // Neighbours with one style share a span, so a quiet row stays a
        // handful of spans instead of one per cell.
        let mut spans = Vec::new();
        let mut run = String::new();
        let mut run_style = Style::default();
        for x in 0..columns {
            let style = Style::default().bg(canvas.ground(color, x, y));
            if style != run_style && !run.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut run), run_style));
            }
            run_style = style;
            run.push(' ');
        }
        if !run.is_empty() {
            spans.push(Span::styled(run, run_style));
        }
        lines.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

/// The backdrop's glyphs, painted after every widget so a cell that carries
/// text or a panel keeps its own foreground. A cell is only decorated while it
/// is still empty and still sits on the wash: anything a widget painted is
/// left alone.
///
/// `phase` is the app's 100ms tick: it slides the rain and snow of `auto`.
///
/// Under load this paints less rather than differently: `Calm` freezes the
/// fall where it is (the sky keeps its weather, the drops stop moving), and
/// `Still` leaves the grid off the frame entirely.
pub(super) fn draw_backdrop_glyphs(frame: &mut Frame, area: Rect, canvas: Rect, phase: usize) {
    let motion = motion();
    if motion == Motion::Still {
        return;
    }
    // The canvas is where the eye rests: the transcript, not the chrome. A
    // glyph outside it (a header, a prompt, a status row) would read as a
    // smudge on the text it sits next to.
    let canvas = canvas.intersection(area);
    if canvas.width == 0 || canvas.height == 0 {
        return;
    }
    // A still sky: one frozen phase instead of a moving one costs the same
    // per cell, so the win is the ticker stopping, not this call.
    let phase = if motion >= Motion::Calm { 0 } else { phase };
    let theme = crate::theme::current();
    let sky = crate::theme::sky();
    let weather = sky
        .as_ref()
        .map_or(crate::weather::Weather::Unknown, |sky| sky.weather);
    let stars = sky.as_ref().map_or(0, |sky| sky.stars);
    let backdrop = Canvas::new(&theme, sky.as_ref(), area, true);
    let rows = backdrop.rows;
    let buffer = frame.buffer_mut();
    for screen_y in canvas.y..canvas.y.saturating_add(canvas.height) {
        let y = usize::from(screen_y.saturating_sub(area.y));
        let color = backdrop.row(y);
        let position = y * 100 / rows.max(1);
        // A row that carries text belongs to the conversation, not the sky:
        // one glyph check for the row beats a per-cell neighbour scan.
        let text_row = (canvas.x..canvas.x.saturating_add(canvas.width)).any(|screen_x| {
            buffer
                .cell((screen_x, screen_y))
                .is_some_and(|cell| cell.symbol() != " ")
        });
        if text_row {
            continue;
        }
        for screen_x in canvas.x..canvas.x.saturating_add(canvas.width) {
            let x = usize::from(screen_x.saturating_sub(area.x));
            // A blank cell wedged between glyphs belongs to a text line: the
            // grid stays out of it, so no dot lands between two words.
            let neighbour_text = |dx: isize| {
                let at = screen_x as isize + dx;
                (at >= area.x as isize && at < (area.x + area.width) as isize)
                    && buffer
                        .cell((at as u16, screen_y))
                        .is_some_and(|cell| cell.symbol() != " ")
            };
            if neighbour_text(-1) || neighbour_text(1) {
                continue;
            }
            let Some(cell) = buffer.cell_mut((screen_x, screen_y)) else {
                continue;
            };
            // Text, a wide glyph's tail, or a widget's own foreground or
            // background: not ours. A span patching a color leaves the cell
            // marked, even when it painted only blanks.
            if cell.symbol() != " "
                || cell.diff_option == CellDiffOption::Skip
                || cell.fg != Color::Reset
                || cell.bg != backdrop.ground(color, x, y)
            {
                continue;
            }
            let Some((symbol, ink)) =
                backdrop_glyph(sky.is_some(), weather, stars, phase, color, x, y, position)
            else {
                continue;
            };
            cell.set_symbol(symbol);
            cell.fg = ink;
        }
    }
}
