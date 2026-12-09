use super::*;

use crate::usage::{cell, level};

/// How many weeks the heatmap covers: three months, counted in whole weeks so
/// every column has seven days.
const WEEKS: usize = 13;

/// How many models the per-model list shows before it stops: the tail of a
/// month is noise beside the model that carried it.
const MODELS: usize = 5;

/// `/stats`: the global spend ledger — tokens, requests and, when the models
/// can be priced, money — plus a heatmap of the last thirteen weeks, drawn as
/// a full-screen panel closed with Esc.
pub(super) fn draw_stats(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(view) = app.stats.as_mut() else {
        return;
    };
    // A turn finishing behind the view still moves the numbers.
    view.refresh();
    let inner = dialog(
        frame,
        dialog_area(
            area,
            area.width.saturating_sub(8),
            area.height.saturating_sub(4),
            24,
        ),
        "spend · every run on this machine",
        " esc close · ↑↓ scroll ",
    );
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let lines = stats_lines(view, usize::from(inner.width));
    let visible = usize::from(inner.height.max(1));
    let max_scroll = lines.len().saturating_sub(visible);
    view.scroll = view.scroll.min(max_scroll);
    frame.render_widget(
        Paragraph::new(lines).scroll((view.scroll.min(u16::MAX as usize) as u16, 0)),
        inner,
    );
}

/// The panel body: this month's bill, the heatmap, the busiest days and the
/// models that carried the month. Pure in its inputs so a test can read it
/// without a terminal.
///
/// The heatmap measures money when the ledger prices any of it and tokens when
/// it cannot, and its title says which: a month with no known price is never
/// drawn as `$0.00`, and a month of free local runs still has a shape.
fn stats_lines(view: &crate::app::StatsView, width: usize) -> Vec<Line<'static>> {
    let theme = crate::theme::current();
    let ledger = &view.ledger;
    let prices = &view.prices;
    let today = chrono::Local::now().date_naive();
    let month = ledger.month(today, prices);
    let all_time = ledger.cost(prices);
    let (prompt, completion) = ledger.totals();
    let mut lines: Vec<Line<'static>> = Vec::new();

    // The headline is the number people open this screen for: this month's
    // bill. With no price anywhere it falls back to tokens, which is the only
    // true thing left to say — and then the token count is not repeated.
    let headline = month.cost.amount();
    let mut head = vec![Span::styled(
        headline
            .clone()
            .unwrap_or_else(|| format_tokens(month.total())),
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD),
    )];
    head.push(Span::styled(
        if headline.is_some() {
            " this month "
        } else {
            " tokens this month "
        },
        Style::default().fg(theme.muted),
    ));
    head.push(Span::styled(
        if headline.is_some() {
            format!(
                "· {} tokens · {} request{}",
                format_tokens(month.total()),
                month.requests,
                if month.requests == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "· {} request{}",
                month.requests,
                if month.requests == 1 { "" } else { "s" }
            )
        },
        Style::default().fg(theme.muted),
    ));
    lines.push(Line::from(head));

    // The whole ledger, so a month that has barely started still shows what
    // the machine has spent across its life.
    let mut lifetime = vec![Span::styled(
        format!(
            "all time · {} tokens · {} requests · {} active days",
            format_tokens(prompt.saturating_add(completion)),
            ledger.requests(),
            ledger.active_days(),
        ),
        Style::default().fg(theme.dim),
    )];
    if let Some(money) = all_time.amount() {
        lifetime.push(Span::styled(
            format!(" · {money}"),
            Style::default().fg(theme.dim),
        ));
    }
    lines.push(Line::from(lifetime));
    lines.push(Line::raw(""));

    let today_weeks = ledger.weeks(WEEKS, today);
    // Money over tokens, chosen once so the shades and the busiest days are
    // measured in the same unit.
    let by_money = all_time.priced() || month.cost.priced();
    let value = |date: chrono::NaiveDate| -> u64 {
        if by_money {
            ledger.cost_on(date, prices).micros()
        } else {
            ledger.day(date).total()
        }
    };
    let peak = if by_money {
        today_weeks
            .iter()
            .flatten()
            .map(|(date, _)| value(*date))
            .max()
            .unwrap_or(0)
    } else {
        ledger.peak()
    };

    // Rows are weekdays, columns are weeks: Monday on top, today at the right.
    const DAY_NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    lines.push(Line::styled(
        format!(
            "last {} weeks · by {}",
            WEEKS,
            if by_money { "cost" } else { "tokens" }
        ),
        Style::default()
            .fg(theme.accent2)
            .add_modifier(Modifier::BOLD),
    ));
    for (weekday, name) in DAY_NAMES.iter().enumerate() {
        let mut spans = vec![Span::styled(
            format!("  {name} "),
            Style::default().fg(theme.dim),
        )];
        for week in &today_weeks {
            let (date, _) = week[weekday];
            let intensity = level(value(date), peak);
            spans.push(Span::styled(
                format!("{} ", cell(intensity)),
                Style::default().fg(match intensity {
                    0 => theme.dim,
                    1 => blend(theme.accent, theme.text, 70),
                    2 => blend(theme.accent, theme.text, 45),
                    3 => theme.accent,
                    _ => theme.accent2,
                }),
            ));
        }
        lines.push(Line::from(spans));
    }
    lines.push(Line::styled(
        format!(
            "  {} · nothing · {} less · {} more · {} busiest",
            cell(0),
            cell(1),
            cell(3),
            cell(4)
        ),
        Style::default().fg(theme.dim),
    ));
    lines.push(Line::raw(""));

    // Which model carried the month: the same total split up, so a switch to
    // a cheaper model reads as a number instead of a feeling. This sits above
    // the day list because it is the money answer, and money is the question.
    let rows = ledger.by_model(today, prices);
    if !rows.is_empty() {
        lines.push(Line::styled(
            "this month by model",
            Style::default()
                .fg(theme.accent2)
                .add_modifier(Modifier::BOLD),
        ));
        for row in rows.iter().take(MODELS) {
            let label = truncate(&row.model, 30);
            let money = row.cost.amount();
            lines.push(Line::from(vec![
                Span::styled(format!("  {label:<30} "), Style::default().fg(theme.muted)),
                Span::styled(
                    money.clone().unwrap_or_else(|| "unpriced".to_owned()),
                    Style::default().fg(if money.is_some() {
                        theme.accent
                    } else {
                        theme.dim
                    }),
                ),
                Span::styled(
                    format!(
                        " · {} tok · {} req",
                        format_tokens(row.spend.total()),
                        row.spend.requests
                    ),
                    Style::default().fg(theme.dim),
                ),
            ]));
        }
        if rows.len() > MODELS {
            lines.push(Line::styled(
                format!("  +{} more this month", rows.len() - MODELS),
                Style::default().fg(theme.dim),
            ));
        }
        // Tokens no price covers are named, never folded into a `$0.00`.
        if month.cost.unpriced > 0 {
            lines.push(Line::styled(
                fit(
                    &format!(
                        "  {} tokens this month are from a model with no known price",
                        format_tokens(month.cost.unpriced)
                    ),
                    width,
                ),
                Style::default().fg(theme.dim),
            ));
        }
    }

    // The busiest days name themselves: a heatmap says when, this says how
    // much, and the two together are what "how much have I used" means.
    let mut busiest: Vec<(chrono::NaiveDate, crate::usage::Day, u64)> = today_weeks
        .iter()
        .flatten()
        .filter(|(_, day)| day.total() > 0)
        .map(|(date, day)| (*date, day.clone(), value(*date)))
        .collect();
    busiest.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.0.cmp(&a.0)));
    if busiest.is_empty() {
        lines.push(Line::styled(
            fit(
                "No tokens recorded yet · this fills in as turns report usage.",
                width,
            ),
            Style::default().fg(theme.muted),
        ));
        return lines;
    }
    lines.push(Line::styled(
        "busiest days",
        Style::default()
            .fg(theme.accent2)
            .add_modifier(Modifier::BOLD),
    ));
    for (date, day, _) in busiest.iter().take(5) {
        let mut spans = vec![
            Span::styled(
                format!("  {} ", format_date(*date)),
                Style::default().fg(theme.muted),
            ),
            Span::styled(
                format!("{:>8}", format_tokens(day.total())),
                Style::default().fg(theme.text),
            ),
        ];
        // A day whose models have no price shows its tokens and no bill.
        if let Some(money) = ledger.cost_on(*date, prices).amount() {
            spans.push(Span::styled(
                format!(" · {money}"),
                Style::default().fg(theme.accent),
            ));
        }
        spans.push(Span::styled(
            format!(
                " · ↑{} ↓{} · {} request{}",
                format_tokens(day.prompt),
                format_tokens(day.completion),
                day.requests,
                if day.requests == 1 { "" } else { "s" }
            ),
            Style::default().fg(theme.dim),
        ));
        lines.push(Line::from(spans));
    }
    lines
}

/// Keeps a line inside the panel so a long sentence wraps nowhere.
fn fit(text: &str, width: usize) -> String {
    if UnicodeWidthStr::width(text) <= width {
        return text.to_owned();
    }
    truncate(text, width)
}

fn format_date(date: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    fn day(model: &str, prompt: u64, completion: u64) -> crate::usage::Day {
        crate::usage::Day {
            prompt,
            completion,
            requests: 1,
            models: std::collections::BTreeMap::from([(
                model.to_owned(),
                crate::usage::Spend {
                    prompt,
                    completion,
                    requests: 1,
                },
            )]),
        }
    }

    fn today_key() -> String {
        let today = chrono::Local::now().date_naive();
        format!(
            "{:04}-{:02}-{:02}",
            chrono::Datelike::year(&today),
            chrono::Datelike::month(&today),
            chrono::Datelike::day(&today)
        )
    }

    /// The view answers with the ledger it was opened on: this month's bill,
    /// the heatmap, the busiest day and the model that carried the month, in a
    /// panel that closes with Esc.
    #[test]
    fn the_stats_view_shows_the_bill_the_heatmap_and_the_models() {
        let mut ledger = crate::usage::Ledger::default();
        ledger
            .days
            .insert(today_key(), day("gpt-4o", 800_000, 50_000));
        let mut app = crate::app::test_app();
        app.stats = Some(crate::app::StatsView {
            ledger,
            scroll: 0,
            loaded: std::time::Instant::now(),
            prices: crate::usage::Prices::new(),
        });
        let mut terminal = Terminal::new(TestBackend::new(80, 30)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let screen: String = (0..30)
            .map(|row| {
                (0..80)
                    .map(|column| buffer[(column, row)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<String>>()
            .join("\n");
        assert!(screen.contains("every run on this machine"), "{screen}");
        // 800k in at $2.50/Mtok and 50k out at $10/Mtok.
        assert!(screen.contains("$2.50"), "{screen}");
        assert!(screen.contains("this month"), "{screen}");
        assert!(screen.contains("850.0k tokens"), "{screen}");
        assert!(screen.contains("last 13 weeks · by cost"), "{screen}");
        assert!(screen.contains("mon"), "{screen}");
        assert!(screen.contains("busiest days"), "{screen}");
        assert!(screen.contains("this month by model"), "{screen}");
        assert!(screen.contains("gpt-4o"), "{screen}");
        // Esc closes the view again.
        app.handle_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert!(app.stats.is_none());
        // The legend stays inside the panel width.
        assert_eq!(crate::usage::cell(4), "█");
    }

    /// A ledger whose models have no price speaks in tokens: no dollar sign,
    /// and the unpriced tokens are named instead of billed as free.
    #[test]
    fn an_unpriced_month_is_drawn_in_tokens_not_dollars() {
        let mut ledger = crate::usage::Ledger::default();
        ledger
            .days
            .insert(today_key(), day("alien-model", 900, 100));
        let view = crate::app::StatsView {
            ledger,
            scroll: 0,
            loaded: std::time::Instant::now(),
            prices: crate::usage::Prices::new(),
        };
        let text: String = super::stats_lines(&view, 78)
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<String>>()
            .join("\n");
        assert!(!text.contains('$'), "{text}");
        assert!(text.contains("tokens this month"), "{text}");
        assert!(text.contains("last 13 weeks · by tokens"), "{text}");
        assert!(text.contains("alien-model"), "{text}");
        assert!(text.contains("unpriced"), "{text}");
        assert!(
            text.contains("1.0k tokens this month are from a model with no known price"),
            "{text}"
        );
    }

    /// A catalog price the connection saved wins over the built-in table, so
    /// the panel bills what the endpoint quotes.
    #[test]
    fn a_saved_catalog_price_prices_the_month() {
        let mut ledger = crate::usage::Ledger::default();
        ledger
            .days
            .insert(today_key(), day("my-model", 1_000_000, 0));
        let mut prices = crate::usage::Prices::new();
        prices.insert(crate::models::normalize_model_id("my-model"), (0.5, 1.0));
        let view = crate::app::StatsView {
            ledger,
            scroll: 0,
            loaded: std::time::Instant::now(),
            prices,
        };
        let text: String = super::stats_lines(&view, 78)
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<String>>()
            .join("\n");
        assert!(text.contains("$0.5000 this month"), "{text}");
        assert!(!text.contains("no known price"), "{text}");
    }
}
