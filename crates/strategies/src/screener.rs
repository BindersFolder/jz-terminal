use std::collections::BTreeMap;

use anyhow::Result;
use serde_json::json;

use crate::indicators::sma_last;
use crate::rules::{Params, param};
use crate::{MarketView, Strategy, Targets};

pub const FAMILY: &str = "SCREENER-DIP";

pub fn defaults() -> Params {
    [
        ("dip", 0.08),
        ("avg_days", 20.0),
        ("line_days", 200.0),
        ("trend_days", 60.0),
        ("hold_days", 10.0),
        ("parts", 3.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

#[derive(Debug, Clone)]
pub struct Screener {
    pub stocks: Vec<String>,
    pub dip: f64,
    pub avg_days: usize,
    pub line_days: usize,
    pub trend_days: usize,
    pub hold_days: usize,
    pub parts: usize,
    held: BTreeMap<String, usize>,
}

impl Screener {
    pub fn from_params(stocks: Vec<String>, p: &Params) -> Result<Self> {
        Ok(Self {
            stocks,
            dip: param(p, "dip")?,
            avg_days: param(p, "avg_days")?.round() as usize,
            line_days: param(p, "line_days")?.round() as usize,
            trend_days: param(p, "trend_days")?.round() as usize,
            hold_days: param(p, "hold_days")?.round() as usize,
            parts: param(p, "parts")?.round() as usize,
            held: BTreeMap::new(),
        })
    }

    fn passes(&self, view: &MarketView, t: &str) -> Option<f64> {
        let bars = view.series(t);
        let start = bars.iter().position(|b| b.close.is_finite())?;
        let c: Vec<f64> = bars[start..].iter().map(|b| b.close).collect();
        let close = *c.last()?;
        let line = sma_last(&c, self.line_days)?;
        let avg = sma_last(&c, self.avg_days)?;
        let back = *c.get(c.len().checked_sub(1 + self.trend_days)?)?;
        let under = 1.0 - close / avg;
        (under >= self.dip && close > line && close > back).then_some(under)
    }
}

impl Strategy for Screener {
    fn name(&self) -> &str {
        "screener_dip"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": FAMILY, "stocks": self.stocks, "dip": self.dip, "avg_days": self.avg_days,
               "line_days": self.line_days, "trend_days": self.trend_days, "hold_days": self.hold_days,
               "parts": self.parts})
    }
    fn tickers(&self) -> Vec<String> {
        self.stocks.clone()
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        for n in self.held.values_mut() {
            *n += 1;
        }
        let hold = self.hold_days;
        self.held.retain(|_, n| *n < hold);
        let free = self.parts.saturating_sub(self.held.len());
        if free > 0 {
            let mut pass: Vec<(f64, &String)> = self
                .stocks
                .iter()
                .filter(|t| !self.held.contains_key(*t))
                .filter_map(|t| self.passes(view, t).map(|u| (u, t)))
                .collect();
            pass.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
            let new: Vec<String> = pass
                .into_iter()
                .take(free)
                .map(|(_, t)| t.clone())
                .collect();
            for t in new {
                self.held.insert(t, 0);
            }
        }
        let w = 1.0 / self.parts as f64;
        self.held.keys().map(|t| (t.clone(), w)).collect()
    }
    fn source(&self) -> &'static str {
        include_str!("screener.rs")
    }
}
