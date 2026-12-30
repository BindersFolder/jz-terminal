use anyhow::{Context, Result, bail};
use backtest::account::{AccountRun, AccountSpec, account_market, run_account};
use backtest::bot1::{Ctx, gate_once};
use backtest::engine::Market;
use backtest::out::{cell, num, pct, ratio, write_csv, write_json, write_text};
use backtest::prices::PriceStore;
use backtest::{Window, guard};
use chrono::Utc;
use serde_json::{Value, json};
use strategies::filter::{BREADTH, FilterSpec, MarketFilter, VIX, breadth, vix_on_calendar};
use strategies::{MarketView, Strategy};

const NAME: &str = "VIX turns high while breadth is above half: core to safe for 5 days";

fn config_spec(ctx: &Ctx) -> Result<AccountSpec> {
    let before: Value = serde_json::from_str(
        &std::fs::read_to_string(ctx.path("results/bot1/05_account/before_locked.json"))
            .context("run Prompt 5 first")?,
    )?;
    Ok(serde_json::from_value(before["spec"].clone())?)
}

fn market(ctx: &Ctx, spec: &AccountSpec, w: Window) -> Result<Market> {
    let (mut sig, held) = spec.tickers();
    if !sig.contains(&ctx.bot1.market) {
        sig.push(ctx.bot1.market.clone());
    }
    let read: Vec<&str> = sig.iter().chain(&held).map(String::as_str).collect();
    let data = ctx.store.read(w, &read)?;
    let s: Vec<&str> = sig.iter().map(String::as_str).collect();
    let h: Vec<&str> = held.iter().map(String::as_str).collect();
    let m = account_market(&data, &s, &h)?;

    let fred = PriceStore::other_file(&ctx.settings, "data/fred.parquet", [VIX.to_string()])
        .read(w, &[VIX])?;
    let list = std::fs::read_to_string(ctx.path("results/bot1/04c_screener/stock_list.csv"))
        .context("the stock list from Prompt 4c is missing")?;
    let mut lines = list.lines();
    let header: Vec<&str> = lines.next().context("empty list")?.split(',').collect();
    let col = |n: &str| header.iter().position(|x| *x == n).expect("column");
    let (ti, ki, fi) = (col("ticker"), col("kept"), col("first"));
    let end = data.dates.end.to_string();
    let rows: Vec<Vec<&str>> = lines.map(|l| l.split(',').collect()).collect();
    let kept: Vec<String> = rows
        .iter()
        .filter(|r| r[ki] == "True")
        .map(|r| r[ti].to_string())
        .collect();
    let listed: Vec<&str> = rows
        .iter()
        .filter(|r| r[ki] == "True" && r[fi] <= end.as_str())
        .map(|r| r[ti])
        .collect();
    let stocks =
        PriceStore::other_file(&ctx.settings, "data/stocks.parquet", kept).read(w, &listed)?;
    let series: Vec<&[station_core::Bar]> = stocks.series.values().map(Vec::as_slice).collect();

    let mut bars = m.bars.clone();
    bars.insert(VIX.into(), vix_on_calendar(&fred.series[VIX], &m.dates));
    bars.insert(
        BREADTH.into(),
        breadth(&series, &m.dates, FilterSpec::default().line_days),
    );
    Market::new_with(m.window, m.dates.clone(), bars, m.unlock)
}

fn days_on(m: &Market, spec: FilterSpec) -> Result<Vec<chrono::NaiveDate>> {
    let (s, e) = m.span()?;
    let mut f = MarketFilter::new(spec);
    let mut on = vec![];
    for c in 0..e {
        let v = MarketView::new(&m.dates, &m.bars, c + 1);
        if !f.targets(&v).is_empty() && c + 1 >= s {
            on.push(m.dates[c + 1]);
        }
    }
    Ok(on)
}

fn summary(r: &AccountRun, d: &AccountRun) -> Value {
    json!({"normal_costs": r.metrics(), "double_costs": d.metrics(), "version_id": r.version_id})
}

fn both(spec: &AccountSpec, m: &Market) -> Result<(AccountRun, AccountRun)> {
    let r = run_account(spec, m)?;
    let mut d = spec.clone();
    d.costs = d.costs.times(2.0);
    Ok((r, run_account(&d, m)?))
}

fn training(ctx: &Ctx) -> Result<()> {
    let base = config_spec(ctx)?;
    let mut with = base.clone();
    with.filter = Some(FilterSpec::default());
    let m = market(ctx, &base, Window::Training)?;
    let factory =
        |_: &Market| -> Box<dyn Strategy> { Box::new(MarketFilter::new(FilterSpec::default())) };
    guard::ensure(&factory, &m, &ctx.path("results/bot1/lookahead_guard.json"))?;
    let (w0, w0d) = both(&base, &m)?;
    let (w1, w1d) = both(&with, &m)?;
    let on = days_on(&m, FilterSpec::default())?;
    let r0 = w0
        .metrics()
        .return_per_drawdown
        .unwrap_or(f64::NEG_INFINITY);
    let r1 = w1
        .metrics()
        .return_per_drawdown
        .unwrap_or(f64::NEG_INFINITY);
    let sec = ctx.path("results/bot1/05b_filter");
    write_json(&sec.join("runs/training_without.json"), &w0)?;
    write_json(&sec.join("runs/training_with.json"), &w1)?;
    let spy = &m.bars[&ctx.bot1.market];
    let (s, e) = m.span()?;
    let rows: Vec<Vec<String>> = (s..=e)
        .map(|i| {
            vec![
                m.dates[i].to_string(),
                spy[i].close.to_string(),
                on.contains(&m.dates[i]).to_string(),
                m.bars[VIX][i].close.to_string(),
                m.bars[BREADTH][i].close.to_string(),
            ]
        })
        .collect();
    write_csv(
        &sec.join("market_filter_days_training.csv"),
        &["date", "market_close", "filter_on", "vix", "breadth"],
        &rows,
    )?;
    let t = json!({
        "filter_version_id": MarketFilter::new(FilterSpec::default()).version_id(),
        "account_with_version_id": with.version_id()?, "account_without_version_id": base.version_id()?,
        "days_on_training": on.len(), "days_on_dates": on,
        "training_without": summary(&w0, &w0d), "training_with": summary(&w1, &w1d),
        "training_improves": r1 > r0,
    });
    write_json(&sec.join("training.json"), &t)?;
    println!(
        "training: days on {}, return/DD with {} vs without {}; improves: {}",
        on.len(),
        ratio(Some(r1)),
        ratio(Some(r0)),
        r1 > r0
    );
    Ok(())
}

fn gate(ctx: &Ctx) -> Result<()> {
    let sec = ctx.path("results/bot1/05b_filter");
    let t: Value = serde_json::from_str(
        &std::fs::read_to_string(sec.join("training.json")).context("run training first")?,
    )?;
    let base = config_spec(ctx)?;
    let mut with = base.clone();
    with.filter = Some(FilterSpec::default());
    let improves = t["training_improves"] == json!(true);
    let gate = if improves {
        let (g, fresh) = gate_once("P5b", NAME, &with.version_id()?, || {
            let m = market(ctx, &base, Window::GateTest)?;
            let (w0, w0d) = both(&base, &m)?;
            let (w1, w1d) = both(&with, &m)?;
            write_json(&sec.join("runs/gate_without.json"), &w0)?;
            write_json(&sec.join("runs/gate_with.json"), &w1)?;
            Ok(
                json!({"without": summary(&w0, &w0d), "with": summary(&w1, &w1d),
                      "days_on": days_on(&m, FilterSpec::default())?.len()}),
            )
        })?;
        if !fresh {
            println!("gate test already run: using the logged result");
        }
        Some(g)
    } else {
        None
    };
    let gv = |who: &str, c: &str, k: &str| gate.as_ref().and_then(|g| g[who][c][k].as_f64());
    let gate_pass = gate.as_ref().map(|_| {
        gv("with", "normal_costs", "total_return").is_some_and(|x| x > 0.0)
            && gv("with", "normal_costs", "max_drawdown").unwrap_or(f64::INFINITY)
                <= gv("without", "normal_costs", "max_drawdown").unwrap_or(0.0)
    });
    let passed = improves && gate_pass == Some(true);
    let tv = |who: &str, c: &str, k: &str| t[who][c][k].as_f64();

    let result = json!({"name": NAME, "rule": strategies_rule_text(), "training": t, "gate_test": gate,
                        "gate_test_pass": gate_pass, "passed": passed, "variations_tried": [],
                        "config_changed": false});
    write_json(&sec.join("result.json"), &result)?;
    let mut eq = vec![];
    for (win, file) in [("training", "training"), ("gate test", "gate")] {
        for who in ["without", "with"] {
            let Ok(text) = std::fs::read_to_string(sec.join(format!("runs/{file}_{who}.json")))
            else {
                continue;
            };
            let r: AccountRun = serde_json::from_str(&text)?;
            for (d, e) in r.dates.iter().zip(&r.equity) {
                eq.push(vec![d.to_string(), win.into(), who.into(), e.to_string()]);
            }
        }
    }
    write_csv(
        &sec.join("equity.csv"),
        &["date", "window", "account", "equity"],
        &eq,
    )?;

    let mut md = format!(
        "# A market filter (Bot 1 Prompt 5b)\n\nFilter version id `{}`; account with it `{}`, without it `{}`.\n\n## The rule\n\n{}\n\n\
         Breadth uses today's S&P 500 list from Prompt 4c, counting each stock from the day it has 200 closes, so it leans \
         toward companies that did well enough to be in the index now.\n\n## Numbers\n\nDays on in training: {}.\n\n\
         | window | account | return/yr | max DD | return/DD | return/yr at 2x costs |\n|---|---|---|---|---|---|\n",
        t["filter_version_id"].as_str().unwrap_or(""),
        t["account_with_version_id"].as_str().unwrap_or(""),
        t["account_without_version_id"].as_str().unwrap_or(""),
        strategies_rule_text(),
        t["days_on_training"]
    );
    for who in ["without", "with"] {
        let k = format!("training_{who}");
        md.push_str(&format!(
            "| training | {who} | {}% | {}% | {} | {}% |\n",
            pct(tv(&k, "normal_costs", "return_per_year").unwrap_or(f64::NAN)),
            pct(tv(&k, "normal_costs", "max_drawdown").unwrap_or(f64::NAN)),
            ratio(tv(&k, "normal_costs", "return_per_drawdown")),
            pct(tv(&k, "double_costs", "return_per_year").unwrap_or(f64::NAN))
        ));
    }
    for who in ["without", "with"] {
        if gate.is_none() {
            break;
        }
        md.push_str(&format!(
            "| gate test | {who} | {}% | {}% | {} | {}% |\n",
            pct(gv(who, "normal_costs", "return_per_year").unwrap_or(f64::NAN)),
            pct(gv(who, "normal_costs", "max_drawdown").unwrap_or(f64::NAN)),
            ratio(gv(who, "normal_costs", "return_per_drawdown")),
            pct(gv(who, "double_costs", "return_per_year").unwrap_or(f64::NAN))
        ));
    }
    md.push_str(&format!(
        "\nTraining return per drawdown improves: {improves}. Gate test: {}. Passed: {passed}. No variations were tried. \
         config/system.yaml is unchanged; it changes only with Jeszie's yes.\n\nDays on in training are in \
         results/bot1/05b_filter/training.json (days_on_dates).\n",
        match gate_pass { Some(true) => "pass", Some(false) => "fail", None => "not run (training did not improve)" }
    ));
    write_text(&ctx.path("reports/filter.md"), &md)?;

    let log = ctx.path("results/ideas_log.csv");
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| !l.contains(",P5b,"))
        .map(String::from)
        .collect();
    let cells = [
        Utc::now().to_rfc3339(),
        "P5b".into(),
        NAME.into(),
        t["account_with_version_id"].as_str().unwrap_or("").into(),
        "VIX-BREADTH-FILTER".into(),
        "account".into(),
        serde_json::to_string(&FilterSpec::default())?,
        if passed {
            "6"
        } else if improves {
            "5"
        } else {
            "0"
        }
        .into(),
        if passed {
            "gate test"
        } else if improves {
            "training"
        } else {
            "none"
        }
        .into(),
        if passed {
            "passed".into()
        } else if improves {
            "gate test failed".into()
        } else {
            "training return per drawdown did not improve".to_string()
        },
        String::new(),
        num(tv("training_with", "normal_costs", "total_return")),
        num(tv("training_with", "double_costs", "total_return")),
        num(tv("training_with", "normal_costs", "return_per_drawdown")),
        num(gv("with", "normal_costs", "total_return")),
        num(gv("with", "double_costs", "total_return")),
        num(gv("with", "normal_costs", "max_drawdown")),
        "n/a: account".into(),
        passed.to_string(),
    ];
    lines.push(cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(","));
    write_text(&log, &(lines.join("\n") + "\n"))?;

    println!(
        "FINGERPRINT P5b: rule=VIX high + breadth, days on in training={}, train return per DD={} vs {}, gate return/yr={}, gate max DD={}, passed={}",
        t["days_on_training"],
        ratio(tv("training_with", "normal_costs", "return_per_drawdown")),
        ratio(tv(
            "training_without",
            "normal_costs",
            "return_per_drawdown"
        )),
        gv("with", "normal_costs", "return_per_year")
            .map(|x| format!("{}%", pct(x)))
            .unwrap_or_else(|| "not run".into()),
        gv("with", "normal_costs", "max_drawdown")
            .map(|x| format!("{}%", pct(x)))
            .unwrap_or_else(|| "not run".into()),
        if passed { "yes" } else { "no" }
    );
    Ok(())
}

fn strategies_rule_text() -> String {
    let f = FilterSpec::default();
    format!(
        "At a close, VIX (FRED VIXCLS; a value counts from the next trading day after its date) turns high: that day's VIX is \
         above the median of its values in the {} calendar days before, and the day before it was not. If at the same close more \
         than {}% of the list's stocks close above their own {}-day line, the core holds its safe asset (GLD, held as GLDM) for \
         the next {} sessions, from the next open; a new trigger while it is on starts the count again. The sleeves are not touched.",
        f.vix_lookback_days,
        f.breadth_above * 100.0,
        f.line_days,
        f.hold_days
    )
}

fn main() -> Result<()> {
    let ctx = Ctx::load()?;
    match std::env::args().nth(1).as_deref() {
        Some("training") => training(&ctx),
        Some("gate") => gate(&ctx),
        _ => bail!("usage: bot1_filter training | gate"),
    }
}
