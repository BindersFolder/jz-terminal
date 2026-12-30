use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::{
    Headline, MARKET_SYMBOLS, about, clean_text, safe_link, summary_of, symbols_in, topics_for,
};

pub const SOURCE: &str = "WIREALPHA";

pub const WIRES: &[(&str, &str)] = &[
    ("prnewswire", "PR Newswire"),
    ("globenewswire", "GlobeNewswire"),
    ("businesswire", "Business Wire"),
    ("accesswire", "Accesswire"),
];

pub const US_EXCHANGES: &[&str] = &[
    "NYSE",
    "NASDAQ",
    "NASDAQGS",
    "NASDAQGM",
    "NASDAQCM",
    "AMEX",
    "NYSEAMERICAN",
    "NYSEMKT",
    "NYSEARCA",
    "ARCA",
    "BATS",
    "CBOE",
    "CBOEBZX",
    "BZX",
    "IEX",
    "OTC",
    "OTCMKTS",
    "OTCQX",
    "OTCQB",
    "PINK",
];

const SYMBOLS_MOST: usize = 20;

pub fn wire_name(source: &str) -> Option<&'static str> {
    WIRES.iter().find(|w| w.0 == source).map(|w| w.1)
}

pub fn us_exchange(exchange: &str) -> bool {
    let e: String = exchange
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .collect::<String>()
        .to_ascii_uppercase();
    US_EXCHANGES.contains(&e.as_str())
}

pub fn ticker_ok(t: &str) -> bool {
    (1..=10).contains(&t.len())
        && t.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub headline: Headline,
    pub summary: Option<String>,
    pub outlet: &'static str,
    pub received_minutes: Option<i64>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Read {
    pub items: Vec<Item>,
    pub dropped: BTreeMap<String, usize>,
    pub unread: usize,
    pub listed: usize,
    pub oldest: Option<DateTime<Utc>>,
    pub newest: Option<DateTime<Utc>>,
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn source_word(s: &str) -> String {
    let ok = !s.is_empty()
        && s.len() <= 30
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok { s.to_string() } else { "other".into() }
}

pub fn read(v: &Value, known: &[String]) -> Read {
    let mut r = Read::default();
    for x in v["data"].as_array().into_iter().flatten() {
        r.listed += 1;
        let published = time(&x["published_at"]);
        if let Some(t) = published {
            r.oldest = Some(r.oldest.map_or(t, |o| o.min(t)));
            r.newest = Some(r.newest.map_or(t, |n| n.max(t)));
        }
        let src = x["source"].as_str().unwrap_or("");
        let Some(outlet) = wire_name(src) else {
            *r.dropped.entry(source_word(src)).or_default() += 1;
            continue;
        };
        let title = clean_text(x["title"].as_str().unwrap_or(""));
        let id = x["id"]
            .as_str()
            .map(clean_text)
            .filter(|i| !i.is_empty() && i.len() <= 40);
        let (false, Some(at), Some(id)) = (title.is_empty(), published, id) else {
            r.unread += 1;
            continue;
        };
        let body = x["body"].as_str().unwrap_or("");
        let mut symbols = symbols_in(&format!("{title} {body}"), known);
        let mut listed = vec![];
        for t in x["tickers"].as_array().into_iter().flatten() {
            let ticker = t["ticker"]
                .as_str()
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();
            if !ticker_ok(&ticker) {
                continue;
            }
            let exchange = t["exchange"].as_str().unwrap_or("").trim();
            let us = us_exchange(exchange);
            let mine = known.contains(&ticker) || MARKET_SYMBOLS.contains(&ticker.as_str());
            // On another country's exchange the same letters are another company's.
            if us || (mine && exchange.is_empty()) {
                listed.push(ticker.clone());
            }
            if us || mine {
                symbols.push(ticker);
            }
        }
        symbols.sort();
        symbols.dedup();
        symbols.truncate(SYMBOLS_MOST);
        let received_minutes = time(&x["ingested_at"])
            .map(|i| (i - at).num_minutes())
            .filter(|m| *m >= 0);
        r.items.push(Item {
            headline: Headline {
                published_at: at,
                source: SOURCE.into(),
                topics: topics_for(&title, &[]),
                link: x["url"].as_str().and_then(|u| safe_link(u, None)),
                about: about(&title, &symbols, &listed),
                symbols,
                key: format!("{SOURCE}|{id}"),
                headline: title.clone(),
            },
            summary: summary_of(body, &title),
            outlet,
            received_minutes,
        });
    }
    r
}

pub fn received_words(minutes: Option<i64>) -> Option<String> {
    minutes.map(|m| {
        format!(
            "received {m} minute{} after it was published",
            if m == 1 { "" } else { "s" }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        let t = std::fs::read_to_string(format!(
            "{}/tests/fixtures/wirealpha_articles.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        serde_json::from_str(&t).unwrap()
    }

    #[test]
    fn only_the_four_press_wires_are_taken_and_the_rest_counted() {
        let known = vec!["GLDM".to_string()];
        let r = read(&fixture(), &known);
        assert_eq!(r.listed, 7);
        assert_eq!(r.items.len(), 3);
        assert_eq!(r.unread, 1);
        let dropped: Vec<(&str, usize)> = r.dropped.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(dropped, [("google_trends", 1), ("other", 1), ("reddit", 1)]);
        let a = &r.items[0];
        assert_eq!(a.headline.source, "WIREALPHA");
        assert_eq!(
            a.headline.key,
            "WIREALPHA|0b6f6d0e-6c39-4a41-9d64-6f1c2b9e0a11"
        );
        assert_eq!(a.outlet, "PR Newswire");
        assert_eq!(
            a.headline.published_at.to_rfc3339(),
            "2026-12-02T21:05:00+00:00"
        );
        assert_eq!(a.received_minutes, Some(2));
        assert_eq!(a.headline.symbols, ["ACME"]);
        assert_eq!(
            a.headline.link.as_deref(),
            Some("https://www.prnewswire.com/news-releases/acme-301.html")
        );
        assert!(
            a.summary
                .as_deref()
                .unwrap()
                .starts_with("Acme Corp. today announced")
        );
        let b = &r.items[1];
        assert_eq!(b.outlet, "GlobeNewswire");
        assert_eq!(b.headline.link, None);
        assert_eq!(
            b.summary.as_deref(),
            Some("Results & outlook for GLDM holders.")
        );
        assert!(!format!("{:?}", r.items).contains("onerror"));
        assert_eq!(b.headline.symbols, ["GLDM"]);
        assert_eq!(r.items[2].outlet, "Business Wire");
        assert_eq!(r.items[2].received_minutes, None);
        assert_eq!(r.oldest.unwrap().to_rfc3339(), "2026-12-02T20:00:00+00:00");
        assert_eq!(r.newest.unwrap().to_rfc3339(), "2026-12-02T21:10:00+00:00");
    }

    #[test]
    fn nothing_called_an_insight_a_prediction_a_score_or_a_trend_is_kept() {
        let v = json!({"data": [{
            "id": "x-1", "title": "Plain release", "body": "Words.", "source": "accesswire",
            "published_at": "2026-12-02T21:00:00Z", "url": "https://www.accesswire.com/1",
            "insight": "BUY NOW", "prediction": "up 40%", "score": 0.99, "trend": "hot",
            "article_metadata": {"insight": "BUY"}, "sectors": ["x"], "tickers": []
        }]});
        let r = read(&v, &[]);
        let all = format!("{:?}", r.items);
        for w in ["BUY", "40%", "0.99", "hot"] {
            assert!(!all.contains(w), "{w}");
        }
        assert_eq!(r.items.len(), 1);
    }

    #[test]
    fn a_wrong_shape_reads_as_nothing() {
        for v in [
            json!([]),
            json!({"data": "x"}),
            json!({"error": "no"}),
            json!(null),
        ] {
            assert_eq!(read(&v, &[]), Read::default());
        }
    }

    #[test]
    fn exchanges_and_tickers() {
        for e in [
            "NYSE",
            "Nasdaq",
            "NYSE American",
            "nyse-arca",
            "OTC",
            "OTCMKTS",
        ] {
            assert!(us_exchange(e), "{e}");
        }
        for e in ["TSX", "LSE", "", "XETRA", "NYSE ARCA LONDON"] {
            assert!(!us_exchange(e), "{e}");
        }
        for t in ["A", "BRK.B", "BF-B", "ABCDEFGHIJ"] {
            assert!(ticker_ok(t), "{t}");
        }
        for t in ["", "abc", "A B", "ABCDEFGHIJK", "<X>"] {
            assert!(!ticker_ok(t), "{t}");
        }
        assert_eq!(
            received_words(Some(1)).unwrap(),
            "received 1 minute after it was published"
        );
    }
}
