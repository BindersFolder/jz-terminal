use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use backtest::bot1::{Ctx, funnel_stage, gate_once, require_engine_check, save_equity};
use backtest::engine::{Market, Run, backtest};
use backtest::labels::{LabelSettings, annualized, correlation, on_market_days};
use backtest::metrics::{BARS_PER_YEAR, Metrics};
use backtest::out::{num, pct, ratio, write_csv, write_json, write_text};
use backtest::study::study;
use backtest::{Window, guard};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use strategies::Strategy;
use strategies::trend::{Line, TrendSwitch};

const LINE_DAYS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Training {
    engine: String,
    safe: String,
    version_id: String,
    trend_gaps: Vec<(String, Option<f64>)>,
    safe_candidates: Vec<Value>,
    core: Value,
    neighbors: Vec<Value>,
    neighbors_pass: bool,
    funnel: Value,
    guard: String,
}

fn neighbors() -> Vec<Line> {
    vec![
        Line::Sma(100),
        Line::Sma(150),
        Line::Sma(250),
        Line::Ema(200),
        Line::Cross {
            fast: 50,
            slow: 200,
        },
    ]
}

type Switch = (String, String, String);

fn switches(run: &Run) -> (Vec<Switch>, BTreeMap<String, f64>) {
    let mut out = vec![];
    for i in 1..run.holdings.len() {
        let (a, b) = (&run.holdings[i - 1], &run.holdings[i]);
        if a != b && !a.is_empty() {
            out.push((run.dates[i].to_string(), a.join(" "), b.join(" ")));
        }
    }
    let mut share: BTreeMap<String, f64> = BTreeMap::new();
    for h in &run.holdings {
        let k = if h.is_empty() {
            "nothing".into()
        } else {
            h.join(" ")
        };
        *share.entry(k).or_default() += 1.0 / run.holdings.len() as f64;
    }
    (out, share)
}

fn run_summary(normal: &Metrics, double: &Metrics, run: &Run) -> Value {
    let (sw, share) = switches(run);
    let years = run.equity.len() as f64 / BARS_PER_YEAR;
    json!({
        "normal_costs": normal,
        "double_costs": double,
        "switches": sw.len(),
        "switches_per_year": sw.len() as f64 / years,
        "switch_dates": sw.iter().map(|(d, a, b)| json!({"open": d, "from": a, "to": b})).collect::<Vec<_>>(),
        "time_share": share,
        "equity": run.dates.iter().zip(&run.equity).zip(&run.holdings)
            .map(|((d, e), h)| json!([d.to_string(), e, h.join(" ")])).collect::<Vec<_>>(),
    })
}

fn training(ctx: &Ctx) -> Result<()> {
    require_engine_check(ctx)?;
    let b = &ctx.bot1;
    let all: Vec<&str> = ctx
        .settings
        .research
        .study_tickers
        .iter()
        .map(String::as_str)
        .collect();
    let data = ctx.store.read(Window::Training, &all)?;
    let labels = LabelSettings::standard(data.dates);

    let st = study(
        &data.series,
        &ctx.settings.research.study_tickers,
        &b.market,
        &b.cash,
        &labels,
    );
    let gaps: Vec<(String, Option<f64>)> = b
        .engine_candidates
        .iter()
        .map(|t| {
            let p = st
                .profiles
                .iter()
                .find(|p| &p.ticker == t)
                .expect("profile");
            (t.clone(), p.trend_gap)
        })
        .collect();
    let engine = gaps
        .iter()
        .filter_map(|(t, g)| g.map(|g| (t.clone(), g)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .context("no trend gaps")?
        .0;

    let mkt = &data.series[&b.market];
    let eng_days = on_market_days(&data.series[&engine], mkt, LINE_DAYS, &data.dates);
    let mut safes = vec![];
    for t in &b.safe_candidates {
        let d = on_market_days(&data.series[t], mkt, LINE_DAYS, &data.dates);
        let ret = annualized(d.dates.iter().enumerate().filter_map(|(i, day)| {
            let j = eng_days.dates.binary_search(day).ok()?;
            (!eng_days.uptrend[j]).then_some(d.ret[i])
        }));
        let corr = correlation(&d, &eng_days);
        safes.push((t.clone(), ret, corr));
    }
    let cash_ret = safes.iter().find(|s| s.0 == b.cash).and_then(|s| s.1);
    let safe = safes
        .iter()
        .filter(|(_, r, c)| c.is_some_and(|c| c < 0.5) && r.is_some())
        .filter(|(_, r, _)| r.zip(cash_ret).is_some_and(|(r, cr)| r > cr))
        .max_by(|a, b| a.1.unwrap().total_cmp(&b.1.unwrap()))
        .map(|s| s.0.clone())
        .unwrap_or_else(|| b.cash.clone());
    let safe_rows: Vec<Value> = safes
        .iter()
        .map(|(t, r, c)| {
            json!({"ticker": t, "return_on_engine_downtrend_days": r, "correlation_with_engine": c,
                   "eligible": c.is_some_and(|c| c < 0.5), "picked": *t == safe})
        })
        .collect();

    let second_engine = gaps
        .iter()
        .filter(|(t, g)| *t != engine && g.is_some())
        .max_by(|a, b| a.1.unwrap().total_cmp(&b.1.unwrap()))
        .map(|g| g.0.clone())
        .context("no second engine")?;
    let tick: Vec<&str> = {
        let mut v = vec![engine.as_str(), safe.as_str(), second_engine.as_str()];
        v.dedup();
        v
    };
    let market = Market::from_window(&data, &tick)?;
    let cfg = ctx.core_cfg();
    let (e2, s2) = (engine.clone(), safe.clone());
    let factory = move |_: &Market| -> Box<dyn Strategy> {
        Box::new(TrendSwitch::new(&e2, &s2, Line::Sma(LINE_DAYS)))
    };
    let guard_cache = ctx.path("results/bot1/lookahead_guard.json");
    let ran = guard::ensure(&factory, &market, &guard_cache)?;
    let mut core = TrendSwitch::new(&engine, &safe, Line::Sma(LINE_DAYS));
    let version_id = core.version_id();
    let (rep, run, _) = backtest(&mut core, &market, &cfg)?;
    let core_v = run_summary(&rep.normal, &rep.double, &run);

    let mut nb = vec![];
    let mut all_pass = true;
    for line in neighbors() {
        let (e3, s3) = (engine.clone(), safe.clone());
        let f =
            move |_: &Market| -> Box<dyn Strategy> { Box::new(TrendSwitch::new(&e3, &s3, line)) };
        guard::ensure(&f, &market, &guard_cache)?;
        let mut s = TrendSwitch::new(&engine, &safe, line);
        let (r, _, _) = backtest(&mut s, &market, &cfg)?;
        let pass = r.normal.total_return > 0.0;
        all_pass &= pass;
        nb.push(json!({"line": line.label(), "version_id": r.version_id,
                       "normal_costs": r.normal, "double_costs": r.double, "makes_money": pass}));
    }

    let fr = funnel_stage(
        Box::new(TrendSwitch::new(&engine, &safe, Line::Sma(LINE_DAYS))),
        Some(Box::new(TrendSwitch::new(
            &second_engine,
            &safe,
            Line::Sma(LINE_DAYS),
        ))),
        &market,
        &cfg,
    )?;

    let t = Training {
        engine: engine.clone(),
        safe: safe.clone(),
        version_id,
        trend_gaps: gaps,
        safe_candidates: safe_rows,
        core: core_v,
        neighbors: nb,
        neighbors_pass: all_pass,
        funnel: json!({"stage": fr.stage, "stopped_at": fr.stopped_at, "second_engine": second_engine, "row": fr}),
        guard: if ran {
            "checked now".into()
        } else {
            "passed before, code unchanged".into()
        },
    };
    write_json(&ctx.path("results/bot1/03_core/training.json"), &t)?;
    save_equity(
        &ctx.path("results/bot1/03_core/equity_training.csv"),
        &[(&run, "training")],
    )?;
    println!(
        "training: engine {engine}, safe {safe}, return/yr {}%, max DD {}%, switches {}, neighbors {}, funnel stage {} ({})",
        pct(rep.normal.return_per_year),
        pct(rep.normal.max_drawdown),
        t.core["switches"],
        if all_pass { "pass" } else { "fail" },
        fr.stage,
        fr.stopped_at
    );
    Ok(())
}

fn gate(ctx: &Ctx, make_final: bool) -> Result<()> {
    let t: Training = serde_json::from_str(
        &std::fs::read_to_string(ctx.path("results/bot1/03_core/training.json"))
            .context("run `bot1_core training` first")?,
    )?;
    let (engine, safe) = (t.engine.clone(), t.safe.clone());
    let cfg = ctx.core_cfg();
    let tm = |v: &Value, k: &str| v["normal_costs"][k].as_f64().unwrap_or(f64::NAN);

    let gate = if t.neighbors_pass {
        let (g, fresh) = gate_once("P3", "core", &t.version_id, || {
            let market = ctx.market(Window::GateTest, &[&engine, &safe])?;
            let mut core = TrendSwitch::new(&engine, &safe, Line::Sma(LINE_DAYS));
            let (rep, run, _) = backtest(&mut core, &market, &cfg)?;
            Ok(run_summary(&rep.normal, &rep.double, &run))
        })?;
        if !fresh {
            println!(
                "gate test already run for {}: using the logged result",
                t.version_id
            );
        }
        Some(g)
    } else {
        None
    };
    let gate_pass = gate.as_ref().map(|g| tm(g, "total_return") > 0.0);
    let passed = t.neighbors_pass && gate_pass == Some(true);

    if passed && make_final {
        write_core_config(ctx, &engine, &safe)?;
    } else if passed {
        println!(
            "passed; nothing saved to config/system.yaml (run `bot1_core gate --final` to make it the core)"
        );
    }

    let core_json = json!({
        "version_id": t.version_id,
        "rule": format!("hold {engine} while it closes above its {LINE_DAYS}-day line, otherwise {safe}, trading at the next open"),
        "engine": engine, "safe": safe, "line_days": LINE_DAYS,
        "trend_gaps": t.trend_gaps,
        "safe_candidates": t.safe_candidates,
        "training": t.core,
        "neighbors": t.neighbors,
        "neighbors_pass": t.neighbors_pass,
        "gate_test": gate,
        "gate_test_pass": gate_pass,
        "funnel_stage": t.funnel,
        "passed": passed,
        "saved_to_config": passed,
        "look_ahead_guard": t.guard,
        "sources": {"trend_gaps": "results/asset_profiles.csv, column trend_gap, row per ticker",
                    "gate_test": "results/bot1/gate_log.jsonl, row with this version_id"},
    });
    write_json(&ctx.path("results/core.json"), &core_json)?;

    let sec = ctx.path("results/bot1/03_core");
    write_csv(
        &sec.join("trend_gaps.csv"),
        &["ticker", "trend_gap", "picked"],
        &t.trend_gaps
            .iter()
            .map(|(k, g)| vec![k.clone(), num(*g), (*k == engine).to_string()])
            .collect::<Vec<_>>(),
    )?;
    write_csv(
        &sec.join("safe_candidates.csv"),
        &[
            "ticker",
            "return_on_engine_downtrend_days",
            "correlation_with_engine",
            "eligible",
            "picked",
        ],
        &t.safe_candidates
            .iter()
            .map(|s| {
                vec![
                    s["ticker"].as_str().unwrap_or("").into(),
                    num(s["return_on_engine_downtrend_days"].as_f64()),
                    num(s["correlation_with_engine"].as_f64()),
                    s["eligible"].to_string(),
                    s["picked"].to_string(),
                ]
            })
            .collect::<Vec<_>>(),
    )?;
    let mut nrows = vec![vec![
        format!("{LINE_DAYS}-day line (core)"),
        t.version_id.clone(),
        tm(&t.core, "total_return").to_string(),
        t.core["double_costs"]["total_return"].to_string(),
        tm(&t.core, "return_per_drawdown").to_string(),
    ]];
    for n in &t.neighbors {
        nrows.push(vec![
            n["line"].as_str().unwrap_or("").into(),
            n["version_id"].as_str().unwrap_or("").into(),
            tm(n, "total_return").to_string(),
            n["double_costs"]["total_return"].to_string(),
            tm(n, "return_per_drawdown").to_string(),
        ]);
    }
    write_csv(
        &sec.join("neighbors.csv"),
        &[
            "line",
            "version_id",
            "train_total_return",
            "train_total_return_double_costs",
            "train_return_per_drawdown",
        ],
        &nrows,
    )?;
    let mut eq_rows = vec![];
    for (label, v) in [("training", Some(&t.core)), ("gate test", gate.as_ref())] {
        let Some(v) = v else { continue };
        let mut peak = f64::MIN;
        for row in v["equity"].as_array().into_iter().flatten() {
            let e = row[1].as_f64().unwrap_or(f64::NAN);
            peak = peak.max(e).max(ctx.money);
            eq_rows.push(vec![
                row[0].as_str().unwrap_or("").into(),
                label.into(),
                e.to_string(),
                ((peak - e) / peak).to_string(),
                row[2].as_str().unwrap_or("").into(),
            ]);
        }
    }
    write_csv(
        &sec.join("equity.csv"),
        &["date", "window", "equity", "drawdown", "held"],
        &eq_rows,
    )?;
    let mut crows = vec![];
    for (label, v) in [("training", Some(&t.core)), ("gate test", gate.as_ref())] {
        let Some(v) = v else { continue };
        for c in ["normal_costs", "double_costs"] {
            crows.push(vec![
                label.into(),
                c.into(),
                v[c]["return_per_year"].to_string(),
                v[c]["max_drawdown"].to_string(),
                v[c]["return_per_drawdown"].to_string(),
                v[c]["costs_paid"].to_string(),
            ]);
        }
    }
    write_csv(
        &sec.join("cost_check.csv"),
        &[
            "window",
            "costs",
            "return_per_year",
            "max_drawdown",
            "return_per_drawdown",
            "costs_paid",
        ],
        &crows,
    )?;

    let g = |k: &str| gate.as_ref().map(|g| tm(g, k));
    let mut md = format!(
        "# The core (Bot 1 Prompt 3)\n\nRule: hold {engine} while it closes above its {LINE_DAYS}-day line, otherwise {safe}, trading at the next open. Version id `{}`.\n\n\
         | window | return/yr | max DD | return/DD | return/yr at 2x costs | max DD at 2x costs | switches |\n|---|---|---|---|---|---|---|\n",
        t.version_id
    );
    for (label, v) in [("training", Some(&t.core)), ("gate test", gate.as_ref())] {
        let Some(v) = v else { continue };
        md.push_str(&format!(
            "| {label} | {}% | {}% | {} | {}% | {}% | {} |\n",
            pct(tm(v, "return_per_year")),
            pct(tm(v, "max_drawdown")),
            ratio(v["normal_costs"]["return_per_drawdown"].as_f64()),
            pct(v["double_costs"]["return_per_year"]
                .as_f64()
                .unwrap_or(f64::NAN)),
            pct(v["double_costs"]["max_drawdown"]
                .as_f64()
                .unwrap_or(f64::NAN)),
            v["switches"]
        ));
    }
    md.push_str(&format!(
        "\nNeighbors all make money on training: {}. Gate test makes money: {}. Funnel stage reached (project funnel, reported only): {} ({}).\n\nSources: results/core.json; gate test row in results/bot1/gate_log.jsonl by version id.\n",
        t.neighbors_pass,
        gate_pass.map(|x| x.to_string()).unwrap_or_else(|| "not run".into()),
        t.funnel["stage"],
        t.funnel["stopped_at"].as_str().unwrap_or("")
    ));
    write_text(&ctx.path("reports/core.md"), &md)?;

    println!(
        "FINGERPRINT P3: engine={engine}, safe={safe}, train return/yr={}%, train max DD={}%, gate return/yr={}%, gate max DD={}%, train switches={}, neighbors={}, gate test={}",
        pct(tm(&t.core, "return_per_year")),
        pct(tm(&t.core, "max_drawdown")),
        g("return_per_year")
            .map(pct)
            .unwrap_or_else(|| "n/a".into()),
        g("max_drawdown").map(pct).unwrap_or_else(|| "n/a".into()),
        t.core["switches"],
        if t.neighbors_pass { "pass" } else { "fail" },
        match gate_pass {
            Some(true) => "pass",
            Some(false) => "fail",
            None => "not run",
        }
    );
    if !passed {
        let step = if !t.neighbors_pass {
            "step 4 (neighbors)"
        } else {
            "step 5 (gate test)"
        };
        bail!("the core failed {step}; nothing saved to config/system.yaml");
    }
    Ok(())
}

fn write_core_config(ctx: &Ctx, engine: &str, safe: &str) -> Result<()> {
    let path = ctx.path("config/system.yaml");
    let text = std::fs::read_to_string(&path)?;
    let line = format!("  core: {{engine: {engine}, safe: {safe}, line_days: {LINE_DAYS}}}");
    let new = if let Some(pos) = text.find("\nbot1:\n") {
        let (head, tail) = text.split_at(pos + "\nbot1:\n".len());
        let rest: Vec<&str> = tail.lines().filter(|l| !l.starts_with("  core:")).collect();
        format!("{head}{line}\n{}\n", rest.join("\n")).replace("\n\n\n", "\n\n")
    } else {
        format!(
            "{}\n\n# Bot 1's rules, written by its research prompts. Sources under results/bot1/.\nbot1:\n{line}\n",
            text.trim_end()
        )
    };
    std::fs::write(&path, new)?;
    Ok(())
}

fn main() -> Result<()> {
    let ctx = Ctx::load()?;
    match std::env::args().nth(1).as_deref() {
        Some("training") => training(&ctx),
        Some("gate") => match std::env::args().nth(2).as_deref() {
            None => gate(&ctx, false),
            Some("--final") => gate(&ctx, true),
            Some(other) => bail!("unknown argument {other}: usage: bot1_core gate [--final]"),
        },
        _ => bail!("usage: bot1_core training | gate [--final]"),
    }
}
