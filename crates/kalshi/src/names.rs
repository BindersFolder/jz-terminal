//! The name book: what each market, event and series is called, what YES
//! pays on and when it closes, kept in memory from the reads already made.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value, json};

use super::{Site, cents};

const KEPT_MOST: usize = 10_000;

#[derive(Default)]
struct Book {
    markets: HashMap<(Site, String), Value>,
    events: HashMap<(Site, String), Value>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Book) -> T) -> T {
    let mut g = BOOK.lock().unwrap_or_else(|p| p.into_inner());
    f(g.get_or_insert_with(Book::default))
}

fn text(v: &Value, k: &str) -> Option<String> {
    v[k].as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn amount(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => s.trim().parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn first_sentence(s: &str) -> &str {
    let s = s.trim();
    match s.find(". ") {
        Some(i) => &s[..=i],
        None => s,
    }
}

fn plain(n: f64) -> String {
    if n.fract().abs() < 1e-9 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// What YES pays on, in Kalshi's own words where it gives them: the "If …,
/// then the market resolves to Yes" of its rules, else the outcome, else a
/// plain strike, else the rules' first sentence as written.
pub fn yes_pays(raw: &Value) -> Option<String> {
    let rules = text(raw, "rules_primary");
    if let Some(r) = &rules {
        let one = first_sentence(r);
        let lower = one.to_ascii_lowercase();
        if let (Some(body), Some(end)) = (
            one.strip_prefix("If ").or(one.strip_prefix("if ")),
            lower.find(", then the market resolves to yes"),
        ) && end > 3
        {
            let cond = &body[..end - 3];
            return Some(format!("YES pays $1 if {}", cond.trim()));
        }
    }
    if let Some(o) = text(raw, "yes_sub_title") {
        return Some(format!("YES pays $1 if: {o}"));
    }
    let floor = amount(&raw["floor_strike"]);
    let cap = amount(&raw["cap_strike"]);
    let strike = match (raw["strike_type"].as_str().unwrap_or(""), floor, cap) {
        ("greater", Some(f), _) => Some(format!("above {}", plain(f))),
        ("greater_or_equal", Some(f), _) => Some(format!("{} or above", plain(f))),
        ("less", _, Some(c)) => Some(format!("below {}", plain(c))),
        ("less_or_equal", _, Some(c)) => Some(format!("{} or below", plain(c))),
        ("between", Some(f), Some(c)) => Some(format!("between {} and {}", plain(f), plain(c))),
        _ => None,
    };
    if let Some(s) = strike {
        return Some(format!("YES pays $1 if the result is {s}"));
    }
    rules.map(|r| first_sentence(&r).to_string())
}

/// The facts kept for one market, from Kalshi's market object.
pub fn facts(raw: &Value) -> Option<Value> {
    let ticker = text(raw, "ticker")?;
    let size = |k: &str| amount(&raw[k]);
    Some(json!({
        "ticker": ticker,
        "event_ticker": text(raw, "event_ticker"),
        "title": text(raw, "title"),
        "outcome": text(raw, "yes_sub_title"),
        "yes_pays": yes_pays(raw),
        "close_time": text(raw, "close_time"),
        "expected_expiration_time": text(raw, "expected_expiration_time"),
        "strike_type": text(raw, "strike_type"),
        "floor_strike": amount(&raw["floor_strike"]),
        "cap_strike": amount(&raw["cap_strike"]),
        "open_interest": size("open_interest_fp"),
        "previous_price": cents(&raw["previous_price_dollars"]).filter(|c| *c > 0.0 && *c < 100.0),
        "yes_bid_size": size("yes_bid_size_fp"),
        "yes_ask_size": size("yes_ask_size_fp"),
        "can_close_early": raw["can_close_early"].as_bool(),
    }))
}

pub fn learn(site: Site, raw: &Value) {
    let Some(f) = facts(raw) else {
        return;
    };
    let t = f["ticker"].as_str().unwrap_or("").to_string();
    with(|b| {
        if b.markets.len() >= KEPT_MOST {
            b.markets.clear();
        }
        b.markets.insert((site, t), f);
    });
}

pub fn learn_event(site: Site, raw: &Value) {
    let Some(e) = text(raw, "event_ticker") else {
        return;
    };
    let v = json!({
        "event_ticker": e,
        "title": text(raw, "title"),
        "sub_title": text(raw, "sub_title"),
        "series_ticker": text(raw, "series_ticker"),
    });
    with(|b| {
        if b.events.len() >= KEPT_MOST {
            b.events.clear();
        }
        b.events.insert((site, e), v);
    });
}

/// What the book holds for a market, with its event's title when known.
pub fn of(site: Site, ticker: &str) -> Option<Value> {
    with(|b| {
        let mut m = b.markets.get(&(site, ticker.to_string()))?.clone();
        if let Some(e) = m["event_ticker"].as_str()
            && let Some(ev) = b.events.get(&(site, e.to_string()))
        {
            m["event_title"] = ev["title"].clone();
            m["event_sub_title"] = ev["sub_title"].clone();
        }
        Some(m)
    })
}

pub fn event_of(site: Site, event: &str) -> Option<Value> {
    with(|b| b.events.get(&(site, event.to_string())).cloned())
}

/// The facts a market row carries beside its prices: day change from
/// Kalshi's price a day ago, open interest and what YES pays on.
pub fn row(site: Site, mut v: Value) -> Value {
    let Some(t) = v["ticker"].as_str().map(str::to_string) else {
        return v;
    };
    let Some(f) = of(site, &t) else {
        return v;
    };
    for k in [
        "event_title",
        "yes_pays",
        "open_interest",
        "previous_price",
        "yes_bid_size",
        "yes_ask_size",
        "expected_expiration_time",
        "strike_type",
        "floor_strike",
        "cap_strike",
    ] {
        if !f[k].is_null() {
            v[k] = f[k].clone();
        }
    }
    let now = v["last"]
        .as_f64()
        .or_else(|| Some((v["yes_bid"].as_f64()? + v["yes_ask"].as_f64()?) / 2.0));
    if let (Some(n), Some(p)) = (now, f["previous_price"].as_f64()) {
        v["day_change"] = json!(((n - p) * 100.0).round() / 100.0);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yes_pays_says_kalshis_words_then_the_outcome_then_the_strike() {
        let r = json!({"rules_primary": "If the price of Bitcoin is above $98,250 at 3:15 PM ET on Dec 13, 2026, then the market resolves to Yes. Otherwise No."});
        assert_eq!(
            yes_pays(&r).unwrap(),
            "YES pays $1 if the price of Bitcoin is above $98,250 at 3:15 PM ET on Dec 13, 2026"
        );
        let r = json!({"yes_sub_title": "$60,000 or above", "rules_primary": "Settles on the CF Benchmarks index. More."});
        assert_eq!(yes_pays(&r).unwrap(), "YES pays $1 if: $60,000 or above");
        let r = json!({"strike_type": "between", "floor_strike": 3.0, "cap_strike": 3.25});
        assert_eq!(
            yes_pays(&r).unwrap(),
            "YES pays $1 if the result is between 3 and 3.25"
        );
        let r = json!({"strike_type": "custom", "rules_primary": "Settles on the official count. Then more."});
        assert_eq!(yes_pays(&r).unwrap(), "Settles on the official count.");
        assert_eq!(yes_pays(&json!({})), None);
    }

    #[test]
    fn the_book_keeps_names_per_site_with_the_events_title_and_the_day_change() {
        let t = "KXNAMES-26DEC13-T1";
        learn(
            Site::Demo,
            &json!({"ticker": t, "event_ticker": "KXNAMES-26DEC13", "yes_sub_title": "Above 1",
            "previous_price_dollars": "0.4000", "open_interest_fp": "120.00", "close_time": "2026-12-13T20:00:00Z"}),
        );
        learn_event(
            Site::Demo,
            &json!({"event_ticker": "KXNAMES-26DEC13", "title": "Names test", "series_ticker": "KXNAMES"}),
        );
        let f = of(Site::Demo, t).unwrap();
        assert_eq!(
            (f["outcome"].as_str(), f["event_title"].as_str()),
            (Some("Above 1"), Some("Names test"))
        );
        assert!(of(Site::Live, t).is_none());
        let v = row(Site::Demo, json!({"ticker": t, "last": 46.0}));
        assert_eq!(
            (v["day_change"].as_f64(), v["open_interest"].as_f64()),
            (Some(6.0), Some(120.0))
        );
        assert_eq!(v["yes_pays"], "YES pays $1 if: Above 1");
        let unknown = row(Site::Demo, json!({"ticker": "KXNOPE-1", "last": 4.0}));
        assert!(unknown.get("day_change").is_none());
        assert!(facts(&json!({"title": "no ticker"})).is_none());
    }
}
