use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::trend::TrendSwitch;
use crate::{MarketView, Strategy, Targets};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub statement_date: NaiveDate,
    pub action: String,
    pub days: usize,
}

#[derive(Debug, Clone)]
pub struct CoreWithCalls {
    pub core: TrendSwitch,
    pub cash: String,
    pub calls: Vec<Call>,
}

impl CoreWithCalls {
    pub fn new(core: TrendSwitch, cash: &str, mut calls: Vec<Call>) -> Self {
        calls.sort_by_key(|c| c.statement_date);
        Self {
            core,
            cash: cash.into(),
            calls,
        }
    }

    pub fn override_for(&self, view: &MarketView) -> Option<String> {
        let today = view.date();
        let call = self
            .calls
            .iter()
            .rev()
            .find(|c| c.statement_date <= today)?;
        if call.action == "hold" {
            return None;
        }
        let n = view
            .dates()
            .iter()
            .filter(|d| **d > call.statement_date)
            .count()
            + 1;
        if n > call.days {
            return None;
        }
        Some(match call.action.as_str() {
            "cash" => self.cash.clone(),
            t => t.to_string(),
        })
    }
}

impl Strategy for CoreWithCalls {
    fn name(&self) -> &str {
        "core_with_calls"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": "core_with_calls", "core": self.core.settings(), "cash": self.cash, "calls": self.calls})
    }
    fn tickers(&self) -> Vec<String> {
        let mut t = self.core.tickers();
        if !t.contains(&self.cash) {
            t.push(self.cash.clone());
        }
        t
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        let base = self.core.targets(view);
        match self.override_for(view) {
            Some(t) => [(t, 1.0)].into_iter().collect(),
            None => base,
        }
    }
    fn source(&self) -> &'static str {
        include_str!("ai_layer.rs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trend::Line;
    use station_core::Bar;
    use std::collections::BTreeMap;

    #[test]
    fn a_call_covers_exactly_its_days_from_the_next_open() {
        let d0 = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let dates: Vec<NaiveDate> = (0..12).map(|i| d0 + chrono::Duration::days(i)).collect();
        let flat = |p: f64| -> Vec<Bar> {
            dates
                .iter()
                .map(|d| Bar {
                    date: *d,
                    open: p,
                    high: p,
                    low: p,
                    close: p,
                    volume: 0.0,
                })
                .collect()
        };
        let bars: BTreeMap<String, Vec<Bar>> = [
            ("AAA".to_string(), flat(10.0)),
            ("SSS".to_string(), flat(5.0)),
            ("CSH".to_string(), flat(1.0)),
        ]
        .into_iter()
        .collect();
        let core = TrendSwitch::new("AAA", "SSS", Line::Sma(2));
        let calls = vec![Call {
            statement_date: dates[3],
            action: "cash".into(),
            days: 5,
        }];
        let s = CoreWithCalls::new(core.clone(), "CSH", calls);
        let covered: Vec<bool> = (1..=11)
            .map(|n| s.override_for(&MarketView::new(&dates, &bars, n)).is_some())
            .collect();
        let expect: Vec<bool> = (1..=11).map(|n| (4..=8).contains(&n)).collect();
        assert_eq!(covered, expect);
        let calls = vec![
            Call {
                statement_date: dates[3],
                action: "cash".into(),
                days: 5,
            },
            Call {
                statement_date: dates[6],
                action: "hold".into(),
                days: 0,
            },
        ];
        let s = CoreWithCalls::new(core, "CSH", calls);
        let covered: Vec<bool> = (1..=11)
            .map(|n| s.override_for(&MarketView::new(&dates, &bars, n)).is_some())
            .collect();
        let expect: Vec<bool> = (1..=11).map(|n| (4..=6).contains(&n)).collect();
        assert_eq!(covered, expect);
    }
}
