use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::json;
use station_core::Bar;

use crate::indicators::sma;
use crate::{MarketView, Strategy, Targets};

pub const VIX: &str = "VIXCLS";
pub const BREADTH: &str = "BREADTH";
pub const ON: &str = "filter_on";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FilterSpec {
    pub vix_lookback_days: i64,
    pub breadth_above: f64,
    pub line_days: usize,
    pub hold_days: usize,
}

impl Default for FilterSpec {
    fn default() -> Self {
        Self {
            vix_lookback_days: 365,
            breadth_above: 0.5,
            line_days: 200,
            hold_days: 5,
        }
    }
}

pub fn vix_on_calendar(fred: &[Bar], days: &[NaiveDate]) -> Vec<Bar> {
    let mut out = Vec::with_capacity(days.len());
    let mut j = 0;
    let mut last: Option<f64> = None;
    for d in days {
        while j < fred.len() && fred[j].date < *d {
            last = Some(fred[j].close);
            j += 1;
        }
        let v = last.unwrap_or(f64::NAN);
        out.push(Bar {
            date: *d,
            open: v,
            high: v,
            low: v,
            close: v,
            volume: 0.0,
        });
    }
    out
}

pub fn breadth(stocks: &[&[Bar]], days: &[NaiveDate], line_days: usize) -> Vec<Bar> {
    let mut above = vec![0usize; days.len()];
    let mut counted = vec![0usize; days.len()];
    for s in stocks {
        let closes: Vec<f64> = s.iter().map(|b| b.close).collect();
        let line = sma(&closes, line_days);
        for (i, b) in s.iter().enumerate() {
            let (Ok(k), Some(l)) = (days.binary_search(&b.date), line[i]) else {
                continue;
            };
            counted[k] += 1;
            if b.close > l {
                above[k] += 1;
            }
        }
    }
    days.iter()
        .enumerate()
        .map(|(k, d)| {
            let v = if counted[k] > 0 {
                above[k] as f64 / counted[k] as f64
            } else {
                f64::NAN
            };
            Bar {
                date: *d,
                open: v,
                high: v,
                low: v,
                close: v,
                volume: 0.0,
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct MarketFilter {
    pub spec: FilterSpec,
    remaining: usize,
}

impl MarketFilter {
    pub fn new(spec: FilterSpec) -> Self {
        Self { spec, remaining: 0 }
    }

    fn high(&self, vix: &[Bar], i: usize) -> bool {
        let v = vix[i].close;
        if !v.is_finite() {
            return false;
        }
        let from = vix[i].date - chrono::Duration::days(self.spec.vix_lookback_days);
        let mut before: Vec<f64> = vix[..i]
            .iter()
            .filter(|b| b.date >= from && b.close.is_finite())
            .map(|b| b.close)
            .collect();
        if before.is_empty() {
            return false;
        }
        before.sort_by(|a, b| a.total_cmp(b));
        let n = before.len();
        let median = if n % 2 == 1 {
            before[n / 2]
        } else {
            0.5 * (before[n / 2 - 1] + before[n / 2])
        };
        v > median
    }

    pub fn trigger(&self, view: &MarketView) -> bool {
        let vix = view.series(VIX);
        let br = view.series(BREADTH);
        let i = vix.len() - 1;
        i > 0
            && self.high(vix, i)
            && !self.high(vix, i - 1)
            && br[i].close > self.spec.breadth_above
    }
}

impl Strategy for MarketFilter {
    fn name(&self) -> &str {
        "market_filter"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": "VIX-BREADTH-FILTER", "spec": self.spec})
    }
    fn tickers(&self) -> Vec<String> {
        vec![VIX.into(), BREADTH.into()]
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        if self.trigger(view) {
            self.remaining = self.spec.hold_days;
        }
        let mut t = Targets::new();
        if self.remaining > 0 {
            t.insert(ON.into(), 1.0);
            self.remaining -= 1;
        }
        t
    }
    fn source(&self) -> &'static str {
        include_str!("filter.rs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn d(i: i64) -> NaiveDate {
        NaiveDate::from_ymd_opt(2020, 1, 1).unwrap() + chrono::Duration::days(i)
    }
    fn bar(i: i64, v: f64) -> Bar {
        Bar {
            date: d(i),
            open: v,
            high: v,
            low: v,
            close: v,
            volume: 0.0,
        }
    }

    #[test]
    fn fred_values_count_from_the_next_day() {
        let fred = [bar(0, 10.0), bar(2, 20.0)];
        let v = vix_on_calendar(&fred, &[d(0), d(1), d(2), d(3)]);
        assert!(v[0].close.is_nan());
        assert_eq!(v[1].close, 10.0);
        assert_eq!(v[2].close, 10.0);
        assert_eq!(v[3].close, 20.0);
    }

    #[test]
    fn turns_high_with_breadth_then_holds_five_sessions() {
        let days: Vec<NaiveDate> = (0..30).map(d).collect();
        let vix: Vec<Bar> = (0..30)
            .map(|i| bar(i, if i >= 20 { 30.0 } else { 10.0 }))
            .collect();
        let br: Vec<Bar> = (0..30).map(|i| bar(i, 0.6)).collect();
        let bars: BTreeMap<String, Vec<Bar>> = [(VIX.to_string(), vix), (BREADTH.to_string(), br)]
            .into_iter()
            .collect();
        let mut f = MarketFilter::new(FilterSpec::default());
        let on: Vec<bool> = (1..=30)
            .map(|n| !f.targets(&MarketView::new(&days, &bars, n)).is_empty())
            .collect();
        let first = on.iter().position(|x| *x).unwrap();
        assert_eq!(first, 20);
        assert_eq!(on.iter().filter(|x| **x).count(), 5);
        let br2: Vec<Bar> = (0..30).map(|i| bar(i, 0.4)).collect();
        let mut bars2 = bars.clone();
        bars2.insert(BREADTH.into(), br2);
        let mut f = MarketFilter::new(FilterSpec::default());
        assert!((1..=30).all(|n| f.targets(&MarketView::new(&days, &bars2, n)).is_empty()));
    }

    #[test]
    fn breadth_counts_only_stocks_with_a_line() {
        let days: Vec<NaiveDate> = (0..4).map(d).collect();
        let up: Vec<Bar> = (0..4).map(|i| bar(i, 10.0 + i as f64)).collect();
        let down: Vec<Bar> = (0..4).map(|i| bar(i, 10.0 - i as f64)).collect();
        let late: Vec<Bar> = (3..4).map(|i| bar(i, 5.0)).collect();
        let b = breadth(&[&up, &down, &late], &days, 2);
        assert!(b[0].close.is_nan());
        assert_eq!(b[1].close, 0.5);
        assert_eq!(b[3].close, 0.5);
    }
}
