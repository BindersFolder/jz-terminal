use anyhow::{Context, Result, bail};
use backtest::bot1::{Ctx, funnel_stage, require_engine_check};
use backtest::engine::Market;
use backtest::gates::{
    GateCandidate, GateRow, GateSettings, funnel_counts, gate_test, training_gates,
};
use backtest::labels::{LabelSettings, keeps_going, snaps_back};
use backtest::out::{num, pct, ratio, write_csv, write_json, write_text};
use backtest::{Window, guard};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use strategies::rules::RuleSpec;
use strategies::sleeves::{Breakout, DipBuy};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Row {
    gate: GateRow,
    family: String,
    ticker: String,
    labels: Vec<String>,
    funnel_stage: u8,
    funnel_stopped_at: String,
}

fn candidates(ticker: &str, kg: bool, sb: bool) -> Vec<GateCandidate> {
    let dip = RuleSpec::new(DipBuy::FAMILY, ticker, DipBuy::defaults());
    let brk = RuleSpec::new(Breakout::FAMILY, ticker, Breakout::defaults());
    vec![
        GateCandidate {
            name: format!("{ticker} dip-buy"),
            fits: sb,
            min_trades: Some(15),
            neighbors: vec![
                ("RSI(2) below 5".into(), dip.with("rsi_below", 5.0)),
                ("RSI(2) below 15".into(), dip.with("rsi_below", 15.0)),
                (
                    "exit above the 3-day average".into(),
                    dip.with("exit_above_avg_days", 3.0),
                ),
                (
                    "exit above the 10-day average".into(),
                    dip.with("exit_above_avg_days", 10.0),
                ),
            ],
            spec: dip,
        },
        GateCandidate {
            name: format!("{ticker} breakout"),
            fits: kg,
            min_trades: Some(6),
            neighbors: vec![
                ("20-day high".into(), brk.with("high_days", 20.0)),
                ("100-day high".into(), brk.with("high_days", 100.0)),
                ("10-day low exit".into(), brk.with("low_days", 10.0)),
                ("50-day low exit".into(), brk.with("low_days", 50.0)),
            ],
            spec: brk,
        },
    ]
}

fn training(ctx: &Ctx) -> Result<()> {
    require_engine_check(ctx)?;
    let b = &ctx.bot1;
    let sleeve_tickers = ctx.settings.research.sleeve_tickers()?;
    let mut read: Vec<&str> = sleeve_tickers.iter().map(String::as_str).collect();
    if !read.contains(&b.market.as_str()) {
        read.push(&b.market);
    }
    let data = ctx.store.read(Window::Training, &read)?;
    let labels = LabelSettings::standard(data.dates);
    let cfg = ctx.sleeve_cfg();
    let gs = GateSettings::default();

    let mkt = Market::from_window(&data, &[&b.market])?;
    let cache = ctx.path("results/bot1/lookahead_guard.json");
    for family in [DipBuy::FAMILY, Breakout::FAMILY] {
        let params = if family == DipBuy::FAMILY {
            DipBuy::defaults()
        } else {
            Breakout::defaults()
        };
        let spec = RuleSpec::new(family, &b.market, params);
        let f = move |_: &Market| spec.build().expect("rule");
        guard::ensure(&f, &mkt, &cache)?;
    }

    let mut rows = vec![];
    for t in &sleeve_tickers {
        let bars = &data.series[t];
        let kg = keeps_going(bars, &labels).label;
        let sb = snaps_back(bars, &labels, true).label;
        let mut lab = vec![];
        if kg {
            lab.push("KEEPS GOING".to_string());
        }
        if sb {
            lab.push("SNAPS BACK".to_string());
        }
        let market = Market::from_window(&data, &[t])?;
        let second = if *t == b.market {
            "QQQ"
        } else {
            b.market.as_str()
        };
        let fmarket = Market::from_window(&data, &[t, second])?;
        for c in candidates(t, kg, sb) {
            let row = training_gates(&c, &market, &cfg, &gs)?;
            let fr = funnel_stage(
                c.spec.build()?,
                Some(
                    RuleSpec {
                        ticker: second.into(),
                        ..c.spec.clone()
                    }
                    .build()?,
                ),
                &fmarket,
                &cfg,
            )?;
            println!("{:16} stage {} {}", c.name, row.stage, row.stopped_at);
            rows.push(Row {
                family: c.spec.family.clone(),
                ticker: t.clone(),
                labels: lab.clone(),
                gate: row,
                funnel_stage: fr.stage,
                funnel_stopped_at: fr.stopped_at,
            });
        }
    }
    write_json(&ctx.path("results/bot1/04_sleeves/training.json"), &rows)?;
    let counts = funnel_counts(&rows.iter().map(|r| r.gate.clone()).collect::<Vec<_>>());
    println!("{counts:?}");
    Ok(())
}

fn rules_text(spec: &RuleSpec) -> String {
    let p = |k: &str| spec.params[k];
    let t = &spec.ticker;
    if spec.family == DipBuy::FAMILY {
        format!(
            "{t} dip-buy: buy {t} at the next open after a close with RSI(2) below {} while {t} is above its {}-day line. \
             Sell at the next open after a close above its {}-day simple average, or after the {}th close in the trade, \
             whichever comes first. A stop held at the broker {}% below the entry price, counted from the entry day. \
             One slot (20% of bot equity), one trade at a time.",
            p("rsi_below"),
            p("line_days"),
            p("exit_above_avg_days"),
            p("max_days"),
            p("stop") * 100.0
        )
    } else {
        format!(
            "{t} breakout: buy {t} at the next open after a close that is the highest close of the last {} days, \
             counting that day, while {t} is above its {}-day line. Sell at the next open after a close that is the lowest \
             close of the last {} days, counting that day, or a close below its line. A stop held at the broker {}% below \
             the entry price, counted from the entry day. One slot (20% of bot equity), one trade at a time.",
            p("high_days"),
            p("line_days"),
            p("low_days"),
            p("stop") * 100.0
        )
    }
}

fn gate(ctx: &Ctx) -> Result<()> {
    let mut rows: Vec<Row> = serde_json::from_str(
        &std::fs::read_to_string(ctx.path("results/bot1/04_sleeves/training.json"))
            .context("run `bot1_sleeves training` first")?,
    )?;
    let cfg = ctx.sleeve_cfg();
    let gs = GateSettings::default();
    for r in rows.iter_mut().filter(|r| r.gate.stage == 5) {
        let t = r.ticker.clone();
        let fresh = gate_test(
            "P4",
            &mut r.gate,
            || ctx.market(Window::GateTest, &[&t]),
            &cfg,
            &gs,
        )?;
        println!(
            "{:16} gate test{}: {}",
            r.gate.name,
            if fresh { "" } else { " (logged result)" },
            r.gate.stopped_at
        );
    }
    let gates: Vec<GateRow> = rows.iter().map(|r| r.gate.clone()).collect();
    let counts = funnel_counts(&gates);

    let g = |r: &Row, c: &str, k: &str| r.gate.gate.as_ref().and_then(|g| g[c][k].as_f64());
    let header = [
        "name",
        "ticker",
        "family",
        "labels",
        "version_id",
        "stage",
        "stopped_at",
        "min_trades",
        "train_trades",
        "train_win_rate",
        "train_avg_win",
        "train_avg_loss",
        "train_profit_factor",
        "train_total_return",
        "train_return_per_year",
        "train_max_drawdown",
        "train_return_per_drawdown",
        "train_avg_days_held",
        "train_time_in_market",
        "train_costs_paid",
        "train_total_return_double_costs",
        "train_return_per_drawdown_double_costs",
        "gate_trades",
        "gate_total_return",
        "gate_return_per_year",
        "gate_max_drawdown",
        "gate_return_per_drawdown",
        "gate_profit_factor",
        "gate_costs_paid",
        "gate_total_return_double_costs",
        "funnel_stage",
        "funnel_stopped_at",
        "settings",
    ];
    let csv_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let m = &r.gate.training;
            vec![
                r.gate.name.clone(),
                r.ticker.clone(),
                r.family.clone(),
                r.labels.join("; "),
                r.gate.version_id.clone(),
                r.gate.stage.to_string(),
                r.gate.stopped_at.clone(),
                r.gate.min_trades.to_string(),
                m.trades.to_string(),
                num(m.win_rate),
                num(m.avg_win),
                num(m.avg_loss),
                num(m.profit_factor),
                m.total_return.to_string(),
                m.return_per_year.to_string(),
                m.max_drawdown.to_string(),
                num(m.return_per_drawdown),
                num(m.avg_days_held),
                m.time_in_market.to_string(),
                m.costs_paid.to_string(),
                r.gate.training_double.total_return.to_string(),
                num(r.gate.training_double.return_per_drawdown),
                num(g(r, "normal_costs", "trades")),
                num(g(r, "normal_costs", "total_return")),
                num(g(r, "normal_costs", "return_per_year")),
                num(g(r, "normal_costs", "max_drawdown")),
                num(g(r, "normal_costs", "return_per_drawdown")),
                num(g(r, "normal_costs", "profit_factor")),
                num(g(r, "normal_costs", "costs_paid")),
                num(g(r, "double_costs", "total_return")),
                r.funnel_stage.to_string(),
                r.funnel_stopped_at.clone(),
                serde_json::to_string(&r.gate.spec.params)?,
            ]
            .into_iter()
            .map(Ok)
            .collect::<Result<Vec<String>>>()
        })
        .collect::<Result<_>>()?;
    write_csv(&ctx.path("results/sleeves.csv"), &header, &csv_rows)?;

    let sec = ctx.path("results/bot1/04_sleeves");
    write_csv(
        &sec.join("funnel.csv"),
        &["stage", "left"],
        &counts
            .iter()
            .map(|(s, n)| vec![s.clone(), n.to_string()])
            .collect::<Vec<_>>(),
    )?;
    let passed: Vec<&Row> = rows.iter().filter(|r| r.gate.passed()).collect();
    let mut cards = vec![];
    let mut eq = vec![];
    for r in &passed {
        for (win, m) in [
            ("training", serde_json::to_value(&r.gate.training)?),
            (
                "training at double costs",
                serde_json::to_value(&r.gate.training_double)?,
            ),
            (
                "gate test",
                r.gate
                    .gate
                    .as_ref()
                    .map(|g| g["normal_costs"].clone())
                    .unwrap_or(Value::Null),
            ),
            (
                "gate test at double costs",
                r.gate
                    .gate
                    .as_ref()
                    .map(|g| g["double_costs"].clone())
                    .unwrap_or(Value::Null),
            ),
        ] {
            cards.push(vec![
                r.gate.name.clone(),
                r.gate.version_id.clone(),
                rules_text(&r.gate.spec),
                win.into(),
                m["trades"].to_string(),
                m["win_rate"].to_string(),
                m["avg_win"].to_string(),
                m["avg_loss"].to_string(),
                m["profit_factor"].to_string(),
                m["return_per_year"].to_string(),
                m["max_drawdown"].to_string(),
                m["costs_paid"].to_string(),
            ]);
        }
        for (d, e) in &r.gate.training_equity {
            eq.push(vec![
                r.gate.name.clone(),
                d.clone(),
                "training".into(),
                e.to_string(),
            ]);
        }
        if let Some(g) = &r.gate.gate {
            for p in g["equity"].as_array().into_iter().flatten() {
                eq.push(vec![
                    r.gate.name.clone(),
                    p[0].as_str().unwrap_or("").into(),
                    "gate test".into(),
                    p[1].to_string(),
                ]);
            }
        }
    }
    write_csv(
        &sec.join("cards.csv"),
        &[
            "sleeve",
            "version_id",
            "rules",
            "window",
            "trades",
            "win_rate",
            "avg_win",
            "avg_loss",
            "profit_factor",
            "return_per_year",
            "max_drawdown",
            "costs_paid",
        ],
        &cards,
    )?;
    write_csv(
        &sec.join("equity.csv"),
        &["sleeve", "date", "window", "equity"],
        &eq,
    )?;
    write_json(&sec.join("rows.json"), &rows)?;

    let mut md = String::from(
        "# The sleeves (Bot 1 Prompt 4)\n\nEach candidate is a rule test on one slot ($1,000), fractional shares, flat and earning nothing between trades. \
         Gates in order: fits, profitable, enough trades, profit factor 1.3, neighbors, gate test (once). \
         Every number is in results/sleeves.csv, one row per candidate by name; gate-test runs are in results/bot1/gate_log.jsonl by version id.\n\n## Funnel\n\n",
    );
    for (s, n) in &counts {
        md.push_str(&format!("- {s}: {n}\n"));
    }
    md.push_str("\n## Sleeves that passed\n\n");
    if passed.is_empty() {
        md.push_str("None.\n");
    }
    for r in &passed {
        let m = &r.gate.training;
        let gm = |k: &str| g(r, "normal_costs", k);
        md.push_str(&format!(
            "**{}** (version id `{}`, project funnel stage {}). {}\n\nTraining: {} trades, win rate {}%, profit factor {}, return/yr {}% ({}% at double costs), max DD {}%. \
             Gate test: {} trades, return/yr {}% ({}% total at double costs), max DD {}%.\n\n",
            r.gate.name, r.gate.version_id, r.funnel_stage, rules_text(&r.gate.spec),
            m.trades, pct(m.win_rate.unwrap_or(0.0)), ratio(m.profit_factor), pct(m.return_per_year),
            pct(r.gate.training_double.return_per_year), pct(m.max_drawdown),
            gm("trades").unwrap_or(0.0), gm("return_per_year").map(pct).unwrap_or_default(),
            g(r, "double_costs", "total_return").map(pct).unwrap_or_default(),
            gm("max_drawdown").map(pct).unwrap_or_default(),
        ));
    }
    md.push_str("\nThe project funnel stage (30 trades, made money, Sharpe 0.5, beat random trades, second ticker) is reported for each candidate in results/sleeves.csv; it is not one of Bot 1's gates.\n");
    write_text(&ctx.path("reports/sleeves.md"), &md)?;

    let c = |i: usize| counts[i].1;
    println!(
        "FINGERPRINT P4: candidates={}, fits={}, profitable={}, enough trades={}, profit factor={}, neighbors={}, gate test={}, passed={}",
        c(0),
        c(1),
        c(2),
        c(3),
        c(4),
        c(5),
        c(6),
        if passed.is_empty() {
            "none".into()
        } else {
            passed
                .iter()
                .map(|r| format!("{} {}", r.ticker, r.family))
                .collect::<Vec<_>>()
                .join("; ")
        }
    );
    if passed.is_empty() {
        bail!("no sleeve passed every gate");
    }
    Ok(())
}

fn main() -> Result<()> {
    let ctx = Ctx::load()?;
    match std::env::args().nth(1).as_deref() {
        Some("training") => training(&ctx),
        Some("gate") => gate(&ctx),
        _ => bail!("usage: bot1_sleeves training | gate"),
    }
}
