use chrono::NaiveDate;
use serde::Serialize;
use station_core::{Bar, WindowDates};
use strategies::indicators::{above, is_highest, rsi, sma};

use crate::metrics::BARS_PER_YEAR;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct EventRule {
    pub spacing: usize,
    pub horizon: usize,
    pub min_events: usize,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct LabelSettings {
    pub window: WindowDates,
    pub line_days: usize,
    pub high_days: usize,
    pub rsi_days: usize,
    pub rsi_below: f64,
    pub keeps_going: EventRule,
    pub snaps_back: EventRule,
    pub holds_up_max_corr: f64,
}

impl LabelSettings {
    pub fn standard(window: WindowDates) -> Self {
        Self {
            window,
            line_days: 200,
            high_days: 50,
            rsi_days: 2,
            rsi_below: 10.0,
            keeps_going: EventRule {
                spacing: 20,
                horizon: 20,
                min_events: 6,
            },
            snaps_back: EventRule {
                spacing: 5,
                horizon: 5,
                min_events: 12,
            },
            holds_up_max_corr: 0.5,
        }
    }

    pub fn with_minimums(mut self, keeps_going: usize, snaps_back: usize) -> Self {
        self.keeps_going.min_events = keeps_going;
        self.snaps_back.min_events = snaps_back;
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct EventLabel {
    pub events: usize,
    pub excess: Option<f64>,
    pub event_dates: Vec<NaiveDate>,
    pub label: bool,
}

pub fn window_span(bars: &[Bar], w: &WindowDates) -> Option<(usize, usize)> {
    let s = bars.iter().position(|b| b.date >= w.start)?;
    let e = bars.iter().rposition(|b| b.date <= w.end)?;
    (s <= e).then_some((s, e))
}

fn event_label(bars: &[Bar], flags: &[bool], rule: &EventRule, w: &WindowDates) -> EventLabel {
    let none = EventLabel {
        events: 0,
        excess: None,
        event_dates: vec![],
        label: false,
    };
    let Some((s, e)) = window_span(bars, w) else {
        return none;
    };
    let h = rule.horizon;
    if e < s + h {
        return none;
    }
    let fwd = |t: usize| bars[t + h].close / bars[t].close - 1.0;
    let mut kept: Vec<usize> = Vec::new();
    for (t, _) in flags
        .iter()
        .enumerate()
        .take(e - h + 1)
        .skip(s)
        .filter(|x| *x.1)
    {
        if let Some(last) = kept.last()
            && t - last < rule.spacing
        {
            continue;
        }
        kept.push(t);
    }
    let baseline = (s..=e - h).map(fwd).sum::<f64>() / (e - h - s + 1) as f64;
    let excess = (!kept.is_empty())
        .then(|| kept.iter().map(|t| fwd(*t)).sum::<f64>() / kept.len() as f64 - baseline);
    EventLabel {
        events: kept.len(),
        excess,
        label: kept.len() >= rule.min_events && excess.is_some_and(|x| x > 0.0),
        event_dates: kept.iter().map(|t| bars[*t].date).collect(),
    }
}

fn closes(bars: &[Bar]) -> Vec<f64> {
    bars.iter().map(|b| b.close).collect()
}

pub fn keeps_going(bars: &[Bar], s: &LabelSettings) -> EventLabel {
    let c = closes(bars);
    let up = above(&c, &sma(&c, s.line_days));
    let high = is_highest(&c, s.high_days);
    let flags: Vec<bool> = (0..c.len())
        .map(|i| up[i] == Some(true) && high[i] == Some(true))
        .collect();
    event_label(bars, &flags, &s.keeps_going, &s.window)
}

pub fn snaps_back(bars: &[Bar], s: &LabelSettings, above_line: bool) -> EventLabel {
    let c = closes(bars);
    let up = above(&c, &sma(&c, s.line_days));
    let r = rsi(&c, s.rsi_days);
    let flags: Vec<bool> = (0..c.len())
        .map(|i| up[i] == Some(above_line) && r[i].is_some_and(|x| x < s.rsi_below))
        .collect();
    let mut l = event_label(bars, &flags, &s.snaps_back, &s.window);
    if !above_line {
        l.label = false;
    }
    l
}

#[derive(Debug, Clone)]
pub struct MarketDays {
    pub dates: Vec<NaiveDate>,
    pub ret: Vec<f64>,
    pub uptrend: Vec<bool>,
    pub wild: Vec<Option<bool>>,
}

pub fn on_market_days(
    bars: &[Bar],
    market: &[Bar],
    line_days: usize,
    w: &WindowDates,
) -> MarketDays {
    let c = closes(bars);
    let up = above(&c, &sma(&c, line_days));
    let wild = strategies::indicators::wild_days(&c, BARS_PER_YEAR);
    let idx = |d: NaiveDate| bars.binary_search_by_key(&d, |b| b.date).ok();
    let mut out = MarketDays {
        dates: vec![],
        ret: vec![],
        uptrend: vec![],
        wild: vec![],
    };
    for k in 1..market.len() {
        let d = market[k].date;
        if d < w.start || d > w.end {
            continue;
        }
        let (Some(i), Some(p)) = (idx(d), idx(market[k - 1].date)) else {
            continue;
        };
        let Some(prev_up) = (i > 0).then(|| up[i - 1]).flatten() else {
            continue;
        };
        out.dates.push(d);
        out.ret.push(c[i] / c[p] - 1.0);
        out.uptrend.push(prev_up);
        out.wild.push(wild[i]);
    }
    out
}

pub fn annualized(rets: impl Iterator<Item = f64>) -> Option<f64> {
    let v: Vec<f64> = rets.collect();
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64 * BARS_PER_YEAR)
}

pub fn correlation(a: &MarketDays, b: &MarketDays) -> Option<f64> {
    let (x, y) = paired(a, b);
    pearson(&x, &y)
}

pub fn paired(a: &MarketDays, b: &MarketDays) -> (Vec<f64>, Vec<f64>) {
    let mut x = vec![];
    let mut y = vec![];
    for (i, d) in a.dates.iter().enumerate() {
        if let Ok(j) = b.dates.binary_search(d) {
            x.push(a.ret[i]);
            y.push(b.ret[j]);
        }
    }
    (x, y)
}

pub fn pearson(x: &[f64], y: &[f64]) -> Option<f64> {
    let n = x.len();
    if n < 3 || n != y.len() {
        return None;
    }
    let mx = x.iter().sum::<f64>() / n as f64;
    let my = y.iter().sum::<f64>() / n as f64;
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        sxy += (x[i] - mx) * (y[i] - my);
        sxx += (x[i] - mx).powi(2);
        syy += (y[i] - my).powi(2);
    }
    (sxx > 0.0 && syy > 0.0).then(|| sxy / (sxx * syy).sqrt())
}

pub fn return_on_market_downtrend(t: &MarketDays, market: &MarketDays) -> Option<f64> {
    annualized(t.dates.iter().enumerate().filter_map(|(i, d)| {
        let j = market.dates.binary_search(d).ok()?;
        (!market.uptrend[j]).then_some(t.ret[i])
    }))
}

#[derive(Debug, Clone, Serialize)]
pub struct HoldsUp {
    pub return_on_market_downtrend: Option<f64>,
    pub cash_return_on_market_downtrend: Option<f64>,
    pub correlation: Option<f64>,
    pub label: bool,
}

pub fn holds_up(
    t: &MarketDays,
    market: &MarketDays,
    cash: &MarketDays,
    s: &LabelSettings,
) -> HoldsUp {
    let r = return_on_market_downtrend(t, market);
    let rc = return_on_market_downtrend(cash, market);
    let corr = correlation(t, market);
    HoldsUp {
        return_on_market_downtrend: r,
        cash_return_on_market_downtrend: rc,
        correlation: corr,
        label: matches!((r, rc, corr), (Some(r), Some(rc), Some(c)) if r > rc && c < s.holds_up_max_corr),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{bars, dates};

    fn window(d: &[NaiveDate], s: usize, e: usize) -> WindowDates {
        WindowDates {
            start: d[s],
            end: d[e],
        }
    }

    #[test]
    fn events_keep_spacing_and_forward_room() {
        let n = 400;
        let d = dates(n);
        let c: Vec<f64> = (0..n).map(|i| 100.0 * 1.001_f64.powi(i as i32)).collect();
        let b = bars(&d, &c, &c);
        let s = LabelSettings::standard(window(&d, 250, 399));
        let k = keeps_going(&b, &s);
        assert_eq!(k.events, 7);
        assert_eq!(k.event_dates[0], d[250]);
        assert_eq!(k.event_dates[1], d[270]);
        assert_eq!(*k.event_dates.last().unwrap(), d[370]);
        assert!(k.excess.unwrap().abs() < 1e-12);
        assert!(!k.label);
    }

    #[test]
    fn correlation_and_downtrend_returns() {
        let x = [0.01, -0.02, 0.03, 0.0];
        assert!((pearson(&x, &x).unwrap() - 1.0).abs() < 1e-12);
        let y: Vec<f64> = x.iter().map(|v| -v).collect();
        assert!((pearson(&x, &y).unwrap() + 1.0).abs() < 1e-12);
        assert_eq!(annualized([0.001, 0.003].into_iter()), Some(0.002 * 252.0));
    }
}
