use std::collections::HashMap;
use std::sync::Mutex;

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde_json::Value;

use crate::{Headline, clean_text};

pub const SOURCE: &str = "SEC";

const FORMS: &[(&str, &str)] = &[
    ("4", "filed a Form 4 (insider trade)"),
    ("4/A", "filed an amended Form 4 (insider trade)"),
    ("8-K", "8-K"),
    ("8-K/A", "amended 8-K"),
];

pub const ITEMS: &[(&str, &str)] = &[
    ("1.01", "a major agreement was signed"),
    ("1.02", "a major agreement ended"),
    ("1.03", "bankruptcy or receivership"),
    ("1.04", "a mine safety shutdown or violations"),
    ("1.05", "a material cybersecurity incident"),
    ("2.01", "an acquisition or sale of assets was completed"),
    ("2.02", "results of operations (earnings)"),
    ("2.03", "a new debt or other direct financial obligation"),
    ("2.04", "a debt or obligation was triggered or sped up"),
    ("2.05", "costs of an exit or of job cuts"),
    ("2.06", "a material impairment (a write-down)"),
    ("3.01", "a delisting notice or a transfer of its listing"),
    ("3.02", "shares sold without registration"),
    ("3.03", "a change to shareholders' rights"),
    ("4.01", "a change of auditor"),
    (
        "4.02",
        "earlier financial statements can no longer be relied on",
    ),
    ("5.01", "a change in control of the company"),
    ("5.02", "an officer or director left or was appointed"),
    ("5.03", "a change to its charter, bylaws or fiscal year"),
    ("5.04", "trading suspended in its employee benefit plans"),
    ("5.05", "a change to, or waiver of, its code of ethics"),
    ("5.06", "a change in its shell company status"),
    ("5.07", "the results of a shareholder vote"),
    ("5.08", "dates for shareholder director nominations"),
    ("6.01", "asset-backed securities information"),
    ("6.02", "a change of servicer or trustee"),
    ("6.03", "a change in credit enhancement"),
    ("6.04", "a failure to make a required distribution"),
    ("6.05", "securities act updating disclosure"),
    ("7.01", "a Regulation FD disclosure"),
    ("8.01", "other events"),
    ("9.01", "financial statements and exhibits"),
];

pub fn items_words(items: &str) -> String {
    let mut nums: Vec<&str> = items
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if nums.len() > 1 {
        nums.retain(|n| *n != "9.01");
    }
    nums.iter()
        .filter_map(|n| {
            let plain: String = n
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.')
                .take(6)
                .collect();
            (!plain.is_empty()).then(|| match ITEMS.iter().find(|(k, _)| *k == plain) {
                Some((k, w)) => format!("Item {k}, {w}"),
                None => format!("Item {plain}"),
            })
        })
        .take(4)
        .collect::<Vec<_>>()
        .join("; ")
}

pub const CIKS_MAX: usize = 30_000;

static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// The company's name in the last ticker list `ciks` read, "PALMFIELD FOODS, INC.".
pub fn name_of(ticker: &str) -> Option<String> {
    let names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let ticker = ticker.to_ascii_uppercase().replace('.', "-");
    names.as_ref()?.get(&ticker).cloned()
}

/// Whether that list was read since the start.
pub fn names_read() -> bool {
    NAMES.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Each ticker's company number. The names beside them are kept for `name_of`.
pub fn ciks(v: &Value) -> HashMap<String, u64> {
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let names = names.get_or_insert_default();
    let mut out = HashMap::new();
    for x in v.as_object().into_iter().flat_map(|o| o.values()) {
        if out.len() >= CIKS_MAX {
            break;
        }
        let cik = x["cik_str"]
            .as_u64()
            .or_else(|| x["cik_str"].as_str().and_then(|s| s.parse().ok()));
        if let (Some(t), Some(c)) = (x["ticker"].as_str(), cik)
            && !t.is_empty()
            && t.len() <= 12
        {
            let ticker = t.to_ascii_uppercase();
            if let Some(name) = x["title"].as_str() {
                names.insert(ticker.clone(), name.chars().take(80).collect());
            }
            out.entry(ticker).or_insert(c);
        }
    }
    out
}

pub fn submissions_path(cik: u64) -> String {
    format!("/submissions/CIK{cik:010}.json")
}

pub fn filing_link(cik: u64, accession: &str) -> Option<String> {
    let plain = accession.chars().all(|c| c.is_ascii_digit() || c == '-')
        && (10..=25).contains(&accession.len());
    plain.then(|| {
        format!(
            "https://www.sec.gov/Archives/edgar/data/{cik}/{}/{accession}-index.htm",
            accession.replace('-', "")
        )
    })
}

pub fn is_fund(v: &Value) -> bool {
    v["entityType"]
        .as_str()
        .is_some_and(|t| !t.eq_ignore_ascii_case("operating"))
}

fn filed_at(accepted: Option<&str>, date: Option<&str>) -> Option<DateTime<Utc>> {
    if let Some(a) = accepted
        && let Ok(d) = DateTime::parse_from_rfc3339(a.trim())
    {
        return Some(d.with_timezone(&Utc));
    }
    let d = NaiveDate::parse_from_str(date?.trim(), "%Y-%m-%d").ok()?;
    chrono_tz::America::New_York
        .from_local_datetime(&d.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|x| x.with_timezone(&Utc))
}

pub fn headlines(
    v: &Value,
    ticker: &str,
    cik: u64,
    since: DateTime<Utc>,
    most: usize,
) -> Vec<Headline> {
    let r = &v["filings"]["recent"];
    let col = |k: &str| r[k].as_array().cloned().unwrap_or_default();
    let (forms, accs, accepted, dates, items) = (
        col("form"),
        col("accessionNumber"),
        col("acceptanceDateTime"),
        col("filingDate"),
        col("items"),
    );
    let mut out = vec![];
    for (i, f) in forms.iter().enumerate() {
        let Some(form) = f.as_str() else { continue };
        let holder = crate::edgar::kind_of(form) == Some(crate::edgar::Kind::Holder);
        let word = match FORMS.iter().find(|(k, _)| *k == form) {
            Some((_, w)) => *w,
            None if holder => "",
            None => continue,
        };
        let Some(acc) = accs.get(i).and_then(Value::as_str) else {
            continue;
        };
        let Some(link) = filing_link(cik, acc) else {
            continue;
        };
        let Some(at) = filed_at(
            accepted.get(i).and_then(Value::as_str),
            dates.get(i).and_then(Value::as_str),
        ) else {
            continue;
        };
        if at < since {
            continue;
        }
        let headline = if holder {
            crate::edgar::schedule_headline(ticker, form, &crate::edgar::Schedule::default(), &[])
        } else if form.starts_with("8-K") {
            let it = items_words(items.get(i).and_then(Value::as_str).unwrap_or(""));
            if it.is_empty() {
                format!("{ticker} filed an {word}")
            } else {
                format!("{ticker} {word}: {it}")
            }
        } else {
            format!("{ticker} {word}")
        };
        out.push(Headline {
            published_at: at,
            source: SOURCE.into(),
            headline: clean_text(&headline),
            link: Some(link),
            symbols: vec![ticker.to_string()],
            about: vec![ticker.to_string()],
            topics: vec![],
            key: format!("{SOURCE}|{acc}"),
        });
    }
    out.sort_by_key(|h| std::cmp::Reverse(h.published_at));
    out.truncate(most);
    out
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
    fn form_4_and_8_k_filings_read_in_plain_words_with_their_page() {
        let since = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap();
        let h = headlines(&fixture("sec_submissions.json"), "AAPL", 320193, since, 10);
        let words: Vec<&str> = h.iter().map(|x| x.headline.as_str()).collect();
        assert_eq!(
            words,
            [
                "AAPL filed a Form 4 (insider trade)",
                "AAPL 8-K: Item 5.02, an officer or director left or was appointed",
                "AAPL amended 8-K: Item 2.02, results of operations (earnings); Item 7.01, a Regulation FD disclosure",
            ]
        );
        assert_eq!(
            h[0].link.as_deref(),
            Some(
                "https://www.sec.gov/Archives/edgar/data/320193/000032019326000120/0000320193-26-000120-index.htm"
            )
        );
        assert_eq!(h[0].key, "SEC|0000320193-26-000120");
        assert_eq!(h[0].published_at.to_rfc3339(), "2026-12-01T21:30:12+00:00");
        assert_eq!(h[0].symbols, ["AAPL"]);
        assert_eq!(h.len(), 3);
        assert!(!is_fund(&fixture("sec_submissions.json")));
        assert!(is_fund(&serde_json::json!({"entityType": "other"})));
    }

    #[test]
    fn a_13d_or_13g_in_the_companys_record_is_a_line() {
        let since = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap();
        let v = serde_json::json!({"filings": {"recent": {
            "form": ["SCHEDULE 13G", "SCHEDULE 13D/A", "13F-HR"],
            "accessionNumber": ["0002100119-26-000139", "0000905148-26-005195", "0001104659-26-126577"],
            "acceptanceDateTime": ["2026-11-20T16:01:02.000Z", "2026-12-01T17:00:00.000Z", "2026-12-01T17:00:00.000Z"],
            "filingDate": ["2026-11-20", "2026-12-01", "2026-12-01"],
            "items": ["", "", ""],
        }}});
        let h = headlines(&v, "AAPL", 320193, since, 10);
        let words: Vec<&str> = h.iter().map(|x| x.headline.as_str()).collect();
        assert_eq!(
            words,
            [
                format!(
                    "AAPL: a holder filed {}: see the filing",
                    crate::edgar::schedule_words("SCHEDULE 13D/A")
                ),
                format!(
                    "AAPL: a holder filed {}: see the filing",
                    crate::edgar::schedule_words("SCHEDULE 13G")
                ),
            ]
        );
        assert_eq!(h[1].key, "SEC|0002100119-26-000139");
    }

    #[test]
    fn the_ticker_map_and_item_words() {
        let m = ciks(&serde_json::json!({
            "0": {"cik_str": 320193, "ticker": "AAPL", "title": "Apple Inc."},
            "1": {"cik_str": "789019", "ticker": "msft", "title": "MICROSOFT CORP"},
            "2": {"ticker": "BAD"}
        }));
        assert_eq!(m.get("AAPL"), Some(&320193));
        assert_eq!(m.get("MSFT"), Some(&789019));
        assert_eq!(m.len(), 2);
        assert_eq!(name_of("msft").as_deref(), Some("MICROSOFT CORP"));
        assert_eq!(name_of("BAD"), None);
        assert_eq!(submissions_path(320193), "/submissions/CIK0000320193.json");
        assert_eq!(
            items_words("9.01"),
            "Item 9.01, financial statements and exhibits"
        );
        assert_eq!(items_words("9.99,<b>"), "Item 9.99");
        assert_eq!(filing_link(1, "x/../y"), None);
        assert_eq!(ITEMS.len(), 32);
    }
}
