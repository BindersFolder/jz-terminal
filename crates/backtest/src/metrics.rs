use serde::{Deserialize, Serialize};

use crate::engine::Run;

pub const BARS_PER_YEAR: f64 = strategies::account::BARS_PER_YEAR;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metrics {
    pub start_equity: f64,
    pub end_equity: f64,
    pub bars: usize,
    pub total_return: f64,
    pub return_per_year: f64,
    pub max_drawdown: f64,
    pub return_per_drawdown: Option<f64>,
    pub sharpe: Option<f64>,
    pub trades: usize,
    pub win_rate: Option<f64>,
    pub avg_win: Option<f64>,
    pub avg_loss: Option<f64>,
    pub profit_factor: Option<f64>,
    pub avg_days_held: Option<f64>,
    pub time_in_market: f64,
    pub costs_paid: f64,
}

pub fn metrics(run: &Run) -> Metrics {
    let start = run.start_cash;
    let end = *run.equity.last().unwrap_or(&start);
    let bars = run.equity.len();
    let total_return = end / start - 1.0;
    let return_per_year = if bars > 0 && end > 0.0 {
        (end / start).powf(BARS_PER_YEAR / bars as f64) - 1.0
    } else {
        -1.0
    };

    let mut peak = start;
    let mut max_dd = 0.0_f64;
    for &e in &run.equity {
        peak = peak.max(e);
        max_dd = max_dd.max((peak - e) / peak);
    }

    let mut prev = start;
    let rets: Vec<f64> = run
        .equity
        .iter()
        .map(|&e| {
            let r = e / prev - 1.0;
            prev = e;
            r
        })
        .collect();
    let sharpe = if rets.len() >= 2 {
        let n = rets.len() as f64;
        let mean = rets.iter().sum::<f64>() / n;
        let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0);
        (var > 0.0).then(|| mean / var.sqrt() * BARS_PER_YEAR.sqrt())
    } else {
        None
    };

    let trades = run.trades.len();
    let wins: Vec<_> = run.trades.iter().filter(|t| t.pnl > 0.0).collect();
    let losses: Vec<_> = run.trades.iter().filter(|t| t.pnl < 0.0).collect();
    let avg = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    let win_dollars: f64 = wins.iter().map(|t| t.pnl).sum();
    let loss_dollars: f64 = -losses.iter().map(|t| t.pnl).sum::<f64>();

    Metrics {
        start_equity: start,
        end_equity: end,
        bars,
        total_return,
        return_per_year,
        max_drawdown: max_dd,
        return_per_drawdown: (max_dd > 0.0).then(|| return_per_year / max_dd),
        sharpe,
        trades,
        win_rate: (trades > 0).then(|| wins.len() as f64 / trades as f64),
        avg_win: avg(&wins.iter().map(|t| t.ret).collect::<Vec<_>>()),
        avg_loss: avg(&losses.iter().map(|t| t.ret).collect::<Vec<_>>()),
        profit_factor: (loss_dollars > 0.0).then(|| win_dollars / loss_dollars),
        avg_days_held: avg(&run
            .trades
            .iter()
            .map(|t| t.bars_held as f64)
            .collect::<Vec<_>>()),
        time_in_market: if bars > 0 {
            run.invested.iter().filter(|x| **x).count() as f64 / bars as f64
        } else {
            0.0
        },
        costs_paid: run.costs_paid,
    }
}
