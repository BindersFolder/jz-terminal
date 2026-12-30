use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde_json::{Value, json};
use station_core::WindowDates;

use crate::account::{
    AccountRun, AccountSpec, Roster, account_market, run_account, run_account_rosters,
};
use crate::bot1::Ctx;
use crate::metrics::BARS_PER_YEAR;
use crate::out::{num, pct, ratio, write_csv, write_json, write_text};
use crate::prices::WindowData;
use crate::repick::{RepickRoster, RepickSettings, quarter_ends, repick};

pub const DECISIONS: usize = 11;

pub fn slice(run: &AccountRun, from: NaiveDate) -> Value {
    let Some(i) = run.dates.iter().position(|d| *d >= from) else {
        return json!(null);
    };
    let start = if i == 0 {
        run.starting_money
    } else {
        run.equity[i - 1]
    };
    let eq = &run.equity[i..];
    let n = eq.len() as f64;
    let end = *eq.last().expect("closes");
    let rpy = (end / start).powf(BARS_PER_YEAR / n) - 1.0;
    let (mut peak, mut dd) = (start, 0.0_f64);
    for e in eq {
        peak = peak.max(*e);
        dd = dd.max((peak - e) / peak);
    }
    json!({"from": run.dates[i], "to": run.dates.last(), "closes": eq.len(), "start_equity": start, "end_equity": end,
           "return_per_year": rpy, "max_drawdown": dd, "return_per_drawdown": if dd > 0.0 { json!(rpy / dd) } else { json!(null) }})
}

pub fn run_routine(
    ctx: &Ctx,
    data: &WindowData,
    config_spec: &AccountSpec,
    headline_from: NaiveDate,
    out: &Path,
    real: bool,
) -> Result<Value> {
    let sleeves = ctx.settings.research.sleeve_tickers()?;
    let market_days: Vec<NaiveDate> = data.series[&ctx.bot1.market]
        .iter()
        .map(|b| b.date)
        .collect();
    let as_ofs = quarter_ends(&market_days, data.dates.end, DECISIONS);
    let settings = RepickSettings::default();
    let cfg = ctx.sleeve_cfg();
    let repick_dir = if real {
        ctx.path("results/repick")
    } else {
        out.join("repick")
    };

    let mut rosters: Vec<RepickRoster> = vec![];
    for d in &as_ofs {
        let r = repick(&data.series, data.unlock, &sleeves, *d, &cfg, &settings)?;
        write_json(&repick_dir.join(format!("{d}.json")), &r)?;
        println!(
            "roster as of {d}: {}",
            r.roster
                .iter()
                .map(|x| x.0.clone())
                .collect::<Vec<_>>()
                .join(", ")
        );
        rosters.push(r);
    }
    let names = |r: &RepickRoster| {
        r.roster
            .iter()
            .map(|x| x.0.clone())
            .collect::<BTreeSet<_>>()
    };
    let changes = rosters
        .windows(2)
        .filter(|w| names(&w[0]) != names(&w[1]))
        .count();
    let avg_held =
        rosters.iter().map(|r| r.roster.len()).sum::<usize>() as f64 / rosters.len() as f64;

    let first = *as_ofs.first().context("no quarter ends in the data")?;
    let start = *market_days
        .iter()
        .find(|d| **d > first)
        .context("no day after the first decision")?;
    let window = WindowDates {
        start,
        end: data.dates.end,
    };
    let routine_spec = {
        let mut s = config_spec.clone();
        s.sleeves.clear();
        s
    };
    let core_spec = {
        let mut s = config_spec.clone();
        s.sleeves.clear();
        s.size_rule = false;
        s
    };
    let mut all = config_spec.clone();
    for r in &rosters {
        all.sleeves.extend(r.roster.iter().cloned());
    }
    let (mut sig, held) = all.tickers();
    if !sig.contains(&ctx.bot1.market) {
        sig.push(ctx.bot1.market.clone());
    }
    let wd = WindowData {
        window: data.window,
        dates: window,
        series: data.series.clone(),
        unlock: data.unlock,
    };
    let s: Vec<&str> = sig.iter().map(String::as_str).collect();
    let h: Vec<&str> = held.iter().map(String::as_str).collect();
    let m = account_market(&wd, &s, &h)?;
    let schedule: Vec<Roster> = rosters
        .iter()
        .map(|r| (r.as_of, r.roster.clone()))
        .collect();
    let routine = run_account_rosters(&routine_spec, &m, &schedule)?;
    let core = run_account(&core_spec, &m)?;
    let fixed = run_account(config_spec, &m)?;
    let tag = if real { "picking" } else { "rehearsal" };
    for (n, r) in [
        ("routine", &routine),
        ("core_alone", &core),
        ("fixed_sleeves", &fixed),
    ] {
        write_json(
            &ctx.path(&format!("results/bot1/06_picking/runs/{tag}_{n}.json")),
            r,
        )?;
    }
    let summary = |r: &AccountRun| {
        let m = r.metrics();
        json!({"whole": {"return_per_year": m.return_per_year, "max_drawdown": m.max_drawdown,
                         "return_per_drawdown": m.return_per_drawdown, "costs_paid": m.costs_paid,
                         "trades_per_year": r.trades_per_year(), "interest": r.interest},
               "locked_dates": slice(r, headline_from)})
    };
    let latest = rosters.last().expect("rosters");
    let result = json!({
        "decisions": rosters.len(),
        "as_of_dates": as_ofs,
        "rosters": rosters.iter().map(|r| json!({"as_of": r.as_of, "roster": r.roster.iter().map(|x| &x.0).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "roster_changes": changes,
        "average_sleeves_held": avg_held,
        "backtest_window": window,
        "headline_from": headline_from,
        "routine": summary(&routine),
        "core_alone": summary(&core),
        "fixed_sleeves": summary(&fixed),
        "version_ids": {"routine_base": routine_spec.version_id()?, "core_alone": core_spec.version_id()?, "fixed_sleeves": config_spec.version_id()?},
        "latest_roster": latest.roster.iter().map(|x| &x.0).collect::<Vec<_>>(),
        "config_sleeves": config_spec.sleeves.iter().map(|x| &x.0).collect::<Vec<_>>(),
        "note": "A check on the routine, not a gate: nothing changes because of it. The sleeves in config/system.yaml were chosen with training and the gate test, so only the locked-test dates are a fair comparison with them.",
    });
    let dbl = |spec: &AccountSpec, rosters: Option<&[Roster]>| -> Result<Value> {
        let mut d = spec.clone();
        d.costs = d.costs.times(2.0);
        let r = match rosters {
            Some(x) => run_account_rosters(&d, &m, x)?,
            None => run_account(&d, &m)?,
        };
        Ok(summary(&r))
    };
    let mut result = result;
    result["double_costs"] = json!({
        "routine": dbl(&routine_spec, Some(&schedule))?,
        "core_alone": dbl(&core_spec, None)?,
        "fixed_sleeves": dbl(config_spec, None)?,
    });
    let json_path = if real {
        ctx.path("results/picking.json")
    } else {
        out.join("picking.json")
    };
    write_json(&json_path, &result)?;
    write_outputs(ctx, &result, &rosters, &routine, &core, &fixed, out, real)?;
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn write_outputs(
    ctx: &Ctx,
    r: &Value,
    rosters: &[RepickRoster],
    routine: &AccountRun,
    core: &AccountRun,
    fixed: &AccountRun,
    out: &Path,
    real: bool,
) -> Result<()> {
    let sec = if real {
        ctx.path("results/bot1/06_picking")
    } else {
        out.join("06_picking")
    };
    let mut ever: Vec<String> = rosters
        .iter()
        .flat_map(|x| x.roster.iter().map(|y| y.0.clone()))
        .collect();
    ever.sort();
    ever.dedup();
    let mut header = vec!["sleeve".to_string()];
    header.extend(rosters.iter().map(|x| x.as_of.to_string()));
    let rows: Vec<Vec<String>> = ever
        .iter()
        .map(|n| {
            let mut row = vec![n.clone()];
            row.extend(rosters.iter().map(|x| {
                if x.roster.iter().any(|y| &y.0 == n) {
                    "held".into()
                } else {
                    String::new()
                }
            }));
            row
        })
        .collect();
    let hr: Vec<&str> = header.iter().map(String::as_str).collect();
    write_csv(&sec.join("grid.csv"), &hr, &rows)?;
    let mut eq = vec![];
    for (n, run) in [
        ("routine", routine),
        ("core alone", core),
        ("fixed sleeves", fixed),
    ] {
        for (d, e) in run.dates.iter().zip(&run.equity) {
            eq.push(vec![d.to_string(), n.into(), e.to_string()]);
        }
    }
    write_csv(&sec.join("equity.csv"), &["date", "run", "equity"], &eq)?;
    let mut t = vec![];
    for who in ["routine", "core_alone", "fixed_sleeves"] {
        for span in ["whole", "locked_dates"] {
            let v = &r[who][span];
            let d = &r["double_costs"][who][span];
            t.push(vec![
                who.into(),
                span.into(),
                num(v["return_per_year"].as_f64()),
                num(v["max_drawdown"].as_f64()),
                num(v["return_per_drawdown"].as_f64()),
                num(d["return_per_year"].as_f64()),
                num(d["max_drawdown"].as_f64()),
            ]);
        }
    }
    write_csv(
        &sec.join("table.csv"),
        &[
            "run",
            "span",
            "return_per_year",
            "max_drawdown",
            "return_per_drawdown",
            "return_per_year_double_costs",
            "max_drawdown_double_costs",
        ],
        &t,
    )?;

    let g = |who: &str, span: &str, k: &str| r[who][span][k].as_f64();
    let head = format!(
        "Headline: the picking routine over the locked-test dates ({} to {}): return/yr {}%, max drawdown {}%, return per drawdown {} \
         ({}% / {}% at double costs). It is the only run where nothing was picked with hindsight.",
        r["routine"]["locked_dates"]["from"].as_str().unwrap_or("?"),
        r["routine"]["locked_dates"]["to"].as_str().unwrap_or("?"),
        pct(g("routine", "locked_dates", "return_per_year").unwrap_or(f64::NAN)),
        pct(g("routine", "locked_dates", "max_drawdown").unwrap_or(f64::NAN)),
        ratio(g("routine", "locked_dates", "return_per_drawdown")),
        pct(
            r["double_costs"]["routine"]["locked_dates"]["return_per_year"]
                .as_f64()
                .unwrap_or(f64::NAN)
        ),
        pct(r["double_costs"]["routine"]["locked_dates"]["max_drawdown"]
            .as_f64()
            .unwrap_or(f64::NAN)),
    );
    let ov = if real {
        ctx.path("results/bot1/00_overview")
    } else {
        out.join("00_overview")
    };
    write_text(
        &ov.join("headline.md"),
        &(head.clone() + "\n\nSource: results/picking.json, routine.locked_dates.\n"),
    )?;

    let mut md = format!(
        "# Test the picking (Bot 1 Prompt 6)\n\n**{head}**\n\n\
        This is a check on the routine, not a gate; nothing changes because of it. \
        The sleeves in config/system.yaml were chosen with training and the gate test, so over the whole stretch they look better than they would have in real time; \
        only the locked-test dates are a fair comparison with them.\n\n\
        Decisions: {} quarter ends; roster changes {}; average sleeves held {:.2}. Every roster is in results/repick/<date>.json.\n\n\
        | run | span | return/yr | max DD | return/DD | return/yr at 2x costs | max DD at 2x costs |\n|---|---|---|---|---|---|---|\n",
        r["decisions"],
        r["roster_changes"],
        r["average_sleeves_held"].as_f64().unwrap_or(0.0)
    );
    for row in &t {
        md.push_str(&format!(
            "| {} | {} | {}% | {}% | {} | {}% | {}% |\n",
            row[0],
            row[1],
            pct(row[2].parse().unwrap_or(f64::NAN)),
            pct(row[3].parse().unwrap_or(f64::NAN)),
            ratio(row[4].parse().ok()),
            pct(row[5].parse().unwrap_or(f64::NAN)),
            pct(row[6].parse().unwrap_or(f64::NAN))
        ));
    }
    let made_money = routine.equity.last().copied().unwrap_or(0.0) > routine.starting_money;
    md.push_str(&format!(
        "\nThe routine {} money over the whole stretch; its return per drawdown was {} against the core alone's {}.\n\n## Rosters\n\n",
        if made_money { "made" } else { "lost" },
        ratio(g("routine", "whole", "return_per_drawdown")),
        ratio(g("core_alone", "whole", "return_per_drawdown"))
    ));
    for x in rosters {
        md.push_str(&format!(
            "- {}: {}\n",
            x.as_of,
            if x.roster.is_empty() {
                "(empty)".into()
            } else {
                x.roster
                    .iter()
                    .map(|y| y.0.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        ));
    }
    md.push_str(&format!("\n## Latest roster against config/system.yaml\n\n- Re-pick as of {}: {}\n- config/system.yaml: {}\n\nNothing was changed.\n",
        rosters.last().map(|x| x.as_of.to_string()).unwrap_or_default(),
        r["latest_roster"], r["config_sleeves"]));
    let md_path = if real {
        ctx.path("reports/picking.md")
    } else {
        out.join("picking.md")
    };
    write_text(&md_path, &md)?;
    Ok(())
}
