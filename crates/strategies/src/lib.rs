pub mod account;
pub mod ai_layer;
pub mod candles;
pub mod chart_indicators;
pub mod filter;
pub mod hosted;
pub mod ideas;
pub mod indicators;
pub mod money;
pub mod rules;
pub mod screener;
pub mod setups;
pub mod sleeves;
pub mod trend;
pub mod typed;

pub const INDICATORS_SOURCE: &str = include_str!("indicators.rs");

use std::collections::BTreeMap;

use chrono::NaiveDate;
use station_core::{Bar, version_id};

#[derive(Debug, Clone, Copy)]
pub struct MarketView<'a> {
    dates: &'a [NaiveDate],
    bars: &'a BTreeMap<String, Vec<Bar>>,
    len: usize,
}

impl<'a> MarketView<'a> {
    pub fn new(dates: &'a [NaiveDate], bars: &'a BTreeMap<String, Vec<Bar>>, len: usize) -> Self {
        assert!(len >= 1 && len <= dates.len());
        assert!(bars.values().all(|b| b.len() >= len));
        Self { dates, bars, len }
    }

    pub fn date(&self) -> NaiveDate {
        self.dates[self.len - 1]
    }

    pub fn dates(&self) -> &'a [NaiveDate] {
        &self.dates[..self.len]
    }

    pub fn bars(&self, ticker: &str) -> Option<&'a [Bar]> {
        self.bars.get(ticker).map(|b| &b[..self.len])
    }

    pub fn series(&self, ticker: &str) -> &'a [Bar] {
        self.bars(ticker)
            .unwrap_or_else(|| panic!("{ticker} is not one of this strategy's tickers"))
    }

    pub fn index(&self) -> usize {
        self.len - 1
    }
}

pub type Targets = BTreeMap<String, f64>;

pub trait Strategy {
    fn name(&self) -> &str;

    fn settings(&self) -> serde_json::Value;

    fn tickers(&self) -> Vec<String>;

    fn targets(&mut self, view: &MarketView) -> Targets;

    fn stop(&self, _ticker: &str) -> Option<f64> {
        None
    }

    fn source(&self) -> &'static str {
        ""
    }

    fn version_id(&self) -> String {
        version_id(&self.settings())
    }
}
