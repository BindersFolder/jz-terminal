use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use station_core::{Bar, ResearchSettings, WindowDates};
use strategies::rules::{Params, RuleSpec};
use strategies::sleeves::{Breakout, DipBuy};

use crate::bot1::funnel_stage;
use crate::engine::{Market, RunConfig, Trade, backtest};
use crate::funnel::{FunnelConfig, random_p};
use crate::gates::{GateCandidate, GateRow, GateSettings, gate_result, judge_gate, training_gates};
use crate::guard;
use crate::labels::{LabelSettings, keeps_going, snaps_back};
use crate::prices::{PriceStore, Window};

pub const SNAPS_BACK: &str = "SNAPS BACK";
pub const KEEPS_GOING: &str = "KEEPS GOING";

pub const RANDOM_SETS: usize = 1000;
pub const RANDOM_SEED: u64 = 7;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Family {
    pub name: &'static str,
    pub needs_label: &'static str,
    pub min_trades: Option<usize>,
    pub about: &'static str,
}

pub const FAMILIES: [Family; 7] = [
    Family {
        name: DipBuy::FAMILY,
        needs_label: SNAPS_BACK,
        min_trades: Some(15),
        about: "Buy a dip (2-day RSI low) in an uptrend; sell on a bounce above a short average, after some days, or at a stop.",
    },
    Family {
        name: Breakout::FAMILY,
        needs_label: KEEPS_GOING,
        min_trades: Some(6),
        about: "Buy a new high close in an uptrend; sell at a new low close, a close below the trend line, or a stop.",
    },
    Family {
        name: "THREE-DOWN",
        needs_label: SNAPS_BACK,
        min_trades: None,
        about: "Buy after some lower closes in a row in an uptrend; sell after an up close, after some days, or at a stop.",
    },
    Family {
        name: "IBS",
        needs_label: SNAPS_BACK,
        min_trades: None,
        about: "Buy a close near the day's low in an uptrend; sell after a close above the day before's high, after some days, or at a stop.",
    },
    Family {
        name: "BAND-DIP",
        needs_label: SNAPS_BACK,
        min_trades: None,
        about: "Buy a close far below its average (a band of standard deviations) in an uptrend; sell back above the average, after some days, or at a stop.",
    },
    Family {
        name: "MOMENTUM",
        needs_label: KEEPS_GOING,
        min_trades: None,
        about: "Buy when price is above a faster average that is above the trend line and higher than months ago; sell below the faster average, or at a stop.",
    },
    Family {
        name: "CALM-BREAKOUT",
        needs_label: KEEPS_GOING,
        min_trades: None,
        about: "Buy a new high close in an uptrend on a calm day; sell at a new low close, a close below the trend line, or a stop.",
    },
];

pub fn family(name: &str) -> Option<&'static Family> {
    FAMILIES.iter().find(|f| f.name == name)
}

pub fn defaults(name: &str) -> Result<Params> {
    match name {
        DipBuy::FAMILY => Ok(DipBuy::defaults()),
        Breakout::FAMILY => Ok(Breakout::defaults()),
        other => strategies::ideas::defaults(other),
    }
}

pub fn is_days(key: &str) -> bool {
    key.ends_with("_days")
}

pub fn check(spec: &RuleSpec) -> std::result::Result<(), String> {
    let Some(f) = family(&spec.family) else {
        return Err(format!(
            "{} is not a rule family this program knows: {}",
            spec.family,
            FAMILIES.map(|f| f.name).join(", ")
        ));
    };
    let want = defaults(f.name).map_err(|e| e.to_string())?;
    let missing: Vec<&str> = want
        .keys()
        .filter(|k| !spec.params.contains_key(*k))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(format!("{} needs {}", f.name, missing.join(", ")));
    }
    let extra: Vec<&str> = spec
        .params
        .keys()
        .filter(|k| !want.contains_key(*k))
        .map(String::as_str)
        .collect();
    if !extra.is_empty() {
        return Err(format!(
            "{} takes no {}: its numbers are {}",
            f.name,
            extra.join(", "),
            want.keys().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    numbers_ok(spec)?;
    for (label, n) in neighbors(spec) {
        if let Err(e) = numbers_ok(&n) {
            return Err(format!(
                "gate 5 would also test {label}, which cannot run ({e}): pick a number farther from the edge"
            ));
        }
    }
    if spec.ticker.trim().is_empty() {
        return Err("a rule needs a ticker".into());
    }
    spec.build().map(|_| ()).map_err(|e| format!("{e:#}"))
}

fn numbers_ok(spec: &RuleSpec) -> std::result::Result<(), String> {
    for (k, v) in &spec.params {
        if !v.is_finite() || *v <= 0.0 {
            return Err(format!("{k} must be a number above 0"));
        }
        if is_days(k) && (v.fract() != 0.0 || *v > 5000.0) {
            return Err(format!("{k} must be a whole number of days"));
        }
        if (k == "stop" || k == "ibs_below") && *v >= 1.0 {
            return Err(format!("{k} must be under 100%"));
        }
    }
    Ok(())
}

pub fn neighbors(spec: &RuleSpec) -> Vec<(String, RuleSpec)> {
    let p = |k: &str| spec.params.get(k).copied().unwrap_or(0.0);
    let moved = |k: &str, down: f64, up: f64| {
        let v = p(k);
        [(v - down, "-", down), (v + up, "+", up)]
            .into_iter()
            .map(|(nv, d, s)| (format!("{k} {d}{s} = {nv}"), spec.with(k, nv)))
            .collect::<Vec<_>>()
    };
    let steps: &[(&str, f64)] = match spec.family.as_str() {
        DipBuy::FAMILY => {
            let mut out = moved("rsi_below", 5.0, 5.0);
            out.extend(moved("exit_above_avg_days", 2.0, 5.0));
            return out;
        }
        Breakout::FAMILY => {
            let mut out = moved("high_days", 30.0, 50.0);
            out.extend(moved("low_days", 10.0, 30.0));
            return out;
        }
        "THREE-DOWN" => &[
            ("down_days", 1.0),
            ("max_days", 2.0),
            ("stop", 0.02),
            ("line_days", 50.0),
        ],
        "IBS" => &[
            ("ibs_below", 0.05),
            ("max_days", 2.0),
            ("stop", 0.02),
            ("line_days", 50.0),
        ],
        "BAND-DIP" => &[
            ("band_days", 5.0),
            ("band_sd", 0.5),
            ("max_days", 2.0),
            ("stop", 0.02),
            ("line_days", 50.0),
        ],
        "MOMENTUM" => &[
            ("fast_days", 10.0),
            ("mom_days", 21.0),
            ("stop", 0.02),
            ("line_days", 50.0),
        ],
        "CALM-BREAKOUT" => &[
            ("high_days", 10.0),
            ("low_days", 5.0),
            ("stop", 0.02),
            ("line_days", 50.0),
        ],
        _ => &[],
    };
    GateCandidate::step_neighbors(spec, steps)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Beat {
    pub beat: usize,
    pub of: usize,
    pub p: f64,
}

fn beat(trades: &[Trade], market: &Market, cfg: &RunConfig) -> Result<Option<Beat>> {
    if trades.is_empty() {
        return Ok(None);
    }
    let fc = FunnelConfig {
        run: *cfg,
        random_sets: RANDOM_SETS,
        seed: RANDOM_SEED,
    };
    let p = random_p(trades, market, &fc)?;
    let at_least = ((p * (RANDOM_SETS + 1) as f64).round() as usize).saturating_sub(1);
    Ok(Some(Beat {
        beat: RANDOM_SETS - at_least.min(RANDOM_SETS),
        of: RANDOM_SETS,
        p,
    }))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeRow {
    pub window: String,
    pub costs: String,
    pub entry_date: String,
    pub exit_date: String,
    pub entry_price: f64,
    pub exit_price: f64,
    pub ret: f64,
    pub pnl: f64,
    pub days: usize,
    pub stopped: bool,
    pub open_at_end: bool,
}

fn trade_rows(trades: &[Trade], window: &str, costs: &str) -> Vec<TradeRow> {
    trades
        .iter()
        .map(|t| TradeRow {
            window: window.into(),
            costs: costs.into(),
            entry_date: t.entry_date.to_string(),
            exit_date: t.exit_date.to_string(),
            entry_price: t.entry_price,
            exit_price: t.exit_price,
            ret: t.ret,
            pnl: t.pnl,
            days: t.bars_held,
            stopped: t.stopped,
            open_at_end: t.open_at_end,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Windows {
    pub data_start: String,
    pub training: WindowDates,
    pub gate_test: WindowDates,
    pub locked_start: String,
}

pub fn windows(r: &ResearchSettings) -> Windows {
    Windows {
        data_start: r.data.start.to_string(),
        training: r.windows.training,
        gate_test: r.windows.gate_test,
        locked_start: r.windows.locked_test.start.to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeskRun {
    pub spec: RuleSpec,
    pub version_id: String,
    pub windows: Windows,
    pub labels: Vec<String>,
    pub needs_label: String,
    pub gate: GateRow,
    pub passed: bool,
    pub funnel_stage: u8,
    pub funnel_stopped_at: String,
    pub second_ticker: Option<String>,
    pub random_training: Option<Beat>,
    pub random_training_double: Option<Beat>,
    pub random_gate: Option<Beat>,
    pub random_gate_double: Option<Beat>,
    pub gate_fresh: bool,
    pub trades: Vec<TradeRow>,
}

fn standard(spec: &RuleSpec) -> Result<Box<dyn strategies::Strategy>> {
    spec.build()
}

pub fn second_ticker(ticker: &str, market: &str) -> String {
    if ticker == market {
        "QQQ".into()
    } else {
        market.into()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum GateLogged {
    Never,
    Result(Value),
    Begun,
}

pub fn run(
    prices: &PriceStore,
    research: &ResearchSettings,
    spec: &RuleSpec,
    cfg: &RunConfig,
    logged: GateLogged,
    step: &mut dyn FnMut(&str) -> Result<()>,
    claim: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<DeskRun> {
    check(spec).map_err(anyhow::Error::msg)?;
    let fam = family(&spec.family).context("family")?;
    let t = spec.ticker.as_str();
    let market_ticker = research.bot1()?.market.clone();
    let second = second_ticker(t, &market_ticker);
    let have = prices.available()?;
    if !have.contains(&spec.ticker) {
        bail!("no history for {t} in the research data");
    }
    let second = have.contains(&second).then_some(second);

    step("reading training")?;
    let mut read = vec![t];
    if let Some(s) = &second {
        read.push(s);
    }
    let data = prices.read(Window::Training, &read)?;
    let market = Market::from_window(&data, &[t])?;

    step("look-ahead guard")?;
    let s2 = spec.clone();
    let factory = move |_: &Market| s2.build().expect("checked rule");
    guard::check(&factory, &market)?;

    step("labels")?;
    let ls = LabelSettings::standard(data.dates);
    let bars = &data.series[t];
    let mut labels = vec![];
    if keeps_going(bars, &ls).label {
        labels.push(KEEPS_GOING.to_string());
    }
    if snaps_back(bars, &ls, true).label {
        labels.push(SNAPS_BACK.to_string());
    }

    step("gates 1 to 5")?;
    let c = GateCandidate {
        name: format!("{t} {}", spec.family.to_lowercase()),
        spec: spec.clone(),
        fits: labels.iter().any(|l| l == fam.needs_label),
        min_trades: fam.min_trades,
        neighbors: neighbors(spec),
    };
    let gs = GateSettings::default();
    let mut row = training_gates(&c, &market, cfg, &gs)?;
    row.training_equity.clear();

    step("random entries")?;
    let mut s = spec.build()?;
    let (_, normal, double) = backtest(s.as_mut(), &market, cfg)?;
    let dcfg = RunConfig {
        costs: cfg.costs.times(2.0),
        ..*cfg
    };
    let random_training = beat(&normal.trades, &market, cfg)?;
    let random_training_double = beat(&double.trades, &market, &dcfg)?;
    let mut trades = trade_rows(&normal.trades, "training", "normal");

    step("funnel")?;
    let (funnel_stage_n, funnel_stopped_at) = {
        let second_rule = match &second {
            Some(s2) => Some(
                RuleSpec {
                    ticker: s2.clone(),
                    ..spec.clone()
                }
                .build()?,
            ),
            None => None,
        };
        let tickers: Vec<&str> = read.clone();
        let fm = Market::from_window(&data, &tickers)?;
        let fr = funnel_stage(spec.build()?, second_rule, &fm, cfg)?;
        (fr.stage, fr.stopped_at)
    };

    let mut gate_fresh = false;
    let (mut random_gate, mut random_gate_double) = (None, None);
    if row.stage == 5 {
        let g = match logged {
            GateLogged::Result(g) => Some(g),
            GateLogged::Begun => None,
            GateLogged::Never => {
                step("gate test")?;
                claim(&row.version_id).context(
                    "gate 6's once-log could not be written, so the gate test was not read",
                )?;
                let gd = prices.read(Window::GateTest, &[t])?;
                let gm = Market::from_window(&gd, &[t])?;
                let g = gate_result(spec, &gm, cfg, &standard)?;
                let mut s = spec.build()?;
                let (_, gn, gdbl) = backtest(s.as_mut(), &gm, cfg)?;
                random_gate = beat(&gn.trades, &gm, cfg)?;
                random_gate_double = beat(&gdbl.trades, &gm, &dcfg)?;
                trades.extend(trade_rows(&gn.trades, "gate test", "normal"));
                gate_fresh = true;
                Some(g)
            }
        };
        match g {
            Some(g) => judge_gate(&mut row, g, &gs),
            None => {
                row.stopped_at = format!(
                    "{}: begun once before for this rule and its result was not kept; the gate test is read once per rule, never twice",
                    crate::gates::STAGES[6]
                );
            }
        }
    }
    Ok(DeskRun {
        spec: spec.clone(),
        version_id: row.version_id.clone(),
        windows: windows(research),
        labels,
        needs_label: fam.needs_label.into(),
        passed: row.passed(),
        gate: row,
        funnel_stage: funnel_stage_n,
        funnel_stopped_at,
        second_ticker: second,
        random_training,
        random_training_double,
        random_gate,
        random_gate_double,
        gate_fresh,
        trades,
    })
}

pub fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let mut row = vec![];
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (true, _) => field.push(c),
            (false, '"') => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut field)),
            (false, '\n') => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (false, '\r') => {}
            (false, _) => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

pub fn write_prices(path: &Path, series: &BTreeMap<String, Vec<Bar>>) -> Result<()> {
    use parquet::data_type::{ByteArray, ByteArrayType, DoubleType, Int32Type};
    use parquet::file::writer::SerializedFileWriter;
    let schema = "message bars { required binary ticker (UTF8); required int32 date (DATE); \
        required double open; required double high; required double low; required double close; \
        required double volume; }";
    let schema = parquet::schema::parser::parse_message_type(schema)?;
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).context("date")?;
    let bars = || series.values().flatten();
    let names = series
        .iter()
        .flat_map(|(n, b)| b.iter().map(|_| ByteArray::from(n.as_str())));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut w = SerializedFileWriter::new(
        std::fs::File::create(path)?,
        schema.into(),
        Default::default(),
    )?;
    let mut g = w.next_row_group()?;
    let mut c = g.next_column()?.context("ticker")?;
    c.typed::<ByteArrayType>()
        .write_batch(&names.collect::<Vec<_>>(), None, None)?;
    c.close()?;
    let days: Vec<i32> = bars().map(|b| (b.date - epoch).num_days() as i32).collect();
    let mut c = g.next_column()?.context("date")?;
    c.typed::<Int32Type>().write_batch(&days, None, None)?;
    c.close()?;
    for of in [
        (|b| b.open) as fn(&Bar) -> f64,
        |b| b.high,
        |b| b.low,
        |b| b.close,
        |b| b.volume,
    ] {
        let mut c = g.next_column()?.context("prices")?;
        c.typed::<DoubleType>()
            .write_batch(&bars().map(of).collect::<Vec<_>>(), None, None)?;
        c.close()?;
    }
    g.close()?;
    w.close()?;
    Ok(())
}

pub fn made_up_bars(start: chrono::NaiveDate, end: chrono::NaiveDate, dips: bool) -> Vec<Bar> {
    use chrono::Datelike;
    let mut out = vec![];
    let mut d = start;
    let mut p = 100.0_f64;
    let mut i = 0u32;
    while d <= end {
        if d.weekday().num_days_from_monday() < 5 {
            i += 1;
            let longer = (i / 17) % 4 == 3;
            let step = if dips {
                match (i % 17, longer) {
                    (1, _) => -0.02,
                    (2, false) => 0.025,
                    (2, true) => -0.01,
                    (3, false) => 0.003,
                    (3, true) => 0.015,
                    _ => 0.0005,
                }
            } else {
                -0.0006 + 0.004 * ((i as f64) * 0.9).sin()
            };
            let o = p;
            let c = p * (1.0 + step);
            out.push(Bar {
                date: d,
                open: o,
                high: o.max(c) * 1.002,
                low: o.min(c) * 0.998,
                close: c,
                volume: 1_000_000.0,
            });
            p = c;
        }
        let Some(next) = d.succ_opt() else {
            break;
        };
        d = next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::STAGES;
    use chrono::NaiveDate;
    use station_core::Settings;

    fn research() -> ResearchSettings {
        Settings::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .unwrap()
            .research
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn prices(dir: &Path) -> PriceStore {
        let mut s = BTreeMap::new();
        s.insert(
            "SPY".to_string(),
            made_up_bars(day(2019, 6, 3), day(2026, 11, 25), true),
        );
        s.insert(
            "XLK".to_string(),
            made_up_bars(day(2019, 6, 3), day(2026, 11, 25), false),
        );
        let file = dir.join("data/prices.parquet");
        write_prices(&file, &s).unwrap();
        PriceStore::with_paths(research(), file, dir.join("logs/access_log.jsonl"))
    }

    fn cfg() -> RunConfig {
        RunConfig {
            start_cash: 1000.0,
            shares: crate::engine::Shares::Fractional,
            sizing: crate::engine::Sizing::Fixed(1000.0),
            costs: research().costs,
        }
    }

    #[test]
    fn check_takes_every_family_at_its_defaults_and_refuses_the_rest() {
        for f in FAMILIES {
            check(&RuleSpec::new(f.name, "SPY", defaults(f.name).unwrap())).unwrap();
        }
        let e = check(&RuleSpec::new("ZIGZAG", "SPY", Params::new())).unwrap_err();
        assert!(
            e.contains("not a rule family") && e.contains("DIP-BUY"),
            "{e}"
        );
        let mut p = DipBuy::defaults();
        p.remove("stop");
        let e = check(&RuleSpec::new("DIP-BUY", "SPY", p)).unwrap_err();
        assert!(e.contains("needs stop"), "{e}");
        let spec = RuleSpec::new("DIP-BUY", "SPY", DipBuy::defaults());
        let e = check(&spec.with("volume_above", 2.0)).unwrap_err();
        assert!(e.contains("takes no volume_above"), "{e}");
        assert!(check(&spec.with("line_days", 0.0)).is_err());
        assert!(check(&spec.with("line_days", 20.5)).is_err());
        assert!(check(&spec.with("stop", 1.5)).is_err());
        assert!(check(&spec.with("rsi_below", f64::NAN)).is_err());
        check(&spec.with("rsi_below", 6.0)).unwrap();
        let e = check(&spec.with("rsi_below", 5.0)).unwrap_err();
        assert!(e.contains("gate 5 would also test rsi_below -5 = 0"), "{e}");
        let three = RuleSpec::new(
            "THREE-DOWN",
            "SPY",
            strategies::ideas::defaults("THREE-DOWN").unwrap(),
        );
        assert!(check(&three.with("stop", 0.02)).is_err());
        assert!(check(&three.with("line_days", 50.0)).is_err());
        check(&three.with("stop", 0.03)).unwrap();
    }

    #[test]
    fn the_neighbors_are_the_searches_own() {
        let dip = RuleSpec::new("DIP-BUY", "SPY", DipBuy::defaults());
        let n: Vec<f64> = neighbors(&dip)
            .iter()
            .map(|(_, s)| s.params["rsi_below"] + s.params["exit_above_avg_days"])
            .collect();
        assert_eq!(n, [5.0 + 5.0, 15.0 + 5.0, 10.0 + 3.0, 10.0 + 10.0]);
        let three = RuleSpec::new(
            "THREE-DOWN",
            "SPY",
            strategies::ideas::defaults("THREE-DOWN").unwrap(),
        );
        assert_eq!(neighbors(&three).len(), 8);
    }

    #[test]
    fn a_run_reads_training_and_the_gate_test_only_and_double_costs_cost_more() {
        let dir = tempfile::tempdir().unwrap();
        let p = prices(dir.path());
        let r = research();
        assert_eq!(p.available().unwrap(), ["SPY", "XLK"]);
        let spec = RuleSpec::new("DIP-BUY", "SPY", DipBuy::defaults());
        let mut steps = vec![];
        let mut claimed = vec![];
        let first = run(
            &p,
            &r,
            &spec,
            &cfg(),
            GateLogged::Never,
            &mut |s| {
                steps.push(s.to_string());
                Ok(())
            },
            &mut |v| {
                claimed.push(v.to_string());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(claimed, std::slice::from_ref(&first.version_id));
        assert!(
            steps.contains(&"gate test".to_string()),
            "{steps:?} {}",
            first.gate.stopped_at
        );
        assert!(first.passed, "{}", first.gate.stopped_at);
        assert!(first.gate_fresh);
        let m = &first.gate.training;
        let d = &first.gate.training_double;
        assert!(m.trades > 0);
        assert!(d.total_return < m.total_return);
        assert!(d.costs_paid > m.costs_paid);
        let b = first.random_training.unwrap();
        assert!(b.beat <= b.of && b.of == RANDOM_SETS);
        let gate_end = r.windows.gate_test.end.to_string();
        assert!(first.trades.iter().all(|t| t.exit_date <= gate_end));
        assert!(!dir.path().join("logs/access_log.jsonl").exists());
        assert!(p.read(Window::LockedTest, &["SPY"]).is_err());

        let again = run(
            &p,
            &r,
            &spec,
            &cfg(),
            GateLogged::Result(first.gate.gate.clone().unwrap()),
            &mut |s| {
                assert_ne!(s, "gate test");
                Ok(())
            },
            &mut |_| panic!("no claim for a logged result"),
        )
        .unwrap();
        assert!(!again.gate_fresh);
        assert_eq!(again.gate.stopped_at, first.gate.stopped_at);
    }

    #[test]
    fn the_gate_tests_once_log_is_written_before_its_window_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = prices(dir.path());
        let r = research();
        let spec = RuleSpec::new("DIP-BUY", "SPY", DipBuy::defaults());
        let file = dir.path().join("data/prices.parquet");
        let e = run(
            &p,
            &r,
            &spec,
            &cfg(),
            GateLogged::Never,
            &mut |_| Ok(()),
            &mut |_| {
                std::fs::remove_file(&file).unwrap();
                Ok(())
            },
        )
        .unwrap_err();
        assert!(format!("{e:#}").contains("opening"), "{e:#}");
        let p = prices(dir.path());
        let mut order = vec![];
        let e = run(
            &p,
            &r,
            &spec,
            &cfg(),
            GateLogged::Never,
            &mut |s| {
                order.push(s.to_string());
                Ok(())
            },
            &mut |_| bail!("the store cannot take a write"),
        )
        .unwrap_err();
        assert!(
            format!("{e:#}")
                .contains("once-log could not be written, so the gate test was not read"),
            "{e:#}"
        );
        assert_eq!(order.last().map(String::as_str), Some("gate test"));
        let mut stepped = vec![];
        let begun = run(
            &p,
            &r,
            &spec,
            &cfg(),
            GateLogged::Begun,
            &mut |s| {
                stepped.push(s.to_string());
                Ok(())
            },
            &mut |_| panic!("a begun gate test is not claimed again"),
        )
        .unwrap();
        assert!(!stepped.iter().any(|s| s == "gate test"), "{stepped:?}");
        assert!(!begun.passed);
        assert!(!begun.gate_fresh);
        assert!(
            begun
                .gate
                .stopped_at
                .starts_with("gate test: begun once before"),
            "{}",
            begun.gate.stopped_at
        );
        assert!(begun.trades.iter().all(|t| t.window == "training"));
    }

    #[test]
    fn a_falling_ticker_fails_at_the_first_check_it_misses_and_a_step_can_stop_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let p = prices(dir.path());
        let spec = RuleSpec::new("DIP-BUY", "XLK", DipBuy::defaults());
        let fell = plain(&p, &spec).unwrap();
        assert!(!fell.passed);
        assert!(fell.gate.stage < 6);
        let stage = STAGES[fell.gate.stage + 1];
        assert!(
            fell.gate.stopped_at.starts_with(stage),
            "{stage}: {}",
            fell.gate.stopped_at
        );
        let e = run_stopped(&p, &spec);
        assert!(e.contains("stopped"), "{e}");
        let arkk = RuleSpec::new("DIP-BUY", "ARKK", DipBuy::defaults());
        assert!(
            plain(&p, &arkk)
                .unwrap_err()
                .to_string()
                .contains("no history for ARKK")
        );
    }

    fn plain(p: &PriceStore, spec: &RuleSpec) -> Result<DeskRun> {
        run(
            p,
            &research(),
            spec,
            &cfg(),
            GateLogged::Never,
            &mut |_| Ok(()),
            &mut |_| Ok(()),
        )
    }

    #[test]
    fn ideas_tried_by_hand_come_out_the_same_on_the_research_data() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let s = Settings::load(&root).unwrap();
        assert!(
            root.join(&s.research.data.file).exists(),
            "the research price file {} is missing; this test needs it",
            s.research.data.file.display()
        );
        let p = PriceStore::open(&s);
        let slot = s.bot1_slot().unwrap();
        let cfg = RunConfig {
            start_cash: slot,
            shares: crate::engine::Shares::Fractional,
            sizing: crate::engine::Sizing::Fixed(slot),
            costs: s.research.costs,
        };
        let rows = csv_rows(&std::fs::read_to_string(root.join("results/ideas.csv")).unwrap());
        let col = |name: &str| rows[0].iter().position(|c| c == name).unwrap();
        let log =
            std::fs::read_to_string(root.join("results/bot1/gate_log.jsonl")).unwrap_or_default();
        for (name, family, ticker) in [
            ("USO three-down", "THREE-DOWN", "USO"),
            ("XLY ibs", "IBS", "XLY"),
            ("DBC ibs", "IBS", "DBC"),
        ] {
            let spec = RuleSpec::new(family, ticker, defaults(family).unwrap());
            let vid = spec.version_id().unwrap();
            let logged = log
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| v["version_id"] == vid.as_str())
                .map_or(GateLogged::Never, |v| {
                    GateLogged::Result(v["result"].clone())
                });
            let row = rows.iter().find(|r| r[0] == name).unwrap();
            assert_eq!(row[col("version_id")], vid, "{name}");
            let got = run(
                &p,
                &s.research,
                &spec,
                &cfg,
                logged,
                &mut |_| Ok(()),
                &mut |_| Ok(()),
            )
            .unwrap();
            assert_eq!(got.gate.stage.to_string(), row[col("stage")], "{name}");
            assert_eq!(got.gate.stopped_at, row[col("stopped_at")], "{name}");
            assert_eq!(
                got.gate.training.trades.to_string(),
                row[col("train_trades")],
                "{name}"
            );
        }
    }

    fn run_stopped(p: &PriceStore, spec: &RuleSpec) -> String {
        run(
            p,
            &research(),
            spec,
            &cfg(),
            GateLogged::Never,
            &mut |s| {
                if s == "labels" {
                    bail!("stopped")
                }
                Ok(())
            },
            &mut |_| Ok(()),
        )
        .unwrap_err()
        .to_string()
    }
}
