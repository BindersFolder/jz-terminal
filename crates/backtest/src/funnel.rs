use std::path::Path;

use anyhow::{Result, bail};
use serde::Serialize;
use station_core::canonical_json;
use strategies::Strategy;

use crate::engine::{Market, RunConfig, Trade, backtest};
use crate::fixtures::Rng;

pub const MIN_TRADES: usize = 30;
pub const MIN_SHARPE: f64 = 0.5;
pub const MAX_P: f64 = 0.05;

pub struct Candidate {
    pub strategy: Box<dyn Strategy>,
    pub second: Option<Box<dyn Strategy>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FunnelRow {
    pub version_id: String,
    pub strategy: String,
    pub settings: String,
    pub window_start: String,
    pub window_end: String,
    pub stage: u8,
    pub stopped_at: String,
    pub trades: usize,
    pub total_return: f64,
    pub total_return_double_costs: f64,
    pub sharpe: Option<f64>,
    pub sharpe_double_costs: Option<f64>,
    pub random_p: Option<f64>,
    pub second_ticker_return: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
pub struct FunnelConfig {
    pub run: RunConfig,
    pub random_sets: usize,
    pub seed: u64,
}

pub fn funnel(
    candidates: Vec<Candidate>,
    market: &Market,
    cfg: &FunnelConfig,
) -> Result<Vec<FunnelRow>> {
    let mut rows = Vec::new();
    for mut c in candidates {
        let (report, normal, _) = backtest(c.strategy.as_mut(), market, &cfg.run)?;
        let m = &report.normal;
        let mut row = FunnelRow {
            version_id: report.version_id.clone(),
            strategy: report.strategy.clone(),
            settings: canonical_json(&c.strategy.settings()),
            window_start: market.window.start.to_string(),
            window_end: market.window.end.to_string(),
            stage: 0,
            stopped_at: String::new(),
            trades: m.trades,
            total_return: m.total_return,
            total_return_double_costs: report.double.total_return,
            sharpe: m.sharpe,
            sharpe_double_costs: report.double.sharpe,
            random_p: None,
            second_ticker_return: None,
        };
        row.stopped_at = (|| -> Result<String> {
            if m.trades < MIN_TRADES {
                return Ok(format!("1: {} trades, fewer than {MIN_TRADES}", m.trades));
            }
            row.stage = 1;
            if m.total_return <= 0.0 {
                return Ok("2: did not make money".into());
            }
            row.stage = 2;
            if m.sharpe.unwrap_or(f64::NEG_INFINITY) < MIN_SHARPE {
                return Ok(format!("3: Sharpe under {MIN_SHARPE}"));
            }
            row.stage = 3;
            let p = random_p(&normal.trades, market, cfg)?;
            row.random_p = Some(p);
            if p >= MAX_P {
                return Ok(format!("4: random trades p = {p:.3}, not under {MAX_P}"));
            }
            row.stage = 4;
            let Some(second) = c.second.as_mut() else {
                return Ok("5: no second ticker given".into());
            };
            let (r2, _, _) = backtest(second.as_mut(), market, &cfg.run)?;
            row.second_ticker_return = Some(r2.normal.total_return);
            if r2.normal.total_return <= 0.0 {
                return Ok("5: did not make money on the second ticker".into());
            }
            row.stage = 5;
            Ok("passed all".into())
        })()?;
        rows.push(row);
    }
    Ok(rows)
}

pub fn random_p(trades: &[Trade], market: &Market, cfg: &FunnelConfig) -> Result<f64> {
    if trades.is_empty() {
        bail!("no trades to match");
    }
    let (s, e) = market.span()?;
    let costs = cfg.run.costs;
    let actual = trades.iter().map(|t| t.ret).sum::<f64>() / trades.len() as f64;
    let mut rng = Rng::new(cfg.seed);
    let mut at_least = 0usize;
    for _ in 0..cfg.random_sets {
        let mut sum = 0.0;
        for t in trades {
            let bars = &market.bars[&t.ticker];
            let hold = t.bars_held.max(1).min(e - s);
            let i = rng.range(s, e - hold);
            let (p0, p1) = (bars[i].open, bars[i + hold].open);
            let shares = t.shares * t.entry_price / p0;
            let pnl = shares * (p1 - p0) - costs.cost(shares, p0) - costs.cost(shares, p1);
            sum += pnl / (shares * p0);
        }
        if sum / trades.len() as f64 >= actual {
            at_least += 1;
        }
    }
    Ok((1 + at_least) as f64 / (1 + cfg.random_sets) as f64)
}

pub fn save_csv(rows: &[FunnelRow], path: &Path) -> Result<()> {
    let opt = |x: Option<f64>| x.map(|v| v.to_string()).unwrap_or_default();
    let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let mut out = String::from(
        "version_id,strategy,settings,window_start,window_end,stage,stopped_at,trades,total_return,\
         total_return_double_costs,sharpe,sharpe_double_costs,random_p,second_ticker_return\n",
    );
    for r in rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            r.version_id,
            quote(&r.strategy),
            quote(&r.settings),
            r.window_start,
            r.window_end,
            r.stage,
            quote(&r.stopped_at),
            r.trades,
            r.total_return,
            r.total_return_double_costs,
            opt(r.sharpe),
            opt(r.sharpe_double_costs),
            opt(r.random_p),
            opt(r.second_ticker_return),
        ));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Shares, Sizing};
    use crate::fixtures::{RandomEntry, bars, dates, hash01};
    use station_core::{CostModel, WindowDates};
    use std::collections::BTreeMap;
    use strategies::{MarketView, Targets};

    fn market() -> Market {
        let n = 2_000;
        let d = dates(n);
        let mut map = BTreeMap::new();
        for (k, seed) in [("AAA", 1u64), ("BBB", 2u64)] {
            let mut rng = Rng::new(seed);
            let (mut o, mut c) = (vec![], vec![]);
            let mut prev = 100.0;
            for i in 0..n {
                let edge = if i > 0 && signal(i - 1) { 0.01 } else { 0.0 };
                let open = prev * (1.0 + edge + 0.002 * rng.normal());
                let close = open * (1.0 + 0.004 * rng.normal());
                o.push(open);
                c.push(close);
                prev = close;
            }
            map.insert(k.to_string(), bars(&d, &o, &c));
        }
        let w = WindowDates {
            start: d[1],
            end: d[n - 1],
        };
        Market::new(w, d, map).unwrap()
    }

    fn signal(i: usize) -> bool {
        hash01(99, i as u64) < 0.2
    }

    struct Edge(&'static str);
    impl Strategy for Edge {
        fn name(&self) -> &str {
            "check_edge"
        }
        fn settings(&self) -> serde_json::Value {
            serde_json::json!({"rule": "check_edge", "ticker": self.0})
        }
        fn tickers(&self) -> Vec<String> {
            vec![self.0.into()]
        }
        fn targets(&mut self, v: &MarketView) -> Targets {
            let mut t = Targets::new();
            if signal(v.index() + 1) {
                t.insert(self.0.into(), 1.0);
            }
            t
        }
    }

    fn cfg() -> FunnelConfig {
        FunnelConfig {
            run: RunConfig {
                start_cash: 5_000.0,
                shares: Shares::Fractional,
                sizing: Sizing::Fixed(1_000.0),
                costs: CostModel::ibkr_pro(),
            },
            random_sets: 500,
            seed: 7,
        }
    }

    #[test]
    fn stages() {
        let m = market();
        let rows = funnel(
            vec![
                Candidate {
                    strategy: Box::new(Edge("AAA")),
                    second: Some(Box::new(Edge("BBB"))),
                },
                Candidate {
                    strategy: Box::new(RandomEntry {
                        ticker: "AAA".into(),
                        seed: 3,
                        p: 0.5,
                        hold: 5,
                    }),
                    second: None,
                },
                Candidate {
                    strategy: Box::new(RandomEntry {
                        ticker: "AAA".into(),
                        seed: 3,
                        p: 0.01,
                        hold: 5,
                    }),
                    second: None,
                },
            ],
            &m,
            &cfg(),
        )
        .unwrap();
        assert_eq!(rows[0].stage, 5, "{:?}", rows[0]);
        assert!(rows[0].random_p.unwrap() < 0.05);
        assert!(rows[1].stage < 4, "{:?}", rows[1]);
        assert_eq!(rows[2].stage, 0, "{:?}", rows[2]);
        assert_eq!(rows[0].version_id.len(), 16);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("funnel.csv");
        save_csv(&rows, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 4);
        assert!(text.contains(&rows[0].version_id));
    }
}
