use std::path::Path;

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::keep;
use crate::shapes::shape;
use crate::words::{Scrub, mask};
use crate::{
    ACCOUNT_NUMBERS_PATH, ACCOUNT_PATH, BASE, Client, PRICE_HISTORY_PATH, QUOTES_PATH, Req,
};

pub const SYMBOL: &str = "SPY";
pub const HISTORY_QUERY: &str = "periodType=month&period=1&frequencyType=daily&frequency=1";

pub type Quote = (Option<f64>, Option<DateTime<Utc>>);

#[derive(Debug, Default)]
pub struct Report {
    pub problem: Option<String>,
    pub accounts: Option<Result<Vec<String>, String>>,
    pub account: Option<Result<(bool, usize), String>>,
    pub quote: Option<Result<Quote, String>>,
    pub bars: Option<Result<usize, String>>,
    pub shapes: Map<String, Value>,
}

struct Reader<'a> {
    client: &'a Client,
    bearer: Zeroizing<String>,
    scrub: Scrub,
}

impl Reader<'_> {
    fn get(&self, path_and_query: &str) -> (Option<Value>, Result<(), String>) {
        let r = self.client.send(Req {
            method: "GET",
            url: format!("{BASE}{path_and_query}"),
            authorization: self.bearer.to_string(),
            form: None,
            json: None,
            trade: None,
        });
        match r {
            Err(e) => (None, Err(self.scrub.text(&e))),
            Ok(r) => {
                let v = serde_json::from_str::<Value>(&r.body).ok();
                if (200..300).contains(&r.status) {
                    match v {
                        Some(v) => (Some(v), Ok(())),
                        None => (None, Err("Schwab's answer was not JSON".into())),
                    }
                } else {
                    let words = self.scrub.text(r.body.trim());
                    let words: String = words.chars().take(600).collect();
                    (v, Err(format!("Schwab answered {}: {}", r.status, words)))
                }
            }
        }
    }
}

pub fn test(root: &Path, client: &Client, now: DateTime<Utc>) -> Report {
    let mut rep = Report::default();
    let Some(t) = keep::tokens(root) else {
        rep.problem = Some("not signed in to Schwab".into());
        return rep;
    };
    if t.access_until - now < chrono::Duration::seconds(60) {
        rep.problem = Some(match keep::marks(root).renew_failed {
            Some(w) => format!("the access token could not be renewed: {w}"),
            None => {
                "the access token is at its end and was not renewed; press Test again in a minute"
                    .into()
            }
        });
        return rep;
    }
    let mut scrub = Scrub::new();
    scrub.add(&t.access_token);
    scrub.add(&t.refresh_token);
    if let Some(a) = keep::app(root) {
        scrub.add(&a.id);
        scrub.add(&a.secret);
    }
    let mut rd = Reader {
        client,
        bearer: Zeroizing::new(format!("Bearer {}", t.access_token)),
        scrub,
    };
    drop(t);

    let (v, r) = rd.get(ACCOUNT_NUMBERS_PATH);
    let mut hashes: Vec<Zeroizing<String>> = Vec::new();
    if let Some(v) = &v {
        rep.shapes.insert("account_numbers".into(), shape(v));
    }
    rep.accounts = Some(r.map(|()| {
        let list = v
            .as_ref()
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut shown = Vec::new();
        for a in &list {
            if let Some(n) = a["accountNumber"].as_str() {
                rd.scrub.add(n);
                shown.push(mask(n));
            }
            if let Some(h) = a["hashValue"].as_str() {
                rd.scrub.add(h);
                hashes.push(Zeroizing::new(h.to_string()));
            }
        }
        shown
    }));

    let plain = |h: &str| {
        !h.is_empty()
            && h.len() <= 128
            && h.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    if hashes.first().is_some_and(|h| !plain(h)) {
        rep.account = Some(Err(
            "Schwab's account hash is not in the form expected; it was not put in an address"
                .into(),
        ));
    } else if let Some(h) = hashes.first() {
        let (v, r) = rd.get(&format!("{ACCOUNT_PATH}{}?fields=positions", h.as_str()));
        if let Some(v) = &v {
            rep.shapes.insert("account".into(), shape(v));
        }
        rep.account = Some(r.map(|()| {
            let a = v.as_ref().map(|v| &v["securitiesAccount"]);
            let balances = a.is_some_and(|a| a["currentBalances"].is_object());
            let n = a
                .and_then(|a| a["positions"].as_array())
                .map_or(0, Vec::len);
            (balances, n)
        }));
    }

    let (v, r) = rd.get(&format!("{QUOTES_PATH}?symbols={SYMBOL}"));
    if let Some(v) = &v {
        rep.shapes.insert("quote".into(), shape(v));
    }
    rep.quote = Some(r.map(|()| {
        let q = v.as_ref().map(|v| &v[SYMBOL]["quote"]);
        let last = q.and_then(|q| q["lastPrice"].as_f64());
        let at = q
            .and_then(|q| q["quoteTime"].as_i64())
            .and_then(DateTime::<Utc>::from_timestamp_millis);
        (last, at)
    }));

    let (v, r) = rd.get(&format!(
        "{PRICE_HISTORY_PATH}?symbol={SYMBOL}&{HISTORY_QUERY}"
    ));
    if let Some(v) = &v {
        rep.shapes.insert("price_history".into(), shape(v));
    }
    rep.bars = Some(r.map(|()| {
        v.as_ref()
            .and_then(|v| v["candles"].as_array())
            .map_or(0, Vec::len)
    }));
    rep
}

pub fn shapes_file(rep: &Report, now: DateTime<Utc>) -> String {
    let v = json!({
        "written": now.format("%Y-%m-%d").to_string(),
        "answers": Value::Object(rep.shapes.clone()),
    });
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth;
    use crate::fake::Fake;
    use std::sync::Arc;

    const SECRETS: &[&str] = &[
        "CLIENT-ID-0001",
        "CLIENT-SECRET-0001",
        "THE-CODE-0001@",
        "REFRESH-TOKEN-VALUE-0001",
        "ACCESS-TOKEN-VALUE-0001",
        "ID-TOKEN-VALUE-0001",
        "11112222",
        "33334444",
        "HASHVALUE0123456789ABCDEF0123456789ABCDEF",
        "HASHVALUE2",
        "98765.43",
    ];

    fn every_text(rep: &Report) -> String {
        format!("{rep:?}\n{}", shapes_file(rep, Utc::now()))
    }

    fn signed_in(fake: Arc<Fake>) -> (tempfile::TempDir, Client) {
        let d = tempfile::tempdir().unwrap();
        keep::save_app(d.path(), SECRETS[0], SECRETS[1]).unwrap();
        let c = Client::with(fake);
        auth::sign_in(
            d.path(),
            &c,
            SECRETS[2],
            "https://127.0.0.1",
            &[],
            Utc::now(),
        )
        .unwrap();
        (d, c)
    }

    #[test]
    fn the_code_is_swapped_once_with_the_callback_used() {
        let fake = Arc::new(Fake::full());
        let (d, _) = signed_in(fake.clone());
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        let (m, url, auth, form) = &sent[0];
        assert_eq!(m, "POST");
        assert_eq!(url, "https://api.schwabapi.com/v1/oauth/token");
        assert!(auth.starts_with("Basic "));
        let want: Vec<(String, String)> = [
            ("grant_type", "authorization_code"),
            ("code", SECRETS[2]),
            ("redirect_uri", "https://127.0.0.1"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(form, &want);
        let t = keep::tokens(d.path()).unwrap();
        assert_eq!(t.refresh_until - t.signed_in_at, auth::REFRESH_FOR);
    }

    #[test]
    fn a_renewal_keeps_the_weekly_end() {
        let fake = Arc::new(Fake::full());
        let (d, c) = signed_in(fake.clone());
        let before = keep::tokens(d.path()).unwrap();
        let later = Utc::now() + chrono::Duration::hours(1);
        let t = auth::renew(d.path(), &c, later).unwrap();
        assert_eq!(t.refresh_until, before.refresh_until);
        assert!(t.access_until > before.access_until);
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent[1].3[0], ("grant_type".into(), "refresh_token".into()));
        let after_end = before.refresh_until + chrono::Duration::seconds(1);
        drop(sent);
        let n = fake.count();
        let e = auth::renew(d.path(), &c, after_end).unwrap_err();
        assert!(e.ended());
        assert_eq!(fake.count(), n, "nothing is sent after the week");
    }

    #[test]
    fn a_refused_renewal_says_schwabs_words_without_a_secret() {
        let fake = Arc::new(Fake::full());
        let (d, c) = signed_in(fake.clone());
        fake.answer(
            crate::TOKEN_PATH,
            400,
            r#"{"error":"invalid_grant","error_description":"refresh token REFRESH-TOKEN-VALUE-0001 for CLIENT-ID-0001 is not valid"}"#,
        );
        let e = auth::renew(d.path(), &c, Utc::now()).unwrap_err();
        assert!(e.ended());
        for (status, body) in [
            (403, "Forbidden"),
            (400, r#"{"error":"invalid_client"}"#),
            (401, r#"{"error":"invalid_client"}"#),
            (400, "Bad Request"),
            (503, "Service Unavailable"),
        ] {
            fake.answer(crate::TOKEN_PATH, status, body);
            let e = auth::renew(d.path(), &c, Utc::now()).unwrap_err();
            assert!(!e.ended(), "{status} {body}");
        }
        fake.answer(
            crate::TOKEN_PATH,
            400,
            r#"{"error":"refresh_token_authentication_error","error_description":"Failed refresh token authentication"}"#,
        );
        assert!(auth::renew(d.path(), &c, Utc::now()).unwrap_err().ended());
        let page = format!("<html>{}</html>", "words ".repeat(5000));
        fake.answer(crate::TOKEN_PATH, 502, &page);
        let long = auth::renew(d.path(), &c, Utc::now()).unwrap_err();
        assert!(long.text.chars().count() <= auth::WORDS_MAX + 1);
        let w = e.words();
        assert!(
            w.contains("invalid_grant") && w.contains("is not valid"),
            "{w}"
        );
        for s in SECRETS {
            assert!(!w.contains(s), "{s} in {w}");
        }
    }

    #[test]
    fn a_hash_not_in_the_expected_form_is_never_put_in_an_address() {
        let fake = Arc::new(Fake::full());
        let (d, c) = signed_in(fake.clone());
        fake.answer(
            crate::ACCOUNT_NUMBERS_PATH,
            200,
            r#"[{"accountNumber":"11112222","hashValue":"../../x?y=1"}]"#,
        );
        let n = fake.count();
        let rep = test(d.path(), &c, Utc::now());
        let e = rep.account.unwrap().unwrap_err();
        assert!(e.contains("not in the form expected"), "{e}");
        assert_eq!(fake.count() - n, 3, "the account read was not sent");
    }

    #[test]
    fn the_test_reads_once_each_and_shows_nothing_secret() {
        let fake = Arc::new(Fake::full());
        let (d, c) = signed_in(fake.clone());
        let n = fake.count();
        let rep = test(d.path(), &c, Utc::now());
        assert_eq!(fake.count() - n, 4, "four reads, once each");
        assert_eq!(
            rep.accounts.as_ref().unwrap().as_ref().unwrap(),
            &vec!["…222".to_string(), "…444".to_string()]
        );
        assert_eq!(rep.account.as_ref().unwrap().as_ref().unwrap(), &(true, 2));
        let (last, at) = rep.quote.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(*last, Some(601.25));
        assert!(at.is_some());
        assert_eq!(rep.bars.as_ref().unwrap().as_ref().unwrap(), &2);
        let text = every_text(&rep);
        for s in SECRETS {
            assert!(!text.contains(s), "{s} in {text}");
        }
        for k in ["account_numbers", "account", "quote", "price_history"] {
            assert!(rep.shapes.contains_key(k), "{k}");
        }
        let sent = fake.sent.lock().unwrap();
        assert!(sent[n..].iter().all(|(m, ..)| m == "GET"));
        assert!(sent[n + 1].1.ends_with("?fields=positions"));
        assert!(sent[n + 3].1.contains(HISTORY_QUERY));
    }

    #[test]
    fn a_refused_read_shows_schwabs_status_and_words_scrubbed() {
        let fake = Arc::new(Fake::full());
        let (d, c) = signed_in(fake.clone());
        fake.answer(
            crate::QUOTES_PATH,
            401,
            r#"{"errors":[{"status":"401","title":"Unauthorized","detail":"Client not authorized for ACCESS-TOKEN-VALUE-0001"}]}"#,
        );
        fake.answer(
            "/trader/v1/accounts/HASHVALUE0123456789ABCDEF0123456789ABCDEF",
            500,
            r#"{"message":"account 11112222 HASHVALUE0123456789ABCDEF0123456789ABCDEF failed","errors":["x"]}"#,
        );
        let rep = test(d.path(), &c, Utc::now());
        let q = rep.quote.as_ref().unwrap().as_ref().unwrap_err();
        assert!(
            q.starts_with("Schwab answered 401: ") && q.contains("Client not authorized"),
            "{q}"
        );
        let a = rep.account.as_ref().unwrap().as_ref().unwrap_err();
        assert!(a.contains("Schwab answered 500"), "{a}");
        let text = every_text(&rep);
        for s in SECRETS {
            assert!(!text.contains(s), "{s} in {text}");
        }
        assert!(
            rep.shapes.contains_key("quote"),
            "an error's shape is kept too"
        );
    }

    #[test]
    fn not_signed_in_sends_nothing() {
        let fake = Arc::new(Fake::full());
        let d = tempfile::tempdir().unwrap();
        let rep = test(d.path(), &Client::with(fake.clone()), Utc::now());
        assert!(rep.problem.is_some());
        assert_eq!(fake.count(), 0);
    }

    #[test]
    fn the_test_itself_never_renews() {
        let fake = Arc::new(Fake::full());
        let (d, c) = signed_in(fake.clone());
        let n = fake.count();
        let later = Utc::now() + chrono::Duration::hours(1);
        let rep = test(d.path(), &c, later);
        assert!(
            rep.problem.as_deref().unwrap().contains("not renewed"),
            "{rep:?}"
        );
        assert_eq!(fake.count(), n, "nothing sent, no renewal");
    }
}
