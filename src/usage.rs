//! The global token ledger: what every yopes run on this machine has spent,
//! one row per local day, kept in `~/.yopes/usage.json`.
//!
//! The session already knows what it cost; the ledger is what makes `/stats`
//! answer "how much have I used this month" across sessions, workspaces and
//! restarts. Each day also keeps the models that spent it, which is what turns
//! those tokens into dollars: a price is per model, so a total without one is
//! only ever half the answer. Writes are best effort: a read-only home
//! directory must never fail a turn, so a failed save is dropped.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::{Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};

/// One day of spend.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Day {
    #[serde(default)]
    pub prompt: u64,
    #[serde(default)]
    pub completion: u64,
    /// Requests that reported usage on that day.
    #[serde(default)]
    pub requests: u64,
    /// The day's tokens per model id, which is what makes the day priceable.
    /// A ledger written before this field existed carries totals only, and
    /// those tokens are reported as unpriced rather than billed as free.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, Spend>,
}

impl Day {
    pub fn total(&self) -> u64 {
        self.prompt.saturating_add(self.completion)
    }
}

/// One model's share of a day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spend {
    #[serde(default)]
    pub prompt: u64,
    #[serde(default)]
    pub completion: u64,
    #[serde(default)]
    pub requests: u64,
}

impl Spend {
    pub fn total(self) -> u64 {
        self.prompt.saturating_add(self.completion)
    }

    fn add(&mut self, prompt: u64, completion: u64) {
        self.prompt = self.prompt.saturating_add(prompt);
        self.completion = self.completion.saturating_add(completion);
        self.requests = self.requests.saturating_add(1);
    }
}

/// What a set of days cost, and what no price could cover.
///
/// The two extra counters are the honest part: a model with no known price
/// bills nothing here (its tokens land in `unpriced`), and a model that bills
/// nothing says so (`free`), so a zero total never poses as a free month.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    pub dollars: f64,
    /// Tokens from a model whose price is both known and zero.
    pub free: u64,
    /// Tokens from a model this build cannot price.
    pub unpriced: u64,
}

impl Cost {
    /// Whether any part of this spend came with a bill attached.
    pub fn priced(self) -> bool {
        self.dollars > 0.0
    }

    /// The figure to print: dollars when the models are priced, `free` when
    /// every one of them bills nothing, and `None` when no price covers any of
    /// it — a bill this build cannot compute is never shown as `$0.00`.
    pub fn amount(self) -> Option<String> {
        if self.priced() {
            return Some(crate::app::format_dollars(self.dollars));
        }
        (self.free > 0 && self.unpriced == 0).then(|| "free".to_owned())
    }

    /// One model's spend priced, so a caller can sort or print it.
    pub fn of(spend: Spend, price: Option<(f64, f64)>) -> Self {
        let mut cost = Self::default();
        cost.add(spend, price);
        cost
    }

    /// Fold one day in, model by model. A row from before the ledger recorded
    /// models holds totals nobody can price, so its tokens count as unpriced.
    fn add_day(&mut self, day: &Day, prices: &Prices) {
        if day.models.is_empty() {
            self.unpriced = self.unpriced.saturating_add(day.total());
            return;
        }
        for (model, spend) in &day.models {
            self.add(*spend, price(prices, model));
        }
    }

    fn add(&mut self, spend: Spend, price: Option<(f64, f64)>) {
        match price {
            Some((0.0, 0.0)) => self.free = self.free.saturating_add(spend.total()),
            Some((input, output)) => {
                self.dollars +=
                    (spend.prompt as f64 * input + spend.completion as f64 * output) / 1_000_000.0;
            }
            None => self.unpriced = self.unpriced.saturating_add(spend.total()),
        }
    }

    /// Cost in millionths of a dollar, the unit the heatmap scales: whole
    /// dollars would flatten a month of small sessions to one shade.
    pub fn micros(self) -> u64 {
        (self.dollars * 1_000_000.0).round().max(0.0) as u64
    }
}

/// The prices the ledger is read with, keyed by normalized model id: the
/// connection's own catalog over the built-in table.
pub type Prices = BTreeMap<String, (f64, f64)>;

/// Price a model: the catalog that saved this connection first, then the
/// built-in table. `None` when neither knows it.
pub fn price(prices: &Prices, model: &str) -> Option<(f64, f64)> {
    prices
        .get(&crate::models::normalize_model_id(model))
        .copied()
        .or_else(|| crate::models::price(model))
}

/// Every day this machine has recorded, keyed `YYYY-MM-DD`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Ledger {
    #[serde(default)]
    pub days: BTreeMap<String, Day>,
}

impl Ledger {
    /// (in, out) over every recorded day.
    pub fn totals(&self) -> (u64, u64) {
        self.days
            .values()
            .fold((0, 0), |(prompt, completion), day| {
                (
                    prompt.saturating_add(day.prompt),
                    completion.saturating_add(day.completion),
                )
            })
    }

    pub fn requests(&self) -> u64 {
        self.days.values().map(|day| day.requests).sum()
    }

    /// Days with any tokens on them.
    pub fn active_days(&self) -> usize {
        self.days.values().filter(|day| day.total() > 0).count()
    }

    /// The busiest day's total, which a token heatmap scales against.
    pub fn peak(&self) -> u64 {
        self.days.values().map(|day| day.total()).max().unwrap_or(0)
    }

    /// What every recorded day cost, across the models that spent it.
    pub fn cost(&self, prices: &Prices) -> Cost {
        self.days.values().fold(Cost::default(), |mut cost, day| {
            cost.add_day(day, prices);
            cost
        })
    }

    /// What one day cost, `$0` for a day the ledger never saw.
    pub fn cost_on(&self, date: NaiveDate, prices: &Prices) -> Cost {
        let Some(day) = self.days.get(&key(date)) else {
            return Cost::default();
        };
        let mut cost = Cost::default();
        cost.add_day(day, prices);
        cost
    }

    /// This calendar month, the number `/stats` leads with.
    pub fn month(&self, today: NaiveDate, prices: &Prices) -> Month {
        let prefix = month_prefix(today);
        let mut month = Month::default();
        for day in self
            .days
            .iter()
            .filter(|(date, _)| date.starts_with(&prefix))
            .map(|(_, day)| day)
        {
            month.prompt = month.prompt.saturating_add(day.prompt);
            month.completion = month.completion.saturating_add(day.completion);
            month.requests = month.requests.saturating_add(day.requests);
            if day.total() > 0 {
                month.active_days += 1;
            }
            month.cost.add_day(day, prices);
        }
        month
    }

    /// This month's spend per model, biggest bill first, then biggest spend.
    /// Only days that recorded models appear: a total from before the ledger
    /// knew them is in `Month::cost.unpriced` instead.
    pub fn by_model(&self, today: NaiveDate, prices: &Prices) -> Vec<ModelTotal> {
        let prefix = month_prefix(today);
        let mut spends: BTreeMap<&str, Spend> = BTreeMap::new();
        for day in self
            .days
            .iter()
            .filter(|(date, _)| date.starts_with(&prefix))
            .map(|(_, day)| day)
        {
            for (model, spend) in &day.models {
                let entry = spends.entry(model.as_str()).or_default();
                entry.prompt = entry.prompt.saturating_add(spend.prompt);
                entry.completion = entry.completion.saturating_add(spend.completion);
                entry.requests = entry.requests.saturating_add(spend.requests);
            }
        }
        let mut rows: Vec<ModelTotal> = spends
            .into_iter()
            .map(|(model, spend)| ModelTotal {
                model: model.to_owned(),
                spend,
                cost: Cost::of(spend, price(prices, model)),
            })
            .collect();
        rows.sort_by(|a, b| {
            b.cost
                .dollars
                .total_cmp(&a.cost.dollars)
                .then_with(|| b.spend.total().cmp(&a.spend.total()))
                .then_with(|| a.model.cmp(&b.model))
        });
        rows
    }

    /// The last `weeks` weeks as columns of seven days, oldest week first, each
    /// column running Monday to Sunday. Missing days are zero, so a heatmap
    /// always has the same shape whatever the ledger holds. Each cell carries
    /// its date, because a cost heatmap has to price the day it draws.
    pub fn weeks(&self, weeks: usize, today: NaiveDate) -> Vec<Vec<(NaiveDate, Day)>> {
        let weekday = today.weekday().num_days_from_monday() as i64;
        let last_monday = today - chrono::Duration::days(weekday);
        let first_monday = last_monday - chrono::Duration::days(7 * (weeks as i64 - 1));
        (0..weeks)
            .map(|week| {
                let start = first_monday + chrono::Duration::days(7 * week as i64);
                (0..7)
                    .map(|offset| {
                        let date = start + chrono::Duration::days(offset);
                        (date, self.day(date))
                    })
                    .collect()
            })
            .collect()
    }
}

/// One calendar month of the ledger: the headline `/stats` reports.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Month {
    pub prompt: u64,
    pub completion: u64,
    pub requests: u64,
    pub active_days: usize,
    pub cost: Cost,
}

impl Month {
    pub fn total(self) -> u64 {
        self.prompt.saturating_add(self.completion)
    }
}

/// One model's month: its tokens, its requests and its share of the bill.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelTotal {
    pub model: String,
    pub spend: Spend,
    pub cost: Cost,
}

impl Ledger {
    /// One day's row, zeroed when the ledger never recorded it.
    pub fn day(&self, date: NaiveDate) -> Day {
        self.days.get(&key(date)).cloned().unwrap_or_default()
    }
}

fn key(date: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

fn month_prefix(date: NaiveDate) -> String {
    format!("{:04}-{:02}", date.year(), date.month())
}

/// `~/.yopes/usage.json`.
pub fn path() -> PathBuf {
    crate::config::yopes_home().join("usage.json")
}

/// Read the ledger; a missing or unreadable file is an empty ledger, never an
/// error, because the stats screen must always open.
pub fn load() -> Ledger {
    load_from(&path())
}

pub fn load_from(path: &Path) -> Ledger {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Add one request's usage to today's row, under the model that spent it.
/// Best effort: a failed write never reaches the turn.
pub fn record(model: &str, prompt: u64, completion: u64) {
    let path = path();
    let _ = record_at(&path, model, prompt, completion, Local::now().date_naive());
}

pub fn record_at(
    path: &Path,
    model: &str,
    prompt: u64,
    completion: u64,
    day: NaiveDate,
) -> std::io::Result<()> {
    let mut ledger = load_from(path);
    let entry = ledger.days.entry(key(day)).or_default();
    entry.prompt = entry.prompt.saturating_add(prompt);
    entry.completion = entry.completion.saturating_add(completion);
    entry.requests = entry.requests.saturating_add(1);
    // The model is what makes the row priceable later; an empty id (no model
    // configured yet) still records, and prices as unknown.
    entry
        .models
        .entry(model.to_owned())
        .or_default()
        .add(prompt, completion);
    save_to(path, &ledger)
}

fn save_to(path: &Path, ledger: &Ledger) -> std::io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(ledger).map_err(std::io::Error::other)?;
    // A rename keeps a half-written file from ever being read back.
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, json)?;
    fs::rename(&temporary, path)
}

/// A heatmap cell's intensity, 0 (nothing) to 4 (the peak day).
pub fn level(total: u64, peak: u64) -> u8 {
    if total == 0 || peak == 0 {
        return 0;
    }
    // Four steps over the log of the peak: a 10k day should not flatten a
    // quiet month into the same color.
    let scaled = (total.saturating_mul(4)).div_ceil(peak).clamp(1, 4);
    u8::try_from(scaled).unwrap_or(4)
}

/// The glyph and shade a level is drawn with.
pub fn cell(level: u8) -> &'static str {
    match level {
        0 => "·",
        1 => "░",
        2 => "▒",
        3 => "▓",
        _ => "█",
    }
}

/// How long a stats refresh may reuse what it read, so a repaint per frame
/// does not touch the disk.
pub const REFRESH: Duration = Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use super::*;

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, day).expect("date")
    }

    #[test]
    fn recording_adds_to_the_day_the_model_and_the_totals() {
        let dir = crate::temp::unique_dir("yopes-usage");
        let path = dir.join("usage.json");
        record_at(&path, "gpt-4o", 100, 20, date(24)).expect("first write");
        record_at(&path, "gpt-4o", 50, 5, date(24)).expect("second write");
        record_at(&path, "gpt-4o-mini", 7, 3, date(25)).expect("next day");
        let ledger = load_from(&path);
        let day = &ledger.days["2026-11-24"];
        assert_eq!((day.prompt, day.completion, day.requests), (150, 25, 2));
        assert_eq!(
            day.models["gpt-4o"],
            Spend {
                prompt: 150,
                completion: 25,
                requests: 2
            }
        );
        // The model a request ran on is kept, so the day can be priced later.
        let next = &ledger.days["2026-11-25"];
        assert_eq!(next.models["gpt-4o-mini"].requests, 1);
        assert_eq!(next.models.len(), 1);
        assert_eq!(ledger.totals(), (157, 28));
        assert_eq!(ledger.requests(), 3);
        assert_eq!(ledger.active_days(), 2);
        assert_eq!(ledger.peak(), 175);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_day_is_priced_from_the_models_that_spent_it() {
        let mut ledger = Ledger::default();
        ledger.days.insert(
            "2026-11-24".to_owned(),
            Day {
                prompt: 1_000_000,
                completion: 1_000_000,
                requests: 2,
                models: BTreeMap::from([
                    (
                        "gpt-4o".to_owned(),
                        Spend {
                            prompt: 1_000_000,
                            completion: 0,
                            requests: 1,
                        },
                    ),
                    (
                        "claude-sonnet-4".to_owned(),
                        Spend {
                            prompt: 0,
                            completion: 1_000_000,
                            requests: 1,
                        },
                    ),
                ]),
            },
        );
        let prices = Prices::new();
        // $2.50 for the million in, $15.00 for the million out.
        let cost = ledger.cost_on(date(24), &prices);
        assert_eq!(cost.dollars, 17.5);
        assert_eq!(cost.unpriced, 0);
        assert_eq!(ledger.cost(&prices).dollars, 17.5);
        assert_eq!(cost.micros(), 17_500_000);
        // A day the ledger never saw costs nothing and says so.
        assert_eq!(ledger.cost_on(date(25), &prices), Cost::default());
    }

    #[test]
    fn tokens_no_price_covers_are_reported_not_billed() {
        let mut ledger = Ledger::default();
        // A row from before the ledger recorded models: totals, no breakdown.
        ledger.days.insert(
            "2026-11-24".to_owned(),
            Day {
                prompt: 900,
                completion: 100,
                requests: 1,
                ..Day::default()
            },
        );
        // A model this build cannot price.
        ledger.days.insert(
            "2026-11-25".to_owned(),
            Day {
                prompt: 300,
                completion: 0,
                requests: 1,
                models: BTreeMap::from([(
                    "alien-model".to_owned(),
                    Spend {
                        prompt: 300,
                        completion: 0,
                        requests: 1,
                    },
                )]),
            },
        );
        let cost = ledger.cost(&Prices::new());
        assert_eq!(cost.dollars, 0.0);
        assert!(!cost.priced());
        assert_eq!(cost.unpriced, 1_300);
        assert_eq!(cost.micros(), 0);
    }

    #[test]
    fn the_month_is_the_current_calendar_month_and_a_catalog_price_wins() {
        let mut ledger = Ledger::default();
        for (date, prompt) in [("2026-10-31", 5_000_000), ("2026-11-01", 1_000_000)] {
            ledger.days.insert(
                date.to_owned(),
                Day {
                    prompt,
                    completion: 0,
                    requests: 1,
                    models: BTreeMap::from([(
                        "gpt-4o".to_owned(),
                        Spend {
                            prompt,
                            completion: 0,
                            requests: 1,
                        },
                    )]),
                },
            );
        }
        // October is the month before, so it is not in the headline.
        let built_in = ledger.month(date(24), &Prices::new());
        assert_eq!(built_in.total(), 1_000_000);
        assert_eq!(built_in.active_days, 1);
        assert_eq!(built_in.cost.dollars, 2.5);

        // A saved catalog price for the same model overrides the built-in one.
        let mut prices = Prices::new();
        prices.insert("gpt-4o".to_owned(), (1.0, 1.0));
        assert_eq!(ledger.month(date(24), &prices).cost.dollars, 1.0);

        // The per-model rows are this month too, biggest bill first.
        let rows = ledger.by_model(date(24), &prices);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].model, "gpt-4o");
        assert_eq!(rows[0].spend.total(), 1_000_000);
        assert_eq!(rows[0].cost.dollars, 1.0);
    }

    #[test]
    fn a_missing_ledger_reads_as_empty() {
        let ledger = load_from(Path::new("C:/definitely/not/here/usage.json"));
        assert!(ledger.days.is_empty());
        assert_eq!(ledger.totals(), (0, 0));
        assert_eq!(ledger.peak(), 0);
    }

    #[test]
    fn weeks_always_hold_seven_days_and_end_on_today() {
        let mut ledger = Ledger::default();
        ledger.days.insert(
            "2026-11-25".to_owned(),
            Day {
                prompt: 5,
                completion: 0,
                requests: 1,
                ..Day::default()
            },
        );
        // 2026-11-25 is a Wednesday: its column runs Monday the 23rd to Sunday.
        let weeks = ledger.weeks(3, date(25));
        assert_eq!(weeks.len(), 3);
        assert!(weeks.iter().all(|week| week.len() == 7));
        assert_eq!(weeks[2][2].1.total(), 5, "Wednesday of the current week");
        assert_eq!(weeks[2][0].1.total(), 0, "Monday of the current week");
    }

    #[test]
    fn levels_climb_with_spend() {
        assert_eq!(level(0, 100), 0);
        assert_eq!(level(1, 100), 1);
        assert_eq!(level(100, 100), 4);
        assert_eq!(level(10, 100), 1);
        assert!(level(50, 100) > level(10, 100));
        assert_eq!(level(5, 0), 0);
        assert_eq!(cell(0), "·");
        assert_eq!(cell(4), "█");
    }
}
