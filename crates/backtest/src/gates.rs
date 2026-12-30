use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use strategies::rules::RuleSpec;

use crate::bot1::gate_once;
use crate::engine::{Market, Run, RunConfig, backtest};
use crate::metrics::Metrics;

pub const STAGES: [&str; 7] = [
    "candidates",
    "fits",
    "profitable",
    "enough trades",
    "profit factor",
    "neighbors",
    "gate test",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct GateSettings {
    pub min_profit_factor: f64,
    pub max_drawdown_multiple: f64,
    pub min_trades_short: usize,
    pub min_trades_long: usize,
    pub short_hold_days: f64,
}

impl Default for GateSettings {
    fn default() -> Self {
        Self {
            min_profit_factor: 1.3,
            max_drawdown_multiple: 2.0,
            min_trades_short: 15,
            min_trades_long: 6,
            short_hold_days: 10.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateCandidate {
    pub name: String,
    pub spec: RuleSpec,
    pub fits: bool,
    pub min_trades: Option<usize>,
    pub neighbors: Vec<(String, RuleSpec)>,
}

impl GateCandidate {
    pub fn step_neighbors(spec: &RuleSpec, steps: &[(&str, f64)]) -> Vec<(String, RuleSpec)> {
        let mut out = vec![];
        for (k, step) in steps {
            let v = spec.params[*k];
            for (dir, nv) in [("-", v - step), ("+", v + step)] {
                out.push((format!("{k} {dir}{step} = {nv}"), spec.with(k, nv)));
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeighborResult {
    pub label: String,
    pub version_id: String,
    pub total_return: f64,
    pub total_return_double_costs: f64,
    pub profitable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateRow {
    pub name: String,
    pub version_id: String,
    pub spec: RuleSpec,
    pub stage: usize,
    pub stopped_at: String,
    pub min_trades: usize,
    pub training: Metrics,
    pub training_double: Metrics,
    pub neighbors: Vec<NeighborResult>,
    pub gate: Option<Value>,
    pub training_equity: Vec<(String, f64)>,
}

impl GateRow {
    pub fn passed(&self) -> bool {
        self.stage == 6
    }
}

fn equity(run: &Run) -> Vec<(String, f64)> {
    run.dates
        .iter()
        .zip(&run.equity)
        .map(|(d, e)| (d.to_string(), *e))
        .collect()
}

pub type Builder<'a> = &'a dyn Fn(&RuleSpec) -> Result<Box<dyn strategies::Strategy>>;

fn standard(spec: &RuleSpec) -> Result<Box<dyn strategies::Strategy>> {
    spec.build()
}

pub fn training_gates(
    c: &GateCandidate,
    train: &Market,
    cfg: &RunConfig,
    gs: &GateSettings,
) -> Result<GateRow> {
    training_gates_with(c, train, cfg, gs, &standard)
}

pub fn training_gates_with(
    c: &GateCandidate,
    train: &Market,
    cfg: &RunConfig,
    gs: &GateSettings,
    build: Builder,
) -> Result<GateRow> {
    let mut s = build(&c.spec)?;
    let (rep, run, _) = backtest(s.as_mut(), train, cfg)?;
    let m = &rep.normal;
    let min_trades = c.min_trades.unwrap_or_else(|| {
        if m.avg_days_held.unwrap_or(0.0) <= gs.short_hold_days {
            gs.min_trades_short
        } else {
            gs.min_trades_long
        }
    });
    let mut row = GateRow {
        name: c.name.clone(),
        version_id: rep.version_id.clone(),
        spec: c.spec.clone(),
        stage: 0,
        stopped_at: String::new(),
        min_trades,
        training: rep.normal.clone(),
        training_double: rep.double.clone(),
        neighbors: vec![],
        gate: None,
        training_equity: equity(&run),
    };
    let fail = |row: &mut GateRow, why: String| row.stopped_at = why;
    if !c.fits {
        fail(&mut row, "fits: its ticker lacks the family's label".into());
        return Ok(row);
    }
    row.stage = 1;
    if m.total_return <= 0.0 {
        fail(&mut row, "profitable: lost money on training".into());
        return Ok(row);
    }
    row.stage = 2;
    if m.trades < min_trades {
        fail(
            &mut row,
            format!("enough trades: {} of {min_trades}", m.trades),
        );
        return Ok(row);
    }
    row.stage = 3;
    if m.profit_factor.unwrap_or(f64::INFINITY) < gs.min_profit_factor {
        fail(
            &mut row,
            format!(
                "profit factor: {:.2} under {}",
                m.profit_factor.unwrap_or(0.0),
                gs.min_profit_factor
            ),
        );
        return Ok(row);
    }
    row.stage = 4;
    let mut all = true;
    for (label, spec) in &c.neighbors {
        let mut n = build(spec)?;
        let (r, _, _) = backtest(n.as_mut(), train, cfg)?;
        let ok = r.normal.total_return > 0.0;
        all &= ok;
        row.neighbors.push(NeighborResult {
            label: label.clone(),
            version_id: r.version_id,
            total_return: r.normal.total_return,
            total_return_double_costs: r.double.total_return,
            profitable: ok,
        });
    }
    if !all {
        let bad: Vec<String> = row
            .neighbors
            .iter()
            .filter(|n| !n.profitable)
            .map(|n| n.label.clone())
            .collect();
        fail(
            &mut row,
            format!("neighbors: lost money with {}", bad.join("; ")),
        );
        return Ok(row);
    }
    row.stage = 5;
    row.stopped_at = "waiting for the gate test".into();
    Ok(row)
}

pub fn gate_test(
    prompt: &str,
    row: &mut GateRow,
    gate_market: impl FnOnce() -> Result<Market>,
    cfg: &RunConfig,
    gs: &GateSettings,
) -> Result<bool> {
    gate_test_with(prompt, row, gate_market, cfg, gs, &standard)
}

pub fn gate_test_with(
    prompt: &str,
    row: &mut GateRow,
    gate_market: impl FnOnce() -> Result<Market>,
    cfg: &RunConfig,
    gs: &GateSettings,
    build: Builder,
) -> Result<bool> {
    if row.stage != 5 {
        return Ok(false);
    }
    let spec = row.spec.clone();
    let (g, fresh) = gate_once(prompt, &row.name, &row.version_id, || {
        gate_result(&spec, &gate_market()?, cfg, build)
    })?;
    judge_gate(row, g, gs);
    Ok(fresh)
}

pub fn gate_result(
    spec: &RuleSpec,
    market: &Market,
    cfg: &RunConfig,
    build: Builder,
) -> Result<Value> {
    let mut s = build(spec)?;
    let (rep, run, _) = backtest(s.as_mut(), market, cfg)?;
    Ok(json!({"normal_costs": rep.normal, "double_costs": rep.double, "equity": equity(&run)}))
}

pub fn judge_gate(row: &mut GateRow, g: Value, gs: &GateSettings) {
    let ret = g["normal_costs"]["total_return"]
        .as_f64()
        .unwrap_or(f64::NAN);
    let dd = g["normal_costs"]["max_drawdown"]
        .as_f64()
        .unwrap_or(f64::NAN);
    let limit = gs.max_drawdown_multiple * row.training.max_drawdown;
    row.gate = Some(g);
    if ret > 0.0 && dd <= limit {
        row.stage = 6;
        row.stopped_at = "passed".into();
    } else if ret <= 0.0 {
        row.stopped_at = "gate test: lost money".into();
    } else {
        row.stopped_at = format!(
            "gate test: max drawdown {:.1}% deeper than {:.1}%",
            dd * 100.0,
            limit * 100.0
        );
    }
}

pub fn funnel_counts(rows: &[GateRow]) -> Vec<(String, usize)> {
    STAGES
        .iter()
        .enumerate()
        .map(|(i, s)| (s.to_string(), rows.iter().filter(|r| r.stage >= i).count()))
        .collect()
}
