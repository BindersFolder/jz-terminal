use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;

use serde_json::{Value, json};

use crate::{BASE, Fail, Keys, LIVE_BASE, Req, Resp, Transport};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub method: String,
    pub url: String,
    pub body: Option<String>,
}

#[derive(Debug, Clone)]
pub enum NextPlace {
    Refuse(u16, String),
    KeptButLost(String),
    LostBeforeKept(String),
    KeptThen(u16),
    KeptThenGarbled,
}

struct State {
    number: String,
    status: String,
    cash: f64,
    last_equity: Option<f64>,
    trading_blocked: bool,
    account_blocked: bool,
    positions: BTreeMap<String, (f64, f64)>,
    /// What the positions list still says while it runs behind the fills.
    behind: Option<Value>,
    orders: Vec<Value>,
    next_id: u64,
    next_place: VecDeque<NextPlace>,
    lost: HashMap<String, String>,
    hidden: Vec<String>,
    crypto: BTreeMap<String, Value>,
    prices: BTreeMap<String, f64>,
    stocks: Vec<String>,
    activities: Vec<Value>,
}

fn is_pair(symbol: &str) -> bool {
    symbol.contains('/')
}

pub struct Fake {
    state: Mutex<State>,
    pub sent: Mutex<Vec<Sent>>,
}

fn num(x: f64) -> String {
    let s = format!("{x:.9}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

fn f(v: &Value) -> f64 {
    v.as_str().and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

fn answer(status: u16, body: Value) -> Result<Resp, Fail> {
    Ok(Resp {
        status,
        body: if body.is_null() {
            String::new()
        } else {
            body.to_string()
        },
    })
}

fn refuse(status: u16, message: &str) -> Result<Resp, Fail> {
    answer(
        status,
        json!({"code": u32::from(status) * 100_000, "message": message}),
    )
}

const OPEN: &[&str] = &[
    "new",
    "accepted",
    "pending_new",
    "accepted_for_bidding",
    "partially_filled",
    "pending_cancel",
    "pending_replace",
    "held",
    "calculated",
];

fn ts_key(t: &str) -> String {
    let Some(rest) = t.strip_suffix('Z') else {
        return t.to_string();
    };
    let (head, frac) = rest.split_once('.').unwrap_or((rest, ""));
    format!("{head}.{frac:0<9}Z")
}

impl Default for Fake {
    fn default() -> Self {
        Self::paper()
    }
}

impl Fake {
    pub fn paper() -> Self {
        Self {
            state: Mutex::new(State {
                number: "PA3FAKE00042".into(),
                status: "ACTIVE".into(),
                cash: 100_000.0,
                last_equity: Some(100_000.0),
                trading_blocked: false,
                account_blocked: false,
                positions: BTreeMap::new(),
                behind: None,
                orders: Vec::new(),
                next_id: 1,
                next_place: VecDeque::new(),
                lost: HashMap::new(),
                hidden: vec![],
                crypto: BTreeMap::new(),
                prices: BTreeMap::new(),
                stocks: Vec::new(),
                activities: Vec::new(),
            }),
            sent: Mutex::new(Vec::new()),
        }
    }

    /// Another account behind the same keys.
    pub fn set_number(&self, number: &str) {
        self.state.lock().unwrap().number = number.into();
    }

    /// The account number these keys reach now.
    pub fn number(&self) -> String {
        self.state.lock().unwrap().number.clone()
    }

    pub fn set_cash(&self, cash: f64) {
        self.state.lock().unwrap().cash = cash;
    }

    pub fn set_last_equity(&self, equity: Option<f64>) {
        self.state.lock().unwrap().last_equity = equity;
    }

    /// A deposit (or a withdrawal, below zero) listed as made `at`, its cash in the account.
    pub fn deposit(&self, dollars: f64, at: &str) {
        let mut s = self.state.lock().unwrap();
        s.cash += dollars;
        let id = format!(
            "{}::{}",
            at.replace(['-', ':', 'T', 'Z'], ""),
            s.activities.len()
        );
        s.activities.push(json!({
            "id": id,
            "activity_type": if dollars < 0.0 { "CSW" } else { "CSD" },
            "date": at.split('T').next(),
            "created_at": at,
            "net_amount": num(dollars),
            "status": "executed",
        }));
    }

    pub fn set_status(&self, status: &str) {
        self.state.lock().unwrap().status = status.into();
    }

    pub fn block_trading(&self, blocked: bool) {
        self.state.lock().unwrap().trading_blocked = blocked;
    }

    pub fn block_account(&self, blocked: bool) {
        self.state.lock().unwrap().account_blocked = blocked;
    }

    pub fn hold(&self, symbol: &str, qty: f64, avg_price: f64) {
        self.state
            .lock()
            .unwrap()
            .positions
            .insert(symbol.into(), (qty, avg_price));
    }

    /// The shares really held, whatever the positions list says.
    pub fn held_now(&self, symbol: &str) -> f64 {
        let s = self.state.lock().unwrap();
        s.positions.get(symbol).map_or(0.0, |p| p.0)
    }

    /// While on, the positions list stays as it is now, whatever fills.
    pub fn positions_behind(&self, on: bool) {
        let mut s = self.state.lock().unwrap();
        s.behind = on.then(|| Self::positions(&s));
    }

    /// A crypto pair as Alpaca's asset list gives it.
    pub fn crypto_asset(
        &self,
        symbol: &str,
        tradable: bool,
        least: &str,
        increment: &str,
        price: &str,
    ) {
        self.state.lock().unwrap().crypto.insert(
            symbol.into(),
            json!({"id": format!("fake-{symbol}"), "class": "crypto", "exchange": "CRYPTO",
                   "symbol": symbol, "name": symbol, "status": "active", "tradable": tradable,
                   "marginable": false, "shortable": false, "easy_to_borrow": false,
                   "fractionable": true, "min_order_size": least,
                   "min_trade_increment": increment, "price_increment": price}),
        );
    }

    /// The price a crypto market order in this pair fills at.
    pub fn crypto_price(&self, symbol: &str, price: f64) {
        self.state
            .lock()
            .unwrap()
            .prices
            .insert(symbol.into(), price);
    }

    /// A stock Alpaca lists as us_equity when asked for it by symbol.
    pub fn stock_asset(&self, symbol: &str) {
        self.state.lock().unwrap().stocks.push(symbol.into());
    }

    pub fn next_place(&self, n: NextPlace) {
        self.state.lock().unwrap().next_place.push_back(n);
    }

    /// `path` with its query loses that one read alone.
    pub fn lose(&self, method: &str, path: &str, why: &str) {
        self.state
            .lock()
            .unwrap()
            .lost
            .insert(format!("{method} {path}"), why.into());
    }

    pub fn answer_again(&self, method: &str, path: &str) {
        self.state
            .lock()
            .unwrap()
            .lost
            .remove(&format!("{method} {path}"));
    }

    pub fn order(&self, id: &str) -> Option<Value> {
        let s = self.state.lock().unwrap();
        s.orders.iter().find(|o| o["id"] == id).cloned()
    }

    pub fn id_of(&self, cid: &str) -> Option<String> {
        let s = self.state.lock().unwrap();
        s.orders
            .iter()
            .find(|o| o["client_order_id"] == cid)
            .and_then(|o| o["id"].as_str().map(str::to_string))
    }

    /// Asked for by its client_order_id, this order is not found; the open orders still list it.
    pub fn hide(&self, cid: &str) {
        self.state.lock().unwrap().hidden.push(cid.into());
    }

    /// `n` finished orders placed from outside this program, newer than every order before.
    pub fn outside_orders(&self, n: usize) {
        let mut s = self.state.lock().unwrap();
        for _ in 0..n {
            let seq = s.next_id;
            s.next_id += 1;
            s.orders.push(json!({
                "id": format!("00000000-0000-4000-8000-{seq:012}"),
                "client_order_id": format!("outside-{seq}"),
                "symbol": "SPY",
                "side": "buy",
                "type": "market",
                "order_type": "market",
                "time_in_force": "day",
                "qty": "1",
                "notional": null,
                "limit_price": null,
                "filled_qty": "0",
                "filled_avg_price": null,
                "status": "canceled",
                "submitted_at": format!("2026-12-04T15:00:00.{seq:06}Z"),
                "filled_at": null,
            }));
        }
    }

    /// An order taken as Alpaca takes one sent from elsewhere: not among the calls made here.
    pub fn put(&self, body: Value) {
        let mut s = self.state.lock().unwrap();
        let r = Self::place(&mut s, Some(&body.to_string())).unwrap();
        assert_eq!(r.status, 200, "{}", r.body);
    }

    /// Every order still open, as Alpaca lists it.
    pub fn open_now(&self) -> Vec<Value> {
        let s = self.state.lock().unwrap();
        let open = |o: &&Value| OPEN.contains(&o["status"].as_str().unwrap_or(""));
        s.orders.iter().filter(open).cloned().collect()
    }

    pub fn orders_kept(&self) -> usize {
        self.state.lock().unwrap().orders.len()
    }

    pub fn move_to(&self, id: &str, status: &str) -> Result<(), String> {
        let mut s = self.state.lock().unwrap();
        let o = s
            .orders
            .iter_mut()
            .find(|o| o["id"] == id)
            .ok_or("no such order")?;
        o["status"] = json!(status);
        Ok(())
    }

    pub fn fill(&self, id: &str, qty: f64, price: f64) -> Result<(), String> {
        let mut s = self.state.lock().unwrap();
        let i = s
            .orders
            .iter()
            .position(|o| o["id"] == id)
            .ok_or("no such order")?;
        let o = s.orders[i].clone();
        if !OPEN.contains(&o["status"].as_str().unwrap_or("")) {
            return Err("the order is not open".into());
        }
        if qty <= 0.0 {
            return Err("a fill is above zero".into());
        }
        let done = f(&o["filled_qty"]);
        let left = if o["qty"].is_null() {
            qty
        } else {
            f(&o["qty"]) - done
        };
        if qty > left + 1e-9 {
            return Err("more than the order has left".into());
        }
        let avg = if done + qty > 0.0 {
            (f(&o["filled_avg_price"]) * done + price * qty) / (done + qty)
        } else {
            price
        };
        let full = o["qty"].is_null() || (left - qty).abs() < 1e-9;
        let sym = o["symbol"].as_str().unwrap_or("").to_string();
        let sign = if o["side"] == "buy" { 1.0 } else { -1.0 };
        let o = &mut s.orders[i];
        o["filled_qty"] = json!(num(done + qty));
        o["filled_avg_price"] = json!(num(avg));
        o["status"] = json!(if full { "filled" } else { "partially_filled" });
        if full {
            o["filled_at"] = json!("2026-12-04T15:00:01Z");
        }
        s.cash -= sign * qty * price;
        let (held, cost) = s.positions.get(&sym).copied().unwrap_or((0.0, 0.0));
        let now = held + sign * qty;
        if now.abs() < 1e-9 {
            s.positions.remove(&sym);
        } else {
            let cost = if held == 0.0 || (held > 0.0) == (sign > 0.0) {
                (cost * held.abs() + price * qty) / (held.abs() + qty)
            } else {
                cost
            };
            s.positions.insert(sym, (now, cost));
        }
        Ok(())
    }

    pub fn count(&self, method: &str) -> usize {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == method)
            .count()
    }

    fn account(s: &State) -> Value {
        json!({
            "account_number": s.number,
            "status": s.status,
            "currency": "USD",
            "cash": num(s.cash),
            "buying_power": num(s.cash * 2.0),
            "equity": num(s.cash + s.positions.values().map(|(q, p)| q * p).sum::<f64>()),
            "last_equity": s.last_equity.map(num),
            "trading_blocked": s.trading_blocked,
            "account_blocked": s.account_blocked,
            "pattern_day_trader": false,
            "daytrade_count": 0,
        })
    }

    fn positions(s: &State) -> Value {
        s.positions
            .iter()
            .map(|(sym, (q, p))| {
                json!({
                    "symbol": sym,
                    "qty": num(*q),
                    "side": if *q < 0.0 { "short" } else { "long" },
                    "avg_entry_price": num(*p),
                    "market_value": num(q * p),
                    "asset_class": if is_pair(sym) { "crypto" } else { "us_equity" },
                })
            })
            .collect()
    }

    fn list(s: &State, query: &str) -> Value {
        let mut status = "open";
        let mut limit = 50usize;
        let mut until: Option<String> = None;
        for kv in query.split('&') {
            match kv.split_once('=') {
                Some(("status", v)) => status = if v == "open" { "open" } else { "all" },
                Some(("limit", v)) => limit = v.parse().unwrap_or(50),
                Some(("until", v)) if !v.is_empty() => until = Some(ts_key(v)),
                _ => {}
            }
        }
        s.orders
            .iter()
            .rev()
            .filter(|o| status == "all" || OPEN.contains(&o["status"].as_str().unwrap_or("")))
            .filter(|o| match (&until, o["submitted_at"].as_str()) {
                (Some(u), Some(ts)) => ts_key(ts) < *u,
                _ => true,
            })
            .take(limit)
            .cloned()
            .collect()
    }

    fn place(s: &mut State, body: Option<&str>) -> Result<Resp, Fail> {
        let next = match s.next_place.pop_front() {
            Some(NextPlace::LostBeforeKept(w)) => return Err(Fail::Lost(w)),
            Some(NextPlace::Refuse(code, m)) => return refuse(code, &m),
            other => other,
        };
        let Some(b) = body.and_then(|b| serde_json::from_str::<Value>(b).ok()) else {
            return refuse(400, "the body is not JSON");
        };
        if s.account_blocked || s.trading_blocked {
            return refuse(403, "trading is blocked on this account");
        }
        let cid = b["client_order_id"].as_str().unwrap_or("").to_string();
        if s.orders
            .iter()
            .any(|o| o["client_order_id"] == cid.as_str())
        {
            return refuse(422, "client_order_id must be unique");
        }
        let crypto = is_pair(b["symbol"].as_str().unwrap_or(""));
        if crypto {
            if let Err(r) = Self::crypto_rules(s, &b) {
                return r;
            }
        } else if b["side"] == "buy" {
            let cost = match (&b["notional"], &b["limit_price"]) {
                (n @ Value::String(_), _) => f(n),
                (_, p @ Value::String(_)) => f(p) * f(&b["qty"]),
                _ => 0.0,
            };
            if cost > s.cash * 2.0 {
                return refuse(403, "insufficient buying power");
            }
        }
        let seq = s.next_id;
        let id = format!("00000000-0000-4000-8000-{seq:012}");
        let submitted_at = format!("2026-12-04T15:00:00.{seq:06}Z");
        s.next_id += 1;
        let mut o = json!({
            "id": id,
            "client_order_id": cid,
            "symbol": b["symbol"],
            "side": b["side"],
            "type": b["type"],
            "order_type": b["type"],
            "time_in_force": b["time_in_force"],
            "extended_hours": b["extended_hours"] == true,
            "qty": b.get("qty").cloned().unwrap_or(Value::Null),
            "notional": b.get("notional").cloned().unwrap_or(Value::Null),
            "limit_price": b.get("limit_price").cloned().unwrap_or(Value::Null),
            "filled_qty": "0",
            "filled_avg_price": null,
            "status": "accepted",
            "submitted_at": submitted_at,
            "filled_at": null,
        });
        if crypto {
            o["asset_class"] = json!("crypto");
        }
        s.orders.push(o.clone());
        match next {
            Some(NextPlace::KeptButLost(w)) => Err(Fail::Lost(w)),
            Some(NextPlace::KeptThen(code)) => refuse(code, "internal server error"),
            Some(NextPlace::KeptThenGarbled) => Ok(Resp {
                status: 200,
                body: "<html>gateway</html>".into(),
            }),
            _ => answer(200, o),
        }
    }

    /// Alpaca's crypto rules as its documents give them: gtc or ioc, no extended hours, the
    /// pair's least size and increments, no shorts, no margin.
    fn crypto_rules(s: &State, b: &Value) -> Result<(), Result<Resp, Fail>> {
        let bad = |m: &str| Err(refuse(422, m));
        let sym = b["symbol"].as_str().unwrap_or("");
        let Some(a) = s.crypto.get(sym) else {
            return bad("asset not found");
        };
        if a["tradable"] != true {
            return bad("asset is not tradable");
        }
        if !matches!(b["time_in_force"].as_str(), Some("gtc" | "ioc")) {
            return bad("invalid time_in_force for crypto");
        }
        if b.get("extended_hours").is_some() {
            return bad("extended hours is not for crypto");
        }
        let multiple =
            |x: f64, step: f64| step > 0.0 && ((x / step).round() * step - x).abs() < step * 1e-6;
        let price = match (&b["limit_price"], b["type"].as_str()) {
            (p @ Value::String(_), Some("limit")) => {
                if !multiple(f(p), f(&a["price_increment"])) {
                    return bad("limit price is not a multiple of the price increment");
                }
                f(p)
            }
            (Value::Null, Some("market")) => match s.prices.get(sym) {
                Some(p) => *p,
                None => return bad("no market price for this pair"),
            },
            _ => return bad("crypto orders are market or limit"),
        };
        if let Value::String(_) = &b["qty"] {
            let q = f(&b["qty"]);
            if q + 1e-12 < f(&a["min_order_size"]) {
                return bad("qty is below the minimum order size");
            }
            if !multiple(q, f(&a["min_trade_increment"])) {
                return bad("qty is not a multiple of the trade increment");
            }
        }
        let held = s.positions.get(sym).map_or(0.0, |p| p.0);
        let size = match (&b["qty"], &b["notional"]) {
            (q @ Value::String(_), Value::Null) => f(q),
            (Value::Null, n @ Value::String(_)) => f(n) / price,
            _ => return bad("give qty or notional"),
        };
        if b["side"] == "sell" {
            if size > held + 1e-9 {
                return Err(refuse(403, "insufficient balance for this sale"));
            }
        } else {
            if size * price > s.cash + 1e-9 {
                return Err(refuse(403, "insufficient non-marginable buying power"));
            }
        }
        Ok(())
    }

    fn cancel(s: &mut State, id: &str) -> Result<Resp, Fail> {
        let Some(o) = s.orders.iter_mut().find(|o| o["id"] == id) else {
            return refuse(404, "order not found");
        };
        if !OPEN.contains(&o["status"].as_str().unwrap_or("")) {
            return refuse(422, "order is not cancelable");
        }
        o["status"] = json!("pending_cancel");
        answer(204, Value::Null)
    }
}

impl Transport for Fake {
    fn call(&self, req: &Req, _: &Keys) -> Result<Resp, Fail> {
        self.sent.lock().unwrap().push(Sent {
            method: req.method.into(),
            url: req.url.clone(),
            body: req.json.clone(),
        });
        let rest = req
            .url
            .strip_prefix(BASE)
            .or_else(|| req.url.strip_prefix(LIVE_BASE))
            .unwrap_or("");
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let mut s = self.state.lock().unwrap();
        for what in [path, rest] {
            if let Some(w) = s.lost.get(&format!("{} {what}", req.method)) {
                return Err(Fail::Lost(w.clone()));
            }
        }
        let one = path.strip_prefix("/v2/orders/");
        match (req.method, path, one) {
            ("GET", crate::ACCOUNT_PATH, _) => answer(200, Self::account(&s)),
            ("GET", crate::ACTIVITIES_PATH, _) => answer(200, json!(s.activities)),
            ("GET", crate::POSITIONS_PATH, _) => {
                answer(200, s.behind.clone().unwrap_or_else(|| Self::positions(&s)))
            }
            ("GET", "/v2/assets", _) if query == "asset_class=crypto" => {
                answer(200, Value::Array(s.crypto.values().cloned().collect()))
            }
            ("GET", p, _) if p.starts_with("/v2/assets/") => {
                let sym = &p["/v2/assets/".len()..];
                let pair = s
                    .crypto
                    .values()
                    .find(|a| a["symbol"].as_str().map(|x| x.replace('/', "")) == Some(sym.into()));
                match pair {
                    Some(a) => answer(200, a.clone()),
                    None if s.stocks.iter().any(|x| x == sym) => answer(
                        200,
                        json!({"id": format!("fake-{sym}"), "class": "us_equity",
                               "symbol": sym, "status": "active", "tradable": true}),
                    ),
                    None => refuse(404, "asset not found"),
                }
            }
            ("GET", crate::ORDERS_PATH, _) => answer(200, Self::list(&s, query)),
            ("GET", crate::BY_CLIENT_ID_PATH, _) => {
                let cid = query.strip_prefix("client_order_id=").unwrap_or("");
                let shown = !s.hidden.iter().any(|h| h == cid);
                let mut orders = s.orders.iter().filter(|_| shown);
                match orders.find(|o| o["client_order_id"] == cid) {
                    Some(o) => answer(200, o.clone()),
                    None => refuse(404, "order not found"),
                }
            }
            ("GET", _, Some(id)) => match s.orders.iter().find(|o| o["id"] == id) {
                Some(o) => answer(200, o.clone()),
                None => refuse(404, "order not found"),
            },
            ("POST", crate::ORDERS_PATH, _) => Self::place(&mut s, req.json.as_deref()),
            ("DELETE", _, Some(id)) => Self::cancel(&mut s, id),
            _ => refuse(404, "not found"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::calls::{Cancel, Placed, Which};
    use crate::shapes::{Side, Status};
    use crate::spec::{Draft, OrderSpec, OrderType};
    use crate::{Client, testing::keys};

    fn client() -> (Client, Arc<Fake>) {
        let f = Arc::new(Fake::paper());
        (Client::with(keys(), f.clone()), f)
    }

    fn spec(cid: &str, side: Side, qty: Option<&str>, notional: Option<&str>) -> OrderSpec {
        OrderSpec::new(&Draft {
            symbol: "SPY",
            side,
            order_type: OrderType::Market,
            qty,
            notional,
            limit_price: None,
            client_order_id: cid,
            extended_hours: false,
        })
        .unwrap()
    }

    fn taken(p: Placed) -> crate::shapes::Order {
        match p {
            Placed::Taken(o) => *o,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_request_of_every_call_goes_to_the_paper_host() {
        let (c, f) = client();
        f.hold("SPY", 1.0, 600.0);
        c.account().unwrap();
        c.positions().unwrap();
        c.orders(Which::Open, 10).unwrap();
        c.orders(Which::Recent, 10).unwrap();
        let o = taken(c.place(&spec("me-1", Side::Buy, Some("1"), None)));
        c.order(&o.id).unwrap().unwrap();
        c.order_by_client_id("me-1").unwrap().unwrap();
        assert_eq!(c.cancel(&o.id), Cancel::Asked);
        let sent = f.sent.lock().unwrap();
        assert_eq!(sent.len(), 8);
        let paper = format!("{}/v2/", crate::BASE);
        assert_eq!(
            paper,
            ["https://paper-api.", "alpaca", ".markets/v2/"].concat()
        );
        for s in sent.iter() {
            assert!(s.url.starts_with(&paper), "{}", s.url);
        }
        let methods: Vec<&str> = sent.iter().map(|s| s.method.as_str()).collect();
        assert!(methods.contains(&"POST") && methods.contains(&"DELETE"));
    }

    #[test]
    fn a_live_client_over_the_stand_in_asks_only_the_live_host() {
        let f = Arc::new(Fake::paper());
        let c = Client::with_mode(crate::Mode::Live, keys(), f.clone());
        let a = c.account().unwrap();
        assert!(!a.pattern_day_trader);
        assert_eq!(a.daytrade_count, Some(0));
        c.positions().unwrap();
        let o = taken(c.place(&spec("me-live-1", Side::Buy, None, Some("50"))));
        c.order_by_client_id("me-live-1").unwrap().unwrap();
        assert_eq!(c.cancel(&o.id), Cancel::Asked);
        let live = format!("{}/v2/", crate::LIVE_BASE);
        let sent = f.sent.lock().unwrap();
        assert_eq!(sent.len(), 5);
        for s in sent.iter() {
            assert!(s.url.starts_with(&live), "{}", s.url);
        }
    }

    #[test]
    fn the_account_and_positions_move_with_fills() {
        let (c, f) = client();
        let a = c.account().unwrap();
        assert_eq!((a.cash.as_str(), a.status.as_str()), ("100000", "ACTIVE"));
        assert_eq!(a.number, "…042");
        let o = taken(c.place(&spec("me-1", Side::Buy, Some("10"), None)));
        assert_eq!(o.status, Status::Accepted);
        assert_eq!(c.orders(Which::Open, 10).unwrap().len(), 1);

        f.fill(&o.id, 4.0, 100.0).unwrap();
        let o = c.order(&o.id).unwrap().unwrap();
        assert_eq!(o.status, Status::PartiallyFilled);
        assert_eq!(o.filled_qty, "4");
        f.fill(&o.id, 6.0, 110.0).unwrap();
        let o = c.order(&o.id).unwrap().unwrap();
        assert_eq!(o.status, Status::Filled);
        assert_eq!(o.filled_qty, "10");
        assert_eq!(o.filled_avg_price.as_deref(), Some("106"));
        assert!(f.fill(&o.id, 1.0, 1.0).is_err());
        assert!(c.orders(Which::Open, 10).unwrap().is_empty());
        assert_eq!(c.orders(Which::Recent, 10).unwrap().len(), 1);

        let p = c.positions().unwrap();
        assert_eq!(
            (p[0].qty.as_str(), p[0].avg_entry_price.as_deref()),
            ("10", Some("106"))
        );
        assert_eq!(c.account().unwrap().cash, "98940");

        let s = taken(c.place(&spec("me-2", Side::Sell, Some("2.5"), None)));
        f.fill(&s.id, 2.5, 120.0).unwrap();
        assert_eq!(c.positions().unwrap()[0].qty, "7.5");
        assert_eq!(c.account().unwrap().cash, "99240");

        let n = taken(c.place(&spec("me-3", Side::Buy, None, Some("50"))));
        assert_eq!(n.notional.as_deref(), Some("50"));
        f.fill(&n.id, 0.5, 100.0).unwrap();
        assert_eq!(c.order(&n.id).unwrap().unwrap().status, Status::Filled);
        assert_eq!(c.positions().unwrap()[0].qty, "8");
    }

    #[test]
    fn statuses_move_and_a_cancel_is_asked_only_of_an_open_order() {
        let (c, f) = client();
        let a = taken(c.place(&spec("me-1", Side::Buy, Some("1"), None)));
        let b = taken(c.place(&spec("me-2", Side::Buy, Some("1"), None)));
        f.move_to(&a.id, "expired").unwrap();
        assert_eq!(c.order(&a.id).unwrap().unwrap().status, Status::Expired);
        assert!(matches!(c.cancel(&a.id), Cancel::NotCancelable(_)));
        assert_eq!(c.cancel(&b.id), Cancel::Asked);
        assert_eq!(
            c.order(&b.id).unwrap().unwrap().status,
            Status::PendingCancel
        );
        f.move_to(&b.id, "canceled").unwrap();
        assert_eq!(c.order(&b.id).unwrap().unwrap().status, Status::Canceled);
        assert!(matches!(
            c.cancel("00000000-0000-4000-8000-000000000999"),
            Cancel::Refused { status: 404, .. }
        ));
        f.move_to(&b.id, "held_by_desk").unwrap();
        assert_eq!(
            c.order(&b.id).unwrap().unwrap().status,
            Status::Other("held_by_desk".into())
        );
    }

    #[test]
    fn a_refused_order_keeps_nothing() {
        let (c, f) = client();
        f.next_place(NextPlace::Refuse(422, "symbol is not tradable".into()));
        assert_eq!(
            c.place(&spec("me-1", Side::Buy, Some("1"), None)),
            Placed::Refused {
                status: 422,
                words: "symbol is not tradable".into()
            }
        );
        f.block_trading(true);
        assert!(matches!(
            c.place(&spec("me-2", Side::Buy, Some("1"), None)),
            Placed::Refused { status: 403, .. }
        ));
        f.block_trading(false);
        f.set_cash(10.0);
        assert!(matches!(
            c.place(&spec("me-3", Side::Buy, None, Some("50"))),
            Placed::Refused { status: 403, .. }
        ));
        assert_eq!(f.orders_kept(), 0);
        assert!(c.account().unwrap().cash == "10");
        f.block_account(true);
        f.set_status("ACCOUNT_CLOSED");
        let a = c.account().unwrap();
        assert!(a.account_blocked && a.status == "ACCOUNT_CLOSED");
    }

    #[test]
    fn an_answer_lost_after_the_order_was_kept_is_found_by_its_client_order_id() {
        let (c, f) = client();
        f.next_place(NextPlace::KeptButLost(
            "the connection to Alpaca broke or timed out".into(),
        ));
        let p = c.place(&spec("me-1", Side::Buy, Some("1"), None));
        assert!(matches!(p, Placed::Unclear { .. }), "{p:?}");
        assert!(matches!(
            c.place(&spec("me-1", Side::Buy, Some("1"), None)),
            Placed::NotSent(_)
        ));
        assert_eq!(f.count("POST"), 1);
        let o = c.order_by_client_id("me-1").unwrap().unwrap();
        assert_eq!(Some(o.id), f.id_of("me-1"));
    }

    #[test]
    fn an_answer_lost_before_the_order_was_kept_finds_nothing() {
        let (c, f) = client();
        f.next_place(NextPlace::LostBeforeKept("timed out".into()));
        assert!(matches!(
            c.place(&spec("me-1", Side::Buy, Some("1"), None)),
            Placed::Unclear { .. }
        ));
        assert_eq!(c.order_by_client_id("me-1").unwrap(), None);
        assert_eq!(f.count("POST"), 1);
        assert_eq!(f.orders_kept(), 0);
    }

    #[test]
    fn a_server_error_or_garbled_answer_after_keeping_is_unclear() {
        let (c, f) = client();
        f.next_place(NextPlace::KeptThen(500));
        f.next_place(NextPlace::KeptThenGarbled);
        for cid in ["me-1", "me-2"] {
            let p = c.place(&spec(cid, Side::Buy, Some("1"), None));
            assert!(matches!(p, Placed::Unclear { .. }), "{p:?}");
            assert!(c.order_by_client_id(cid).unwrap().is_some());
        }
        assert_eq!(f.orders_kept(), 2);
    }

    #[test]
    fn reads_can_be_lost_and_found_again() {
        let (c, f) = client();
        f.lose("GET", crate::ACCOUNT_PATH, "timed out");
        assert_eq!(c.account().unwrap_err(), "no answer from Alpaca: timed out");
        f.answer_again("GET", crate::ACCOUNT_PATH);
        assert!(c.account().is_ok());
    }

    #[test]
    fn a_repeated_client_order_id_reaching_the_stand_in_is_refused() {
        let f = Fake::paper();
        let body = spec("me-1", Side::Buy, Some("1"), None).body();
        let req = Req {
            method: "POST",
            url: format!("{BASE}{}", crate::ORDERS_PATH),
            json: Some(body),
        };
        assert_eq!(f.call(&req, &keys()).unwrap().status, 200);
        assert_eq!(f.call(&req, &keys()).unwrap().status, 422);
        assert_eq!(f.orders_kept(), 1);
    }

    #[test]
    fn open_orders_paginates_with_until_and_refuses_past_the_page_cap() {
        let (c, f) = client();
        f.hold("SPY", 10.0, 500.0);
        let old = spec("old-sell", Side::Sell, Some("6"), None);
        taken(c.place(&old));
        for i in 0..4 {
            let cid = format!("buy-{i}");
            let b = spec(&cid, Side::Buy, Some("1"), None);
            taken(c.place(&b));
        }
        let all = c.open_orders(2).unwrap();
        assert_eq!(all.len(), 5);
        assert_eq!(all.last().unwrap().client_order_id, "old-sell");

        for i in 4..10 {
            let cid = format!("buy-{i}");
            let b = spec(&cid, Side::Buy, Some("1"), None);
            taken(c.place(&b));
        }
        let err = c.open_orders(1).unwrap_err();
        assert!(err.contains("more than 10 pages"), "{err}");
    }

    fn crypto_world() -> (Client, Arc<Fake>) {
        let (c, f) = client();
        f.crypto_asset("BTC/USD", true, "0.0001", "0.0001", "1");
        f.set_cash(1_000.0);
        (c, f)
    }

    fn crypto_spec(
        a: &crate::shapes::CryptoAsset,
        cid: &str,
        side: Side,
        qty: &str,
    ) -> crate::spec::CryptoSpec {
        crate::spec::CryptoSpec::new(&crate::spec::CryptoDraft {
            asset: a,
            side,
            order_type: OrderType::Limit,
            qty: Some(qty),
            notional: None,
            limit_price: Some("80000"),
            ref_price: None,
            time_in_force: crate::spec::CryptoTif::Gtc,
            client_order_id: cid,
        })
        .unwrap()
    }

    fn post(c: &Client, body: String) -> Resp {
        c.send("POST", crate::ORDERS_PATH, Some(body)).unwrap()
    }

    #[test]
    fn the_crypto_asset_list_reads_through_the_client_on_alpaca_s_path() {
        let (c, f) = crypto_world();
        let l = c.crypto_assets().unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].min_trade_increment.as_deref(), Some("0.0001"));
        let s = f.sent.lock().unwrap().last().unwrap().clone();
        assert_eq!(
            s.url,
            "https://paper-api.alpaca.markets/v2/assets?asset_class=crypto"
        );
        assert!(crate::gate("GET", &s.url).is_ok());
    }

    #[test]
    fn a_crypto_body_is_taken_as_alpaca_takes_it_and_reads_back_as_crypto() {
        let (c, f) = crypto_world();
        let a = c.crypto_assets().unwrap().remove(0);
        let r = post(&c, crypto_spec(&a, "me-c1", Side::Buy, "0.001").body());
        assert_eq!(r.status, 200, "{}", r.body);
        let o = c.order_by_client_id("me-c1").unwrap().unwrap();
        assert!(o.asset.is_crypto());
        assert_eq!(o.symbol, "BTC/USD");
        assert_eq!(o.time_in_force, "gtc");
        let id = o.id.clone();
        f.fill(&id, 0.001, 80000.0).unwrap();
        let p = c.positions().unwrap();
        assert!(p[0].asset.is_crypto() && p[0].symbol == "BTC/USD");
        taken(c.place(&spec("me-s1", Side::Buy, Some("1"), None)));
        let p = c.positions().unwrap();
        assert!(
            p.iter()
                .all(|p| p.asset.is_crypto() == (p.symbol == "BTC/USD"))
        );
    }

    #[test]
    fn the_fake_holds_alpaca_s_crypto_rules() {
        let (c, f) = crypto_world();
        let a = c.crypto_assets().unwrap().remove(0);
        let base: Value =
            serde_json::from_str(&crypto_spec(&a, "me-c2", Side::Buy, "0.001").body()).unwrap();
        let refused = |edit: &dyn Fn(&mut Value)| {
            let mut b = base.clone();
            edit(&mut b);
            post(&c, b.to_string()).status
        };
        assert_eq!(refused(&|b| b["time_in_force"] = json!("day")), 422);
        assert_eq!(refused(&|b| b["extended_hours"] = json!(true)), 422);
        assert_eq!(refused(&|b| b["qty"] = json!("0.00005")), 422);
        assert_eq!(refused(&|b| b["qty"] = json!("0.00015")), 422);
        assert_eq!(refused(&|b| b["limit_price"] = json!("80000.5")), 422);
        assert_eq!(refused(&|b| b["symbol"] = json!("ETH/USD")), 422);
        assert_eq!(refused(&|b| b["qty"] = json!("0.02")), 403, "no margin");
        assert_eq!(refused(&|b| b["side"] = json!("sell")), 403, "no shorts");
        assert_eq!(f.orders_kept(), 0);
        f.crypto_asset("BTC/USD", false, "0.0001", "0.0001", "1");
        assert_eq!(refused(&|_| {}), 422);
    }

    #[test]
    fn the_fake_sizes_crypto_market_and_dollar_orders_against_cash_and_holdings() {
        let (c, f) = crypto_world();
        let a = c.crypto_assets().unwrap().remove(0);
        let mut market: Value =
            serde_json::from_str(&crypto_spec(&a, "me-m1", Side::Buy, "0.001").body()).unwrap();
        market["type"] = json!("market");
        market.as_object_mut().unwrap().remove("limit_price");
        let status = |edit: &dyn Fn(&mut Value)| {
            let mut b = market.clone();
            edit(&mut b);
            post(&c, b.to_string()).status
        };
        assert_eq!(status(&|_| {}), 422, "no market price: refused, never free");
        f.crypto_price("BTC/USD", 80_000.0);
        assert_eq!(
            status(&|b| b["qty"] = json!("0.02")),
            403,
            "$1,600 over $1,000 cash"
        );
        let dollars = |n: &str, side: &str| {
            let n = n.to_string();
            let side = side.to_string();
            move |b: &mut Value| {
                b.as_object_mut().unwrap().remove("qty");
                b["notional"] = json!(n);
                b["side"] = json!(side);
            }
        };
        assert_eq!(status(&dollars("1500", "buy")), 403, "dollars over cash");
        assert_eq!(
            status(&dollars("10", "sell")),
            403,
            "a dollar sale with nothing held"
        );
        f.hold("BTC/USD", 0.001, 80_000.0);
        assert_eq!(
            status(&dollars("100", "sell")),
            403,
            "$100 is more than the $80 held"
        );
        assert_eq!(status(&|b| b["side"] = json!("sell")), 200);
        assert_eq!(f.orders_kept(), 1);
        let mut b = market.clone();
        b["client_order_id"] = json!("me-m2");
        dollars("40", "sell")(&mut b);
        assert_eq!(post(&c, b.to_string()).status, 200, "half of what is held");
        b["client_order_id"] = json!("me-m3");
        dollars("500", "buy")(&mut b);
        assert_eq!(post(&c, b.to_string()).status, 200);
    }

    fn stock(symbol: &str, cid: &str) -> OrderSpec {
        OrderSpec::new(&Draft {
            symbol,
            side: Side::Buy,
            order_type: OrderType::Limit,
            qty: Some("1"),
            notional: None,
            limit_price: Some("10"),
            client_order_id: cid,
            extended_hours: false,
        })
        .unwrap()
    }

    #[test]
    fn a_five_letter_usd_symbol_goes_as_stock_unless_alpaca_says_it_is_a_pair() {
        let (c, f) = crypto_world();
        f.crypto_asset("AB/USD", true, "0.0001", "0.0001", "1");
        f.stock_asset("XYUSD");
        let posts = |f: &Fake| f.count("POST");
        let asks = |f: &Fake| {
            f.sent
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.url.contains("/v2/assets/"))
                .count()
        };
        assert!(c.alpaca_says_crypto("ABUSD"));
        assert!(!c.alpaca_says_crypto("XYUSD"));
        assert!(!c.alpaca_says_crypto("QQUSD"), "404: as before");
        let asked = asks(&f);
        assert!(!c.alpaca_says_crypto("SPY"));
        assert!(!c.alpaca_says_crypto("ABCD"));
        assert_eq!(asked, asks(&f), "only a five-letter USD symbol is asked");
        f.lose("GET", "/v2/assets/ABUSD", "timed out");
        assert!(
            !c.alpaca_says_crypto("ABUSD"),
            "an unread answer sends as before"
        );
        // The ask is the ticket's check, made before its last quote-age check: place asks nothing.
        let asked = asks(&f);
        assert_eq!(taken(c.place(&stock("XYUSD", "me-a2"))).symbol, "XYUSD");
        assert_eq!(asks(&f), asked);
        assert_eq!(posts(&f), 1);
    }
}
