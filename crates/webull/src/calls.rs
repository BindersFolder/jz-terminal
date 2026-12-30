use std::collections::HashSet;

use serde_json::{Value, json};

use crate::shapes::{self, Account, Balance, Coin, Order, Position};
use crate::spec::{CryptoSpec, OrderSpec, account_id_ok, client_order_id_ok, crypto_symbol_ok};
use crate::{Call, Client, Fail, PlaceTurn, Resp, Room};

pub const MAX_COIN_PAGES: usize = 5;

fn not_sent(f: Fail) -> String {
    match f {
        Fail::NotSent(w) => format!("not asked: {w}"),
        Fail::Lost(w) => format!("no answer from Webull: {w}"),
    }
}

const TOO_MANY: &str = "too many open orders to check: cancel some or use the Webull app";

pub const MAX_OPEN_PAGES: usize = 10;

fn check_account(id: &str) -> Result<(), String> {
    if account_id_ok(id) {
        Ok(())
    } else {
        Err("not a Webull account id; not asked".into())
    }
}

/// Webull's words for an order it does not find by the account and client_order_id asked for, as
/// its own FAQ gives them. Its other refusals under this code say nothing of the order.
fn no_such_order(r: &Resp) -> bool {
    let v: Value = serde_json::from_str(&r.body).unwrap_or_default();
    let is = |k: &str, words: &str| {
        let said = v[k].as_str().unwrap_or_default().trim_end_matches('.');
        said.eq_ignore_ascii_case(words)
    };
    r.status == 417 && is("error_code", "OPENAPI_PARAM_ERR") && is("message", "Order not present")
}

impl Client {
    fn clean<T>(&self, r: Result<T, String>) -> Result<T, String> {
        r.map_err(|e| self.keys.scrub(&e))
    }

    fn scrub_value(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.keys.scrub(s),
            Value::Array(items) => {
                for x in items {
                    self.scrub_value(x);
                }
            }
            Value::Object(map) => {
                for x in map.values_mut() {
                    self.scrub_value(x);
                }
            }
            _ => {}
        }
    }

    fn read(&self, call: Call, query: &[(&str, &str)]) -> Result<Option<Value>, String> {
        self.ask(call, query, None)
    }

    pub(crate) fn ask(
        &self,
        call: Call,
        query: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<Option<Value>, String> {
        self.ask_leaving(call, query, body, 0)
    }

    fn ask_leaving(
        &self,
        call: Call,
        query: &[(&str, &str)],
        body: Option<String>,
        keep: usize,
    ) -> Result<Option<Value>, String> {
        if call.is_order() {
            return Err("an order is not asked here".into());
        }
        let r = self
            .send_in(call, query, body, Room::Take(keep))
            .map_err(not_sent)?;
        if r.status == 404 || (call == Call::Order && no_such_order(&r)) {
            return Ok(None);
        }
        if r.status == 429 {
            if call.is_data() {
                self.pace.cool(std::time::Instant::now());
            }
            return Err("Webull is busy, try again".into());
        }
        if !(200..300).contains(&r.status) {
            return Err(format!(
                "Webull answered {}: {}",
                r.status,
                self.keys.said(&r.body)
            ));
        }
        let list_write = matches!(
            call,
            Call::WatchlistCreate | Call::WatchlistAdd | Call::WatchlistDelete
        );
        let mut v: Value = if r.body.trim().is_empty() && list_write {
            Value::Null
        } else {
            serde_json::from_str(&r.body).map_err(|_| "Webull's answer was not JSON".to_string())?
        };
        if !call.is_token() {
            self.scrub_value(&mut v);
        }
        Ok(Some(v))
    }

    fn read_found(&self, call: Call, query: &[(&str, &str)]) -> Result<Value, String> {
        self.read(call, query)?
            .ok_or_else(|| format!("Webull answered 404 to {}", call.path()))
    }

    fn read_found_paced(&self, call: Call, query: &[(&str, &str)]) -> Result<Value, String> {
        let first = self.read_found(call, query);
        match first.as_ref().err().and_then(|e| crate::paced_wait(e)) {
            Some(wait) => {
                std::thread::sleep(wait);
                self.read_found(call, query)
            }
            None => first,
        }
    }

    pub fn accounts(&self) -> Result<Vec<Account>, String> {
        self.clean(shapes::accounts(&self.read_found(Call::Accounts, &[])?))
    }

    /// Webull's details for these coins (at most 100), every page of them.
    pub fn crypto_coins(&self, symbols: &[&str]) -> Result<Vec<Coin>, String> {
        self.coins_leaving(symbols, 0)
    }

    /// As crypto_coins, for a read that is not a coin sale's (the picker, a coin buy): it
    /// leaves the reads kept for sales.
    pub fn crypto_coins_not_a_sale(&self, symbols: &[&str]) -> Result<Vec<Coin>, String> {
        self.coins_leaving(symbols, crate::COINS_KEPT_FOR_SALES)
    }

    fn coins_leaving(&self, symbols: &[&str], keep: usize) -> Result<Vec<Coin>, String> {
        if symbols.is_empty() || symbols.len() > 100 || !symbols.iter().all(|s| crypto_symbol_ok(s))
        {
            return Err("1 to 100 coin symbols such as BTCUSD; not asked".into());
        }
        let joined = symbols.join(",");
        let mut all = Vec::new();
        let mut seen = HashSet::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_COIN_PAGES {
            let mut q = vec![("symbols", joined.as_str()), ("category", "US_CRYPTO")];
            if let Some(a) = &after {
                q.push(("pagination_key", a.as_str()));
            }
            // Webull's 404 is its "not found": none of these symbols is a coin it lists.
            let Some(v) = self.ask_leaving(Call::CryptoCoins, &q, None, keep)? else {
                return Ok(all);
            };
            let (page, next) = self.clean(shapes::coins(&v))?;
            all.extend(page);
            match next {
                None => return Ok(all),
                Some(n) if !seen.insert(n.clone()) => {
                    return Err("Webull gave the same coin page twice".into());
                }
                Some(n) => after = Some(n),
            }
        }
        Err(format!(
            "Webull has more than {MAX_COIN_PAGES} pages of coin details"
        ))
    }

    pub fn balance(&self, account_id: &str) -> Result<Balance, String> {
        check_account(account_id)?;
        self.clean(shapes::balance(
            &self.read_found(Call::Balance, &[("account_id", account_id)])?,
        ))
    }

    pub fn positions(&self, account_id: &str) -> Result<Vec<Position>, String> {
        check_account(account_id)?;
        self.clean(shapes::positions(
            &self.read_found(Call::Positions, &[("account_id", account_id)])?,
        ))
    }

    pub fn open_orders(&self, account_id: &str, page_size: u32) -> Result<Vec<Order>, String> {
        check_account(account_id)?;
        let n = page_size.clamp(1, 100).to_string();
        let mut all = Vec::new();
        let mut seen_cursors = HashSet::new();
        let mut after: Option<String> = None;
        for page in 0..MAX_OPEN_PAGES {
            let v = match &after {
                None => self.read_found(
                    Call::OpenOrders,
                    &[("account_id", account_id), ("page_size", &n)],
                )?,
                Some(cid) => self.read_found_paced(
                    Call::OpenOrders,
                    &[
                        ("account_id", account_id),
                        ("page_size", &n),
                        ("last_client_order_id", cid.as_str()),
                    ],
                )?,
            };
            let (orders, has_next) = self.clean(shapes::orders_page(&v))?;
            let size = page_size.clamp(1, 100) as usize;
            let unsaid = has_next.is_none() && orders.len() >= size;
            let next_cursor = orders.last().map(|o| o.client_order_id.clone());
            all.extend(orders);
            if !unsaid && has_next != Some(true) {
                return Ok(all);
            }
            let refuse = |said: String| if unsaid { TOO_MANY.to_string() } else { said };
            if page + 1 == MAX_OPEN_PAGES {
                return Err(refuse(format!(
                    "Webull has more than {MAX_OPEN_PAGES} pages of open orders; cancel or wait"
                )));
            }
            let Some(cid) = next_cursor.filter(|c| client_order_id_ok(c)) else {
                return Err(refuse(
                    "Webull indicated another page of open orders without a cursor".into(),
                ));
            };
            if !seen_cursors.insert(cid.clone()) {
                return Err(refuse("Webull repeated an open-orders page cursor".into()));
            }
            after = Some(cid);
        }
        Ok(all)
    }

    pub fn order(&self, account_id: &str, cid: &str) -> Result<Option<Order>, String> {
        check_account(account_id)?;
        if !client_order_id_ok(cid) {
            return Err("not a client_order_id this program makes; not asked".into());
        }
        let Some(v) = self.read(
            Call::Order,
            &[("account_id", account_id), ("client_order_id", cid)],
        )?
        else {
            return Ok(None);
        };
        if v.is_null() || v.as_object().is_some_and(|o| o.is_empty()) {
            return Ok(None);
        }
        let mut found = self.clean(shapes::order(&v))?;
        if found.len() != 1 {
            return Err(format!(
                "Webull answered {} orders for one client_order_id",
                found.len()
            ));
        }
        let o = found.remove(0);
        if o.client_order_id != cid {
            return Err("Webull answered with another order's client_order_id".into());
        }
        Ok(Some(o))
    }
}

/// What became of a place. Webull's 200 is its gateway's acceptance only:
/// the order may still fail later (risk, clearing); read it by its
/// client_order_id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    Accepted {
        client_order_id: String,
        order_id: Option<String>,
    },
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

impl std::fmt::Display for Placed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Placed::Accepted { .. } => f.write_str("accepted by Webull's gateway"),
            Placed::Refused { status, words } => {
                write!(f, "refused: Webull answered {status}: {words}")
            }
            Placed::NotSent(w) => write!(f, "not sent: {w}"),
            Placed::Unclear { why, .. } => {
                write!(f, "unclear, read it by its client_order_id: {why}")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cancel {
    Asked,
    Refused { status: u16, words: String },
    NotSent(String),
    Unclear(String),
}

impl std::fmt::Display for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Cancel::Asked => f.write_str("cancel asked"),
            Cancel::Refused { status, words } => {
                write!(f, "cancel refused: Webull answered {status}: {words}")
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
    /// fn stock(c: &webull::Client, s: &webull::spec::OrderSpec) {
    ///     let _ = c.place("A1", s);
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// fn crypto(c: &webull::Client, s: &webull::spec::CryptoSpec) {
    ///     let _ = c.place("A1", s);
    /// }
    /// ```
    pub fn place(&self, account_id: &str, spec: &OrderSpec) -> Placed {
        if let Err(w) = check_account(account_id) {
            return Placed::NotSent(w);
        }
        self.place_body(spec.client_order_id(), spec.body(account_id), None)
    }

    /// As place, in room taken before.
    pub fn place_in(&self, turn: PlaceTurn, account_id: &str, spec: &OrderSpec) -> Placed {
        if let Err(w) = check_account(account_id) {
            return Placed::NotSent(w);
        }
        self.place_body(spec.client_order_id(), spec.body(account_id), Some(turn))
    }

    /// Places a crypto order: only a `CryptoSpec`, which always writes CRYPTO.
    ///
    /// ```compile_fail
    /// fn stock(c: &webull::Client, s: &webull::spec::OrderSpec) {
    ///     let _ = c.place_crypto("A1", s);
    /// }
    /// ```
    pub fn place_crypto(&self, account_id: &str, spec: &CryptoSpec) -> Placed {
        if let Err(w) = check_account(account_id) {
            return Placed::NotSent(w);
        }
        self.place_body(spec.client_order_id(), spec.body(account_id), None)
    }

    fn place_body(&self, cid: &str, body: String, turn: Option<PlaceTurn>) -> Placed {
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
        let room = turn.map_or(Room::Take(0), |_| Room::Taken);
        let r = match self.send_in(Call::Place, &[], Some(body), room) {
            Err(Fail::NotSent(w)) => return Placed::NotSent(w),
            Err(Fail::Lost(w)) => return unclear(w),
            Ok(r) => r,
        };
        let said = || self.keys.said(&r.body);
        match r.status {
            200..=299 => match serde_json::from_str::<Value>(&r.body) {
                Ok(mut v) => {
                    self.scrub_value(&mut v);
                    match shapes::answered_client_id(&v) {
                        Some(c) if c == cid => Placed::Accepted {
                            client_order_id: cid.clone(),
                            order_id: shapes::answered_order_id(&v).map(|s| shapes::clip(&s)),
                        },
                        Some(_) => {
                            unclear("Webull answered with another order's client_order_id".into())
                        }
                        None => unclear(format!(
                            "Webull answered {} without the client_order_id: {}",
                            r.status,
                            said()
                        )),
                    }
                }
                Err(_) => unclear("Webull's answer to the order did not read".into()),
            },
            // A 409 may mean Webull already holds this client_order_id.
            408 | 409 => unclear(format!("Webull answered {}: {}", r.status, said())),
            400..=499 => Placed::Refused {
                status: r.status,
                words: said(),
            },
            s => unclear(format!("Webull answered {s}: {}", said())),
        }
    }

    pub fn cancel(&self, account_id: &str, cid: &str) -> Cancel {
        if let Err(w) = check_account(account_id) {
            return Cancel::NotSent(w);
        }
        if !client_order_id_ok(cid) {
            return Cancel::NotSent("not a client_order_id this program makes; not asked".into());
        }
        let body = json!({"account_id": account_id, "client_order_id": cid}).to_string();
        let r = match self.send(Call::Cancel, &[], Some(body)) {
            Err(Fail::NotSent(w)) => return Cancel::NotSent(w),
            Err(Fail::Lost(w)) => return Cancel::Unclear(w),
            Ok(r) => r,
        };
        let said = || self.keys.said(&r.body);
        match r.status {
            200..=299 => Cancel::Asked,
            408 => Cancel::Unclear(format!("Webull answered 408: {}", said())),
            400..=499 => Cancel::Refused {
                status: r.status,
                words: said(),
            },
            s => Cancel::Unclear(format!("Webull answered {s}: {}", said())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::{Side, Status};
    use crate::spec::{Draft, OrderType};
    use crate::testing::{Canned, client};

    const ORDER: &str = r#"{"client_order_id":"me-1","order_id":"9001","symbol":"SPY","side":"SELL","order_type":"MARKET","time_in_force":"DAY","quantity":"2","filled_quantity":"2","filled_price":"601.1","status":"FILLED"}"#;
    const ACCEPTED: &str = r#"{"client_order_id":"me-1","order_id":"9001"}"#;

    fn spec(cid: &str) -> OrderSpec {
        OrderSpec::new(&Draft {
            symbol: "SPY",
            side: Side::Sell,
            order_type: OrderType::Market,
            quantity: "2",
            limit_price: None,
            ref_price: None,
            client_order_id: cid,
            session: crate::spec::TradingSession::Core,
        })
        .unwrap()
    }

    fn no_bad_signature(t: &Canned) {
        assert_eq!(*t.bad_signatures.lock().unwrap(), 0);
    }

    #[test]
    fn a_full_page_without_has_next_is_not_the_last_page() {
        let one = |n: u32| ORDER.replace("me-1", &format!("me-{n}"));
        let (c, t) = client();
        let full = format!(r#"{{"data":[{},{}]}}"#, one(1), one(2));
        t.answer(Call::OpenOrders, 200, &full);
        assert_eq!(c.open_orders("SBX1", 2).unwrap_err(), TOO_MANY);
        let asked = t
            .sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.url.contains("last_client_order_id=me-2"))
            .count();
        assert!(asked >= 1);
        let short = format!(r#"{{"data":[{}]}}"#, one(1));
        t.answer(Call::OpenOrders, 200, &short);
        assert_eq!(c.open_orders("SBX1", 2).unwrap().len(), 1);
        t.answer(Call::OpenOrders, 200, r#"{"data": []}"#);
        assert!(c.open_orders("SBX1", 2).unwrap().is_empty());
    }

    #[test]
    fn the_reads_ask_their_paths_and_read_typed() {
        let (c, t) = client();
        t.answer(
            Call::Accounts,
            200,
            r#"[{"account_id":"SBX1","account_type":"CASH"},{"account_id":"SBX2","account_type":"MARGIN"}]"#,
        );
        t.answer(
            Call::Balance,
            200,
            r#"{"account_currency_assets":[{"currency":"USD","cash_balance":"99000.5","buying_power":"99000.5"}]}"#,
        );
        t.answer(
            Call::Positions,
            200,
            r#"[{"symbol":"SPY","quantity":"1.25"}]"#,
        );
        t.answer(Call::OpenOrders, 200, &format!(r#"{{"orders":[{ORDER}]}}"#));
        t.answer(Call::Order, 200, ORDER);
        let a = c.accounts().unwrap();
        assert_eq!(
            (a[1].account_id.as_str(), a[1].account_type.as_str()),
            ("SBX2", "MARGIN")
        );
        assert_eq!(c.balance("SBX1").unwrap().cash.as_deref(), Some("99000.5"));
        assert_eq!(c.positions("SBX1").unwrap()[0].quantity, "1.25");
        assert_eq!(
            c.open_orders("SBX1", 500).unwrap()[0].status,
            Status::Filled
        );
        let o = c.order("SBX1", "me-1").unwrap().unwrap();
        assert_eq!(o.filled_price.as_deref(), Some("601.1"));
        assert!(
            c.order("SBX1", "me-2")
                .unwrap_err()
                .contains("another order")
        );
        let sent = t.sent.lock().unwrap();
        let urls: Vec<&str> = sent.iter().map(|s| s.url.as_str()).collect();
        let base = "https://api.sandbox.webull.com";
        assert_eq!(
            urls,
            [
                format!("{base}/trading/accounts/list"),
                format!("{base}/trading/assets/balances/get?account_id=SBX1"),
                format!("{base}/trading/assets/positions/list?account_id=SBX1"),
                format!("{base}/trading/orders/open-orders/list?account_id=SBX1&page_size=100"),
                format!("{base}/trading/orders/get?account_id=SBX1&client_order_id=me-1"),
                format!("{base}/trading/orders/get?account_id=SBX1&client_order_id=me-2"),
            ]
        );
        assert!(sent.iter().all(|s| s.method == "GET" && s.body.is_none()));
        drop(sent);
        no_bad_signature(&t);
    }

    #[test]
    fn an_order_webull_does_not_know_reads_none() {
        let (c, t) = client();
        assert_eq!(c.order("SBX1", "me-1").unwrap(), None);
        t.answer(Call::Order, 200, "{}");
        assert_eq!(c.order("SBX1", "me-1").unwrap(), None);
        t.answer(Call::Order, 200, "null");
        assert_eq!(c.order("SBX1", "me-1").unwrap(), None);
        // As Webull itself says it.
        let none = r#"{"error_code":"OPENAPI_PARAM_ERR","message":"Order not present."}"#;
        t.answer(Call::Order, 417, none);
        assert_eq!(c.order("SBX1", "me-1").unwrap(), None);
        // Its other refusals say nothing of the order.
        let account = r#"{"error_code":"OPENAPI_PARAM_ERR","message":"Account not present."}"#;
        let other = r#"{"error_code":"OPENAPI_SYSTEM_ERR","message":"Order not present."}"#;
        for (status, body) in [
            (417, account),
            (417, other),
            (417, ""),
            (400, none),
            (500, none),
        ] {
            t.answer(Call::Order, status, body);
            assert!(c.order("SBX1", "me-1").is_err(), "{status} {body}");
        }
        // The same words to another question are no answer to it.
        t.answer(Call::OpenOrders, 417, none);
        assert!(c.open_orders("SBX1", 100).is_err());
    }

    #[test]
    fn webull_s_not_found_for_the_coin_list_is_no_coin_and_any_other_refusal_is_unread() {
        let (c, t) = client();
        assert_eq!(c.crypto_coins(&["ABUSD"]).unwrap(), vec![]);
        t.answer(
            Call::CryptoCoins,
            404,
            r#"{"error_code":"NOT_FOUND","message":"not found"}"#,
        );
        assert_eq!(c.crypto_coins(&["ABUSD"]).unwrap(), vec![]);
        for status in [400, 401, 403, 429, 500] {
            t.answer(Call::CryptoCoins, status, r#"{"message":"no"}"#);
            assert!(c.crypto_coins(&["ABUSD"]).is_err(), "{status}");
        }
    }

    #[test]
    fn a_bad_id_is_not_asked() {
        let (c, t) = client();
        for a in ["", "../x", "A?b=1", "A B"] {
            assert!(c.balance(a).is_err(), "{a}");
            assert!(c.positions(a).is_err(), "{a}");
            assert!(c.open_orders(a, 5).is_err(), "{a}");
            assert!(matches!(c.place(a, &spec("me-1")), Placed::NotSent(_)));
            assert!(matches!(c.cancel(a, "me-1"), Cancel::NotSent(_)));
        }
        let long = "a".repeat(33);
        for cid in ["", "a b", "x&account_id=Z", long.as_str()] {
            assert!(c.order("SBX1", cid).is_err(), "{cid}");
            assert!(matches!(c.cancel("SBX1", cid), Cancel::NotSent(_)));
        }
        assert_eq!(t.sent.lock().unwrap().len(), 0);
    }

    #[test]
    fn a_refusal_or_no_answer_is_plain_words() {
        let (c, t) = client();
        t.answer(
            Call::Accounts,
            401,
            r#"{"error_code":"INVALID_SIGNATURE","message":"bad key TESTAPPKEY0001"}"#,
        );
        assert_eq!(
            c.accounts().unwrap_err(),
            "Webull answered 401: INVALID_SIGNATURE: bad key [key]"
        );
        t.fail(Call::Positions, Fail::Lost("timed out".into()));
        assert_eq!(
            c.positions("SBX1").unwrap_err(),
            "no answer from Webull: timed out"
        );
        t.answer(Call::OpenOrders, 200, "<html>");
        assert_eq!(
            c.open_orders("SBX1", 5).unwrap_err(),
            "Webull's answer was not JSON"
        );
        t.answer(Call::Balance, 429, "");
        assert_eq!(c.balance("SBX1").unwrap_err(), "Webull is busy, try again");
    }

    fn straddling(tail: &str) -> String {
        format!("{}{tail} and more words after it", "x".repeat(296))
    }

    #[test]
    fn a_value_cut_by_the_limit_leaves_no_start_of_it_in_any_error() {
        use crate::testing::{KEY, SECRET};
        for tail in [SECRET, KEY] {
            let reflected = straddling(tail);
            let json = format!(r#"{{"message":"{reflected}"}}"#);
            for body in [reflected.as_str(), json.as_str()] {
                let (c, t) = client();
                t.answer(Call::Accounts, 500, body);
                t.answer(Call::Place, 400, body);
                t.answer(Call::Cancel, 400, body);
                let seen = [
                    c.accounts().unwrap_err(),
                    format!("{:?}", c.place("SBX1", &spec("me-1"))),
                    format!("{}", c.place("SBX1", &spec("me-2"))),
                    format!("{:?}", c.cancel("SBX1", "me-1")),
                    format!("{}", c.cancel("SBX1", "me-1")),
                ];
                for text in seen {
                    assert!(!text.contains(&tail[..4]), "{text}");
                    assert!(text.chars().count() < 400, "{text}");
                }
            }
        }
    }

    #[test]
    fn a_value_in_an_unreadable_shape_is_scrubbed_from_the_error() {
        use crate::testing::{KEY, SECRET};
        let (c, t) = client();
        t.answer(
            Call::Accounts,
            200,
            &format!(r#"{{"{KEY}":1,"{SECRET}":2}}"#),
        );
        let e = c.accounts().unwrap_err();
        assert!(!e.contains(KEY) && !e.contains("SECRETVALUE"), "{e}");
    }

    #[test]
    fn key_values_in_successful_answers_are_scrubbed_before_clipping_or_masking() {
        use crate::testing::{KEY, SECRET, keys};
        let tok = "TOKENVALUE-0001";
        let t = std::sync::Arc::new(Canned::default());
        let c = Client::with(keys().with_token(tok).unwrap(), t.clone());
        let accts = format!(
            r#"[{{"account_id":"SBX1","account_type":"{}","account_class":"{}","account_number":"{SECRET}"}}]"#,
            straddling(KEY),
            straddling(SECRET),
        );
        t.answer(Call::Accounts, 200, &accts);
        let ord = format!(
            r#"{{"client_order_id":"me-1","order_id":"{tok}","symbol":"SPY","side":"BUY","order_type":"MARKET","quantity":"1","filled_quantity":"0","status":"{}"}}"#,
            straddling(SECRET),
        );
        t.answer(Call::Order, 200, &ord);
        t.answer(
            Call::Place,
            200,
            &format!(r#"{{"client_order_id":"me-1","order_id":"id-{KEY}-{SECRET}-{tok}"}}"#),
        );

        let a = &c.accounts().unwrap()[0];
        let o = c.order("SBX1", "me-1").unwrap().unwrap();
        let p = c.place("SBX1", &spec("me-1"));
        for text in [
            a.account_type.clone(),
            a.account_class.clone().unwrap(),
            a.number.clone().unwrap(),
            o.status.word(),
            o.order_id.unwrap(),
            format!("{p:?}"),
        ] {
            for secret_part in [&KEY[..4], &SECRET[..4], &tok[..4], "0001"] {
                assert!(!text.contains(secret_part), "{secret_part} in {text}");
            }
            assert!(text.chars().count() < 400, "{text}");
        }
    }

    #[test]
    fn a_place_goes_once_as_signed_json_and_reads_accepted_by_the_gateway() {
        let (c, t) = client();
        t.answer(Call::Place, 200, ACCEPTED);
        let p = c.place("SBX1", &spec("me-1"));
        assert_eq!(
            p,
            Placed::Accepted {
                client_order_id: "me-1".into(),
                order_id: Some("9001".into())
            }
        );
        assert_eq!(p.to_string(), "accepted by Webull's gateway");
        let sent = t.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].url.ends_with("/trading/orders/place"));
        let body: Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(body["account_id"], "SBX1");
        assert_eq!(body["new_orders"][0]["client_order_id"], "me-1");
        assert_eq!(body["new_orders"][0]["side"], "SELL");
        drop(sent);
        no_bad_signature(&t);
        assert!(matches!(c.place("SBX1", &spec("me-1")), Placed::NotSent(_)));
        assert_eq!(t.posts(), 1);
    }

    #[test]
    fn a_refused_place_says_webull_s_words_and_is_never_sent_again() {
        for status in [400, 401, 403, 417, 429] {
            let (c, t) = client();
            t.answer(
                Call::Place,
                status,
                r#"{"error_code":"ORDER_CHECK_FAILED","message":"insufficient buying power"}"#,
            );
            let p = c.place("SBX1", &spec("me-1"));
            assert_eq!(
                p,
                Placed::Refused {
                    status,
                    words: "ORDER_CHECK_FAILED: insufficient buying power".into()
                }
            );
            assert!(matches!(c.place("SBX1", &spec("me-1")), Placed::NotSent(_)));
            assert_eq!(t.posts(), 1);
        }
    }

    #[test]
    fn a_place_with_no_clear_answer_is_unclear_and_read_back_by_its_id() {
        let lost = [
            Err(Fail::Lost(
                "the connection to Webull broke or timed out".into(),
            )),
            Ok((500, "internal".to_string())),
            Ok((503, String::new())),
            Ok((408, String::new())),
            Ok((200, "<html>".to_string())),
            Ok((200, r#"{"ok":true}"#.to_string())),
            Ok((200, ACCEPTED.replace("me-1", "me-9"))),
        ];
        for a in lost {
            let (c, t) = client();
            match &a {
                Err(f) => t.fail(Call::Place, f.clone()),
                Ok((s, b)) => t.answer(Call::Place, *s, b),
            }
            let p = c.place("SBX1", &spec("me-1"));
            assert!(
                matches!(&p, Placed::Unclear { client_order_id, .. } if client_order_id == "me-1"),
                "{a:?}: {p:?}"
            );
            let again = c.place("SBX1", &spec("me-1"));
            assert!(
                matches!(&again, Placed::NotSent(w) if w.contains("sent once already")),
                "{again:?}"
            );
            assert_eq!(t.posts(), 1, "{a:?}");
            t.answer(Call::Order, 200, ORDER);
            assert_eq!(
                c.order("SBX1", "me-1").unwrap().unwrap().status,
                Status::Filled
            );
            assert_eq!(t.posts(), 1);
        }
    }

    #[test]
    fn a_place_that_never_left_spends_its_id_too() {
        let (c, t) = client();
        t.fail(Call::Place, Fail::NotSent("no connection to Webull".into()));
        assert_eq!(
            c.place("SBX1", &spec("me-1")),
            Placed::NotSent("no connection to Webull".into())
        );
        assert!(matches!(c.place("SBX1", &spec("me-1")), Placed::NotSent(_)));
        assert_eq!(t.posts(), 1);
        t.answer(Call::Place, 200, &ACCEPTED.replace("me-1", "me-2"));
        assert!(matches!(
            c.place("SBX1", &spec("me-2")),
            Placed::Accepted { .. }
        ));
    }

    #[test]
    fn a_cancel_is_a_signed_post_asked_once() {
        let (c, t) = client();
        t.answer(Call::Cancel, 200, ACCEPTED);
        assert_eq!(c.cancel("SBX1", "me-1"), Cancel::Asked);
        let sent = t.sent.lock().unwrap();
        assert_eq!(sent[0].method, "POST");
        assert!(sent[0].url.ends_with("/trading/orders/cancel"));
        assert_eq!(
            sent[0].body.as_deref(),
            Some(r#"{"account_id":"SBX1","client_order_id":"me-1"}"#)
        );
        drop(sent);
        no_bad_signature(&t);
        for status in [400, 404, 417, 429] {
            t.answer(
                Call::Cancel,
                status,
                r#"{"message":"order not cancellable"}"#,
            );
            assert_eq!(
                c.cancel("SBX1", "me-1"),
                Cancel::Refused {
                    status,
                    words: "order not cancellable".into()
                }
            );
        }
        t.fail(Call::Cancel, Fail::Lost("timed out".into()));
        assert_eq!(
            c.cancel("SBX1", "me-1"),
            Cancel::Unclear("timed out".into())
        );
        t.answer(Call::Cancel, 502, "");
        assert!(matches!(c.cancel("SBX1", "me-1"), Cancel::Unclear(_)));
        assert_eq!(t.sent.lock().unwrap().len(), 7);
    }

    #[test]
    fn no_answer_says_placed_filled_or_cancelled() {
        let all = [
            Placed::Accepted {
                client_order_id: "x".into(),
                order_id: None,
            }
            .to_string(),
            Placed::Refused {
                status: 400,
                words: "x".into(),
            }
            .to_string(),
            Placed::NotSent("x".into()).to_string(),
            Placed::Unclear {
                client_order_id: "x".into(),
                why: "x".into(),
            }
            .to_string(),
            Cancel::Asked.to_string(),
            Cancel::Refused {
                status: 400,
                words: "x".into(),
            }
            .to_string(),
            Cancel::NotSent("x".into()).to_string(),
            Cancel::Unclear("x".into()).to_string(),
        ];
        for w in all.iter().map(|w| w.to_lowercase()) {
            for bad in ["placed", "filled", "cancelled", "canceled"] {
                assert!(!w.contains(bad), "{w}");
            }
        }
    }
}
