use std::collections::HashSet;

use serde_json::Value;

use crate::shapes::{self, Account, CryptoAsset, Order, Position, Transfer};
use crate::spec::{CryptoSpec, OrderSpec};
use crate::{
    ACCOUNT_PATH, ACTIVITIES_PATH, BY_CLIENT_ID_PATH, CRYPTO_ASSETS_PATH, Client, Fail,
    ORDERS_PATH, POSITIONS_PATH,
};

pub const MAX_OPEN_PAGES: usize = 10;
/// Pages of account activities, of ACTIVITIES_A_PAGE each, read for one answer.
pub const MAX_ACTIVITY_PAGES: usize = 20;
const ACTIVITIES_A_PAGE: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Open,
    Recent,
}

pub fn order_id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

pub fn client_order_id_ok(cid: &str) -> bool {
    (1..=48).contains(&cid.len())
        && cid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

fn not_sent(f: Fail) -> String {
    match f {
        Fail::NotSent(w) => format!("not asked: {w}"),
        Fail::Lost(w) => format!("no answer from Alpaca: {w}"),
    }
}

fn valid_until(ts: &str) -> Option<String> {
    let rest = ts.strip_suffix('Z')?;
    let (head, frac) = rest.split_once('.').unwrap_or((rest, ""));
    let b = head.as_bytes();
    if b.len() != 19
        || [4, 7].iter().any(|&i| b[i] != b'-')
        || b[10] != b'T'
        || [13, 16].iter().any(|&i| b[i] != b':')
        || [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
            .iter()
            .any(|&i| !b[i].is_ascii_digit())
        || frac.len() > 9
        || !frac.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(ts.to_string())
}

impl Client {
    fn read(&self, path: &str) -> Result<Option<Value>, String> {
        let r = self.send("GET", path, None).map_err(not_sent)?;
        if r.status == 404 {
            return Ok(None);
        }
        if r.status == 429 {
            return Err("Alpaca is busy, try again".into());
        }
        if !(200..300).contains(&r.status) {
            return Err(self.keys.scrub(&format!(
                "Alpaca answered {}: {}",
                r.status,
                shapes::words(&r.body)
            )));
        }
        serde_json::from_str(&r.body)
            .map(Some)
            .map_err(|_| "Alpaca's answer was not JSON".to_string())
    }

    fn read_found(&self, what: &str, path: &str) -> Result<Value, String> {
        self.read(path)?
            .ok_or_else(|| format!("Alpaca answered 404 to the {what}"))
    }

    pub fn account(&self) -> Result<Account, String> {
        shapes::account(&self.read_found("account", ACCOUNT_PATH)?)
    }

    /// The account these keys reach: Ok(None) when the answer came but names none.
    pub fn account_identity(&self) -> Result<Option<shapes::AccountId>, String> {
        Ok(shapes::account_id(&self.read_found("account", ACCOUNT_PATH)?).ok())
    }

    pub fn positions(&self) -> Result<Vec<Position>, String> {
        shapes::positions(&self.read_found("positions", POSITIONS_PATH)?)
    }

    /// The deposits, withdrawals and other transfers listed since `from` (YYYY-MM-DD): all of
    /// them, or an error.
    pub fn transfers(&self, from: &str) -> Result<Vec<Transfer>, String> {
        let first = format!(
            "{ACTIVITIES_PATH}?category=non_trade_activity&direction=asc&page_size={ACTIVITIES_A_PAGE}&after={from}"
        );
        let mut path = first.clone();
        let mut out = vec![];
        for _ in 0..MAX_ACTIVITY_PAGES {
            let page = self.read_found("account activities", &path)?;
            let Some(rows) = page.as_array() else {
                return Err("Alpaca's account activities were not a list".into());
            };
            out.extend(rows.iter().filter_map(shapes::transfer));
            if rows.len() < ACTIVITIES_A_PAGE {
                return Ok(out);
            }
            let next = rows
                .last()
                .and_then(|r| r["id"].as_str())
                .map(|id| format!("{first}&page_token={id}"));
            match next {
                Some(n) if n != path => path = n,
                _ => return Err("Alpaca's full activities page had no new page after it".into()),
            }
        }
        Err("Alpaca lists more account activities than are read here".into())
    }

    /// Alpaca's crypto pairs, each with its least size and increments.
    pub fn crypto_assets(&self) -> Result<Vec<CryptoAsset>, String> {
        shapes::crypto_assets(&self.read_found("crypto assets", CRYPTO_ASSETS_PATH)?)
    }

    /// Only Alpaca's own "crypto" for the symbol says yes: an unread or unclear answer sends
    /// the stock order as before. Asked by the ticket's checks, before its last quote-age check.
    pub fn alpaca_says_crypto(&self, symbol: &str) -> bool {
        crate::spec::pair_or_stock(symbol)
            && matches!(
                self.read(&format!("/v2/assets/{symbol}")),
                Ok(Some(v)) if v["class"].as_str() == Some("crypto")
            )
    }

    pub fn orders(&self, which: Which, limit: u32) -> Result<Vec<Order>, String> {
        let status = match which {
            Which::Open => "open",
            Which::Recent => "all",
        };
        let limit = limit.clamp(1, 500);
        let path = format!("{ORDERS_PATH}?status={status}&limit={limit}&direction=desc");
        shapes::orders(&self.read_found("orders", &path)?)
    }

    pub fn open_orders(&self, page_size: u32) -> Result<Vec<Order>, String> {
        let limit = page_size.clamp(1, 500);
        let mut all = Vec::new();
        let mut seen_ids = HashSet::new();
        let mut seen_cursors = HashSet::new();
        let mut until: Option<String> = None;
        for page in 0..MAX_OPEN_PAGES {
            let path = match &until {
                None => format!("{ORDERS_PATH}?status=open&limit={limit}&direction=desc"),
                Some(u) => {
                    format!("{ORDERS_PATH}?status=open&limit={limit}&direction=desc&until={u}")
                }
            };
            let batch = shapes::orders(&self.read_found("orders", &path)?)?;
            let raw_len = batch.len();
            let last_ts = batch.last().and_then(|o| o.submitted_at.clone());
            for o in batch {
                if seen_ids.insert(o.id.clone()) {
                    all.push(o);
                }
            }
            if raw_len < limit as usize {
                return Ok(all);
            }
            if page + 1 == MAX_OPEN_PAGES {
                return Err(format!(
                    "Alpaca has more than {MAX_OPEN_PAGES} pages of open orders; cancel or wait"
                ));
            }
            let Some(next_u) = last_ts.as_deref().and_then(valid_until) else {
                return Err("Alpaca's full open-orders page had no timestamp cursor".into());
            };
            if !seen_cursors.insert(next_u.clone()) {
                return Err("Alpaca repeated an open-orders timestamp cursor".into());
            }
            until = Some(next_u);
        }
        Ok(all)
    }

    pub fn order(&self, id: &str) -> Result<Option<Order>, String> {
        if !order_id_ok(id) {
            return Err("not an Alpaca order id; not asked".into());
        }
        match self.read(&format!("{ORDERS_PATH}/{id}"))? {
            Some(v) => shapes::order(&v).map(Some),
            None => Ok(None),
        }
    }

    pub fn order_by_client_id(&self, cid: &str) -> Result<Option<Order>, String> {
        if !client_order_id_ok(cid) {
            return Err("not a client_order_id this program makes; not asked".into());
        }
        match self.read(&format!("{BY_CLIENT_ID_PATH}?client_order_id={cid}"))? {
            Some(v) => {
                let o = shapes::order(&v)?;
                if o.client_order_id != cid {
                    return Err("Alpaca answered with another order's client_order_id".into());
                }
                Ok(Some(o))
            }
            None => Ok(None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    Taken(Box<Order>),
    Refused {
        status: u16,
        words: String,
    },
    NotSent(String),
    Unclear {
        client_order_id: String,
        why: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cancel {
    /// Alpaca took the request, not the cancel: the order may read
    /// pending_cancel, and may still fill, until it reads canceled.
    Asked,
    /// Alpaca's 422: the order cannot be cancelled now.
    NotCancelable(String),
    Refused {
        status: u16,
        words: String,
    },
    NotSent(String),
    Unclear(String),
}

impl std::fmt::Display for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Cancel::Asked => f.write_str("cancel asked"),
            Cancel::NotCancelable(w) => write!(f, "not cancelable: {w}"),
            Cancel::Refused { status, words } => {
                write!(f, "cancel refused: Alpaca answered {status}: {words}")
            }
            Cancel::NotSent(w) => write!(f, "cancel not asked: {w}"),
            Cancel::Unclear(w) => write!(f, "cancel unclear, read the order: {w}"),
        }
    }
}

impl Client {
    /// Places a stock order. A crypto spec is another type and cannot be given here:
    ///
    /// ```
    /// fn stock(c: &alpaca::Client, s: &alpaca::spec::OrderSpec) {
    ///     let _ = c.place(s);
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// fn crypto(c: &alpaca::Client, s: &alpaca::spec::CryptoSpec) {
    ///     let _ = c.place(s);
    /// }
    /// ```
    pub fn place(&self, spec: &OrderSpec) -> Placed {
        self.place_body(spec.client_order_id(), spec.body())
    }

    /// Places a crypto order. A stock spec is another type and cannot be given here:
    ///
    /// ```
    /// fn crypto(c: &alpaca::Client, s: &alpaca::spec::CryptoSpec) {
    ///     let _ = c.place_crypto(s);
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// fn stock(c: &alpaca::Client, s: &alpaca::spec::OrderSpec) {
    ///     let _ = c.place_crypto(s);
    /// }
    /// ```
    pub fn place_crypto(&self, spec: &CryptoSpec) -> Placed {
        self.place_body(spec.client_order_id(), spec.body())
    }

    fn place_body(&self, cid: &str, body: String) -> Placed {
        let cid = cid.to_string();
        if !self.spent.lock().expect("spent").insert(cid.clone()) {
            return Placed::NotSent(
                "this client_order_id was sent once already; read it by its client_order_id".into(),
            );
        }
        let unclear = |why: String| Placed::Unclear {
            client_order_id: cid.clone(),
            why,
        };
        let r = match self.send("POST", ORDERS_PATH, Some(body)) {
            Err(Fail::NotSent(w)) => {
                // Held back by this program's own pace before any connection: the id was not used.
                if crate::pace_refused(&w) {
                    self.spent.lock().expect("spent").remove(&cid);
                }
                return Placed::NotSent(w);
            }
            Err(Fail::Lost(w)) => return unclear(w),
            Ok(r) => r,
        };
        let said = || self.keys.scrub(&shapes::words(&r.body));
        match r.status {
            200..=299 => match serde_json::from_str::<Value>(&r.body).map(|v| shapes::order(&v)) {
                Ok(Ok(o)) if o.client_order_id == cid => Placed::Taken(Box::new(o)),
                Ok(Ok(_)) => unclear("Alpaca answered with another order's client_order_id".into()),
                _ => unclear("Alpaca's answer to the order did not read".into()),
            },
            408 => unclear(format!("Alpaca answered 408: {}", said())),
            400..=499 => Placed::Refused {
                status: r.status,
                words: said(),
            },
            s => unclear(format!("Alpaca answered {s}: {}", said())),
        }
    }

    pub fn cancel(&self, id: &str) -> Cancel {
        if !order_id_ok(id) {
            return Cancel::NotSent("not an Alpaca order id; not asked".into());
        }
        let r = match self.send("DELETE", &format!("{ORDERS_PATH}/{id}"), None) {
            Err(Fail::NotSent(w)) => return Cancel::NotSent(w),
            Err(Fail::Lost(w)) => return Cancel::Unclear(w),
            Ok(r) => r,
        };
        let said = || self.keys.scrub(&shapes::words(&r.body));
        match r.status {
            200..=299 => Cancel::Asked,
            422 => Cancel::NotCancelable(said()),
            408 => Cancel::Unclear(format!("Alpaca answered 408: {}", said())),
            400..=499 => Cancel::Refused {
                status: r.status,
                words: said(),
            },
            s => Cancel::Unclear(format!("Alpaca answered {s}: {}", said())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::{Side, Status};
    use crate::testing::client;

    const ORDER: &str = r#"{"id":"61e69015-8549-4bfd-b9c3-01e75843f47d","client_order_id":"me-1","symbol":"SPY","side":"sell","type":"market","time_in_force":"day","qty":"2","notional":null,"limit_price":null,"filled_qty":"2","filled_avg_price":"601.1","status":"filled"}"#;

    #[test]
    fn the_account_and_positions_read_typed() {
        let (c, t) = client();
        t.answer(
            "GET",
            ACCOUNT_PATH,
            200,
            r#"{"account_number":"PA3XYZ123","status":"ACTIVE","currency":"USD","cash":"99000.5","buying_power":"198001","trading_blocked":true,"account_blocked":false}"#,
        );
        t.answer(
            "GET",
            POSITIONS_PATH,
            200,
            r#"[{"symbol":"SPY","qty":"1.25","side":"long","avg_entry_price":"600","market_value":"751.5"}]"#,
        );
        let a = c.account().unwrap();
        assert_eq!((a.cash.as_str(), a.trading_blocked), ("99000.5", true));
        assert_eq!(a.buying_power, "198001");
        let p = c.positions().unwrap();
        assert_eq!((p[0].symbol.as_str(), p[0].qty.as_str()), ("SPY", "1.25"));
    }

    #[test]
    fn transfers_are_read_to_the_last_page_and_only_what_is_known_in_dollars_has_any() {
        let (c, t) = client();
        let first = "/v2/account/activities?category=non_trade_activity&direction=asc&page_size=100&after=2026-11-21";
        let fees: Vec<Value> = (0..100)
            .map(|i| serde_json::json!({"id": format!("20261201::{i}"), "activity_type": "FEE", "net_amount": "-0.02"}))
            .collect();
        t.answer("GET", first, 200, &serde_json::json!(fees).to_string());
        t.answer(
            "GET",
            &format!("{first}&page_token=20261201::99"),
            200,
            r#"[{"id":"1","activity_type":"CSD","net_amount":"500","status":"executed","created_at":"2026-12-02T15:00:00Z","date":"2026-12-02"},
                {"id":"2","activity_type":"CSW","net_amount":"-40.5"},
                {"id":"3","activity_type":"CSW","net_amount":"40.5"},
                {"id":"4","activity_type":"CSD","net_amount":"500","status":"canceled"},
                {"id":"5","activity_type":"ACATS","net_amount":"0"},
                {"id":"6","activity_type":"DIV","net_amount":"1.02"},
                {"id":"7","activity_type":"NEWKIND","net_amount":"9"}]"#,
        );
        let l = c.transfers("2026-11-21").unwrap();
        assert_eq!(l[0].created_at.as_deref(), Some("2026-12-02T15:00:00Z"));
        assert_eq!(l[0].date.as_deref(), Some("2026-12-02"));
        let dollars: Vec<_> = l.iter().map(|x| x.dollars).collect();
        assert_eq!(dollars, [Some(500.0), Some(-40.5), None, None, None, None]);
        assert!(t.sent.lock().unwrap().iter().all(|s| s.0 == "GET"));

        t.answer("GET", first, 200, r#"{"message":"x"}"#);
        assert!(c.transfers("2026-11-21").is_err());
        fn full(id: &str) -> String {
            let one = serde_json::json!({"id": id, "activity_type": "FEE"});
            serde_json::json!(vec![one; 100]).to_string()
        }
        t.answer("GET", first, 200, &full("a"));
        t.answer("GET", &format!("{first}&page_token=a"), 200, &full("a"));
        assert!(c.transfers("2026-11-21").is_err(), "the same page again");
    }

    #[test]
    fn orders_are_asked_open_or_recent() {
        let (c, t) = client();
        t.answer("GET", ORDERS_PATH, 200, &format!("[{ORDER}]"));
        let o = c.orders(Which::Open, 50).unwrap();
        assert_eq!(o[0].side, Side::Sell);
        assert_eq!(o[0].status, Status::Filled);
        c.orders(Which::Recent, 9999).unwrap();
        let sent = t.sent.lock().unwrap();
        assert!(
            sent[0]
                .1
                .ends_with("/v2/orders?status=open&limit=50&direction=desc")
        );
        assert!(
            sent[1]
                .1
                .ends_with("/v2/orders?status=all&limit=500&direction=desc")
        );
    }

    #[test]
    fn one_order_by_id_or_by_client_order_id() {
        let (c, t) = client();
        t.answer(
            "GET",
            "/v2/orders/61e69015-8549-4bfd-b9c3-01e75843f47d",
            200,
            ORDER,
        );
        t.answer("GET", BY_CLIENT_ID_PATH, 200, ORDER);
        let o = c
            .order("61e69015-8549-4bfd-b9c3-01e75843f47d")
            .unwrap()
            .unwrap();
        assert_eq!(o.filled_avg_price.as_deref(), Some("601.1"));
        assert!(
            c.order("00000000-0000-0000-0000-000000000000")
                .unwrap()
                .is_none()
        );
        let o = c.order_by_client_id("me-1").unwrap().unwrap();
        assert_eq!(o.client_order_id, "me-1");
        assert!(
            c.order_by_client_id("me-2")
                .unwrap_err()
                .contains("another order")
        );
        assert!(
            t.sent.lock().unwrap()[2]
                .1
                .ends_with("orders:by_client_order_id?client_order_id=me-1")
        );
    }

    #[test]
    fn a_bad_id_is_not_asked() {
        let (c, t) = client();
        for id in ["", "../account", "abc?x=1", "zz"] {
            assert!(c.order(id).is_err(), "{id}");
        }
        let long = "a".repeat(49);
        for cid in ["", "a b", "x&status=all", long.as_str()] {
            assert!(c.order_by_client_id(cid).is_err(), "{cid}");
        }
        assert_eq!(t.sent.lock().unwrap().len(), 0);
    }

    #[test]
    fn a_refusal_or_no_answer_is_plain_words() {
        let (c, t) = client();
        t.answer(
            "GET",
            ACCOUNT_PATH,
            403,
            r#"{"code":40310000,"message":"forbidden for PKTESTKEYID0001"}"#,
        );
        assert_eq!(
            c.account().unwrap_err(),
            "Alpaca answered 403: forbidden for [key]"
        );
        t.fail(
            "GET",
            POSITIONS_PATH,
            Fail::Lost("the connection to Alpaca broke or timed out".into()),
        );
        assert_eq!(
            c.positions().unwrap_err(),
            "no answer from Alpaca: the connection to Alpaca broke or timed out"
        );
        t.answer("GET", ORDERS_PATH, 200, "<html>");
        assert_eq!(
            c.orders(Which::Open, 5).unwrap_err(),
            "Alpaca's answer was not JSON"
        );
        assert!(c.account().is_err());
    }

    fn spec(cid: &str) -> OrderSpec {
        OrderSpec::new(&crate::spec::Draft {
            symbol: "SPY",
            side: Side::Sell,
            order_type: crate::spec::OrderType::Market,
            qty: Some("2"),
            notional: None,
            limit_price: None,
            client_order_id: cid,
            extended_hours: false,
        })
        .unwrap()
    }

    fn posts(t: &crate::testing::Canned) -> usize {
        t.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.0 == "POST")
            .count()
    }

    #[test]
    fn a_place_alpaca_took_reads_as_its_order() {
        let (c, t) = client();
        t.answer("POST", ORDERS_PATH, 200, ORDER);
        let Placed::Taken(o) = c.place(&spec("me-1")) else {
            panic!("not taken")
        };
        assert_eq!(o.id, "61e69015-8549-4bfd-b9c3-01e75843f47d");
        let sent = t.sent.lock().unwrap();
        let body: Value = serde_json::from_str(sent[0].2.as_deref().unwrap()).unwrap();
        assert_eq!(body["time_in_force"], "day");
        assert_eq!(body["client_order_id"], "me-1");
    }

    #[test]
    fn a_refused_place_says_alpaca_s_words() {
        for status in [400, 403, 422, 429] {
            let (c, t) = client();
            t.answer(
                "POST",
                ORDERS_PATH,
                status,
                r#"{"code":40310000,"message":"insufficient buying power"}"#,
            );
            assert_eq!(
                c.place(&spec("me-1")),
                Placed::Refused {
                    status,
                    words: "insufficient buying power".into()
                }
            );
        }
    }

    #[test]
    fn a_429_place_at_the_fake_keeps_no_order() {
        use crate::fake::{Fake, NextPlace};
        let f = std::sync::Arc::new(Fake::paper());
        let c = crate::Client::with(crate::testing::keys(), f.clone());
        f.next_place(NextPlace::Refuse(429, "rate limit exceeded".into()));
        assert_eq!(
            c.place(&spec("me-1")),
            Placed::Refused {
                status: 429,
                words: "rate limit exceeded".into()
            }
        );
        assert!(matches!(c.place(&spec("me-1")), Placed::NotSent(_)));
        assert_eq!(f.count("POST"), 1);
        assert_eq!(f.orders_kept(), 0);
        assert_eq!(c.order_by_client_id("me-1").unwrap(), None);
    }

    #[test]
    fn a_429_refuses_a_place_never_sent_again_and_a_read_is_busy() {
        let (c, t) = client();
        t.answer(
            "POST",
            ORDERS_PATH,
            429,
            r#"{"code":42910000,"message":"rate limit exceeded"}"#,
        );
        let p = c.place(&spec("me-1"));
        assert_eq!(
            p,
            Placed::Refused {
                status: 429,
                words: "rate limit exceeded".into()
            }
        );
        assert!(matches!(c.place(&spec("me-1")), Placed::NotSent(_)));
        assert_eq!(posts(&t), 1);
        for path in [ACCOUNT_PATH, POSITIONS_PATH, ORDERS_PATH, BY_CLIENT_ID_PATH] {
            t.answer("GET", path, 429, r#"{"message":"rate limit exceeded"}"#);
        }
        t.answer(
            "GET",
            "/v2/orders/61e69015-8549-4bfd-b9c3-01e75843f47d",
            429,
            "",
        );
        let busy = "Alpaca is busy, try again";
        assert_eq!(c.account().unwrap_err(), busy);
        assert_eq!(c.positions().unwrap_err(), busy);
        assert_eq!(c.orders(Which::Open, 5).unwrap_err(), busy);
        assert_eq!(c.order_by_client_id("me-1").unwrap_err(), busy);
        assert_eq!(
            c.order("61e69015-8549-4bfd-b9c3-01e75843f47d").unwrap_err(),
            busy
        );
        assert_eq!(posts(&t), 1);
    }

    #[test]
    fn a_place_with_no_clear_answer_is_unclear_and_never_sent_again() {
        let lost = [
            Err(Fail::Lost(
                "the connection to Alpaca broke or timed out".into(),
            )),
            Ok((500, "internal".to_string())),
            Ok((503, String::new())),
            Ok((408, String::new())),
            Ok((200, "<html>".to_string())),
            Ok((200, ORDER.replace("me-1", "me-9"))),
        ];
        for a in lost {
            let (c, t) = client();
            match &a {
                Err(f) => t.fail("POST", ORDERS_PATH, f.clone()),
                Ok((s, b)) => t.answer("POST", ORDERS_PATH, *s, b),
            }
            let p = c.place(&spec("me-1"));
            assert!(
                matches!(&p, Placed::Unclear { client_order_id, .. } if client_order_id == "me-1"),
                "{a:?}: {p:?}"
            );
            let again = c.place(&spec("me-1"));
            assert!(
                matches!(&again, Placed::NotSent(w) if w.contains("sent once already")),
                "{again:?}"
            );
            assert_eq!(posts(&t), 1, "{a:?}");
            t.answer("GET", BY_CLIENT_ID_PATH, 200, ORDER);
            assert_eq!(
                c.order_by_client_id("me-1").unwrap().unwrap().status,
                Status::Filled
            );
            assert_eq!(posts(&t), 1);
        }
    }

    #[test]
    fn a_place_that_never_left_spends_its_id_too() {
        let (c, t) = client();
        t.fail(
            "POST",
            ORDERS_PATH,
            Fail::NotSent("no connection to Alpaca".into()),
        );
        assert_eq!(
            c.place(&spec("me-1")),
            Placed::NotSent("no connection to Alpaca".into())
        );
        assert!(matches!(c.place(&spec("me-1")), Placed::NotSent(_)));
        assert_eq!(posts(&t), 1);
        t.answer("POST", ORDERS_PATH, 200, &ORDER.replace("me-1", "me-2"));
        assert!(matches!(c.place(&spec("me-2")), Placed::Taken(_)));
    }

    #[test]
    fn a_place_this_program_s_pace_held_back_leaves_its_id_unspent() {
        let (c, t) = client();
        let pace = crate::TestPace::default();
        let c = Client {
            pace: pace.0.clone(),
            ..c
        };
        pace.fill_to(crate::PACE_PER_MINUTE + crate::SEND_READS_ABOVE + crate::PLACE_ABOVE);
        let p = c.place(&spec("me-1"));
        assert!(
            matches!(&p, Placed::NotSent(w) if w.contains("in the last minute")),
            "{p:?}"
        );
        assert_eq!(posts(&t), 0);
        assert!(!c.spent.lock().expect("spent").contains("me-1"));
    }

    #[test]
    fn a_cancel_is_asked_once() {
        let id = "61e69015-8549-4bfd-b9c3-01e75843f47d";
        let path = format!("{ORDERS_PATH}/{id}");
        let (c, t) = client();
        t.answer("DELETE", &path, 204, "");
        assert_eq!(c.cancel(id), Cancel::Asked);
        t.answer(
            "DELETE",
            &path,
            422,
            r#"{"code":42210000,"message":"order is not cancelable"}"#,
        );
        let not = c.cancel(id);
        assert_eq!(not, Cancel::NotCancelable("order is not cancelable".into()));
        assert_eq!(not.to_string(), "not cancelable: order is not cancelable");
        for status in [400, 403, 404, 429] {
            t.answer(
                "DELETE",
                &path,
                status,
                r#"{"code":40410000,"message":"order not found"}"#,
            );
            let r = c.cancel(id);
            assert_eq!(
                r,
                Cancel::Refused {
                    status,
                    words: "order not found".into()
                }
            );
            assert_eq!(
                r.to_string(),
                format!("cancel refused: Alpaca answered {status}: order not found")
            );
        }
        t.fail("DELETE", &path, Fail::Lost("timed out".into()));
        assert_eq!(c.cancel(id), Cancel::Unclear("timed out".into()));
        t.answer("DELETE", &path, 502, "");
        assert!(matches!(c.cancel(id), Cancel::Unclear(_)));
        assert!(matches!(c.cancel("../account"), Cancel::NotSent(_)));
        assert_eq!(t.sent.lock().unwrap().len(), 8);
    }

    #[test]
    fn a_204_reads_as_cancel_asked_never_cancelled() {
        let id = "61e69015-8549-4bfd-b9c3-01e75843f47d";
        let (c, t) = client();
        t.answer("DELETE", &format!("{ORDERS_PATH}/{id}"), 204, "");
        let a = c.cancel(id);
        assert_eq!(a, Cancel::Asked);
        assert_eq!(a.to_string(), "cancel asked");
        for words in [
            Cancel::Asked,
            Cancel::NotCancelable("x".into()),
            Cancel::Refused {
                status: 400,
                words: "x".into(),
            },
            Cancel::NotSent("x".into()),
            Cancel::Unclear("x".into()),
        ]
        .map(|c| c.to_string().to_lowercase())
        {
            assert!(
                !words.contains("cancelled") && !words.contains("canceled"),
                "{words}"
            );
        }
    }
}
