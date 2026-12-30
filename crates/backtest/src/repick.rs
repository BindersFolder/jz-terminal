use std::collections::BTreeMap;

use anyhow::Result;
use chrono::{Months, NaiveDate};
use serde::{Deserialize, Serialize};
use station_core::{Bar, WindowDates};
use strategies::rules::RuleSpec;
use strategies::sleeves::{Breakout, DipBuy};

use crate::engine::{Market, RunConfig, backtest};
use crate::labels::{LabelSettings, keeps_going, pearson, snaps_back};
use crate::prices::{Unlock, Window, WindowData};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RepickSettings {
    pub recent_months: u32,
    pub pick_months: u32,
    pub keeps_going_min_events: usize,
    pub snaps_back_min_events: usize,
    pub dip_min_trades: usize,
    pub breakout_min_trades: usize,
    pub max_sleeves: usize,
    pub max_correlation: f64,
}

impl Default for RepickSettings {
    fn default() -> Self {
        Self {
            recent_months: 12,
            pick_months: 24,
            keeps_going_min_events: 4,
            snaps_back_min_events: 8,
            dip_min_trades: 10,
            breakout_min_trades: 4,
            max_sleeves: 3,
            max_correlation: 0.6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateResult {
    pub name: String,
    pub spec: RuleSpec,
    pub pick_trades: usize,
    pub pick_total_return: f64,
    pub pick_total_return_double_costs: f64,
    pub neighbors_pass: bool,
    pub recent_total_return: Option<f64>,
    pub recent_total_return_double_costs: Option<f64>,
    pub recent_return_per_drawdown: Option<f64>,
    pub stopped_at: String,
    pub picked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepickRoster {
    pub as_of: NaiveDate,
    pub pick_window: WindowDates,
    pub recent_year: WindowDates,
    pub roster: Vec<(String, RuleSpec)>,
    pub candidates: Vec<CandidateResult>,
}

pub fn neighbors(spec: &RuleSpec) -> Vec<RuleSpec> {
    if spec.family == DipBuy::FAMILY {
        vec![
            spec.with("rsi_below", 5.0),
            spec.with("rsi_below", 15.0),
            spec.with("exit_above_avg_days", 3.0),
            spec.with("exit_above_avg_days", 10.0),
        ]
    } else {
        vec![
            spec.with("high_days", 20.0),
            spec.with("high_days", 100.0),
            spec.with("low_days", 10.0),
            spec.with("low_days", 50.0),
        ]
    }
}

fn cut(series: &BTreeMap<String, Vec<Bar>>, last: NaiveDate) -> BTreeMap<String, Vec<Bar>> {
    series
        .iter()
        .map(|(k, b)| {
            (
                k.clone(),
                b.iter().filter(|x| x.date <= last).copied().collect(),
            )
        })
        .collect()
}

fn market(
    series: &BTreeMap<String, Vec<Bar>>,
    w: WindowDates,
    ticker: &str,
    unlock: Option<Unlock>,
) -> Result<Market> {
    let data = WindowData {
        window: Window::Training,
        dates: w,
        series: series.clone(),
        unlock,
    };
    Market::from_window(&data, &[ticker])
}

pub fn repick(
    series: &BTreeMap<String, Vec<Bar>>,
    unlock: Option<Unlock>,
    sleeve_tickers: &[String],
    as_of: NaiveDate,
    cfg: &RunConfig,
    s: &RepickSettings,
) -> Result<RepickRoster> {
    let data = cut(series, as_of);
    let next = |d: NaiveDate| d.succ_opt().expect("date");
    let recent_start = as_of - Months::new(s.recent_months);
    let pick_start = recent_start - Months::new(s.pick_months);
    let recent = WindowDates {
        start: next(recent_start),
        end: as_of,
    };
    let pick = WindowDates {
        start: next(pick_start),
        end: recent_start,
    };
    let both = WindowDates {
        start: pick.start,
        end: as_of,
    };
    let labels = LabelSettings::standard(pick)
        .with_minimums(s.keeps_going_min_events, s.snaps_back_min_events);

    let mut cands: Vec<(CandidateResult, Vec<(NaiveDate, f64)>)> = vec![];
    for t in sleeve_tickers {
        let Some(bars) = data.get(t) else { continue };
        let mut specs = vec![];
        if snaps_back(bars, &labels, true).label {
            specs.push((
                RuleSpec::new(DipBuy::FAMILY, t, DipBuy::defaults()),
                s.dip_min_trades,
                "dip-buy",
            ));
        }
        if keeps_going(bars, &labels).label {
            specs.push((
                RuleSpec::new(Breakout::FAMILY, t, Breakout::defaults()),
                s.breakout_min_trades,
                "breakout",
            ));
        }
        for (spec, min_trades, fam) in specs {
            let pm = market(&data, pick, t, unlock)?;
            let (rep, _, _) = backtest(spec.build()?.as_mut(), &pm, cfg)?;
            let mut c = CandidateResult {
                name: format!("{t} {fam}"),
                spec: spec.clone(),
                pick_trades: rep.normal.trades,
                pick_total_return: rep.normal.total_return,
                pick_total_return_double_costs: rep.double.total_return,
                neighbors_pass: false,
                recent_total_return: None,
                recent_total_return_double_costs: None,
                recent_return_per_drawdown: None,
                stopped_at: String::new(),
                picked: false,
            };
            if rep.normal.total_return <= 0.0 {
                c.stopped_at = "lost money on the pick window".into();
            } else if rep.normal.trades < min_trades {
                c.stopped_at = format!(
                    "{} trades on the pick window, fewer than {min_trades}",
                    rep.normal.trades
                );
            } else {
                let mut ok = true;
                for n in neighbors(&spec) {
                    let (r, _, _) = backtest(n.build()?.as_mut(), &pm, cfg)?;
                    ok &= r.normal.total_return > 0.0;
                }
                c.neighbors_pass = ok;
                if !ok {
                    c.stopped_at = "a neighbor lost money on the pick window".into();
                } else {
                    let rm = market(&data, recent, t, unlock)?;
                    let (rr, _, _) = backtest(spec.build()?.as_mut(), &rm, cfg)?;
                    c.recent_total_return = Some(rr.normal.total_return);
                    c.recent_total_return_double_costs = Some(rr.double.total_return);
                    c.recent_return_per_drawdown = rr.normal.return_per_drawdown;
                    if rr.normal.total_return <= 0.0 {
                        c.stopped_at = "lost money on the recent year".into();
                    } else {
                        c.stopped_at = "candidate".into();
                    }
                }
            }
            let mut rets = vec![];
            if c.stopped_at == "candidate" {
                let bm = market(&data, both, t, unlock)?;
                let (_, run, _) = backtest(spec.build()?.as_mut(), &bm, cfg)?;
                let mut prev = run.start_cash;
                for (d, e) in run.dates.iter().zip(&run.equity) {
                    rets.push((*d, e / prev - 1.0));
                    prev = *e;
                }
            }
            cands.push((c, rets));
        }
    }

    let score = |c: &CandidateResult| c.recent_return_per_drawdown.unwrap_or(f64::INFINITY);
    let mut order: Vec<usize> = (0..cands.len())
        .filter(|i| cands[*i].0.stopped_at == "candidate")
        .collect();
    order.sort_by(|a, b| {
        score(&cands[*b].0)
            .total_cmp(&score(&cands[*a].0))
            .then(cands[*a].0.name.cmp(&cands[*b].0.name))
    });
    let corr = |a: &[(NaiveDate, f64)], b: &[(NaiveDate, f64)]| {
        let bm: BTreeMap<_, _> = b.iter().copied().collect();
        let (x, y): (Vec<f64>, Vec<f64>) = a
            .iter()
            .filter_map(|(d, r)| bm.get(d).map(|q| (*r, *q)))
            .unzip();
        pearson(&x, &y)
    };
    let mut picked: Vec<usize> = vec![];
    for i in order {
        if picked.len() >= s.max_sleeves {
            cands[i].0.stopped_at = "ranked below the top 3".into();
            continue;
        }
        if picked
            .iter()
            .any(|p| cands[*p].0.spec.ticker == cands[i].0.spec.ticker)
        {
            cands[i].0.stopped_at = "its ticker already has a sleeve".into();
            continue;
        }
        if let Some(p) = picked
            .iter()
            .find(|p| corr(&cands[**p].1, &cands[i].1).is_some_and(|x| x > s.max_correlation))
        {
            cands[i].0.stopped_at = format!(
                "correlation above {} with {}",
                s.max_correlation, cands[*p].0.name
            );
            continue;
        }
        cands[i].0.picked = true;
        cands[i].0.stopped_at = "picked".into();
        picked.push(i);
    }
    Ok(RepickRoster {
        as_of,
        pick_window: pick,
        recent_year: recent,
        roster: picked
            .iter()
            .map(|i| (cands[*i].0.name.clone(), cands[*i].0.spec.clone()))
            .collect(),
        candidates: cands.into_iter().map(|(c, _)| c).collect(),
    })
}

pub fn quarter_ends(days: &[NaiveDate], last_date: NaiveDate, n: usize) -> Vec<NaiveDate> {
    use chrono::Datelike;
    let q = |d: NaiveDate| (d.year(), (d.month() - 1) / 3);
    let mut out: Vec<NaiveDate> = vec![];
    for w in days.windows(2) {
        if q(w[0]) != q(w[1]) {
            out.push(w[0]);
        }
    }
    if let Some(&l) = days.last() {
        let next = l.succ_opt().expect("date");
        if l <= last_date && q(l) != q(next) {
            out.push(l);
        }
    }
    let k = out.len().saturating_sub(n);
    out[k..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Shares, Sizing};
    use crate::prices::PriceStore;
    use station_core::{CostModel, Settings};
    use std::path::Path;

    #[test]
    fn quarter_ends_by_hand() {
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).unwrap();
        let days = [
            d(2024, 3, 27),
            d(2024, 3, 28),
            d(2024, 4, 1),
            d(2024, 6, 28),
            d(2024, 7, 1),
            d(2024, 9, 5),
        ];
        assert_eq!(
            quarter_ends(&days, d(2024, 9, 5), 11),
            vec![d(2024, 3, 28), d(2024, 6, 28)]
        );
        assert_eq!(quarter_ends(&days, d(2024, 9, 5), 1), vec![d(2024, 6, 28)]);
    }

    #[test]
    fn never_reads_the_future() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let settings = Settings::load(&root).unwrap();
        assert!(
            root.join(&settings.research.data.file).exists(),
            "the research price file {} is missing; this test needs it",
            settings.research.data.file.display()
        );
        let dir = tempfile::tempdir().unwrap();
        let store = PriceStore::with_paths(
            settings.research.clone(),
            root.join(&settings.research.data.file),
            dir.path().join("access_log.jsonl"),
        );
        let tickers = settings.research.sleeve_tickers().unwrap();
        let read: Vec<&str> = tickers.iter().map(String::as_str).collect();
        let full = store.read(Window::GateTest, &read).unwrap().series;
        let as_of = NaiveDate::from_ymd_opt(2024, 9, 30).unwrap();
        let cut_data = cut(&full, as_of);
        let cfg = RunConfig {
            start_cash: 1_000.0,
            shares: Shares::Fractional,
            sizing: Sizing::Fixed(1_000.0),
            costs: CostModel::ibkr_pro(),
        };
        let s = RepickSettings::default();
        let a = repick(&full, None, &tickers, as_of, &cfg, &s).unwrap();
        let b = repick(&cut_data, None, &tickers, as_of, &cfg, &s).unwrap();
        assert_eq!(a, b);
        assert!(!dir.path().join("access_log.jsonl").exists());
    }
}
