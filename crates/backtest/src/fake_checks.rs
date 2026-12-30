use anyhow::Result;
use serde_json::json;
use station_core::{Bar, CostModel};
use strategies::{MarketView, Strategy, Targets};

use crate::checks::Check;
use crate::engine::{Market, Run, RunConfig, Shares, Sizing, run_each_signal};
use crate::fixtures::{Rng, dates, one_ticker_market};
use crate::guard::{self, FUTURE_DATA};

pub const DAYS: usize = 1500;
pub const TICKER: &str = "FAKE";

pub fn flat_cost() -> CostModel {
    CostModel {
        slippage_pct: 0.05,
        per_share: 0.0,
        min_commission: 0.0,
        max_commission_pct: 0.0,
        multiplier: 1.0,
    }
}

pub fn fake_bars(seed: u64, planted: bool) -> (Vec<Bar>, Vec<bool>) {
    let mut rng = Rng::new(seed);
    let open_moves: Vec<f64> = (0..DAYS).map(|_| 0.005 * rng.normal()).collect();
    let close_moves: Vec<f64> = (0..DAYS).map(|_| 0.008 * rng.normal()).collect();
    let flags: Vec<bool> = (0..DAYS).map(|_| rng.uniform() < 0.10).collect();
    let d = dates(DAYS);
    let mut factor = vec![1.0; DAYS];
    if planted {
        let mut f = 1.0;
        for j in 0..DAYS {
            if j >= 2 && flags[j - 2] {
                f *= 1.01;
            }
            factor[j] = f;
        }
    }
    let mut prev = 100.0;
    let mut out = Vec::with_capacity(DAYS);
    for j in 0..DAYS {
        let o = prev * (1.0 + open_moves[j]);
        let c = o * (1.0 + close_moves[j]);
        prev = c;
        let k = factor[j];
        out.push(Bar {
            date: d[j],
            open: o * k,
            high: o.max(c) * 1.002 * k,
            low: o.min(c) * 0.998 * k,
            close: c * k,
            volume: 0.0,
        });
    }
    (out, flags)
}

pub fn flag_run(seed: u64, planted: bool, costs: CostModel) -> Result<(Market, Run)> {
    let (bars, flags) = fake_bars(seed, planted);
    let market = one_ticker_market(TICKER, bars, 0);
    let signals: Vec<usize> = (0..DAYS).filter(|i| flags[*i]).collect();
    let cfg = RunConfig {
        start_cash: 100_000.0,
        shares: Shares::Fractional,
        sizing: Sizing::Fixed(1_000.0),
        costs,
    };
    let run = run_each_signal(&market, TICKER, &signals, 1, 1_000.0, &cfg)?;
    Ok((market, run))
}

pub fn average_trade(run: &Run) -> f64 {
    run.trades.iter().map(|t| t.ret).sum::<f64>() / run.trades.len() as f64
}

fn range_check(name: &str, what: &str, low: f64, high: f64, run: &Run, double: &Run) -> Check {
    let avg = average_trade(run);
    Check {
        name: name.into(),
        what: what.into(),
        expected: json!({"average trade low": low, "average trade high": high}),
        result: json!({
            "average trade": avg,
            "trades": run.trades.len(),
            "average trade at double costs": average_trade(double),
            "version id": crate::fake_checks::flag_version_id(),
            "funnel stage": "n/a: fake data",
        }),
        tolerance: 0.0,
        pass: avg >= low && avg <= high,
    }
}

pub fn flag_version_id() -> String {
    station_core::version_id(&json!({
        "rule": "check_each_flag",
        "hold": 1,
        "cost": "flat 0.05% a side",
        "dollars": 1000,
    }))
}

pub fn planted_edge() -> Result<(Check, Run)> {
    let (_, run) = flag_run(7, true, flat_cost())?;
    let (_, double) = flag_run(7, true, flat_cost().times(2.0))?;
    let c = range_check(
        "planted_edge",
        "Seed 7, 1% planted after every flag. Average trade must be 0.6% to 1.2%: \
         the planted 1% minus 0.1% of costs, give or take noise.",
        0.006,
        0.012,
        &run,
        &double,
    );
    Ok((c, run))
}

pub fn pure_noise() -> Result<(Check, Run)> {
    let (_, run) = flag_run(8, false, flat_cost())?;
    let (_, double) = flag_run(8, false, flat_cost().times(2.0))?;
    let c = range_check(
        "pure_noise",
        "Seed 8, nothing planted. Average trade must be -0.4% to 0.2%.",
        -0.004,
        0.002,
        &run,
        &double,
    );
    Ok((c, run))
}

pub struct Cheat {
    closes: Vec<f64>,
}

impl Cheat {
    pub fn from_market(m: &Market) -> Self {
        Self {
            closes: m.bars[TICKER].iter().map(|b| b.close).collect(),
        }
    }
}

impl Strategy for Cheat {
    fn name(&self) -> &str {
        "check_cheating_signal"
    }
    fn settings(&self) -> serde_json::Value {
        json!({"rule": "check_cheating_signal"})
    }
    fn tickers(&self) -> Vec<String> {
        vec![TICKER.into()]
    }
    fn targets(&mut self, v: &MarketView) -> Targets {
        let i = v.index();
        let mut t = Targets::new();
        if let Some(next) = self.closes.get(i + 1)
            && *next > self.closes[i]
        {
            t.insert(TICKER.into(), 1.0);
        }
        t
    }
}

pub fn cheating_signal() -> Result<Check> {
    let (bars, _) = fake_bars(7, true);
    let market = one_ticker_market(TICKER, bars, 0);
    let r = guard::check(&|m: &Market| Box::new(Cheat::from_market(m)), &market);
    let (stopped, msg) = match &r {
        Err(e) => (e.to_string().contains(FUTURE_DATA), e.to_string()),
        Ok(_) => (false, "got through".into()),
    };
    Ok(Check {
        name: "cheating_signal".into(),
        what: "Buy when the next day's close is higher than today's, on the planted-edge bars. \
               The look-ahead guard must stop it with \"signal uses future data\"."
            .into(),
        expected: json!({"stopped": true}),
        result: json!({"stopped": stopped, "message": msg}),
        tolerance: 0.0,
        pass: stopped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_bars_follow_the_recipe() {
        let (b, flags) = fake_bars(7, false);
        assert_eq!(b.len(), DAYS);
        assert!(
            b.iter()
                .all(|x| x.high >= x.open.max(x.close) && x.low <= x.open.min(x.close))
        );
        let n = flags.iter().filter(|f| **f).count();
        assert!((100..200).contains(&n), "{n} flags");
        let (p, _) = fake_bars(7, true);
        let t = flags.iter().position(|f| *f).unwrap();
        let raw = b[t + 2].open / b[t + 1].open;
        let planted = p[t + 2].open / p[t + 1].open;
        assert!((planted / raw - 1.01).abs() < 1e-12);
    }

    #[test]
    fn prompt2_checks_pass() {
        assert!(planted_edge().unwrap().0.pass);
        assert!(pure_noise().unwrap().0.pass);
        assert!(cheating_signal().unwrap().pass);
    }
}
