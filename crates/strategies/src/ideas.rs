use anyhow::{Result, bail};
use serde_json::json;

use crate::indicators::{is_highest, is_lowest, sma, wild_days};
use crate::rules::{Params, param};
use crate::{MarketView, Strategy, Targets};

pub const FAMILIES: [&str; 5] = ["THREE-DOWN", "IBS", "BAND-DIP", "MOMENTUM", "CALM-BREAKOUT"];

pub fn defaults(family: &str) -> Result<Params> {
    let v: &[(&str, f64)] = match family {
        "THREE-DOWN" => &[
            ("down_days", 3.0),
            ("max_days", 5.0),
            ("stop", 0.08),
            ("line_days", 200.0),
        ],
        "IBS" => &[
            ("ibs_below", 0.2),
            ("max_days", 5.0),
            ("stop", 0.08),
            ("line_days", 200.0),
        ],
        "BAND-DIP" => &[
            ("band_days", 20.0),
            ("band_sd", 2.0),
            ("max_days", 10.0),
            ("stop", 0.08),
            ("line_days", 200.0),
        ],
        "MOMENTUM" => &[
            ("fast_days", 50.0),
            ("mom_days", 126.0),
            ("stop", 0.10),
            ("line_days", 200.0),
        ],
        "CALM-BREAKOUT" => &[
            ("high_days", 50.0),
            ("low_days", 20.0),
            ("stop", 0.10),
            ("line_days", 200.0),
        ],
        other => bail!("unknown idea family {other}"),
    };
    Ok(v.iter().map(|(k, x)| (k.to_string(), *x)).collect())
}

pub fn build(family: &str, ticker: &str, p: &Params) -> Result<Option<Box<dyn Strategy>>> {
    if !FAMILIES.contains(&family) {
        return Ok(None);
    }
    for k in defaults(family)?.keys() {
        param(p, k)?;
    }
    if p.len() != defaults(family)?.len() {
        bail!(
            "{family} takes exactly the settings {:?}",
            defaults(family)?.keys()
        );
    }
    Ok(Some(Box::new(Idea {
        family: family.into(),
        ticker: ticker.into(),
        p: p.clone(),
        in_trade: false,
        closes_in_trade: 0,
    })))
}

struct Idea {
    family: String,
    ticker: String,
    p: Params,
    in_trade: bool,
    closes_in_trade: usize,
}

fn last<T: Copy>(v: &[Option<T>]) -> Option<T> {
    v.last().copied().flatten()
}

impl Idea {
    fn n(&self, k: &str) -> usize {
        self.p[k].round() as usize
    }

    fn x(&self, k: &str) -> f64 {
        self.p[k]
    }

    fn entry(&self, view: &MarketView) -> bool {
        let bars = view.series(&self.ticker);
        let c: Vec<f64> = bars.iter().map(|b| b.close).collect();
        let i = c.len() - 1;
        let close = c[i];
        let line = last(&sma(&c, self.n("line_days")));
        let up = line.is_some_and(|l| close > l);
        match self.family.as_str() {
            "THREE-DOWN" => {
                let k = self.n("down_days");
                up && i >= k && (0..k).all(|j| c[i - j] < c[i - j - 1])
            }
            "IBS" => {
                let b = bars[i];
                let range = b.high - b.low;
                up && range > 0.0 && (b.close - b.low) / range < self.x("ibs_below")
            }
            "BAND-DIP" => {
                let n = self.n("band_days");
                if i + 1 < n || n < 2 {
                    return false;
                }
                let w = &c[i + 1 - n..=i];
                let m = w.iter().sum::<f64>() / n as f64;
                let sd = (w.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n as f64 - 1.0)).sqrt();
                up && close < m - self.x("band_sd") * sd
            }
            "MOMENTUM" => {
                let fast = last(&sma(&c, self.n("fast_days")));
                let k = self.n("mom_days");
                match (fast, line) {
                    (Some(f), Some(l)) => close > f && f > l && i >= k && close > c[i - k],
                    _ => false,
                }
            }
            "CALM-BREAKOUT" => {
                let high = last(&is_highest(&c, self.n("high_days"))) == Some(true);
                let calm = last(&wild_days(&c, 252.0)) == Some(false);
                up && high && calm
            }
            _ => false,
        }
    }

    fn exit(&self, view: &MarketView) -> bool {
        let bars = view.series(&self.ticker);
        let c: Vec<f64> = bars.iter().map(|b| b.close).collect();
        let i = c.len() - 1;
        let close = c[i];
        let timed_out = |k: &str| self.closes_in_trade >= self.n(k);
        match self.family.as_str() {
            "THREE-DOWN" => (i > 0 && close > c[i - 1]) || timed_out("max_days"),
            "IBS" => (i > 0 && close > bars[i - 1].high) || timed_out("max_days"),
            "BAND-DIP" => {
                last(&sma(&c, self.n("band_days"))).is_some_and(|m| close > m)
                    || timed_out("max_days")
            }
            "MOMENTUM" => last(&sma(&c, self.n("fast_days"))).is_some_and(|f| close < f),
            "CALM-BREAKOUT" => {
                let low = last(&is_lowest(&c, self.n("low_days"))) == Some(true);
                let below = last(&sma(&c, self.n("line_days"))).is_some_and(|l| close < l);
                low || below
            }
            _ => true,
        }
    }
}

impl Strategy for Idea {
    fn name(&self) -> &str {
        &self.family
    }
    fn settings(&self) -> serde_json::Value {
        let mut v = json!({"rule": self.family, "ticker": self.ticker});
        for (k, x) in &self.p {
            v[k] = json!(x);
        }
        v
    }
    fn tickers(&self) -> Vec<String> {
        vec![self.ticker.clone()]
    }
    fn targets(&mut self, view: &MarketView) -> Targets {
        if self.in_trade {
            self.closes_in_trade += 1;
            if self.exit(view) {
                self.in_trade = false;
            }
        } else if self.entry(view) {
            self.in_trade = true;
            self.closes_in_trade = 0;
        }
        let mut t = Targets::new();
        if self.in_trade {
            t.insert(self.ticker.clone(), 1.0);
        }
        t
    }
    fn stop(&self, _ticker: &str) -> Option<f64> {
        Some(self.x("stop"))
    }
    fn source(&self) -> &'static str {
        include_str!("ideas.rs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MarketView;
    use chrono::NaiveDate;
    use station_core::Bar;
    use std::collections::BTreeMap;

    fn market(closes: &[f64]) -> (Vec<NaiveDate>, BTreeMap<String, Vec<Bar>>) {
        let d0 = NaiveDate::from_ymd_opt(2000, 1, 3).unwrap();
        let dates: Vec<NaiveDate> = (0..closes.len())
            .map(|i| d0 + chrono::Duration::days(i as i64))
            .collect();
        let bars = dates
            .iter()
            .zip(closes)
            .map(|(d, c)| Bar {
                date: *d,
                open: *c,
                high: c * 1.01,
                low: c * 0.99,
                close: *c,
                volume: 0.0,
            })
            .collect();
        (dates, [("AAA".to_string(), bars)].into_iter().collect())
    }

    #[test]
    fn every_family_builds_from_its_defaults() {
        for f in FAMILIES {
            assert!(build(f, "AAA", &defaults(f).unwrap()).unwrap().is_some());
        }
        assert!(
            build("NOT-A-FAMILY", "AAA", &Params::new())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn three_down_enters_after_three_lower_closes_and_exits_on_an_up_close() {
        let mut p = defaults("THREE-DOWN").unwrap();
        p.insert("line_days".into(), 5.0);
        let closes = [10.0, 20.0, 30.0, 40.0, 50.0, 49.0, 48.0, 47.0, 49.0];
        let (d, b) = market(&closes);
        let mut s = build("THREE-DOWN", "AAA", &p).unwrap().unwrap();
        let held: Vec<bool> = (1..=closes.len())
            .map(|n| !s.targets(&MarketView::new(&d, &b, n)).is_empty())
            .collect();
        assert_eq!(
            held,
            [false, false, false, false, false, false, false, true, false]
        );
    }
}
