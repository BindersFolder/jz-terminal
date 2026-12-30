use chrono::{TimeZone, Utc};
use serde_json::Value;

use crate::{Headline, MARKETS, about, clean_text, safe_link, summary_of, symbols_in, topics_for};

pub const SOURCE: &str = "FINNHUB";

pub fn covers(symbol: &str) -> bool {
    let (base, class) = match symbol.split_once('.') {
        Some((b, c)) => (b, Some(c)),
        None => (symbol, None),
    };
    (1..=5).contains(&base.len())
        && base.chars().all(|c| c.is_ascii_uppercase())
        && class.is_none_or(|c| matches!(c, "A" | "B" | "C"))
}

pub fn headlines(
    v: &Value,
    asked: Option<&str>,
    known: &[String],
) -> (Vec<(Headline, Option<String>, String)>, usize) {
    let mut out = vec![];
    let mut unread = 0;
    for x in v.as_array().into_iter().flatten() {
        let headline = clean_text(x["headline"].as_str().unwrap_or(""));
        let at = x["datetime"]
            .as_i64()
            .and_then(|t| Utc.timestamp_opt(t, 0).single());
        let id = x["id"]
            .as_i64()
            .map(|i| i.to_string())
            .or_else(|| x["id"].as_str().map(clean_text))
            .filter(|i| !i.is_empty() && i.len() <= 40);
        let (false, Some(at), Some(id)) = (headline.is_empty(), at, id) else {
            unread += 1;
            continue;
        };
        let summary_raw = x["summary"].as_str().unwrap_or("");
        let mut symbols = symbols_in(&format!("{headline} {summary_raw}"), known);
        if let Some(s) = asked {
            symbols.push(s.to_string());
        }
        symbols.sort();
        symbols.dedup();
        let source_topics: &[&str] = if asked.is_none() { &[MARKETS] } else { &[] };
        let outlet: String = clean_text(x["source"].as_str().unwrap_or(""))
            .chars()
            .take(60)
            .collect();
        out.push((
            Headline {
                published_at: at,
                source: SOURCE.into(),
                topics: topics_for(&headline, source_topics),
                link: x["url"].as_str().and_then(|u| safe_link(u, None)),
                about: about(&headline, &symbols, asked.map(str::to_string).as_slice()),
                symbols,
                key: format!("{SOURCE}|{id}"),
                headline: headline.clone(),
            },
            summary_of(summary_raw, &headline),
            outlet,
        ));
    }
    (out, unread)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(f: &str) -> Value {
        let t =
            std::fs::read_to_string(format!("{}/tests/fixtures/{f}", env!("CARGO_MANIFEST_DIR")))
                .unwrap();
        serde_json::from_str(&t).unwrap()
    }

    #[test]
    fn finnhub_company_news_reads_as_headlines_with_summaries_and_links() {
        let known = vec!["AAPL".to_string(), "MSFT".to_string()];
        let (h, unread) = headlines(&fixture("finnhub_company_news.json"), Some("AAPL"), &known);
        assert_eq!(unread, 1);
        assert_eq!(h.len(), 2);
        let (a, s, outlet) = &h[0];
        assert_eq!(a.source, "FINNHUB");
        assert_eq!(a.key, "FINNHUB|25286");
        assert_eq!(a.published_at.to_rfc3339(), "2020-04-30T23:26:47+00:00");
        assert_eq!(a.symbols, ["AAPL"]);
        assert_eq!(
            a.link.as_deref(),
            Some("https://finnhub.io/api/news?id=25286")
        );
        assert_eq!(outlet, "Yahoo");
        assert!(s.as_deref().unwrap().starts_with("Apple's quarterly"));
        let (b, s2, _) = &h[1];
        assert_eq!(b.link, None);
        assert_eq!(s2.as_deref(), Some("MSFT & AAPL <b>gain</b>."));
        assert_eq!(b.symbols, ["AAPL", "MSFT"]);
        assert!(b.headline.chars().all(|c| !invisible_for_test(c)));
    }

    fn invisible_for_test(c: char) -> bool {
        crate::invisible(c)
    }

    #[test]
    fn finnhub_general_news_is_market_news() {
        let (h, _) = headlines(&fixture("finnhub_company_news.json"), None, &[]);
        assert!(h.iter().all(|x| x.0.topics.contains(&MARKETS.to_string())));
        assert!(h[0].0.symbols.is_empty());
        let (none, unread) = headlines(&serde_json::json!({"error": "x"}), None, &[]);
        assert!(none.is_empty() && unread == 0);
    }

    #[test]
    fn only_north_american_style_tickers_are_asked() {
        for s in ["AAPL", "F", "BRK.B", "GOOGL"] {
            assert!(covers(s), "{s}");
        }
        for s in ["7203.T", "VOD.L", "ABCDEF", "", "BRK.BB", "aapl", "SHOP.TO"] {
            assert!(!covers(s), "{s}");
        }
    }
}
