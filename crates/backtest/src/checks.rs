use std::collections::BTreeSet;

use anyhow::Result;
use serde::Serialize;
use serde_json::{Value, json};
use station_core::CostModel;

use crate::engine::{Market, RunConfig, Shares, Sizing, backtest, run};
use crate::fixtures::{
    BuyAndHold, RandomEntry, Schedule, StopSchedule, bars, dates, driftless_bars, one_ticker_market,
};
use crate::metrics::metrics;
use crate::prices::{Window, WindowData};
use station_core::WindowDates;

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    pub what: String,
    pub expected: Value,
    pub result: Value,
    pub tolerance: f64,
    pub pass: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct EngineCheck {
    pub all_pass: bool,
    pub checks: Vec<Check>,
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn check(name: &str, what: &str, pairs: &[(&str, f64, f64)], tol: f64) -> Check {
    let pass = pairs.iter().all(|(_, e, r)| near(*e, *r, tol));
    Check {
        name: name.to_string(),
        what: what.to_string(),
        expected: pairs
            .iter()
            .map(|(k, e, _)| (k.to_string(), json!(e)))
            .collect(),
        result: pairs
            .iter()
            .map(|(k, _, r)| (k.to_string(), json!(r)))
            .collect(),
        tolerance: tol,
        pass,
    }
}

fn costs() -> Check {
    let m = CostModel::ibkr_pro();
    check(
        "cost_formula",
        "Cost of one order: 10 shares at $100 (the $1.00 minimum), 1,000 at $25 \
         ($0.005 a share), 1 at $50 (the 1% cap on the minimum).",
        &[
            ("10 @ $100", 1.30, m.cost(10.0, 100.0)),
            ("1000 @ $25", 12.50, m.cost(1000.0, 25.0)),
            ("1 @ $50", 0.515, m.cost(1.0, 50.0)),
            ("10 @ $100 double", 2.60, m.times(2.0).cost(10.0, 100.0)),
        ],
        1e-9,
    )
}

fn buy_and_hold() -> Result<Vec<Check>> {
    let d = dates(5);
    let opens = [100.0, 100.0, 104.0, 100.0, 103.0];
    let closes = [100.0, 105.0, 99.0, 104.0, 110.0];
    let market = one_ticker_market("AAA", bars(&d, &opens, &closes), 1);
    let mut s = BuyAndHold {
        ticker: "AAA".into(),
    };

    let whole = RunConfig {
        start_cash: 10_000.0,
        shares: Shares::Whole,
        sizing: Sizing::Equity,
        costs: CostModel::ibkr_pro(),
    };
    let r = run(&mut s, &market, &whole)?;
    let m = metrics(&r);
    let eq = |c: f64| 96.03 + 99.0 * c;
    let whole_check = check(
        "buy_and_hold_whole",
        "Buy and hold, whole shares: 99 shares at $100, equity marked at each of 4 closes, \
         valued at the last close.",
        &[
            ("shares", 99.0, r.trades[0].shares),
            ("closes marked", 4.0, r.equity.len() as f64),
            ("equity close 2", eq(99.0), r.equity[1]),
            ("end equity", eq(110.0), m.end_equity),
            ("total return", eq(110.0) / 10_000.0 - 1.0, m.total_return),
            (
                "max drawdown",
                (eq(105.0) - eq(99.0)) / eq(105.0),
                m.max_drawdown,
            ),
            (
                "return per year",
                (eq(110.0) / 10_000.0).powf(252.0 / 4.0) - 1.0,
                m.return_per_year,
            ),
            ("costs paid", 3.97, m.costs_paid),
            ("days held", 3.0, m.avg_days_held.unwrap_or(f64::NAN)),
            ("time in market", 1.0, m.time_in_market),
        ],
        1e-6,
    );

    let frac = RunConfig {
        shares: Shares::Fractional,
        ..whole
    };
    let r = run(&mut s, &market, &frac)?;
    let sh = 9_999.0 / 100.03;
    let frac_check = check(
        "buy_and_hold_fractional",
        "Buy and hold, fractional shares: all $10,000 goes in, cost included.",
        &[
            ("shares", sh, r.trades[0].shares),
            ("end equity", sh * 110.0, *r.equity.last().unwrap()),
        ],
        1e-6,
    );
    Ok(vec![whole_check, frac_check])
}

fn known_trades() -> Result<Vec<Check>> {
    let d = dates(11);
    let opens = [
        100.0, 100.0, 100.0, 100.0, 105.0, 110.0, 110.0, 60.0, 50.0, 45.0, 45.0,
    ];
    let closes = [
        100.0, 100.0, 100.0, 102.0, 108.0, 110.0, 100.0, 55.0, 48.0, 46.0, 45.0,
    ];
    let market = one_ticker_market("AAA", bars(&d, &opens, &closes), 1);
    let on: BTreeSet<_> = [d[2], d[3], d[7]].into_iter().collect();
    let mut s = Schedule {
        ticker: "AAA".into(),
        on,
    };
    let cfg = RunConfig {
        start_cash: 5_000.0,
        shares: Shares::Fractional,
        sizing: Sizing::Fixed(1_000.0),
        costs: CostModel::ibkr_pro(),
    };
    let (report, r, r2) = backtest(&mut s, &market, &cfg)?;
    let m = &report.normal;
    let t =
        |i: usize, f: fn(&crate::engine::Trade) -> f64| r.trades.get(i).map(f).unwrap_or(f64::NAN);
    let normal = check(
        "known_trade_list",
        "A schedule rule with two hand-worked trades, one $1,000 slot each, fractional shares.",
        &[
            ("trades", 2.0, m.trades as f64),
            ("trade 1 entry index", 3.0, t(0, |x| x.entry_index as f64)),
            ("trade 1 days held", 2.0, t(0, |x| x.bars_held as f64)),
            ("trade 1 shares", 10.0, t(0, |x| x.shares)),
            ("trade 1 pnl", 97.37, t(0, |x| x.pnl)),
            ("trade 2 entry index", 8.0, t(1, |x| x.entry_index as f64)),
            ("trade 2 days held", 1.0, t(1, |x| x.bars_held as f64)),
            ("trade 2 shares", 20.0, t(1, |x| x.shares)),
            ("trade 2 pnl", -102.57, t(1, |x| x.pnl)),
            ("end equity", 4_994.80, m.end_equity),
            ("win rate", 0.5, m.win_rate.unwrap_or(f64::NAN)),
            ("average win", 0.09737, m.avg_win.unwrap_or(f64::NAN)),
            ("average loss", -0.10257, m.avg_loss.unwrap_or(f64::NAN)),
            (
                "profit factor",
                97.37 / 102.57,
                m.profit_factor.unwrap_or(f64::NAN),
            ),
            (
                "average days held",
                1.5,
                m.avg_days_held.unwrap_or(f64::NAN),
            ),
            ("time in market", 0.3, m.time_in_market),
            ("costs paid", 5.20, m.costs_paid),
        ],
        1e-9,
    );
    let double = check(
        "known_trade_list_double_costs",
        "The same trades at double costs: $10.40 paid.",
        &[
            ("costs paid", 10.40, report.double.costs_paid),
            ("end equity", 4_989.60, report.double.end_equity),
            ("trades", 2.0, r2.trades.len() as f64),
        ],
        1e-9,
    );
    Ok(vec![normal, double])
}

fn stops() -> Result<Check> {
    let d = dates(8);
    let opens = [100.0, 100.0, 95.0, 96.0, 97.0, 100.0, 80.0, 81.0];
    let closes = [100.0, 98.0, 85.0, 97.0, 98.0, 101.0, 82.0, 83.0];
    let market = one_ticker_market("AAA", bars(&d, &opens, &closes), 1);
    let on = [0, 1, 2, 4, 5, 6].iter().map(|i| d[*i]).collect();
    let mut s = StopSchedule {
        ticker: "AAA".into(),
        on,
        stop: 0.10,
    };
    let cfg = RunConfig {
        start_cash: 5_000.0,
        shares: Shares::Whole,
        sizing: Sizing::Fixed(1_000.0),
        costs: CostModel::ibkr_pro(),
    };
    let r = run(&mut s, &market, &cfg)?;
    let t =
        |i: usize, f: fn(&crate::engine::Trade) -> f64| r.trades.get(i).map(f).unwrap_or(f64::NAN);
    Ok(check(
        "stop_fills",
        "A 10% stop held at the broker: filled at the stop inside the entry's next day, at the \
         open on a gap below it, and no new trade until the target goes back to zero.",
        &[
            ("trades", 2.0, r.trades.len() as f64),
            ("trade 1 exit price", 90.0, t(0, |x| x.exit_price)),
            ("trade 1 pnl", -102.57, t(0, |x| x.pnl)),
            ("trade 1 stopped", 1.0, t(0, |x| x.stopped as u8 as f64)),
            ("trade 2 entry index", 5.0, t(1, |x| x.entry_index as f64)),
            ("trade 2 exit price", 80.0, t(1, |x| x.exit_price)),
            ("trade 2 pnl", -202.54, t(1, |x| x.pnl)),
            (
                "end equity",
                5_000.0 - 102.57 - 202.54,
                *r.equity.last().unwrap(),
            ),
        ],
        1e-9,
    ))
}

struct Switch {
    aaa_on: BTreeSet<chrono::NaiveDate>,
}

impl strategies::Strategy for Switch {
    fn name(&self) -> &str {
        "check_switch"
    }
    fn settings(&self) -> Value {
        json!({"rule": "check_switch", "aaa_on": self.aaa_on})
    }
    fn tickers(&self) -> Vec<String> {
        vec!["AAA".into(), "BBB".into()]
    }
    fn targets(&mut self, view: &strategies::MarketView) -> strategies::Targets {
        let k = if self.aaa_on.contains(&view.date()) {
            "AAA"
        } else {
            "BBB"
        };
        [(k.to_string(), 1.0)].into_iter().collect()
    }
}

fn two_ticker_switch() -> Result<Check> {
    let d = dates(8);
    let aaa_days: Vec<_> = [0, 1, 2, 4, 5, 6, 7].iter().map(|i| d[*i]).collect();
    let aaa = bars(
        &aaa_days,
        &[50.0, 50.0, 52.0, 55.0, 60.0, 58.0, 58.0],
        &[50.0, 51.0, 54.0, 58.0, 59.0, 58.0, 57.0],
    );
    let bbb = bars(
        &d,
        &[20.0, 20.0, 20.0, 1000.0, 20.5, 21.0, 22.0, 22.0],
        &[20.0, 20.0, 20.2, 1000.0, 20.8, 21.5, 22.0, 22.5],
    );
    let data = WindowData {
        window: Window::Training,
        dates: WindowDates {
            start: d[1],
            end: d[7],
        },
        series: [("AAA".to_string(), aaa), ("BBB".to_string(), bbb)]
            .into_iter()
            .collect(),
        unlock: None,
    };
    let market = Market::from_window(&data, &["AAA", "BBB"])?;
    let mut s = Switch {
        aaa_on: [d[0], d[1]].into_iter().collect(),
    };
    let cfg = RunConfig {
        start_cash: 10_000.0,
        shares: Shares::Whole,
        sizing: Sizing::Equity,
        costs: CostModel::ibkr_pro(),
    };
    let r = run(&mut s, &market, &cfg)?;
    let m = metrics(&r);
    let t =
        |i: usize, f: fn(&crate::engine::Trade) -> f64| r.trades.get(i).map(f).unwrap_or(f64::NAN);
    Ok(check(
        "two_ticker_switch",
        "Switch from AAA to BBB at one open, whole shares, sized on equity, on a calendar \
         lined up from two tickers with different days.",
        &[
            ("calendar days", 7.0, market.dates.len() as f64),
            ("closes marked", 6.0, r.equity.len() as f64),
            ("trades", 2.0, r.trades.len() as f64),
            ("AAA shares", 199.0, t(0, |x| x.shares)),
            ("AAA pnl", 995.0 - 3.985 - 4.2835, t(0, |x| x.pnl)),
            ("BBB shares", 526.0, t(1, |x| x.shares)),
            ("BBB entry price", 20.5, t(1, |x| x.entry_price)),
            ("BBB pnl at last close", 1052.0 - 5.8649, t(1, |x| x.pnl)),
            ("equity close 3", 197.8666 + 526.0 * 20.8, r.equity[2]),
            ("end equity", 197.8666 + 526.0 * 22.5, m.end_equity),
            ("costs paid", 3.985 + 4.2835 + 5.8649, m.costs_paid),
            ("time in market", 1.0, m.time_in_market),
        ],
        1e-6,
    ))
}

pub struct RandomEntryResult {
    pub check: Check,
    pub mean_trade: f64,
    pub expected: f64,
}

fn random_entry() -> Result<RandomEntryResult> {
    let market = one_ticker_market("AAA", driftless_bars(11, 20_000, 100.0), 1);
    let mut s = RandomEntry {
        ticker: "AAA".into(),
        seed: 12,
        p: 0.5,
        hold: 5,
    };
    let cfg = RunConfig {
        start_cash: 100_000.0,
        shares: Shares::Fractional,
        sizing: Sizing::Fixed(1_000.0),
        costs: CostModel::ibkr_pro(),
    };
    let r = run(&mut s, &market, &cfg)?;
    let closed: Vec<_> = r.trades.iter().filter(|t| !t.open_at_end).collect();
    let n = closed.len() as f64;
    let mean = closed.iter().map(|t| t.ret).sum::<f64>() / n;
    let expected = -0.0026;
    let recorded = -closed
        .iter()
        .map(|t| (t.entry_cost + t.exit_cost) / (t.shares * t.entry_price))
        .sum::<f64>()
        / n;
    let sd = (closed.iter().map(|t| (t.ret - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    let tol = 0.001;
    let mut c = check(
        "random_entry",
        "Random 5-day trades of one $1,000 slot on a zero-drift walk (seed 11, entries seed 12). \
         The average trade should lose the round-trip cost.",
        &[("average trade", expected, mean)],
        tol,
    );
    c.result["trades"] = json!(closed.len());
    c.result["standard error"] = json!(sd / n.sqrt());
    c.result["average cost recorded"] = json!(recorded);
    c.expected["what"] =
        json!("minus the round-trip cost of a $1,000 trade: 2 x (0.03% + $1.00 / $1,000)");
    Ok(RandomEntryResult {
        check: c,
        mean_trade: mean,
        expected,
    })
}

pub fn run_all() -> Result<(EngineCheck, RandomEntryResult)> {
    let mut checks = vec![costs()];
    checks.extend(buy_and_hold()?);
    checks.extend(known_trades()?);
    checks.push(two_ticker_switch()?);
    checks.push(stops()?);
    let random = random_entry()?;
    checks.push(random.check.clone());
    checks.push(crate::fake_checks::planted_edge()?.0);
    checks.push(crate::fake_checks::pure_noise()?.0);
    checks.push(crate::fake_checks::cheating_signal()?);
    let all_pass = checks.iter().all(|c| c.pass);
    Ok((EngineCheck { all_pass, checks }, random))
}

#[cfg(test)]
mod tests {
    #[test]
    fn engine_checks_pass() {
        let (ec, _) = super::run_all().unwrap();
        for c in &ec.checks {
            assert!(
                c.pass,
                "{} failed: expected {} got {}",
                c.name, c.expected, c.result
            );
        }
    }
}
