use std::collections::BTreeMap;

use serde::Serialize;
use station_core::{Bar, WindowDates, version_id};

use crate::labels::{
    EventLabel, HoldsUp, LabelSettings, MarketDays, annualized, correlation, holds_up, keeps_going,
    on_market_days, snaps_back,
};
use crate::metrics::BARS_PER_YEAR;

pub fn ticker_type(t: &str) -> &'static str {
    match t {
        "SPY" | "QQQ" | "IWM" | "DIA" => "stock indices",
        "TLT" | "IEF" | "SHY" => "bonds",
        "BIL" => "cash",
        "GLD" | "SLV" => "metals",
        "USO" | "DBC" => "commodities",
        "BTC-USD" => "crypto",
        t if t.starts_with("XL") => "sectors",
        _ => "other",
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Profile {
    pub ticker: String,
    pub kind: String,
    pub market_days: usize,
    pub return_per_year: f64,
    pub volatility: f64,
    pub max_drawdown: f64,
    pub uptrend_share: f64,
    pub return_uptrend: Option<f64>,
    pub return_downtrend: Option<f64>,
    pub trend_gap: Option<f64>,
    pub keeps_going: EventLabel,
    pub snaps_back: EventLabel,
    pub snaps_back_below_line: EventLabel,
    pub correlation_with_market: Option<f64>,
    pub holds_up: HoldsUp,
    pub calm_move: Option<f64>,
    pub wild_move: Option<f64>,
    pub labels: Vec<String>,
    pub line: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Study {
    pub version_id: String,
    pub settings: serde_json::Value,
    pub window: WindowDates,
    pub profiles: Vec<Profile>,
    pub correlation: BTreeMap<String, BTreeMap<String, Option<f64>>>,
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

fn rough_ride(d: &MarketDays) -> (f64, f64, f64, f64) {
    let n = d.ret.len() as f64;
    let mut eq = 1.0_f64;
    let (mut peak, mut dd) = (1.0_f64, 0.0_f64);
    for r in &d.ret {
        eq *= 1.0 + r;
        peak = peak.max(eq);
        dd = dd.max((peak - eq) / peak);
    }
    let rpy = eq.powf(BARS_PER_YEAR / n) - 1.0;
    let m = mean(&d.ret).unwrap_or(0.0);
    let var = d.ret.iter().map(|r| (r - m).powi(2)).sum::<f64>() / (n - 1.0);
    let vol = var.sqrt() * BARS_PER_YEAR.sqrt();
    let up = d.uptrend.iter().filter(|x| **x).count() as f64 / n;
    (rpy, vol, dd, up)
}

fn plain_line(p: &Profile, s: &LabelSettings) -> String {
    let kg = if p.keeps_going.events < s.keeps_going.min_events {
        "too few new highs to tell if it keeps going"
    } else if p.keeps_going.label {
        "keeps going after new highs"
    } else {
        "fades after new highs"
    };
    let sb = if p.snaps_back.events < s.snaps_back.min_events {
        "too few quick drops to tell if it bounces"
    } else if p.snaps_back.label {
        "bounces after quick drops"
    } else {
        "doesn't bounce after quick drops"
    };
    let mk = match p.correlation_with_market {
        None => "no market reading",
        Some(c) if c > 0.8 => "moves with the market",
        Some(c) if c > 0.5 => "partly moves with the market",
        Some(c) if c > 0.2 => "loosely follows the market",
        Some(c) if c >= -0.2 => "barely moves with the market",
        Some(_) => "moves against the market",
    };
    let ride = match p.volatility {
        v if v > 0.30 => "very rough ride",
        v if v > 0.20 => "rough ride",
        v if v > 0.10 => "moderate ride",
        _ => "smooth ride",
    };
    let hu = if p.holds_up.label {
        ", holds up when the market falls"
    } else {
        ""
    };
    format!("{}: {kg}, {sb}, {mk}{hu}, {ride}.", p.ticker)
}

pub fn study(
    series: &BTreeMap<String, Vec<Bar>>,
    tickers: &[String],
    market: &str,
    cash: &str,
    s: &LabelSettings,
) -> Study {
    let mkt_bars = &series[market];
    let days: BTreeMap<&str, MarketDays> = tickers
        .iter()
        .map(|t| {
            (
                t.as_str(),
                on_market_days(&series[t], mkt_bars, s.line_days, &s.window),
            )
        })
        .collect();
    let m = &days[market];
    let c = &days[cash];

    let mut profiles = Vec::new();
    for t in tickers {
        let d = &days[t.as_str()];
        let bars = &series[t];
        let (rpy, vol, dd, up) = rough_ride(d);
        let ru = annualized(d.ret.iter().zip(&d.uptrend).filter(|x| *x.1).map(|x| *x.0));
        let rd = annualized(d.ret.iter().zip(&d.uptrend).filter(|x| !*x.1).map(|x| *x.0));
        let moves = |wild: bool| {
            let v: Vec<f64> = d
                .ret
                .iter()
                .zip(&d.wild)
                .filter(|(_, w)| **w == Some(wild))
                .map(|(r, _)| r.abs())
                .collect();
            mean(&v)
        };
        let mut p = Profile {
            ticker: t.clone(),
            kind: ticker_type(t).into(),
            market_days: d.ret.len(),
            return_per_year: rpy,
            volatility: vol,
            max_drawdown: dd,
            uptrend_share: up,
            return_uptrend: ru,
            return_downtrend: rd,
            trend_gap: ru.zip(rd).map(|(a, b)| a - b),
            keeps_going: keeps_going(bars, s),
            snaps_back: snaps_back(bars, s, true),
            snaps_back_below_line: snaps_back(bars, s, false),
            correlation_with_market: correlation(d, m),
            holds_up: holds_up(d, m, c, s),
            calm_move: moves(false),
            wild_move: moves(true),
            labels: vec![],
            line: String::new(),
        };
        if p.keeps_going.label {
            p.labels.push("KEEPS GOING".into());
        }
        if p.snaps_back.label {
            p.labels.push("SNAPS BACK".into());
        }
        if p.holds_up.label {
            p.labels.push("HOLDS UP".into());
        }
        p.line = plain_line(&p, s);
        profiles.push(p);
    }

    let mut corr = BTreeMap::new();
    for a in tickers {
        let row = tickers
            .iter()
            .map(|b| (b.clone(), correlation(&days[a.as_str()], &days[b.as_str()])))
            .collect();
        corr.insert(a.clone(), row);
    }

    let settings = serde_json::json!({
        "study": "asset_study",
        "labels": s,
        "tickers": tickers,
        "market": market,
        "cash": cash,
    });
    Study {
        version_id: version_id(&settings),
        settings,
        window: s.window,
        profiles,
        correlation: corr,
    }
}
