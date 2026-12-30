use serde_json::json;

use crate::indicators::{is_highest, is_lowest, rsi, sma};
use crate::rules::{Params, param};
use crate::{MarketView, Strategy, Targets};

fn closes(view: &MarketView, ticker: &str) -> Vec<f64> {
    view.series(ticker).iter().map(|b| b.close).collect()
}

fn last<T: Copy>(v: &[Option<T>]) -> Option<T> {
    v.last().copied().flatten()
}

fn hold(ticker: &str, on: bool) -> Targets {
    let mut t = Targets::new();
    if on {
        t.insert(ticker.to_string(), 1.0);
    }
    t
}

#[derive(Debug, Clone)]
pub struct DipBuy {
    pub ticker: String,
    pub rsi_below: f64,
    pub exit_above_avg_days: usize,
    pub max_days: usize,
    pub stop: f64,
    pub line_days: usize,
    in_trade: bool,
    closes_in_trade: usize,
}

impl DipBuy {
    pub const FAMILY: &'static str = "DIP-BUY";

    pub fn defaults() -> Params {
        [
            ("rsi_below", 10.0),
            ("exit_above_avg_days", 5.0),
            ("max_days", 10.0),
            ("stop", 0.08),
            ("line_days", 200.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
    }

    pub fn from_params(ticker: &str, p: &Params) -> anyhow::Result<Self> {
        Ok(Self {
            ticker: ticker.into(),
            rsi_below: param(p, "rsi_below")?,
            exit_above_avg_days: param(p, "exit_above_avg_days")? as usize,
            max_days: param(p, "max_days")? as usize,
            stop: param(p, "stop")?,
            line_days: param(p, "line_days")? as usize,
            in_trade: false,
            closes_in_trade: 0,
        })
    }
}

impl Strategy for DipBuy {
    fn name(&self) -> &str {
        "dip_buy"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": Self::FAMILY, "ticker": self.ticker, "rsi_below": self.rsi_below,
               "exit_above_avg_days": self.exit_above_avg_days, "max_days": self.max_days,
               "stop": self.stop, "line_days": self.line_days})
    }
    fn tickers(&self) -> Vec<String> {
        vec![self.ticker.clone()]
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        let c = closes(view, &self.ticker);
        let close = *c.last().expect("a close");
        if self.in_trade {
            self.closes_in_trade += 1;
            let above_avg = last(&sma(&c, self.exit_above_avg_days)).is_some_and(|a| close > a);
            if above_avg || self.closes_in_trade >= self.max_days {
                self.in_trade = false;
            }
            return hold(&self.ticker, self.in_trade);
        }
        let up = last(&sma(&c, self.line_days)).is_some_and(|l| close > l);
        let dip = last(&rsi(&c, 2)).is_some_and(|r| r < self.rsi_below);
        if up && dip {
            self.in_trade = true;
            self.closes_in_trade = 0;
        }
        hold(&self.ticker, self.in_trade)
    }
    fn stop(&self, _ticker: &str) -> Option<f64> {
        Some(self.stop)
    }
    fn source(&self) -> &'static str {
        include_str!("sleeves.rs")
    }
}

#[derive(Debug, Clone)]
pub struct Breakout {
    pub ticker: String,
    pub high_days: usize,
    pub low_days: usize,
    pub stop: f64,
    pub line_days: usize,
    in_trade: bool,
}

impl Breakout {
    pub const FAMILY: &'static str = "BREAKOUT";

    pub fn defaults() -> Params {
        [
            ("high_days", 50.0),
            ("low_days", 20.0),
            ("stop", 0.10),
            ("line_days", 200.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
    }

    pub fn from_params(ticker: &str, p: &Params) -> anyhow::Result<Self> {
        Ok(Self {
            ticker: ticker.into(),
            high_days: param(p, "high_days")? as usize,
            low_days: param(p, "low_days")? as usize,
            stop: param(p, "stop")?,
            line_days: param(p, "line_days")? as usize,
            in_trade: false,
        })
    }
}

impl Strategy for Breakout {
    fn name(&self) -> &str {
        "breakout"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": Self::FAMILY, "ticker": self.ticker, "high_days": self.high_days,
               "low_days": self.low_days, "stop": self.stop, "line_days": self.line_days})
    }
    fn tickers(&self) -> Vec<String> {
        vec![self.ticker.clone()]
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        let c = closes(view, &self.ticker);
        let close = *c.last().expect("a close");
        let line = last(&sma(&c, self.line_days));
        if self.in_trade {
            let low = last(&is_lowest(&c, self.low_days)) == Some(true);
            let below = line.is_some_and(|l| close < l);
            if low || below {
                self.in_trade = false;
            }
            return hold(&self.ticker, self.in_trade);
        }
        let up = line.is_some_and(|l| close > l);
        let high = last(&is_highest(&c, self.high_days)) == Some(true);
        if up && high {
            self.in_trade = true;
        }
        hold(&self.ticker, self.in_trade)
    }
    fn stop(&self, _ticker: &str) -> Option<f64> {
        Some(self.stop)
    }
    fn source(&self) -> &'static str {
        include_str!("sleeves.rs")
    }
}
