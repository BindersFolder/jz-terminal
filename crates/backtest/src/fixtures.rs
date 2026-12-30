use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde_json::json;
use station_core::{Bar, WindowDates};
use strategies::{MarketView, Strategy, Targets};

use crate::engine::Market;

/// SplitMix64: a small seeded generator, so made-up data never changes with a
/// library version.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() % (hi - lo + 1) as u64) as usize
    }

    pub fn normal(&mut self) -> f64 {
        let u1 = 1.0 - self.uniform();
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

pub fn hash01(seed: u64, i: u64) -> f64 {
    Rng::new(seed ^ i.wrapping_mul(0xD1B5_4A32_D192_ED03)).uniform()
}

pub fn dates(n: usize) -> Vec<NaiveDate> {
    let d0 = NaiveDate::from_ymd_opt(1900, 1, 1).expect("valid date");
    (0..n)
        .map(|i| d0 + chrono::Duration::days(i as i64))
        .collect()
}

pub fn bars(dates: &[NaiveDate], opens: &[f64], closes: &[f64]) -> Vec<Bar> {
    dates
        .iter()
        .zip(opens.iter().zip(closes))
        .map(|(d, (o, c))| Bar {
            date: *d,
            open: *o,
            high: o.max(*c),
            low: o.min(*c),
            close: *c,
            volume: 0.0,
        })
        .collect()
}

pub fn driftless_bars(seed: u64, n: usize, start: f64) -> Vec<Bar> {
    let mut rng = Rng::new(seed);
    let (mut opens, mut closes) = (Vec::with_capacity(n), Vec::with_capacity(n));
    let mut prev = start;
    for _ in 0..n {
        let o = prev * (1.0 + 0.003 * rng.normal());
        let c = o * (1.0 + 0.005 * rng.normal());
        opens.push(o);
        closes.push(c);
        prev = c;
    }
    bars(&dates(n), &opens, &closes)
}

pub fn one_ticker_market(ticker: &str, bars: Vec<Bar>, first: usize) -> Market {
    let dates: Vec<NaiveDate> = bars.iter().map(|b| b.date).collect();
    let window = WindowDates {
        start: dates[first],
        end: *dates.last().expect("bars"),
    };
    let mut map = BTreeMap::new();
    map.insert(ticker.to_string(), bars);
    Market::new(window, dates, map).expect("lined up")
}

fn one(ticker: &str, w: f64) -> Targets {
    let mut t = Targets::new();
    if w > 0.0 {
        t.insert(ticker.to_string(), w);
    }
    t
}

pub struct BuyAndHold {
    pub ticker: String,
}

impl Strategy for BuyAndHold {
    fn name(&self) -> &str {
        "check_buy_and_hold"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": self.name(), "ticker": self.ticker})
    }
    fn tickers(&self) -> Vec<String> {
        vec![self.ticker.clone()]
    }
    fn targets(&mut self, _view: &MarketView) -> Targets {
        one(&self.ticker, 1.0)
    }
}

pub struct Schedule {
    pub ticker: String,
    pub on: BTreeSet<NaiveDate>,
}

impl Strategy for Schedule {
    fn name(&self) -> &str {
        "check_schedule"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": self.name(), "ticker": self.ticker, "on": self.on})
    }
    fn tickers(&self) -> Vec<String> {
        vec![self.ticker.clone()]
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        one(
            &self.ticker,
            if self.on.contains(&view.date()) {
                1.0
            } else {
                0.0
            },
        )
    }
}

pub struct RandomEntry {
    pub ticker: String,
    pub seed: u64,
    pub p: f64,
    pub hold: usize,
}

impl Strategy for RandomEntry {
    fn name(&self) -> &str {
        "check_random_entry"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": self.name(), "ticker": self.ticker, "seed": self.seed, "p": self.p, "hold": self.hold})
    }
    fn tickers(&self) -> Vec<String> {
        vec![self.ticker.clone()]
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        let i = view.index();
        let block = i / (self.hold + 1);
        let taken = hash01(self.seed, block as u64) < self.p;
        one(
            &self.ticker,
            if taken && i % (self.hold + 1) < self.hold {
                1.0
            } else {
                0.0
            },
        )
    }
}

pub struct StopSchedule {
    pub ticker: String,
    pub on: BTreeSet<NaiveDate>,
    pub stop: f64,
}

impl Strategy for StopSchedule {
    fn name(&self) -> &str {
        "check_stop_schedule"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": self.name(), "ticker": self.ticker, "on": self.on, "stop": self.stop})
    }
    fn tickers(&self) -> Vec<String> {
        vec![self.ticker.clone()]
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        one(
            &self.ticker,
            if self.on.contains(&view.date()) {
                1.0
            } else {
                0.0
            },
        )
    }
    fn stop(&self, _ticker: &str) -> Option<f64> {
        Some(self.stop)
    }
}
