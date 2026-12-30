use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::{
    Headline, SUMMARY_MAX, about, clean_text, clean_text_max, plain_text, safe_link, summary_of,
    symbols_in, topics_for,
};

pub const SOURCE: &str = "ALPACA";

/// Alpaca Basic's websocket symbol cap when `"*"` hits `405`.
pub const STREAM_SYMBOLS_MOST: usize = 30;

const SYMBOLS_MOST: usize = 20;
const PARAGRAPH_LEAST: usize = 80;

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub headline: Headline,
    pub summary: Option<String>,
    pub outlet: String,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Read {
    pub items: Vec<Item>,
    pub unread: usize,
    pub listed: usize,
    pub oldest: Option<DateTime<Utc>>,
    pub newest: Option<DateTime<Utc>>,
    pub next: Option<String>,
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn ticker_ok(t: &str) -> bool {
    (1..=10).contains(&t.len())
        && t.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

fn text_of(summary: &str, content: &str, headline: &str) -> Option<String> {
    let first = summary_of(summary, headline);
    let used = first.as_ref().map_or(0, |s| s.chars().count() + 2);
    let room = SUMMARY_MAX.saturating_sub(used);
    let para = (room >= PARAGRAPH_LEAST)
        .then(|| clean_text_max(&plain_text(content, usize::MAX), room))
        .filter(|p| !p.is_empty())
        .filter(|p| summary_of(p, headline).is_some())
        .filter(|p| {
            first
                .as_ref()
                .is_none_or(|f| !p.starts_with(f.trim_end_matches('…')))
        });
    match (first, para) {
        (Some(f), Some(p)) => Some(format!("{f}\n\n{p}")),
        (f, p) => f.or(p),
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct StreamRead {
    pub connected: bool,
    pub authenticated: bool,
    pub subscribed: Option<Vec<String>>,
    pub error: Option<(i64, String)>,
    pub items: Vec<Item>,
    pub unread: usize,
}

fn read_story(x: &Value, known: &[String]) -> (Option<DateTime<Utc>>, Option<Item>) {
    let at = time(&x["created_at"]);
    let title = clean_text(x["headline"].as_str().unwrap_or(""));
    let id = x["id"].as_i64().filter(|i| *i > 0);
    let (false, Some(at), Some(id)) = (title.is_empty(), at, id) else {
        return (at, None);
    };
    let listed: Vec<String> = (x["symbols"].as_array().into_iter().flatten())
        .map(|s| s.as_str().unwrap_or("").trim().to_ascii_uppercase())
        .filter(|s| ticker_ok(s))
        .collect();
    let mut symbols = symbols_in(&title, known);
    symbols.extend(listed.iter().cloned());
    symbols.sort();
    symbols.dedup();
    symbols.truncate(SYMBOLS_MOST);
    let outlet = clean_text_max(&clean_text(x["source"].as_str().unwrap_or("")), 40);
    (
        Some(at),
        Some(Item {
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
            summary: text_of(
                x["summary"].as_str().unwrap_or(""),
                x["content"].as_str().unwrap_or(""),
                &title,
            ),
            outlet: if outlet.is_empty() {
                "Alpaca".into()
            } else {
                outlet
            },
        }),
    )
}

pub fn read(v: &Value, known: &[String]) -> Read {
    let mut r = Read {
        next: v["next_page_token"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_string),
        ..Read::default()
    };
    for x in v["news"].as_array().into_iter().flatten() {
        r.listed += 1;
        let (at, item) = read_story(x, known);
        if let Some(t) = at {
            r.oldest = Some(r.oldest.map_or(t, |o| o.min(t)));
            r.newest = Some(r.newest.map_or(t, |n| n.max(t)));
        }
        match item {
            Some(i) => r.items.push(i),
            None => r.unread += 1,
        }
    }
    r
}

pub fn read_stream(v: &Value, known: &[String]) -> Result<StreamRead, &'static str> {
    let Some(arr) = v.as_array() else {
        return Err("not a stream frame");
    };
    let mut r = StreamRead::default();
    for x in arr {
        match x["T"].as_str().unwrap_or("") {
            "success" => match x["msg"].as_str().unwrap_or("") {
                "connected" => r.connected = true,
                "authenticated" => r.authenticated = true,
                _ => {}
            },
            "subscription" => {
                let news = x["news"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect();
                r.subscribed = Some(news);
            }
            "error" => {
                let code = x["code"].as_i64().unwrap_or(0);
                let msg = clean_text_max(&clean_text(x["msg"].as_str().unwrap_or("error")), 120);
                r.error = Some((code, msg));
            }
            "n" => match read_story(x, known).1 {
                Some(i) => r.items.push(i),
                None => r.unread += 1,
            },
            _ => {}
        }
    }
    Ok(r)
}

pub fn stream_symbols(preferred: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in preferred {
        let u = s.trim().to_ascii_uppercase();
        if ticker_ok(&u) && !out.contains(&u) {
            out.push(u);
            if out.len() >= STREAM_SYMBOLS_MOST {
                break;
            }
        }
    }
    if out.is_empty() {
        out.push("SPY".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/alpaca_news.json")).unwrap()
    }

    #[test]
    fn a_page_reads_as_headlines_with_the_summary_and_a_paragraph() {
        let r = read(&fixture(), &[]);
        assert_eq!((r.listed, r.items.len(), r.unread), (4, 3, 1));
        assert_eq!(
            r.next.as_deref(),
            Some("MTcwMTQ2NDQwMDAwMDAwMDAwMHwzNjExMzc3Mw==")
        );
        let a = &r.items[0];
        assert_eq!(a.headline.key, "ALPACA|36113773");
        assert_eq!(a.headline.source, "ALPACA");
        assert_eq!(a.outlet, "benzinga");
        assert_eq!(a.headline.symbols, ["AAPL", "MSFT"]);
        assert_eq!(
            a.headline.published_at.to_rfc3339(),
            "2026-12-02T20:58:10+00:00"
        );
        assert_eq!(
            a.headline.link.as_deref(),
            Some("https://www.benzinga.com/news/26/12/36113773/apple-and-microsoft")
        );
        let s = a.summary.as_deref().unwrap();
        let (first, para) = s.split_once("\n\n").unwrap();
        assert_eq!(first, "Both shares rose after the reports.");
        assert!(
            para.starts_with("Apple Inc. & Microsoft Corp. shares rose"),
            "{para}"
        );
        assert!(!s.contains('<') && !s.contains("alert"), "{s}");
        assert!(s.chars().count() <= SUMMARY_MAX);
        let b = &r.items[1];
        assert_eq!(b.headline.link, None);
        assert!(
            b.summary
                .as_deref()
                .unwrap()
                .starts_with("Gold rose for a third day")
        );
        assert!(!b.summary.as_deref().unwrap().contains("\n\n"));
        assert_eq!(r.items[2].summary, None);
        assert_eq!(r.items[2].outlet, "Alpaca");
        assert_eq!(r.oldest.unwrap().to_rfc3339(), "2026-12-02T18:00:00+00:00");
    }

    #[test]
    fn a_wrong_shape_reads_as_nothing() {
        for v in [
            json!([]),
            json!({"news": "x"}),
            json!({"message": "forbidden"}),
            json!(null),
        ] {
            assert_eq!(read(&v, &[]), Read::default());
        }
        let r = read(&json!({"news": [], "next_page_token": ""}), &[]);
        assert_eq!(r.next, None);
    }

    #[test]
    fn stream_frames_read_control_messages_stories_and_errors() {
        assert_eq!(
            read_stream(&json!({"T": "n"}), &[]),
            Err("not a stream frame")
        );
        let c = read_stream(&json!([{"T": "success", "msg": "connected"}]), &[]).unwrap();
        assert!(c.connected && !c.authenticated);
        let a = read_stream(&json!([{"T": "success", "msg": "authenticated"}]), &[]).unwrap();
        assert!(a.authenticated && !a.connected);
        let sub = read_stream(&json!([{"T": "subscription", "news": ["*"]}]), &[]).unwrap();
        assert_eq!(sub.subscribed, Some(vec!["*".to_string()]));
        let err = read_stream(
            &json!([{"T": "error", "code": 406, "msg": "connection limit exceeded"}]),
            &[],
        )
        .unwrap();
        assert_eq!(err.error, Some((406, "connection limit exceeded".into())));

        let frame = json!([
            {
                "T": "n",
                "id": 24918784,
                "headline": "Corsair Pursuing Possible Acquisition With McLaren",
                "summary": "Benzinga summary line.",
                "author": "Benzinga Newsdesk",
                "created_at": "2026-12-06T19:45:10Z",
                "updated_at": "2026-12-06T19:45:10Z",
                "content": "<p>Full story opening paragraph with enough characters to stand alongside the summary cleanly in the reader.</p>",
                "url": "https://www.benzinga.com/m-a/26/12/24918784/corsair",
                "symbols": ["CRSR"],
                "source": "benzinga"
            },
            {
                "T": "n",
                "id": 0,
                "headline": "Bad id",
                "created_at": "2026-12-06T19:45:10Z"
            }
        ]);
        let sr = read_stream(&frame, &["AAPL".into()]).unwrap();
        assert_eq!((sr.items.len(), sr.unread), (1, 1));
        assert_eq!(sr.items[0].headline.key, "ALPACA|24918784");
        assert_eq!(sr.items[0].headline.symbols, ["CRSR"]);
        assert_eq!(sr.items[0].outlet, "benzinga");
        assert!(sr.items[0].summary.as_deref().unwrap().contains("\n\n"));

        let many: Vec<String> = (0..40).map(|i| format!("SYM{i}")).collect();
        let capped = stream_symbols(&many);
        assert_eq!(capped.len(), STREAM_SYMBOLS_MOST);
        assert_eq!(stream_symbols(&[]), vec!["SPY".to_string()]);
    }
}
