use serde_json::json;

use crate::indicators::{ema, sma};
use crate::{MarketView, Strategy, Targets};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Line {
    Sma(usize),
    Ema(usize),
    Cross { fast: usize, slow: usize },
}

impl Line {
    pub fn settings(&self) -> serde_json::Value {
        match self {
            Line::Sma(n) => json!({"kind": "sma", "days": n}),
            Line::Ema(n) => json!({"kind": "ema", "days": n}),
            Line::Cross { fast, slow } => json!({"kind": "cross", "fast": fast, "slow": slow}),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Line::Sma(n) => format!("{n}-day line"),
            Line::Ema(n) => format!("{n}-day EMA"),
            Line::Cross { fast, slow } => format!("{fast}/{slow} cross"),
        }
    }

    pub fn above(&self, closes: &[f64]) -> Option<bool> {
        let last = *closes.last()?;
        match *self {
            Line::Sma(n) => sma(closes, n).last().copied().flatten().map(|l| last > l),
            Line::Ema(n) => ema(closes, n).last().copied().flatten().map(|l| last > l),
            Line::Cross { fast, slow } => {
                let f = sma(closes, fast).last().copied().flatten()?;
                let s = sma(closes, slow).last().copied().flatten()?;
                Some(f > s)
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct TrendSwitch {
    pub engine: String,
    pub safe: String,
    pub line: Line,
}

impl TrendSwitch {
    pub fn new(engine: &str, safe: &str, line: Line) -> Self {
        Self {
            engine: engine.into(),
            safe: safe.into(),
            line,
        }
    }
}

impl Strategy for TrendSwitch {
    fn name(&self) -> &str {
        "trend_switch"
    }

    fn settings(&self) -> serde_json::Value {
        json!({
            "rule": "trend_switch",
            "engine": self.engine,
            "safe": self.safe,
            "line": self.line.settings(),
        })
    }

    fn tickers(&self) -> Vec<String> {
        if self.engine == self.safe {
            vec![self.engine.clone()]
        } else {
            vec![self.engine.clone(), self.safe.clone()]
        }
    }

    fn targets(&mut self, view: &MarketView) -> Targets {
        let closes: Vec<f64> = view.series(&self.engine).iter().map(|b| b.close).collect();
        let mut t = Targets::new();
        match self.line.above(&closes) {
            Some(true) => {
                t.insert(self.engine.clone(), 1.0);
            }
            Some(false) => {
                t.insert(self.safe.clone(), 1.0);
            }
            None => {}
        }
        t
    }

    fn source(&self) -> &'static str {
        include_str!("trend.rs")
    }
}
