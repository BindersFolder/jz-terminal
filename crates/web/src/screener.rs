use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Answer, ApiError, App, Inner};
use alerts::Messenger;
use engine::{OrderPort, calendar};

pub const CODES: &str = include_str!("scanner_codes.txt");

pub fn has_code(kind: &str, code: &str) -> bool {
    CODES.lines().any(|l| l == format!("{kind} {code}"))
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub instrument: String,
    pub location: String,
    pub scan_code: String,
    pub used: Vec<(String, String, String)>,
    pub dropped: Vec<(String, String)>,
}

fn number(s: &str) -> Option<f64> {
    let t = s
        .trim()
        .trim_start_matches('$')
        .trim_end_matches('%')
        .replace(',', "")
        .to_ascii_lowercase();
    let (n, m) = if let Some(x) = t.strip_suffix('b') {
        (x.to_string(), 1e9)
    } else if let Some(x) = t.strip_suffix('m') {
        (x.to_string(), 1e6)
    } else if let Some(x) = t.strip_suffix('k') {
        (x.to_string(), 1e3)
    } else {
        (t, 1.0)
    };
    n.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v * m)
}

fn fmt(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v}")
    }
}

fn set(p: &mut Plan, words: &str, code: &str, value: f64) {
    if has_code("filter", code) {
        p.used.retain(|u| u.1 != code);
        p.used.push((words.into(), code.into(), fmt(value)));
    } else {
        p.dropped.push((
            words.into(),
            format!("the Gateway lists no {code} filter for this account"),
        ));
    }
}

fn between(s: &str) -> String {
    let w: Vec<&str> = s.split_whitespace().collect();
    let mut out: Vec<String> = vec![];
    let mut i = 0;
    while i < w.len() {
        if w[i] == "between"
            && i + 3 < w.len()
            && w[i + 2] == "and"
            && number(w[i + 1]).is_some()
            && number(w[i + 3].trim_end_matches([',', ';'])).is_some()
        {
            let what = out.last().cloned().unwrap_or_else(|| "price".into());
            out.push(format!("over {}, {what} under {}", w[i + 1], w[i + 3]));
            i += 4;
            continue;
        }
        out.push(w[i].to_string());
        i += 1;
    }
    out.join(" ")
}

fn understood_alone(part: &str) -> bool {
    const KNOWN: &[&str] = &[
        "gainer",
        "gainers",
        "loser",
        "losers",
        "high",
        "highs",
        "low",
        "lows",
        "volume",
        "spike",
        "spikes",
        "hot",
        "dividend",
        "dividends",
        "opening",
        "gain",
        "active",
        "most",
        "top",
        "new",
        "52-week",
        "etf",
        "etfs",
        "fund",
        "funds",
        "stock",
        "stocks",
        "shares",
        "us",
        "major",
    ];
    part.split_whitespace().all(|w| KNOWN.contains(&w))
}

pub fn plan(rule: &str) -> Plan {
    let lower = between(&rule.to_ascii_lowercase());
    let tokens: Vec<String> = lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '/')
        .map(str::to_string)
        .collect();
    let mut p = Plan {
        instrument: "STK".into(),
        location: "STK.US.MAJOR".into(),
        scan_code: "MOST_ACTIVE".into(),
        ..Default::default()
    };
    if tokens
        .iter()
        .any(|t| ["etf", "etfs", "fund", "funds"].contains(&t.as_str()))
    {
        p.instrument = "ETF.EQ.US".into();
        p.location = "ETF.EQ.US.MAJOR".into();
    }
    for (words, code) in [
        ("gainer", "TOP_PERC_GAIN"),
        ("loser", "TOP_PERC_LOSE"),
        ("52-week high", "HIGH_VS_52W_HL"),
        ("new high", "HIGH_VS_52W_HL"),
        ("52-week low", "LOW_VS_52W_HL"),
        ("new low", "LOW_VS_52W_HL"),
        ("hot by volume", "HOT_BY_VOLUME"),
        ("volume spike", "HOT_BY_VOLUME"),
        ("high dividend", "HIGH_DIVIDEND_YIELD_IB"),
        ("opening gain", "TOP_OPEN_PERC_GAIN"),
    ] {
        if lower.contains(words) {
            p.scan_code = code.into();
            break;
        }
    }
    let parts: Vec<String> = lower
        .replace(" and ", ",")
        .replace(';', ",")
        .split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    let mut price_set = false;
    let mut vol_set = false;
    for part in &parts {
        let w: Vec<&str> = part.split_whitespace().collect();
        let val = w.iter().rev().find_map(|x| number(x));
        let over = ["over", "above", ">", "more", "at least", "min"]
            .iter()
            .any(|k| part.contains(k));
        let under = ["under", "below", "<", "less", "at most", "max"]
            .iter()
            .any(|k| part.contains(k));
        let Some(v) = val else {
            if ["rsi", "beta", "moving average", "day average", "sma"]
                .iter()
                .any(|k| part.contains(k))
            {
                p.dropped.push((
                    part.clone(),
                    "no number, and the Gateway lists no such filter for stocks".into(),
                ));
            } else if !understood_alone(part) {
                p.dropped
                    .push((part.clone(), "not understood; no filter used for it".into()));
            }
            continue;
        };
        if part.contains("market cap") || part.contains("cap ") {
            set(
                &mut p,
                part,
                if under {
                    "marketCapBelow1e6"
                } else {
                    "marketCapAbove1e6"
                },
                v / 1e6,
            );
        } else if part.contains("volume") {
            if part.contains("dollar") || part.contains("$") {
                set(&mut p, part, "avgUsdVolumeAbove", v);
            } else {
                set(
                    &mut p,
                    part,
                    if under {
                        "avgVolumeBelow"
                    } else {
                        "avgVolumeAbove"
                    },
                    v,
                );
            }
            vol_set = true;
        } else if part.contains("dividend") || part.contains("yield") {
            set(
                &mut p,
                part,
                if under {
                    "dividendYieldFrdBelow"
                } else {
                    "dividendYieldFrdAbove"
                },
                v,
            );
        } else if part.contains("p/e")
            || part.contains("pe ")
            || part.starts_with("pe")
            || part.contains("earnings ratio")
        {
            set(
                &mut p,
                part,
                if under { "maxPeRatio" } else { "minPeRatio" },
                v,
            );
        } else if part.contains("rsi") {
            p.dropped.push((
                part.clone(),
                "the Gateway lists no RSI filter for stocks (only etfRSIAbove/Below for funds)"
                    .into(),
            ));
        } else if part.contains("beta") {
            p.dropped.push((
                part.clone(),
                "the Gateway lists no beta filter for stocks".into(),
            ));
        } else if part.contains("average") || part.contains("sma") {
            p.dropped.push((
                part.clone(),
                "the Gateway has no price-against-its-average filter (it lists only EMA levels)"
                    .into(),
            ));
        } else if part.contains("up ") || part.contains("gain") || (part.contains("change") && over)
        {
            set(&mut p, part, "changePercAbove", v);
        } else if part.contains("down ")
            || part.contains("lose")
            || (part.contains("change") && under)
        {
            set(&mut p, part, "changePercBelow", -v.abs());
        } else if part.contains("price") || part.contains("$") || over || under {
            set(
                &mut p,
                part,
                if under { "priceBelow" } else { "priceAbove" },
                v,
            );
            if !under {
                price_set = true;
            }
        } else {
            p.dropped
                .push((part.clone(), "not understood; no filter used for it".into()));
        }
    }
    if !price_set && !p.used.iter().any(|u| u.1 == "priceAbove") {
        p.used.push((
            "the floor: price over $5".into(),
            "priceAbove".into(),
            "5".into(),
        ));
    }
    if !vol_set {
        p.used.push((
            "the floor: average volume over 500,000".into(),
            "avgVolumeAbove".into(),
            "500000".into(),
        ));
    }
    p
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) async fn screen(&self, rule: &str, rows: i32) -> Result<Value, String> {
        if calendar::gateway_quiet(self.host.now()) {
            return Err("not now: the Gateway's quiet window (8:20 to 9:35 am New York) around the pre-open run and the open; try after 9:35".into());
        }
        let p = plan(rule);
        let ask = broker::ScanAsk {
            instrument: p.instrument.clone(),
            location: p.location.clone(),
            scan_code: p.scan_code.clone(),
            filters: p.used.iter().map(|u| (u.1.clone(), u.2.clone())).collect(),
            rows: rows.clamp(1, 50),
        };
        let found = self
            .read("market scanner", self.host.engine.market_scan(ask))
            .await?;
        let checklist = self.host.engine.exclusions().map(|x| x.0).ok();
        let held = self.held_rows();
        let mut rows_out = vec![];
        let mut excluded = vec![];
        for r in found {
            let sym = r.symbol.to_ascii_uppercase();
            if let Some(item) = checklist.as_ref().and_then(|x| x.blocking(&sym)) {
                excluded.push(
                    json!({"symbol": sym, "name": news::clean_text(&r.name), "line": item.name}),
                );
                continue;
            }
            let mut row = json!({"rank": r.rank, "symbol": sym, "type": r.sec_type, "exchange": r.exchange, "name": news::clean_text(&r.name)});
            let at = held.holding_of(&sym);
            if !at.is_empty() {
                row["held"] = json!(at);
            }
            rows_out.push(row);
        }
        Ok(json!({
            "rule": news::clean_text(rule),
            "scan_code": p.scan_code, "instrument": p.instrument, "location": p.location,
            "used": p.used.iter().map(|u| json!({"words": u.0, "code": u.1, "value": u.2})).collect::<Vec<_>>(),
            "dropped": p.dropped.iter().map(|d| json!({"words": d.0, "why": d.1})).collect::<Vec<_>>(),
            "rows": rows_out,
            "excluded_by_checklist": excluded,
            "checklist": if checklist.is_some() { "the Limits page's exclusion checklist" } else { "the checklist could not be read: nothing was checked" },
            "src": format!("IBKR market scanner ({}, {}), read now; filter codes checked against the Gateway's own list (crates/web/src/scanner_codes.txt, read 2026-11-27)", p.scan_code, p.location),
        }))
    }
}

#[derive(Deserialize)]
pub struct ScreenQ {
    rule: String,
    #[serde(default)]
    rows: Option<i32>,
}

pub async fn screen<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ScreenQ>,
) -> Answer {
    app.require(&headers)?;
    if q.rule.trim().is_empty() || q.rule.chars().count() > 300 {
        return Err(ApiError::bad("a rule: 1 to 300 characters"));
    }
    Ok(Json(
        app.screen(&q.rule, q.rows.unwrap_or(25))
            .await
            .map_err(ApiError::bad)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_become_the_gateways_own_filters() {
        let p =
            plan("top gainers, price under $50, market cap over 2B, volume over 1m, P/E under 30");
        assert_eq!(p.scan_code, "TOP_PERC_GAIN");
        let has = |c: &str, v: &str| p.used.iter().any(|u| u.1 == c && u.2 == v);
        assert!(has("priceBelow", "50"), "{p:?}");
        assert!(has("marketCapAbove1e6", "2000"), "{p:?}");
        assert!(has("avgVolumeAbove", "1000000"), "{p:?}");
        assert!(has("maxPeRatio", "30"), "{p:?}");
        assert!(has("priceAbove", "5"), "the price floor stays: {p:?}");
    }

    #[test]
    fn between_fundamentals_and_unknown_words_are_said() {
        let p = plan("price between 10 and 50, profitable, fundamentals strong");
        let has = |c: &str, v: &str| p.used.iter().any(|u| u.1 == c && u.2 == v);
        assert!(has("priceAbove", "10") && has("priceBelow", "50"), "{p:?}");
        assert_eq!(p.instrument, "STK", "fundamentals is not a fund: {p:?}");
        assert!(
            p.dropped.iter().any(|d| d.0 == "profitable")
                && p.dropped.iter().any(|d| d.0.contains("fundamentals")),
            "{p:?}"
        );
        assert_eq!(plan("ETFs, most active").instrument, "ETF.EQ.US");
        assert!(plan("top gainers").dropped.is_empty());
    }

    #[test]
    fn what_the_gateway_lacks_is_dropped_and_said() {
        let p = plan("RSI under 30, beta over 1.2, above its 50-day average");
        assert_eq!(p.dropped.len(), 3, "{p:?}");
        assert!(p.used.iter().all(|u| has_code("filter", &u.1)));
        for c in [
            "priceAbove",
            "priceBelow",
            "avgVolumeAbove",
            "avgVolumeBelow",
            "avgUsdVolumeAbove",
            "marketCapAbove1e6",
            "marketCapBelow1e6",
            "changePercAbove",
            "changePercBelow",
            "dividendYieldFrdAbove",
            "dividendYieldFrdBelow",
            "minPeRatio",
            "maxPeRatio",
        ] {
            assert!(has_code("filter", c), "{c}");
        }
        for c in [
            "MOST_ACTIVE",
            "TOP_PERC_GAIN",
            "TOP_PERC_LOSE",
            "HIGH_VS_52W_HL",
            "LOW_VS_52W_HL",
            "HOT_BY_VOLUME",
            "HIGH_DIVIDEND_YIELD_IB",
            "TOP_OPEN_PERC_GAIN",
        ] {
            assert!(has_code("scan", c), "{c}");
        }
    }
}
