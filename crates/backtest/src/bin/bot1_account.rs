use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use backtest::Window;
use backtest::account::{AccountRun, AccountSpec, account_market, run_account};
use backtest::bot1::{Ctx, require_engine_check};
use backtest::engine::{Market, backtest};
use backtest::labels::pearson;
use backtest::metrics::Metrics;
use backtest::out::{num, pct, ratio, write_csv, write_json, write_text};
use backtest::prices::WindowData;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use station_core::{Bot1System, Funding};
use strategies::rules::RuleSpec;

const MARGIN_RATE: f64 = 0.055;
const MIN_MONEY_TO_BORROW: f64 = 2_000.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Candidate {
    name: String,
    spec: RuleSpec,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Picked {
    spec: AccountSpec,
    picking_steps: Vec<Value>,
    correlation: BTreeMap<String, BTreeMap<String, Option<f64>>>,
    size_check: Value,
    funding_check: Value,
}

fn passed_sleeves(ctx: &Ctx) -> Result<Vec<Candidate>> {
    let rows: Vec<Value> = serde_json::from_str(
        &std::fs::read_to_string(ctx.path("results/bot1/04_sleeves/rows.json"))
            .context("results/bot1/04_sleeves/rows.json is missing: run Prompt 4")?,
    )?;
    Ok(rows
        .iter()
        .filter(|r| r["gate"]["stage"] == json!(6))
        .map(|r| Candidate {
            name: r["gate"]["name"].as_str().unwrap_or("").into(),
            spec: serde_json::from_value(r["gate"]["spec"].clone()).expect("spec"),
        })
        .collect())
}

fn base_spec(ctx: &Ctx) -> Result<AccountSpec> {
    let sys = ctx
        .settings
        .system
        .bot1
        .as_ref()
        .context("config/system.yaml has no bot1 core: run Prompt 3")?;
    Ok(AccountSpec {
        engine: sys.core.engine.clone(),
        safe: sys.core.safe.clone(),
        line_days: sys.core.line_days,
        sleeves: vec![],
        funding: Funding::Inside,
        slot: ctx.settings.research.slot_fraction,
        margin_rate: MARGIN_RATE,
        size_rule: false,
        trade_as: ctx.bot1.trade_as.clone(),
        starting_money: ctx.money,
        costs: ctx.costs,
        filter: None,
    })
}

fn tickers(spec: &AccountSpec, cands: &[Candidate], market: &str) -> (Vec<String>, Vec<String>) {
    let mut all = spec.clone();
    all.sleeves
        .extend(cands.iter().map(|c| (c.name.clone(), c.spec.clone())));
    let (mut sig, held) = all.tickers();
    if !sig.contains(&market.to_string()) {
        sig.push(market.to_string());
    }
    (sig, held)
}

fn market_for(data: &WindowData, sig: &[String], held: &[String]) -> Result<Market> {
    let s: Vec<&str> = sig.iter().map(String::as_str).collect();
    let h: Vec<&str> = held.iter().map(String::as_str).collect();
    account_market(data, &s, &h)
}

fn rpd(m: &Metrics) -> f64 {
    m.return_per_drawdown.unwrap_or(f64::NEG_INFINITY)
}

fn with(spec: &AccountSpec, f: impl FnOnce(&mut AccountSpec)) -> AccountSpec {
    let mut s = spec.clone();
    f(&mut s);
    s
}

fn doubled(spec: &AccountSpec) -> AccountSpec {
    with(spec, |s| s.costs = s.costs.times(2.0))
}

fn account_funnel(m: &Metrics) -> (u8, String) {
    if m.trades < backtest::funnel::MIN_TRADES {
        return (
            0,
            format!(
                "1: {} trades, fewer than {}",
                m.trades,
                backtest::funnel::MIN_TRADES
            ),
        );
    }
    if m.total_return <= 0.0 {
        return (1, "2: did not make money".into());
    }
    if m.sharpe.unwrap_or(f64::NEG_INFINITY) < backtest::funnel::MIN_SHARPE {
        return (
            2,
            format!("3: Sharpe under {}", backtest::funnel::MIN_SHARPE),
        );
    }
    (
        3,
        "4: matched random trades are not defined for a whole account".into(),
    )
}

fn summary(run: &AccountRun, dbl: &AccountRun) -> Value {
    let m = run.metrics();
    let (fs, fwhy) = account_funnel(&m);
    let d = dbl.metrics();
    let max_gross = run
        .values
        .iter()
        .zip(&run.equity)
        .map(|(v, e)| v.values().sum::<f64>() / e)
        .fold(0.0, f64::max);
    json!({
        "version_id": run.version_id,
        "normal_costs": m,
        "double_costs": d,
        "trades_per_year": run.trades_per_year(),
        "sleeve_trades": run.sleeve_trades.len(),
        "core_switches": run.core_switches,
        "skipped_trades": run.skipped.len(),
        "commissions": run.commissions,
        "slippage": run.slippage,
        "interest": run.interest,
        "max_borrowed": run.borrowed.iter().cloned().fold(0.0, f64::max),
        "max_gross_exposure": max_gross,
        "funnel_stage": fs,
        "funnel_stopped_at": fwhy,
        "profit": run.equity.last().copied().unwrap_or(run.starting_money) - run.starting_money,
    })
}

fn training(ctx: &Ctx, pick_funding: Funding, make_final: bool) -> Result<()> {
    require_engine_check(ctx)?;
    let cands = passed_sleeves(ctx)?;
    let base = base_spec(ctx)?;
    let (sig, held) = tickers(&base, &cands, &ctx.bot1.market);
    let read: Vec<&str> = sig.iter().chain(&held).map(String::as_str).collect();
    let data = ctx.store.read(Window::Training, &read)?;
    let m = market_for(&data, &sig, &held)?;

    let mut rets: BTreeMap<String, Vec<(chrono::NaiveDate, f64)>> = BTreeMap::new();
    for c in &cands {
        let sm = Market::from_window(&data, &[&c.spec.ticker])?;
        let mut s = c.spec.build()?;
        let (_, run, _) = backtest(s.as_mut(), &sm, &ctx.sleeve_cfg())?;
        let mut prev = run.start_cash;
        rets.insert(
            c.name.clone(),
            run.dates
                .iter()
                .zip(&run.equity)
                .map(|(d, e)| {
                    let r = e / prev - 1.0;
                    prev = *e;
                    (*d, r)
                })
                .collect(),
        );
    }
    let core_run = run_account(&base, &m)?;
    rets.insert("core".into(), core_run.returns());
    let corr_of = |a: &str, b: &str| -> Option<f64> {
        let (x, y) = (&rets[a], &rets[b]);
        let ym: BTreeMap<_, _> = y.iter().cloned().collect();
        let (xs, ys): (Vec<f64>, Vec<f64>) = x
            .iter()
            .filter_map(|(d, r)| ym.get(d).map(|q| (*r, *q)))
            .unzip();
        pearson(&xs, &ys)
    };
    let names: Vec<String> = std::iter::once("core".to_string())
        .chain(cands.iter().map(|c| c.name.clone()))
        .collect();
    let mut correlation = BTreeMap::new();
    for a in &names {
        correlation.insert(
            a.clone(),
            names
                .iter()
                .map(|b| (b.clone(), corr_of(a, b)))
                .collect::<BTreeMap<_, _>>(),
        );
    }

    let mut spec = with(&base, |s| s.funding = pick_funding);
    let mut best = rpd(&run_account(&spec, &m)?.metrics());
    let mut steps = vec![json!({"step": 0, "account": "core alone", "return_per_drawdown": best})];
    loop {
        if spec.sleeves.len() >= 3 {
            break;
        }
        let mut tried = vec![];
        let mut top: Option<(f64, Candidate)> = None;
        for c in &cands {
            if spec
                .sleeves
                .iter()
                .any(|(n, s)| *n == c.name || s.ticker == c.spec.ticker)
            {
                continue;
            }
            let too_close = spec
                .sleeves
                .iter()
                .find(|(n, _)| corr_of(n, &c.name).is_some_and(|x| x > 0.6));
            if let Some((n, _)) = too_close {
                tried.push(
                    json!({"sleeve": c.name, "skipped": format!("correlation above 0.6 with {n}")}),
                );
                continue;
            }
            let trial = with(&spec, |s| s.sleeves.push((c.name.clone(), c.spec.clone())));
            let r = rpd(&run_account(&trial, &m)?.metrics());
            tried.push(json!({"sleeve": c.name, "return_per_drawdown": r}));
            if r > best && top.as_ref().is_none_or(|(x, _)| r > *x) {
                top = Some((r, c.clone()));
            }
        }
        match top {
            Some((r, c)) => {
                spec.sleeves.push((c.name.clone(), c.spec.clone()));
                best = r;
                steps.push(json!({"step": spec.sleeves.len(), "added": c.name, "return_per_drawdown": r, "tried": tried}));
            }
            None => {
                steps.push(json!({"step": spec.sleeves.len() + 1, "added": null, "note": "nothing improves it", "tried": tried}));
                break;
            }
        }
    }

    let sized = with(&spec, |s| s.size_rule = true);
    let r_sized = rpd(&run_account(&sized, &m)?.metrics());
    let keep_size = r_sized > best;
    let size_check = json!({"off": best, "on": r_sized, "kept": keep_size});
    if keep_size {
        spec = sized;
    }

    let inside = with(&spec, |s| s.funding = Funding::Inside);
    let on_top = with(&spec, |s| s.funding = Funding::OnTop);
    let r_in = rpd(&run_account(&inside, &m)?.metrics());
    let r_top = rpd(&run_account(&on_top, &m)?.metrics());
    let can_borrow = ctx.money >= MIN_MONEY_TO_BORROW;
    let use_top = can_borrow && r_top > r_in;
    let funding_check = json!({"inside": r_in, "on_top": r_top, "starting_money": ctx.money,
        "at_least_2000": can_borrow, "chosen": if use_top { "on_top" } else { "inside" }});
    spec = if use_top { on_top } else { inside };

    let picked = Picked {
        spec: spec.clone(),
        picking_steps: steps,
        correlation,
        size_check,
        funding_check,
    };
    if !make_final {
        let dir = match pick_funding {
            Funding::OnTop => "results/bot1/05_account/comparison_pick_on_top",
            Funding::Inside => "results/bot1/05_account/comparison_pick_inside",
        };
        write_json(&ctx.path(&format!("{dir}/picked.json")), &picked)?;
        let run = run_account(&spec, &m)?;
        let dbl = run_account(&doubled(&spec), &m)?;
        write_json(
            &ctx.path(&format!("{dir}/training.json")),
            &summary(&run, &dbl),
        )?;
        let x = run.metrics();
        println!(
            "{} pick (comparison only; nothing final changed, the live rules untouched): {} | size rule {} | funding {:?} | training return/yr {}% max DD {}% return/DD {}",
            match pick_funding {
                Funding::OnTop => "on_top",
                Funding::Inside => "inside",
            },
            spec.sleeves
                .iter()
                .map(|s| s.0.clone())
                .collect::<Vec<_>>()
                .join(", "),
            if spec.size_rule { "on" } else { "off" },
            spec.funding,
            pct(x.return_per_year),
            pct(x.max_drawdown),
            ratio(x.return_per_drawdown)
        );
        return Ok(());
    }
    write_json(&ctx.path("results/bot1/05_account/picked.json"), &picked)?;

    let other = with(&spec, |s| {
        s.funding = if s.funding == Funding::Inside {
            Funding::OnTop
        } else {
            Funding::Inside
        }
    });
    let gdata = ctx.store.read(Window::GateTest, &read)?;
    let gm = market_for(&gdata, &sig, &held)?;
    let mut windows = serde_json::Map::new();
    for (wname, mk) in [("training", &m), ("gate_test", &gm)] {
        let mut w = serde_json::Map::new();
        for (label, sp) in [
            ("final", &spec),
            ("other_funding", &other),
            ("core_alone", &base),
        ] {
            let run = run_account(sp, mk)?;
            let dbl = run_account(&doubled(sp), mk)?;
            write_json(
                &ctx.path(&format!(
                    "results/bot1/05_account/runs/{wname}_{label}.json"
                )),
                &run,
            )?;
            w.insert(label.into(), summary(&run, &dbl));
        }
        windows.insert(wname.into(), Value::Object(w));
    }
    write_json(
        &ctx.path("results/bot1/05_account/before_locked.json"),
        &json!({
            "version_id": spec.version_id()?, "spec": spec, "windows": windows,
        }),
    )?;

    write_config(ctx, &spec)?;
    write_text(&ctx.path("results/final_rules.md"), &final_rules(&spec))?;

    let t = &windows["training"]["final"];
    println!(
        "picked: {} | size rule {} | funding {:?} | training return/yr {}% max DD {}% return/DD {}",
        spec.sleeves
            .iter()
            .map(|s| s.0.clone())
            .collect::<Vec<_>>()
            .join(", "),
        if spec.size_rule { "on" } else { "off" },
        spec.funding,
        pct(t["normal_costs"]["return_per_year"]
            .as_f64()
            .unwrap_or(f64::NAN)),
        pct(t["normal_costs"]["max_drawdown"]
            .as_f64()
            .unwrap_or(f64::NAN)),
        ratio(t["normal_costs"]["return_per_drawdown"].as_f64()),
    );
    Ok(())
}

fn final_rules(spec: &AccountSpec) -> String {
    let held = |t: &str| {
        let h = spec.held(t);
        if h == t {
            t.to_string()
        } else {
            format!("{h} (signals from {t})")
        }
    };
    let mut md = format!(
        "# Bot 1's final rules\n\nVersion id `{}` (sha256 of the account settings as canonical JSON, first 16 hex characters).\n\n\
         ## The core\nHold {} while {} closes above its {}-day simple moving average; otherwise hold {}. Trade at the next open. \
         The core targets {} of bot equity in whole shares, and is set back to its target at every switch and when it drifts more than 5 points.\n\n## The sleeves\n",
        spec.version_id().unwrap_or_default(),
        held(&spec.engine),
        spec.engine,
        spec.line_days,
        held(&spec.safe),
        match spec.funding {
            Funding::OnTop => "100%",
            Funding::Inside => "100%, less the slots of open sleeve trades,",
        }
    );
    for (name, s) in &spec.sleeves {
        let p = |k: &str| s.params.get(k).copied().unwrap_or(f64::NAN);
        let rule = if s.family == "DIP-BUY" {
            format!(
                "buy at the next open after a close with RSI(2) below {} while {t} is above its {}-day line; sell at the next open after a close above its {}-day simple average or after the {}th close in the trade; stop held at the broker {}% below the entry price, from the entry day.",
                p("rsi_below"),
                p("line_days"),
                p("exit_above_avg_days"),
                p("max_days"),
                p("stop") * 100.0,
                t = s.ticker
            )
        } else {
            format!(
                "buy at the next open after a close that is the highest close of the last {} days, counting that day, while {t} is above its {}-day line; sell at the next open after a close that is the lowest close of the last {} days, counting that day, or a close below its line; stop held at the broker {}% below the entry price, from the entry day.",
                p("high_days"),
                p("line_days"),
                p("low_days"),
                p("stop") * 100.0,
                t = s.ticker
            )
        };
        md.push_str(&format!("- **{name}** ({}): {rule}\n", held(&s.ticker)));
    }
    md.push_str(&format!(
        "\n## Money\n- Funding: {}.\n- Slot: {}% of bot equity at the signal close, in whole shares; a trade whose slot cannot buy one share is skipped.\n- Margin rate: {}% a year on borrowed money, charged nightly on the amount borrowed, divided by 360.\n- Size rule: {}.\n- Costs on every order: slippage {}% of value plus ${} a share, at least ${:.2} and at most {}% of value.\n",
        match spec.funding {
            Funding::OnTop => "on_top: a sleeve trade is bought on top of the core with money borrowed from the broker, paid back when the trade ends",
            Funding::Inside => "inside: no loan; a sleeve trade takes its slot out of the core, and it goes back when the trade ends",
        },
        spec.slot * 100.0,
        spec.margin_rate * 100.0,
        if spec.size_rule { "on: a sleeve trade whose entry signal comes on a wild day for its ticker uses half its slot" } else { "off" },
        spec.costs.slippage_pct, spec.costs.per_share, spec.costs.min_commission, spec.costs.max_commission_pct,
    ));
    md
}

fn write_config(ctx: &Ctx, spec: &AccountSpec) -> Result<()> {
    let path = ctx.path("config/system.yaml");
    let text = std::fs::read_to_string(&path)?;
    let sys = ctx.settings.system.bot1.as_ref().expect("core");
    let fnum = |x: f64| {
        let s = format!("{x}");
        s
    };
    let mut y = String::from(
        "# Bot 1's rules, written by its research prompts. Sources under results/bot1/.\n\
         # mode and autonomy for bot1 are the top-level lines above; only Jeszie changes them.\nbot1:\n",
    );
    y.push_str(&format!(
        "  core: {{engine: {}, safe: {}, line_days: {}}}\n",
        sys.core.engine, sys.core.safe, sys.core.line_days
    ));
    y.push_str(&format!(
        "  funding: {}\n",
        match spec.funding {
            Funding::OnTop => "on_top",
            Funding::Inside => "inside",
        }
    ));
    y.push_str(&format!("  slot: {:.2}\n", spec.slot));
    y.push_str(&format!(
        "  margin_rate: {}  # a year, on borrowed money\n",
        fnum(spec.margin_rate)
    ));
    y.push_str(&format!(
        "  size_rule: {}    # true = a sleeve trade that starts on a wild day uses half its slot\n",
        spec.size_rule
    ));
    y.push_str("  ai_layer: false     # true = the bot follows saved Fed calls for the core\n");
    y.push_str(&format!("  cash: {}\n", ctx.bot1.cash));
    y.push_str(&format!(
        "  trade_as: {{{}}}\n",
        spec.trade_as
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    y.push_str(&format!(
        "  starting_money: {}   # bot equity starts here on paper (paper_money.bot1)\n",
        fnum(spec.starting_money)
    ));
    y.push_str("  live_money: 0       # bot equity starts here on live. Set in Prompt 14.\n");
    let c = &spec.costs;
    y.push_str(&format!(
        "  cost: {{slippage: {}, per_share: {}, min_per_order: {:.2}, max_share_of_trade: {}}}\n",
        fnum(c.slippage_pct / 100.0),
        fnum(c.per_share),
        c.min_commission,
        fnum(c.max_commission_pct / 100.0)
    ));
    y.push_str("  sleeves:            # one line per picked sleeve\n");
    for (name, s) in &spec.sleeves {
        let params = s
            .params
            .iter()
            .map(|(k, v)| format!("{k}: {}", fnum(*v)))
            .collect::<Vec<_>>()
            .join(", ");
        y.push_str(&format!(
            "    - {{name: {name}, ticker: {}, family: {}, enabled: true, {params}}}\n",
            s.ticker, s.family
        ));
    }
    let before = ctx.settings.system.clone();
    std::fs::write(&path, splice_bot1(&text, &y)?)?;
    let back: station_core::Settings = station_core::Settings::load(&ctx.root)?;
    let b: &Bot1System = back
        .system
        .bot1
        .as_ref()
        .context("bot1 section unreadable")?;
    if b.sleeves.len() != spec.sleeves.len()
        || b.funding != Some(spec.funding)
        || b.size_rule != Some(spec.size_rule)
    {
        bail!("config/system.yaml did not read back as written");
    }
    if back.system.mode != before.mode
        || back.system.autonomy != before.autonomy
        || back.system.limits != before.limits
        || back.system.borrow != before.borrow
    {
        std::fs::write(&path, &text)?;
        bail!("rewriting the bot1 section changed lines outside it; config/system.yaml restored");
    }
    Ok(())
}

fn splice_bot1(text: &str, section: &str) -> Result<String> {
    let marker = "# Bot 1's rules";
    let start = text
        .find(marker)
        .context("no bot1 section in config/system.yaml: run Prompt 3")?;
    let (head, rest) = text.split_at(start);
    let mut end = rest.len();
    let mut seen_bot1 = false;
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        let top = !line.starts_with(' ') && !line.trim().is_empty();
        if seen_bot1 && top {
            end = at;
            break;
        }
        if line.starts_with("bot1:") {
            seen_bot1 = true;
        }
        at += line.len();
    }
    let tail = &rest[end..];
    if tail.is_empty() {
        Ok(format!("{head}{section}"))
    } else {
        Ok(format!("{head}{section}\n{tail}"))
    }
}

fn evaluate(ctx: &Ctx, data: &WindowData, tag: &str) -> Result<Value> {
    let before: Value = serde_json::from_str(&std::fs::read_to_string(
        ctx.path("results/bot1/05_account/before_locked.json"),
    )?)?;
    let spec: AccountSpec = serde_json::from_value(before["spec"].clone())?;
    let base = with(&spec, |s| {
        s.sleeves.clear();
        s.size_rule = false;
        s.funding = Funding::Inside;
    });
    let other = with(&spec, |s| {
        s.funding = if s.funding == Funding::Inside {
            Funding::OnTop
        } else {
            Funding::Inside
        }
    });
    let (sig, held) = tickers(&spec, &[], &ctx.bot1.market);
    let m = market_for(data, &sig, &held)?;
    let mut out = serde_json::Map::new();
    for (label, sp) in [
        ("final", &spec),
        ("other_funding", &other),
        ("core_alone", &base),
    ] {
        let run = run_account(sp, &m)?;
        write_json(
            &ctx.path(&format!("results/bot1/05_account/runs/{tag}_{label}.json")),
            &run,
        )?;
        let dbl = run_account(&doubled(sp), &m)?;
        write_json(
            &ctx.path(&format!(
                "results/bot1/05_account/runs/{tag}_{label}_double.json"
            )),
            &dbl,
        )?;
        out.insert(label.into(), summary(&run, &dbl));
    }
    let full = WindowData {
        window: data.window,
        dates: station_core::WindowDates {
            start: ctx.settings.research.windows.training.start,
            end: data.dates.end,
        },
        series: data.series.clone(),
        unlock: data.unlock,
    };
    let fm = market_for(&full, &sig, &held)?;
    let fr = run_account(&spec, &fm)?;
    write_json(
        &ctx.path(&format!("results/bot1/05_account/runs/{tag}_full_run.json")),
        &fr,
    )?;
    let spy = Market::from_window(&full, &[&ctx.bot1.market])?;
    let mut bh = backtest::fixtures::BuyAndHold {
        ticker: ctx.bot1.market.clone(),
    };
    let cfg = backtest::engine::RunConfig {
        start_cash: spec.starting_money,
        shares: backtest::engine::Shares::Whole,
        sizing: backtest::engine::Sizing::Equity,
        costs: spec.costs,
    };
    let (bhr, bhrun, _) = backtest(&mut bh, &spy, &cfg)?;
    write_json(
        &ctx.path(&format!(
            "results/bot1/05_account/runs/{tag}_full_buy_and_hold.json"
        )),
        &bhrun,
    )?;
    out.insert(
        "full_run".into(),
        json!({"account": summary(&fr, &fr), "buy_and_hold": bhr.normal}),
    );
    write_json(
        &ctx.path(&format!("results/bot1/05_account/{tag}.json")),
        &out,
    )?;
    Ok(Value::Object(out))
}

fn locked(ctx: &Ctx, rehearse: bool) -> Result<()> {
    let before: Value = serde_json::from_str(
        &std::fs::read_to_string(ctx.path("results/bot1/05_account/before_locked.json"))
            .context("run `bot1_account training` first")?,
    )?;
    let spec: AccountSpec = serde_json::from_value(before["spec"].clone())?;
    let (sig, held) = tickers(&spec, &[], &ctx.bot1.market);
    let mut read: Vec<String> = sig.iter().chain(&held).cloned().collect();
    for t in ctx.settings.research.sleeve_tickers()? {
        if !read.contains(&t) {
            read.push(t);
        }
    }
    read.sort();
    let read: Vec<&str> = read.iter().map(String::as_str).collect();
    if rehearse {
        let data = ctx.store.read(Window::GateTest, &read)?;
        let v = evaluate(ctx, &data, "rehearsal_gate")?;
        let out = ctx.path("results/bot1/05_account/rehearsal");
        report(ctx, &v, "rehearsal_gate", Some(&out))?;
        let p6 = backtest::picking::run_routine(
            ctx,
            &data,
            &spec,
            ctx.settings.research.windows.gate_test.start,
            &ctx.path("results/bot1/06_picking/rehearsal"),
            false,
        )?;
        println!(
            "rehearsal on the gate-test window: final return/yr {}%, core alone {}%; routine roster changes {}",
            pct(v["final"]["normal_costs"]["return_per_year"]
                .as_f64()
                .unwrap_or(f64::NAN)),
            pct(v["core_alone"]["normal_costs"]["return_per_year"]
                .as_f64()
                .unwrap_or(f64::NAN)),
            p6["roster_changes"]
        );
        return Ok(());
    }
    let log = ctx.path("logs/access_log.jsonl");
    if log.exists()
        && std::fs::read_to_string(&log)?
            .lines()
            .any(|l| !l.trim().is_empty())
    {
        bail!(
            "logs/access_log.jsonl already holds an unlock: the locked test is read once in the project"
        );
    }
    let reason = format!(
        "The project's one read of the locked test: Bot 1 Prompt 5 step 6 (the finished account, version id {}, \
         with the core alone beside it and both funding ways, plus the full-run overview) and Prompt 6's \
         quarterly re-pick routine over the same read, as Jeszie chose",
        spec.version_id()?
    );
    let data = ctx.store.unlock_locked_test(&reason, &read)?;
    let v = evaluate(ctx, &data, "locked")?;
    report(ctx, &v, "locked", None)?;
    let p6 = backtest::picking::run_routine(
        ctx,
        &data,
        &spec,
        ctx.settings.research.windows.locked_test.start,
        &ctx.path("results"),
        true,
    )?;
    let lk = &p6["routine"]["locked_dates"];
    println!(
        "FINGERPRINT P6: decisions={}, average sleeves held={:.2}, roster changes={}, routine return/yr={}%, routine max DD={}%, core return/yr={}%, locked-dates routine return/yr={}%, latest roster={}",
        p6["decisions"],
        p6["average_sleeves_held"].as_f64().unwrap_or(0.0),
        p6["roster_changes"],
        pct(p6["routine"]["whole"]["return_per_year"]
            .as_f64()
            .unwrap_or(f64::NAN)),
        pct(p6["routine"]["whole"]["max_drawdown"]
            .as_f64()
            .unwrap_or(f64::NAN)),
        pct(p6["core_alone"]["whole"]["return_per_year"]
            .as_f64()
            .unwrap_or(f64::NAN)),
        pct(lk["return_per_year"].as_f64().unwrap_or(f64::NAN)),
        p6["latest_roster"]
            .as_array()
            .map(|a| a
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join("; "))
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| "empty".into())
    );
    Ok(())
}

fn report(ctx: &Ctx, locked: &Value, tag: &str, out: Option<&std::path::Path>) -> Result<()> {
    let dest = |real: &str, name: &str| match out {
        Some(o) => o.join(name),
        None => ctx.path(real),
    };
    let runs = ctx.path("results/bot1/05_account/runs");
    let before: Value = serde_json::from_str(&std::fs::read_to_string(
        ctx.path("results/bot1/05_account/before_locked.json"),
    )?)?;
    let picked: Value = serde_json::from_str(&std::fs::read_to_string(
        ctx.path("results/bot1/05_account/picked.json"),
    )?)?;
    let spec: AccountSpec = serde_json::from_value(before["spec"].clone())?;
    let w = &before["windows"];
    let all =
        json!({"training": w["training"], "gate_test": w["gate_test"], "locked_test": locked});
    let unlocks: Vec<Value> = if tag == "locked" {
        std::fs::read_to_string(ctx.path("logs/access_log.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(serde_json::from_str)
            .collect::<std::result::Result<_, _>>()?
    } else {
        vec![]
    };
    let account = json!({"version_id": spec.version_id()?, "spec": spec, "picking": picked, "windows": all,
        "locked_test_unlocks": unlocks,
        "note": "The core and the sleeves were filtered on the gate test, so the gate-test numbers flatter the account; the locked test is the fair one."});
    write_json(&dest("results/account.json", "account.json"), &account)?;

    let get = |win: &str, who: &str, c: &str, k: &str| all[win][who][c][k].as_f64();
    let mut md = format!(
        "# Core and sleeves together (Bot 1 Prompt 5)\n\nAccount version id `{}`. Rules in results/final_rules.md. Every number is in results/account.json under windows.<window>.<run>.\n\n\
        **The core and the sleeves were filtered on the gate test, so the gate-test numbers flatter the account. The locked test, read once, is the fair one.** Nothing was changed because of it.\n\n\
        | window | run | return/yr | max DD | return/DD | trades/yr | costs paid | return/yr at 2x costs | max DD at 2x costs |\n|---|---|---|---|---|---|---|---|---|\n",
        spec.version_id()?
    );
    for win in ["training", "gate_test", "locked_test"] {
        for who in ["final", "other_funding", "core_alone"] {
            md.push_str(&format!(
                "| {win} | {who} | {}% | {}% | {} | {:.1} | ${:.2} | {}% | {}% |\n",
                pct(get(win, who, "normal_costs", "return_per_year").unwrap_or(f64::NAN)),
                pct(get(win, who, "normal_costs", "max_drawdown").unwrap_or(f64::NAN)),
                ratio(get(win, who, "normal_costs", "return_per_drawdown")),
                all[win][who]["trades_per_year"]
                    .as_f64()
                    .unwrap_or(f64::NAN),
                get(win, who, "normal_costs", "costs_paid").unwrap_or(f64::NAN),
                pct(get(win, who, "double_costs", "return_per_year").unwrap_or(f64::NAN)),
                pct(get(win, who, "double_costs", "max_drawdown").unwrap_or(f64::NAN))
            ));
        }
    }
    md.push_str("\n## Skipped sleeve trades (could not afford one share)\n\n");
    let mut skipped_total = 0;
    for win in ["training", "gate_test", tag] {
        let p = runs.join(format!("{win}_final.json"));
        if let Ok(t) = std::fs::read_to_string(&p) {
            let r: AccountRun = serde_json::from_str(&t)?;
            skipped_total += r.skipped.len();
            for s in &r.skipped {
                md.push_str(&format!(
                    "- {win}: {} {} on {}, slot ${:.2}, price ${:.2}\n",
                    s.sleeve, s.ticker, s.date, s.slot_dollars, s.price
                ));
            }
            let profit = r.equity.last().copied().unwrap_or(r.starting_money) - r.starting_money;
            md.push_str(&format!(
                "- {win}: commissions ${:.2} = {} of profit (${:.2})\n",
                r.commissions,
                if profit > 0.0 {
                    format!("{}%", pct(r.commissions / profit))
                } else {
                    "n/a (no profit)".into()
                },
                profit
            ));
        }
    }
    if skipped_total == 0 {
        md.push_str("- none\n");
    }
    write_text(&dest("reports/account.md", "account.md"), &md)?;

    let sec = dest("results/bot1/05_account", "05_account");
    let steps: Vec<Vec<String>> = picked["picking_steps"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            vec![
                s["step"].to_string(),
                s["added"]
                    .as_str()
                    .unwrap_or(if s["step"] == json!(0) {
                        "core alone"
                    } else {
                        "(none)"
                    })
                    .into(),
                num(s["return_per_drawdown"].as_f64()),
            ]
        })
        .collect();
    write_csv(
        &sec.join("picking_steps.csv"),
        &["step", "added", "train_return_per_drawdown"],
        &steps,
    )?;
    let mut table = vec![];
    for win in ["training", "gate_test", "locked_test"] {
        for who in ["final", "other_funding", "core_alone"] {
            table.push(vec![
                win.into(),
                who.into(),
                num(get(win, who, "normal_costs", "return_per_year")),
                num(get(win, who, "normal_costs", "max_drawdown")),
                num(get(win, who, "normal_costs", "return_per_drawdown")),
                num(all[win][who]["trades_per_year"].as_f64()),
                num(get(win, who, "normal_costs", "costs_paid")),
                num(get(win, who, "double_costs", "return_per_year")),
                num(get(win, who, "double_costs", "max_drawdown")),
            ]);
        }
    }
    write_csv(
        &sec.join("windows.csv"),
        &[
            "window",
            "run",
            "return_per_year",
            "max_drawdown",
            "return_per_drawdown",
            "trades_per_year",
            "costs_paid",
            "return_per_year_double_costs",
            "max_drawdown_double_costs",
        ],
        &table,
    )?;
    let mut eq = vec![];
    let mut borrowed = vec![];
    let mut held = vec![];
    for (win, tag) in [
        ("training", "training"),
        ("gate test", "gate_test"),
        ("locked test", tag),
    ] {
        for who in ["final", "core_alone"] {
            let r: AccountRun = serde_json::from_str(&std::fs::read_to_string(
                runs.join(format!("{tag}_{who}.json")),
            )?)?;
            let mut peak = r.starting_money;
            for (d, e) in r.dates.iter().zip(&r.equity) {
                peak = peak.max(*e);
                eq.push(vec![
                    d.to_string(),
                    win.into(),
                    who.into(),
                    e.to_string(),
                    ((peak - e) / peak).to_string(),
                ]);
            }
            if who == "final" {
                for ((d, b), v) in r.dates.iter().zip(&r.borrowed).zip(&r.values) {
                    borrowed.push(vec![d.to_string(), win.into(), b.to_string()]);
                    for (k, x) in v {
                        held.push(vec![d.to_string(), win.into(), k.clone(), x.to_string()]);
                    }
                }
            }
        }
    }
    write_csv(
        &sec.join("equity.csv"),
        &["date", "window", "run", "equity", "drawdown"],
        &eq,
    )?;
    write_csv(
        &sec.join("borrowed.csv"),
        &["date", "window", "borrowed"],
        &borrowed,
    )?;
    write_csv(
        &sec.join("holdings.csv"),
        &["date", "window", "ticker", "value"],
        &held,
    )?;
    let corr = &picked["correlation"];
    let names: Vec<String> = std::iter::once("core".to_string())
        .chain(spec.sleeves.iter().map(|s| s.0.clone()))
        .collect();
    let crow: Vec<Vec<String>> = names
        .iter()
        .map(|a| {
            let mut r = vec![a.clone()];
            r.extend(names.iter().map(|b| num(corr[a][b].as_f64())));
            r
        })
        .collect();
    let mut ch = vec!["name"];
    ch.extend(names.iter().map(String::as_str));
    write_csv(&sec.join("correlation.csv"), &ch, &crow)?;

    let ov = dest("results/bot1/00_overview", "00_overview");
    let mut bt = vec![];
    let core: Value =
        serde_json::from_str(&std::fs::read_to_string(ctx.path("results/core.json"))?)?;
    for (win, key) in [("training", "training"), ("gate_test", "gate_test")] {
        let m = &core[key]["normal_costs"];
        bt.push(vec![
            "core".into(),
            core["version_id"].as_str().unwrap_or("").into(),
            win.into(),
            num(m["return_per_year"].as_f64()),
            num(m["max_drawdown"].as_f64()),
            num(m["return_per_drawdown"].as_f64()),
            "results/core.json".into(),
        ]);
    }
    let sleeves: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(
        ctx.path("results/bot1/04_sleeves/rows.json"),
    )?)?;
    for r in sleeves.iter().filter(|r| r["gate"]["stage"] == json!(6)) {
        let g = &r["gate"];
        for (win, m) in [
            ("training", &g["training"]),
            ("gate_test", &g["gate"]["normal_costs"]),
        ] {
            bt.push(vec![
                g["name"].as_str().unwrap_or("").into(),
                g["version_id"].as_str().unwrap_or("").into(),
                win.into(),
                num(m["return_per_year"].as_f64()),
                num(m["max_drawdown"].as_f64()),
                num(m["return_per_drawdown"].as_f64()),
                "results/sleeves.csv".into(),
            ]);
        }
    }
    for win in ["training", "gate_test", "locked_test"] {
        bt.push(vec![
            "account".into(),
            spec.version_id()?,
            win.into(),
            num(get(win, "final", "normal_costs", "return_per_year")),
            num(get(win, "final", "normal_costs", "max_drawdown")),
            num(get(win, "final", "normal_costs", "return_per_drawdown")),
            "results/account.json".into(),
        ]);
    }
    write_csv(
        &ov.join("backtests.csv"),
        &[
            "backtest",
            "version_id",
            "window",
            "return_per_year",
            "max_drawdown",
            "return_per_drawdown",
            "source",
        ],
        &bt,
    )?;
    let full: AccountRun = serde_json::from_str(&std::fs::read_to_string(
        runs.join(format!("{tag}_full_run.json")),
    )?)?;
    let bh: backtest::engine::Run = serde_json::from_str(&std::fs::read_to_string(
        runs.join(format!("{tag}_full_buy_and_hold.json")),
    )?)?;
    let rows: Vec<Vec<String>> = full
        .dates
        .iter()
        .zip(&full.equity)
        .zip(&bh.equity)
        .map(|((d, a), b)| vec![d.to_string(), a.to_string(), b.to_string()])
        .collect();
    write_csv(
        &ov.join("full_run.csv"),
        &["date", "account", "market_buy_and_hold"],
        &rows,
    )?;
    write_text(&ov.join("final_rules.md"), &final_rules(&spec))?;

    let tr = |k: &str| get("training", "final", "normal_costs", k).unwrap_or(f64::NAN);
    let lk = |k: &str| get("locked_test", "final", "normal_costs", k).unwrap_or(f64::NAN);
    let skipped: usize = all["training"]["final"]["skipped_trades"]
        .as_u64()
        .unwrap_or(0) as usize
        + all["gate_test"]["final"]["skipped_trades"]
            .as_u64()
            .unwrap_or(0) as usize
        + all["locked_test"]["final"]["skipped_trades"]
            .as_u64()
            .unwrap_or(0) as usize;
    if out.is_some() {
        print!(
            "REHEARSAL on the gate-test window (not the fingerprint; \"locked\" numbers are gate-test numbers): "
        );
    }
    println!(
        "FINGERPRINT P5: core={}/{}, sleeves={}, funding={}, size rule={}, skipped trades={}, train return/yr={}%, train max DD={}%, locked return/yr={}%, locked max DD={}%",
        spec.engine,
        spec.safe,
        spec.sleeves
            .iter()
            .map(|s| s.0.clone())
            .collect::<Vec<_>>()
            .join("; "),
        match spec.funding {
            Funding::OnTop => "on_top",
            Funding::Inside => "inside",
        },
        if spec.size_rule { "on" } else { "off" },
        skipped,
        pct(tr("return_per_year")),
        pct(tr("max_drawdown")),
        pct(lk("return_per_year")),
        pct(lk("max_drawdown"))
    );
    Ok(())
}

fn training_args(rest: &[&str]) -> Result<(Funding, bool)> {
    Ok(match rest {
        [] => (Funding::Inside, false),
        ["--final"] => (Funding::Inside, true),
        ["--pick-funding", "on_top"] => (Funding::OnTop, false),
        ["--pick-funding", "on_top", "--final"] => (Funding::OnTop, true),
        _ => bail!("usage: bot1_account training [--pick-funding on_top] [--final]"),
    })
}

fn main() -> Result<()> {
    let ctx = Ctx::load()?;
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("training") => {
            let rest: Vec<&str> = args[2..].iter().map(String::as_str).collect();
            let (funding, make_final) = training_args(&rest)?;
            training(&ctx, funding, make_final)
        }
        Some("rehearse") => locked(&ctx, true),
        Some("report") => {
            let rehearsal = args.get(2).map(String::as_str) == Some("--rehearsal");
            let tag = if rehearsal {
                "rehearsal_gate"
            } else {
                "locked"
            };
            let saved: Value = serde_json::from_str(
                &std::fs::read_to_string(ctx.path(&format!("results/bot1/05_account/{tag}.json")))
                    .with_context(|| format!("no saved {tag} runs"))?,
            )?;
            let out = ctx.path("results/bot1/05_account/rehearsal");
            report(&ctx, &saved, tag, rehearsal.then_some(out.as_path()))
        }
        Some("locked") if args.get(2).map(String::as_str) == Some("--yes-unlock-locked-test") => {
            locked(&ctx, false)
        }
        _ => bail!(
            "usage: bot1_account training [--pick-funding on_top] [--final] | rehearse | report [--rehearsal] | locked --yes-unlock-locked-test"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{Funding, splice_bot1, training_args};

    #[test]
    fn only_final_makes_an_account_final() {
        assert_eq!(training_args(&[]).unwrap(), (Funding::Inside, false));
        assert_eq!(
            training_args(&["--pick-funding", "on_top"]).unwrap(),
            (Funding::OnTop, false)
        );
        assert_eq!(
            training_args(&["--final"]).unwrap(),
            (Funding::Inside, true)
        );
        assert_eq!(
            training_args(&["--pick-funding", "on_top", "--final"]).unwrap(),
            (Funding::OnTop, true)
        );
        assert!(training_args(&["--yes"]).is_err());
        assert!(training_args(&["--final", "--pick-funding", "on_top"]).is_err());
    }

    #[test]
    fn rewriting_bot1_keeps_the_limits_above_and_below() {
        let text = "mode: paper\nlimits:\n  bot1: {per_order: 7500, per_day: 20000}\n\n\
                    # Bot 1's rules, old\nbot1:\n  slot: 0.10\n  sleeves:\n    - {a: 1}\n\n\
                    # Order limits\nlimits2:\n  claude: {per_order: 7500}\n";
        let out = splice_bot1(text, "# Bot 1's rules, new\nbot1:\n  slot: 0.20\n").unwrap();
        assert!(
            out.starts_with("mode: paper\nlimits:\n  bot1: {per_order: 7500, per_day: 20000}\n")
        );
        assert!(out.contains("  slot: 0.20\n"));
        assert!(!out.contains("slot: 0.10"));
        assert!(out.ends_with("# Order limits\nlimits2:\n  claude: {per_order: 7500}\n"));
    }

    #[test]
    fn rewriting_bot1_against_the_real_config_keeps_every_other_line() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let text = std::fs::read_to_string(root.join("config/system.yaml")).unwrap();
        let start = text.find("# Bot 1's rules").unwrap();
        let out = splice_bot1(&text, &text[start..]).unwrap();
        let a: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        let b: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(a, b);
        assert!(
            a["limits"]["bot1"].is_mapping()
                && a["borrow"]["bot1"].as_str() == Some("sleeve_slots")
        );
    }
}
