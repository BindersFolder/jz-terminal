use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use backtest::bot1::Ctx;
use backtest::engine::{Market, Run, backtest};
use backtest::gates::{
    GateCandidate, GateRow, GateSettings, STAGES, gate_test_with, training_gates_with,
};
use backtest::out::{cell, num, pct, ratio, write_csv, write_json, write_text};
use backtest::prices::{PriceStore, WindowData};
use backtest::{Window, guard};
use chrono::Utc;
use serde_json::{Value, json};
use strategies::Strategy;
use strategies::rules::RuleSpec;
use strategies::screener::{self, Screener};

const MAX_PARTS: usize = 10;
const MIN_PARTS: usize = 3;
const PART_PRICE_MULTIPLE: f64 = 3.0;
const MIN_TRADES: usize = 30;
const NAME: &str = "S&P 500 8% dip screener";

struct List {
    rows: Vec<BTreeMap<String, String>>,
}

impl List {
    fn load(ctx: &Ctx) -> Result<Self> {
        let text = std::fs::read_to_string(ctx.path("results/bot1/04c_screener/stock_list.csv"))
            .context("run tools/download_stocks.py first")?;
        let mut lines = text.lines();
        let header: Vec<String> = lines
            .next()
            .context("empty list")?
            .split(',')
            .map(String::from)
            .collect();
        let rows = lines
            .map(|l| {
                header
                    .iter()
                    .cloned()
                    .zip(l.split(',').map(String::from))
                    .collect()
            })
            .collect();
        Ok(Self { rows })
    }
    fn kept(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r["kept"] == "True")
            .map(|r| r["ticker"].clone())
            .collect()
    }
    fn listed_by(&self, day: &str) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r["kept"] == "True" && r["first"].as_str() <= day)
            .map(|r| r["ticker"].clone())
            .collect()
    }
    fn field(&self, k: &str) -> String {
        self.rows.first().map(|r| r[k].clone()).unwrap_or_default()
    }
}

fn window_data(ctx: &Ctx, list: &List, w: Window) -> Result<(WindowData, Vec<String>)> {
    let end = match w {
        Window::Training => ctx.settings.research.windows.training.end,
        Window::GateTest => ctx.settings.research.windows.gate_test.end,
        Window::LockedTest => bail!("the screener never reads the locked test"),
    };
    let stocks = list.listed_by(&end.to_string());
    let store = PriceStore::other_file(&ctx.settings, "data/stocks.parquet", list.kept());
    let read: Vec<&str> = stocks.iter().map(String::as_str).collect();
    let mut data = store.read(w, &read)?;
    let mkt = ctx.store.read(w, &[&ctx.bot1.market])?;
    data.series.insert(
        ctx.bot1.market.clone(),
        mkt.series[&ctx.bot1.market].clone(),
    );
    Ok((data, stocks))
}

fn market(ctx: &Ctx, data: &WindowData, stocks: &[String]) -> Result<Market> {
    let t: Vec<&str> = stocks.iter().map(String::as_str).collect();
    Market::padded(data, &ctx.bot1.market, &t)
}

fn spec(parts: usize) -> RuleSpec {
    let mut p = screener::defaults();
    p.insert("parts".into(), parts as f64);
    RuleSpec::new(screener::FAMILY, "S&P 500 today", p)
}

fn steps() -> Vec<(&'static str, f64)> {
    vec![
        ("dip", 0.02),
        ("avg_days", 5.0),
        ("line_days", 50.0),
        ("trend_days", 20.0),
        ("hold_days", 2.0),
    ]
}

fn rules_text(s: &RuleSpec) -> String {
    let p = |k: &str| s.params[k];
    format!(
        "{NAME}: at each close, a stock on today's S&P 500 list passes when its close is at least {}% under its {}-day simple \
         average, it closes above its {}-day line, and its close is above the close {} days earlier. Buy passing stocks at the \
         next open, one part each; sell each at the next open after its {}th close in the trade. The slot is split into {} \
         equal parts; when more pass than there are free parts, take the ones furthest under their average.",
        p("dip") * 100.0,
        p("avg_days"),
        p("line_days"),
        p("trend_days"),
        p("hold_days"),
        p("parts")
    )
}

fn training(ctx: &Ctx) -> Result<()> {
    let list = List::load(ctx)?;
    let (data, stocks) = window_data(ctx, &list, Window::Training)?;
    let last = data.dates.end;
    let mut closes: Vec<f64> = stocks
        .iter()
        .filter_map(|t| {
            data.series[t]
                .last()
                .filter(|x| x.date == last)
                .map(|x| x.close)
        })
        .collect();
    closes.sort_by(|a, b| a.total_cmp(b));
    let n = closes.len();
    let median = if n % 2 == 1 {
        closes[n / 2]
    } else {
        0.5 * (closes[n / 2 - 1] + closes[n / 2])
    };
    let min_part = PART_PRICE_MULTIPLE * median;
    let parts = ((ctx.slot / min_part).floor() as usize).min(MAX_PARTS);
    let needed_money = MIN_PARTS as f64 * min_part / ctx.settings.research.slot_fraction;
    let step3 = json!({"median_share_price": median, "at": last, "part_must_be_at_least": min_part,
                       "slot": ctx.slot, "parts": parts, "starting_money_needed_for_3_parts": needed_money});
    println!(
        "step 3: median ${median:.2}, part at least ${min_part:.2}, {parts} part(s) of the ${:.2} slot",
        ctx.slot
    );
    if parts < MIN_PARTS {
        write_json(
            &ctx.path("results/bot1/04c_screener/training.json"),
            &json!({"step3": step3, "stopped": true}),
        )?;
        bail!("fewer than 3 parts: this screener needs starting money of ${needed_money:.2}");
    }
    let sp = spec(parts);
    let m = market(ctx, &data, &stocks)?;
    let build_stocks = stocks.clone();
    let build = move |s: &RuleSpec| -> Result<Box<dyn Strategy>> {
        Ok(Box::new(Screener::from_params(
            build_stocks.clone(),
            &s.params,
        )?))
    };
    let s2 = sp.clone();
    let b2 = build.clone();
    let factory = move |_: &Market| -> Box<dyn Strategy> { b2(&s2).expect("rule") };
    guard::ensure(&factory, &m, &ctx.path("results/bot1/lookahead_guard.json"))?;
    let c = GateCandidate {
        name: NAME.into(),
        spec: sp.clone(),
        fits: true,
        min_trades: Some(MIN_TRADES),
        neighbors: GateCandidate::step_neighbors(&sp, &steps()),
    };
    let row = training_gates_with(&c, &m, &ctx.sleeve_cfg(), &GateSettings::default(), &build)?;
    let (_, run, _) = backtest(build(&sp)?.as_mut(), &m, &ctx.sleeve_cfg())?;
    write_json(
        &ctx.path("results/bot1/04c_screener/training_run.json"),
        &run,
    )?;
    println!(
        "training: stage {} ({}), {} trades",
        row.stage, row.stopped_at, row.training.trades
    );
    write_json(
        &ctx.path("results/bot1/04c_screener/training.json"),
        &json!({"step3": step3, "stopped": false, "stocks": stocks, "row": row}),
    )?;
    Ok(())
}

fn gate(ctx: &Ctx) -> Result<()> {
    let list = List::load(ctx)?;
    let t: Value = serde_json::from_str(
        &std::fs::read_to_string(ctx.path("results/bot1/04c_screener/training.json"))
            .context("run `bot1_screener training` first")?,
    )?;
    let step3 = t["step3"].clone();
    let mut row: GateRow = serde_json::from_value(t["row"].clone())?;
    let cfg = ctx.sleeve_cfg();
    let sec = ctx.path("results/bot1/04c_screener");
    if row.stage == 5 {
        let (gdata, gs_list) = window_data(ctx, &list, Window::GateTest)?;
        let gm = market(ctx, &gdata, &gs_list)?;
        let build = move |s: &RuleSpec| -> Result<Box<dyn Strategy>> {
            Ok(Box::new(Screener::from_params(gs_list.clone(), &s.params)?))
        };
        let fresh = gate_test_with(
            "P4c",
            &mut row,
            || Ok(gm.clone()),
            &cfg,
            &GateSettings::default(),
            &build,
        )?;
        if fresh {
            let (_, run, _) = backtest(build(&row.spec)?.as_mut(), &gm, &cfg)?;
            write_json(&sec.join("gate_run.json"), &run)?;
        }
        println!(
            "gate test{}: {}",
            if fresh { "" } else { " (logged result)" },
            row.stopped_at
        );
    }
    let passed = row.passed();
    if passed {
        bail!(
            "the screener passed its gates: the account check (step 5) is not built yet; nothing was changed"
        );
    }

    let g = |c: &str, k: &str| row.gate.as_ref().and_then(|v| v[c][k].as_f64());
    let summary = json!({
        "name": NAME, "version_id": row.version_id, "rules": rules_text(&row.spec), "spec": row.spec,
        "step3": step3, "stage": row.stage, "last_gate_passed": STAGES[row.stage], "stopped_at": row.stopped_at,
        "training": row.training, "training_double_costs": row.training_double, "neighbors": row.neighbors,
        "gate_test": row.gate, "improves_account": null,
        "list_source": list.field("source"), "list_date": list.field("list_date"), "stocks": list.kept().len(),
        "funnel_stage": "not run: the project funnel takes one rule on one ticker with a second ticker; this screener spans the list",
    });
    write_json(&sec.join("summary.json"), &summary)?;

    let tr: Run = serde_json::from_str(&std::fs::read_to_string(sec.join("training_run.json"))?)?;
    let gr: Option<Run> = std::fs::read_to_string(sec.join("gate_run.json"))
        .ok()
        .and_then(|x| serde_json::from_str(&x).ok());
    let mut held = vec![];
    let mut eq = vec![];
    for (label, r) in [("training", Some(&tr)), ("gate test", gr.as_ref())] {
        let Some(r) = r else { continue };
        for ((d, e), h) in r.dates.iter().zip(&r.equity).zip(&r.holdings) {
            eq.push(vec![d.to_string(), label.into(), e.to_string()]);
            held.push(vec![d.to_string(), label.into(), h.join(" ")]);
        }
    }
    write_csv(&sec.join("equity.csv"), &["date", "window", "equity"], &eq)?;
    write_csv(
        &sec.join("held.csv"),
        &["date", "window", "stocks_held"],
        &held,
    )?;

    let m = &row.training;
    let mut md = format!(
        "# A screener sleeve (Bot 1 Prompt 4c)\n\nVersion id `{}`.\n\n## The rule\n\n{}\n\n## The list\n\n{} stocks from today's \
         S&P 500 list ({}, read {}), in data/stocks.parquet; stocks with bad or missing bars were left out whole \
         (results/bot1/04c_screener/stock_list.csv). A stock is in a window's test only if it had started trading by that \
         window's end.\n\n**Today's list is not the list from the past**, so a test on it looks better than real life: it \
         holds only the companies that did well enough to be in the index now.\n\n## Step 3\n\nMedian share price on {}: ${:.2}. \
         A part must be at least 3 times that, ${:.2}; the ${:.2} slot makes {} parts.\n\n## Funnel\n\n",
        row.version_id,
        rules_text(&row.spec),
        list.kept().len(),
        list.field("source"),
        list.field("list_date"),
        step3["at"].as_str().unwrap_or(""),
        step3["median_share_price"].as_f64().unwrap_or(0.0),
        step3["part_must_be_at_least"].as_f64().unwrap_or(0.0),
        ctx.slot,
        step3["parts"]
    );
    for (i, s) in STAGES.iter().enumerate() {
        md.push_str(&format!("- {s}: {}\n", if row.stage >= i { 1 } else { 0 }));
    }
    md.push_str(&format!(
        "\nStopped at: {}.\n\nTraining: {} trades (needs {MIN_TRADES}), win rate {}%, profit factor {}, return/yr {}% ({}% at double costs), \
         max DD {}%, costs ${:.2}.\n",
        row.stopped_at, m.trades, pct(m.win_rate.unwrap_or(0.0)), ratio(m.profit_factor), pct(m.return_per_year),
        pct(row.training_double.return_per_year), pct(m.max_drawdown), m.costs_paid
    ));
    if !row.neighbors.is_empty() {
        md.push_str("\nNeighbors on training (total return, normal and double costs):\n\n");
        for n in &row.neighbors {
            md.push_str(&format!(
                "- {}: {}% ({}%)\n",
                n.label,
                pct(n.total_return),
                pct(n.total_return_double_costs)
            ));
        }
    }
    if row.gate.is_some() {
        md.push_str(&format!(
            "\nGate test: return/yr {}% ({}% at double costs), max DD {}%.\n",
            g("normal_costs", "return_per_year")
                .map(pct)
                .unwrap_or_default(),
            g("double_costs", "return_per_year")
                .map(pct)
                .unwrap_or_default(),
            g("normal_costs", "max_drawdown")
                .map(pct)
                .unwrap_or_default()
        ));
    }
    md.push_str("\nThe account check (step 5) runs only for a screener that passes every gate. config/system.yaml is unchanged.\n");
    write_text(&ctx.path("reports/screener.md"), &md)?;

    let log = ctx.path("results/ideas_log.csv");
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| !l.contains(&row.version_id) && !l.contains(",P4c,"))
        .map(String::from)
        .collect();
    let cells = [
        Utc::now().to_rfc3339(),
        "P4c".into(),
        NAME.into(),
        row.version_id.clone(),
        screener::FAMILY.into(),
        "S&P 500 today".into(),
        serde_json::to_string(&row.spec.params)?,
        row.stage.to_string(),
        STAGES[row.stage].into(),
        row.stopped_at.clone(),
        m.trades.to_string(),
        m.total_return.to_string(),
        row.training_double.total_return.to_string(),
        num(m.return_per_drawdown),
        num(g("normal_costs", "total_return")),
        num(g("double_costs", "total_return")),
        num(g("normal_costs", "max_drawdown")),
        "not run".into(),
        passed.to_string(),
    ];
    lines.push(cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(","));
    write_text(&log, &(lines.join("\n") + "\n"))?;

    println!(
        "FINGERPRINT P4c: stocks={}, rule=S&P 500 8% dip, parts={}, training trades={}, passed gates=no, improves account=no",
        list.kept().len(),
        step3["parts"],
        m.trades,
    );
    Ok(())
}

fn main() -> Result<()> {
    let ctx = Ctx::load()?;
    match std::env::args().nth(1).as_deref() {
        Some("training") => training(&ctx),
        Some("gate") => gate(&ctx),
        _ => bail!("usage: bot1_screener training | gate"),
    }
}
