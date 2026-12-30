use std::collections::BTreeMap;

use super::feed::{CandleBar, FloatRead, InstrumentStatus, MinuteBar, NewsSnapshot, Print};
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use engine::calendar;
use serde::Serialize;
use serde_json::{Value, json};

pub const LOW_VOLUME_SHARES: f64 = 500_000.0;
pub const BURST_GAP: Duration = Duration::seconds(60);
pub const NEWS_LANES: [&str; 4] = ["all", "fresh", "older", "none"];
pub const FRESH_NEWS_HOURS: i64 = 24;

fn news_lane_from(
    headline: Option<(&str, &str, DateTime<Utc>)>,
    asked: Option<(&str, DateTime<Utc>)>,
    now: DateTime<Utc>,
) -> Value {
    if let Some((text, source, at)) = headline {
        let age = now - at;
        let fresh = at <= now + Duration::minutes(5) && age < Duration::hours(FRESH_NEWS_HOURS);
        let hours = ((age.num_minutes().max(0) as f64) / 60.0 * 10.0).round() / 10.0;
        let (lane, label) = if fresh {
            ("fresh", "Fresh news")
        } else {
            ("older", "Older news")
        };
        json!({
            "lane": lane,
            "label": label,
            "hours": hours,
            "checked": true,
            "headline": text,
            "source": source,
            "screen_only": store::is_screen_only_source(source),
            "at": at,
        })
    } else {
        let checked = asked.is_some();
        let screen_only = asked.is_some_and(|(src, _)| store::is_screen_only_source(src));
        let why = match asked {
            Some((src, _)) => format!("asked {src}; no headline found"),
            None => "no headline in stored feeds; not checked yet".to_string(),
        };
        json!({
            "lane": "none",
            "label": "No news found",
            "hours": Value::Null,
            "checked": checked,
            "headline": Value::Null,
            "source": Value::Null,
            "screen_only": screen_only,
            "at": Value::Null,
            "why": why,
        })
    }
}

pub fn news_lane(
    news: &super::feed::News,
    latest: Option<&super::feed::LatestHeadline>,
    now: DateTime<Utc>,
) -> Value {
    let found_head = match news {
        super::feed::News::Found {
            headline,
            source,
            at,
            ..
        } => Some((headline.as_str(), source.as_str(), *at)),
        _ => None,
    };
    let latest_head = latest.map(|h| (h.headline.as_str(), h.source.as_str(), h.at));
    let best = match (found_head, latest_head) {
        (Some(a), Some(b)) => Some(if b.2 > a.2 { b } else { a }),
        (a, b) => a.or(b),
    };
    let asked = match news {
        super::feed::News::NoneFound {
            source, asked_at, ..
        } => Some((source.as_str(), *asked_at)),
        _ => None,
    };
    news_lane_from(best, asked, now)
}

pub fn news_lane_from_headlines(
    heads: &[Value],
    asked: Option<(&str, DateTime<Utc>)>,
    now: DateTime<Utc>,
) -> Value {
    let first = heads.iter().find_map(|h| {
        let at_str = h["at"].as_str()?;
        let at = DateTime::parse_from_rfc3339(at_str)
            .ok()?
            .with_timezone(&Utc);
        let headline = h["headline"].as_str()?;
        let source = h["source"].as_str().unwrap_or("");
        Some((headline, source, at))
    });
    news_lane_from(first, asked, now)
}

pub fn news_lane_counts(rows: &[Value]) -> Value {
    let mut fresh = 0usize;
    let mut older = 0usize;
    let mut none = 0usize;
    for r in rows {
        match r["news_lane"]["lane"].as_str() {
            Some("fresh") => fresh += 1,
            Some("older") => older += 1,
            Some("none") => none += 1,
            _ => {}
        }
    }
    json!({
        "all": rows.len(),
        "fresh": fresh,
        "older": older,
        "none": none,
    })
}

pub fn normalize_exchange(raw: Option<&str>) -> (&'static str, String, Option<bool>) {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return ("UNKNOWN", "unknown".into(), None);
    };
    let u = s.to_ascii_uppercase();
    if u.contains("NASDAQ") || matches!(u.as_str(), "Q" | "XNAS" | "NMS" | "NCM" | "NGM") {
        ("NASDAQ", "NASDAQ".into(), Some(true))
    } else if u.contains("AMEX")
        || u.contains("NYSE AMERICAN")
        || u.contains("NYSE MKT")
        || matches!(u.as_str(), "A" | "XASE")
    {
        ("AMEX", "AMEX".into(), Some(false))
    } else if !u.contains("ARCA")
        && (u == "NYSE" || u == "N" || u == "XNYS" || u.starts_with("NEW YORK STOCK"))
    {
        ("NYSE", "NYSE".into(), Some(false))
    } else {
        ("OTHER", s.to_string(), None)
    }
}

/// A whole name first; then, for the SEC's "Ontario, Canada" forms, the
/// part after the last comma.
pub fn country_code(name: &str) -> Option<&'static str> {
    let norm: String = name
        .trim()
        .chars()
        .filter(|c| *c != '\'' && *c != '\u{2019}' && *c != '.')
        .collect::<String>()
        .to_ascii_uppercase();
    country_code_exact(&norm).or_else(|| {
        norm.rsplit_once(',')
            .map(|(_, tail)| tail.trim())
            .filter(|t| t.len() > 2)
            .and_then(country_code_exact)
    })
}

fn country_code_exact(norm: &str) -> Option<&'static str> {
    match norm {
        "US" | "USA" | "UNITED STATES" => Some("US"),
        "CHINA" | "CN" | "CHN" | "PEOPLES REPUBLIC OF CHINA" | "PRC" => Some("CN"),
        "HONG KONG" | "HK" | "HKG" | "HONG KONG SAR" | "HONG KONG, CHINA" => Some("HK"),
        "CANADA" | "CA" => Some("CA"),
        "ISRAEL" | "IL" => Some("IL"),
        "CAYMAN ISLANDS" | "KY" => Some("KY"),
        "UNITED KINGDOM" | "UK" | "GB" => Some("GB"),
        "SINGAPORE" | "SG" => Some("SG"),
        "BERMUDA" | "BM" => Some("BM"),
        "BRITISH VIRGIN ISLANDS" | "VG" => Some("VG"),
        "JAPAN" | "JP" => Some("JP"),
        "TAIWAN" | "TW" => Some("TW"),
        "AUSTRALIA" | "AU" => Some("AU"),
        "IRELAND" | "IE" => Some("IE"),
        "SWITZERLAND" | "CH" => Some("CH"),
        "GERMANY" | "DE" => Some("DE"),
        "NETHERLANDS" | "NL" => Some("NL"),
        "GREECE" | "GR" => Some("GR"),
        "CYPRUS" | "CY" => Some("CY"),
        "MONACO" | "MC" => Some("MC"),
        "MARSHALL ISLANDS" | "MH" => Some("MH"),
        "LUXEMBOURG" | "LU" => Some("LU"),
        "FRANCE" | "FR" => Some("FR"),
        "BELGIUM" | "BE" => Some("BE"),
        "DENMARK" | "DK" => Some("DK"),
        "SWEDEN" | "SE" => Some("SE"),
        "NORWAY" | "NO" => Some("NO"),
        "FINLAND" | "FI" => Some("FI"),
        "SPAIN" | "ES" => Some("ES"),
        "ITALY" | "IT" => Some("IT"),
        "AUSTRIA" | "AT" => Some("AT"),
        "JERSEY" | "JE" => Some("JE"),
        "GUERNSEY" | "GG" => Some("GG"),
        "ISLE OF MAN" | "IM" => Some("IM"),
        "BAHAMAS" | "BS" => Some("BS"),
        "PANAMA" | "PA" => Some("PA"),
        "MEXICO" | "MX" => Some("MX"),
        "BRAZIL" | "BR" => Some("BR"),
        "ARGENTINA" | "AR" => Some("AR"),
        "CHILE" | "CL" => Some("CL"),
        "COLOMBIA" | "CO" => Some("CO"),
        "PERU" | "PE" => Some("PE"),
        "INDIA" | "IN" => Some("IN"),
        "KOREA, REPUBLIC OF" | "SOUTH KOREA" | "KOREA" | "KR" => Some("KR"),
        "TAIWAN, PROVINCE OF CHINA" => Some("TW"),
        "MALAYSIA" | "MY" => Some("MY"),
        "THAILAND" | "TH" => Some("TH"),
        "VIETNAM" | "VIET NAM" | "VN" => Some("VN"),
        "INDONESIA" | "ID" => Some("ID"),
        "PHILIPPINES" | "PH" => Some("PH"),
        "MACAU" | "MACAO" | "MO" => Some("MO"),
        "UNITED ARAB EMIRATES" | "AE" => Some("AE"),
        "SOUTH AFRICA" | "ZA" => Some("ZA"),
        "NEW ZEALAND" | "NZ" => Some("NZ"),
        "VIRGIN ISLANDS, BRITISH" => Some("VG"),
        "UNITED KINGDOM OF GREAT BRITAIN AND NORTHERN IRELAND" => Some("GB"),
        _ => None,
    }
}

pub fn listing_badges(
    print: Option<&Print>,
    float_read: Option<&FloatRead>,
    news_snap: Option<&NewsSnapshot>,
) -> Value {
    let (raw_ex, ex_src) = match (
        print.and_then(|p| p.exchange.as_deref()),
        float_read.and_then(|f| f.profile.as_ref()?.exchange.as_deref()),
    ) {
        (Some(s), _) => (Some(s), Some("Schwab")),
        (None, Some(s)) => (Some(s), Some("SEC submissions")),
        (None, None) => (None, None),
    };
    let (ex_group, ex_label, indicative_halts) = normalize_exchange(raw_ex);
    let exchange = json!({
        "state": if ex_group == "UNKNOWN" { "unknown" } else { "known" },
        "group": ex_group,
        "label": ex_label,
        "indicative_halts": indicative_halts,
        "source": ex_src,
    });

    let sec_country = float_read
        .and_then(|f| f.profile.as_ref())
        .and_then(|p| p.country.as_deref());
    let foreign_filer = float_read.is_some_and(|f| f.foreign);
    let country = if let Some(name) = sec_country {
        let code = country_code(name);
        let foreign = code != Some("US") && !name.eq_ignore_ascii_case("US");
        let high_risk = matches!(code, Some("CN" | "HK" | "KY"));
        json!({
            "state": "known",
            "name": name,
            "code": code,
            "foreign": foreign,
            "foreign_filer": foreign_filer,
            "high_risk": high_risk,
            "source": "SEC submissions",
        })
    } else {
        let why = if foreign_filer {
            "foreign filer; country not named"
        } else if float_read.is_some() {
            "no country in SEC submissions"
        } else {
            "SEC submissions not read yet"
        };
        json!({
            "state": "unknown",
            "name": Value::Null,
            "code": Value::Null,
            "foreign": if foreign_filer { json!(true) } else { Value::Null },
            "foreign_filer": foreign_filer,
            "high_risk": false,
            "source": Value::Null,
            "why": why,
        })
    };

    let sec_ca = float_read.and_then(|f| f.corporate_actions.as_ref());
    let news_rev = news_snap.and_then(|n| n.reverse_split_headline.as_ref());
    let sec_rev = sec_ca.and_then(|c| c.reverse_split.as_ref());
    let ref_day = print
        .map(|p| calendar::scanner_day(p.read_at))
        .or_else(|| float_read.map(|f| calendar::scanner_day(f.read_at)));
    let sec_recent_5d = match (sec_rev, ref_day) {
        (Some(s), Some(day)) => {
            super::pillars::trading_days_since(s.date, day) <= super::pillars::REV_SPLIT_RECENT_DAYS
        }
        _ => false,
    };
    let rev_mark = match (sec_rev, news_rev) {
        (Some(s), _) if s.confirmed || sec_recent_5d => {
            Some(("REV SPLIT", "warn", s.detail.clone(), s.source))
        }
        (_, Some(n)) => Some((
            "REV SPLIT",
            "warn",
            format!("{} ({}, {})", n.headline, n.source, n.at.format("%Y-%m-%d")),
            "stored news",
        )),
        (Some(s), None) => Some(("SPLIT?", "warn", s.detail.clone(), s.source)),
        (None, None) => None,
    };
    let mut marks: Vec<Value> = vec![];
    if let Some((label, tone, detail, source)) = rev_mark {
        marks.push(json!({
            "code": "reverse_split",
            "label": label,
            "tone": tone,
            "detail": detail,
            "source": source,
        }));
    }
    if let Some(ipo) = sec_ca.and_then(|c| c.recent_ipo.as_ref()) {
        marks.push(json!({
            "code": "recent_ipo",
            "label": format!("IPO {}d", ipo.days_ago),
            "tone": "warn",
            "detail": format!("{} filed {} ({}d ago)", ipo.form, ipo.filed, ipo.days_ago),
            "source": ipo.source,
        }));
    }
    if let Some(d) = sec_ca.and_then(|c| c.delisting_notice) {
        marks.push(json!({
            "code": "delisting_notice",
            "label": "DELIST 8-K",
            "tone": "warn",
            "detail": format!("8-K item 3.01 notice filed {d}"),
            "source": "SEC submissions",
        }));
    }
    let reit = sec_ca.is_some_and(|c| c.reit)
        || print
            .and_then(|p| p.asset_sub_type.as_deref())
            .is_some_and(|t| t.eq_ignore_ascii_case("REIT"));
    if reit {
        marks.push(json!({
            "code": "reit",
            "label": "REIT",
            "tone": "warn",
            "detail": "Real estate investment trust",
            "source": if sec_ca.is_some_and(|c| c.reit) {
                "SEC submissions"
            } else {
                "Schwab"
            },
        }));
    }
    if sec_ca.is_some_and(|c| c.spac) {
        marks.push(json!({
            "code": "spac",
            "label": "SPAC",
            "tone": "info",
            "detail": "Blank checks / SPAC (SIC 6770)",
            "source": "SEC submissions",
        }));
    }
    let ca_state = if sec_ca.is_some() {
        "checked"
    } else {
        "unknown"
    };
    let ca_why = if sec_ca.is_some() {
        Value::Null
    } else if float_read.is_some() {
        json!("no SEC CIK or submissions read")
    } else {
        json!("SEC submissions not read yet")
    };
    json!({
        "exchange": exchange,
        "country": country,
        "corporate_actions": {
            "state": ca_state,
            "why": ca_why,
            "marks": marks,
        },
    })
}

pub const VELOCITY_SHORT: Duration = Duration::seconds(15);
pub const VELOCITY_LONG: Duration = Duration::seconds(60);
pub const ALERT_SORTS: [&str; 3] = ["time", "velocity_15s", "velocity_60s"];

pub fn low_volume(volume: Option<f64>) -> bool {
    volume.is_some_and(|v| v < LOW_VOLUME_SHARES)
}

pub fn dollar_volume(price: Option<f64>, volume: Option<f64>) -> Option<f64> {
    match (price, volume) {
        (Some(p), Some(v)) if p.is_finite() && v.is_finite() && p > 0.0 && v >= 0.0 => Some(p * v),
        _ => None,
    }
}

pub fn spread(bid: Option<f64>, ask: Option<f64>) -> Option<(f64, f64)> {
    match (bid, ask) {
        (Some(b), Some(a)) if b.is_finite() && a.is_finite() && b > 0.0 && a > 0.0 && a >= b => {
            let usd = a - b;
            let mid = (a + b) / 2.0;
            Some((usd, usd / mid * 100.0))
        }
        _ => None,
    }
}

pub fn short_usd(x: f64) -> String {
    if x >= 1_000_000_000.0 {
        format!("${:.1}B", x / 1_000_000_000.0)
    } else if x >= 1_000_000.0 {
        format!("${:.1}M", x / 1_000_000.0)
    } else if x >= 1_000.0 {
        format!("${:.0}k", x / 1_000.0)
    } else {
        format!("${:.0}", x)
    }
}

pub fn fmt_pct_limit(x: f64) -> String {
    if (x - x.round()).abs() < 1e-9 {
        format!("{x:.0}%")
    } else {
        format!("{x:.1}%")
    }
}

pub fn spread_limit_pct(floors: &super::engine::Floors, now: DateTime<Utc>) -> (f64, bool) {
    let regular = calendar::session_phase(now) == calendar::Phase::Regular;
    let limit = if regular {
        floors.spread_max_regular_pct
    } else {
        floors.spread_max_ext_pct
    };
    (limit, regular)
}

#[derive(Debug, Clone, PartialEq)]
pub struct FloorCheck {
    pub below: bool,
    pub reasons: Vec<String>,
    pub reason: Option<String>,
    pub spread_limit_pct: f64,
    pub regular_session: bool,
}

pub fn check_floors(
    dollar_vol: Option<f64>,
    spread_pct: Option<f64>,
    floors: &super::engine::Floors,
    now: DateTime<Utc>,
) -> FloorCheck {
    let (limit, regular) = spread_limit_pct(floors, now);
    let mut reasons = vec![];
    if floors.min_dollar_volume > 0.0
        && let Some(dv) = dollar_vol
        && dv < floors.min_dollar_volume
    {
        reasons.push(format!("thin: {} today", short_usd(dv)));
    }
    let liquid_mover = dollar_vol.is_some_and(|dv| dv >= 1_000_000.0);
    if limit > 0.0
        && let Some(sp) = spread_pct
        && sp > limit
        && !(liquid_mover && sp <= 5.0)
    {
        reasons.push(format!(
            "wide spread: {sp:.1}% (limit {})",
            fmt_pct_limit(limit)
        ));
    }
    let reason = if reasons.is_empty() {
        None
    } else {
        Some(reasons.join("; "))
    };
    FloorCheck {
        below: reason.is_some(),
        reasons,
        reason,
        spread_limit_pct: limit,
        regular_session: regular,
    }
}

pub fn floor_settings_json(floors: &super::engine::Floors, now: DateTime<Utc>) -> Value {
    let (limit, regular) = spread_limit_pct(floors, now);
    json!({
        "min_dollar_volume": floors.min_dollar_volume,
        "spread_max_regular_pct": floors.spread_max_regular_pct,
        "spread_max_ext_pct": floors.spread_max_ext_pct,
        "spread_limit_pct": limit,
        "regular_session": regular,
    })
}

pub fn heat_change(pct: Option<f64>) -> u8 {
    match pct {
        Some(x) if x >= 100.0 => 3,
        Some(x) if x >= 30.0 => 2,
        Some(x) if x >= 10.0 => 1,
        _ => 0,
    }
}

pub fn heat_volume(volume: Option<f64>) -> u8 {
    match volume {
        Some(v) if v >= 10_000_000.0 => 3,
        Some(v) if v >= 2_000_000.0 => 2,
        Some(v) if v >= LOW_VOLUME_SHARES => 1,
        _ => 0,
    }
}

pub fn heat_float(shares: Option<f64>) -> u8 {
    match shares {
        Some(s) if s < 5_000_000.0 => 3,
        Some(s) if s < 10_000_000.0 => 2,
        Some(s) if s < 20_000_000.0 => 1,
        _ => 0,
    }
}

pub fn gap_pct(open: Option<f64>, prev_close: Option<f64>) -> Option<f64> {
    match (open, prev_close) {
        (Some(o), Some(c)) if o > 0.0 && c > 0.0 => Some((o - c) / c * 100.0),
        _ => None,
    }
}

pub fn tick_of(prices: &[(DateTime<Utc>, f64)]) -> Option<&'static str> {
    let n = prices.len();
    if n < 2 {
        return None;
    }
    let (a, b) = (prices[n - 2].1, prices[n - 1].1);
    Some(if b > a {
        "up"
    } else if b < a {
        "down"
    } else {
        "flat"
    })
}

pub fn hours_badge(hours: Option<(u32, u32)>, now: DateTime<Utc>) -> Option<Value> {
    let (from, to) = hours?;
    let hour = calendar::ny(now).1.hour();
    let inside = hour >= from && hour < to;
    let window = format!("{from}:00 to {to}:00 am ET");
    Some(json!({
        "from": from, "to": to, "inside": inside,
        "words": if inside { window } else { format!("Outside this preset's hours ({window})") },
    }))
}

pub fn snapshot_of(row: &Value, preset: &Value) -> Value {
    json!({
        "price": row["price"],
        "volume": row["volume"],
        "dollar_volume": row["dollar_volume"],
        "spread_usd": row["spread_usd"],
        "spread_pct": row["spread_pct"],
        "below_floor": row["below_floor"],
        "floor_reason": row["floor_reason"],
        "low_volume": row["low_volume"],
        "float": row["float"],
        "relvol": row["relvol"],
        "relvol_basis": row["relvol_basis"],
        "relvol_read": row["relvol_read"],
        "five_min_pct": row["five_min_pct"],
        "gap_pct": row["gap_pct"],
        "change_pct": row["change_pct"],
        "strategy": preset,
        "heat": row["heat"],
        "news": row["news"],
        "is_former_momo": row["is_former_momo"],
        "former_momo": row["former_momo"],
    })
}

pub fn note_after_open(kind: &str, detail: &str, at: DateTime<Utc>) -> Option<&'static str> {
    let (d, t) = calendar::ny(at);
    let open = calendar::ny_time(d, 9, 30);
    let mins = t.hour() * 60 + t.minute();
    if at < open || mins >= 16 * 60 {
        return None;
    }
    match kind {
        "halt" if detail.contains("reason code LUDP") || detail.contains("reason code LUDS") => {
            Some(
                "LULD pause: it reopens on an auction; a market or stop order can fill far from this price.",
            )
        }
        "halt" => Some(
            "Halted: a market or stop order waits for the reopen and can fill far from this price.",
        ),
        "new_high" | "up_5_in_5" | "up_10_in_10" => Some(
            "Fast move: a market or stop order can fill far from the price shown; a limit order cannot.",
        ),
        _ => None,
    }
}

pub fn sympathy(rows: &[Value], symbol: &str, up_min: f64) -> Vec<Value> {
    let Some(sic) = rows
        .iter()
        .find(|r| r["symbol"] == symbol)
        .and_then(|r| r["profile"]["sic"].as_str())
    else {
        return vec![];
    };
    rows.iter()
        .filter(|r| r["symbol"] != symbol && r["profile"]["sic"].as_str() == Some(sic))
        .filter(|r| r["change_pct"].as_f64().is_some_and(|c| c >= up_min))
        .map(|r| json!({"symbol": r["symbol"], "change_pct": r["change_pct"]}))
        .collect()
}

pub fn session_of(at: DateTime<Utc>) -> &'static str {
    let t = calendar::ny(at).1;
    let m = t.hour() * 60 + t.minute();
    if m < 9 * 60 + 30 {
        "pre"
    } else if m < 16 * 60 {
        "regular"
    } else {
        "after"
    }
}

pub fn add_session_marks(answer: &mut Value) {
    if answer["intraday"] == true
        && let Some(bars) = answer["bars"].as_array_mut()
    {
        let mut indexed: Vec<(
            usize,
            DateTime<Utc>,
            strategies::chart_indicators::VwapInput<chrono::NaiveDate>,
        )> = Vec::with_capacity(bars.len());
        for (idx, b) in bars.iter().enumerate() {
            let Some(utc) = b["utc"].as_i64() else {
                continue;
            };
            let Some(at) = DateTime::from_timestamp(utc, 0) else {
                continue;
            };
            indexed.push((
                idx,
                at,
                strategies::chart_indicators::VwapInput {
                    session: calendar::scanner_day(at),
                    high: b["high"].as_f64().unwrap_or(f64::NAN),
                    low: b["low"].as_f64().unwrap_or(f64::NAN),
                    close: b["close"].as_f64().unwrap_or(f64::NAN),
                    volume: b["volume"].as_f64(),
                },
            ));
        }
        let inputs: Vec<_> = indexed.iter().map(|(_, _, v)| *v).collect();
        let vwaps = strategies::chart_indicators::session_vwap(&inputs);
        for ((idx, at, _), vwap) in indexed.into_iter().zip(vwaps) {
            bars[idx]["sess"] = json!(session_of(at));
            bars[idx]["vwap"] = vwap.map_or(Value::Null, |x| json!(x));
        }
    }
}

pub const INDICATOR_GROUPS: [(&str, &[&str]); 4] = [
    ("ema9", &["ema9"]),
    ("ema20", &["ema20"]),
    ("ema200", &["ema200"]),
    ("macd", &["macd", "macd_signal", "macd_hist"]),
];

pub fn wanted_indicators(raw: Option<&str>) -> Result<Vec<&'static str>, String> {
    let mut out: Vec<&'static str> = vec![];
    for name in raw.unwrap_or("").split(',').map(str::trim) {
        if name.is_empty() {
            continue;
        }
        let Some((g, _)) = INDICATOR_GROUPS.iter().find(|(g, _)| *g == name) else {
            return Err(format!(
                "ind: any of {}",
                INDICATOR_GROUPS.map(|(g, _)| g).join(", ")
            ));
        };
        if !out.contains(g) {
            out.push(g);
        }
    }
    Ok(out)
}

pub fn add_indicators(answer: &mut Value, wanted: &[&str]) {
    if wanted.is_empty() {
        return;
    }
    let Some(closes) = answer["bars"]
        .as_array()
        .filter(|b| !b.is_empty())
        .and_then(|bars| {
            bars.iter()
                .map(|b| b["close"].as_f64())
                .collect::<Option<Vec<f64>>>()
        })
    else {
        return;
    };
    let Ok(Value::Object(all)) = serde_json::to_value(
        strategies::chart_indicators::ChartIndicators::from_closes(&closes),
    ) else {
        return;
    };
    let mut out = serde_json::Map::new();
    for (g, keys) in INDICATOR_GROUPS {
        if wanted.contains(&g) {
            for k in keys {
                if let Some(v) = all.get(*k) {
                    out.insert((*k).to_string(), v.clone());
                }
            }
        }
    }
    answer["indicators"] = Value::Object(out);
}

pub fn add_pm_levels(
    answer: &mut Value,
    avg_vol_20d: Option<f64>,
    min_pct: f64,
    fallback: Option<(Option<f64>, Option<f64>, Option<f64>)>,
) {
    if answer["intraday"] == false || answer.get("problem").is_some() {
        return;
    }
    let Some(bars) = answer["bars"].as_array() else {
        return;
    };
    if bars.is_empty() {
        return;
    }
    let bar_day = |b: &Value| -> Option<(NaiveDate, bool)> {
        let utc = b["utc"].as_i64()?;
        let at = DateTime::from_timestamp(utc, 0)?;
        Some((calendar::ny(at).0, super::pillars::is_premarket_ny(at)))
    };
    let Some(day) = bars.iter().filter_map(|b| bar_day(b).map(|x| x.0)).max() else {
        return;
    };
    let mut bar_vol = 0.0;
    let mut saw_pm = false;
    let mut pm_high: Option<f64> = None;
    let mut pm_low: Option<f64> = None;
    for b in bars {
        let Some((d, is_pm)) = bar_day(b) else {
            continue;
        };
        if d != day || !is_pm {
            continue;
        }
        saw_pm = true;
        if let Some(v) = b["volume"].as_f64().filter(|x| x.is_finite() && *x >= 0.0) {
            bar_vol += v;
        }
        if let Some(h) = b["high"].as_f64().filter(|x| x.is_finite() && *x > 0.0) {
            pm_high = Some(pm_high.map_or(h, |p| p.max(h)));
        }
        if let Some(l) = b["low"].as_f64().filter(|x| x.is_finite() && *x > 0.0) {
            pm_low = Some(pm_low.map_or(l, |p| p.min(l)));
        }
    }
    let whole = !crate::schwab_market::one_exchange(answer);
    let mut pm_vol = (saw_pm && whole).then_some(bar_vol);
    if let Some((fb_vol, fb_high, fb_low)) = fallback {
        pm_vol = match (pm_vol, fb_vol) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if let Some(h) = fb_high {
            pm_high = Some(pm_high.map_or(h, |p| p.max(h)));
        }
        if let Some(l) = fb_low {
            pm_low = Some(pm_low.map_or(l, |p| p.min(l)));
        }
    }
    let pct = super::pillars::pm_vol_pct(pm_vol, avg_vol_20d);
    let valid = pm_vol.is_some()
        && pct.is_some_and(|p| p >= min_pct)
        && pm_high.is_some()
        && pm_low.is_some();
    answer["pm_levels"] = json!({
        "day": day.to_string(),
        "pm_volume": pm_vol,
        "avg_vol_20d": avg_vol_20d,
        "pm_vol_pct": pct,
        "min_pct": min_pct,
        "valid": valid,
        "high": if valid { json!(pm_high) } else { Value::Null },
        "low": if valid { json!(pm_low) } else { Value::Null },
    });
}

pub const TAPE_SECS: i64 = 10;

pub fn tape(prices: &[(DateTime<Utc>, f64)], readings: &[(DateTime<Utc>, f64)]) -> Vec<Value> {
    let mut bars: std::collections::BTreeMap<i64, (f64, f64, f64, f64, f64)> = Default::default();
    let slot = |t: DateTime<Utc>| t.timestamp() - t.timestamp().rem_euclid(TAPE_SECS);
    let mut ps: Vec<_> = prices.to_vec();
    ps.sort_by_key(|(t, _)| *t);
    for (t, p) in ps {
        let e = bars.entry(slot(t)).or_insert((p, p, p, p, 0.0));
        e.1 = e.1.max(p);
        e.2 = e.2.min(p);
        e.3 = p;
    }
    let mut rs: Vec<_> = readings.to_vec();
    rs.sort_by_key(|(t, _)| *t);
    for w in rs.windows(2) {
        let rise = w[1].1 - w[0].1;
        if rise > 0.0
            && let Some(e) = bars.get_mut(&slot(w[1].0))
        {
            e.4 += rise;
        }
    }
    let mut day = None;
    let (mut pv, mut vol) = (0.0, 0.0);
    bars.into_iter()
        .filter_map(|(t, (o, h, l, c, v))| {
            let at = DateTime::from_timestamp(t, 0)?;
            let d = calendar::scanner_day(at);
            if day != Some(d) {
                day = Some(d);
                (pv, vol) = (0.0, 0.0);
            }
            if v > 0.0 {
                pv += (h + l + c) / 3.0 * v;
                vol += v;
            }
            Some(json!({
                "utc": t, "open": o, "high": h, "low": l, "close": c, "volume": v,
                "sess": session_of(at),
                "vwap": if vol > 0.0 { json!(pv / vol) } else { Value::Null },
            }))
        })
        .collect()
}

pub fn fresh_since(rows: &[store::AlertRow], grouped: &[Value], id: i64) -> Value {
    let new: Vec<&str> = rows
        .iter()
        .filter(|a| a.id > id)
        .map(|a| a.kind.as_str())
        .collect();
    let burst = grouped.iter().any(|g| {
        g["id"].as_i64().is_some_and(|n| n > id)
            && (g["count"].as_u64().unwrap_or(1) > 1
                || g["velocity"]["count_15s"].as_u64().unwrap_or(0) > 1)
    });
    let kinds: std::collections::BTreeSet<&str> = new.iter().copied().collect();
    json!({"count": new.len(), "burst": burst, "kinds": kinds})
}

fn window_stats(times: &[DateTime<Utc>], at: DateTime<Utc>, window: Duration) -> (usize, i64) {
    let mut oldest = at;
    let mut newest = at;
    let mut count = 0usize;
    for &t in times {
        if t <= at && at - t <= window {
            if count == 0 {
                oldest = t;
                newest = t;
            } else {
                oldest = oldest.min(t);
                newest = newest.max(t);
            }
            count += 1;
        }
    }
    let span = if count >= 2 {
        (newest - oldest).num_seconds().max(0)
    } else {
        0
    };
    (count, span)
}

pub fn velocity_at(times: &[DateTime<Utc>], at: DateTime<Utc>) -> Value {
    let (c15, s15) = window_stats(times, at, VELOCITY_SHORT);
    let (c60, s60) = window_stats(times, at, VELOCITY_LONG);
    let words = if c15 >= 2 {
        Some(format!("{c15} in {s15}s"))
    } else if c60 >= 2 {
        Some(format!("{c60} in {s60}s"))
    } else {
        None
    };
    json!({
        "count_15s": c15,
        "span_15s": s15,
        "count_60s": c60,
        "span_60s": s60,
        "words": words,
    })
}

/// What a stock that meets all five has, in one line: "All 5 pillars: $4.86, 12x volume, 3.2M float, FDA news".
pub fn five_words(r: &Value) -> String {
    let mut has = vec![];
    has.extend(r["price"].as_f64().map(|p| format!("${p:.2}")));
    has.extend(r["relvol"].as_f64().map(|v| format!("{v:.0}x volume")));
    let float = r["float"]["shares"].as_f64();
    has.extend(float.map(|f| format!("{:.1}M float", f / 1e6)));
    let kind = r["catalyst"]["kind"].as_str().unwrap_or("none");
    has.push(match kind {
        "none" => "news".into(),
        "FDA" => "FDA news".into(),
        k => format!("{} news", k.to_lowercase()),
    });
    format!("All 5 pillars: {}", has.join(", "))
}

pub fn alert_json(a: &store::AlertRow, words: Option<&str>) -> Value {
    json!({
        "id": a.id, "at": a.at, "symbol": a.symbol, "kind": a.kind, "words": words,
        "price": a.price, "detail": a.detail, "metrics": a.snapshot,
        "link": a.snapshot.get("link").and_then(Value::as_str),
        "heat": a.snapshot["heat"]["change"],
        "note": DateTime::parse_from_rfc3339(&a.at).ok()
            .and_then(|t| note_after_open(&a.kind, &a.detail, t.with_timezone(&Utc))),
        "count": 1, "span_secs": 0,
        "src": format!("table scanner_alerts and scanner_alert_snapshots, row id={}", a.id),
    })
}

pub fn bursts(
    rows: &[store::AlertRow],
    words: &dyn Fn(&str) -> Option<&'static str>,
) -> Vec<Value> {
    let mut by_sym: BTreeMap<&str, Vec<DateTime<Utc>>> = BTreeMap::new();
    for a in rows {
        if let Ok(t) = DateTime::parse_from_rfc3339(&a.at) {
            by_sym
                .entry(a.symbol.as_str())
                .or_default()
                .push(t.with_timezone(&Utc));
        }
    }
    struct Run {
        v: Value,
        newest: DateTime<Utc>,
        oldest: DateTime<Utc>,
    }
    let mut out: Vec<Run> = vec![];
    for a in rows {
        let t = DateTime::parse_from_rfc3339(&a.at).map(|t| t.with_timezone(&Utc));
        let joined = t.ok().and_then(|t| {
            out.iter_mut()
                .find(|r| {
                    r.v["symbol"] == a.symbol.as_str()
                        && r.v["kind"] == a.kind.as_str()
                        && r.oldest >= t
                        && r.oldest - t <= BURST_GAP
                })
                .map(|r| (r, t))
        });
        if let Some((r, t)) = joined {
            r.oldest = t;
            r.v["count"] = json!(r.v["count"].as_u64().unwrap_or(1) + 1);
            r.v["span_secs"] = json!((r.newest - t).num_seconds());
            continue;
        }
        let t = t.unwrap_or_else(|_| Utc::now());
        out.push(Run {
            v: alert_json(a, words(&a.kind)),
            newest: t,
            oldest: t,
        });
    }
    out.into_iter()
        .map(|mut r| {
            let sym = r.v["symbol"].as_str().unwrap_or("");
            let times = by_sym.get(sym).map_or(&[][..], Vec::as_slice);
            r.v["velocity"] = velocity_at(times, r.newest);
            r.v
        })
        .collect()
}

pub fn sort_alerts(rows: &mut [Value], asked: &str) -> Result<&'static str, String> {
    let by = match asked {
        "time" => return Ok("time"),
        "velocity" | "velocity_15s" => "velocity_15s",
        "velocity_60s" => "velocity_60s",
        other => {
            return Err(format!(
                "sort {other:?}: {}, velocity",
                ALERT_SORTS.join(", ")
            ));
        }
    };
    let u = |r: &Value, k: &str| r["velocity"][k].as_u64().unwrap_or(0);
    let s = |r: &Value, k: &str| r["velocity"][k].as_i64().unwrap_or(i64::MAX);
    rows.sort_by(|a, b| {
        let ord = if by == "velocity_15s" {
            u(b, "count_15s")
                .cmp(&u(a, "count_15s"))
                .then_with(|| u(b, "count_60s").cmp(&u(a, "count_60s")))
                .then_with(|| s(a, "span_15s").cmp(&s(b, "span_15s")))
        } else {
            u(b, "count_60s")
                .cmp(&u(a, "count_60s"))
                .then_with(|| u(b, "count_15s").cmp(&u(a, "count_15s")))
                .then_with(|| s(a, "span_60s").cmp(&s(b, "span_60s")))
        };
        ord.then_with(|| b["at"].as_str().cmp(&a["at"].as_str()))
            .then_with(|| b["id"].as_i64().cmp(&a["id"].as_i64()))
    });
    Ok(by)
}

pub const DOWN_MOVE_MIN_DROP_PCT: f64 = -10.0;
pub const DOWN_MOVE_MIN_ATR_MULT: f64 = 3.0;
pub const CLIMAX_RELVOL_MIN: f64 = 3.0;
pub const CLIMAX_BAR_VOL_MULT: f64 = 2.0;

fn latest_bar_spike_ratio(vols: &[f64]) -> Option<f64> {
    let n = vols.len();
    if n < 4 {
        return None;
    }
    let last = vols[n - 1];
    if !last.is_finite() || last <= 0.0 {
        return None;
    }
    let prior = &vols[n.saturating_sub(11)..n - 1];
    let avg = prior.iter().copied().sum::<f64>() / prior.len() as f64;
    if avg.is_finite() && avg > 0.0 {
        let ratio = last / avg;
        (ratio >= CLIMAX_BAR_VOL_MULT).then_some(ratio)
    } else {
        None
    }
}

pub fn down_move_signal(
    row: &Value,
    minute_bars: &[MinuteBar],
    five_min_bars: &[CandleBar],
    now: DateTime<Utc>,
) -> Option<Value> {
    let chg = row["change_pct"].as_f64().filter(|x| x.is_finite())?;
    if chg >= 0.0 {
        return None;
    }
    let price = row["price"]
        .as_f64()
        .filter(|x| x.is_finite() && *x > 0.0)?;
    let atr_mult = row["atr_multiple"].as_f64().filter(|x| x.is_finite());
    let big_drop = chg <= DOWN_MOVE_MIN_DROP_PCT;
    let big_atr = chg <= -3.0 && atr_mult.is_some_and(|m| m >= DOWN_MOVE_MIN_ATR_MULT);
    if !big_drop && !big_atr {
        return None;
    }
    let relvol = row["relvol"].as_f64().filter(|x| x.is_finite());
    let five_min_rv = row["five_min_relvol"].as_f64().filter(|x| x.is_finite());

    let done1 = super::alerts::completed_minute_bars(minute_bars, now);
    let vols1: Vec<f64> = done1.iter().map(|b| b.volume).collect();
    let day_start = calendar::scanner_day_start(now);
    let mut done5: Vec<&CandleBar> = five_min_bars
        .iter()
        .filter(|b| {
            b.at >= day_start
                && b.at + Duration::minutes(5) <= now
                && b.high.is_finite()
                && b.low.is_finite()
                && b.close.is_finite()
                && b.volume.is_finite()
                && b.low > 0.0
        })
        .collect();
    done5.sort_by_key(|b| b.at);
    done5.dedup_by_key(|b| b.at);
    let vols5: Vec<f64> = done5.iter().map(|b| b.volume).collect();

    let spike1 = latest_bar_spike_ratio(&vols1);
    let spike5 = latest_bar_spike_ratio(&vols5);
    let bar_spike_ratio = match (spike1, spike5) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };

    let climax_relvol = relvol.is_some_and(|x| x >= CLIMAX_RELVOL_MIN);
    let climax_5m = five_min_rv.is_some_and(|x| x >= CLIMAX_RELVOL_MIN);
    let climax_bar = bar_spike_ratio.is_some();
    if !climax_relvol && !climax_5m && !climax_bar {
        return None;
    }
    let basis = if climax_relvol {
        "relvol"
    } else if climax_5m {
        "5m_relvol"
    } else {
        "bar_spike"
    };

    let n1 = done1.len();
    let (turn, two_min_high) = if n1 >= 2 && now - done1[n1 - 1].at <= Duration::minutes(5) {
        let hi2 = done1[n1 - 2].high.max(done1[n1 - 1].high);
        let rising_last = done1[n1 - 1].volume > done1[n1 - 2].volume;
        let live_break = price > hi2 && (rising_last || climax_5m || climax_bar);
        let closed_break = n1 >= 3
            && rising_last
            && done1[n1 - 1].close > done1[n1 - 3].high.max(done1[n1 - 2].high)
            && price > done1[n1 - 3].high.max(done1[n1 - 2].high);
        let state = if live_break || closed_break {
            "2m_break"
        } else {
            "flushing"
        };
        (state, Some(hi2))
    } else {
        ("flushing", None)
    };

    let lod = row["day_low"]
        .as_f64()
        .filter(|x| x.is_finite() && *x > 0.0)
        .or_else(|| {
            done1
                .iter()
                .map(|b| b.low)
                .filter(|x| x.is_finite() && *x > 0.0)
                .reduce(f64::min)
        });
    let off_lod_pct = lod
        .filter(|l| *l > 0.0)
        .map(|l| ((price - l) / l * 100.0).max(0.0));
    let no_fresh_news = row["news_lane"]["lane"].as_str() != Some("fresh")
        && row["news"]["state"].as_str() != Some("found");

    Some(json!({
        "view_only": true,
        "trigger": if big_drop { "drop_pct" } else { "atr_mult" },
        "climax_basis": basis,
        "climax_bar_ratio": bar_spike_ratio,
        "turn": turn,
        "two_min_high": two_min_high,
        "off_lod_pct": off_lod_pct,
        "no_fresh_news": no_fresh_news,
    }))
}

pub fn reversal_lane_note(row: &Value) -> String {
    let chg = row["change_pct"]
        .as_f64()
        .map(|c| format!("{c:.1}%"))
        .unwrap_or_else(|| "down".into());
    let dm = &row["down_move"];
    let vol_words = match dm["climax_basis"].as_str() {
        Some("relvol") => row["relvol"]
            .as_f64()
            .map(|r| format!("climax relvol {r:.1}x"))
            .unwrap_or_else(|| "climax vol".into()),
        Some("5m_relvol") => row["five_min_relvol"]
            .as_f64()
            .map(|r| format!("climax 5m vol {r:.1}x"))
            .unwrap_or_else(|| "climax 5m vol".into()),
        Some("bar_spike") => dm["climax_bar_ratio"]
            .as_f64()
            .map(|r| format!("bar spike {r:.1}x avg"))
            .unwrap_or_else(|| "bar vol spike".into()),
        _ => "climax vol".into(),
    };
    let turn_words = if dm["turn"].as_str() == Some("2m_break") {
        "2m high break"
    } else {
        "flushing"
    };
    if dm["no_fresh_news"] == true {
        format!("{chg} · {vol_words} · {turn_words} · no fresh news · view only")
    } else {
        format!("{chg} · {vol_words} · {turn_words} · view only")
    }
}

fn theme_key_label(row: &Value) -> Option<(String, String)> {
    let sic = row["profile"]["sic"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let sector = row["profile"]["sector"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (sic, sector) {
        (Some(code), Some(sec)) => Some((code.to_string(), sec.to_string())),
        (Some(code), None) => Some((code.to_string(), format!("SIC {code}"))),
        (None, Some(sec)) => Some((sec.to_ascii_uppercase(), sec.to_string())),
        (None, None) => None,
    }
}

fn theme_score(r: &Value) -> f64 {
    let dv = r["dollar_volume"]
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.log10().max(0.0) * 10.0)
        .unwrap_or(0.0);
    let cat = if r["news_lane"]["lane"].as_str() == Some("fresh")
        || r["news"]["state"].as_str() == Some("found")
    {
        15.0
    } else if r["news_lane"]["lane"].as_str() == Some("older") {
        4.0
    } else {
        0.0
    };
    let chg = r["change_pct"]
        .as_f64()
        .filter(|x| x.is_finite())
        .unwrap_or(0.0)
        .clamp(-50.0, 200.0)
        * 0.4;
    let rv = r["relvol"]
        .as_f64()
        .filter(|x| x.is_finite())
        .unwrap_or(0.0)
        .clamp(0.0, 50.0)
        * 0.8;
    let floor_pen = if r["below_floor"] == true { -25.0 } else { 0.0 };
    ((dv + cat + chg + rv + floor_pen) * 10.0).round() / 10.0
}

pub fn assign_themes(rows: &mut [Value]) -> Vec<Value> {
    let mut groups: BTreeMap<String, (String, Vec<(usize, f64)>)> = BTreeMap::new();
    for (idx, r) in rows.iter_mut().enumerate() {
        if let Some((key, label)) = theme_key_label(r) {
            let sc = theme_score(r);
            let entry = groups
                .entry(key)
                .or_insert_with(|| (label.clone(), Vec::new()));
            if entry.0.starts_with("SIC ") && !label.starts_with("SIC ") {
                entry.0 = label;
            }
            entry.1.push((idx, sc));
        } else {
            r["theme"] = json!({
                "state": "unknown",
                "key": Value::Null,
                "label": "unknown",
                "role": "unknown",
                "rank": Value::Null,
                "size": 0,
                "leader_symbol": Value::Null,
                "leader_score": Value::Null,
                "group_score": Value::Null,
            });
        }
    }
    let mut summaries: Vec<(bool, usize, f64, String, Value)> = Vec::with_capacity(groups.len());
    for (key, (label, mut members)) in groups {
        members.sort_by(|&(ia, sa), &(ib, sb)| {
            sb.total_cmp(&sa)
                .then_with(|| {
                    rows[ib]["dollar_volume"]
                        .as_f64()
                        .unwrap_or(-1.0)
                        .total_cmp(&rows[ia]["dollar_volume"].as_f64().unwrap_or(-1.0))
                })
                .then_with(|| {
                    rows[ib]["change_pct"]
                        .as_f64()
                        .unwrap_or(-999.0)
                        .total_cmp(&rows[ia]["change_pct"].as_f64().unwrap_or(-999.0))
                })
                .then_with(|| {
                    rows[ia]["symbol"]
                        .as_str()
                        .unwrap_or("")
                        .cmp(rows[ib]["symbol"].as_str().unwrap_or(""))
                })
        });
        let size = members.len();
        let (leader_idx, leader_score) = members[0];
        let leader_symbol = rows[leader_idx]["symbol"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let mut syms = Vec::with_capacity(size);
        for (rank0, &(idx, row_score)) in members.iter().enumerate() {
            let role = if size == 1 {
                "solo"
            } else if rank0 == 0 {
                "leader"
            } else {
                "laggard"
            };
            syms.push(rows[idx]["symbol"].as_str().unwrap_or("").to_string());
            rows[idx]["theme"] = json!({
                "state": "known",
                "key": key,
                "label": label,
                "role": role,
                "rank": rank0 + 1,
                "size": size,
                "leader_symbol": leader_symbol,
                "leader_score": row_score,
                "group_score": leader_score,
            });
        }
        summaries.push((
            size >= 2,
            size,
            leader_score,
            label.clone(),
            json!({
                "key": key,
                "label": label,
                "size": size,
                "leader_symbol": leader_symbol,
                "leader_score": leader_score,
                "symbols": syms,
            }),
        ));
    }
    summaries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.total_cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    summaries.into_iter().map(|x| x.4).collect()
}

fn eval_retest(
    done: &[&MinuteBar],
    levels: &[Option<f64>],
    cur_px: f64,
    lookback: usize,
) -> (bool, usize, usize) {
    let n = done.len();
    if n < 3 || levels.len() != n {
        return (false, 0, 0);
    }
    let Some(last_lvl) = levels[n - 1].filter(|v| v.is_finite() && *v > 0.0) else {
        return (false, 0, 0);
    };
    let start = n.saturating_sub(lookback);
    let mut tests = 0usize;
    let mut red_rej = 0usize;
    let mut broke_above = false;
    let mut held = false;
    for i in 0..n {
        let Some(lvl) = levels[i].filter(|v| v.is_finite() && *v > 0.0) else {
            continue;
        };
        let b = done[i];
        if i >= start && b.low <= lvl * 1.005 && b.high >= lvl * 0.995 {
            tests += 1;
            if b.close < b.open && b.close < lvl {
                red_rej += 1;
            }
        }
        if broke_above
            && i >= start.max(1)
            && b.low <= lvl * 1.005
            && b.low >= lvl * 0.985
            && b.close >= lvl
            && done[n - 1].close >= last_lvl
            && cur_px >= last_lvl
        {
            held = true;
        }
        if b.close > lvl * 1.002 {
            broke_above = true;
        }
    }
    (held, tests, red_rej)
}

pub fn setup_signals(
    minute_bars: &[MinuteBar],
    live_price: Option<f64>,
    pm_high: Option<f64>,
    pm_levels_valid: bool,
    now: DateTime<Utc>,
) -> Value {
    let done = super::alerts::completed_minute_bars(minute_bars, now);
    let closes: Vec<f64> = done.iter().map(|b| b.close).collect();
    let macd_series = strategies::chart_indicators::macd(&closes, 12, 26, 9);
    let n = done.len();
    let macd_json = if let (Some(m), Some(sig), Some(hist)) = (
        n.checked_sub(1)
            .and_then(|i| macd_series.macd.get(i).copied().flatten()),
        n.checked_sub(1)
            .and_then(|i| macd_series.signal.get(i).copied().flatten()),
        n.checked_sub(1)
            .and_then(|i| macd_series.hist.get(i).copied().flatten()),
    ) {
        let (state, label) = if m > 0.0 && m >= sig && hist >= 0.0 {
            ("green", "MACD +")
        } else if m < 0.0 && m < sig {
            ("red", "MACD -")
        } else {
            ("caution", "MACD ~")
        };
        json!({
            "state": state,
            "label": label,
            "macd": m,
            "signal": sig,
            "hist": hist,
            "bars": n,
        })
    } else {
        json!({
            "state": "unknown",
            "label": "MACD ?",
            "macd": Value::Null,
            "signal": Value::Null,
            "hist": Value::Null,
            "bars": n,
            "why": "need 34 completed 1m bars",
        })
    };

    let inputs: Vec<strategies::chart_indicators::VwapInput<NaiveDate>> = done
        .iter()
        .map(|b| strategies::chart_indicators::VwapInput {
            session: calendar::scanner_day(b.at),
            high: b.high,
            low: b.low,
            close: b.close,
            volume: Some(b.volume),
        })
        .collect();
    let vwaps = strategies::chart_indicators::session_vwap(&inputs);
    let vwap = vwaps
        .last()
        .copied()
        .flatten()
        .filter(|v| v.is_finite() && *v > 0.0);
    let px = live_price
        .filter(|x| x.is_finite() && *x > 0.0)
        .or_else(|| done.last().map(|b| b.close));
    let vwap_json = match (px, vwap) {
        (Some(p), Some(v)) => {
            let diff_pct = (p - v) / v * 100.0;
            let above = p >= v;
            json!({
                "state": if above { "above" } else { "below" },
                "label": if above { "ABOVE VWAP" } else { "BELOW VWAP" },
                "vwap": v,
                "diff_pct": diff_pct,
            })
        }
        _ => json!({
            "state": "unknown",
            "label": "VWAP ?",
            "vwap": vwap,
            "diff_pct": Value::Null,
        }),
    };

    let retest_json = if n < 3 {
        json!({
            "state": "unknown",
            "held": false,
            "label": Value::Null,
            "level": pm_high.filter(|h| pm_levels_valid && h.is_finite() && *h > 0.0).or(vwap),
            "kind": Value::Null,
            "level_tests": 0,
            "red_rejections": 0,
        })
    } else if let Some(cur_px) = px {
        let pm_lvl = pm_high.filter(|h| pm_levels_valid && h.is_finite() && *h > 0.0);
        let pm_check = pm_lvl.map(|h| {
            let lvls = vec![Some(h); n];
            (h, eval_retest(&done, &lvls, cur_px, 15))
        });
        let vwap_check = eval_retest(&done, &vwaps, cur_px, 15);
        if let Some((h, (true, tests, rej))) = pm_check {
            json!({
                "state": "held",
                "held": true,
                "label": "PMH HELD",
                "level": h,
                "kind": "pm_high",
                "level_tests": tests,
                "red_rejections": rej,
            })
        } else if vwap_check.0 {
            json!({
                "state": "held",
                "held": true,
                "label": "VWAP HELD",
                "level": vwap,
                "kind": "vwap",
                "level_tests": vwap_check.1,
                "red_rejections": vwap_check.2,
            })
        } else {
            let (lvl, tests, rej) = match pm_check {
                Some((h, (_, t, r))) => (Some(h), t, r),
                None => (vwap, vwap_check.1, vwap_check.2),
            };
            if let Some(level) = lvl {
                json!({
                    "state": "none",
                    "held": false,
                    "label": Value::Null,
                    "level": level,
                    "kind": Value::Null,
                    "level_tests": tests,
                    "red_rejections": rej,
                })
            } else {
                json!({
                    "state": "unknown",
                    "held": false,
                    "label": Value::Null,
                    "level": Value::Null,
                    "kind": Value::Null,
                    "level_tests": 0,
                    "red_rejections": 0,
                    "why": "no valid PMH or VWAP level",
                })
            }
        }
    } else {
        json!({
            "state": "unknown",
            "held": false,
            "label": Value::Null,
            "level": Value::Null,
            "kind": Value::Null,
            "level_tests": 0,
            "red_rejections": 0,
        })
    };

    json!({
        "macd": macd_json,
        "vwap": vwap_json,
        "retest": retest_json,
    })
}

pub fn ipo_card(
    float_read: Option<&FloatRead>,
    live_price: Option<f64>,
    open_price: Option<f64>,
) -> Option<Value> {
    let Some(fr) = float_read else {
        return Some(json!({
            "state": "unknown",
            "why": "SEC filings not read yet",
            "ipo_date": "unknown",
            "form": Value::Null,
            "days_ago": Value::Null,
            "offer_price": "unknown",
            "offer_shares": Value::Null,
            "underwriter": "unknown",
            "vs_offer_pct": Value::Null,
            "open_vs_offer_pct": Value::Null,
            "filing_url": Value::Null,
            "source": Value::Null,
        }));
    };
    let ca = fr.corporate_actions.as_ref();
    if ca.is_none() && fr.ipo.is_none() {
        return Some(json!({
            "state": "unknown",
            "why": "SEC filings not checked for recent IPO",
            "ipo_date": "unknown",
            "form": Value::Null,
            "days_ago": Value::Null,
            "offer_price": "unknown",
            "offer_shares": Value::Null,
            "underwriter": "unknown",
            "vs_offer_pct": Value::Null,
            "open_vs_offer_pct": Value::Null,
            "filing_url": Value::Null,
            "source": fr.source,
        }));
    }
    let recent = ca.and_then(|c| c.recent_ipo.as_ref());
    if fr.ipo.is_none() && recent.is_none() {
        return None;
    }
    let ipo = fr.ipo.as_ref();
    let date_s = ipo
        .map(|d| d.ipo_date.to_string())
        .or_else(|| recent.map(|r| r.filed.to_string()))
        .unwrap_or_else(|| "unknown".into());
    let form = ipo
        .map(|d| d.form.clone())
        .or_else(|| recent.map(|r| r.form.clone()));
    let days_ago = ipo
        .map(|d| d.days_ago)
        .or_else(|| recent.map(|r| r.days_ago));
    let offer_px = ipo.and_then(|d| d.offer_price);
    let vs_offer_pct = match (offer_px, live_price) {
        (Some(op), Some(lp)) if op > 0.0 && lp.is_finite() => Some((lp - op) / op * 100.0),
        _ => None,
    };
    let open_vs_offer_pct = match (offer_px, open_price) {
        (Some(op), Some(opn)) if op > 0.0 && opn.is_finite() => Some((opn - op) / op * 100.0),
        _ => None,
    };
    Some(json!({
        "state": "recent_ipo",
        "ipo_date": date_s,
        "form": form,
        "days_ago": days_ago,
        "offer_price": offer_px.map_or_else(|| json!("unknown"), |p| json!(p)),
        "offer_shares": ipo.and_then(|d| d.offer_shares),
        "underwriter": ipo
            .and_then(|d| d.underwriter.as_deref())
            .map_or_else(|| json!("unknown"), |u| json!(u)),
        "vs_offer_pct": vs_offer_pct,
        "open_vs_offer_pct": open_vs_offer_pct,
        "filing_url": ipo.and_then(|d| d.filing_url.clone()),
        "source": ipo.map(|d| d.source).unwrap_or("SEC submissions"),
    }))
}

pub const MIN_FADE_HISTORY_DAYS: usize = 3;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FadeHistory {
    pub faded_days: usize,
    pub total_days: usize,
    pub worst_fade_pct: Option<f64>,
    pub last_fade_day: Option<String>,
}

/// What the fade needs of each symbol's day: its high before the close, and the last price after it.
#[derive(Default)]
pub struct DayMarks {
    rth_high: BTreeMap<(String, String), f64>,
    ah_last: BTreeMap<(String, String), (DateTime<Utc>, f64)>,
}

impl DayMarks {
    pub fn add(&mut self, b: &store::ScannerBar) {
        let key = (b.symbol.clone(), b.day.clone());
        if session_of(b.at) == "after" {
            if b.close.is_finite() && b.close > 0.0 {
                match self.ah_last.get(&key) {
                    Some((prev_t, _)) if *prev_t >= b.at => {}
                    _ => {
                        self.ah_last.insert(key, (b.at, b.close));
                    }
                }
            }
        } else if b.high.is_finite() && b.high > 0.0 {
            let cur = self.rth_high.entry(key).or_insert(b.high);
            *cur = cur.max(b.high);
        }
    }
}

pub fn compute_fade_map(
    hits: &[store::PriorHitDay],
    marks: &DayMarks,
    daily_ohlc: &BTreeMap<(String, String), store::DailyOhlc>,
) -> BTreeMap<String, FadeHistory> {
    let mut by_sym_bars: BTreeMap<String, Vec<(NaiveDate, store::DailyOhlc)>> = BTreeMap::new();
    for ((sym, day_s), ohlc) in daily_ohlc {
        if let Ok(d) = NaiveDate::parse_from_str(day_s, "%Y-%m-%d") {
            by_sym_bars.entry(sym.clone()).or_default().push((d, *ohlc));
        }
    }
    for v in by_sym_bars.values_mut() {
        v.sort_by_key(|(d, _)| *d);
    }

    let mut acc: BTreeMap<String, (usize, usize, Option<f64>, Option<String>)> = BTreeMap::new();
    for hit in hits {
        if !hit.peak_price.is_finite() || hit.peak_price <= 0.0 {
            continue;
        }
        let Ok(hit_date) = NaiveDate::parse_from_str(&hit.day, "%Y-%m-%d") else {
            continue;
        };
        let key = (hit.symbol.clone(), hit.day.clone());
        let peak = marks
            .rth_high
            .get(&key)
            .copied()
            .map_or(hit.peak_price, |h| hit.peak_price.max(h));
        let mut worst: Option<f64> = None;
        if let Some((_, ah_close)) = marks.ah_last.get(&key) {
            let ret = (ah_close - peak) / peak * 100.0;
            worst = Some(worst.map_or(ret, |w| w.min(ret)));
        }
        if let Some(days) = by_sym_bars.get(&hit.symbol)
            && let Some((_, next)) = days
                .iter()
                .find(|(d, _)| *d > hit_date && (*d - hit_date).num_days() <= 5)
        {
            let low_end = next.open.min(next.close);
            let ret = (low_end - peak) / peak * 100.0;
            worst = Some(worst.map_or(ret, |w| w.min(ret)));
        }
        if let Some(fade_pct) = worst {
            let entry = acc.entry(hit.symbol.clone()).or_insert((0, 0, None, None));
            entry.1 += 1;
            if fade_pct <= -15.0 {
                entry.0 += 1;
                entry.2 = Some(entry.2.map_or(fade_pct, |w| w.min(fade_pct)));
                if entry.3.as_ref().is_none_or(|d| hit.day > *d) {
                    entry.3 = Some(hit.day.clone());
                }
            }
        }
    }

    acc.into_iter()
        .map(
            |(sym, (faded_days, total_days, worst_fade_pct, last_fade_day))| {
                (
                    sym,
                    FadeHistory {
                        faded_days,
                        total_days,
                        worst_fade_pct,
                        last_fade_day,
                    },
                )
            },
        )
        .collect()
}

pub fn caution_marks(
    listing: &Value,
    float_read: Option<&FloatRead>,
    fade: Option<&FadeHistory>,
    instrument: Option<&InstrumentStatus>,
) -> Value {
    fn non_empty_known(s: Option<&str>) -> Option<&str> {
        s.map(str::trim)
            .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("unknown") && *t != "?")
    }
    fn cn_hk_of(s: &str) -> Option<&'static str> {
        super::sec::edgar_country_code(s)
            .or_else(|| country_code(s))
            .filter(|c| *c == "CN" || *c == "HK")
    }

    let prof = float_read.and_then(|f| f.profile.as_ref());
    let listing_known = listing["country"]["state"].as_str() == Some("known");
    let listing_code = non_empty_known(listing["country"]["code"].as_str());
    let listing_name = non_empty_known(listing["country"]["name"].as_str());
    let prof_country = non_empty_known(prof.and_then(|p| p.country.as_deref()));
    let prof_bcode = non_empty_known(prof.and_then(|p| p.business_code.as_deref()));
    let prof_incorp = non_empty_known(prof.and_then(|p| p.incorporation.as_deref()));

    let addr_known = prof_country.is_some() || prof_bcode.is_some() || listing_known;
    let incorp_known = prof_incorp.is_some();

    let addr_cn_hk = prof_bcode
        .and_then(cn_hk_of)
        .or_else(|| prof_country.and_then(cn_hk_of))
        .or_else(|| listing_code.and_then(cn_hk_of))
        .or_else(|| listing_name.and_then(cn_hk_of));
    let incorp_cn_hk = prof_incorp.and_then(cn_hk_of);

    let china_hk = if let Some(code) = addr_cn_hk.or(incorp_cn_hk) {
        let name = if code == "CN" { "China" } else { "Hong Kong" };
        json!({
            "state": "caution",
            "flagged": true,
            "code": code,
            "label": "CN/HK CAUTION",
            "detail": format!("US-listed {name} issuer ({code})"),
            "source": "SEC submissions",
        })
    } else if float_read.is_some() && addr_known && incorp_known {
        let clear_code = prof_country
            .and_then(|c| super::sec::edgar_country_code(c).or_else(|| country_code(c)))
            .or(listing_code);
        json!({
            "state": "clear",
            "flagged": false,
            "code": clear_code,
            "label": Value::Null,
            "source": "SEC submissions",
        })
    } else {
        let why = match (float_read.is_some(), addr_known, incorp_known) {
            (false, _, _) => "SEC country/incorporation not read yet",
            (true, true, false) => "SEC incorporation not reported",
            (true, false, true) => "SEC business country not reported",
            (true, _, _) => "SEC country/incorporation missing",
        };
        json!({
            "state": "unknown",
            "flagged": false,
            "code": Value::Null,
            "label": Value::Null,
            "why": why,
        })
    };

    let fades_after_hours = match fade {
        Some(f) if f.total_days >= MIN_FADE_HISTORY_DAYS => {
            let flagged = f.faded_days * 2 >= f.total_days;
            json!({
                "state": if flagged { "flagged" } else { "clear" },
                "flagged": flagged,
                "faded_days": f.faded_days,
                "total_days": f.total_days,
                "worst_fade_pct": f.worst_fade_pct,
                "last_fade_day": f.last_fade_day,
                "label": if flagged { json!("FADES AH") } else { Value::Null },
                "why": format!("faded {} of {} prior hit days", f.faded_days, f.total_days),
            })
        }
        other => {
            let faded_days = other.map_or(0, |f| f.faded_days);
            let total_days = other.map_or(0, |f| f.total_days);
            json!({
                "state": "unknown",
                "flagged": false,
                "faded_days": faded_days,
                "total_days": total_days,
                "worst_fade_pct": other.and_then(|f| f.worst_fade_pct),
                "last_fade_day": other.and_then(|f| f.last_fade_day.clone()),
                "label": Value::Null,
                "why": format!("not enough history ({total_days})"),
            })
        }
    };

    let buy_blocked = match instrument {
        Some(inst) if inst.buy_blocked == Some(true) || inst.liquidate_only == Some(true) => {
            json!({
                "state": "flagged",
                "flagged": true,
                "liquidate_only": inst.liquidate_only == Some(true),
                "label": "BUY BLOCKED",
                "reason": inst.reason,
                "source": inst.source,
            })
        }
        Some(inst) if inst.buy_blocked == Some(false) && inst.liquidate_only != Some(true) => {
            json!({
                "state": "clear",
                "flagged": false,
                "liquidate_only": false,
                "label": Value::Null,
                "source": inst.source,
            })
        }
        Some(_) => json!({
            "state": "unknown",
            "flagged": false,
            "label": Value::Null,
            "why": "broker did not report buy restriction",
        }),
        None => json!({
            "state": "unknown",
            "flagged": false,
            "label": Value::Null,
            "why": "broker instrument status feed not configured",
        }),
    };

    let no_overnight = match instrument {
        Some(inst) if inst.overnight_tradable == Some(false) => json!({
            "state": "flagged",
            "flagged": true,
            "label": "NO OVERNIGHT",
            "source": inst.source,
        }),
        Some(inst) if inst.overnight_tradable == Some(true) => json!({
            "state": "clear",
            "flagged": false,
            "label": Value::Null,
            "source": inst.source,
        }),
        Some(_) => json!({
            "state": "unknown",
            "flagged": false,
            "label": Value::Null,
            "why": "broker did not report overnight eligibility",
        }),
        None => json!({
            "state": "unknown",
            "flagged": false,
            "label": Value::Null,
            "why": "broker instrument status feed not configured",
        }),
    };

    json!({
        "china_hk": china_hk,
        "fades_after_hours": fades_after_hours,
        "buy_blocked": buy_blocked,
        "no_overnight": no_overnight,
    })
}

pub const CATALYST_KINDS: [&str; 6] =
    ["EARNINGS", "FDA", "OFFERING", "CONTRACT", "MERGER", "OTHER"];

const OFFERING_FORMS: [&str; 4] = ["S-1", "S-3", "F-1", "F-3"];
const OFFERING_WORDS: &[&str] = &[
    "public offering",
    "direct offering",
    "registered direct",
    "private placement",
    "at the market",
    "underwritten offering",
    "secondary offering",
    "follow on offering",
    "best efforts offering",
    "equity offering",
    "stock offering",
    "share offering",
    "million offering",
    "shelf registration",
    "warrant inducement",
    "proposed offering",
    "prices offering",
    "offering of common stock",
    "pricing of offering",
];
const MERGER_WORDS: &[&str] = &[
    "merger",
    "merge",
    "merges",
    "acquisition",
    "acquire",
    "acquires",
    "acquired by",
    "takeover",
    "tender offer",
    "buyout",
    "business combination",
    "go private",
    "take private",
];
const FDA_WORDS: &[&str] = &[
    "fda",
    "pdufa",
    "510 k",
    "breakthrough therapy",
    "orphan drug",
    "fast track",
    "clinical trial",
    "phase 1",
    "phase 2",
    "phase 3",
    "topline",
    "biologics license",
    "new drug application",
    "ce mark",
];
const EARNINGS_WORDS: &[&str] = &[
    "earnings",
    "eps",
    "quarterly results",
    "first quarter",
    "second quarter",
    "third quarter",
    "fourth quarter",
    "full year",
    "fiscal year",
    "q1",
    "q2",
    "q3",
    "q4",
    "revenue",
    "guidance",
    "results of operations",
    "10 q",
    "10 k",
];
const CONTRACT_WORDS: &[&str] = &[
    "contract",
    "awarded",
    "award",
    "purchase order",
    "order from",
    "partnership",
    "partners with",
    "agreement",
    "collaboration",
    "deal",
];

/// A headline's words, small letters and digits only, with a space before and after each.
pub fn plain_words(headline: &str) -> String {
    let flat: String = headline
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    let words: Vec<&str> = flat.split_whitespace().collect();
    format!(" {} ", words.join(" "))
}

/// The kind of a headline, from its words and any SEC form it names.
pub fn catalyst_kind(headline: &str) -> &'static str {
    let upper = headline.to_ascii_uppercase();
    let forms = upper
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '/'))
        .filter_map(|t| t.split('/').next());
    let mut form_offering = false;
    for t in forms {
        if OFFERING_FORMS.contains(&t) || (t.starts_with("424B") && t.len() <= 5) {
            form_offering = true;
        }
    }
    let padded = plain_words(headline);
    let has = |words: &[&str]| words.iter().any(|w| padded.contains(&format!(" {w} ")));
    if form_offering || has(OFFERING_WORDS) {
        "OFFERING"
    } else if has(MERGER_WORDS) {
        "MERGER"
    } else if has(FDA_WORDS) {
        "FDA"
    } else if has(EARNINGS_WORDS) {
        "EARNINGS"
    } else if has(CONTRACT_WORDS) {
        "CONTRACT"
    } else {
        "OTHER"
    }
}

fn web_link(link: Option<&str>) -> Option<&str> {
    link.filter(|l| l.starts_with("https://") || l.starts_with("http://"))
}

/// The NEWS pillar's headline sorted into a kind; "none" with no news.
pub fn catalyst(news: &Value, latest: Option<&super::feed::LatestHeadline>) -> Value {
    match news["state"].as_str() {
        Some("found") => {
            let headline = news["headline"].as_str().unwrap_or("");
            let link = latest
                .filter(|l| news["id"].as_str() == Some(l.id.as_str()))
                .and_then(|l| web_link(l.link.as_deref()));
            json!({
                "state": "found",
                "kind": catalyst_kind(headline),
                "headline": headline,
                "source": news["source"],
                "at": news["at"],
                "link": link,
                "screen_only": news["screen_only"],
            })
        }
        Some("none_found") => json!({"state": "none", "kind": "none"}),
        _ => json!({
            "state": "unknown",
            "kind": Value::Null,
            "why": news["why"].as_str().unwrap_or("news not checked yet"),
        }),
    }
}

pub const SETUP_PCT_PER_PILLAR: f64 = 20.0;

/// 20 a pillar met; relative volume short of its line gets 20 x value / line;
/// an unknown pillar adds 0.
pub fn setup_pct(row: &Value, relvol_line: f64) -> Value {
    let mut pct = 0.0;
    let mut parts: Vec<String> = vec![];
    for c in row["score"]["checks"].as_array().into_iter().flatten() {
        let pillar = c[0].as_str().unwrap_or("");
        let check = if pillar == "news" {
            if row["news"]["state"] == "found" {
                "pass"
            } else if row["news"]["state"] == "not_checked" {
                "unknown"
            } else {
                "fail"
            }
        } else {
            c[1].as_str().unwrap_or("unknown")
        };
        let got = match (pillar, check) {
            (_, "pass") => SETUP_PCT_PER_PILLAR,
            ("rel_vol", "fail") => row["relvol"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0 && relvol_line > 0.0)
                .map_or(0.0, |v| {
                    (SETUP_PCT_PER_PILLAR * v / relvol_line).min(SETUP_PCT_PER_PILLAR)
                }),
            _ => 0.0,
        };
        pct += got;
        parts.push(format!("{pillar} {got:.0}"));
    }
    json!({
        "pct": pct.round(),
        "how": format!("20 a pillar met; relative volume short of its line 20 x value / line; unknown 0: {}", parts.join(", ")),
    })
}

pub const OUTSIDE_PILLARS_UP_MIN: f64 = 15.0;

/// Over the price range, up 15% or more with news in the window, and live.
pub fn outside_pillars(row: &Value, price_max: f64) -> bool {
    row["price"].as_f64().is_some_and(|p| p > price_max)
        && row["change_pct"]
            .as_f64()
            .is_some_and(|c| c >= OUTSIDE_PILLARS_UP_MIN)
        && row["news"]["state"] == "found"
        && !super::engine::row_is_dead(row)
        && row["below_floor"] != true
}

pub fn country_hidden(row: &Value, hidden: &[String]) -> bool {
    row["listing"]["country"]["code"]
        .as_str()
        .is_some_and(|c| hidden.iter().any(|h| h == c))
}

/// Why a row up past the line is not in the table.
pub fn drop_reasons(
    row: &Value,
    price_min: f64,
    price_max: f64,
    hidden: &[String],
) -> Vec<&'static str> {
    let mut out = vec![];
    if row["print_stale"] == true {
        out.push("stale");
    }
    for r in row["floor_reasons"].as_array().into_iter().flatten() {
        match r["code"].as_str().or_else(|| r.as_str()) {
            Some(c) if c.contains("dollar") || c.contains("thin") => out.push("thin"),
            Some(c) if c.contains("spread") => out.push("spread"),
            _ => {}
        }
    }
    let px = row["price"].as_f64();
    if px.is_some_and(|p| p < 1.0) {
        out.push("under $1");
    }
    if row["reverse_split"]["check"] == true
        || row["listing"]["corporate_actions"]["marks"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x["code"] == "reverse_split"))
    {
        out.push("possible reverse split");
    }
    if px.is_some_and(|p| p < price_min || p > price_max) {
        out.push("outside price");
    }
    if row["collapsed"]["flagged"] == true {
        out.push("crash bounce");
    }
    if country_hidden(row, hidden) {
        out.push("country hidden");
    }
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn ny(h: u32, m: u32, s: i64) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), h, m)
            + Duration::seconds(s)
    }

    fn al(id: i64, sym: &str, kind: &str, at: DateTime<Utc>) -> store::AlertRow {
        store::AlertRow {
            id,
            at: at.to_rfc3339(),
            symbol: sym.into(),
            kind: kind.into(),
            price: Some(5.0),
            detail: String::new(),
            snapshot: json!({}),
            screen_only: false,
        }
    }

    #[test]
    fn under_half_a_million_shares_is_thin_and_unknown_is_not() {
        assert!(low_volume(Some(499_999.0)));
        assert!(!low_volume(Some(500_000.0)));
        assert!(!low_volume(None));
        assert_eq!(heat_volume(Some(100_000.0)), 0);
        assert_eq!(heat_volume(Some(3e6)), 2);
    }

    #[test]
    fn heat_runs_hotter_with_a_bigger_move_and_a_smaller_float() {
        assert_eq!(
            [
                heat_change(Some(9.0)),
                heat_change(Some(10.0)),
                heat_change(Some(35.0)),
                heat_change(Some(120.0))
            ],
            [0, 1, 2, 3]
        );
        assert_eq!(
            [
                heat_float(Some(4e6)),
                heat_float(Some(9e6)),
                heat_float(Some(15e6)),
                heat_float(Some(30e6)),
                heat_float(None)
            ],
            [3, 2, 1, 0, 0]
        );
    }

    #[test]
    fn the_gap_is_the_open_against_yesterdays_close() {
        assert_eq!(gap_pct(Some(5.5), Some(5.0)), Some(10.0));
        assert_eq!(gap_pct(None, Some(5.0)), None);
        assert_eq!(gap_pct(Some(5.0), Some(0.0)), None);
    }

    #[test]
    fn sympathy_is_the_same_industry_up_by_the_line_and_never_the_symbol_itself() {
        let rows = vec![
            json!({"symbol": "A", "change_pct": 40.0, "profile": {"sic": "2834"}}),
            json!({"symbol": "B", "change_pct": 22.0, "profile": {"sic": "2834"}}),
            json!({"symbol": "C", "change_pct": 3.0, "profile": {"sic": "2834"}}),
            json!({"symbol": "D", "change_pct": 50.0, "profile": {"sic": "7372"}}),
            json!({"symbol": "E", "change_pct": 50.0, "profile": null}),
        ];
        let s = sympathy(&rows, "A", 10.0);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0]["symbol"], "B");
        assert!(sympathy(&rows, "E", 10.0).is_empty());
        assert!(sympathy(&rows, "ZZ", 10.0).is_empty());
    }

    #[test]
    fn an_hours_preset_says_when_now_is_outside_its_window() {
        let b = hours_badge(Some((7, 10)), ny(9, 59, 0)).unwrap();
        assert_eq!(b["inside"], true);
        assert_eq!(b["words"], "7:00 to 10:00 am ET");
        let b = hours_badge(Some((7, 10)), ny(10, 0, 0)).unwrap();
        assert_eq!(b["inside"], false);
        assert!(b["words"].as_str().unwrap().starts_with("Outside"));
        assert!(hours_badge(None, ny(8, 0, 0)).is_none());
    }

    #[test]
    fn the_tick_follows_the_last_two_prints() {
        let p = |v: &[f64]| v.iter().map(|x| (ny(9, 31, 0), *x)).collect::<Vec<_>>();
        assert_eq!(tick_of(&p(&[5.0])), None);
        assert_eq!(tick_of(&p(&[5.0, 5.1])), Some("up"));
        assert_eq!(tick_of(&p(&[5.1, 5.0])), Some("down"));
        assert_eq!(tick_of(&p(&[5.0, 5.0])), Some("flat"));
    }

    #[test]
    fn a_burst_is_one_row_with_its_count_and_span() {
        let rows = vec![
            al(4, "ABCD", "new_high", ny(9, 35, 30)),
            al(3, "ABCD", "new_high", ny(9, 35, 10)),
            al(2, "ABCD", "new_high", ny(9, 34, 40)),
            al(1, "ABCD", "new_high", ny(9, 30, 0)),
            al(5, "WXYZ", "new_high", ny(9, 35, 0)),
        ];
        let out = bursts(&rows, &|_| Some("NEW HIGH"));
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(out[0]["count"], 3);
        assert_eq!(out[0]["span_secs"], 50);
        assert_eq!(out[0]["id"], 4);
        assert_eq!(out[1]["count"], 1);
        assert_eq!(out[2]["symbol"], "WXYZ");
    }

    #[test]
    fn what_came_after_the_last_seen_alert_is_counted_and_a_burst_is_told() {
        let rows = vec![
            al(4, "ABCD", "new_high", ny(9, 35, 30)),
            al(3, "ABCD", "new_high", ny(9, 35, 10)),
            al(2, "WXYZ", "news", ny(9, 34, 0)),
        ];
        let g = bursts(&rows, &|_| Some("x"));
        assert_eq!(
            fresh_since(&rows, &g, 4),
            json!({"count": 0, "burst": false, "kinds": []})
        );
        assert_eq!(
            fresh_since(&rows, &g, 2),
            json!({"count": 2, "burst": true, "kinds": ["new_high"]})
        );
        assert_eq!(
            fresh_since(&rows, &g, 0),
            json!({"count": 3, "burst": true, "kinds": ["new_high", "news"]})
        );
        let single = vec![al(5, "ABCD", "news", ny(9, 40, 0))];
        let g = bursts(&single, &|_| None);
        assert_eq!(
            fresh_since(&single, &g, 4),
            json!({"count": 1, "burst": false, "kinds": ["news"]})
        );
    }

    #[test]
    fn bars_inside_the_day_get_their_session_and_a_vwap_from_the_first_bar_of_each_day() {
        let bar = |at: DateTime<Utc>, h: f64, l: f64, c: f64, v: f64| json!({"utc": at.timestamp(), "high": h, "low": l, "close": c, "volume": v});
        let mut a = json!({"intraday": true, "bars": [
            bar(ny(8, 0, 0), 5.0, 5.0, 5.0, 100.0),
            bar(ny(9, 30, 0), 7.0, 5.0, 6.0, 300.0),
            bar(ny(16, 0, 0), 6.0, 6.0, 6.0, 0.0),
        ]});
        add_session_marks(&mut a);
        let b = a["bars"].as_array().unwrap();
        assert_eq!(
            [&b[0]["sess"], &b[1]["sess"], &b[2]["sess"]],
            ["pre", "regular", "after"]
        );
        assert_eq!(b[0]["vwap"], 5.0);
        assert_eq!(b[1]["vwap"], (5.0 * 100.0 + 6.0 * 300.0) / 400.0);
        assert_eq!(b[2]["vwap"], b[1]["vwap"], "a bar without volume leaves it");
        let mut d = json!({"intraday": false, "bars": [{"time": "2026-12-07", "high": 1.0}]});
        add_session_marks(&mut d);
        assert!(d["bars"][0].get("vwap").is_none());
        let tomorrow = ny(9, 30, 0) + Duration::days(1);
        let mut n = json!({"intraday": true, "bars": [
            bar(ny(9, 30, 0), 6.0, 6.0, 6.0, 100.0),
            bar(tomorrow, 9.0, 9.0, 9.0, 100.0),
        ]});
        add_session_marks(&mut n);
        assert_eq!(n["bars"][1]["vwap"], 9.0);
    }

    #[test]
    fn vwap_resets_at_4am_et_not_midnight_and_indicators_are_attached() {
        let bar = |at: DateTime<Utc>, px: f64, v: f64| json!({"utc": at.timestamp(), "high": px, "low": px, "close": px, "volume": v});
        let night = ny(23, 30, 0);
        let after_midnight = night + Duration::hours(2) + Duration::minutes(45);
        let before_4am = night + Duration::hours(4) + Duration::minutes(29);
        let at_4am = night + Duration::hours(4) + Duration::minutes(30);
        let mut a = json!({"intraday": true, "bars": [
            bar(night, 10.0, 100.0),
            bar(after_midnight, 12.0, 100.0),
            bar(before_4am, 14.0, 100.0),
            bar(at_4am, 20.0, 50.0),
        ]});
        add_session_marks(&mut a);
        let b = a["bars"].as_array().unwrap();
        assert_eq!(b[0]["vwap"], 10.0);
        assert_eq!(
            b[1]["vwap"], 11.0,
            "overnight bar after midnight stays in the prior 4:00 am session"
        );
        assert_eq!(b[2]["vwap"], 12.0);
        assert_eq!(b[3]["vwap"], 20.0, "VWAP resets cleanly at 4:00 am ET");

        let closes: Vec<Value> = (0..35)
            .map(|i| json!({"time": format!("2026-11-{:02}", (i % 28) + 1), "close": 10.0 + 0.5 * i as f64}))
            .collect();
        let mut d = json!({"intraday": false, "bars": closes});
        add_session_marks(&mut d);
        assert!(
            d.get("indicators").is_none(),
            "marks alone carry no indicators"
        );
        add_indicators(&mut d, &["ema9", "ema20", "ema200", "macd"]);
        let ind = &d["indicators"];
        assert!((ind["ema9"][8].as_f64().unwrap() - 12.0).abs() < 1e-11);
        assert!((ind["ema20"][19].as_f64().unwrap() - 14.75).abs() < 1e-11);
        assert!(ind["ema200"][34].is_null());
        assert!((ind["macd"][25].as_f64().unwrap() - 3.5).abs() < 1e-11);
        assert!((ind["macd_signal"][33].as_f64().unwrap() - 3.5).abs() < 1e-11);
        assert!((ind["macd_hist"][33].as_f64().unwrap() - 0.0).abs() < 1e-11);
    }

    #[test]
    fn indicators_are_sent_only_when_asked_and_only_the_groups_asked() {
        assert_eq!(wanted_indicators(None).unwrap(), Vec::<&str>::new());
        assert_eq!(wanted_indicators(Some("")).unwrap(), Vec::<&str>::new());
        assert_eq!(
            wanted_indicators(Some("ema20, macd,ema20")).unwrap(),
            ["ema20", "macd"]
        );
        assert!(wanted_indicators(Some("ema20,rsi")).is_err());

        let bars: Vec<Value> = (0..60)
            .map(|i| json!({"time": format!("d{i}"), "close": 10.0 + i as f64}))
            .collect();
        let base = json!({"intraday": false, "bars": bars});
        let mut none = base.clone();
        add_indicators(&mut none, &[]);
        assert!(none.get("indicators").is_none());
        let mut one = base.clone();
        add_indicators(&mut one, &["macd"]);
        let keys: Vec<&String> = one["indicators"].as_object().unwrap().keys().collect();
        assert_eq!(keys, ["macd", "macd_hist", "macd_signal"]);
        let mut empty = json!({"intraday": false, "bars": []});
        add_indicators(&mut empty, &["ema9"]);
        assert!(empty.get("indicators").is_none());
    }

    #[test]
    fn the_largest_chart_response_carries_no_indicator_arrays_by_default() {
        let bars: Vec<Value> = (0..20_000)
            .map(|i| json!({"utc": 1_700_000_000 + i * 60, "open": 10.0 + (i % 7) as f64 * 0.013, "high": 10.5, "low": 9.5, "close": 10.0 + (i % 11) as f64 * 0.017, "volume": 1000 + i}))
            .collect();
        let base = json!({"intraday": true, "bars": bars});
        let size = |ind: &[&str]| {
            let mut v = base.clone();
            add_session_marks(&mut v);
            add_indicators(&mut v, ind);
            v.to_string().len()
        };
        let default = size(&[]);
        let all = size(&["ema9", "ema20", "ema200", "macd"]);
        let mut plain = base.clone();
        add_session_marks(&mut plain);
        assert_eq!(default, plain.to_string().len());
        assert!(default < 3_500_000, "default response {default} bytes");
        assert!(all > default + 6 * 20_000 * 8, "all six arrays: {all}");
        let one = size(&["ema20"]);
        assert!(one > default && one < default + 20_000 * 40, "one: {one}");
        assert!(one - default < (all - default) / 3);
    }

    #[test]
    fn the_tape_is_ten_second_bars_of_the_prints_read_with_the_volume_between_readings() {
        let p = |s: i64, x: f64| (ny(9, 31, 0) + Duration::seconds(s), x);
        let prices = vec![p(1, 5.0), p(4, 5.4), p(8, 5.2), p(12, 5.5), p(21, 5.6)];
        let readings = vec![p(0, 1000.0), p(9, 1600.0), p(19, 2000.0), p(29, 2000.0)];
        let t = tape(&prices, &readings);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0]["open"], 5.0);
        assert_eq!(t[0]["high"], 5.4);
        assert_eq!(t[0]["low"], 5.0);
        assert_eq!(t[0]["close"], 5.2);
        assert_eq!(t[0]["volume"], 600.0);
        assert_eq!(t[1]["volume"], 400.0);
        assert_eq!(t[0]["sess"], "regular");
        assert!(t[1]["vwap"].as_f64().unwrap() > t[0]["vwap"].as_f64().unwrap());
        assert_eq!(t[2]["volume"], 0.0);
        assert!(tape(&[], &[]).is_empty());
    }

    #[test]
    fn a_halt_after_the_open_is_noted_and_luld_only_with_its_code() {
        let at = ny(9, 45, 0);
        assert!(
            note_after_open("halt", "HALT ABCD · reason code LUDP", at)
                .unwrap()
                .starts_with("LULD")
        );
        assert!(
            !note_after_open("halt", "HALT ABCD · reason code T1", at)
                .unwrap()
                .contains("LULD")
        );
        assert!(note_after_open("halt", "x", ny(9, 29, 0)).is_none());
        assert!(note_after_open("halt", "x", ny(16, 0, 0)).is_none());
        assert!(note_after_open("news", "x", at).is_none());
        assert!(
            note_after_open("up_5_in_5", "x", at)
                .unwrap()
                .contains("market")
        );
    }

    #[test]
    fn dollar_volume_live_spread_and_session_floors_work() {
        assert_eq!(dollar_volume(Some(5.0), Some(16_000.0)), Some(80_000.0));
        assert_eq!(dollar_volume(Some(0.0), Some(1000.0)), None);
        assert_eq!(dollar_volume(None, Some(1000.0)), None);

        let (usd, pct) = spread(Some(4.95), Some(5.05)).unwrap();
        assert!((usd - 0.10).abs() < 1e-9);
        assert!((pct - 2.0).abs() < 1e-9);
        assert!(spread(Some(5.10), Some(5.00)).is_none());
        assert!(spread(Some(0.0), Some(5.00)).is_none());
        assert!(spread(None, Some(5.00)).is_none());

        assert_eq!(short_usd(80_000.0), "$80k");
        assert_eq!(short_usd(1_500_000.0), "$1.5M");
        assert_eq!(short_usd(850.0), "$850");

        let floors = super::super::engine::Floors::default();
        let pre = ny(8, 0, 0);
        let reg = ny(10, 0, 0);
        let ok_pre = check_floors(Some(300_000.0), Some(4.0), &floors, pre);
        assert!(!ok_pre.below);
        assert_eq!(ok_pre.spread_limit_pct, 5.0);
        assert!(!ok_pre.regular_session);

        let wide_reg = check_floors(Some(300_000.0), Some(3.5), &floors, reg);
        assert!(wide_reg.below);
        assert_eq!(wide_reg.spread_limit_pct, 3.0);
        assert!(wide_reg.regular_session);
        assert_eq!(
            wide_reg.reason.as_deref(),
            Some("wide spread: 3.5% (limit 3%)")
        );

        // Liquid movers ($1M+ traded) with a moderate spread (<=5%) are not flagged below floor.
        let liquid = check_floors(Some(5_000_000.0), Some(3.5), &floors, reg);
        assert!(!liquid.below);

        let thin = check_floors(Some(80_000.0), Some(0.5), &floors, reg);
        assert!(thin.below);
        assert_eq!(thin.reason.as_deref(), Some("thin: $80k today"));

        let both = check_floors(Some(80_000.0), Some(5.5), &floors, pre);
        assert!(both.below);
        assert_eq!(both.reasons.len(), 2);
        assert!(both.reason.unwrap().contains("thin: $80k today"));

        assert!(!check_floors(None, None, &floors, reg).below);
    }

    #[test]
    fn add_pm_levels_gates_high_and_low_by_min_pct() {
        let t_pm1 = ny(8, 0, 0).timestamp();
        let t_pm2 = ny(9, 15, 0).timestamp();
        let t_reg = ny(9, 35, 0).timestamp();
        let mk = |vol| {
            json!({
                "intraday": true,
                "bars": [
                    {"utc": t_pm1, "open": 4.0, "high": 5.5, "low": 3.8, "close": 5.0, "volume": vol / 2.0},
                    {"utc": t_pm2, "open": 5.0, "high": 6.2, "low": 4.5, "close": 6.0, "volume": vol / 2.0},
                    {"utc": t_reg, "open": 6.0, "high": 9.9, "low": 5.9, "close": 9.0, "volume": 500_000.0},
                ]
            })
        };
        let mut low = mk(50_000.0);
        add_pm_levels(&mut low, Some(1_000_000.0), 10.0, None);
        assert_eq!(low["pm_levels"]["pm_volume"], 50_000.0);
        assert_eq!(low["pm_levels"]["pm_vol_pct"], 5.0);
        assert_eq!(low["pm_levels"]["valid"], false);
        assert!(low["pm_levels"]["high"].is_null());
        assert!(low["pm_levels"]["low"].is_null());

        let mut high = mk(150_000.0);
        add_pm_levels(&mut high, Some(1_000_000.0), 10.0, None);
        assert_eq!(high["pm_levels"]["pm_vol_pct"], 15.0);
        assert_eq!(high["pm_levels"]["valid"], true);
        assert_eq!(high["pm_levels"]["high"], 6.2);
        assert_eq!(high["pm_levels"]["low"], 3.8);

        let mut day = json!({"intraday": false, "bars": [{"utc": t_pm1, "high": 5.0, "low": 4.0, "volume": 200_000.0}]});
        add_pm_levels(&mut day, Some(1_000_000.0), 10.0, None);
        assert!(day.get("pm_levels").is_none());
    }

    #[test]
    fn fresh_names_every_new_kind_so_the_screen_picks_its_sound() {
        let row = |id: i64, kind: &str| store::AlertRow {
            id,
            at: "2026-12-07T14:00:00Z".into(),
            symbol: "ABCD".into(),
            kind: kind.into(),
            price: Some(5.0),
            detail: String::new(),
            snapshot: json!({}),
            screen_only: false,
        };
        let rows = vec![row(4, "up_5_in_5"), row(3, "new_high"), row(2, "up_5_in_5")];
        let f = fresh_since(&rows, &[], 1);
        assert_eq!(f["kinds"], json!(["new_high", "up_5_in_5"]));
        assert_eq!(fresh_since(&rows, &[], 4)["kinds"], json!([]));
    }

    #[test]
    fn news_lane_splits_fresh_older_and_none_with_counts() {
        let now = ny(10, 0, 0);
        let fresh_head = super::super::feed::LatestHeadline {
            link: None,
            headline: "Contract win".into(),
            source: "PR".into(),
            at: now - Duration::hours(2),
            id: "1".into(),
            screen_only: false,
        };
        let exact_24h = super::super::feed::LatestHeadline {
            link: None,
            headline: "Boundary".into(),
            source: "SEC".into(),
            at: now - Duration::hours(24),
            id: "2".into(),
            screen_only: false,
        };
        let older_head = super::super::feed::LatestHeadline {
            link: None,
            headline: "Last week".into(),
            source: "SEC".into(),
            at: now - Duration::hours(48),
            id: "3".into(),
            screen_only: false,
        };
        let not_checked = super::super::feed::News::NotChecked { why: "x".into() };
        let none_found = super::super::feed::News::NoneFound {
            source: "IBKR".into(),
            asked_at: now,
            screen_only: false,
        };

        let l_fresh = news_lane(&not_checked, Some(&fresh_head), now);
        assert_eq!(l_fresh["lane"], "fresh");
        assert_eq!(l_fresh["label"], "Fresh news");
        assert_eq!(l_fresh["hours"], 2.0);

        let l_bound = news_lane(&not_checked, Some(&exact_24h), now);
        assert_eq!(l_bound["lane"], "older");
        assert_eq!(l_bound["label"], "Older news");

        let l_older = news_lane(&not_checked, Some(&older_head), now);
        assert_eq!(l_older["lane"], "older");
        assert_eq!(l_older["hours"], 48.0);

        let l_none_unchecked = news_lane(&not_checked, None, now);
        assert_eq!(l_none_unchecked["lane"], "none");
        assert_eq!(l_none_unchecked["checked"], false);

        let l_none_checked = news_lane(&none_found, None, now);
        assert_eq!(l_none_checked["lane"], "none");
        assert_eq!(l_none_checked["checked"], true);

        let q_older = news_lane_from_headlines(
            &[json!({
                "at": (now - Duration::hours(30)).to_rfc3339(),
                "headline": "Yesterday",
                "source": "SEC"
            })],
            None,
            now,
        );
        assert_eq!(q_older["lane"], "older");

        let counts = news_lane_counts(&[
            json!({"news_lane": l_fresh}),
            json!({"news_lane": l_older}),
            json!({"news_lane": l_none_checked}),
        ]);
        assert_eq!(counts, json!({"all": 3, "fresh": 1, "older": 1, "none": 1}));
    }

    #[test]
    fn listing_badges_classify_exchange_country_corporate_actions_and_unknown() {
        let now = ny(10, 0, 0);
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        let unk = listing_badges(None, None, None);
        assert_eq!(unk["exchange"]["state"], "unknown");
        assert_eq!(unk["country"]["state"], "unknown");
        assert_eq!(unk["corporate_actions"]["state"], "unknown");

        assert_eq!(normalize_exchange(Some("Nasdaq")).0, "NASDAQ");
        assert_eq!(normalize_exchange(Some("NYSE")).2, Some(false));
        assert_eq!(normalize_exchange(Some("NYSE American")).0, "AMEX");
        assert_eq!(normalize_exchange(Some("NYSE Arca")).0, "OTHER");

        let pr = Print {
            symbol: "ABCD".into(),
            last: Some(5.0),
            bid: None,
            ask: None,
            prev_close: None,
            change_pct: None,
            volume: None,
            high: None,
            low: None,
            open: None,
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: None,
            realtime: None,
            exchange: Some("NASDAQ".into()),
            asset_sub_type: None,
            source: "Schwab",
            tape: crate::scanner::feed::Tape::Whole,
            read_at: now,
        };
        let fl = FloatRead {
            float: None,
            ceiling: None,
            stale: None,
            foreign: true,
            profile: Some(super::super::sec::Profile {
                name: "China Co".into(),
                exchange: Some("Nasdaq".into()),
                sic: None,
                sector: None,
                country: Some("CHINA".into()),
                business_code: Some("F4".into()),
                incorporation: None,
            }),
            corporate_actions: Some(super::super::sec::CorporateActions {
                reverse_split: Some(super::super::sec::ReverseSplitFact {
                    date: d("2026-11-20"),
                    confirmed: true,
                    form: "10-Q".into(),
                    detail: "Shares fell ~10:1".into(),
                    source: "SEC company facts",
                }),
                recent_ipo: Some(super::super::sec::RecentIpoFact {
                    filed: d("2026-11-01"),
                    form: "424B4".into(),
                    days_ago: 36,
                    source: "SEC submissions",
                }),
                delisting_notice: None,
                reit: false,
                spac: false,
            }),
            ipo: None,
            source: "SEC",
            short_interest: None,
            read_at: now,
        };
        let got = listing_badges(Some(&pr), Some(&fl), None);
        assert_eq!(got["exchange"]["group"], "NASDAQ");
        assert_eq!(got["exchange"]["indicative_halts"], true);
        assert_eq!(got["country"]["code"], "CN");
        assert_eq!(got["country"]["high_risk"], true);
        assert_eq!(got["corporate_actions"]["state"], "checked");
        let codes: Vec<&str> = got["corporate_actions"]["marks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["code"].as_str().unwrap())
            .collect();
        assert_eq!(codes, vec!["reverse_split", "recent_ipo"]);
    }

    #[test]
    fn velocity_counts_rolling_15s_and_60s_windows_across_kinds_and_sorts() {
        let rows = vec![
            al(8, "ABCD", "up_10_in_10", ny(9, 31, 11)),
            al(7, "ABCD", "up_5_in_5", ny(9, 31, 9)),
            al(6, "ABCD", "new_high", ny(9, 31, 7)),
            al(5, "ABCD", "news", ny(9, 31, 5)),
            al(4, "ABCD", "news", ny(9, 31, 3)),
            al(3, "ABCD", "halt", ny(9, 31, 1)),
            al(2, "ABCD", "ran_before", ny(9, 31, 0)),
            al(1, "ABCD", "news", ny(9, 30, 25)),
            al(9, "WXYZ", "new_high", ny(9, 32, 0)),
            al(10, "MNOP", "news", ny(9, 31, 50)),
            al(11, "MNOP", "new_high", ny(9, 31, 20)),
        ];
        let mut ordered = rows;
        ordered.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
        let mut out = bursts(&ordered, &|_| Some("X"));
        assert_eq!(out[0]["symbol"], "WXYZ");
        assert_eq!(out[0]["velocity"]["count_15s"], 1);
        assert_eq!(out[0]["velocity"]["count_60s"], 1);
        assert!(out[0]["velocity"]["words"].is_null());
        let abcd = out.iter().find(|r| r["id"] == 8).unwrap();
        assert_eq!(abcd["velocity"]["count_15s"], 7);
        assert_eq!(abcd["velocity"]["span_15s"], 11);
        assert_eq!(abcd["velocity"]["count_60s"], 8);
        assert_eq!(abcd["velocity"]["span_60s"], 46);
        assert_eq!(abcd["velocity"]["words"], "7 in 11s");
        let mnop = out.iter().find(|r| r["id"] == 10).unwrap();
        assert_eq!(mnop["velocity"]["count_15s"], 1);
        assert_eq!(mnop["velocity"]["count_60s"], 2);
        assert_eq!(mnop["velocity"]["words"], "2 in 30s");

        assert_eq!(sort_alerts(&mut out, "velocity").unwrap(), "velocity_15s");
        assert_eq!(out[0]["id"], 8);
        assert_eq!(
            sort_alerts(&mut out, "velocity_60s").unwrap(),
            "velocity_60s"
        );
        assert_eq!(out[0]["id"], 8);
        assert!(sort_alerts(&mut out, "bogus").is_err());
    }

    #[test]
    fn down_move_signal_requires_big_drop_and_climax_volume_and_marks_2m_break() {
        let now = ny(10, 15, 0);
        let m = |mins_ago: i64, o: f64, h: f64, l: f64, c: f64, v: f64| MinuteBar {
            at: now - Duration::minutes(mins_ago),
            open: o,
            high: h,
            low: l,
            close: c,
            volume: v,
        };
        let bars = vec![
            m(5, 6.0, 6.1, 5.8, 5.9, 10_000.0),
            m(4, 5.9, 5.95, 5.5, 5.6, 12_000.0),
            m(3, 5.6, 5.65, 5.1, 5.2, 14_000.0),
            m(2, 5.2, 5.25, 4.6, 4.7, 20_000.0),
            m(1, 4.7, 5.05, 4.4, 5.0, 40_000.0),
        ];

        let small = json!({"change_pct": -2.5, "atr_multiple": 4.0, "price": 5.0, "relvol": 5.0});
        assert!(down_move_signal(&small, &bars, &[], now).is_none());

        let quiet_drop = json!({"change_pct": -15.0, "price": 5.0, "relvol": 1.4});
        assert!(down_move_signal(&quiet_drop, &bars[..2], &[], now).is_none());

        let atr_break = json!({
            "change_pct": -6.5,
            "atr_multiple": 3.4,
            "price": 5.30,
            "day_low": 4.40,
            "relvol": 1.8,
            "news": {"state": "none_found"},
            "news_lane": {"lane": "none"},
        });
        let sig = down_move_signal(&atr_break, &bars, &[], now).unwrap();
        assert_eq!(sig["view_only"], true);
        assert_eq!(sig["trigger"], "atr_mult");
        assert_eq!(sig["climax_basis"], "bar_spike");
        assert_eq!(sig["turn"], "2m_break");
        assert_eq!(sig["two_min_high"], 5.25);
        assert_eq!(sig["no_fresh_news"], true);
        assert!(sig["off_lod_pct"].as_f64().unwrap() > 20.0);

        let flush = json!({
            "change_pct": -22.0,
            "price": 4.55,
            "day_low": 4.40,
            "relvol": 4.5,
            "news": {"state": "found"},
            "news_lane": {"lane": "fresh"},
        });
        let fsig = down_move_signal(&flush, &bars, &[], now).unwrap();
        assert_eq!(fsig["trigger"], "drop_pct");
        assert_eq!(fsig["climax_basis"], "relvol");
        assert_eq!(fsig["turn"], "flushing");
        assert_eq!(fsig["no_fresh_news"], false);
    }

    #[test]
    fn assign_themes_groups_by_sic_or_sector_and_ranks_leaders_above_laggards() {
        let mut rows = vec![
            json!({
                "symbol": "LAGG",
                "change_pct": 42.0,
                "relvol": 6.0,
                "dollar_volume": 1_200_000.0,
                "below_floor": true,
                "news": {"state": "none_found"},
                "news_lane": {"lane": "none"},
                "profile": {"sic": "2834", "sector": "Pharmaceutical Preparations"},
            }),
            json!({
                "symbol": "LEAD",
                "change_pct": 35.0,
                "relvol": 8.0,
                "dollar_volume": 45_000_000.0,
                "below_floor": false,
                "news": {"state": "found"},
                "news_lane": {"lane": "fresh"},
                "profile": {"sic": "2834", "sector": "Pharmaceutical Preparations"},
            }),
            json!({
                "symbol": "SOLO",
                "change_pct": 25.0,
                "relvol": 4.0,
                "dollar_volume": 10_000_000.0,
                "below_floor": false,
                "profile": {"sector": "AI Cloud Infrastructure"},
            }),
            json!({
                "symbol": "UNKN",
                "change_pct": 18.0,
                "relvol": 3.0,
                "dollar_volume": 5_000_000.0,
            }),
        ];
        let themes = assign_themes(&mut rows);
        assert_eq!(themes.len(), 2);
        assert_eq!(themes[0]["label"], "Pharmaceutical Preparations");
        assert_eq!(themes[0]["size"], 2);
        assert_eq!(themes[0]["leader_symbol"], "LEAD");
        assert_eq!(themes[0]["symbols"], json!(["LEAD", "LAGG"]));

        assert_eq!(rows[0]["theme"]["role"], "laggard");
        assert_eq!(rows[0]["theme"]["rank"], 2);
        assert_eq!(rows[0]["theme"]["leader_symbol"], "LEAD");
        assert_eq!(rows[1]["theme"]["role"], "leader");
        assert_eq!(rows[1]["theme"]["rank"], 1);
        assert_eq!(rows[2]["theme"]["role"], "solo");
        assert_eq!(rows[2]["theme"]["rank"], 1);
        assert_eq!(rows[3]["theme"]["state"], "unknown");
        assert_eq!(rows[3]["theme"]["label"], "unknown");
    }

    #[test]
    fn setup_signals_match_chart_indicators_and_detect_retest_held() {
        let now = ny(10, 45, 0);
        let empty = setup_signals(&[], Some(5.0), None, false, now);
        assert_eq!(empty["macd"]["state"], "unknown");
        assert_eq!(empty["vwap"]["state"], "unknown");
        assert_eq!(empty["retest"]["state"], "unknown");

        let mut up_bars = Vec::new();
        for i in 0..40 {
            let px = 5.0 + i as f64 * 0.05 + if i >= 30 { (i - 29) as f64 * 0.25 } else { 0.0 };
            up_bars.push(MinuteBar {
                at: now - Duration::minutes(40 - i),
                open: px - 0.05,
                high: px + 0.05,
                low: px - 0.05,
                close: px,
                volume: 10_000.0 + i as f64 * 100.0,
            });
        }
        let n = up_bars.len();
        up_bars[n - 2].low = 8.41;
        let closes2: Vec<f64> = up_bars.iter().map(|b| b.close).collect();
        let exp_m2 = strategies::chart_indicators::macd(&closes2, 12, 26, 9);
        let inputs2: Vec<_> = up_bars
            .iter()
            .map(|b| strategies::chart_indicators::VwapInput {
                session: calendar::scanner_day(b.at),
                high: b.high,
                low: b.low,
                close: b.close,
                volume: Some(b.volume),
            })
            .collect();
        let exp_v2 = strategies::chart_indicators::session_vwap(&inputs2);

        let sig = setup_signals(&up_bars, Some(9.50), Some(8.40), true, now);
        assert_eq!(sig["macd"]["state"], "green");
        assert!(
            (sig["macd"]["macd"].as_f64().unwrap() - exp_m2.macd.last().unwrap().unwrap()).abs()
                < 1e-12
        );
        assert!(
            (sig["macd"]["signal"].as_f64().unwrap() - exp_m2.signal.last().unwrap().unwrap())
                .abs()
                < 1e-12
        );
        assert_eq!(sig["vwap"]["state"], "above");
        assert!(
            (sig["vwap"]["vwap"].as_f64().unwrap() - exp_v2.last().unwrap().unwrap()).abs() < 1e-12
        );
        assert_eq!(sig["retest"]["state"], "held");
        assert_eq!(sig["retest"]["label"], "PMH HELD");
        assert_eq!(sig["retest"]["kind"], "pm_high");

        let mut down_bars = Vec::new();
        for i in 0..40 {
            let px = 10.0 - i as f64 * 0.05 - if i >= 30 { (i - 29) as f64 * 0.25 } else { 0.0 };
            down_bars.push(MinuteBar {
                at: now - Duration::minutes(40 - i),
                open: px + 0.05,
                high: px + 0.05,
                low: px - 0.05,
                close: px,
                volume: 10_000.0,
            });
        }
        let dsig = setup_signals(&down_bars, Some(5.8), None, false, now);
        assert_eq!(dsig["macd"]["state"], "red");
        assert_eq!(dsig["vwap"]["state"], "below");
        assert_eq!(dsig["retest"]["held"], false);

        let vbars = vec![
            MinuteBar {
                at: now - Duration::minutes(4),
                open: 4.9,
                high: 5.1,
                low: 4.9,
                close: 5.0,
                volume: 10_000.0,
            },
            MinuteBar {
                at: now - Duration::minutes(3),
                open: 5.0,
                high: 5.5,
                low: 5.0,
                close: 5.4,
                volume: 20_000.0,
            },
            MinuteBar {
                at: now - Duration::minutes(2),
                open: 5.4,
                high: 5.45,
                low: 5.18,
                close: 5.30,
                volume: 10_000.0,
            },
            MinuteBar {
                at: now - Duration::minutes(1),
                open: 5.30,
                high: 5.50,
                low: 5.25,
                close: 5.45,
                volume: 15_000.0,
            },
        ];
        let vsig = setup_signals(&vbars, Some(5.50), None, false, now);
        assert_eq!(vsig["retest"]["held"], true);
        assert_eq!(vsig["retest"]["label"], "VWAP HELD");

        let zbars = vec![
            MinuteBar {
                at: now - Duration::minutes(3),
                open: 5.0,
                high: 5.1,
                low: 5.0,
                close: 5.05,
                volume: 0.0,
            },
            MinuteBar {
                at: now - Duration::minutes(2),
                open: 5.05,
                high: 5.1,
                low: 5.0,
                close: 5.05,
                volume: 0.0,
            },
            MinuteBar {
                at: now - Duration::minutes(1),
                open: 5.05,
                high: 5.15,
                low: 5.0,
                close: 5.1,
                volume: 0.0,
            },
        ];
        let zsig = setup_signals(&zbars, Some(5.12), None, false, now);
        assert_eq!(zsig["vwap"]["state"], "unknown");
        assert_eq!(zsig["retest"]["state"], "unknown");
        assert_eq!(zsig["retest"]["held"], false);
        assert!(zsig["retest"]["level"].is_null());
    }

    #[test]
    fn ipo_card_shows_details_unknowns_or_none_for_seasoned_issuers() {
        let now = ny(10, 0, 0);
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();

        let unread = ipo_card(None, Some(8.0), Some(7.5)).unwrap();
        assert_eq!(unread["state"], "unknown");
        assert_eq!(unread["ipo_date"], "unknown");
        assert_eq!(unread["offer_price"], "unknown");
        assert_eq!(unread["underwriter"], "unknown");

        let seasoned = FloatRead {
            float: None,
            ceiling: None,
            stale: None,
            foreign: false,
            profile: None,
            corporate_actions: Some(super::super::sec::CorporateActions::default()),
            ipo: None,
            source: "SEC",
            short_interest: None,
            read_at: now,
        };
        assert!(ipo_card(Some(&seasoned), Some(8.0), None).is_none());

        let partial = FloatRead {
            corporate_actions: Some(super::super::sec::CorporateActions {
                recent_ipo: Some(super::super::sec::RecentIpoFact {
                    filed: d("2026-11-25"),
                    form: "S-1".into(),
                    days_ago: 12,
                    source: "SEC submissions",
                }),
                ..Default::default()
            }),
            ipo: None,
            ..seasoned.clone()
        };
        let pcard = ipo_card(Some(&partial), Some(8.0), None).unwrap();
        assert_eq!(pcard["state"], "recent_ipo");
        assert_eq!(pcard["ipo_date"], "2026-11-25");
        assert_eq!(pcard["offer_price"], "unknown");
        assert_eq!(pcard["underwriter"], "unknown");

        let full = FloatRead {
            ipo: Some(super::super::sec::IpoDetails {
                ipo_date: d("2026-11-20"),
                form: "424B4".into(),
                days_ago: 17,
                offer_price: Some(5.0),
                offer_shares: Some(4_000_000.0),
                underwriter: Some("Maxim Group LLC".into()),
                filing_url: Some("https://www.sec.gov/Archives/edgar/data/1/2/d.htm".into()),
                source: "SEC prospectus",
            }),
            ..partial
        };
        let fcard = ipo_card(Some(&full), Some(7.5), Some(6.0)).unwrap();
        assert_eq!(fcard["offer_price"], 5.0);
        assert_eq!(fcard["underwriter"], "Maxim Group LLC");
        assert_eq!(fcard["vs_offer_pct"], 50.0);
        assert_eq!(fcard["open_vs_offer_pct"], 20.0);
    }

    #[test]
    fn caution_marks_flag_china_hk_fade_history_and_broker_restrictions_with_explicit_unknowns() {
        let now = ny(10, 0, 0);
        let l_unk = listing_badges(None, None, None);
        let c_unk = caution_marks(&l_unk, None, None, None);
        assert_eq!(c_unk["china_hk"]["state"], "unknown");
        assert_eq!(c_unk["fades_after_hours"]["state"], "unknown");
        assert_eq!(c_unk["buy_blocked"]["state"], "unknown");
        assert_eq!(c_unk["no_overnight"]["state"], "unknown");

        fn mk_float(
            country: Option<&str>,
            bcode: Option<&str>,
            incorp: Option<&str>,
            now: DateTime<Utc>,
        ) -> FloatRead {
            FloatRead {
                float: None,
                ceiling: None,
                stale: None,
                foreign: true,
                profile: Some(super::super::sec::Profile {
                    name: "Dragon".into(),
                    exchange: Some("Nasdaq".into()),
                    sic: None,
                    sector: None,
                    country: country.map(str::to_string),
                    business_code: bcode.map(str::to_string),
                    incorporation: incorp.map(str::to_string),
                }),
                corporate_actions: None,
                ipo: None,
                source: "SEC",
                short_interest: None,
                read_at: now,
            }
        }
        let f_cn = mk_float(None, Some("F4"), None, now);
        let l_cn = listing_badges(None, Some(&f_cn), None);
        let hits = vec![
            store::PriorHitDay {
                symbol: "ONE".into(),
                day: "2026-12-03".into(),
                peak_price: 10.0,
                max_change_pct: Some(50.0),
            },
            store::PriorHitDay {
                symbol: "TWO".into(),
                day: "2026-12-01".into(),
                peak_price: 10.0,
                max_change_pct: Some(45.0),
            },
            store::PriorHitDay {
                symbol: "TWO".into(),
                day: "2026-12-03".into(),
                peak_price: 10.0,
                max_change_pct: Some(50.0),
            },
            store::PriorHitDay {
                symbol: "DRGN".into(),
                day: "2026-11-24".into(),
                peak_price: 12.0,
                max_change_pct: Some(60.0),
            },
            store::PriorHitDay {
                symbol: "DRGN".into(),
                day: "2026-12-01".into(),
                peak_price: 11.0,
                max_change_pct: Some(45.0),
            },
            store::PriorHitDay {
                symbol: "DRGN".into(),
                day: "2026-12-03".into(),
                peak_price: 10.0,
                max_change_pct: Some(50.0),
            },
            store::PriorHitDay {
                symbol: "HOLD".into(),
                day: "2026-11-24".into(),
                peak_price: 5.0,
                max_change_pct: Some(35.0),
            },
            store::PriorHitDay {
                symbol: "HOLD".into(),
                day: "2026-12-01".into(),
                peak_price: 5.0,
                max_change_pct: Some(38.0),
            },
            store::PriorHitDay {
                symbol: "HOLD".into(),
                day: "2026-12-03".into(),
                peak_price: 5.0,
                max_change_pct: Some(40.0),
            },
        ];
        let bars = [
            store::ScannerBar {
                symbol: "ONE".into(),
                day: "2026-12-03".into(),
                at: ny(17, 0, 0) - Duration::days(4),
                open: 7.5,
                high: 7.6,
                low: 7.4,
                close: 7.5,
                volume: 10_000.0,
            },
            store::ScannerBar {
                symbol: "TWO".into(),
                day: "2026-12-01".into(),
                at: ny(17, 0, 0) - Duration::days(6),
                open: 8.0,
                high: 8.1,
                low: 7.8,
                close: 7.9,
                volume: 10_000.0,
            },
            store::ScannerBar {
                symbol: "TWO".into(),
                day: "2026-12-03".into(),
                at: ny(17, 0, 0) - Duration::days(4),
                open: 8.0,
                high: 8.1,
                low: 7.8,
                close: 8.0,
                volume: 10_000.0,
            },
            store::ScannerBar {
                symbol: "DRGN".into(),
                day: "2026-11-24".into(),
                at: ny(17, 0, 0) - Duration::days(13),
                open: 9.2,
                high: 9.3,
                low: 8.9,
                close: 9.0,
                volume: 10_000.0,
            },
            store::ScannerBar {
                symbol: "DRGN".into(),
                day: "2026-12-01".into(),
                at: ny(17, 0, 0) - Duration::days(6),
                open: 8.9,
                high: 9.0,
                low: 8.7,
                close: 8.8,
                volume: 10_000.0,
            },
            store::ScannerBar {
                symbol: "DRGN".into(),
                day: "2026-12-03".into(),
                at: ny(17, 0, 0) - Duration::days(4),
                open: 8.2,
                high: 8.3,
                low: 7.9,
                close: 8.0,
                volume: 10_000.0,
            },
        ];
        let mut ohlc = BTreeMap::new();
        for next_day in ["2026-11-25", "2026-12-02", "2026-12-04"] {
            ohlc.insert(
                ("HOLD".into(), next_day.into()),
                store::DailyOhlc {
                    open: 5.2,
                    high: 5.5,
                    low: 4.9,
                    close: 5.1,
                },
            );
        }
        let mut marks = DayMarks::default();
        bars.iter().for_each(|b| marks.add(b));
        let fades = compute_fade_map(&hits, &marks, &ohlc);
        let inst = InstrumentStatus {
            buy_blocked: Some(true),
            liquidate_only: Some(true),
            overnight_tradable: Some(false),
            reason: Some("Close only".into()),
            source: "Webull",
            read_at: now,
        };
        assert_eq!(c_unk["fades_after_hours"]["why"], "not enough history (0)");

        let c_one = caution_marks(&l_unk, None, fades.get("ONE"), None);
        assert_eq!(c_one["fades_after_hours"]["state"], "unknown");
        assert_eq!(c_one["fades_after_hours"]["flagged"], false);
        assert_eq!(c_one["fades_after_hours"]["faded_days"], 1);
        assert_eq!(c_one["fades_after_hours"]["total_days"], 1);
        assert_eq!(c_one["fades_after_hours"]["why"], "not enough history (1)");

        let c_two = caution_marks(&l_unk, None, fades.get("TWO"), None);
        assert_eq!(c_two["fades_after_hours"]["state"], "unknown");
        assert_eq!(c_two["fades_after_hours"]["flagged"], false);
        assert_eq!(c_two["fades_after_hours"]["faded_days"], 2);
        assert_eq!(c_two["fades_after_hours"]["total_days"], 2);
        assert_eq!(c_two["fades_after_hours"]["why"], "not enough history (2)");

        let c_cn = caution_marks(&l_cn, Some(&f_cn), fades.get("DRGN"), Some(&inst));
        assert_eq!(c_cn["china_hk"]["flagged"], true);
        assert_eq!(c_cn["china_hk"]["code"], "CN");
        assert_eq!(c_cn["fades_after_hours"]["state"], "flagged");
        assert_eq!(c_cn["fades_after_hours"]["flagged"], true);
        assert_eq!(c_cn["fades_after_hours"]["faded_days"], 3);
        assert_eq!(c_cn["fades_after_hours"]["total_days"], 3);
        assert_eq!(c_cn["fades_after_hours"]["worst_fade_pct"], -25.0);
        assert_eq!(c_cn["buy_blocked"]["flagged"], true);
        assert_eq!(c_cn["no_overnight"]["flagged"], true);

        let f_addr_only = mk_float(Some("US"), Some("NY"), None, now);
        let l_addr_only = listing_badges(None, Some(&f_addr_only), None);
        let c_addr_only = caution_marks(&l_addr_only, Some(&f_addr_only), None, None);
        assert_eq!(c_addr_only["china_hk"]["state"], "unknown");
        assert_eq!(c_addr_only["china_hk"]["flagged"], false);

        let f_incorp_only = mk_float(None, None, Some("Cayman Islands"), now);
        let l_incorp_only = listing_badges(None, Some(&f_incorp_only), None);
        let c_incorp_only = caution_marks(&l_incorp_only, Some(&f_incorp_only), None, None);
        assert_eq!(c_incorp_only["china_hk"]["state"], "unknown");
        assert_eq!(c_incorp_only["china_hk"]["flagged"], false);

        let f_neither = mk_float(None, None, None, now);
        let l_neither = listing_badges(None, Some(&f_neither), None);
        let c_neither = caution_marks(&l_neither, Some(&f_neither), None, None);
        assert_eq!(c_neither["china_hk"]["state"], "unknown");
        assert_eq!(c_neither["china_hk"]["flagged"], false);

        let f_hk_incorp = mk_float(Some("US"), Some("NY"), Some("K3"), now);
        let l_hk_incorp = listing_badges(None, Some(&f_hk_incorp), None);
        let c_hk_incorp = caution_marks(&l_hk_incorp, Some(&f_hk_incorp), None, None);
        assert_eq!(c_hk_incorp["china_hk"]["state"], "caution");
        assert_eq!(c_hk_incorp["china_hk"]["flagged"], true);
        assert_eq!(c_hk_incorp["china_hk"]["code"], "HK");

        let f_hk_addr = mk_float(Some("HONG KONG"), Some("K3"), None, now);
        let l_hk_addr = listing_badges(None, Some(&f_hk_addr), None);
        let c_hk_addr = caution_marks(&l_hk_addr, Some(&f_hk_addr), None, None);
        assert_eq!(c_hk_addr["china_hk"]["state"], "caution");
        assert_eq!(c_hk_addr["china_hk"]["flagged"], true);
        assert_eq!(c_hk_addr["china_hk"]["code"], "HK");

        let f_both_us = mk_float(Some("US"), Some("NY"), Some("Delaware"), now);
        let l_both_us = listing_badges(None, Some(&f_both_us), None);
        let c_both_us = caution_marks(&l_both_us, Some(&f_both_us), None, None);
        assert_eq!(c_both_us["china_hk"]["state"], "clear");
        assert_eq!(c_both_us["china_hk"]["flagged"], false);
        assert_eq!(c_both_us["china_hk"]["code"], "US");

        let f_both_foreign = mk_float(Some("SINGAPORE"), Some("U0"), Some("Cayman Islands"), now);
        let l_both_foreign = listing_badges(None, Some(&f_both_foreign), None);
        let c_both_foreign = caution_marks(&l_both_foreign, Some(&f_both_foreign), None, None);
        assert_eq!(c_both_foreign["china_hk"]["state"], "clear");
        assert_eq!(c_both_foreign["china_hk"]["flagged"], false);
        assert_eq!(c_both_foreign["china_hk"]["code"], "SG");

        let c_hold = caution_marks(&l_unk, None, fades.get("HOLD"), None);
        assert_eq!(c_hold["fades_after_hours"]["state"], "clear");
        assert_eq!(c_hold["fades_after_hours"]["flagged"], false);
    }

    #[test]
    fn a_headline_is_sorted_into_its_kind_with_the_traps_kept_out() {
        let cases = [
            (
                "ABCD Announces Pricing of $5 Million Registered Direct Offering",
                "OFFERING",
            ),
            ("ABCD files S-1", "OFFERING"),
            ("ABCD 424B5 prospectus", "OFFERING"),
            ("ABCD F-3/A", "OFFERING"),
            ("ABCD enters merger agreement with XYZ", "MERGER"),
            ("XYZ to acquire ABCD for $2 per share", "MERGER"),
            ("ABCD receives FDA clearance", "FDA"),
            ("ABCD reports positive Phase 2 topline data", "FDA"),
            ("ABCD reports third quarter results", "EARNINGS"),
            (
                "AAPL 8-K: Item 2.02, results of operations (earnings)",
                "EARNINGS",
            ),
            ("ABCD beats EPS estimates", "EARNINGS"),
            ("ABCD awarded $12M Navy contract", "CONTRACT"),
            ("ABCD signs supply agreement", "CONTRACT"),
            ("ABCD takes next steps on treatment", "OTHER"),
            ("ABCD gets shareholder approval for name change", "OTHER"),
            ("ABCD expands its product offering", "OTHER"),
            (
                "ABCD Announces Proposed Offering of Common Stock",
                "OFFERING",
            ),
            ("ABCD Prices Offering", "OFFERING"),
            ("ABCD announces offering of common stock", "OFFERING"),
            ("ABCD announces pricing of offering", "OFFERING"),
            ("HALT ABCD · reason code T1", "OTHER"),
        ];
        for (h, want) in cases {
            assert_eq!(catalyst_kind(h), want, "{h}");
            assert!(CATALYST_KINDS.contains(&want));
        }
    }

    #[test]
    fn the_catalyst_is_the_news_pillar_s_headline_with_its_link_only_when_it_is_a_web_address() {
        let at = ny(9, 0, 0);
        let latest = |link: &str| super::super::feed::LatestHeadline {
            link: Some(link.into()),
            headline: "ABCD wins contract".into(),
            source: "Alpaca".into(),
            at,
            id: "7".into(),
            screen_only: false,
        };
        let news = json!({"state": "found", "headline": "ABCD wins contract", "source": "Alpaca", "at": at, "id": "7", "screen_only": false});
        let c = catalyst(&news, Some(&latest("https://example.com/a")));
        assert_eq!(c["kind"], "CONTRACT");
        assert_eq!(c["link"], "https://example.com/a");
        assert_eq!(
            catalyst(&news, Some(&latest("javascript:alert(1)")))["link"],
            Value::Null
        );
        assert_eq!(
            catalyst(&json!({"state": "none_found"}), None)["kind"],
            "none"
        );
        assert_eq!(
            catalyst(&json!({"state": "not_checked", "why": "w"}), None)["state"],
            "unknown"
        );
    }

    #[test]
    fn setup_pct_is_twenty_a_pillar_with_part_for_relative_volume_and_none_for_unknown() {
        let row = |relvol: Value, rv_check: &str, news: &str| {
            json!({
                "relvol": relvol,
                "news": {"state": news},
                "score": {"checks": [["up", "pass"], ["rel_vol", rv_check], ["news", "pass"], ["price", "pass"], ["float", "unknown"]]},
            })
        };
        assert_eq!(
            setup_pct(&row(json!(6.0), "pass", "found"), 5.0)["pct"],
            80.0
        );
        assert_eq!(
            setup_pct(&row(json!(2.5), "fail", "found"), 5.0)["pct"],
            70.0
        );
        assert_eq!(
            setup_pct(&row(json!(2.5), "unknown", "found"), 5.0)["pct"],
            60.0
        );
        assert_eq!(
            setup_pct(&row(json!(2.5), "fail", "none_found"), 5.0)["pct"],
            50.0
        );
        assert_eq!(
            setup_pct(&row(json!(2.5), "fail", "not_checked"), 5.0)["pct"],
            50.0
        );
        assert!(
            setup_pct(&row(json!(6.0), "pass", "found"), 5.0)["how"]
                .as_str()
                .unwrap()
                .contains("rel_vol 20")
        );
    }

    #[test]
    fn outside_the_pillars_and_drop_reasons_say_what_the_row_shows() {
        let live = json!({
            "symbol": "BIGG", "price": 42.0, "change_pct": 18.0, "news": {"state": "found"},
            "dead": false, "print_stale": false, "below_floor": false,
            "listing": {"country": {"code": "US"}},
        });
        assert!(outside_pillars(&live, 20.0));
        let mut no_news = live.clone();
        no_news["news"]["state"] = json!("none_found");
        assert!(!outside_pillars(&no_news, 20.0));
        let mut thin = live.clone();
        thin["below_floor"] = json!(true);
        assert!(!outside_pillars(&thin, 20.0));
        let gone = json!({
            "symbol": "CHNA", "price": 0.8, "change_pct": 40.0, "print_stale": true,
            "floor_reasons": ["thin: $120K today", "wide spread: 3.0% (limit 2%)"],
            "reverse_split": {"check": true},
            "collapsed": {"flagged": true},
            "listing": {"country": {"code": "CN"}},
        });
        let hidden = vec!["CN".to_string()];
        assert_eq!(
            drop_reasons(&gone, 2.0, 20.0, &hidden),
            vec![
                "stale",
                "thin",
                "spread",
                "under $1",
                "possible reverse split",
                "outside price",
                "crash bounce",
                "country hidden"
            ]
        );
        assert!(country_hidden(&gone, &hidden));
        assert!(!country_hidden(&live, &hidden));
    }

    #[test]
    fn more_countries_have_their_two_letter_code() {
        assert_eq!(country_code("Greece"), Some("GR"));
        assert_eq!(country_code("KOREA, REPUBLIC OF"), Some("KR"));
        assert_eq!(country_code("Virgin Islands, British"), Some("VG"));
        assert_eq!(country_code("Israel"), Some("IL"));
        assert_eq!(country_code("Ontario, Canada"), Some("CA"));
        assert_eq!(country_code("BRITISH COLUMBIA, CANADA"), Some("CA"));
        assert_eq!(country_code("Hong Kong, China"), Some("HK"));
        assert_eq!(country_code("Taiwan, Province of China"), Some("TW"));
        assert_eq!(country_code("Somewhere, CA"), None);
        assert_eq!(country_code("Atlantis, Nowhere"), None);
    }
}
