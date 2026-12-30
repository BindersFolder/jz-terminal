use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use backtest::Window;
use backtest::bot1::Ctx;
use backtest::out::write_json;
use chrono::NaiveDate;
use serde_json::json;
use station_core::Bar;
use strategies::indicators::{rsi, sma};
use strategies::rules::RuleSpec;
use strategies::trend::{Line, TrendSwitch};
use strategies::{MarketView, Strategy, Targets};

type Lined = (
    Vec<NaiveDate>,
    BTreeMap<String, Vec<Bar>>,
    BTreeMap<String, Vec<Bar>>,
);

fn lined(
    tickers: &[&str],
    a: &BTreeMap<String, Vec<Bar>>,
    b: &BTreeMap<String, Vec<Bar>>,
) -> Result<Lined> {
    let mut days: Option<std::collections::BTreeSet<NaiveDate>> = None;
    for t in tickers {
        for src in [a, b] {
            let d: std::collections::BTreeSet<NaiveDate> = src
                .get(*t)
                .with_context(|| format!("no {t}"))?
                .iter()
                .filter(|x| x.close.is_finite())
                .map(|x| x.date)
                .collect();
            days = Some(match days {
                None => d,
                Some(x) => x.intersection(&d).copied().collect(),
            });
        }
    }
    let dates: Vec<NaiveDate> = days.unwrap_or_default().into_iter().collect();
    let pick = |src: &BTreeMap<String, Vec<Bar>>| -> BTreeMap<String, Vec<Bar>> {
        tickers
            .iter()
            .map(|t| {
                let v: Vec<Bar> = src[*t]
                    .iter()
                    .filter(|x| dates.binary_search(&x.date).is_ok())
                    .copied()
                    .collect();
                (t.to_string(), v)
            })
            .collect()
    };
    Ok((dates.clone(), pick(a), pick(b)))
}

fn targets(
    rule: &mut dyn Strategy,
    dates: &[NaiveDate],
    bars: &BTreeMap<String, Vec<Bar>>,
) -> Vec<Targets> {
    (1..=dates.len())
        .map(|n| rule.targets(&MarketView::new(dates, bars, n)))
        .collect()
}

fn same(a: &Targets, b: &Targets) -> bool {
    let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    keys.into_iter()
        .all(|k| (a.get(k).copied().unwrap_or(0.0) - b.get(k).copied().unwrap_or(0.0)).abs() < 1e-9)
}

fn main() -> Result<()> {
    let file = std::env::args()
        .nth(1)
        .context("usage: bot1_adjusted_check FILE (from station fetch-history)")?;
    let ctx = Ctx::load()?;
    let w = &ctx.settings.research.windows;
    let (from, to, locked) = (w.training.start, w.gate_test.end, w.locked_test.start);
    let ibkr: BTreeMap<String, Vec<Bar>> =
        serde_json::from_str(&std::fs::read_to_string(&file).with_context(|| file.clone())?)?;
    for (t, b) in &ibkr {
        if b.iter().any(|x| x.date >= locked) {
            bail!("{file} holds {t} bars from the locked test's first day {locked} on: refused");
        }
    }
    let b1 = ctx
        .settings
        .system
        .bot1
        .clone()
        .context("config/system.yaml has no bot1 section")?;
    let (engine, safe) = (b1.core.engine.clone(), b1.core.safe.clone());
    let mut want: Vec<String> = vec![engine.clone(), safe.clone()];
    want.extend(
        b1.sleeves
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.ticker.clone()),
    );
    let read: Vec<&str> = want.iter().map(String::as_str).collect();
    let research = ctx.store.read(Window::GateTest, &read)?;
    if research.series.values().flatten().any(|x| x.date >= locked) {
        bail!("the guard returned a bar from the locked window");
    }

    let in_window = |d: &NaiveDate| *d >= from && *d <= to;
    let mut report = BTreeMap::new();
    let mut all_agree = true;

    {
        let tk = [engine.as_str(), safe.as_str()];
        let (dates, a, b) = lined(&tk, &ibkr, &research.series)?;
        let mut ra = TrendSwitch::new(&engine, &safe, Line::Sma(b1.core.line_days));
        let mut rb = TrendSwitch::new(&engine, &safe, Line::Sma(b1.core.line_days));
        let ta = targets(&mut ra, &dates, &a);
        let tb = targets(&mut rb, &dates, &b);
        let days: Vec<usize> = (0..dates.len()).filter(|i| in_window(&dates[*i])).collect();
        let differ: Vec<String> = days
            .iter()
            .filter(|i| !same(&ta[**i], &tb[**i]))
            .map(|i| dates[*i].to_string())
            .collect();
        all_agree &= differ.is_empty();
        report.insert(
            "core trend switch".to_string(),
            json!({"rule": format!("{engine} over its {}-day line, else {safe}", b1.core.line_days),
                   "days_compared": days.len(), "first": dates[days[0]], "last": dates[*days.last().unwrap()],
                   "days_targets_differ": differ.len(), "differ_on": differ}),
        );
    }
    for s in b1.sleeves.iter().filter(|s| s.enabled) {
        let tk = [s.ticker.as_str()];
        let (dates, a, b) = lined(&tk, &ibkr, &research.series)?;
        let spec = RuleSpec::new(&s.family, &s.ticker, s.params.clone());
        let ta = targets(spec.build()?.as_mut(), &dates, &a);
        let tb = targets(spec.build()?.as_mut(), &dates, &b);
        let days: Vec<usize> = (0..dates.len()).filter(|i| in_window(&dates[*i])).collect();
        let differ: Vec<String> = days
            .iter()
            .filter(|i| !same(&ta[**i], &tb[**i]))
            .map(|i| dates[*i].to_string())
            .collect();
        let in_a = days
            .iter()
            .filter(|i| ta[**i].values().any(|v| *v > 0.0))
            .count();
        let in_b = days
            .iter()
            .filter(|i| tb[**i].values().any(|v| *v > 0.0))
            .count();
        all_agree &= differ.is_empty();
        report.insert(
            s.name.clone(),
            json!({"days_compared": days.len(), "days_in_ibkr": in_a, "days_in_research": in_b,
                   "days_targets_differ": differ.len(), "differ_on": differ}),
        );
    }
    let mut ind = BTreeMap::new();
    let rsi_below = b1
        .sleeves
        .first()
        .and_then(|s| s.params.get("rsi_below").copied())
        .unwrap_or(10.0);
    for t in &want {
        let (dates, a, b) = lined(&[t.as_str()], &ibkr, &research.series)?;
        let ca: Vec<f64> = a[t].iter().map(|x| x.close).collect();
        let cb: Vec<f64> = b[t].iter().map(|x| x.close).collect();
        let (la, lb) = (sma(&ca, b1.core.line_days), sma(&cb, b1.core.line_days));
        let (xa, xb) = (rsi(&ca, 2), rsi(&cb, 2));
        let days: Vec<usize> = (0..dates.len()).filter(|i| in_window(&dates[*i])).collect();
        let mut line_differ = vec![];
        let mut rsi_differ = vec![];
        let mut ratio = (f64::INFINITY, f64::NEG_INFINITY);
        let mut ret_gap: f64 = 0.0;
        let mut rsi_gap: f64 = 0.0;
        let mut line_gap: f64 = 0.0;
        for &i in &days {
            let r = ca[i] / cb[i];
            ratio = (ratio.0.min(r), ratio.1.max(r));
            if i > 0 {
                ret_gap = ret_gap.max(((ca[i] / ca[i - 1]) - (cb[i] / cb[i - 1])).abs());
            }
            if let (Some(p), Some(q)) = (la[i], lb[i]) {
                line_gap = line_gap.max((ca[i] / p - cb[i] / q).abs());
                if (ca[i] > p) != (cb[i] > q) {
                    line_differ.push(dates[i].to_string());
                }
            }
            if let (Some(p), Some(q)) = (xa[i], xb[i]) {
                rsi_gap = rsi_gap.max((p - q).abs());
                if (p < rsi_below) != (q < rsi_below) {
                    rsi_differ.push(dates[i].to_string());
                }
            }
        }
        all_agree &= line_differ.is_empty() && rsi_differ.is_empty();
        ind.insert(
            t.clone(),
            json!({"days_compared": days.len(),
                   "ibkr_over_research_close": {"min": ratio.0, "max": ratio.1},
                   "largest_daily_return_gap": ret_gap,
                   "largest_close_over_line_gap": line_gap,
                   "largest_rsi2_gap": rsi_gap,
                   "above_200_day_line_differs_on": line_differ,
                   format!("rsi2_under_{rsi_below}_differs_on"): rsi_differ}),
        );
    }
    let out = json!({
        "what": "IBKR ADJUSTED_LAST daily bars against the research file (Yahoo, auto_adjust), training and gate-test days only",
        "ibkr_file": file,
        "windows": {"from": from, "to": to},
        "locked_window_read": false,
        "rules": report,
        "indicators": ind,
        "signals_agree": all_agree,
    });
    write_json(&ctx.path("results/bot1/08_adjusted/check.json"), &out)?;
    println!("{}", serde_json::to_string_pretty(&out)?);
    println!(
        "FINGERPRINT ADJ: signals agree={}, days={} to {}",
        if all_agree { "yes" } else { "no" },
        from,
        to
    );
    Ok(())
}
