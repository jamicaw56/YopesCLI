//! The visual language shared by every panel: the active palette's roles,
//! the surface tones panels are lifted onto, and the small chip used by hints.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use unicode_width::UnicodeWidthStr;

use crate::theme::Theme;

pub(crate) fn muted() -> Color {
    crate::theme::current().muted
}

pub(crate) fn accent() -> Color {
    crate::theme::current().accent
}

pub(crate) fn accent2() -> Color {
    crate::theme::current().accent2
}

pub(crate) fn error() -> Color {
    crate::theme::current().error
}

pub(crate) fn added() -> Color {
    crate::theme::current().added
}

pub(crate) fn removed() -> Color {
    crate::theme::current().removed
}

pub(crate) fn warning() -> Color {
    crate::theme::current().warning
}

pub(crate) fn text() -> Color {
    crate::theme::current().text
}

pub(crate) fn code() -> Color {
    crate::theme::current().code
}

pub(crate) fn dim() -> Color {
    crate::theme::current().dim
}

/// The color `blend%` of the way from `from` to `to`, per channel.
pub(crate) fn blend(from: Color, to: Color, blend: usize) -> Color {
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

/// Whether the palette needs a light canvas: judged from its quiet rule, which
/// is the role every built-in theme defines as a real color.
pub(crate) fn theme_is_light(theme: &Theme) -> bool {
    match theme.dim {
        Color::Rgb(r, g, b) => u32::from(r) + u32::from(g) + u32::from(b) > 420,
        _ => false,
    }
}

/// The backdrop's base color: a near-white wash on a light theme, a near-black
/// one on a dark theme.
pub(crate) fn backdrop_base(theme: &Theme) -> Color {
    if theme_is_light(theme) {
        Color::Rgb(247, 248, 251)
    } else {
        Color::Rgb(9, 11, 19)
    }
}

/// A lifted backdrop tone: the surface the prompt band and the modal panels
/// sit on. Tinted with the cool accent so a panel reads as glass over the
/// canvas rather than a painted gray rectangle; derived from the palette, so
/// every built-in theme keeps the same canvas-to-panel relationship.
pub(crate) fn surface(amount: usize) -> Color {
    let theme = crate::theme::current();
    blend(backdrop_base(&theme), theme.accent2, amount)
}

/// A floating panel's rim: the quiet rule lifted toward the cool accent, so
/// the edge catches light without turning into a hard, high-contrast frame.
pub(crate) fn panel_edge() -> Color {
    blend(dim(), accent2(), 45)
}

/// The rim of the panel the reader is acting in: the secondary accent lifted
/// toward white, so it glows instead of merely being outlined.
pub(crate) fn panel_glow() -> Color {
    blend(accent2(), Color::Rgb(255, 255, 255), 28)
}

/// A swept status word peaks here: plain text where the theme has an RGB one,
/// the secondary accent for themes that leave `text` to the terminal, so the
/// sweep always has two RGB ends to blend between.
pub(crate) fn text_idle() -> Color {
    match crate::theme::current().text {
        Color::Reset => accent2(),
        text => text,
    }
}

/// A hint's key as a chip: the key in the secondary accent on a lifted
/// surface, padded out to `width` so the columns beside it stay aligned.
pub(crate) fn key_chip(key: &str, width: usize) -> Vec<Span<'static>> {
    let chip = format!(" {key} ");
    let fill = width.saturating_sub(UnicodeWidthStr::width(chip.as_str()));
    vec![
        Span::styled(
            chip,
            Style::default()
                .fg(accent2())
                .bg(surface(26))
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(fill)),
    ]
}
