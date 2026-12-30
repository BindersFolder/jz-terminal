use std::collections::BTreeMap;

use anyhow::{Result, bail};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use station_core::{Bar, CostModel, WindowDates};
use strategies::{MarketView, Strategy};

use crate::metrics::{Metrics, metrics};
use crate::prices::{Unlock, WindowData};

#[derive(Debug, Clone)]
pub struct Market {
    pub window: WindowDates,
    pub dates: Vec<NaiveDate>,
    pub bars: BTreeMap<String, Vec<Bar>>,
    pub unlock: Option<Unlock>,
}

impl Market {
    pub fn from_window(data: &WindowData, tickers: &[&str]) -> Result<Self> {
        let mut common: Option<Vec<NaiveDate>> = None;
        for t in tickers {
            let Some(bars) = data.series.get(*t) else {
                bail!("{t} was not read for this window");
            };
            let dates: Vec<NaiveDate> = bars.iter().map(|b| b.date).collect();
            common = Some(match common {
                None => dates,
                Some(c) => c
                    .into_iter()
                    .filter(|d| dates.binary_search(d).is_ok())
                    .collect(),
            });
        }
        let dates = common.unwrap_or_default();
        let mut bars = BTreeMap::new();
        for t in tickers {
            let series = &data.series[*t];
            let lined: Vec<Bar> = series
                .iter()
                .filter(|b| dates.binary_search(&b.date).is_ok())
                .copied()
                .collect();
            bars.insert(t.to_string(), lined);
        }
        Market::new_with(data.dates, dates, bars, data.unlock)
    }

    pub fn padded(data: &WindowData, calendar: &str, tickers: &[&str]) -> Result<Self> {
        let cal = data
            .series
            .get(calendar)
            .ok_or_else(|| anyhow::anyhow!("{calendar} was not read"))?;
        let dates: Vec<NaiveDate> = cal.iter().map(|b| b.date).collect();
        let mut bars = BTreeMap::new();
        for t in tickers {
            let Some(src) = data.series.get(*t) else {
                bail!("{t} was not read for this window");
            };
            let first = src.first().map(|b| b.date);
            let mut out = Vec::with_capacity(dates.len());
            for d in &dates {
                match src.binary_search_by_key(d, |b| b.date) {
                    Ok(i) => out.push(src[i]),
                    Err(_) if first.is_none_or(|f| *d < f) => out.push(Bar {
                        date: *d,
                        open: f64::NAN,
                        high: f64::NAN,
                        low: f64::NAN,
                        close: f64::NAN,
                        volume: 0.0,
                    }),
                    Err(_) => bail!("{t} has no bar on {d} after its first bar"),
                }
            }
            bars.insert(t.to_string(), out);
        }
        Market::new_with(data.dates, dates, bars, data.unlock)
    }

    pub fn new(
        window: WindowDates,
        dates: Vec<NaiveDate>,
        bars: BTreeMap<String, Vec<Bar>>,
    ) -> Result<Self> {
        Self::new_with(window, dates, bars, None)
    }

    pub fn new_with(
        window: WindowDates,
        dates: Vec<NaiveDate>,
        bars: BTreeMap<String, Vec<Bar>>,
        unlock: Option<Unlock>,
    ) -> Result<Self> {
        for (t, b) in &bars {
            if b.len() != dates.len() || b.iter().zip(&dates).any(|(bar, d)| bar.date != *d) {
                bail!("{t} is not lined up with the calendar");
            }
        }
        if !dates.windows(2).all(|w| w[0] < w[1]) {
            bail!("dates must be increasing");
        }
        let m = Self {
            window,
            dates,
            bars,
            unlock,
        };
        m.check_unlock()?;
        Ok(m)
    }

    pub fn check_unlock(&self) -> Result<()> {
        let w = crate::prices::locked_window();
        if self.unlock.is_none()
            && let Some(d) = self.dates.iter().find(|d| **d >= w.start && **d <= w.end)
        {
            bail!(
                "these bars reach into the locked test window ({} to {}), on {d}, with no unlock: the locked test is read only through the guard",
                w.start,
                w.end
            );
        }
        Ok(())
    }

    pub fn truncate(&self, last: usize) -> Result<Self> {
        if last >= self.dates.len() {
            bail!("cut past the last bar");
        }
        let window = WindowDates {
            start: self.window.start,
            end: self.window.end.min(self.dates[last]),
        };
        let bars = self
            .bars
            .iter()
            .map(|(k, b)| (k.clone(), b[..=last].to_vec()))
            .collect();
        Market::new_with(window, self.dates[..=last].to_vec(), bars, self.unlock)
    }

    pub fn span(&self) -> Result<(usize, usize)> {
        let s = self.dates.iter().position(|d| *d >= self.window.start);
        let e = self.dates.iter().rposition(|d| *d <= self.window.end);
        match (s, e) {
            (Some(s), Some(e)) if s <= e => Ok((s, e)),
            _ => bail!("no bars inside the window"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum Shares {
    Whole,
    Fractional,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum Sizing {
    Equity,
    Fixed(f64),
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct RunConfig {
    pub start_cash: f64,
    pub shares: Shares,
    pub sizing: Sizing,
    pub costs: CostModel,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trade {
    pub ticker: String,
    pub entry_date: NaiveDate,
    pub exit_date: NaiveDate,
    pub shares: f64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub entry_cost: f64,
    pub exit_cost: f64,
    pub pnl: f64,
    pub ret: f64,
    pub bars_held: usize,
    pub open_at_end: bool,
    pub stopped: bool,
    pub(crate) entry_index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub dates: Vec<NaiveDate>,
    pub equity: Vec<f64>,
    pub invested: Vec<bool>,
    pub holdings: Vec<Vec<String>>,
    pub trades: Vec<Trade>,
    pub costs_paid: f64,
    pub start_cash: f64,
    pub first_index: usize,
}

struct Position {
    shares: f64,
    entry_price: f64,
    entry_cost: f64,
    entry_index: usize,
    stop: Option<f64>,
}

pub fn run(strategy: &mut dyn Strategy, market: &Market, cfg: &RunConfig) -> Result<Run> {
    market.check_unlock()?;
    let tickers = strategy.tickers();
    for t in &tickers {
        if !market.bars.contains_key(t) {
            bail!("{t} is not in the market data");
        }
    }
    let (s, e) = market.span()?;
    let view = |len: usize| MarketView::new(&market.dates, &market.bars, len);

    let mut cash = cfg.start_cash;
    let mut held: BTreeMap<String, Position> = BTreeMap::new();
    let mut out = Run {
        dates: Vec::new(),
        equity: Vec::new(),
        invested: Vec::new(),
        holdings: Vec::new(),
        trades: Vec::new(),
        costs_paid: 0.0,
        start_cash: cfg.start_cash,
        first_index: s,
    };
    let mut stopped_out: std::collections::BTreeSet<String> = Default::default();
    let mut pending = if s > 0 {
        Some((check(strategy.targets(&view(s)))?, cfg.start_cash))
    } else {
        None
    };

    for t in s..=e {
        if let Some((targets, equity_at_signal)) = pending.take() {
            stopped_out.retain(|k| targets.get(k).copied().unwrap_or(0.0) > 0.0);
            let to_sell: Vec<String> = held
                .keys()
                .filter(|k| targets.get(*k).copied().unwrap_or(0.0) <= 0.0)
                .cloned()
                .collect();
            for k in to_sell {
                let p = held.remove(&k).expect("held");
                let price = market.bars[&k][t].open;
                let cost = cfg.costs.cost(p.shares, price);
                cash += p.shares * price - cost;
                out.costs_paid += cost;
                out.trades
                    .push(close_trade(&k, &p, market, t, price, cost, false));
            }
            for (k, w) in &targets {
                if *w <= 0.0 || held.contains_key(k) || stopped_out.contains(k) {
                    continue;
                }
                let price = market.bars[k][t].open;
                let budget = match cfg.sizing {
                    Sizing::Equity => w * equity_at_signal,
                    Sizing::Fixed(d) => w * d,
                };
                let shares = size(budget, cash, price, cfg);
                if shares <= 0.0 {
                    continue;
                }
                let cost = cfg.costs.cost(shares, price);
                cash -= shares * price + cost;
                out.costs_paid += cost;
                held.insert(
                    k.clone(),
                    Position {
                        shares,
                        entry_price: price,
                        entry_cost: cost,
                        entry_index: t,
                        stop: strategy.stop(k).map(|f| price * (1.0 - f)),
                    },
                );
            }
        }
        let hit: Vec<String> = held
            .iter()
            .filter(|(k, p)| p.stop.is_some_and(|sp| market.bars[*k][t].low <= sp))
            .map(|(k, _)| k.clone())
            .collect();
        for k in hit {
            let p = held.remove(&k).expect("held");
            let bar = market.bars[&k][t];
            let price = bar.open.min(p.stop.expect("stop"));
            let cost = cfg.costs.cost(p.shares, price);
            cash += p.shares * price - cost;
            out.costs_paid += cost;
            let mut tr = close_trade(&k, &p, market, t, price, cost, false);
            tr.stopped = true;
            out.trades.push(tr);
            stopped_out.insert(k);
        }
        let equity = cash
            + held
                .iter()
                .map(|(k, p)| p.shares * market.bars[k][t].close)
                .sum::<f64>();
        out.dates.push(market.dates[t]);
        out.equity.push(equity);
        out.invested.push(!held.is_empty());
        out.holdings.push(held.keys().cloned().collect());
        if t < e {
            pending = Some((check(strategy.targets(&view(t + 1)))?, equity));
        }
    }
    for (k, p) in held {
        let price = market.bars[&k][e].close;
        out.trades
            .push(close_trade(&k, &p, market, e, price, 0.0, true));
    }
    out.trades.sort_by_key(|t| (t.entry_date, t.ticker.clone()));
    Ok(out)
}

fn check(targets: strategies::Targets) -> Result<strategies::Targets> {
    let sum: f64 = targets.values().sum();
    if targets.values().any(|w| !w.is_finite() || *w < 0.0) || sum > 1.0 + 1e-9 {
        bail!("targets must be long only and sum to at most 1: {targets:?}");
    }
    Ok(targets)
}

fn size(budget: f64, cash: f64, price: f64, cfg: &RunConfig) -> f64 {
    let fits = |s: f64| s * price + cfg.costs.cost(s, price) <= cash + 1e-9;
    match cfg.shares {
        Shares::Whole => {
            let mut s = (budget.min(cash) / price).floor();
            while s > 0.0 && !fits(s) {
                s -= 1.0;
            }
            s.max(0.0)
        }
        Shares::Fractional => {
            let (mut lo, mut hi) = (0.0, budget.min(cash) / price);
            if fits(hi) {
                return hi;
            }
            for _ in 0..200 {
                let mid = 0.5 * (lo + hi);
                if fits(mid) { lo = mid } else { hi = mid }
            }
            lo
        }
    }
}

fn close_trade(
    ticker: &str,
    p: &Position,
    market: &Market,
    exit_index: usize,
    exit_price: f64,
    exit_cost: f64,
    open_at_end: bool,
) -> Trade {
    let pnl = p.shares * (exit_price - p.entry_price) - p.entry_cost - exit_cost;
    Trade {
        ticker: ticker.to_string(),
        entry_date: market.dates[p.entry_index],
        exit_date: market.dates[exit_index],
        shares: p.shares,
        entry_price: p.entry_price,
        exit_price,
        entry_cost: p.entry_cost,
        exit_cost,
        pnl,
        ret: pnl / (p.shares * p.entry_price),
        bars_held: exit_index - p.entry_index,
        open_at_end,
        stopped: false,
        entry_index: p.entry_index,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub strategy: String,
    pub version_id: String,
    pub window: WindowDates,
    pub normal: Metrics,
    pub double: Metrics,
}

pub fn backtest(
    strategy: &mut dyn Strategy,
    market: &Market,
    cfg: &RunConfig,
) -> Result<(Report, Run, Run)> {
    let normal = run(strategy, market, cfg)?;
    let double_cfg = RunConfig {
        costs: cfg.costs.times(2.0),
        ..*cfg
    };
    let double = run(strategy, market, &double_cfg)?;
    let report = Report {
        strategy: strategy.name().to_string(),
        version_id: strategy.version_id(),
        window: market.window,
        normal: metrics(&normal),
        double: metrics(&double),
    };
    Ok((report, normal, double))
}

pub fn run_each_signal(
    market: &Market,
    ticker: &str,
    signals: &[usize],
    hold: usize,
    dollars: f64,
    cfg: &RunConfig,
) -> Result<Run> {
    let (s, e) = market.span()?;
    let bars = market
        .bars
        .get(ticker)
        .ok_or_else(|| anyhow::anyhow!("{ticker} is not in the market data"))?;
    let mut trades = Vec::new();
    let mut costs_paid = 0.0;
    for &t in signals {
        let (i, x) = (t + 1, t + 1 + hold);
        if i < s || x > e {
            continue;
        }
        let price = bars[i].open;
        let fit = |sh: f64| sh * price + cfg.costs.cost(sh, price) <= dollars + 1e-9;
        let (mut lo, mut hi) = (0.0, dollars / price);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if fit(mid) { lo = mid } else { hi = mid }
        }
        let p = Position {
            shares: lo,
            entry_price: price,
            entry_cost: cfg.costs.cost(lo, price),
            entry_index: i,
            stop: None,
        };
        let exit_price = bars[x].open;
        let exit_cost = cfg.costs.cost(p.shares, exit_price);
        costs_paid += p.entry_cost + exit_cost;
        trades.push(close_trade(
            ticker, &p, market, x, exit_price, exit_cost, false,
        ));
    }
    let mut out = Run {
        dates: Vec::new(),
        equity: Vec::new(),
        invested: Vec::new(),
        holdings: Vec::new(),
        trades: Vec::new(),
        costs_paid,
        start_cash: cfg.start_cash,
        first_index: s,
    };
    for (t, bar) in bars.iter().enumerate().take(e + 1).skip(s) {
        let mut eq = cfg.start_cash;
        let mut any = false;
        for tr in &trades {
            let x = tr.entry_index + tr.bars_held;
            if t >= x {
                eq += tr.pnl;
            } else if t >= tr.entry_index {
                eq += tr.shares * (bar.close - tr.entry_price) - tr.entry_cost;
                any = true;
            }
        }
        out.dates.push(market.dates[t]);
        out.equity.push(eq);
        out.invested.push(any);
        out.holdings.push(if any {
            vec![ticker.to_string()]
        } else {
            vec![]
        });
    }
    out.trades = trades;
    Ok(out)
}
