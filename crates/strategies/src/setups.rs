//! The setups AskJ looks for on finished 1-minute candles, and how strong each one is. It reads
//! nothing and has no clock: whoever calls it, live or over old candles, hands it the candles,
//! the time and whatever else was seen.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::candles::{self, Candle};
use crate::typed::{
    self, Day, Line, Numbers, ONE, Shares, clock_words, dec, price_words, step, tick, whole_text,
};

const MINUTE: i64 = 60_000;
/// Minutes of the day: the first candle that counts, and when the market opens.
const FIRST: u32 = 4 * 60;
const OPEN: u32 = 9 * 60 + 30;
/// No candle is read over this price.
const MOST_PRICE: f64 = 10_000_000.0;
const MOST_VOLUME: f64 = 1e12;

/// One setting's value: a whole number, or a decimal in billionths.
trait Setting: Copy + PartialOrd {
    fn read(t: &str) -> Option<Self>;
    fn text(self) -> String;
}

impl Setting for i64 {
    fn read(t: &str) -> Option<Self> {
        t.parse().ok()
    }
    fn text(self) -> String {
        self.to_string()
    }
}

impl Setting for i128 {
    fn read(t: &str) -> Option<Self> {
        dec(t)
    }
    fn text(self) -> String {
        whole_text(self)
    }
}

/// Each line: the name, what it starts at, the least and the most it may be.
macro_rules! settings {
    ($($(#[$doc:meta])* $name:ident: $t:ty = $start:expr, $least:expr, $most:expr;)*) => {
        /// Every guess of the plan, by name. Saved as JSON, name and number in text; what is
        /// missing or out of its bounds there stays at the plan's own number.
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(from = "Value", into = "Value")]
        pub struct Settings { $($(#[$doc])* $name: $t,)* }

        impl Default for Settings {
            fn default() -> Self {
                Self { $($name: $start,)* }
            }
        }

        impl Settings {
            fn put(&mut self, name: &str, text: &str) -> Result<(), String> {
                match name {
                    $(stringify!($name) => {
                        let (least, most): ($t, $t) = ($least, $most);
                        let v = <$t as Setting>::read(text).filter(|v| (least..=most).contains(v));
                        let (least, most) = (least.text(), most.text());
                        self.$name = v.ok_or_else(|| format!("{name} goes from {least} to {most}"))?;
                    })*
                    _ => return Err(format!("There is no setting {name}")),
                }
                Ok(())
            }
        }

        impl From<Settings> for Value {
            fn from(s: Settings) -> Self {
                let all = [$((stringify!($name).to_string(), Self::String(s.$name.text())),)*];
                Self::Object(all.into_iter().collect())
            }
        }
    };
}

settings! {
    /// First pullback: up this many percent in one run, then at most this many candles without a
    /// new high that keep this many percent of the run.
    run_pct: i128 = 10 * ONE, ONE, 1000 * ONE;
    pullback_candles: i64 = 3, 1, 30;
    keep_pct: i128 = 50 * ONE, ONE, 100 * ONE;
    /// Break of the high: for how many candles it has stood.
    high_candles: i64 = 3, 1, 390;
    /// Back over VWAP: how many percent under it a candle closed.
    under_vwap_pct: i128 = ONE, ONE / 100, 50 * ONE;
    /// Breaking news: how old it may be, the rise with its minutes and its volume, and the
    /// minutes and candles that its level and its stop come from.
    news_minutes: i64 = 30, 1, 960;
    rise_pct: i128 = 5 * ONE, ONE / 10, 1000 * ONE;
    rise_minutes: i64 = 5, 1, 60;
    rise_volume: i128 = 5 * ONE, ONE / 10, 1000 * ONE;
    news_high_minutes: i64 = 30, 1, 960;
    news_low_candles: i64 = 3, 1, 30;
    /// This many minutes in a row without a trade break a run, as a halt does.
    hole_minutes: i64 = 3, 1, 60;
    /// The usual minute is the middle one of the day so far, from this many candles on.
    usual_candles: i64 = 10, 1, 390;
    /// The buy limit over the level or the close, and the target in times the risk.
    limit_pct: i128 = ONE, ONE / 100, 20 * ONE;
    target_times: i128 = 2 * ONE, ONE / 10, 20 * ONE;

    /// What every offer starts at.
    start: i64 = 4, 0, 20;
    tape_pct: i128 = 60 * ONE, ONE, 100 * ONE;
    tape_for: i64 = 1, 0, 10;
    tape_against: i64 = 1, 0, 10;
    heavy_dollars: i128 = 25_000 * ONE, ONE, 100_000_000 * ONE;
    heavy_pct: i128 = 80 * ONE, ONE, 100 * ONE;
    heavy_against: i64 = 2, 0, 10;
    /// Level 2: how far from the quote it counts, how much more one side has than the other, how
    /// far apart the two books are, at the least and at the most, and how old the newer may be.
    book_pct: i128 = 2 * ONE, ONE / 10, 50 * ONE;
    book_times: i128 = 2 * ONE, ONE, 100 * ONE;
    book_apart_seconds: i64 = 5, 1, 60;
    book_within_seconds: i64 = 60, 1, 600;
    book_old_seconds: i64 = 5, 1, 60;
    book_for: i64 = 1, 0, 10;
    book_against: i64 = 1, 0, 10;
    wall_dollars: i128 = 25_000 * ONE, ONE, 100_000_000 * ONE;
    wall_times: i128 = 4 * ONE, ONE, 1000 * ONE;
    wall_against: i64 = 2, 0, 10;
    volume_times: i128 = 3 * ONE, ONE, 1000 * ONE;
    volume_for: i64 = 1, 0, 10;
    volume_against: i64 = 1, 0, 10;
    market_for: i64 = 1, 0, 10;
    market_against: i64 = 1, 0, 10;
    news_for: i64 = 1, 0, 10;
    split_days: i64 = 5, 0, 365;
    split_against: i64 = 2, 0, 10;
    high_against: i64 = 1, 0, 10;
    up_pct: i128 = 50 * ONE, ONE, 100_000 * ONE;
    up_against: i64 = 1, 0, 10;
    /// The widest spread in market hours and outside; under `cheap_price` it is `cheap_times` that.
    spread_pct: i128 = ONE, ONE / 100, 50 * ONE;
    spread_outside_pct: i128 = 2 * ONE, ONE / 100, 50 * ONE;
    cheap_price: i128 = 2 * ONE, ONE / 100, 1000 * ONE;
    cheap_times: i128 = 2 * ONE, ONE, 100 * ONE;
    spread_against: i64 = 2, 0, 10;
    thin_against: i64 = 2, 0, 10;
    halt_line_pct: i128 = ONE, ONE / 100, 50 * ONE;
    halt_line_against: i64 = 2, 0, 10;
    style_for: i64 = 1, 0, 10;
    style_against: i64 = 1, 0, 10;
    second_for: i64 = 1, 0, 10;
    /// A setup's own record counts from this many offers on, with an average further from zero
    /// than this many standard errors.
    record_offers: i64 = 20, 2, 10_000;
    record_errors: i128 = 2 * ONE, ONE / 10, 100 * ONE;
    record_for: i64 = 1, 0, 10;
    record_against: i64 = 1, 0, 10;

    /// The points each strength begins at, and its percent of the full size.
    strong_from: i64 = 7, -100, 100;
    good_from: i64 = 5, -100, 100;
    fair_from: i64 = 3, -100, 100;
    weak_from: i64 = 1, -100, 100;
    strong_pct: i128 = 100 * ONE, ONE, 100 * ONE;
    good_pct: i128 = 75 * ONE, ONE, 100 * ONE;
    fair_pct: i128 = 50 * ONE, ONE, 100 * ONE;
    weak_pct: i128 = 25 * ONE, ONE, 100 * ONE;
}

impl Settings {
    /// Changes one of them, or says why not.
    pub fn set(&mut self, name: &str, text: &str) -> Result<(), String> {
        let mut next = self.clone();
        next.put(name, text)?;
        if !next.in_order() {
            return Err("A stronger offer needs more points and never fewer shares".into());
        }
        *self = next;
        Ok(())
    }

    fn in_order(&self) -> bool {
        self.strong_from > self.good_from
            && self.good_from > self.fair_from
            && self.fair_from > self.weak_from
            && self.strong_pct >= self.good_pct
            && self.good_pct >= self.fair_pct
            && self.fair_pct >= self.weak_pct
    }
}

impl From<Value> for Settings {
    fn from(v: Value) -> Self {
        let mut s = Self::default();
        for (name, v) in v.as_object().into_iter().flatten() {
            let text = v.as_str().map_or_else(|| v.to_string(), str::to_string);
            // Left at the plan's number, as the type says.
            let _ = s.put(name, &text);
        }
        if !s.in_order() {
            let plan = Self::default();
            s = Self {
                strong_from: plan.strong_from,
                good_from: plan.good_from,
                fair_from: plan.fair_from,
                weak_from: plan.weak_from,
                strong_pct: plan.strong_pct,
                good_pct: plan.good_pct,
                fair_pct: plan.fair_pct,
                weak_pct: plan.weak_pct,
                ..s
            };
        }
        s
    }
}

fn percent(v: i128, pct: i128) -> i128 {
    v.saturating_mul(pct) / (100 * ONE)
}

fn times(v: i128, by: i128) -> i128 {
    v.saturating_mul(by) / ONE
}

/// One finished candle: when it began, its prices in billionths and its volume in shares.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Minute {
    at: i64,
    c: Candle<i128>,
}

impl From<Minute> for Candle<i128> {
    fn from(m: Minute) -> Self {
        m.c
    }
}

impl Minute {
    /// Prices to the hundredth of a cent. None where nobody traded, or for numbers that are no
    /// candle.
    pub fn new(at: i64, c: Candle) -> Option<Self> {
        let price = |v: f64| {
            let sane = v.is_finite() && v > 0.0 && v <= MOST_PRICE;
            sane.then(|| (v * 10_000.0).round() as i128 * (ONE / 10_000))
        };
        let (open, high) = (price(c.open)?, price(c.high)?);
        let (low, close) = (price(c.low)?, price(c.close)?);
        let volume = Some(c.volume).filter(|v| *v >= 0.5 && *v <= MOST_VOLUME)?;
        let inside = |p: i128| (low..=high).contains(&p);
        (low > 0 && inside(open) && inside(close)).then_some(Self {
            at,
            c: Candle {
                open,
                high,
                low,
                close,
                volume: volume.round() as i128,
            },
        })
    }
}

/// The confirmed lines of the user's style that "Fits my style" needs, both in percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    /// The deepest dip from the day's high.
    pub dip: i128,
    /// The user's own stop under the buy. None is the dip's low.
    pub stop: Option<i128>,
}

/// What the setups are looked for in. Candles may come in any order: the ones still running at
/// `at`, or from outside the day, are left out.
#[derive(Debug, Clone, Copy)]
pub struct Chart<'a> {
    pub day: Day,
    pub at: i64,
    pub candles: &'a [Minute],
    /// When each halt began, the one still on too.
    pub halts: &'a [i64],
    /// When the newest news came.
    pub news: Option<i64>,
    /// The shares of a usual minute, where the caller knows better than the day so far.
    pub usual: Option<i64>,
    /// None until the user has confirmed it.
    pub style: Option<Style>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    FirstPullback,
    HighBreak,
    BackOverVwap,
    BreakingNews,
    MyStyle,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::FirstPullback => "First pullback",
            Self::HighBreak => "Break of the high",
            Self::BackOverVwap => "Back over VWAP",
            Self::BreakingNews => "Breaking news",
            Self::MyStyle => "Fits my style",
        }
    }

    /// It goes off over a level, not at a candle's close.
    pub fn over(self) -> bool {
        !matches!(self, Self::BackOverVwap | Self::MyStyle)
    }
}

/// The buy a setup asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Order {
    /// The level, the close or the ask it is counted from.
    pub price: i128,
    pub stop: i128,
    pub limit: i128,
    pub target: i128,
}

impl Order {
    /// None where no stop is left between nothing and the price.
    pub fn new(price: i128, stop: i128, set: &Settings) -> Option<Self> {
        if stop <= 0 || stop >= price {
            return None;
        }
        let next = |v: i128| tick(v) + step(v);
        let limit = tick(price + percent(price, set.limit_pct)).max(next(price));
        let target = tick(limit + times(limit - stop, set.target_times)).max(next(limit));
        Some(Self {
            price,
            stop,
            limit,
            target,
        })
    }

    /// The full size: what the user's own numbers allow.
    pub fn full(&self, n: &Numbers, in_use: i128) -> Shares {
        typed::full_size(n, self.limit, self.limit - self.stop, in_use)
    }

    /// What `shares` of it lose at the stop.
    pub fn risk(&self, shares: i64) -> i128 {
        (self.limit - self.stop) * i128::from(shares)
    }
}

/// The highest price one tick or less under a low.
fn under(low: i128) -> i128 {
    tick(low - 1)
}

/// What a setup goes off once for: its run, its high, its dip or its news, and never twice at
/// one level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub kind: Kind,
    pub since: i64,
    pub price: i128,
}

impl Mark {
    fn same(&self, other: &Mark) -> bool {
        let level = self.kind.over() && tick(self.price) == tick(other.price);
        self.kind == other.kind && (self.since == other.since || level)
    }
}

/// A setup that is there. One of `Kind::over` waits for its level to be crossed; the others went
/// off at the last candle's close.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    pub mark: Mark,
    /// The buy as it stands now.
    pub order: Order,
    day: Day,
    /// The lowest price its stop comes from, and the one that ends it.
    low: i128,
    floor: i128,
    /// The rest of its sentence, but for the low.
    told: Told,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    DipFrom(i128),
    High { early: bool },
    Vwap(i128),
    Rise { pct: i128, minutes: i64 },
}

/// A setup as it went off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Off {
    pub mark: Mark,
    pub at: i64,
    pub order: Order,
    /// "Over $5.00 at 10:06, after a dip from $5.12 to $4.81".
    pub words: String,
}

/// "10:06".
fn clock(day: &Day, at: i64) -> String {
    let min = (at - day.midnight_ms).div_euclid(MINUTE).rem_euclid(1440);
    let t = clock_words(min as u32);
    t.split(' ').next().unwrap_or(&t).to_string()
}

/// "$5.10", never rounded up.
pub fn dollars(v: i128) -> String {
    price_words(tick(v))
}

impl Setup {
    /// The level to be crossed, for the bots' `Eye`.
    pub fn line(&self) -> Option<Line> {
        self.mark.kind.over().then_some(Line {
            level: self.mark.price,
            over: true,
        })
    }

    /// It goes off at `at`. `low` is the lowest price seen while it waited for its level, if any:
    /// it takes the stop down with it. None when that ended the setup.
    pub fn off(&self, at: i64, low: Option<i128>, set: &Settings) -> Option<Off> {
        let low = low.filter(|_| self.mark.kind.over());
        let low = low.unwrap_or(self.low).min(self.low);
        if low < self.floor {
            return None;
        }
        let order = if low < self.low {
            Order::new(self.order.price, under(low), set)?
        } else {
            self.order
        };
        Some(Off {
            mark: self.mark,
            at,
            order,
            words: self.sentence(at, low),
        })
    }

    fn sentence(&self, at: i64, low: i128) -> String {
        let (price, low) = (dollars(self.mark.price), dollars(low));
        let at = clock(&self.day, at);
        match self.told {
            Told::DipFrom(top) => {
                let how = ["Turned up to", "Over"][usize::from(self.mark.kind.over())];
                let top = dollars(top);
                format!("{how} {price} at {at}, after a dip from {top} to {low}")
            }
            Told::High { early } => {
                let high = if early { "pre-market" } else { "day's" };
                let over = format!("Over the {high} high {price} at {at}");
                if low == price {
                    return over;
                }
                format!("{over}, after a dip to {low}")
            }
            Told::Vwap(vwap) => {
                let vwap = dollars(vwap + step(vwap) / 2);
                format!("Back over VWAP {vwap} at {at}, after a dip to {low}")
            }
            Told::Rise { pct, minutes } => {
                let (up, s) = (pct_words(pct), if minutes == 1 { "" } else { "s" });
                format!("Over {price} at {at}, up {up} in {minutes} minute{s}")
            }
        }
    }
}

/// The candles that count: finished by `at`, from the day's own hours, in order, one a minute.
fn tidy(chart: &Chart) -> Vec<Minute> {
    let day = &chart.day;
    let (from, to) = (day.ms(FIRST), chart.at.min(day.ms(day.end)));
    let own = |m: &&Minute| m.at >= from && m.at <= to - MINUTE;
    let mut c: Vec<Minute> = chart.candles.iter().filter(own).copied().collect();
    c.sort_by_key(|m| m.at);
    c.dedup_by_key(|m| m.at);
    c
}

fn lowest(c: &[Minute]) -> i128 {
    c.iter().map(|m| m.c.low).min().unwrap_or(0)
}

/// The first candle with the highest price.
fn highest(c: &[Minute]) -> Option<usize> {
    (0..c.len()).rev().max_by_key(|i| c[*i].c.high)
}

/// The middle volume of the candles before, or what the caller knows.
fn usual(chart: &Chart, before: &[Minute], set: &Settings) -> Option<i128> {
    if chart.usual.is_some() {
        return chart.usual.map(i128::from).filter(|v| *v > 0);
    }
    let mut v: Vec<i128> = before.iter().map(|m| m.c.volume).collect();
    v.sort_unstable();
    (v.len() >= set.usual_candles as usize).then(|| v[v.len() / 2])
}

/// The day up to one moment, for the finders.
struct Past<'a> {
    chart: &'a Chart<'a>,
    set: &'a Settings,
    at: i64,
    c: &'a [Minute],
    vwaps: &'a [Option<i128>],
    /// The first candle since the last halt or hole.
    since: usize,
}

/// Whether two candles follow each other without a halt or a hole between them.
fn joined(chart: &Chart, a: &Minute, b: &Minute, set: &Settings) -> bool {
    let missing = (b.at - a.at) / MINUTE - 1;
    missing < set.hole_minutes && !chart.halts.iter().any(|h| (a.at..b.at).contains(h))
}

impl<'a> Past<'a> {
    /// None with no candle, or with a halt or a hole since the last one.
    fn new(
        chart: &'a Chart,
        set: &'a Settings,
        at: i64,
        c: &'a [Minute],
        vwaps: &'a [Option<i128>],
    ) -> Option<Self> {
        let last = c.last()?;
        let quiet = (at - last.at) / MINUTE - 1;
        let halted = |h: &i64| (last.at..=at).contains(h);
        if quiet >= set.hole_minutes || chart.halts.iter().any(halted) {
            return None;
        }
        let broken = |i: &usize| !joined(chart, &c[i - 1], &c[*i], set);
        Some(Self {
            chart,
            set,
            at,
            c,
            vwaps,
            since: (1..c.len()).rev().find(broken).unwrap_or(0),
        })
    }

    fn there(&self, gone: &[Mark]) -> Vec<Setup> {
        let all = [
            self.first_pullback(),
            self.high_break(),
            self.back_over_vwap(),
            self.breaking_news(),
            self.my_style(),
        ];
        let new = |s: &Setup| !gone.iter().any(|m| m.same(&s.mark));
        all.into_iter().flatten().filter(new).collect()
    }

    fn setup(
        &self,
        kind: Kind,
        since: i64,
        price: i128,
        low: i128,
        stop: i128,
        told: Told,
    ) -> Option<Setup> {
        Some(Setup {
            mark: Mark { kind, since, price },
            order: Order::new(price, stop, self.set)?,
            day: self.chart.day,
            low,
            floor: 0,
            told,
        })
    }

    fn first_pullback(&self) -> Option<Setup> {
        let c = &self.c[self.since..];
        let run = candles::run(c, self.set.pullback_candles as usize)?;
        let (peak, dip) = (c[run.peak], &c[run.peak + 1..]);
        let (top, low) = (peak.c.high, lowest(dip));
        // The same high a candle earlier: the pullback began there, and has gone on for too long.
        if run.peak > 0 && c[run.peak - 1].c.high == top {
            return None;
        }
        let up = top - run.low;
        let floor = run.low + percent(up, self.set.keep_pct);
        if up < percent(run.low, self.set.run_pct) || low < floor || low >= top {
            return None;
        }
        let level = dip.last()?.c.high;
        let kind = Kind::FirstPullback;
        let s = self.setup(kind, peak.at, level, low, under(low), Told::DipFrom(top))?;
        Some(Setup { floor, ..s })
    }

    fn high_break(&self) -> Option<Setup> {
        let top = highest(self.c)?;
        let after = &self.c[top + 1..];
        if after.len() < self.set.high_candles as usize {
            return None;
        }
        let (high, low) = (self.c[top], lowest(after));
        let early = high.at < self.chart.day.ms(OPEN);
        let told = Told::High { early };
        self.setup(Kind::HighBreak, high.at, high.c.high, low, under(low), told)
    }

    /// The last candle, when the one before it is joined to it.
    fn closed(&self) -> Option<(usize, Candle<i128>)> {
        let last = self.c.len() - 1;
        (self.since < last).then(|| (last, self.c[last].c))
    }

    fn back_over_vwap(&self) -> Option<Setup> {
        let (last, c) = self.closed()?;
        let vwap = self.vwaps[last]?;
        if c.close <= c.open || c.close <= vwap {
            return None;
        }
        let from = candles::under_since(self.c, self.vwaps)?;
        let deep = |i: usize| {
            let line = self.vwaps[i].map(|v| v - percent(v, self.set.under_vwap_pct));
            line.is_some_and(|l| self.c[i].c.close <= l)
        };
        if !(from..last).any(deep) {
            return None;
        }
        let (since, low) = (self.c[from].at, lowest(&self.c[from..]));
        let kind = Kind::BackOverVwap;
        self.setup(kind, since, c.close, low, under(low), Told::Vwap(vwap))
    }

    fn breaking_news(&self) -> Option<Setup> {
        let set = self.set;
        let news = self.chart.news?;
        if !(0..=set.news_minutes * MINUTE).contains(&(self.at - news)) {
            return None;
        }
        let last = self.c.last()?;
        // The first candle that began in the last so many minutes.
        let within = |minutes: i64| {
            let before = last.at - minutes * MINUTE;
            self.c.partition_point(|m| m.at <= before)
        };
        let from = within(set.rise_minutes).max(self.since);
        let rise = &self.c[from..];
        let (open, up) = (rise[0].c.open, last.c.close - rise[0].c.open);
        let minutes = (last.at - rise[0].at) / MINUTE + 1;
        let traded: i128 = rise.iter().map(|m| m.c.volume).sum();
        let usual = usual(self.chart, &self.c[..from], set)? * i128::from(minutes);
        if up < percent(open, set.rise_pct) || traded < times(usual, set.rise_volume) {
            return None;
        }
        let high = &self.c[within(set.news_high_minutes)..];
        let level = high[highest(high)?].c.high;
        let lows = self.c.len().saturating_sub(set.news_low_candles as usize);
        let low = lowest(&self.c[lows.max(self.since)..]);
        let pct = up * 100 * ONE / open;
        let told = Told::Rise { pct, minutes };
        self.setup(Kind::BreakingNews, news, level, low, under(low), told)
    }

    fn my_style(&self) -> Option<Setup> {
        let style = self.chart.style?;
        let (last, c) = self.closed()?;
        let top = highest(&self.c[..last])?;
        let (high, dip) = (self.c[top], &self.c[top + 1..]);
        let (from, low) = (high.c.high, lowest(dip));
        // One candle of the dip at least, then the one that closes over it, still under the high.
        if dip.len() < 2 || c.close <= self.c[last - 1].c.high || c.close >= from {
            return None;
        }
        let over = |i: usize| self.vwaps[i].is_some_and(|v| self.c[i].c.close > v);
        if from - low > percent(from, style.dip) || !(top + 1..=last).all(over) {
            return None;
        }
        let own = |pct: i128| tick(c.close - percent(c.close, pct));
        let stop = style.stop.map_or(under(low), own);
        let told = Told::DipFrom(from);
        self.setup(Kind::MyStyle, high.at, c.close, low, stop, told)
    }
}

/// The setups there at `chart.at`, but for the ones that have `gone` off before.
pub fn find(chart: &Chart, set: &Settings, gone: &[Mark]) -> Vec<Setup> {
    let c = tidy(chart);
    let vwaps = candles::vwaps(&c);
    let past = Past::new(chart, set, chart.at, &c, &vwaps);
    past.map_or(vec![], |p| p.there(gone))
}

/// Every setup that went off in a day, as well as its candles can tell, with what they show of
/// it. Over a level it goes off in the candle after it was there. That candle's own low counts
/// when it closed no lower than it opened: then it fell first.
pub fn replay(chart: &Chart, set: &Settings) -> Vec<(Off, Facts)> {
    let c = tidy(chart);
    let vwaps = candles::vwaps(&c);
    let mut gone = vec![];
    let mut out: Vec<(Off, Facts)> = vec![];
    for i in 0..c.len() {
        let at = c[i].at + MINUTE;
        let past = Past::new(chart, set, at, &c[..=i], &vwaps[..=i]);
        for s in past.map_or(vec![], |p| p.there(&gone)) {
            let next = c.get(i + 1).filter(|n| joined(chart, &c[i], n, set));
            let off = if s.mark.kind.over() {
                next.and_then(|n| in_candle(&s, n, set))
            } else {
                s.off(at, None, set)
            };
            let Some(off) = off else { continue };
            gone.push(off.mark);
            let volume = usual(chart, &c[..i], set).map(|usual| Volume {
                now: c[i].c.volume as i64,
                usual: usual as i64,
            });
            let facts = Facts {
                at: off.at,
                volume,
                day_high: highest(&c[..=i]).map(|h| c[h].c.high),
                ..Facts::default()
            };
            out.push((off, facts));
        }
    }
    let all: Vec<_> = out.iter().map(|(o, _)| (o.at, o.mark)).collect();
    for (off, facts) in &mut out {
        // Of two levels in one candle the lower is crossed first, or both are at its open.
        let open = c.iter().find(|m| m.at == off.at).map_or(0, |m| m.c.open);
        let first = |m: &Mark| off.mark.kind.over() && m.price <= off.mark.price.max(open);
        let second = |(at, m): &&(i64, Mark)| {
            *at == off.at && m.kind != off.mark.kind && (!m.kind.over() || first(m))
        };
        facts.also = all.iter().find(second).map(|(_, m)| m.kind);
    }
    out
}

fn in_candle(s: &Setup, n: &Minute, set: &Settings) -> Option<Off> {
    let c = &n.c;
    if c.high <= s.mark.price {
        return None;
    }
    let fell_first = c.open <= s.mark.price && c.close >= c.open;
    let mut off = s.off(n.at, fell_first.then_some(c.low), set)?;
    if c.open > off.order.limit {
        off.order = Order::new(c.open, off.order.stop, set)?;
    }
    Some(off)
}

/// One reading of Level 2: each price with its shares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Book {
    pub at: i64,
    pub bids: Vec<(i128, i64)>,
    pub asks: Vec<(i128, i64)>,
}

/// The last minute's trades, in shares and in dollars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tape {
    pub shares: i64,
    pub at_ask: i64,
    pub at_bid: i64,
    pub dollars: i128,
}

/// The shares of the last finished minute, and of a usual one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    pub now: i64,
    pub usual: i64,
}

/// QQQ, and its VWAP of the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Market {
    pub last: i128,
    pub vwap: i128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quote {
    pub bid: i128,
    pub ask: i128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    Merger,
    Contract,
    Results,
    Approval,
    Offering,
    Other,
}

/// How a stock sits with the style the user confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fit {
    Fits,
    /// What could be read fits; this could not.
    Partly(String),
    /// The line it is outside of: "under VWAP".
    Not(String),
}

/// A setup's own finished offers, in times their risk: how many, their average, and how far they
/// spread around it (the standard deviation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    pub offers: i64,
    pub average: i128,
    pub spread: i128,
    /// The user said it may count.
    pub said_yes: bool,
}

/// What else is seen of a stock at `at`. What is missing was not seen: it counts nothing, and the
/// answer names it.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub at: i64,
    /// The last readings of Level 2, a minute's worth at the most.
    pub books: Vec<Book>,
    pub tape: Option<Tape>,
    pub volume: Option<Volume>,
    pub market: Option<Market>,
    /// Today's, none of it an empty list.
    pub news: Option<Vec<News>>,
    /// The days of its reverse splits, none an empty list.
    pub splits: Option<Vec<NaiveDate>>,
    pub day_high: Option<i128>,
    /// The close of the day before.
    pub close_before: Option<i128>,
    pub quote: Option<Quote>,
    /// The price at which it halts on the way up.
    pub halt_line: Option<i128>,
    /// None also while the user has confirmed no style.
    pub style: Option<Fit>,
    /// Another setup that is there at the same time.
    pub also: Option<Kind>,
    pub record: Option<Record>,
    pub halts_read: bool,
    /// Halted now: since when, and why.
    pub halted: Option<(i64, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    Held,
    Weak,
    Fair,
    Good,
    Strong,
}

impl Strength {
    pub fn name(self) -> &'static str {
        match self {
            Self::Held => "Held back",
            Self::Weak => "Weak",
            Self::Fair => "Fair",
            Self::Good => "Good",
            Self::Strong => "Strong",
        }
    }

    fn of(points: i64, set: &Settings) -> Self {
        match points {
            p if p >= set.strong_from => Self::Strong,
            p if p >= set.good_from => Self::Good,
            p if p >= set.fair_from => Self::Fair,
            p if p >= set.weak_from => Self::Weak,
            _ => Self::Held,
        }
    }

    /// Its percent of the full size.
    pub fn share(self, set: &Settings) -> i128 {
        match self {
            Self::Held => 0,
            Self::Weak => set.weak_pct,
            Self::Fair => set.fair_pct,
            Self::Good => set.good_pct,
            Self::Strong => set.strong_pct,
        }
    }

    /// Its shares of the full size: rounded down, one at the least.
    pub fn size(self, full: i64, set: &Settings) -> i64 {
        if self == Self::Held || full < 1 {
            return 0;
        }
        let n = percent(i128::from(full), self.share(set));
        i64::try_from(n).unwrap_or(full).clamp(1, full)
    }
}

/// The four sizes that stand on the card.
pub fn sizes(full: i64, set: &Settings) -> [i64; 4] {
    use Strength::{Fair, Good, Strong, Weak};
    [Weak, Fair, Good, Strong].map(|s| s.size(full, set))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    /// What it added or took away.
    pub points: i64,
    pub words: String,
    pub red_flag: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Weighed {
    /// The start and every reason's points together.
    pub points: i64,
    /// None while it is halted.
    pub strength: Option<Strength>,
    /// The percent of the full size, and the shares.
    pub share: i128,
    pub shares: i64,
    pub pros: Vec<Reason>,
    pub cons: Vec<Reason>,
    /// "Level 2 not seen".
    pub unseen: Vec<&'static str>,
}

impl Weighed {
    pub fn red_flags(&self) -> impl Iterator<Item = &Reason> {
        self.cons.iter().filter(|r| r.red_flag)
    }

    fn pro(&mut self, points: i64, words: impl Into<String>) {
        self.points += points;
        self.pros.push(Reason {
            points,
            words: words.into(),
            red_flag: false,
        });
    }

    fn con(&mut self, points: i64, words: impl Into<String>, red_flag: bool) {
        self.points -= points;
        self.cons.push(Reason {
            points: -points,
            words: words.into(),
            red_flag,
        });
    }
}

/// "24,000".
fn count(v: i128) -> String {
    let t = v.to_string();
    let mut out = String::new();
    for (i, d) in t.chars().enumerate() {
        if i > 0 && (t.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// Cut to a hundredth: "2.6".
fn short(v: i128) -> String {
    let t = typed::dec_text(v / (ONE / 100) * (ONE / 100));
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// "2.6%", and "58%" from ten up.
fn pct_words(v: i128) -> String {
    let v = if v >= 10 * ONE { v / ONE * ONE } else { v };
    format!("{}%", short(v))
}

fn worth(price: i128, shares: i64) -> i128 {
    price.max(0).saturating_mul(i128::from(shares.max(0)))
}

impl Book {
    /// The two sides up to so many percent from their best price: each price once with all its
    /// shares, the best first.
    fn near(&self, pct: i128) -> [Vec<(i128, i64)>; 2] {
        [(&self.bids, true), (&self.asks, false)].map(|(side, bids)| {
            let mut by = BTreeMap::new();
            for (price, shares) in side.iter().filter(|(p, n)| *p > 0 && *n > 0) {
                let n: &mut i64 = by.entry(*price).or_default();
                *n = n.saturating_add(*shares);
            }
            let mut side: Vec<(i128, i64)> = by.into_iter().collect();
            if bids {
                side.reverse();
            }
            let best = side.first().map_or(0, |(p, _)| *p);
            side.retain(|(p, _)| (p - best).abs() <= percent(best, pct));
            side
        })
    }

    /// The dollars waiting to buy and to sell.
    fn sides(&self, set: &Settings) -> [i128; 2] {
        let sum = |v: i128, (p, n): &(i128, i64)| v.saturating_add(worth(*p, *n));
        self.near(set.book_pct).map(|s| s.iter().fold(0, sum))
    }

    /// The asks near the best one that are a wall: worth enough, and so many times the middle
    /// size of the other asks.
    pub fn walls(&self, set: &Settings) -> Vec<(i128, i64)> {
        let [_, all] = self.near(100 * ONE);
        let usual = |price: i128| {
            let others = all.iter().filter(|(p, _)| *p != price);
            let mut n: Vec<i128> = others.map(|(_, n)| i128::from(*n)).collect();
            n.sort_unstable();
            let mid = n.len() / 2;
            match n.len() {
                0 => 0,
                all if all.is_multiple_of(2) => (n[mid - 1] + n[mid]) / 2,
                _ => n[mid],
            }
        };
        let [_, mut asks] = self.near(set.book_pct);
        asks.retain(|(p, n)| {
            worth(*p, *n) >= set.wall_dollars && i128::from(*n) >= times(usual(*p), set.wall_times)
        });
        asks
    }

    /// How far up a wall is looked for: no further than the last price the book reaches.
    pub fn looked_to(&self, set: &Settings) -> Option<i128> {
        let [_, asks] = self.near(100 * ONE);
        let (best, _) = asks.first()?;
        let (last, _) = asks.last()?;
        Some((best + percent(*best, set.book_pct)).min(*last))
    }
}

/// What speaks for a setup and against it, how strong that makes it, and how much of the `full`
/// size it takes. The price it goes off at is `order`'s; nothing here moves it.
pub fn weigh(
    kind: Kind,
    order: &Order,
    day: &Day,
    facts: &Facts,
    full: i64,
    set: &Settings,
) -> Weighed {
    let mut w = Weighed {
        points: set.start,
        strength: None,
        share: 0,
        shares: 0,
        pros: vec![],
        cons: vec![],
        unseen: vec![],
    };
    // The most it can be, whatever its points.
    let mut most = Strength::Strong;
    if !tape(&mut w, facts, set) {
        w.unseen.push("Tape not seen");
        most = Strength::Good;
    }
    if !level_2(&mut w, facts, set) {
        w.unseen.push("Level 2 not seen");
        most = Strength::Good;
    }
    match facts.volume.filter(|v| v.usual > 0) {
        Some(Volume { now, usual }) => {
            let (now, usual) = (i128::from(now.max(0)), i128::from(usual));
            if now * ONE >= usual * set.volume_times {
                let times = short(now * ONE / usual);
                w.pro(set.volume_for, format!("Volume {times} times the usual"));
            } else if now < usual {
                w.con(set.volume_against, "Volume under the usual", false);
            }
        }
        None => w.unseen.push("Volume not seen"),
    }
    match facts.market {
        Some(m) if m.last > m.vwap => w.pro(set.market_for, "The market is up"),
        Some(m) if m.last < m.vwap => w.con(set.market_against, "The market is down", false),
        Some(_) => {}
        None => w.unseen.push("Market not seen"),
    }
    match &facts.news {
        Some(news) => {
            let good = news.iter().find_map(|n| match n {
                News::Merger => Some("Merger today"),
                News::Contract => Some("Contract today"),
                News::Results => Some("Results today"),
                News::Approval => Some("Approval today"),
                News::Offering | News::Other => None,
            });
            if let Some(words) = good.filter(|_| kind != Kind::BreakingNews) {
                w.pro(set.news_for, words);
            }
            if news.contains(&News::Offering) {
                w.con(0, "Offering today", true);
                most = Strength::Weak;
            }
        }
        None => w.unseen.push("News not seen"),
    }
    match &facts.splits {
        Some(splits) => {
            let today = DateTime::from_timestamp_millis(day.midnight_ms).map(|t| t.date_naive());
            let ago = |d: &&NaiveDate| today.map(|t| (t - **d).num_days());
            let new = |d: &&NaiveDate| ago(d).is_some_and(|n| (0..=set.split_days).contains(&n));
            if let Some(d) = splits.iter().filter(new).max() {
                let words = format!("Reverse split, {}", d.format("%b %-d"));
                w.con(set.split_against, words, true);
            }
        }
        None => w.unseen.push("Reverse splits not seen"),
    }
    room(&mut w, order, facts, set);
    in_and_out(&mut w, day, facts, set);
    match facts.halt_line {
        Some(line) if line - order.price < percent(order.price, set.halt_line_pct) => {
            let words = format!("Up halt line {} is close", dollars(line));
            w.con(set.halt_line_against, words, true);
        }
        Some(_) => {}
        None => w.unseen.push("Halt line not seen"),
    }
    match &facts.style {
        Some(Fit::Fits) if kind != Kind::MyStyle => w.pro(set.style_for, "Fits how you trade"),
        Some(Fit::Partly(what)) if kind != Kind::MyStyle => {
            w.pro(0, format!("Fits what I could read. Not read: {what}"));
        }
        Some(Fit::Not(why)) => w.con(set.style_against, format!("Not your usual: {why}"), false),
        _ => {}
    }
    if let Some(k) = facts.also.filter(|k| *k != kind) {
        let name = k.name();
        let words = format!("Also {}{}", name[..1].to_lowercase(), &name[1..]);
        w.pro(set.second_for, words);
    }
    if let Some(r) = facts.record.filter(|r| proven(r, set)) {
        let sign = if r.average > 0 { "+" } else { "-" };
        let (average, n) = (short(r.average.abs()), r.offers);
        let words = format!("{}: {sign}{average} of its risk, {n} offers", kind.name());
        if r.average > 0 {
            w.pro(set.record_for, words);
        } else {
            w.con(set.record_against, words, false);
        }
    }
    if !facts.halts_read {
        w.unseen.push("Halts not read");
    }
    if let Some((at, why)) = &facts.halted {
        w.con(0, format!("Halted {}, {why}", clock(day, *at)), true);
        return w;
    }
    // The shares bid, against the order as it would be sent.
    let size = Strength::of(w.points, set).min(most).size(full, set);
    let shares = |n: i64, (_, more): &(i128, i64)| n.saturating_add(*more);
    let bid = newest(facts, set).map(|b| b.near(set.book_pct)[0].iter().fold(0, shares));
    let trades = facts.tape.is_none_or(|t| t.shares > 0);
    if let Some(bid) = bid.filter(|b| trades && *b < size) {
        let (bid, size) = (count(i128::from(bid)), count(i128::from(size)));
        let words = format!("Only {bid} shares bid, your order would be {size}");
        w.con(set.thin_against, words, true);
    }
    let strength = Strength::of(w.points, set).min(most);
    w.strength = Some(strength);
    w.share = strength.share(set);
    w.shares = strength.size(full, set);
    w
}

/// Whether the last minute's trades were seen.
fn tape(w: &mut Weighed, facts: &Facts, set: &Settings) -> bool {
    let Some(t) = facts.tape else { return false };
    if t.shares <= 0 {
        return true;
    }
    let all = i128::from(t.shares);
    let [at_ask, at_bid] = [t.at_ask, t.at_bid].map(|n| i128::from(n).clamp(0, all));
    let [bought, sold] = [at_ask, at_bid].map(|n| n * 100 * ONE / all);
    if sold >= set.heavy_pct && t.dollars >= set.heavy_dollars {
        let (at_bid, all) = (count(at_bid), count(all));
        let words = format!("{at_bid} of {all} shares sold at the bid");
        w.con(set.heavy_against, words, true);
    } else if sold >= set.tape_pct {
        let words = format!("{}% sold at the bid", sold / ONE);
        w.con(set.tape_against, words, false);
    } else if bought >= set.tape_pct {
        w.pro(set.tape_for, format!("{}% bought at the ask", bought / ONE));
    }
    true
}

/// The newest book, if it is new enough and has a side.
fn newest<'a>(facts: &'a Facts, set: &Settings) -> Option<&'a Book> {
    let old = 0..=set.book_old_seconds * 1000;
    let read = facts.books.iter().filter(|b| b.at <= facts.at);
    let book = read.max_by_key(|b| b.at)?;
    let some = !book.bids.is_empty() || !book.asks.is_empty();
    (some && old.contains(&(facts.at - book.at))).then_some(book)
}

/// Whether two books were seen, far enough apart.
fn level_2(w: &mut Weighed, facts: &Facts, set: &Settings) -> bool {
    let Some(new) = newest(facts, set) else {
        return false;
    };
    let apart = set.book_apart_seconds * 1000..=set.book_within_seconds * 1000;
    let before = facts
        .books
        .iter()
        .filter(|b| apart.contains(&(new.at - b.at)));
    let Some(old) = before.max_by_key(|b| b.at) else {
        return false;
    };
    let [now, then] = [new, old].map(|b| b.sides(set));
    let far = |a: i128, b: i128| b > 0 && a >= times(b, set.book_times);
    let both = |f: &dyn Fn([i128; 2]) -> bool| f(now) && f(then);
    let words = |[buy, sell]: [i128; 2]| {
        let (buy, sell) = (count(buy / ONE), count(sell / ONE));
        format!("${buy} waiting to buy, ${sell} to sell")
    };
    if both(&|[buy, sell]| far(buy, sell)) {
        w.pro(set.book_for, words(now));
    }
    let earlier = old.walls(set);
    let stays = |(p, _): &&(i128, i64)| earlier.iter().any(|(e, _)| e == p);
    let walls = new.walls(set);
    let wall = walls.iter().filter(stays);
    if let Some((price, n)) = wall.max_by_key(|(p, n)| worth(*p, *n)) {
        let words = format!("Sell wall {} at {}", count(i128::from(*n)), dollars(*price));
        w.con(set.wall_against, words, true);
    } else if both(&|[buy, sell]| sell > 0 && (buy == 0 || far(sell, buy))) {
        w.con(set.book_against, words(now), false);
    }
    true
}

/// How far it can go: the day's high ahead, and how far it has come today.
fn room(w: &mut Weighed, order: &Order, facts: &Facts, set: &Settings) {
    match facts.day_high {
        Some(high) if high > order.price && high - order.limit < order.limit - order.stop => {
            let words = format!("Day's high {} is close", dollars(high));
            w.con(set.high_against, words, false);
        }
        Some(_) => {}
        None => w.unseen.push("Day's high not seen"),
    }
    match facts.close_before.filter(|c| *c > 0) {
        Some(close) => {
            let up = order.price - close;
            if up > percent(close, set.up_pct) {
                let up = pct_words(up.saturating_mul(100 * ONE) / close);
                w.con(set.up_against, format!("Already up {up}"), false);
            }
        }
        None => w.unseen.push("Yesterday's close not seen"),
    }
}

/// Getting in and out: the spread, and whether anybody trades.
fn in_and_out(w: &mut Weighed, day: &Day, facts: &Facts, set: &Settings) {
    match facts.quote.filter(|q| q.bid > 0 && q.ask > 0) {
        Some(Quote { bid, ask }) => {
            let mid = (bid + ask) / 2;
            let open = (day.ms(OPEN)..day.ms(day.close)).contains(&facts.at);
            let hours = [set.spread_outside_pct, set.spread_pct][usize::from(open)];
            let cheap = [ONE, set.cheap_times][usize::from(mid < set.cheap_price)];
            let wide = (ask - bid).saturating_mul(100 * ONE) / mid;
            if wide > times(hours, cheap) {
                let words = format!("Spread {}", pct_words(wide));
                w.con(set.spread_against, words, true);
            }
        }
        None => w.unseen.push("Spread not seen"),
    }
    if facts.tape.is_some_and(|t| t.shares <= 0) {
        w.con(set.thin_against, "No trade for 60 seconds", true);
    }
}

/// Whether a setup's average is further from zero than luck explains, and the user let it count.
fn proven(r: &Record, set: &Settings) -> bool {
    // The average against so many times the spread over the root of the offers, both squared.
    let squared = |v: i128| v.saturating_mul(v);
    let far = squared(r.average).saturating_mul(i128::from(r.offers.max(0)));
    let luck = squared(times(r.spread, set.record_errors));
    r.said_yes && r.average != 0 && r.offers >= set.record_offers && far > luck
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typed::{Again, By, Eye, Look};

    /// A Tuesday in winter, from New York's midnight.
    const DAY: Day = Day {
        midnight_ms: 1_797_915_600_000,
        close: 960,
        end: 1200,
    };

    fn p(t: &str) -> i128 {
        dec(t).unwrap()
    }

    fn t(clock: &str) -> i64 {
        DAY.ms(typed::minutes(clock).unwrap())
    }

    /// "10:02 4.78 5.12 4.75 5.05 9000", one candle a line.
    fn candles(text: &str) -> Vec<Minute> {
        let read = |l: &str| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n = |i: usize| f[i].parse::<f64>().unwrap();
            let c = Candle {
                open: n(1),
                high: n(2),
                low: n(3),
                close: n(4),
                volume: n(5),
            };
            Minute::new(t(f[0]), c).expect(l)
        };
        text.trim().lines().map(read).collect()
    }

    /// `n` still minutes at one price, each with 1,000 shares, from `from` on.
    fn flat(from: &str, n: i64, price: f64) -> Vec<Minute> {
        let c = |i| Minute::new(t(from) + i * MINUTE, one_price(price, 1000.0)).unwrap();
        (0..n).map(c).collect()
    }

    fn one_price(price: f64, volume: f64) -> Candle {
        Candle {
            open: price,
            high: price,
            low: price,
            close: price,
            volume,
        }
    }

    fn chart<'a>(at: &str, candles: &'a [Minute], halts: &'a [i64]) -> Chart<'a> {
        Chart {
            day: DAY,
            at: t(at),
            candles,
            halts,
            news: None,
            usual: None,
            style: None,
        }
    }

    fn there(at: &str, c: &[Minute]) -> Vec<Setup> {
        find(&chart(at, c, &[]), &Settings::default(), &[])
    }

    fn only(kind: Kind, all: Vec<Setup>) -> Option<Setup> {
        all.into_iter().find(|s| s.mark.kind == kind)
    }

    fn kinds(all: &[Setup]) -> Vec<Kind> {
        all.iter().map(|s| s.mark.kind).collect()
    }

    /// Up from 4.40 to 5.12, back to 4.81, and the last candle's high is 5.00.
    const PULLBACK: &str = "
        10:00 4.40 4.55 4.40 4.50 9000
        10:01 4.50 4.80 4.48 4.78 9000
        10:02 4.78 5.12 4.75 5.05 9000
        10:03 5.05 5.06 4.90 4.92 5000
        10:04 4.92 5.02 4.81 4.95 4000
        10:05 4.95 5.00 4.86 4.97 4000";

    #[test]
    fn the_plans_first_pullback() {
        let set = Settings::default();
        let all = there("10:06", &candles(PULLBACK));
        assert_eq!(kinds(&all), [Kind::FirstPullback, Kind::HighBreak]);
        let s = &all[0];
        assert_eq!(s.mark.kind.name(), "First pullback");
        let line = Line {
            level: p("5.00"),
            over: true,
        };
        assert_eq!(s.line(), Some(line));
        let order = Order {
            price: p("5"),
            stop: p("4.80"),
            limit: p("5.05"),
            target: p("5.55"),
        };
        assert_eq!(s.order, order);
        let off = s.off(t("10:06"), None, &set).unwrap();
        assert_eq!(
            off.words,
            "Over $5.00 at 10:06, after a dip from $5.12 to $4.81"
        );
        let n = Numbers {
            money: p("2000"),
            risk: p("20"),
            day_loss: p("60"),
            at_once: 3,
        };
        let full = off.order.full(&n, 0);
        assert_eq!((full.n, full.by, full.cost), (80, By::Risk, p("404")));
        assert_eq!(full.risk, p("20"));

        // Four for and two against: Good, 60 of the 80.
        let facts = Facts {
            at: t("10:06"),
            books: books(300, 200),
            tape: Some(tape(6400, 2000)),
            volume: Some(Volume {
                now: 9000,
                usual: 5000,
            }),
            market: Some(Market {
                last: p("501"),
                vwap: p("500"),
            }),
            news: Some(vec![News::Contract]),
            splits: Some(vec![]),
            day_high: Some(p("5.12")),
            close_before: Some(p("3.16")),
            quote: Some(Quote {
                bid: p("5.01"),
                ask: p("5.02"),
            }),
            halt_line: Some(p("5.60")),
            style: Some(Fit::Fits),
            also: None,
            record: None,
            halts_read: true,
            halted: None,
        };
        let w = weigh(off.mark.kind, &off.order, &DAY, &facts, full.n, &set);
        assert_eq!(w.points, 6);
        assert_eq!(w.strength, Some(Strength::Good));
        assert_eq!((w.share, w.shares), (p("75"), 60));
        assert_eq!(off.order.risk(w.shares), p("15"));
        let words = |r: &[Reason]| r.iter().map(|r| r.words.clone()).collect::<Vec<_>>();
        let pros = [
            "64% bought at the ask",
            "The market is up",
            "Contract today",
            "Fits how you trade",
        ];
        assert_eq!(words(&w.pros), pros);
        assert_eq!(
            words(&w.cons),
            ["Day's high $5.12 is close", "Already up 58%"]
        );
        assert_eq!((w.unseen.len(), w.red_flags().count()), (0, 0));
        assert_eq!(sizes(80, &set), [20, 40, 60, 80]);

        // It ran on to 5.11: the same stop, counted from the ask.
        let ran = Order::new(p("5.11"), off.order.stop, &set).unwrap();
        assert_eq!((ran.limit, ran.target), (p("5.16"), p("5.88")));
        let shares = Strength::Good.size(ran.full(&n, 0).n, &set);
        assert_eq!((shares, ran.risk(shares)), (41, p("14.76")));
    }

    #[test]
    fn a_pullback_has_its_edges() {
        let pull = |text: &str, at: &str| only(Kind::FirstPullback, there(at, &candles(text)));
        // Up 10% exactly, and a hair less.
        let up = "10:00 4.00 4.20 4.00 4.20 900\n10:01 4.20 4.40 4.20 4.40 900";
        let dip = "10:02 4.38 4.39 4.30 4.35 900";
        assert!(pull(&format!("{up}\n{dip}"), "10:03").is_some());
        let less = up.replace("4.40", "4.3999");
        assert!(pull(&format!("{less}\n{dip}"), "10:03").is_none());
        // Half of the run kept exactly, and a tick under it.
        let half = dip.replace("4.30", "4.20");
        assert!(pull(&format!("{up}\n{half}"), "10:03").is_some());
        let under = dip.replace("4.30", "4.1999");
        assert!(pull(&format!("{up}\n{under}"), "10:03").is_none());
        // The third candle without a new high still is one, the fourth is not.
        let more = |n: i64| {
            let c = |i| format!("10:0{} 4.35 4.36 4.31 4.35 900\n", 2 + i);
            format!("{up}\n{}", (0..n).map(c).collect::<String>())
        };
        assert!(pull(&more(3), "10:05").is_some());
        assert!(pull(&more(4), "10:06").is_none());
        // A new high, or none since the high, is no pullback. The same high is.
        assert!(pull(&format!("{up}\n{}", dip.replace("4.39", "4.41")), "10:03").is_none());
        assert!(pull(up, "10:02").is_none());
        assert!(pull(&format!("{up}\n{}", dip.replace("4.39", "4.40")), "10:03").is_some());
        // A candle of one price at the high has not come back at all.
        assert!(pull(&format!("{up}\n10:02 4.40 4.40 4.40 4.40 900"), "10:03").is_none());
        // One candle can be the run when it closed up.
        assert!(pull(&format!("10:01 4.00 4.40 4.00 4.38 900\n{dip}"), "10:03").is_some());
        assert!(pull(&format!("10:01 4.38 4.40 4.00 4.20 900\n{dip}"), "10:03").is_none());
        // The candle still running is not used.
        assert!(pull(&format!("{up}\n{dip}"), "10:02").is_none());
    }

    #[test]
    fn a_halt_or_a_hole_breaks_a_run() {
        let c = candles(PULLBACK);
        let set = Settings::default();
        let find_with = |c: &[Minute], at: &str, halts: &[i64]| {
            only(Kind::FirstPullback, find(&chart(at, c, halts), &set, &[]))
        };
        let halt = |from: &str| [t(from) + 20_000];
        assert!(find_with(&c, "10:06", &[]).is_some());
        // In the run, in the dip, and since the last candle.
        for from in ["10:01", "10:03", "10:05"] {
            assert!(find_with(&c, "10:06", &halt(from)).is_none(), "{from}");
        }
        // What came after the halt is a run of its own.
        let rest = find_with(&c, "10:06", &halt("10:00"));
        assert_eq!(rest.unwrap().floor, p("4.80"));
        // Long before, and one that only comes later.
        assert!(find_with(&c, "10:06", &halt("9:50")).is_some());
        assert!(find_with(&c, "10:06", &halt("10:06")).is_some());
        assert!(find_with(&c, "10:06", &[t("10:06")]).is_none());
        // Two minutes without a trade are quiet, three are a hole.
        let moved = |minutes: i64| {
            let mut c = c.clone();
            c[..2].iter_mut().for_each(|m| m.at -= minutes * MINUTE);
            c
        };
        assert!(find_with(&moved(2), "10:06", &[]).is_some());
        assert!(find_with(&moved(3), "10:06", &[]).is_none());
        assert!(find_with(&c, "10:08", &[]).is_some());
        assert!(find_with(&c, "10:09", &[]).is_none());
        assert_eq!(there("10:09", &c), []);
    }

    #[test]
    fn a_lower_low_moves_the_stop_and_too_low_ends_it() {
        let set = Settings::default();
        let s = there("10:06", &candles(PULLBACK)).remove(0);
        let off = |low: &str| s.off(t("10:07"), Some(p(low)), &set);
        // Half of 4.40 to 5.12 is 4.76.
        let lower = off("4.76").unwrap();
        assert_eq!(lower.order.stop, p("4.75"));
        assert_eq!(lower.order.limit, p("5.05"));
        assert_eq!(lower.order.target, p("5.65"));
        assert_eq!(
            lower.words,
            "Over $5.00 at 10:07, after a dip from $5.12 to $4.76"
        );
        assert_eq!(off("4.7599"), None);
        assert_eq!(off("4.90").unwrap().order.stop, p("4.80"));
    }

    #[test]
    fn the_high_has_to_stand() {
        let high = |text: &str, at: &str| only(Kind::HighBreak, there(at, &candles(text)));
        let text = "
            9:27 5.00 5.10 4.95 5.05 900
            9:28 5.05 5.20 5.00 5.10 900
            9:29 5.10 5.15 5.02 5.04 900
            9:30 5.04 5.19 4.90 5.00 900
            9:31 5.00 5.20 4.96 5.18 900";
        let two = text.trim().lines().take(4).collect::<Vec<_>>().join("\n");
        assert!(high(&two, "9:31").is_none());
        let s = high(text, "9:32").unwrap();
        assert_eq!((s.mark.price, s.order.stop), (p("5.20"), p("4.89")));
        let set = Settings::default();
        assert_eq!(
            s.off(t("9:33"), None, &set).unwrap().words,
            "Over the pre-market high $5.20 at 9:33, after a dip to $4.90"
        );
        // A high of the day itself, and a new one starts to stand again.
        let later = text.replace("9:3", "9:4").replace("9:2", "9:3");
        let words = high(&later, "9:42").unwrap().off(t("9:42"), None, &set);
        assert!(
            words
                .unwrap()
                .words
                .starts_with("Over the day's high $5.20")
        );
        let open = text.replace("9:3", "9:5").replace("9:2", "9:4");
        let open = open.replace("9:48", "9:30").replace("9:47", "9:29");
        let words = high(&open, "9:52").unwrap().off(t("9:52"), None, &set);
        assert!(
            words
                .unwrap()
                .words
                .starts_with("Over the day's high $5.20")
        );
        let new = format!("{text}\n9:32 5.18 5.21 5.10 5.20 900");
        assert!(high(&new, "9:33").is_none());
        // It stood at the high all the time: there was no dip to tell.
        let mut still = candles("10:00 5.00 5.12 5.00 5.12 900");
        still.extend(flat("10:01", 3, 5.12));
        let s = only(Kind::HighBreak, there("10:04", &still)).unwrap();
        let off = s.off(t("10:04"), None, &set).unwrap();
        assert_eq!(off.words, "Over the day's high $5.12 at 10:04");
    }

    /// Over its VWAP, one close 1% under it, and back.
    fn dip_under(close: f64) -> Vec<Minute> {
        let mut c = flat("9:40", 1, 5.0);
        c[0].c.volume = 1_000_000;
        c.extend(candles(&format!(
            "9:41 5.00 5.02 5.00 5.01 1
             9:42 5.00 5.00 {close} {close} 1
             9:43 4.96 5.03 4.96 5.02 1"
        )));
        c
    }

    #[test]
    fn back_over_vwap_has_its_edges() {
        let back = |c: &[Minute]| only(Kind::BackOverVwap, there("9:44", c));
        let s = back(&dip_under(4.94)).unwrap();
        assert_eq!(s.line(), None);
        assert_eq!((s.mark.price, s.order.stop), (p("5.02"), p("4.93")));
        assert_eq!((s.order.limit, s.order.target), (p("5.07"), p("5.35")));
        let off = s.off(t("9:44"), None, &Settings::default()).unwrap();
        assert_eq!(
            off.words,
            "Back over VWAP $5.00 at 9:44, after a dip to $4.94"
        );
        // 1% under it, and not quite.
        assert!(back(&dip_under(4.9499)).is_some());
        assert!(back(&dip_under(4.9501)).is_none());
        // The candle back is red, or does not close over it.
        let with = |last: &str| {
            let mut c = dip_under(4.94);
            c.pop();
            c.extend(candles(last));
            back(&c)
        };
        assert!(with("9:43 5.03 5.04 4.96 5.02 1").is_none());
        assert!(with("9:43 4.96 5.03 4.96 4.99 1").is_none());
        // A VWAP of 5.00 to the last digit, and a close exactly 1% under it.
        let even = candles(
            "9:40 5.00 5.00 5.00 5.00 900
             9:41 5.00 5.02 4.96 5.02 900
             9:42 5.00 5.10 4.95 4.95 900
             9:43 4.95 5.02 4.94 5.01 900",
        );
        assert!(back(&even).is_some());
        // Never over it before.
        let mut never = dip_under(4.94);
        never[1] = candles("9:41 5.00 5.00 4.99 4.99 1").remove(0);
        assert!(back(&never).is_none());
        // Back only after a hole, or with a halt before the last candle.
        let mut late = dip_under(4.94);
        late[3].at += 3 * MINUTE;
        assert!(only(Kind::BackOverVwap, there("9:47", &late)).is_none());
        let halts = [t("9:42") + 1];
        let c = dip_under(4.94);
        let all = find(&chart("9:44", &c, &halts), &Settings::default(), &[]);
        assert!(only(Kind::BackOverVwap, all).is_none());
    }

    /// Ten still minutes at 5.00, then five that rise to `close` on `volume` shares each.
    fn news_run(close: f64, volume: f64) -> Vec<Minute> {
        let mut c = flat("9:45", 10, 5.0);
        for i in 0..5 {
            let open = if i == 0 {
                5.0
            } else {
                5.0 + f64::from(i) * 0.04
            };
            let close = if i == 4 { close } else { open + 0.04 };
            let candle = Candle {
                open,
                high: close + 0.02,
                low: open - 0.01,
                close,
                volume,
            };
            c.push(Minute::new(t("9:55") + i64::from(i) * MINUTE, candle).unwrap());
        }
        c
    }

    #[test]
    fn news_needs_the_price_and_the_volume() {
        let set = Settings::default();
        let news = |c: &[Minute], news: Option<i64>, halts: &[i64]| {
            let chart = Chart {
                news,
                ..chart("10:00", c, halts)
            };
            only(Kind::BreakingNews, find(&chart, &set, &[]))
        };
        let now = Some(t("9:50"));
        let c = news_run(5.25, 5000.0);
        let s = news(&c, now, &[]).unwrap();
        // Over the highest of the last half hour; the stop is under the last three candles.
        assert_eq!((s.mark.price, s.order.stop), (p("5.27"), p("5.06")));
        assert_eq!(
            s.off(t("10:00"), None, &set).unwrap().words,
            "Over $5.27 at 10:00, up 5% in 5 minutes"
        );
        assert!(news(&news_run(5.2499, 5000.0), now, &[]).is_none());
        assert!(news(&news_run(5.25, 4999.0), now, &[]).is_none());
        assert!(news(&c, None, &[]).is_none());
        assert!(news(&c, Some(t("9:30")), &[]).is_some());
        assert!(news(&c, Some(t("9:30") - 1), &[]).is_none());
        assert!(news(&c, Some(t("10:00") + 1), &[]).is_none());
        // Without ten candles before it nobody knows the usual minute, unless the caller does.
        assert!(news(&c[1..], now, &[]).is_none());
        let known = Chart {
            news: now,
            usual: Some(1000),
            ..chart("10:00", &c[8..], &[])
        };
        assert!(only(Kind::BreakingNews, find(&known, &set, &[])).is_some());
        // A halt starts the rise again, and its stop is not from before it.
        assert!(news(&c, now, &[t("9:57")]).is_none());
        let mut fast = c.clone();
        fast[13].c = candles("9:58 5.00 5.30 4.99 5.28 90000")[0].c;
        fast[14].c = candles("9:59 5.28 5.35 5.20 5.33 90000")[0].c;
        fast[12].c.low = p("4.50");
        let after = news(&fast, now, &[t("9:57") + 1]).unwrap();
        assert_eq!(after.order.stop, p("4.98"));
        // An older high counts for the level, for thirty minutes.
        let older = |clock: &str| {
            let mut c = c.clone();
            c.extend(candles(&format!("{clock} 5.00 5.60 5.00 5.00 1000")));
            c.extend(flat("9:20", 8, 5.0));
            c.extend(flat("9:31", 14, 5.0));
            news(&c, now, &[]).unwrap().mark.price
        };
        assert_eq!(older("9:30"), p("5.60"));
        assert_eq!(older("9:29"), p("5.27"));
    }

    #[test]
    fn my_style_needs_its_lines() {
        let text = "
            10:00 5.00 5.05 5.00 5.04 9000
            10:01 5.10 6.00 5.10 5.90 100
            10:02 5.90 5.92 5.60 5.70 100
            10:03 5.70 5.72 5.04 5.50 100
            10:04 5.50 5.80 5.48 5.75 100";
        let set = Settings::default();
        let fits = |text: &str, style: Option<Style>| {
            let c = candles(text);
            let chart = Chart {
                style,
                ..chart("10:05", &c, &[])
            };
            only(Kind::MyStyle, find(&chart, &set, &[]))
        };
        let line = |dip: &str, stop: Option<&str>| {
            Some(Style {
                dip: p(dip),
                stop: stop.map(p),
            })
        };
        assert!(fits(text, None).is_none());
        // 6.00 to 5.04 is 16%.
        assert!(fits(text, line("15.99", None)).is_none());
        let s = fits(text, line("16", None)).unwrap();
        assert_eq!((s.mark.price, s.order.stop), (p("5.75"), p("5.03")));
        assert_eq!(s.line(), None);
        assert_eq!(
            s.off(t("10:05"), None, &set).unwrap().words,
            "Turned up to $5.75 at 10:05, after a dip from $6.00 to $5.04"
        );
        let own = fits(text, line("16", Some("13"))).unwrap();
        assert_eq!(own.order.stop, p("5.00"));
        let off = own.off(t("10:05"), Some(p("4.60")), &set).unwrap();
        assert_eq!(off.order, own.order);
        assert!(fits(text, line("16", Some("100"))).is_none());
        // It closes at the high before it, not over it.
        assert!(fits(&text.replace("5.75", "5.72"), line("16", None)).is_none());
        // Back at the high it is no dip any more, whatever its own high.
        let back = |close: &str| text.replace("5.80 5.48 5.75", &format!("6.10 5.48 {close}"));
        assert!(fits(&back("5.99"), line("16", None)).is_some());
        assert!(fits(&back("6.00"), line("16", None)).is_none());
        // One close under VWAP.
        let deep = text.replace("5.04 5.50", "4.90 4.95");
        assert!(fits(&deep, line("50", None)).is_none());
        // The candle after the high has nothing before it to close over.
        let short = text.trim().lines().take(3).collect::<Vec<_>>().join("\n");
        assert!(fits(&short, line("50", None)).is_none());
        let over = short.replace("5.90 5.92 5.60 5.70", "5.90 6.10 5.60 6.05");
        assert!(fits(&over, line("50", None)).is_none());
    }

    #[test]
    fn once_gone_off_it_does_not_again() {
        let c = candles(PULLBACK);
        let set = Settings::default();
        let all = there("10:06", &c);
        let gone: Vec<Mark> = all.iter().map(|s| s.mark).collect();
        assert_eq!(find(&chart("10:06", &c, &[]), &set, &gone), []);
        // The same run with another candle and so another level.
        let mut more = c.clone();
        more[5] = candles("10:05 4.95 4.99 4.86 4.97 4000").remove(0);
        assert_eq!(find(&chart("10:06", &more, &[]), &set, &gone), []);
        // The same level of another run is still that level; of another setup it is not.
        let elsewhere = |kind, price| Mark {
            kind,
            since: 1,
            price,
        };
        let left = |m: Mark| kinds(&find(&chart("10:06", &c, &[]), &set, &[m]));
        let (pull, high) = (Kind::FirstPullback, Kind::HighBreak);
        assert_eq!(left(elsewhere(pull, p("5"))), [high]);
        assert_eq!(left(elsewhere(pull, p("5.01"))), [pull, high]);
        assert_eq!(left(elsewhere(high, p("5"))), [pull, high]);
        assert_eq!(left(elsewhere(high, p("5.12"))), [pull]);
        // Prices that read the same are one level.
        let hair = candles(&PULLBACK.replace("5.12", "5.1234"));
        let m = elsewhere(high, p("5.1201"));
        let all = find(&chart("10:06", &hair, &[]), &set, &[m]);
        assert_eq!(kinds(&all), [pull]);
        // A close is no level: the next dip may close at the same price.
        let c = dip_under(4.94);
        let m = elsewhere(Kind::BackOverVwap, p("5.02"));
        let all = find(&chart("9:44", &c, &[]), &set, &[m]);
        assert!(only(Kind::BackOverVwap, all).is_some());
    }

    #[test]
    fn a_flat_top_is_one_run_with_one_pullback() {
        let c = candles(
            "10:00 4.40 4.80 4.40 4.80 9000
             10:01 4.80 5.12 4.78 5.05 9000
             10:02 5.05 5.12 5.00 5.10 9000
             10:03 5.08 5.09 4.95 4.98 9000
             10:04 4.98 5.10 4.97 5.06 9000
             10:05 5.06 5.07 5.00 5.02 9000
             10:06 5.02 5.10 5.01 5.09 9000",
        );
        let all = replay(&chart("20:00", &c, &[]), &Settings::default());
        let pull = |(o, _): &&(Off, Facts)| o.mark.kind == Kind::FirstPullback;
        let words: Vec<_> = all.iter().filter(pull).map(|(o, _)| &o.words).collect();
        let once = "Over $5.09 at 10:04, after a dip from $5.12 to $4.95";
        assert_eq!(words, [once]);
    }

    #[test]
    fn a_first_look_past_the_level_waits() {
        let s = there("10:06", &candles(PULLBACK)).remove(0);
        let line = s.line().unwrap();
        let mut eye = Eye::new(Again::Start);
        let mut look = |seconds: i64, price: &str| {
            let at = t("10:06") + seconds * 1000;
            let l = Look {
                at,
                ask: Some(p(price) + ONE / 100),
                bid: Some(p(price)),
                last: Some(p(price)),
                last_ms: Some(at),
                src: "a",
                sure: true,
                halts_read: true,
                ..Look::default()
            };
            eye.crossed(&line, &l).is_some()
        };
        assert!(!look(1, "5.03"));
        assert!(!look(5, "5.04"));
        assert!(!look(9, "4.98"));
        assert!(!look(12, "5.01"));
        assert!(!look(14, "5.02"));
        assert!(look(15, "5.02"));
    }

    #[test]
    fn a_tick_changes_at_a_dollar() {
        let set = Settings::default();
        let o = |price: &str, low: &str| Order::new(p(price), under(p(low)), &set).unwrap();
        // A low of a dollar has its stop under the dollar.
        let at = o("1.05", "1.00");
        assert_eq!((at.stop, at.limit), (p("0.9999"), p("1.06")));
        assert_eq!(at.target, p("1.18"));
        // The level is under a dollar and its limit is over.
        let over = o("0.9950", "0.97");
        assert_eq!((over.stop, over.limit), (p("0.9699"), p("1.00")));
        assert_eq!(over.target, p("1.06"));
        let small = o("0.33", "0.3150");
        assert_eq!(small.stop, p("0.3149"));
        assert_eq!((small.limit, small.target), (p("0.3333"), p("0.3701")));
        // So cheap that 1% is less than a tick.
        let least = o("0.0050", "0.0049");
        assert_eq!((least.stop, least.limit), (p("0.0048"), p("0.0051")));
        assert!(least.target > least.limit);
        assert_eq!(Order::new(p("0.0002"), under(p("0.0001")), &set), None);
        assert_eq!(Order::new(p("5"), p("5"), &set), None);
        assert_eq!(Order::new(p("5"), -1, &set), None);
        // A price between two ticks: the stop is under it, and the words have the tick.
        assert_eq!(under(p("4.8134")), p("4.81"));
        assert_eq!(dollars(p("5.1234")), "$5.12");
    }

    #[test]
    fn a_pullback_at_33_cents() {
        let all = there(
            "10:04",
            &candles(
                "10:00 0.3000 0.3100 0.3000 0.3100 9000
                 10:01 0.3100 0.3400 0.3100 0.3390 9000
                 10:02 0.3390 0.3391 0.3301 0.3310 9000
                 10:03 0.3310 0.3333 0.3305 0.3330 9000",
            ),
        );
        let off = all[0].off(t("10:04"), None, &Settings::default()).unwrap();
        assert_eq!(off.order.stop, p("0.3300"));
        assert_eq!(off.order.limit, p("0.3366"));
        assert_eq!(off.order.target, p("0.3498"));
        assert_eq!(
            off.words,
            "Over $0.3333 at 10:04, after a dip from $0.34 to $0.3301"
        );
    }

    #[test]
    fn odd_candles_are_left_out() {
        let new = |o: f64, h: f64, l: f64, c: f64, volume: f64| {
            let c = Candle {
                open: o,
                high: h,
                low: l,
                close: c,
                volume,
            };
            Minute::new(t("10:00"), c)
        };
        assert!(new(5.0, 5.1, 4.9, 5.0, 100.0).is_some());
        for volume in [0.0, 0.4, -5.0, f64::NAN, f64::INFINITY, 1e300] {
            assert_eq!(new(5.0, 5.1, 4.9, 5.0, volume), None);
        }
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e300, 0.00001] {
            assert_eq!(new(bad, 5.1, 4.9, 5.0, 100.0), None);
            assert_eq!(new(5.0, bad, 4.9, 5.0, 100.0), None);
            assert_eq!(new(5.0, 5.1, bad, 5.0, 100.0), None);
            assert_eq!(new(5.0, 5.1, 4.9, bad, 100.0), None);
        }
        assert_eq!(new(5.0, 4.9, 5.1, 5.0, 100.0), None);
        assert_eq!(new(5.2, 5.1, 4.9, 5.0, 100.0), None);
        // Out of order, twice, before 4 AM, still running: the same setups.
        let c = candles(PULLBACK);
        let mut mixed = c.clone();
        mixed.reverse();
        let mut second = c[4];
        second.c.low = p("0.5");
        mixed.push(second);
        mixed.extend(candles(
            "3:59 9.00 9.50 9.00 9.00 9000\n10:06 5.00 9.00 5.00 9.00 1",
        ));
        assert_eq!(there("10:06", &mixed), there("10:06", &c));
        assert_eq!(there("10:06", &[]), []);
        assert_eq!(there("10:01", &c), []);
    }

    #[test]
    fn a_day_that_starts_late_or_never_moves() {
        // Its first trade is at 2 PM, and its high after it.
        let late = PULLBACK.replace("10:0", "14:0");
        let all = there("14:06", &candles(&late));
        assert_eq!(kinds(&all), [Kind::FirstPullback, Kind::HighBreak]);
        let set = Settings::default();
        let still = flat("9:30", 60, 0.33);
        let day = Chart {
            news: Some(t("9:30")),
            style: Some(Style {
                dip: p("99"),
                stop: None,
            }),
            ..chart("20:00", &still, &[])
        };
        assert!(replay(&day, &set).is_empty());
    }

    #[test]
    fn a_whole_day_again() {
        let set = Settings::default();
        let offs = |more: &str| {
            let c = candles(&format!("{PULLBACK}\n{more}"));
            let out = replay(&chart("20:00", &c, &[]), &set);
            out.into_iter()
                .map(|(o, f)| (o.mark.kind, o.words, o.order, f))
                .collect::<Vec<_>>()
        };
        let (pull, high) = (Kind::FirstPullback, Kind::HighBreak);
        // It touches the level only.
        assert_eq!(offs("10:06 4.97 5.00 4.95 4.99 8000").len(), 0);
        // Over it, after a lower low in the same candle.
        let up = offs("10:06 4.97 5.10 4.79 5.09 8000");
        assert_eq!((up.len(), up[0].0), (1, pull));
        assert_eq!(up[0].2.stop, p("4.78"));
        assert_eq!(up[0].3.day_high, Some(p("5.12")));
        // Red: it went over first, so that low came later.
        let red = offs("10:06 4.97 5.10 4.79 4.80 8000");
        assert_eq!(red[0].2.stop, p("4.80"));
        // A low that ends the pullback before it goes over.
        assert_eq!(offs("10:06 4.97 5.10 4.70 5.09 8000").len(), 0);
        // It opens past the limit, over both levels.
        let gap = offs("10:06 5.30 5.40 5.20 5.35 8000");
        assert_eq!(gap.iter().map(|o| o.0).collect::<Vec<_>>(), [pull, high]);
        assert_eq!((gap[0].2.price, gap[0].2.limit), (p("5.30"), p("5.35")));
        assert_eq!((gap[0].3.also, gap[1].3.also), (Some(high), Some(pull)));
        // It opens between the level and the limit: still counted from the level, and its low
        // came later.
        let past = offs("10:06 5.02 5.10 4.79 5.09 8000");
        assert_eq!((past[0].2.price, past[0].2.stop), (p("5"), p("4.80")));
        // Only after a hole.
        assert_eq!(offs("10:09 5.30 5.40 5.20 5.35 8000").len(), 0);
        // And never twice at one level.
        let twice = offs(
            "10:06 4.97 5.10 4.90 4.95 8000
             10:07 4.95 5.11 4.90 5.00 8000",
        );
        assert_eq!(twice.len(), 1);
    }

    #[test]
    fn what_a_setup_shows_was_known_when_it_went_off() {
        let set = Settings::default();
        let shows = |last: &str, next: &str| {
            let day = PULLBACK.replace("10:05 4.95 5.00 4.86 4.97 4000", last);
            let c = candles(&format!("{day}\n{next}"));
            let day = Chart {
                usual: Some(1000),
                style: Some(Style {
                    dip: p("17"),
                    stop: None,
                }),
                ..chart("20:00", &c, &[])
            };
            let all = replay(&day, &set).into_iter();
            all.map(|(o, f)| (o.mark.kind, f.volume.unwrap().now, f.also))
                .collect::<Vec<_>>()
        };
        let (pull, high, style) = (Kind::FirstPullback, Kind::HighBreak, Kind::MyStyle);
        // The minute that crosses the level is still running. It crosses $5.00 before $5.12.
        let last = "10:05 4.95 5.00 4.86 4.97 4000";
        let both = shows(last, "10:06 4.97 5.20 4.90 5.15 80000");
        assert_eq!(both, [(pull, 4000, None), (high, 4000, Some(pull))]);
        // One that goes off at a close does not know what the next minute crosses.
        let last = "10:05 4.95 5.05 4.86 5.03 3000";
        let close = shows(last, "10:06 5.03 5.20 5.00 5.15 80000");
        let want = [
            (pull, 4000, None),
            (high, 3000, Some(style)),
            (style, 3000, None),
        ];
        assert_eq!(close, want);
    }

    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % sides
        }

        fn day(&mut self) -> (Vec<Minute>, Vec<i64>) {
            let mut price = [3_300, 9_990, 50_000, 400_000][self.roll(4) as usize];
            let mut at = t("4:00") + self.roll(400) as i64 * MINUTE;
            let (mut c, mut halts) = (vec![], vec![]);
            for _ in 0..self.roll(80) {
                let step = |d: &mut Dice, most: i64| {
                    (d.roll(2 * most as u64 + 1) as i64 - most) * (price / 200).max(1)
                };
                let open = (price + step(self, 2)).max(1);
                let close = (open + step(self, 9)).max(1);
                let (high, low) = (open.max(close), open.min(close));
                let high = high + step(self, 3).max(0);
                let low = (low + step(self, 3).min(0)).max(1);
                let n = |v: i64| v as f64 / 10_000.0;
                let candle = Candle {
                    open: n(open),
                    high: n(high),
                    low: n(low),
                    close: n(close),
                    volume: self.roll(5) as f64
                        * [700.0, 50_000.0][usize::from(self.roll(12) == 0)],
                };
                c.extend(Minute::new(at, candle));
                price = close;
                if self.roll(20) == 0 {
                    halts.push(at + self.roll(60_000) as i64);
                    at += 5 * MINUTE;
                }
                at += MINUTE * [1, 1, 1, 1, 1, 1, 2, 3, 4, 5][self.roll(10) as usize];
            }
            (c, halts)
        }
    }

    #[test]
    fn what_comes_later_changes_nothing_before() {
        let set = Settings::default();
        let mut dice = Dice(88_172_645_463_325_252);
        let mut seen = std::collections::BTreeMap::new();
        for _ in 0..4000 {
            let (c, halts) = dice.day();
            let whole = Chart {
                news: Some(t("4:00") + dice.roll(400) as i64 * MINUTE),
                style: Some(Style {
                    dip: p("17"),
                    stop: None,
                }),
                ..chart("20:00", &c, &halts)
            };
            let all = replay(&whole, &set);
            let mut marks: Vec<Mark> = vec![];
            for (off, _) in &all {
                let o = off.order;
                assert!(0 < o.stop && o.stop < o.price, "{off:?}");
                assert!(o.price < o.limit && o.limit < o.target, "{off:?}");
                for v in [o.stop, o.limit, o.target] {
                    assert_eq!(v, tick(v), "{off:?}");
                }
                assert!(!marks.iter().any(|m| m.same(&off.mark)), "{off:?}");
                marks.push(off.mark);
                *seen.entry(off.mark.kind.name()).or_insert(0) += 1;
            }
            // The day cut short after any candle has gone the same way until then.
            let cut = dice.roll(c.len() as u64 + 1) as usize;
            let Some(last) = c[..cut].last() else {
                continue;
            };
            let end = last.at + MINUTE;
            let part = replay(
                &Chart {
                    at: end,
                    candles: &c[..cut],
                    ..whole
                },
                &set,
            );
            let until = |(o, _): &&(Off, Facts)| o.at < end || (o.at == end && !o.mark.kind.over());
            let known = |(o, f): &(Off, Facts)| (o.clone(), f.volume, f.day_high, f.also);
            let all: Vec<_> = all.iter().filter(until).map(known).collect();
            assert_eq!(part.iter().map(known).collect::<Vec<_>>(), all);
        }
        assert_eq!(seen.len(), 5, "{seen:?}");
        assert!(seen.values().all(|n| *n > 20), "{seen:?}");
    }

    /// Two books, 6 s apart, with so many dollars a side at 5.01 and 5.02.
    fn books(buy: i64, sell: i64) -> Vec<Book> {
        let book = |at| Book {
            at,
            bids: vec![(p("5.00"), buy)],
            asks: vec![(p("5.02"), sell)],
        };
        vec![book(t("10:06") - 8000), book(t("10:06") - 2000)]
    }

    fn tape(at_ask: i64, at_bid: i64) -> Tape {
        Tape {
            shares: 10_000,
            at_ask,
            at_bid,
            dollars: p("50000"),
        }
    }

    /// Nothing for it and nothing against it, with everything seen.
    fn quiet() -> Facts {
        Facts {
            at: t("10:06"),
            books: books(300, 300),
            tape: Some(tape(5000, 5000)),
            volume: Some(Volume {
                now: 1000,
                usual: 1000,
            }),
            market: Some(Market {
                last: p("500"),
                vwap: p("500"),
            }),
            news: Some(vec![]),
            splits: Some(vec![]),
            day_high: Some(p("5.00")),
            close_before: Some(p("4.50")),
            quote: Some(Quote {
                bid: p("4.99"),
                ask: p("5.00"),
            }),
            halt_line: Some(p("6.00")),
            style: None,
            also: None,
            record: None,
            halts_read: true,
            halted: None,
        }
    }

    fn order() -> Order {
        Order::new(p("5"), p("4.80"), &Settings::default()).unwrap()
    }

    fn weighed(f: &Facts, full: i64) -> Weighed {
        let set = Settings::default();
        weigh(Kind::FirstPullback, &order(), &DAY, f, full, &set)
    }

    /// The points of the one reason that `change` brings, its words, and whether it is a red flag.
    fn reason(change: impl FnOnce(&mut Facts)) -> Option<(i64, String, bool)> {
        let mut f = quiet();
        change(&mut f);
        let w = weighed(&f, 100);
        let all: Vec<Reason> = w.pros.iter().chain(&w.cons).cloned().collect();
        assert!(all.len() < 2, "{all:?}");
        assert_eq!(w.points, 4 + all.iter().map(|r| r.points).sum::<i64>());
        let one = all.into_iter().next();
        one.map(|r| (r.points, r.words, r.red_flag))
    }

    fn says(points: i64, words: &str) -> Option<(i64, String, bool)> {
        Some((points, words.to_string(), false))
    }

    fn flags(points: i64, words: &str) -> Option<(i64, String, bool)> {
        Some((points, words.to_string(), true))
    }

    #[test]
    fn nothing_seen_counts_nothing_and_is_said() {
        let w = weighed(&quiet(), 100);
        assert_eq!((w.points, w.strength), (4, Some(Strength::Fair)));
        assert_eq!((w.shares, w.share), (50, p("50")));
        assert!(w.pros.is_empty() && w.cons.is_empty() && w.unseen.is_empty());
        let w = weighed(&Facts::default(), 100);
        assert_eq!((w.points, w.strength), (4, Some(Strength::Fair)));
        assert_eq!(
            w.unseen,
            [
                "Tape not seen",
                "Level 2 not seen",
                "Volume not seen",
                "Market not seen",
                "News not seen",
                "Reverse splits not seen",
                "Day's high not seen",
                "Yesterday's close not seen",
                "Spread not seen",
                "Halt line not seen",
                "Halts not read",
            ]
        );
    }

    #[test]
    fn the_tape() {
        let with = |ask, bid| reason(|f| f.tape = Some(tape(ask, bid)));
        assert_eq!(with(6000, 4000), says(1, "60% bought at the ask"));
        assert_eq!(with(5999, 4000), None);
        assert_eq!(with(4000, 6000), says(-1, "60% sold at the bid"));
        assert_eq!(with(4000, 5999), None);
        // 4 of 5 for $25,000: it takes the place of the 60%.
        let heavy = |at_bid, dollars| {
            reason(|f| {
                f.tape = Some(Tape {
                    shares: 25_000,
                    at_ask: 0,
                    at_bid,
                    dollars: p(dollars),
                });
            })
        };
        let words = "20,000 of 25,000 shares sold at the bid";
        assert_eq!(heavy(20_000, "25000"), flags(-2, words));
        assert_eq!(heavy(19_999, "25000"), says(-1, "79% sold at the bid"));
        assert_eq!(heavy(20_000, "24999.99"), says(-1, "80% sold at the bid"));
        let none = |f: &mut Facts| f.tape.as_mut().unwrap().shares = 0;
        assert_eq!(reason(none), flags(-2, "No trade for 60 seconds"));
        // Numbers that cannot be.
        assert_eq!(with(-5, i64::MAX).unwrap().0, -2);
        assert_eq!(with(i64::MAX, i64::MIN), says(1, "100% bought at the ask"));
    }

    #[test]
    fn level_2_in_two_books() {
        let with = |b: Vec<Book>| reason(|f| f.books = b);
        // Dollars at 5.00 and 5.02.
        let more = says(1, "$10,040 waiting to buy, $5,020 to sell");
        let mut b = books(2008, 1000);
        b.iter_mut().for_each(|b| b.bids[0].0 = p("5"));
        assert_eq!(with(b.clone()), more);
        b[0].bids[0].1 = 2007;
        assert_eq!(with(b.clone()), None);
        b[0].bids[0].1 = 2008;
        b[1].bids[0].1 = 2007;
        assert_eq!(with(b), None);
        let less = says(-1, "$1,000 waiting to buy, $5,020 to sell");
        assert_eq!(with(books(200, 1000)), less);
        // Nobody buys at all; a book with no ask says nothing for it.
        let mut none = books(300, 300);
        none.iter_mut().for_each(|b| b.bids.clear());
        let w = weighed(
            &Facts {
                books: none,
                ..quiet()
            },
            100,
        );
        assert_eq!(w.points, 4 - 1 - 2);
        let mut none = books(300, 300);
        none.iter_mut().for_each(|b| b.asks.clear());
        assert_eq!(with(none), None);
        // Only up to 2% away.
        let mut far = books(300, 300);
        far.iter_mut().for_each(|b| b.asks.push((p("5.1205"), 900)));
        assert_eq!(with(far.clone()), None);
        far.iter_mut().for_each(|b| b.asks[1].0 = p("5.12"));
        assert_eq!(with(far).map(|r| r.0), Some(-1));
        // One book, two too close together, two too far apart, and an old one: not seen.
        let at = |older: i64, newer: i64| {
            let mut b = books(1000, 100);
            (b[0].at, b[1].at) = (t("10:06") - older, t("10:06") - newer);
            let w = weighed(
                &Facts {
                    books: b,
                    ..quiet()
                },
                100,
            );
            w.unseen.contains(&"Level 2 not seen")
        };
        assert!(!at(5000, 0) && at(4999, 0));
        assert!(!at(10_000, 5000) && at(10_001, 5001));
        assert!(!at(60_000, 0) && at(60_001, 0));
        assert!(at(2000, -1));
        let one = Facts {
            books: books(300, 300)[1..].to_vec(),
            ..quiet()
        };
        assert_eq!(weighed(&one, 100).unseen, ["Level 2 not seen"]);
        let mut empty = quiet();
        empty.books.iter_mut().for_each(|b| {
            b.bids.clear();
            b.asks.clear();
        });
        let w = weighed(&empty, 100);
        assert_eq!((w.points, w.unseen), (4, vec!["Level 2 not seen"]));
    }

    #[test]
    fn a_sell_wall() {
        let book = |at: i64, wall: (&str, i64)| {
            let level = |i: i64, from: &str, by: i128| {
                (
                    p(from) + i128::from(i) * by,
                    if i % 2 == 0 { 900 } else { 1100 },
                )
            };
            let mut asks: Vec<_> = (0..5).map(|i| level(i, "5.02", ONE / 100)).collect();
            asks.push((p(wall.0), wall.1));
            Book {
                at: t("10:06") - at,
                bids: (0..40).map(|i| level(i, "5.00", -ONE / 500)).collect(),
                asks,
            }
        };
        let wall = |then: (&str, i64), now: (&str, i64)| {
            let books = vec![book(8000, then), book(2000, now)];
            let w = weighed(&Facts { books, ..quiet() }, 100);
            let wall = w.red_flags().next().cloned();
            wall.map(|r| (r.points, r.words))
        };
        let same = |price, n| wall((price, n), (price, n));
        let words = "Sell wall 24,000 at $5.10".to_string();
        assert_eq!(same("5.10", 24_000), Some((-2, words)));
        // $25,000: 4,902 shares at 5.10 are 25,000.20.
        assert!(same("5.10", 4902).is_some() && same("5.10", 4901).is_none());
        // Up to 2% over the best ask, 5.1204.
        assert!(same("5.12", 24_000).is_some() && same("5.13", 24_000).is_none());
        // In both books, at the same price.
        assert!(wall(("5.10", 900), ("5.10", 24_000)).is_none());
        assert!(wall(("5.10", 24_000), ("5.10", 900)).is_none());
        assert!(wall(("5.11", 24_000), ("5.10", 24_000)).is_none());
        // 4 times the usual: at $0.50 5,000 shares are no wall, and where 10,000 are usual at
        // $5 30,000 are not one either.
        let usual = |n: i64| {
            let mut b = [book(8000, ("5.10", n)), book(2000, ("5.10", n))];
            for b in &mut b {
                b.bids.iter_mut().for_each(|l| l.1 = 10_000);
                b.asks.iter_mut().take(5).for_each(|l| l.1 = 10_000);
            }
            let f = Facts {
                books: b.to_vec(),
                ..quiet()
            };
            weighed(&f, 100).red_flags().count()
        };
        assert_eq!((usual(39_999), usual(40_000)), (0, 1));
        // The usual is that of the other asks: what is bid neither makes a wall nor hides one.
        let mut b = vec![book(8000, ("5.10", 9000)), book(2000, ("5.10", 9000))];
        for b in &mut b {
            b.bids.iter_mut().for_each(|l| l.1 = 10_000);
        }
        let f = Facts {
            books: b,
            ..quiet()
        };
        assert_eq!(weighed(&f, 100).red_flags().count(), 1);
        // One price told in parts is one price.
        let mut b = vec![book(8000, ("5.10", 3000)), book(2000, ("5.10", 3000))];
        b.iter_mut().for_each(|b| b.asks.push((p("5.10"), 3000)));
        let f = Facts {
            books: b,
            ..quiet()
        };
        let w = weighed(&f, 100);
        assert_eq!(
            w.red_flags().next().unwrap().words,
            "Sell wall 6,000 at $5.10"
        );
    }

    #[test]
    fn volume_market_and_news() {
        let volume = |now| reason(|f| f.volume = Some(Volume { now, usual: 1000 }));
        assert_eq!(volume(3000), says(1, "Volume 3 times the usual"));
        assert_eq!(volume(3450), says(1, "Volume 3.45 times the usual"));
        assert_eq!((volume(2999), volume(1000)), (None, None));
        assert_eq!(volume(999), says(-1, "Volume under the usual"));
        let zero = Facts {
            volume: Some(Volume { now: 5, usual: 0 }),
            ..quiet()
        };
        assert_eq!(weighed(&zero, 100).unseen, ["Volume not seen"]);

        let market = |last: &str| {
            reason(|f| {
                f.market = Some(Market {
                    last: p(last),
                    vwap: p("500"),
                });
            })
        };
        assert_eq!(market("500.01"), says(1, "The market is up"));
        assert_eq!(market("499.99"), says(-1, "The market is down"));
        assert_eq!(market("500"), None);

        let news = |n: &[News]| reason(|f| f.news = Some(n.to_vec()));
        assert_eq!(news(&[News::Results]), says(1, "Results today"));
        assert_eq!(news(&[News::Approval]), says(1, "Approval today"));
        let two = news(&[News::Other, News::Merger, News::Contract]);
        assert_eq!(two, says(1, "Merger today"));
        assert_eq!(news(&[News::Other]), None);
        assert_eq!(news(&[News::Offering]), flags(0, "Offering today"));
        // Breaking news has used it already.
        let f = Facts {
            news: Some(vec![News::Contract]),
            ..quiet()
        };
        let set = Settings::default();
        let w = weigh(Kind::BreakingNews, &order(), &DAY, &f, 100, &set);
        assert_eq!((w.points, w.pros.len()), (4, 0));
    }

    #[test]
    fn splits_room_and_spread() {
        let split = |d: u32| {
            let d = NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
            reason(|f| f.splits = Some(vec![d]))
        };
        assert_eq!(split(22), flags(-2, "Reverse split, Dec 22"));
        assert_eq!(split(17), flags(-2, "Reverse split, Dec 17"));
        assert_eq!((split(16), split(23)), (None, None));

        // The stop is 0.25 under the limit of 5.05.
        let high = |h: &str| reason(|f| f.day_high = Some(p(h)));
        assert_eq!(high("5.2999"), says(-1, "Day's high $5.29 is close"));
        assert_eq!(high("5.30"), None);
        assert_eq!(high("5.01"), says(-1, "Day's high $5.01 is close"));
        assert_eq!((high("5"), high("4.90")), (None, None));

        let before = |c: &str| reason(|f| f.close_before = Some(p(c)));
        assert_eq!(before("3.33"), says(-1, "Already up 50%"));
        assert_eq!(before("3.3334"), None);
        assert_eq!(before("0.0001"), says(-1, "Already up 4999900%"));

        let spread = |at: &str, bid: &str, ask: &str| {
            reason(|f| {
                f.at = t(at);
                f.books = books(300, 300);
                f.books.iter_mut().for_each(|b| b.at += f.at - t("10:06"));
                f.quote = Some(Quote {
                    bid: p(bid),
                    ask: p(ask),
                });
            })
        };
        // 1% in market hours, 2% outside, twice that under $2.
        assert_eq!(spread("10:06", "4.975", "5.025"), None);
        assert_eq!(spread("10:06", "4.97", "5.03"), flags(-2, "Spread 1.2%"));
        assert_eq!(spread("9:29", "4.95", "5.05"), None);
        assert_eq!(spread("9:30", "4.95", "5.05"), flags(-2, "Spread 2%"));
        assert_eq!(spread("15:59", "4.95", "5.05"), flags(-2, "Spread 2%"));
        assert_eq!(spread("16:00", "4.95", "5.05"), None);
        assert_eq!(spread("16:00", "4.94", "5.06"), flags(-2, "Spread 2.4%"));
        assert_eq!(spread("10:06", "0.99", "1.01"), None);
        assert_eq!(spread("10:06", "0.98", "1.02"), flags(-2, "Spread 4%"));
        assert_eq!(spread("9:00", "0.98", "1.02"), None);
        assert_eq!(spread("9:00", "0.32", "0.34"), flags(-2, "Spread 6.06%"));
        // At $2 it is not cheap any more.
        assert_eq!(spread("10:06", "1.985", "2.015"), flags(-2, "Spread 1.5%"));
        // Crossed for a moment.
        assert_eq!(spread("10:06", "5.02", "5.00"), None);
    }

    #[test]
    fn a_thin_book_a_halt_line_and_a_halt() {
        let mut f = quiet();
        // Fair is half of the full size: 300 bid are enough for 300 of 600 shares.
        assert!(weighed(&f, 600).cons.is_empty());
        let w = weighed(&f, 800);
        let words = "Only 300 shares bid, your order would be 400";
        assert_eq!((w.points, w.cons[0].words.as_str()), (2, words));
        assert!(w.cons[0].red_flag);
        // One mark, also when nobody trades either.
        f.tape.as_mut().unwrap().shares = 0;
        assert_eq!(weighed(&f, 800).points, 2);
        // It adds to a wide spread.
        f.quote = Some(Quote {
            bid: p("4.90"),
            ask: p("5.10"),
        });
        let w = weighed(&f, 800);
        assert_eq!((w.points, w.strength), (0, Some(Strength::Held)));
        assert_eq!((w.shares, w.red_flags().count()), (0, 2));

        let line = |l: &str| reason(|f| f.halt_line = Some(p(l)));
        assert_eq!(line("5.0499"), flags(-2, "Up halt line $5.04 is close"));
        assert_eq!(line("5.05"), None);

        let halted = Facts {
            halted: Some((t("10:14"), "volatility pause".into())),
            ..quiet()
        };
        let w = weighed(&halted, 100);
        assert_eq!((w.strength, w.shares, w.share), (None, 0, 0));
        let flag = w.red_flags().next().unwrap();
        assert_eq!(flag.words, "Halted 10:14, volatility pause");
        assert_eq!(clock(&DAY, t("13:05")), "1:05");
    }

    #[test]
    fn style_a_second_setup_and_the_record() {
        let fit = |s: Fit| reason(|f| f.style = Some(s));
        assert_eq!(fit(Fit::Fits), says(1, "Fits how you trade"));
        let not = fit(Fit::Not("under VWAP".into()));
        assert_eq!(not, says(-1, "Not your usual: under VWAP"));
        let partly = fit(Fit::Partly("news".into()));
        assert_eq!(partly, says(0, "Fits what I could read. Not read: news"));
        let set = Settings::default();
        let f = Facts {
            style: Some(Fit::Fits),
            ..quiet()
        };
        assert_eq!(
            weigh(Kind::MyStyle, &order(), &DAY, &f, 100, &set).points,
            4
        );

        let also = |k| reason(|f| f.also = Some(k));
        assert_eq!(also(Kind::BackOverVwap), says(1, "Also back over VWAP"));
        assert_eq!(also(Kind::FirstPullback), None);

        let record = |offers, average: i128, said_yes| {
            reason(|f| {
                f.record = Some(Record {
                    offers,
                    average: average * ONE / 100,
                    spread: 3 * ONE / 2,
                    said_yes,
                });
            })
        };
        // The plan's: 20 of +0.7 would do, 20 of +0.2 would not, 200 would hardly not.
        let good = says(1, "First pullback: +0.7 of its risk, 20 offers");
        assert_eq!(record(20, 70, true), good);
        assert_eq!(record(20, 20, true), None);
        assert_eq!(record(230, 20, true).map(|r| r.0), Some(1));
        assert_eq!(record(19, 70, true), None);
        assert_eq!(record(20, 70, false), None);
        let bad = says(-1, "First pullback: -0.7 of its risk, 20 offers");
        assert_eq!(record(20, -70, true), bad);
        // Exactly two standard errors, and those of 20: 0.6708.
        assert_eq!(record(36, 50, true), None);
        assert_eq!(
            (record(20, 67, true), record(20, 68, true).is_some()),
            (None, true)
        );
    }

    #[test]
    fn the_edges_of_the_strengths() {
        let set = Settings::default();
        let of = |points| Strength::of(points, &set);
        use Strength::{Fair, Good, Held, Strong, Weak};
        assert_eq!([-9, 0, 1, 2].map(of), [Held, Held, Weak, Weak]);
        assert_eq!([3, 4, 5, 6].map(of), [Fair, Fair, Good, Good]);
        assert_eq!([7, 99].map(of), [Strong, Strong]);
        let size = |n| [Held, Weak, Fair, Good, Strong].map(|s| s.size(n, &set));
        assert_eq!(size(80), [0, 20, 40, 60, 80]);
        assert_eq!(size(55), [0, 13, 27, 41, 55]);
        assert_eq!(size(3), [0, 1, 1, 2, 3]);
        assert_eq!(size(1), [0, 1, 1, 1, 1]);
        assert_eq!((size(0), size(-5)), ([0; 5], [0; 5]));
        assert_eq!(size(i64::MAX)[4], i64::MAX);
    }

    /// Everything speaks for it.
    fn best() -> Facts {
        Facts {
            books: books(3000, 300),
            tape: Some(tape(9000, 1000)),
            volume: Some(Volume {
                now: 9000,
                usual: 1000,
            }),
            market: Some(Market {
                last: p("501"),
                vwap: p("500"),
            }),
            news: Some(vec![News::Contract]),
            style: Some(Fit::Fits),
            also: Some(Kind::HighBreak),
            record: Some(Record {
                offers: 100,
                average: ONE,
                spread: ONE,
                said_yes: true,
            }),
            ..quiet()
        }
    }

    #[test]
    fn never_over_the_full_size_and_never_past_what_was_seen() {
        let w = weighed(&best(), 80);
        assert_eq!((w.points, w.pros.len()), (12, 8));
        assert_eq!((w.strength, w.shares), (Some(Strength::Strong), 80));
        assert_eq!(weighed(&best(), 1).shares, 1);
        assert_eq!(weighed(&best(), 0).shares, 0);
        // Without the tape or without Level 2 it is Good at the most.
        for blind in [true, false] {
            let mut f = best();
            if blind {
                f.tape = None;
            } else {
                f.books.clear();
            }
            let w = weighed(&f, 80);
            assert_eq!((w.points, w.unseen.len()), (11, 1));
            assert_eq!((w.strength, w.shares), (Some(Strength::Good), 60));
        }
        // An offering is Weak at the most, and no better for being weak already.
        let mut f = best();
        f.news = Some(vec![News::Contract, News::Offering]);
        let w = weighed(&f, 80);
        assert_eq!((w.strength, w.shares), (Some(Strength::Weak), 20));
        let mut f = quiet();
        f.news = Some(vec![News::Offering]);
        f.quote = Some(Quote {
            bid: p("4.90"),
            ask: p("5.10"),
        });
        f.halt_line = Some(p("5.01"));
        assert_eq!(weighed(&f, 80).strength, Some(Strength::Held));
    }

    #[test]
    fn settings_are_saved_and_changed_one_by_one() {
        let mut set = Settings::default();
        set.set("run_pct", "12.5").unwrap();
        set.set("tape_for", "0").unwrap();
        let text = serde_json::to_string(&set).unwrap();
        assert!(text.contains(r#""run_pct":"12.50""#), "{text}");
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), set);
        // Every one of them, at the plan's number, is inside its own bounds.
        let plan = Settings::default();
        for (name, v) in Value::from(plan.clone()).as_object().unwrap() {
            let mut s = plan.clone();
            s.set(name, v.as_str().unwrap()).unwrap();
            assert_eq!(s, plan);
            for bad in ["", "-1000", "x", "1e9", "99999999999999999999", "NaN"] {
                assert!(s.set(name, bad).is_err(), "{name} {bad}");
            }
        }
        assert_eq!(
            set.set("run_pct", "0").unwrap_err(),
            "run_pct goes from 1 to 1000"
        );
        let unknown = set.set("nothing", "1").unwrap_err();
        assert_eq!(unknown, "There is no setting nothing");
        assert!(set.set("good_from", "7").is_err());
        assert!(set.set("weak_pct", "51").is_err());
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), set);
        // Part of it, numbers without quotes, and nonsense.
        let read = |t: &str| serde_json::from_str::<Settings>(t).unwrap();
        for empty in ["{}", "null", "[]", "5", r#"{"run_pct":-3,"old":"1"}"#] {
            assert_eq!(read(empty), plan, "{empty}");
        }
        assert_eq!(read(r#"{"run_pct":"0","keep_pct":40}"#).keep_pct, p("40"));
        // The four edges moved together, and out of order.
        let up = r#"{"strong_from":10,"good_from":9,"fair_from":8,"weak_from":7}"#;
        assert_eq!(read(up).weak_from, 7);
        assert_eq!(read(r#"{"weak_from":7}"#), plan);
    }

    #[test]
    fn any_setting_at_its_edge_still_counts() {
        let names: Vec<String> = Value::from(Settings::default())
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        let mut dice = Dice(1234567);
        for name in names {
            let told = Settings::default().set(&name, "").unwrap_err();
            let (_, bounds) = told.split_once(" from ").unwrap();
            let (least, most) = bounds.split_once(" to ").unwrap();
            for v in [least, most] {
                let mut set = Settings::default();
                // Refused where it would put the strengths out of order.
                let _ = set.set(&name, v);
                for _ in 0..40 {
                    let (c, halts) = dice.day();
                    let day = Chart {
                        news: Some(t("4:00")),
                        style: Some(Style {
                            dip: p("17"),
                            stop: Some(p("13")),
                        }),
                        ..chart("20:00", &c, &halts)
                    };
                    for (off, mut f) in replay(&day, &set) {
                        f.books = best().books;
                        f.tape = best().tape;
                        let w = weigh(off.mark.kind, &off.order, &DAY, &f, 7, &set);
                        assert!((0..=7).contains(&w.shares));
                        let o = off.order;
                        assert!(o.stop < o.price && o.price < o.limit && o.limit < o.target);
                    }
                }
            }
        }
    }
}
