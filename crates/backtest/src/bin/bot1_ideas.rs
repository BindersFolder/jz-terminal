use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use backtest::bot1::{Ctx, funnel_stage, require_engine_check};
use backtest::engine::Market;
use backtest::gates::{
    GateCandidate, GateRow, GateSettings, STAGES, funnel_counts, gate_test, training_gates,
};
use backtest::labels::{LabelSettings, keeps_going, snaps_back};
use backtest::out::{cell, num, pct, ratio, write_csv, write_json, write_text};
use backtest::{Window, guard};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use strategies::rules::RuleSpec;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Idea {
    name: String,
    spec: RuleSpec,
    needs_label: Option<String>,
    steps: BTreeMap<String, f64>,
    rules: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IdeasFile {
    source: String,
    ideas: Vec<Idea>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Row {
    idea: Idea,
    labels: Vec<String>,
    gate: GateRow,
    funnel_stage: u8,
    funnel_stopped_at: String,
}

fn stem(file: &Path) -> String {
    file.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("ideas")
        .to_string()
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    file.with_file_name(format!("{}_{suffix}.json", stem(file)))
}

fn training(ctx: &Ctx, file: &Path) -> Result<()> {
    require_engine_check(ctx)?;
    let f: IdeasFile = serde_json::from_str(&std::fs::read_to_string(file)?)?;
    let b = &ctx.bot1;
    let mut tickers: Vec<String> = f.ideas.iter().map(|i| i.spec.ticker.clone()).collect();
    tickers.push(b.market.clone());
    tickers.push("QQQ".into());
    tickers.sort();
    tickers.dedup();
    let read: Vec<&str> = tickers.iter().map(String::as_str).collect();
    let data = ctx.store.read(Window::Training, &read)?;
    let labels = LabelSettings::standard(data.dates);
    let cfg = ctx.sleeve_cfg();
    let gs = GateSettings::default();
    let cache = ctx.path("results/bot1/lookahead_guard.json");
    let mut rows = vec![];
    for idea in &f.ideas {
        let t = idea.spec.ticker.as_str();
        let market = Market::from_window(&data, &[t])?;
        let spec = idea.spec.clone();
        let fac = move |_: &Market| spec.build().expect("rule");
        guard::ensure(&fac, &market, &cache)?;
        let bars = &data.series[t];
        let mut lab = vec![];
        if keeps_going(bars, &labels).label {
            lab.push("KEEPS GOING".to_string());
        }
        if snaps_back(bars, &labels, true).label {
            lab.push("SNAPS BACK".to_string());
        }
        let fits = idea.needs_label.as_ref().is_none_or(|l| lab.contains(l));
        let steps: Vec<(&str, f64)> = idea.steps.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let c = GateCandidate {
            name: idea.name.clone(),
            spec: idea.spec.clone(),
            fits,
            min_trades: None,
            neighbors: GateCandidate::step_neighbors(&idea.spec, &steps),
        };
        let row = training_gates(&c, &market, &cfg, &gs)?;
        let second = if t == b.market {
            "QQQ"
        } else {
            b.market.as_str()
        };
        let fm = Market::from_window(&data, &[t, second])?;
        let fr = funnel_stage(
            c.spec.build()?,
            Some(
                RuleSpec {
                    ticker: second.into(),
                    ..c.spec.clone()
                }
                .build()?,
            ),
            &fm,
            &cfg,
        )?;
        println!("{:28} stage {} {}", idea.name, row.stage, row.stopped_at);
        rows.push(Row {
            idea: idea.clone(),
            labels: lab,
            gate: row,
            funnel_stage: fr.stage,
            funnel_stopped_at: fr.stopped_at,
        });
    }
    write_json(&sibling(file, "training"), &rows)?;
    Ok(())
}

fn gate(ctx: &Ctx, file: &Path) -> Result<()> {
    let f: IdeasFile = serde_json::from_str(&std::fs::read_to_string(file)?)?;
    let mut rows: Vec<Row> = serde_json::from_str(
        &std::fs::read_to_string(sibling(file, "training"))
            .context("run the training stage first")?,
    )?;
    let cfg = ctx.sleeve_cfg();
    let gs = GateSettings::default();
    for r in rows.iter_mut().filter(|r| r.gate.stage == 5) {
        let t = r.idea.spec.ticker.clone();
        let fresh = gate_test(
            &f.source,
            &mut r.gate,
            || ctx.market(Window::GateTest, &[&t]),
            &cfg,
            &gs,
        )?;
        println!(
            "{:28} gate test{}: {}",
            r.idea.name,
            if fresh { "" } else { " (logged result)" },
            r.gate.stopped_at
        );
    }
    write_json(&sibling(file, "results"), &rows)?;
    let gv = |r: &Row, c: &str, k: &str| r.gate.gate.as_ref().and_then(|g| g[c][k].as_f64());

    let log = ctx.path("results/ideas_log.csv");
    let header = [
        "logged_at",
        "source",
        "name",
        "version_id",
        "family",
        "ticker",
        "settings",
        "stage",
        "last_gate_passed",
        "stopped_at",
        "train_trades",
        "train_total_return",
        "train_total_return_double_costs",
        "train_return_per_drawdown",
        "gate_total_return",
        "gate_total_return_double_costs",
        "gate_max_drawdown",
        "funnel_stage",
        "passed",
    ];
    let mut kept: Vec<String> = vec![];
    if log.exists() {
        let text = std::fs::read_to_string(&log)?;
        let ids: Vec<&str> = rows.iter().map(|r| r.gate.version_id.as_str()).collect();
        kept = text
            .lines()
            .skip(1)
            .filter(|l| !ids.iter().any(|id| l.contains(id)))
            .map(String::from)
            .collect();
    }
    let now = Utc::now().to_rfc3339();
    for r in &rows {
        let m = &r.gate.training;
        let cells = [
            now.clone(),
            f.source.clone(),
            r.idea.name.clone(),
            r.gate.version_id.clone(),
            r.idea.spec.family.clone(),
            r.idea.spec.ticker.clone(),
            serde_json::to_string(&r.idea.spec.params)?,
            r.gate.stage.to_string(),
            STAGES[r.gate.stage].to_string(),
            r.gate.stopped_at.clone(),
            m.trades.to_string(),
            m.total_return.to_string(),
            r.gate.training_double.total_return.to_string(),
            num(m.return_per_drawdown),
            num(gv(r, "normal_costs", "total_return")),
            num(gv(r, "double_costs", "total_return")),
            num(gv(r, "normal_costs", "max_drawdown")),
            r.funnel_stage.to_string(),
            r.gate.passed().to_string(),
        ];
        kept.push(cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(","));
    }
    write_text(&log, &(header.join(",") + "\n" + &kept.join("\n") + "\n"))?;

    let bench_path = ctx.path("results/bot1/bench.json");
    let mut bench: BTreeMap<String, serde_json::Value> = if bench_path.exists() {
        serde_json::from_str(&std::fs::read_to_string(&bench_path)?)?
    } else {
        BTreeMap::new()
    };
    for r in rows.iter().filter(|r| r.gate.passed()) {
        bench.insert(
            r.gate.version_id.clone(),
            serde_json::json!({"name": r.idea.name, "source": f.source, "spec": r.idea.spec, "rules": r.idea.rules}),
        );
    }
    write_json(&bench_path, &bench)?;

    let gates: Vec<GateRow> = rows.iter().map(|r| r.gate.clone()).collect();
    let counts = funnel_counts(&gates);
    let passed: Vec<&Row> = rows.iter().filter(|r| r.gate.passed()).collect();
    let trained = rows.iter().filter(|r| r.gate.stage >= 5).count();

    let csv_header = [
        "name",
        "version_id",
        "rules",
        "needs_label",
        "ticker_labels",
        "stage",
        "last_gate_passed",
        "stopped_at",
        "train_trades",
        "train_win_rate",
        "train_profit_factor",
        "train_return_per_year",
        "train_max_drawdown",
        "train_return_per_drawdown",
        "train_avg_days_held",
        "train_costs_paid",
        "train_return_per_year_double_costs",
        "gate_trades",
        "gate_return_per_year",
        "gate_max_drawdown",
        "gate_return_per_year_double_costs",
        "funnel_stage",
        "funnel_stopped_at",
    ];
    let csv_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let m = &r.gate.training;
            vec![
                r.idea.name.clone(),
                r.gate.version_id.clone(),
                r.idea.rules.clone(),
                r.idea.needs_label.clone().unwrap_or_default(),
                r.labels.join("; "),
                r.gate.stage.to_string(),
                STAGES[r.gate.stage].into(),
                r.gate.stopped_at.clone(),
                m.trades.to_string(),
                num(m.win_rate),
                num(m.profit_factor),
                m.return_per_year.to_string(),
                m.max_drawdown.to_string(),
                num(m.return_per_drawdown),
                num(m.avg_days_held),
                m.costs_paid.to_string(),
                r.gate.training_double.return_per_year.to_string(),
                num(gv(r, "normal_costs", "trades")),
                num(gv(r, "normal_costs", "return_per_year")),
                num(gv(r, "normal_costs", "max_drawdown")),
                num(gv(r, "double_costs", "return_per_year")),
                r.funnel_stage.to_string(),
                r.funnel_stopped_at.clone(),
            ]
        })
        .collect();
    let is_4b = f.source == "P4b";
    let csv_path = if is_4b {
        ctx.path("results/ideas.csv")
    } else {
        file.with_extension("csv")
    };
    write_csv(&csv_path, &csv_header, &csv_rows)?;
    let mut md = format!(
        "# {}\n\nSource {}; ideas file {} (committed before testing). Each idea is a rule test on one slot, through \
         backtest::gates: fits, profitable, enough trades (15 if it holds 10 days or less on average, else 6), \
         profit factor 1.3, neighbors (each number one step up and one step down), gate test once. Numbers in {} by name.\n\n## Count at each stage\n\n",
        if is_4b {
            "Claude's ideas (Bot 1 Prompt 4b)"
        } else {
            "Ideas"
        },
        f.source,
        file.display(),
        csv_path
            .strip_prefix(&ctx.root)
            .unwrap_or(&csv_path)
            .display()
    );
    md.push_str("- proposed: ");
    md.push_str(&rows.len().to_string());
    md.push('\n');
    for (s, n) in counts.iter().skip(1) {
        md.push_str(&format!("- {s}: {n}\n"));
    }
    md.push_str("\n## Every idea\n\n");
    for r in &rows {
        let m = &r.gate.training;
        md.push_str(&format!(
            "**{}** (`{}`): {}\n\nReached: {} ({}). Training: {} trades, profit factor {}, return/yr {}% ({}% at double costs), max DD {}%. Project funnel stage {}.\n\n",
            r.idea.name, r.gate.version_id, r.idea.rules, STAGES[r.gate.stage], r.gate.stopped_at,
            m.trades, ratio(m.profit_factor), pct(m.return_per_year),
            pct(r.gate.training_double.return_per_year), pct(m.max_drawdown), r.funnel_stage
        ));
    }
    let md_path = if is_4b {
        ctx.path("reports/ideas.md")
    } else {
        file.with_extension("md")
    };
    write_text(&md_path, &md)?;
    if is_4b {
        let sec = ctx.path("results/bot1/04b_ideas");
        let mut fc = vec![vec!["proposed".to_string(), rows.len().to_string()]];
        fc.extend(
            counts
                .iter()
                .skip(1)
                .map(|(s, n)| vec![s.clone(), n.to_string()]),
        );
        write_csv(&sec.join("funnel.csv"), &["stage", "left"], &fc)?;
        let cards: Vec<Vec<String>> = passed
            .iter()
            .map(|r| {
                let m = &r.gate.training;
                vec![
                    r.idea.name.clone(),
                    r.gate.version_id.clone(),
                    r.idea.rules.clone(),
                    m.trades.to_string(),
                    num(m.profit_factor),
                    m.return_per_year.to_string(),
                    m.max_drawdown.to_string(),
                    num(gv(r, "normal_costs", "return_per_year")),
                    num(gv(r, "normal_costs", "max_drawdown")),
                    num(gv(r, "double_costs", "return_per_year")),
                ]
            })
            .collect();
        write_csv(
            &sec.join("cards.csv"),
            &[
                "idea",
                "version_id",
                "rules",
                "train_trades",
                "train_profit_factor",
                "train_return_per_year",
                "train_max_drawdown",
                "gate_return_per_year",
                "gate_max_drawdown",
                "gate_return_per_year_double_costs",
            ],
            &cards,
        )?;
        println!(
            "FINGERPRINT P4b: proposed={}, passed training={}, passed gate test={}, passed={}",
            rows.len(),
            trained,
            passed.len(),
            if passed.is_empty() {
                "none".into()
            } else {
                passed
                    .iter()
                    .map(|r| r.idea.name.clone())
                    .collect::<Vec<_>>()
                    .join("; ")
            }
        );
    } else {
        println!(
            "tested {}, passed training {trained}, passed {}",
            rows.len(),
            passed.len()
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let ctx = Ctx::load()?;
    let args: Vec<String> = std::env::args().collect();
    let file = args
        .get(2)
        .map(PathBuf::from)
        .context("usage: bot1_ideas training|gate <ideas.json>")?;
    let file = if file.is_absolute() {
        file
    } else {
        ctx.root.join(file)
    };
    match args.get(1).map(String::as_str) {
        Some("training") => training(&ctx, &file),
        Some("gate") => gate(&ctx, &file),
        _ => bail!("usage: bot1_ideas training|gate <ideas.json>"),
    }
}
