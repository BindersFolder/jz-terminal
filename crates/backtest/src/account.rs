use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use station_core::{Bar, WindowDates};
use strategies::Strategy;
use strategies::account::{AccountRules, Holdings, Trade, open_step, stop_fill};
use strategies::rules::RuleSpec;

pub use strategies::account::{AccountSpec, DRIFT_POINTS};

use crate::engine::{Market, Run};
use crate::metrics::{BARS_PER_YEAR, Metrics, metrics};
use crate::prices::WindowData;

pub fn account_market(data: &WindowData, signal: &[&str], held: &[&str]) -> Result<Market> {
    let base = Market::from_window(data, signal)?;
    let mut bars = base.bars.clone();
    for h in held {
        let src = data
            .series
            .get(*h)
            .with_context(|| format!("{h} was not read"))?;
        let mut out = Vec::with_capacity(base.dates.len());
        for d in &base.dates {
            match src.binary_search_by_key(d, |b| b.date) {
                Ok(i) => out.push(src[i]),
                Err(_) => {
                    if *d >= data.dates.start {
                        bail!("{h} has no bar on {d}, inside the window");
                    }
                    out.push(Bar {
                        date: *d,
                        open: f64::NAN,
                        high: f64::NAN,
                        low: f64::NAN,
                        close: f64::NAN,
                        volume: 0.0,
                    });
                }
            }
        }
        bars.insert(h.to_string(), out);
    }
    Market::new_with(base.window, base.dates, bars, base.unlock)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Order {
    pub date: NaiveDate,
    pub book: String,
    pub ticker: String,
    pub side: String,
    pub shares: f64,
    pub price: f64,
    pub commission: f64,
    pub slippage: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SleeveTrade {
    pub sleeve: String,
    pub ticker: String,
    pub entry_date: NaiveDate,
    pub exit_date: NaiveDate,
    pub shares: f64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub pnl: f64,
    pub stopped: bool,
    pub open_at_end: bool,
    pub half_slot: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skipped {
    pub date: NaiveDate,
    pub sleeve: String,
    pub ticker: String,
    pub slot_dollars: f64,
    pub price: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountRun {
    pub window: WindowDates,
    pub version_id: String,
    pub dates: Vec<NaiveDate>,
    pub equity: Vec<f64>,
    pub cash: Vec<f64>,
    pub borrowed: Vec<f64>,
    pub values: Vec<BTreeMap<String, f64>>,
    pub orders: Vec<Order>,
    pub sleeve_trades: Vec<SleeveTrade>,
    pub skipped: Vec<Skipped>,
    pub core_switches: usize,
    pub commissions: f64,
    pub slippage: f64,
    pub interest: f64,
    pub starting_money: f64,
}

impl AccountRun {
    pub fn metrics(&self) -> Metrics {
        let run = Run {
            dates: self.dates.clone(),
            equity: self.equity.clone(),
            invested: self.values.iter().map(|v| !v.is_empty()).collect(),
            holdings: vec![],
            trades: vec![],
            costs_paid: self.commissions + self.slippage,
            start_cash: self.starting_money,
            first_index: 0,
        };
        let mut m = metrics(&run);
        m.trades = self.sleeve_trades.len() + self.core_switches;
        m
    }

    pub fn trades_per_year(&self) -> f64 {
        (self.sleeve_trades.len() + self.core_switches) as f64
            / (self.equity.len() as f64 / BARS_PER_YEAR)
    }

    pub fn returns(&self) -> Vec<(NaiveDate, f64)> {
        let mut prev = self.starting_money;
        self.dates
            .iter()
            .zip(&self.equity)
            .map(|(d, e)| {
                let r = e / prev - 1.0;
                prev = *e;
                (*d, r)
            })
            .collect()
    }

    fn record(&mut self, date: NaiveDate, trades: &[Trade]) {
        for t in trades {
            self.commissions += t.commission;
            self.slippage += t.slippage;
            self.orders.push(Order {
                date,
                book: t.book.clone(),
                ticker: t.ticker.clone(),
                side: if t.shares > 0.0 { "buy" } else { "sell" }.into(),
                shares: t.shares.abs(),
                price: t.price,
                commission: t.commission,
                slippage: t.slippage,
                reason: t.reason.into(),
            });
        }
    }
}

pub fn run_account(spec: &AccountSpec, market: &Market) -> Result<AccountRun> {
    let rules = spec
        .sleeves
        .iter()
        .map(|(n, r)| Ok((n.clone(), r.ticker.clone(), r.build()?)))
        .collect::<Result<Vec<_>>>()?;
    run_account_with(spec, market, rules)
}

pub fn run_account_with(
    spec: &AccountSpec,
    market: &Market,
    rules: Vec<(String, String, Box<dyn Strategy>)>,
) -> Result<AccountRun> {
    run_inner(spec, market, Box::new(spec.core_rule()), rules, &|_, _| {
        true
    })
}

pub fn run_account_core(
    spec: &AccountSpec,
    market: &Market,
    core_rule: Box<dyn Strategy>,
) -> Result<AccountRun> {
    let rules = spec
        .sleeves
        .iter()
        .map(|(n, r)| Ok((n.clone(), r.ticker.clone(), r.build()?)))
        .collect::<Result<Vec<_>>>()?;
    run_inner(spec, market, core_rule, rules, &|_, _| true)
}

pub type Roster = (NaiveDate, Vec<(String, RuleSpec)>);

pub fn run_account_rosters(
    spec: &AccountSpec,
    market: &Market,
    rosters: &[Roster],
) -> Result<AccountRun> {
    let mut names: Vec<(String, RuleSpec)> = vec![];
    for (_, r) in rosters {
        for (n, sp) in r {
            if !names.iter().any(|(m, _)| m == n) {
                names.push((n.clone(), sp.clone()));
            }
        }
    }
    let rules = names
        .iter()
        .map(|(n, r)| Ok((n.clone(), r.ticker.clone(), r.build()?)))
        .collect::<Result<Vec<_>>>()?;
    let dates = &market.dates;
    let active = |k: usize, c: usize| -> bool {
        let d = dates[c];
        rosters
            .iter()
            .rev()
            .find(|(from, _)| *from <= d)
            .is_some_and(|(_, r)| r.iter().any(|(n, _)| *n == names[k].0))
    };
    run_inner(spec, market, Box::new(spec.core_rule()), rules, &active)
}

fn run_inner(
    spec: &AccountSpec,
    market: &Market,
    core_rule: Box<dyn Strategy>,
    rules: Vec<(String, String, Box<dyn Strategy>)>,
    active: &dyn Fn(usize, usize) -> bool,
) -> Result<AccountRun> {
    market.check_unlock()?;
    let (s, e) = market.span()?;
    if s == 0 {
        bail!("the account needs a close before the window for its first signals");
    }
    let view = |len: usize| strategies::MarketView::new(&market.dates, &market.bars, len);
    let mut acct = AccountRules::new(spec, core_rule, rules, &market.bars);
    let n = acct.sleeves.len();
    let mut h = Holdings::new(spec.starting_money, n);
    let mut out = AccountRun {
        window: market.window,
        version_id: spec.version_id()?,
        dates: vec![],
        equity: vec![],
        cash: vec![],
        borrowed: vec![],
        values: vec![],
        orders: vec![],
        sleeve_trades: vec![],
        skipped: vec![],
        core_switches: 0,
        commissions: 0.0,
        slippage: 0.0,
        interest: 0.0,
        starting_money: spec.starting_money,
    };
    let bar = |ticker: &str, t: usize| -> Bar { market.bars[ticker][t] };

    let mut pending = acct.signals(
        &view(s),
        &|k| active(k, s - 1),
        &mut h.blocked,
        spec.starting_money,
        0.0,
    );
    let mut prev_close_cash: Option<(NaiveDate, f64)> = None;

    for t in s..=e {
        let date = market.dates[t];
        if let Some((d0, c0)) = prev_close_cash
            && c0 < 0.0
        {
            let nights = (date - d0).num_days() as f64;
            let i = strategies::money::margin_interest(-c0, spec.margin_rate, nights);
            h.cash -= i;
            out.interest += i;
        }

        let step = open_step(spec, &acct.sleeves, &pending, &mut h, date, &|tk| {
            bar(tk, t).open
        });
        out.record(date, &step.trades);
        if step.core_switched {
            out.core_switches += 1;
        }
        for c in &step.closed {
            let sl = &acct.sleeves[c.sleeve];
            out.sleeve_trades.push(SleeveTrade {
                sleeve: sl.name.clone(),
                ticker: sl.held.clone(),
                entry_date: c.lot.entry_date,
                exit_date: date,
                shares: c.lot.shares,
                entry_price: c.lot.entry_price,
                exit_price: c.price,
                pnl: c.lot.shares * (c.price - c.lot.entry_price) - c.lot.entry_cost - c.cost,
                stopped: false,
                open_at_end: false,
                half_slot: c.lot.half,
            });
        }
        for sk in &step.skipped {
            let sl = &acct.sleeves[sk.sleeve];
            out.skipped.push(Skipped {
                date,
                sleeve: sl.name.clone(),
                ticker: sl.held.clone(),
                slot_dollars: sk.slot_dollars,
                price: sk.price,
            });
        }

        for k in 0..n {
            let Some(lot) = h.lots[k].as_ref() else {
                continue;
            };
            let Some(sp) = lot.stop_price else { continue };
            let held = acct.sleeves[k].held.clone();
            if let Some(price) = stop_fill(&bar(&held, t), sp) {
                let lot_shares = lot.shares;
                let mut trades = vec![];
                let name = acct.sleeves[k].name.clone();
                let cost = h.trade(
                    &spec.costs,
                    &mut trades,
                    &name,
                    Some(k),
                    &held,
                    -lot_shares,
                    price,
                    "stop",
                );
                out.record(date, &trades);
                let lot = h.lots[k].take().expect("lot");
                out.sleeve_trades.push(SleeveTrade {
                    sleeve: name,
                    ticker: held,
                    entry_date: lot.entry_date,
                    exit_date: date,
                    shares: lot.shares,
                    entry_price: lot.entry_price,
                    exit_price: price,
                    pnl: lot.shares * (price - lot.entry_price) - lot.entry_cost - cost,
                    stopped: true,
                    open_at_end: false,
                    half_slot: lot.half,
                });
                h.blocked[k] = true;
            }
        }

        let mut values: BTreeMap<String, f64> = BTreeMap::new();
        if let Some((tk, sh)) = &h.core {
            *values.entry(tk.clone()).or_default() += sh * bar(tk, t).close;
        }
        for (sl, l) in acct.sleeves.iter().zip(&h.lots) {
            if let Some(l) = l {
                *values.entry(sl.held.clone()).or_default() += l.shares * bar(&sl.held, t).close;
            }
        }
        let equity = h.cash + values.values().sum::<f64>();
        if !equity.is_finite() {
            bail!("equity is not a number on {date}: a held ticker has no price");
        }
        let core_value = h
            .core
            .as_ref()
            .map(|(tk, sh)| sh * bar(tk, t).close)
            .unwrap_or(0.0);
        out.dates.push(date);
        out.equity.push(equity);
        out.cash.push(h.cash);
        out.borrowed.push((-h.cash).max(0.0));
        out.values.push(values);
        prev_close_cash = Some((date, h.cash));
        if t < e {
            pending = acct.signals(
                &view(t + 1),
                &|k| active(k, t),
                &mut h.blocked,
                equity,
                core_value,
            );
        }
    }
    for (sl, l) in acct.sleeves.iter().zip(&h.lots) {
        if let Some(lot) = l {
            let price = bar(&sl.held, e).close;
            out.sleeve_trades.push(SleeveTrade {
                sleeve: sl.name.clone(),
                ticker: sl.held.clone(),
                entry_date: lot.entry_date,
                exit_date: market.dates[e],
                shares: lot.shares,
                entry_price: lot.entry_price,
                exit_price: price,
                pnl: lot.shares * (price - lot.entry_price) - lot.entry_cost,
                stopped: false,
                open_at_end: true,
                half_slot: lot.half,
            });
        }
    }
    out.sleeve_trades
        .sort_by_key(|x| (x.entry_date, x.sleeve.clone()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{RunConfig, Shares, Sizing, run};
    use crate::fixtures::{Rng, dates};
    use station_core::{CostModel, Funding};
    use strategies::trend::{Line, TrendSwitch};

    fn fake(n: usize, seed: u64) -> Market {
        let d = dates(n);
        let mut rng = Rng::new(seed);
        let mut series = |drift: f64, start: f64, scale: f64| {
            let mut prev = start;
            let mut out = vec![];
            for (i, day) in d.iter().enumerate() {
                let wave = if (i / 150) % 2 == 0 { drift } else { -drift };
                let o = prev * (1.0 + 0.004 * rng.normal());
                let c = o * (1.0 + wave + 0.01 * rng.normal());
                out.push(Bar {
                    date: *day,
                    open: o * scale,
                    high: o.max(c) * 1.01 * scale,
                    low: o.min(c) * 0.99 * scale,
                    close: c * scale,
                    volume: 0.0,
                });
                prev = c;
            }
            out
        };
        let aaa = series(0.002, 100.0, 1.0);
        let aam: Vec<Bar> = aaa
            .iter()
            .map(|b| Bar {
                open: b.open / 2.0,
                high: b.high / 2.0,
                low: b.low / 2.0,
                close: b.close / 2.0,
                ..*b
            })
            .collect();
        let sss = series(0.0, 50.0, 1.0);
        let map = [
            ("AAA".to_string(), aaa),
            ("AAM".to_string(), aam),
            ("SSS".to_string(), sss),
        ]
        .into_iter()
        .collect();
        let w = WindowDates {
            start: d[300],
            end: d[n - 1],
        };
        Market::new(w, d, map).unwrap()
    }

    fn spec(sleeves: Vec<(String, RuleSpec)>, funding: Funding, trade_as: bool) -> AccountSpec {
        AccountSpec {
            engine: "AAA".into(),
            safe: "SSS".into(),
            line_days: 50,
            sleeves,
            funding,
            slot: 0.2,
            margin_rate: 0.055,
            size_rule: false,
            trade_as: if trade_as {
                [("AAA".to_string(), "AAM".to_string())]
                    .into_iter()
                    .collect()
            } else {
                BTreeMap::new()
            },
            starting_money: 5_000.0,
            costs: CostModel::ibkr_pro(),
            filter: None,
        }
    }

    #[test]
    fn core_alone_matches_the_engine() {
        let m = fake(1200, 3);
        let a = run_account(&spec(vec![], Funding::Inside, false), &m).unwrap();
        let mut ts = TrendSwitch::new("AAA", "SSS", Line::Sma(50));
        let cfg = RunConfig {
            start_cash: 5_000.0,
            shares: Shares::Whole,
            sizing: Sizing::Equity,
            costs: CostModel::ibkr_pro(),
        };
        let r = run(&mut ts, &m, &cfg).unwrap();
        assert_eq!(a.equity.len(), r.equity.len());
        for (x, y) in a.equity.iter().zip(&r.equity) {
            assert!((x - y).abs() < 1e-6, "{x} vs {y}");
        }
        assert!(a.core_switches > 3);
    }

    #[test]
    fn trade_as_holds_the_other_ticker() {
        let m = fake(1200, 3);
        let a = run_account(&spec(vec![], Funding::Inside, true), &m).unwrap();
        assert!(a.orders.iter().any(|o| o.ticker == "AAM"));
        assert!(!a.orders.iter().any(|o| o.ticker == "AAA"));
        let b = run_account(&spec(vec![], Funding::Inside, false), &m).unwrap();
        let (x, y) = (a.equity.last().unwrap(), b.equity.last().unwrap());
        assert!((x / y - 1.0).abs() < 0.03, "{x} vs {y}");
    }

    fn dip(t: &str) -> (String, RuleSpec) {
        let mut p = strategies::sleeves::DipBuy::defaults();
        p.insert("line_days".into(), 50.0);
        p.insert("rsi_below".into(), 30.0);
        (format!("{t} dip-buy"), RuleSpec::new("DIP-BUY", t, p))
    }

    #[test]
    fn inside_never_borrows_and_on_top_stays_in_bounds() {
        let m = fake(1200, 5);
        let inside = run_account(
            &spec(vec![dip("AAA"), dip("SSS")], Funding::Inside, true),
            &m,
        )
        .unwrap();
        assert!(inside.sleeve_trades.len() > 10);
        assert!(inside.cash.iter().all(|c| *c >= -1e-9));
        assert_eq!(inside.interest, 0.0);
        let on_top = run_account(
            &spec(vec![dip("AAA"), dip("SSS")], Funding::OnTop, true),
            &m,
        )
        .unwrap();
        assert!(on_top.borrowed.iter().any(|x| *x > 0.0));
        assert!(on_top.interest > 0.0);
        for (v, e) in on_top.values.iter().zip(&on_top.equity) {
            let gross: f64 = v.values().sum();
            assert!(gross <= e * 1.45, "{gross} against {e}");
        }
    }

    #[test]
    fn interest_by_hand() {
        let x: f64 = 1_000.0 * 0.055 / 360.0 * 3.0;
        assert!((x - 0.458_333_333).abs() < 1e-6);
        let m = fake(1200, 5);
        let a = run_account(&spec(vec![dip("AAA")], Funding::OnTop, true), &m).unwrap();
        let mut sum = 0.0;
        for i in 1..a.dates.len() {
            if a.cash[i - 1] < 0.0 {
                sum += -a.cash[i - 1] * 0.055 / 360.0
                    * (a.dates[i] - a.dates[i - 1]).num_days() as f64;
            }
        }
        assert!((sum - a.interest).abs() < 1e-9);
    }

    #[test]
    fn one_sleeve_trade_by_hand() {
        use crate::fixtures::{Schedule, bars};
        let d = dates(7);
        let flat = |p: f64| bars(&d, &[p; 7], &[p; 7]);
        let map = [
            ("AAA".to_string(), flat(100.0)),
            ("SSS".to_string(), flat(50.0)),
            ("BBB".to_string(), flat(40.0)),
        ]
        .into_iter()
        .collect();
        let m = Market::new(
            WindowDates {
                start: d[2],
                end: d[6],
            },
            d.clone(),
            map,
        )
        .unwrap();
        let rules = || -> Vec<(String, String, Box<dyn Strategy>)> {
            vec![(
                "BBB sleeve".into(),
                "BBB".into(),
                Box::new(Schedule {
                    ticker: "BBB".into(),
                    on: [d[2], d[3]].into_iter().collect(),
                }),
            )]
        };
        let mut sp = spec(vec![], Funding::Inside, false);
        sp.line_days = 2;
        sp.starting_money = 10_000.0;

        let a = run_account_with(&sp, &m, rules()).unwrap();
        let close = |x: f64, y: f64| (x - y).abs() < 1e-6;
        assert_eq!(a.sleeve_trades.len(), 1);
        let t = &a.sleeve_trades[0];
        assert_eq!((t.entry_date, t.exit_date, t.shares), (d[3], d[5], 49.0));
        assert!(close(t.pnl, -3.176), "{}", t.pnl);
        assert!(close(a.cash[1], 82.827), "{}", a.cash[1]);
        assert!(close(a.equity[1], 82.827 + 159.0 * 50.0 + 49.0 * 40.0));
        assert!(close(a.cash[3], 39.639), "{}", a.cash[3]);
        assert!(close(*a.equity.last().unwrap(), 39.639 + 199.0 * 50.0));
        assert_eq!(a.interest, 0.0);

        sp.funding = Funding::OnTop;
        let b = run_account_with(&sp, &m, rules()).unwrap();
        let i1 = 1_915.573 * 0.055 / 360.0;
        let i2 = (1_915.573 + i1) * 0.055 / 360.0;
        assert!(close(b.cash[1], -1_915.573), "{}", b.cash[1]);
        assert!(close(b.borrowed[1], 1_915.573));
        assert!(close(b.interest, i1 + i2), "{} vs {}", b.interest, i1 + i2);
        assert!(close(
            *b.equity.last().unwrap(),
            46.015 - 1_961.588 + 1_958.412 - i1 - i2 + 199.0 * 50.0
        ));
        assert!(b.borrowed[3..].iter().all(|x| *x == 0.0));
    }

    #[test]
    fn rosters() {
        let m = fake(1200, 5);
        let sp = spec(vec![dip("AAA"), dip("SSS")], Funding::OnTop, true);
        let plain = run_account(&sp, &m).unwrap();
        let start = m.dates[m.span().unwrap().0 - 1];
        let same = run_account_rosters(&sp, &m, &[(start, sp.sleeves.clone())]).unwrap();
        assert_eq!(plain.equity, same.equity);
        let mid = m.dates[800];
        let r = run_account_rosters(
            &sp,
            &m,
            &[(start, sp.sleeves.clone()), (mid, vec![dip("SSS")])],
        )
        .unwrap();
        let aaa: Vec<_> = r
            .sleeve_trades
            .iter()
            .filter(|t| t.sleeve == "AAA dip-buy")
            .collect();
        assert!(!aaa.is_empty());
        assert!(
            aaa.iter()
                .all(|t| t.entry_date <= mid && t.exit_date <= m.dates[801])
        );
        let back = m.dates[1000];
        let r2 = run_account_rosters(
            &sp,
            &m,
            &[(start, vec![dip("SSS")]), (back, sp.sleeves.clone())],
        )
        .unwrap();
        assert!(
            r2.sleeve_trades
                .iter()
                .filter(|t| t.sleeve == "AAA dip-buy")
                .all(|t| t.entry_date > back)
        );
    }

    #[test]
    fn a_slot_too_small_for_one_share_is_skipped() {
        let m = fake(1200, 5);
        let mut s = spec(vec![dip("AAA")], Funding::Inside, false);
        s.starting_money = 300.0;
        let a = run_account(&s, &m).unwrap();
        assert!(!a.skipped.is_empty());
        assert!(a.sleeve_trades.is_empty());
    }
}
