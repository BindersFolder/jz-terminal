use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use station_core::{Bot1Research, CostModel, Settings};
use strategies::Strategy;

use crate::engine::{Market, Run, RunConfig, Shares, Sizing};
use crate::funnel::{Candidate, FunnelConfig, FunnelRow, funnel};
use crate::out::{root, write_csv};
use crate::prices::{PriceStore, Window};

pub struct Ctx {
    pub root: PathBuf,
    pub settings: Settings,
    pub store: PriceStore,
    pub bot1: Bot1Research,
    pub money: f64,
    pub slot: f64,
    pub costs: CostModel,
}

impl Ctx {
    pub fn load() -> Result<Self> {
        let root = root();
        let settings = Settings::load(&root)?;
        let store = PriceStore::open(&settings);
        let bot1 = settings.research.bot1()?.clone();
        let money = *settings
            .system
            .paper_money
            .get("bot1")
            .context("config/system.yaml has no paper_money.bot1")?;
        let slot = settings.bot1_slot().context("no bot1 slot")?;
        let costs = settings.research.costs;
        Ok(Self {
            root,
            settings,
            store,
            bot1,
            money,
            slot,
            costs,
        })
    }

    pub fn market(&self, window: Window, tickers: &[&str]) -> Result<Market> {
        let data = self.store.read(window, tickers)?;
        Market::from_window(&data, tickers)
    }

    pub fn core_cfg(&self) -> RunConfig {
        RunConfig {
            start_cash: self.money,
            shares: Shares::Fractional,
            sizing: Sizing::Equity,
            costs: self.costs,
        }
    }

    pub fn sleeve_cfg(&self) -> RunConfig {
        RunConfig {
            start_cash: self.slot,
            shares: Shares::Fractional,
            sizing: Sizing::Fixed(self.slot),
            costs: self.costs,
        }
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateEntry {
    pub time: String,
    pub prompt: String,
    pub candidate: String,
    pub version_id: String,
    pub result: Value,
}

pub fn gate_log_path() -> PathBuf {
    root().join("results/bot1/gate_log.jsonl")
}

pub fn gate_log() -> Result<Vec<GateEntry>> {
    let p = gate_log_path();
    if !p.exists() {
        return Ok(vec![]);
    }
    std::fs::read_to_string(&p)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| Ok(serde_json::from_str(l)?))
        .collect()
}

pub fn gate_once(
    prompt: &str,
    candidate: &str,
    version_id: &str,
    run: impl FnOnce() -> Result<Value>,
) -> Result<(Value, bool)> {
    if let Some(e) = gate_log()?.into_iter().find(|e| e.version_id == version_id) {
        return Ok((e.result, false));
    }
    let result = run()?;
    let entry = GateEntry {
        time: Utc::now().to_rfc3339(),
        prompt: prompt.into(),
        candidate: candidate.into(),
        version_id: version_id.into(),
        result: result.clone(),
    };
    let p = gate_log_path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)?;
    writeln!(f, "{}", serde_json::to_string(&entry)?)?;
    f.sync_all()?;
    Ok((result, true))
}

pub fn equity_rows(run: &Run, label: &str) -> Vec<Vec<String>> {
    let mut peak = run.start_cash;
    run.dates
        .iter()
        .zip(&run.equity)
        .zip(&run.holdings)
        .map(|((d, e), h)| {
            peak = peak.max(*e);
            vec![
                d.to_string(),
                label.to_string(),
                e.to_string(),
                ((peak - e) / peak).to_string(),
                h.join(" "),
            ]
        })
        .collect()
}

pub fn save_equity(path: &std::path::Path, runs: &[(&Run, &str)]) -> Result<()> {
    let rows: Vec<Vec<String>> = runs.iter().flat_map(|(r, l)| equity_rows(r, l)).collect();
    write_csv(
        path,
        &["date", "window", "equity", "drawdown", "held"],
        &rows,
    )
}

pub fn funnel_stage(
    strategy: Box<dyn Strategy>,
    second: Option<Box<dyn Strategy>>,
    market: &Market,
    cfg: &RunConfig,
) -> Result<FunnelRow> {
    let fc = FunnelConfig {
        run: *cfg,
        random_sets: 1000,
        seed: 7,
    };
    let rows = funnel(vec![Candidate { strategy, second }], market, &fc)?;
    rows.into_iter().next().context("funnel row")
}

pub fn require_engine_check(ctx: &Ctx) -> Result<()> {
    let p = ctx.path("results/engine_check.json");
    let v: Value = serde_json::from_str(
        &std::fs::read_to_string(&p)
            .context("results/engine_check.json is missing: run Prompt 2")?,
    )?;
    if v["all_pass"] != Value::Bool(true) {
        bail!("results/engine_check.json does not pass: fix the backtester first");
    }
    Ok(())
}
