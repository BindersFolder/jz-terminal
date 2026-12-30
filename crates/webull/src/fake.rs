use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::{Call, Fail, Headers, Req, Resp, Transport};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub method: String,
    pub url: String,
    pub body: Option<String>,
}

#[derive(Debug, Clone)]
pub enum NextPlace {
    Refuse(u16, String),
    /// Refused with this error code of Webull's.
    RefuseAs(u16, String, String),
    KeptButLost(String),
    LostBeforeKept(String),
    KeptThen(u16),
    KeptThenGarbled,
}

/// How an asked cancel ends. Webull only says that it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Cancels {
    /// Only asked: the order stays open until a test moves it.
    #[default]
    Asked,
    /// Over once the order was read alone this many times more.
    AfterReads(u32),
    /// The rest fills at this price first.
    Fills(f64),
}

pub const CASH_ACCOUNT: &str = "SBXCASH0001";
pub const MARGIN_ACCOUNT: &str = "SBXMRGN0002";

struct Book {
    account_type: String,
    class: Option<String>,
    cash: f64,
    positions: BTreeMap<String, (f64, f64)>,
    /// Options listed under their stock's own symbol.
    options: Vec<(String, f64, f64)>,
    /// Rows sent with no word of what they are.
    unsaid: Vec<(String, f64, f64)>,
    /// What the positions list still says while it runs behind the fills.
    behind: Option<Value>,
    /// The day's result, where the balance gives one.
    day: Option<String>,
    orders: Vec<Value>,
}

struct State {
    books: BTreeMap<String, Book>,
    next_id: u64,
    next_place: VecDeque<NextPlace>,
    /// The last order lost before it was kept.
    late: Option<String>,
    lost: HashMap<Call, String>,
    busy: HashSet<Call>,
    secret: Option<Zeroizing<String>>,
    nonces: HashSet<String>,
    cancel_asked: Vec<String>,
    cancels: Cancels,
    /// Reads left until an asked cancel is over, by client_order_id.
    ending: HashMap<String, u32>,
    /// Whether the trading calls need the token too.
    token_to_trade: bool,
    token: Option<(String, String, i64)>,
    quotes: BTreeMap<String, (f64, f64, f64, i64)>,
    /// When a symbol last traded, where that is not when its quote was made.
    traded: BTreeMap<String, i64>,
    /// The last price its positions list gives a symbol; its average where none is set.
    last: BTreeMap<String, f64>,
    lists: Vec<(String, String, Vec<String>)>,
    coins: BTreeMap<String, Value>,
    ioc_fills: HashMap<String, f64>,
    deny_overnight: bool,
    now_ms: Option<Arc<dyn Fn() -> i64 + Send + Sync>>,
}

impl Book {
    fn crypto(&self) -> bool {
        self.class.as_deref() == Some("CRYPTO")
    }

    /// What an order has left to fill.
    fn left(o: &Value) -> f64 {
        f(&o["quantity"]) - f(&o["filled_quantity"])
    }

    /// Shares of a symbol that no open sale holds.
    fn free(&self, symbol: &str) -> f64 {
        let held = self.positions.get(symbol).map_or(0.0, |p| p.0);
        let selling: f64 = self
            .orders
            .iter()
            .filter(|o| o["symbol"] == symbol && o["side"] == "SELL")
            .filter(|o| OPEN.contains(&o["status"].as_str().unwrap_or("")))
            .map(Self::left)
            .sum();
        held - selling
    }

    fn fill(&mut self, i: usize, qty: f64, price: f64) -> Result<(), String> {
        let o = self.orders[i].clone();
        if !OPEN.contains(&o["status"].as_str().unwrap_or("")) {
            return Err("the order is not open".into());
        }
        if qty <= 0.0 {
            return Err("a fill is above zero".into());
        }
        let done = f(&o["filled_quantity"]);
        let left = f(&o["quantity"]) - done;
        if qty > left + 1e-9 {
            return Err("more than the order has left".into());
        }
        let avg = (f(&o["filled_price"]) * done + price * qty) / (done + qty);
        let full = (left - qty).abs() < 1e-9;
        let sym = o["symbol"].as_str().unwrap_or("").to_string();
        let sign = if o["side"] == "BUY" { 1.0 } else { -1.0 };
        let o = &mut self.orders[i];
        o["filled_quantity"] = json!(num(done + qty));
        o["filled_price"] = json!(num(avg));
        o["status"] = json!(if full { "FILLED" } else { "PARTIAL_FILLED" });
        self.cash -= sign * qty * price;
        let (held, cost) = self.positions.get(&sym).copied().unwrap_or((0.0, 0.0));
        let now = held + sign * qty;
        if now.abs() < 1e-9 {
            self.positions.remove(&sym);
        } else {
            let cost = if sign > 0.0 {
                (cost * held + price * qty) / now
            } else {
                cost
            };
            self.positions.insert(sym, (now, cost));
        }
        Ok(())
    }
}

pub const FAKE_TOKEN: &str = "0123456789abcdef0123456789abcdef";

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
        body: body.to_string(),
    })
}

fn refuse(status: u16, code: &str, message: &str) -> Result<Resp, Fail> {
    answer(status, json!({"error_code": code, "message": message}))
}

const OPEN: &[&str] = &["SUBMITTED", "PARTIAL_FILLED"];

const SIGNING: [&str; 7] = [
    "x-app-key",
    "x-timestamp",
    "x-signature",
    "x-signature-algorithm",
    "x-signature-version",
    "x-signature-nonce",
    "x-version",
];

impl Default for Fake {
    fn default() -> Self {
        Self::sandbox()
    }
}

fn book(account_type: &str) -> Book {
    Book {
        account_type: account_type.into(),
        class: None,
        cash: 100_000.0,
        positions: BTreeMap::new(),
        options: Vec::new(),
        unsaid: Vec::new(),
        behind: None,
        day: None,
        orders: Vec::new(),
    }
}

impl Fake {
    pub fn sandbox() -> Self {
        let mut books = BTreeMap::new();
        books.insert(CASH_ACCOUNT.to_string(), book("CASH"));
        books.insert(MARGIN_ACCOUNT.to_string(), book("MARGIN"));
        Self {
            state: Mutex::new(State {
                books,
                next_id: 1,
                next_place: VecDeque::new(),
                late: None,
                lost: HashMap::new(),
                busy: HashSet::new(),
                secret: None,
                nonces: HashSet::new(),
                cancel_asked: Vec::new(),
                cancels: Cancels::Asked,
                ending: HashMap::new(),
                token_to_trade: false,
                token: None,
                quotes: BTreeMap::new(),
                traded: BTreeMap::new(),
                last: BTreeMap::new(),
                lists: vec![],
                coins: BTreeMap::new(),
                ioc_fills: HashMap::new(),
                deny_overnight: false,
                now_ms: None,
            }),
            sent: Mutex::new(Vec::new()),
        }
    }

    pub fn check_signatures(&self, app_secret: &str) {
        self.state.lock().unwrap().secret = Some(Zeroizing::new(app_secret.into()));
    }

    pub fn use_clock(&self, f: Arc<dyn Fn() -> i64 + Send + Sync>) {
        self.state.lock().unwrap().now_ms = Some(f);
    }

    pub fn add_account(&self, account: &str, account_type: &str, cash: f64) {
        let mut b = book(account_type);
        b.cash = cash;
        self.state.lock().unwrap().books.insert(account.into(), b);
    }

    /// An account with its class as given, such as CRYPTO on a CASH type.
    pub fn add_account_of_class(&self, account: &str, account_type: &str, class: &str, cash: f64) {
        let mut b = book(account_type);
        b.class = Some(class.into());
        b.cash = cash;
        self.state.lock().unwrap().books.insert(account.into(), b);
    }

    pub fn drop_account(&self, account: &str) {
        self.state.lock().unwrap().books.remove(account);
    }

    /// Webull's crypto account: type CASH (Webull's documents give it none), class CRYPTO.
    pub fn add_crypto_account(&self, account: &str, cash: f64) {
        self.add_account_of_class(account, "CASH", "CRYPTO", cash);
    }

    /// A coin's details as Webull lists them: status OC, CO or NT, and its price step.
    pub fn coin(&self, symbol: &str, status: &str, price_step: &str, min_trade_amt: &str) {
        self.state.lock().unwrap().coins.insert(
            symbol.into(),
            json!({"symbol": symbol, "name": symbol, "category": "US_CRYPTO", "status": status,
                   "price_step": price_step, "min_trade_amt": min_trade_amt, "max_trade_amt": "100000",
                   "min_trade_qty": "0.00000001", "max_trade_qty": "1000000", "lot_size": "0.00000001",
                   "currency": "USD"}),
        );
    }

    /// A listed coin's lot, least and most quantity and most amount.
    pub fn coin_sizes(&self, symbol: &str, lot: &str, min_qty: &str, max_qty: &str, max_amt: &str) {
        if let Some(c) = self.state.lock().unwrap().coins.get_mut(symbol) {
            c["lot_size"] = json!(lot);
            c["min_trade_qty"] = json!(min_qty);
            c["max_trade_qty"] = json!(max_qty);
            c["max_trade_amt"] = json!(max_amt);
        }
    }

    /// The most an IOC crypto order in this coin fills; the rest ends cancelled.
    pub fn ioc_fills_at_most(&self, symbol: &str, qty: f64) {
        self.state
            .lock()
            .unwrap()
            .ioc_fills
            .insert(symbol.into(), qty);
    }

    pub fn set_cash(&self, account: &str, cash: f64) {
        if let Some(b) = self.state.lock().unwrap().books.get_mut(account) {
            b.cash = cash;
        }
    }

    pub fn day_result(&self, account: &str, dollars: &str) {
        if let Some(b) = self.state.lock().unwrap().books.get_mut(account) {
            b.day = Some(dollars.into());
        }
    }

    pub fn hold(&self, account: &str, symbol: &str, qty: f64, avg_price: f64) {
        if let Some(b) = self.state.lock().unwrap().books.get_mut(account) {
            b.positions.insert(symbol.into(), (qty, avg_price));
        }
    }

    /// The shares really held, whatever the positions list says.
    pub fn held_now(&self, account: &str, symbol: &str) -> f64 {
        let s = self.state.lock().unwrap();
        let book = s.books.get(account);
        book.and_then(|b| b.positions.get(symbol))
            .map_or(0.0, |p| p.0)
    }

    /// While on, the positions lists stay as they are now, whatever fills.
    pub fn positions_behind(&self, on: bool) {
        let s = &mut *self.state.lock().unwrap();
        for b in s.books.values_mut() {
            b.behind = on.then(|| Self::positions(b, &s.last));
        }
    }

    /// An option, listed as Webull lists one: under its stock's own symbol.
    pub fn hold_option(&self, account: &str, symbol: &str, qty: f64, avg_price: f64) {
        if let Some(b) = self.state.lock().unwrap().books.get_mut(account) {
            b.options.push((symbol.into(), qty, avg_price));
        }
    }

    /// A row that does not say what it is of.
    pub fn hold_unsaid(&self, account: &str, symbol: &str, qty: f64, avg_price: f64) {
        if let Some(b) = self.state.lock().unwrap().books.get_mut(account) {
            b.unsaid.push((symbol.into(), qty, avg_price));
        }
    }

    pub fn cancels(&self, how: Cancels) {
        self.state.lock().unwrap().cancels = how;
    }

    /// The trading calls refuse without a good access token, as Webull's LIVE side does.
    pub fn token_to_trade(&self) {
        self.state.lock().unwrap().token_to_trade = true;
    }

    pub fn last_price(&self, symbol: &str, price: f64) {
        let mut s = self.state.lock().unwrap();
        s.last.insert(symbol.into(), price);
    }

    pub fn next_place(&self, n: NextPlace) {
        self.state.lock().unwrap().next_place.push_back(n);
    }

    pub fn token_is(&self, status: &str, expires_at_ms: i64) {
        let mut s = self.state.lock().unwrap();
        let v = s
            .token
            .as_ref()
            .map(|t| t.0.clone())
            .unwrap_or_else(|| FAKE_TOKEN.into());
        s.token = Some((v, status.into(), expires_at_ms));
    }

    pub fn quote(&self, symbol: &str, price: f64, bid: f64, ask: f64, at_ms: i64) {
        self.state
            .lock()
            .unwrap()
            .quotes
            .insert(symbol.into(), (price, bid, ask, at_ms));
    }

    pub fn traded_at(&self, symbol: &str, at_ms: i64) {
        let mut s = self.state.lock().unwrap();
        s.traded.insert(symbol.into(), at_ms);
    }

    pub fn deny_overnight(&self, on: bool) {
        self.state.lock().unwrap().deny_overnight = on;
    }

    pub fn watchlists(&self) -> Vec<(String, String, Vec<String>)> {
        self.state.lock().unwrap().lists.clone()
    }

    pub fn lose(&self, call: Call, why: &str) {
        self.state.lock().unwrap().lost.insert(call, why.into());
    }

    pub fn busy(&self, call: Call) {
        self.state.lock().unwrap().busy.insert(call);
    }

    pub fn answer_again(&self, call: Call) {
        let mut s = self.state.lock().unwrap();
        s.lost.remove(&call);
        s.busy.remove(&call);
    }

    pub fn order(&self, cid: &str) -> Option<Value> {
        let s = self.state.lock().unwrap();
        s.books
            .values()
            .flat_map(|b| b.orders.iter())
            .find(|o| o["client_order_id"] == cid)
            .cloned()
    }

    /// The last order lost before it was kept gets there after all.
    pub fn arrive(&self) {
        let mut s = self.state.lock().unwrap();
        let late = s.late.take();
        assert!(Self::place(&mut s, late.as_deref()).is_ok_and(|r| r.status == 200));
    }

    /// From now on Webull has no such order, listed or asked for alone.
    pub fn forget(&self, cid: &str) {
        let mut s = self.state.lock().unwrap();
        for b in s.books.values_mut() {
            b.orders.retain(|o| o["client_order_id"] != cid);
        }
    }

    /// The orders still open, of every account.
    pub fn open_now(&self) -> Vec<Value> {
        let s = self.state.lock().unwrap();
        let all = s.books.values().flat_map(|b| b.orders.iter());
        all.filter(|o| OPEN.contains(&o["status"].as_str().unwrap_or("")))
            .cloned()
            .collect()
    }

    /// Whether an access token was asked for and is not approved yet.
    pub fn token_waits(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.token.as_ref().is_some_and(|t| t.1 == "PENDING")
    }

    pub fn orders_kept(&self) -> usize {
        let s = self.state.lock().unwrap();
        s.books.values().map(|b| b.orders.len()).sum()
    }

    pub fn cancel_asked(&self, cid: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .cancel_asked
            .iter()
            .any(|c| c == cid)
    }

    fn with_order<T>(
        &self,
        cid: &str,
        f: impl FnOnce(&mut Book, usize) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut s = self.state.lock().unwrap();
        for b in s.books.values_mut() {
            if let Some(i) = b.orders.iter().position(|o| o["client_order_id"] == cid) {
                return f(b, i);
            }
        }
        Err("no such order".into())
    }

    pub fn move_to(&self, cid: &str, status: &str) -> Result<(), String> {
        self.with_order(cid, |b, i| {
            b.orders[i]["status"] = json!(status);
            Ok(())
        })
    }

    /// The order's limit, changed in Webull's own app.
    pub fn reprice(&self, cid: &str, limit: &str) -> Result<(), String> {
        self.with_order(cid, |b, i| {
            b.orders[i]["limit_price"] = json!(limit);
            Ok(())
        })
    }

    pub fn fill(&self, cid: &str, qty: f64, price: f64) -> Result<(), String> {
        self.with_order(cid, |b, i| b.fill(i, qty, price))
    }

    pub fn count(&self, method: &str) -> usize {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == method)
            .count()
    }

    fn accounts(s: &State) -> Value {
        s.books
            .iter()
            .map(|(id, b)| {
                json!({
                    "account_id": id,
                    "account_type": b.account_type,
                    "account_class": b.class.clone().unwrap_or_else(|| format!("INDIVIDUAL_{}", b.account_type)),
                    "account_number": format!("5MV{}", &id[id.len() - 4..]),
                })
            })
            .collect()
    }

    fn balance(id: &str, b: &Book) -> Value {
        let mv: f64 = b.positions.values().map(|(q, p)| q * p).sum();
        let bp = if b.account_type == "MARGIN" {
            b.cash * 2.0
        } else {
            b.cash
        };
        let mut out = json!({
            "account_id": id,
            "total_asset": num(b.cash + mv),
            "account_currency_assets": [{
                "currency": "USD",
                "cash_balance": num(b.cash),
                "settled_cash": num(b.cash),
                "unsettled_cash": "0",
                "buying_power": num(bp),
                "market_value": num(mv),
                "net_liquidation_value": num(b.cash + mv),
            }],
        });
        if let Some(d) = &b.day {
            out["account_currency_assets"][0]["day_profit_loss"] = json!(d);
        }
        out
    }

    /// The fields Webull documents for a position: a last price, and no market value.
    fn positions(b: &Book, last: &BTreeMap<String, f64>) -> Value {
        let kind = if b.crypto() { "CRYPTO" } else { "EQUITY" };
        let options = b.options.iter().map(|(s, q, p)| (s, q, p, "OPTION"));
        let unsaid = b.unsaid.iter().map(|(s, q, p)| (s, q, p, ""));
        let held = b.positions.iter().map(|(s, (q, p))| (s, q, p, kind));
        options
            .chain(unsaid)
            .chain(held)
            .map(|(sym, q, p, kind)| {
                let now = last.get(sym).unwrap_or(p);
                let mut row = json!({
                    "symbol": sym,
                    "quantity": num(*q),
                    "cost_price": num(*p),
                    "last_price": num(*now),
                    "unrealized_profit_loss": num((now - p) * q),
                    "currency": "USD",
                });
                if !kind.is_empty() {
                    row["instrument_type"] = json!(kind);
                }
                row
            })
            .collect()
    }

    fn open_orders(b: &Book, page_size: usize, after_cid: &str) -> Value {
        let mut iter = b
            .orders
            .iter()
            .rev()
            .filter(|o| OPEN.contains(&o["status"].as_str().unwrap_or("")));
        if !after_cid.is_empty() {
            for o in iter.by_ref() {
                if o["client_order_id"].as_str() == Some(after_cid) {
                    break;
                }
            }
        }
        let mut orders: Vec<Value> = iter.take(page_size + 1).cloned().collect();
        let has_next = orders.len() > page_size;
        orders.truncate(page_size);
        json!({"has_next": has_next, "orders": orders})
    }

    fn place(s: &mut State, body: Option<&str>) -> Result<Resp, Fail> {
        let next = match s.next_place.pop_front() {
            Some(NextPlace::LostBeforeKept(w)) => {
                s.late = body.map(String::from);
                return Err(Fail::Lost(w));
            }
            Some(NextPlace::Refuse(code, m)) => return refuse(code, "ORDER_REFUSED", &m),
            Some(NextPlace::RefuseAs(code, name, m)) => return refuse(code, &name, &m),
            other => other,
        };
        let Some(b) = body.and_then(|b| serde_json::from_str::<Value>(b).ok()) else {
            return refuse(400, "INVALID_PARAMETER", "the body is not JSON");
        };
        let account = b["account_id"].as_str().unwrap_or("").to_string();
        let Some(new) = b["new_orders"].as_array().filter(|l| l.len() == 1) else {
            return refuse(400, "INVALID_PARAMETER", "one new order");
        };
        let o = new[0].clone();
        let id = format!("{}", 900_000 + s.next_id);
        let Some(book) = s.books.get_mut(&account) else {
            return refuse(400, "ACCOUNT_NOT_FOUND", "account not found");
        };
        let cid = o["client_order_id"].as_str().unwrap_or("").to_string();
        if book
            .orders
            .iter()
            .any(|k| k["client_order_id"] == cid.as_str())
        {
            return refuse(
                400,
                "DUPLICATE_CLIENT_ORDER_ID",
                "client_order_id already used",
            );
        }
        let word = |k: &str| o[k].as_str().unwrap_or("").to_string();
        let crypto = word("instrument_type") == "CRYPTO";
        if crypto != book.crypto() {
            return refuse(
                400,
                "ACCOUNT_INSTRUMENT_MISMATCH",
                "this account does not trade this instrument",
            );
        }
        if crypto {
            let kept = match Self::crypto_order(book, &s.coins, &s.quotes, &s.ioc_fills, &o, &id) {
                Ok(k) => k,
                Err(r) => return r,
            };
            book.orders.push(kept);
            s.next_id += 1;
            return match next {
                Some(NextPlace::KeptButLost(w)) => Err(Fail::Lost(w)),
                Some(NextPlace::KeptThen(code)) => refuse(code, "INTERNAL_ERROR", "internal error"),
                Some(NextPlace::KeptThenGarbled) => Ok(Resp {
                    status: 200,
                    body: "<html>gateway</html>".into(),
                }),
                _ => answer(200, json!({"client_order_id": cid, "order_id": id})),
            };
        }
        let side = word("side");
        let qty = f(&o["quantity"]);
        let fraction = word("quantity").contains('.');
        let fixed = [
            ("combo_type", "NORMAL"),
            ("instrument_type", "EQUITY"),
            ("market", "US"),
            ("time_in_force", "DAY"),
            ("entrust_type", "QTY"),
        ];
        let session = word("support_trading_session");
        if fixed.iter().any(|(k, v)| word(k) != *v)
            || !["CORE", "ALL", "NIGHT"].contains(&session.as_str())
            || (session != "CORE" && word("order_type") != "LIMIT")
            || !["BUY", "SELL"].contains(&side.as_str())
            || !["MARKET", "LIMIT"].contains(&word("order_type").as_str())
            || qty <= 0.0
        {
            return refuse(400, "INVALID_PARAMETER", "order not supported");
        }
        if fraction && (word("order_type") != "MARKET" || qty > 1.0) {
            return refuse(
                400,
                "INVALID_PARAMETER",
                "fractional orders are market, at most 1 share",
            );
        }
        if side == "SELL" {
            if qty > book.free(&word("symbol")) + 1e-9 {
                return refuse(400, "INSUFFICIENT_POSITION", "not enough shares to sell");
            }
        } else if word("order_type") == "LIMIT" && qty * f(&o["limit_price"]) > book.cash {
            return refuse(
                400,
                "INSUFFICIENT_BUYING_POWER",
                "insufficient buying power",
            );
        }
        let mut kept = json!({
            "client_order_id": cid,
            "order_id": id,
            "symbol": o["symbol"],
            "side": side,
            "order_type": o["order_type"],
            "time_in_force": "DAY",
            "quantity": o["quantity"],
            "filled_quantity": "0",
            "status": "SUBMITTED",
        });
        if o.get("limit_price").is_some() {
            kept["limit_price"] = o["limit_price"].clone();
        }
        book.orders.push(kept);
        s.next_id += 1;
        match next {
            Some(NextPlace::KeptButLost(w)) => Err(Fail::Lost(w)),
            Some(NextPlace::KeptThen(code)) => refuse(code, "INTERNAL_ERROR", "internal error"),
            Some(NextPlace::KeptThenGarbled) => Ok(Resp {
                status: 200,
                body: "<html>gateway</html>".into(),
            }),
            _ => answer(200, json!({"client_order_id": cid, "order_id": id})),
        }
    }

    /// Webull's crypto rules as its documents give them: MARKET is IOC, LIMIT is DAY or GTC, no
    /// session, 8 decimals, $2.00 at least, the coin's price step, a sale leaving nothing or $2.
    fn crypto_order(
        book: &mut Book,
        coins: &BTreeMap<String, Value>,
        quotes: &BTreeMap<String, (f64, f64, f64, i64)>,
        ioc_fills: &HashMap<String, f64>,
        o: &Value,
        id: &str,
    ) -> Result<Value, Result<Resp, Fail>> {
        let bad = |m: &str| Err(refuse(400, "INVALID_PARAMETER", m));
        let word = |k: &str| o[k].as_str().unwrap_or("").to_string();
        let (side, kind, tif, sym) = (
            word("side"),
            word("order_type"),
            word("time_in_force"),
            word("symbol"),
        );
        let fixed = [
            ("combo_type", "NORMAL"),
            ("market", "US"),
            ("entrust_type", "QTY"),
        ];
        if fixed.iter().any(|(k, v)| word(k) != *v)
            || o.get("support_trading_session").is_some()
            || !["BUY", "SELL"].contains(&side.as_str())
        {
            return bad("crypto order not supported");
        }
        match (kind.as_str(), tif.as_str()) {
            ("MARKET", "IOC") if o.get("limit_price").is_none() => {}
            ("LIMIT", "DAY" | "GTC") if o.get("limit_price").is_some() => {}
            _ => return bad("crypto MARKET is IOC; LIMIT is DAY or GTC"),
        }
        let qt = word("quantity");
        let places = qt.split_once('.').map_or(0, |(_, f)| f.len());
        let qty = f(&o["quantity"]);
        if places > 8 || qty <= 0.0 {
            return bad("crypto quantity takes up to 8 decimal places");
        }
        let Some(coin) = coins.get(&sym) else {
            return Err(refuse(
                400,
                "INSTRUMENT_NOT_SUPPORTED",
                "this coin is not offered",
            ));
        };
        match (coin["status"].as_str(), side.as_str()) {
            (Some("OC"), _) | (Some("CO"), "SELL") => {}
            _ => {
                return Err(refuse(
                    400,
                    "INSTRUMENT_NOT_TRADABLE",
                    "this coin is not tradable now",
                ));
            }
        }
        let q = quotes.get(&sym);
        let price = if kind == "LIMIT" {
            let p = f(&o["limit_price"]);
            let step = f(&coin["price_step"]);
            if step <= 0.0 || ((p / step).round() * step - p).abs() > step * 1e-6 {
                return bad("the price is not a multiple of the price step");
            }
            p
        } else {
            match (q, side.as_str()) {
                (Some(q), "BUY") => q.2,
                (Some(q), _) => q.1,
                (None, _) => return Err(refuse(400, "NO_QUOTE", "no quote for this coin")),
            }
        };
        let least = f(&coin["min_trade_amt"]).max(2.0);
        if qty * price + 1e-9 < least {
            return Err(refuse(
                400,
                "ORDER_AMOUNT_TOO_SMALL",
                &format!("Minimum order amount is ${least:.2}"),
            ));
        }
        let (lot, min_q, max_q, max_amt) = (
            f(&coin["lot_size"]),
            f(&coin["min_trade_qty"]),
            f(&coin["max_trade_qty"]),
            f(&coin["max_trade_amt"]),
        );
        if lot > 0.0 && ((qty / lot).round() * lot - qty).abs() > lot * 1e-6 {
            return bad("the quantity is not a multiple of the lot size");
        }
        if (min_q > 0.0 && qty + 1e-12 < min_q) || (max_q > 0.0 && qty > max_q + 1e-12) {
            return bad("the quantity is outside this coin's least and most");
        }
        if max_amt > 0.0 && qty * price > max_amt + 1e-9 {
            return bad("the order amount is over this coin's most");
        }
        if side == "SELL" {
            let held = book.positions.get(&sym).map_or(0.0, |p| p.0);
            if qty > held + 1e-9 {
                return Err(refuse(400, "INSUFFICIENT_POSITION", "not enough to sell"));
            }
            let bid = q.map_or(price, |q| q.1);
            let left = held - qty;
            if left > 1e-9 && left * bid < 2.0 {
                return Err(refuse(
                    400,
                    "POSITION_BELOW_MINIMUM",
                    "your position must not fall below $2 after placing the order",
                ));
            }
        } else if qty * price > book.cash {
            return Err(refuse(
                400,
                "INSUFFICIENT_BUYING_POWER",
                "insufficient buying power",
            ));
        }
        let mut kept = json!({
            "client_order_id": o["client_order_id"],
            "order_id": id,
            "symbol": sym,
            "side": side,
            "order_type": kind,
            "time_in_force": tif,
            "instrument_type": "CRYPTO",
            "quantity": qt,
            "filled_quantity": "0",
            "status": "SUBMITTED",
        });
        if let Some(p) = o.get("limit_price") {
            kept["limit_price"] = p.clone();
        }
        if kind == "MARKET" {
            let filled = ioc_fills.get(&sym).map_or(qty, |cap| cap.min(qty)).max(0.0);
            let sign = if side == "BUY" { 1.0 } else { -1.0 };
            if filled > 0.0 {
                book.cash -= sign * filled * price;
                let (held, cost) = book.positions.get(&sym).copied().unwrap_or((0.0, 0.0));
                let now = held + sign * filled;
                if now.abs() < 1e-12 {
                    book.positions.remove(&sym);
                } else {
                    let cost = if sign > 0.0 {
                        (cost * held + price * filled) / now
                    } else {
                        cost
                    };
                    book.positions.insert(sym.clone(), (now, cost));
                }
                kept["filled_price"] = json!(num(price));
            }
            kept["filled_quantity"] = json!(num(filled));
            let full = (qty - filled).abs() < 1e-12;
            kept["status"] = json!(if full { "FILLED" } else { "CANCELLED" });
        }
        Ok(kept)
    }

    fn cancel(s: &mut State, body: Option<&str>) -> Result<Resp, Fail> {
        let b: Value = body
            .and_then(|b| serde_json::from_str(b).ok())
            .unwrap_or(Value::Null);
        let cid = b["client_order_id"].as_str().unwrap_or("").to_string();
        let Some(book) = s.books.get_mut(b["account_id"].as_str().unwrap_or("")) else {
            return refuse(400, "ACCOUNT_NOT_FOUND", "account not found");
        };
        let Some((i, o)) = book
            .orders
            .iter()
            .enumerate()
            .find(|(_, o)| o["client_order_id"] == cid.as_str())
        else {
            return refuse(400, "ORDER_NOT_FOUND", "order not found");
        };
        if !OPEN.contains(&o["status"].as_str().unwrap_or("")) {
            return refuse(
                400,
                "ORDER_NOT_CANCELLABLE",
                "order cannot be cancelled now",
            );
        }
        let id = o["order_id"].clone();
        match s.cancels {
            Cancels::Asked => {}
            Cancels::AfterReads(n) => {
                s.ending.insert(cid.clone(), n);
            }
            Cancels::Fills(price) => {
                let left = Book::left(o);
                if let Err(w) = book.fill(i, left, price) {
                    return refuse(500, "INTERNAL_ERROR", &w);
                }
            }
        }
        s.cancel_asked.push(cid.clone());
        answer(200, json!({"client_order_id": cid, "order_id": id}))
    }

    fn unsigned(s: &mut State, req: &Req, h: &Headers) -> Option<Result<Resp, Fail>> {
        if SIGNING.iter().any(|n| h.get(n).is_none())
            || h.get("x-signature-algorithm") != Some(crate::sign::ALGORITHM)
        {
            return Some(refuse(401, "UNAUTHORIZED", "a signing header is missing"));
        }
        let nonce = h.get("x-signature-nonce").unwrap_or("").to_string();
        if !s.nonces.insert(nonce) {
            return Some(refuse(401, "UNAUTHORIZED", "nonce already used"));
        }
        if let Some(secret) = &s.secret
            && !crate::signed_with(req, h, secret)
        {
            return Some(refuse(401, "INVALID_SIGNATURE", "signature does not match"));
        }
        None
    }
}

impl Fake {
    fn now_ms(s: &State) -> i64 {
        s.now_ms
            .as_ref()
            .map(|f| f())
            .unwrap_or_else(|| chrono::Utc::now().timestamp_millis())
    }

    fn token_good(s: &State, h: &Headers) -> bool {
        let now = Self::now_ms(s);
        s.token.as_ref().is_some_and(|t| {
            t.1 == "NORMAL" && Some(t.0.as_str()) == h.get("x-access-token") && t.2 > now
        })
    }

    /// One more read of an order whose cancel was asked: over once its reads are used up.
    fn end_cancel(s: &mut State, account: &str, cid: &str) {
        let Some(n) = s.ending.get_mut(cid) else {
            return;
        };
        if *n > 0 {
            *n -= 1;
            return;
        }
        s.ending.remove(cid);
        let orders = s.books.get_mut(account).map(|b| &mut b.orders);
        let o = orders.and_then(|l| l.iter_mut().find(|o| o["client_order_id"] == cid));
        if let Some(o) = o.filter(|o| OPEN.contains(&o["status"].as_str().unwrap_or(""))) {
            o["status"] = json!("CANCELLED");
        }
    }

    fn live_read(s: &mut State, req: &Req, h: &Headers) -> Result<Resp, Fail> {
        let token_json =
            |t: &(String, String, i64)| json!({"token": t.0, "status": t.1, "expires_at": t.2});
        match req.call {
            Call::TokenCreate => {
                let end = Self::now_ms(s) + 15 * 86_400_000;
                let t = (FAKE_TOKEN.to_string(), "PENDING".to_string(), end);
                let a = token_json(&t);
                s.token = Some(t);
                return answer(200, a);
            }
            Call::TokenCheck => {
                let asked: Value = serde_json::from_str(req.body.as_deref().unwrap_or("{}"))
                    .unwrap_or(Value::Null);
                return match &s.token {
                    Some(t) if asked["token"] == t.0.as_str() => answer(200, token_json(t)),
                    _ => answer(
                        200,
                        json!({"token": asked["token"], "status": "INVALID", "expires_at": 0}),
                    ),
                };
            }
            _ => {}
        }
        if !Self::token_good(s, h) {
            return refuse(401, "UNAUTHORIZED", "access token not valid");
        }
        let q = |name: &str| {
            req.query
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let snap = |sym: &str, p: &(f64, f64, f64, i64)| {
            json!({"symbol": sym, "price": num(p.0), "bid": num(p.1), "ask": num(p.2),
                   "last_trade_time": s.traded.get(sym).unwrap_or(&p.3), "quote_time": p.3,
                   "pre_close": num(p.0)})
        };
        match req.call {
            Call::StockSnapshots | Call::CryptoSnapshots | Call::FuturesSnapshots => {
                if req.call == Call::StockSnapshots
                    && s.deny_overnight
                    && q("overnight_required") == "true"
                {
                    return refuse(
                        403,
                        "MARKET_DATA_NOT_SUBSCRIBED",
                        "Insufficient permission, please subscribe to NIGHT TRADING STOCK QUOTES. Manage your subscriptions here: https://www.webullapp.com/center/mall?targetTab=2",
                    );
                }
                let list: Vec<Value> = q("symbols")
                    .split(',')
                    .filter_map(|sym| s.quotes.get(sym).map(|p| snap(sym, p)))
                    .collect();
                answer(200, json!(list))
            }
            Call::StockBars | Call::CryptoBars | Call::FuturesBars => {
                let sym = if req.call == Call::StockBars {
                    let b: Value = serde_json::from_str(req.body.as_deref().unwrap_or("{}"))
                        .unwrap_or(Value::Null);
                    if s.deny_overnight
                        && b["trading_sessions"]
                            .as_str()
                            .is_some_and(|ts| ts.split(',').any(|part| part == "OVN"))
                    {
                        return refuse(
                            403,
                            "MARKET_DATA_NOT_SUBSCRIBED",
                            "Insufficient permission, please subscribe to NIGHT TRADING STOCK QUOTES. Manage your subscriptions here: https://www.webullapp.com/center/mall?targetTab=2",
                        );
                    }
                    b["symbols"][0].as_str().unwrap_or("").to_string()
                } else {
                    q("symbols")
                };
                let bars: Vec<Value> = (0..3)
                    .map(|i| {
                        let mut b = json!({"time": 1_765_000_000_000_i64 + i * 60_000, "open": "10",
                               "high": "11", "low": "9", "close": num(10.0 + i as f64)});
                        if i < 2 {
                            b["volume"] = json!("100");
                        }
                        b
                    })
                    .collect();
                answer(
                    200,
                    json!({"result": [{"symbol": sym, "instrument_id": "1", "result": bars}]}),
                )
            }
            Call::GainersLosers => answer(
                200,
                json!([{"symbol": "NVDA", "name": "NVIDIA", "price": "140", "change_ratio": "0.05", "volume": "1000"}]),
            ),
            Call::Watchlists => answer(
                200,
                json!(
                    s.lists
                        .iter()
                        .map(|(id, name, _)| json!({"watchlist_id": id, "name": name}))
                        .collect::<Vec<_>>()
                ),
            ),
            Call::WatchlistCreate | Call::WatchlistAdd | Call::WatchlistDelete => {
                let b: Value = serde_json::from_str(req.body.as_deref().unwrap_or("{}"))
                    .unwrap_or(Value::Null);
                let id = b["watchlist_id"].as_str().unwrap_or("").to_string();
                match req.call {
                    Call::WatchlistCreate => {
                        if s.lists.len() >= 20 {
                            return refuse(417, "WATCHLIST_LIMIT", "at most 20 watchlists");
                        }
                        s.next_id += 1;
                        let id = format!("wl{}", s.next_id);
                        let name = b["name"].as_str().unwrap_or("").to_string();
                        s.lists.push((id.clone(), name, vec![]));
                        answer(200, json!({"watchlist_id": id}))
                    }
                    Call::WatchlistAdd => {
                        let Some(l) = s.lists.iter_mut().find(|l| l.0 == id) else {
                            return refuse(417, "WATCHLIST_NOT_FOUND", "no such watchlist");
                        };
                        for i in b["instruments"].as_array().into_iter().flatten() {
                            let sym = i["symbol"].as_str().unwrap_or("").to_string();
                            if !l.2.contains(&sym) {
                                l.2.push(sym);
                            }
                        }
                        answer(200, json!(true))
                    }
                    _ => {
                        s.lists.retain(|l| l.0 != id);
                        answer(200, json!(true))
                    }
                }
            }
            Call::StockTicks => answer(
                200,
                json!([{"time": 1_765_000_000_000_i64, "price": "10", "volume": "1", "side": "B", "trading_session": "RTH"}]),
            ),
            _ => answer(
                200,
                json!({"quote_time": 1, "bids": [{"price": "9.9", "size": "1"}], "asks": [{"price": "10.1", "size": "1"}]}),
            ),
        }
    }
}

impl Transport for Fake {
    fn call(&self, req: &Req, headers: &Headers) -> Result<Resp, Fail> {
        self.sent.lock().unwrap().push(Sent {
            method: req.method().into(),
            url: req.url(),
            body: req.body.clone(),
        });
        let mut s = self.state.lock().unwrap();
        if let Some(w) = s.lost.get(&req.call) {
            return Err(Fail::Lost(w.clone()));
        }
        if s.busy.contains(&req.call) {
            return refuse(429, "TOO_MANY_REQUESTS", "rate limit exceeded");
        }
        if let Some(r) = Self::unsigned(&mut s, req, headers) {
            return r;
        }
        let q = |name: &str| {
            req.query
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        if req.call.is_token() || req.call.is_data() {
            return Self::live_read(&mut s, req, headers);
        }
        if s.token_to_trade && !Self::token_good(&s, headers) {
            return refuse(401, "UNAUTHORIZED", "access token not valid");
        }
        match req.call {
            Call::Accounts => return answer(200, Self::accounts(&s)),
            Call::Place => return Self::place(&mut s, req.body.as_deref()),
            Call::Cancel => return Self::cancel(&mut s, req.body.as_deref()),
            Call::CryptoCoins => {
                let data: Vec<Value> = q("symbols")
                    .split(',')
                    .filter_map(|sym| s.coins.get(sym).cloned())
                    .collect();
                return answer(200, json!({"data": data}));
            }
            _ => {}
        }
        let account = q("account_id");
        if !matches!(req.call, Call::Balance | Call::Positions | Call::OpenOrders) {
            Self::end_cancel(&mut s, &account, &q("client_order_id"));
        }
        let Some(b) = s.books.get(&account) else {
            return refuse(400, "ACCOUNT_NOT_FOUND", "account not found");
        };
        match req.call {
            Call::Balance => answer(200, Self::balance(&account, b)),
            Call::Positions => {
                let now = || Self::positions(b, &s.last);
                answer(200, b.behind.clone().unwrap_or_else(now))
            }
            Call::OpenOrders => answer(
                200,
                Self::open_orders(
                    b,
                    q("page_size").parse().unwrap_or(10),
                    &q("last_client_order_id"),
                ),
            ),
            _ => {
                let cid = q("client_order_id");
                match b
                    .orders
                    .iter()
                    .find(|o| o["client_order_id"] == cid.as_str())
                {
                    Some(o) => answer(200, o.clone()),
                    None => refuse(417, "OPENAPI_PARAM_ERR", "Order not present."),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::calls::{Cancel, Placed};
    use crate::shapes::{Asset, Side, Status};
    use crate::spec::{Draft, OrderSpec, OrderType};
    use crate::testing::{SECRET, keys};
    use crate::{Client, Keys};

    fn client() -> (Client, Arc<Fake>) {
        let f = Arc::new(Fake::sandbox());
        f.check_signatures(SECRET);
        (Client::with(keys(), f.clone()), f)
    }

    fn spec(cid: &str, side: Side, qty: &str, limit: Option<&str>) -> OrderSpec {
        OrderSpec::new(&Draft {
            symbol: "SPY",
            side,
            order_type: if limit.is_some() {
                OrderType::Limit
            } else {
                OrderType::Market
            },
            quantity: qty,
            limit_price: limit,
            ref_price: Some("600"),
            client_order_id: cid,
            session: crate::spec::TradingSession::Core,
        })
        .unwrap()
    }

    fn accepted(p: Placed) -> String {
        match p {
            Placed::Accepted {
                client_order_id, ..
            } => client_order_id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_request_of_every_call_goes_to_the_sandbox_host_signed() {
        let (c, f) = client();
        f.hold(CASH_ACCOUNT, "SPY", 1.0, 600.0);
        c.accounts().unwrap();
        c.balance(CASH_ACCOUNT).unwrap();
        c.positions(CASH_ACCOUNT).unwrap();
        c.open_orders(CASH_ACCOUNT, 10).unwrap();
        accepted(c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None)));
        c.order(CASH_ACCOUNT, "me-1").unwrap().unwrap();
        assert_eq!(c.cancel(CASH_ACCOUNT, "me-1"), Cancel::Asked);
        let sent = f.sent.lock().unwrap();
        assert_eq!(sent.len(), 7);
        let sandbox = "https://api.sandbox.webull.com/trading/";
        for s in sent.iter() {
            assert!(s.url.starts_with(sandbox), "{}", s.url);
            let shown = format!("{s:?}");
            assert!(!shown.contains(crate::testing::KEY) && !shown.contains(SECRET));
        }
        let methods: Vec<&str> = sent.iter().map(|s| s.method.as_str()).collect();
        assert_eq!(methods, ["GET", "GET", "GET", "GET", "POST", "GET", "POST"]);
    }

    #[test]
    fn a_wrong_secret_is_answered_401_and_named_plainly() {
        let f = Arc::new(Fake::sandbox());
        f.check_signatures("another-secret");
        let c = Client::with(keys(), f.clone());
        let e = c.accounts().unwrap_err();
        assert_eq!(
            e,
            "Webull answered 401: INVALID_SIGNATURE: signature does not match"
        );
    }

    #[test]
    fn the_accounts_come_by_type_and_balances_move_with_fills() {
        let (c, f) = client();
        let a = c.accounts().unwrap();
        let types: Vec<&str> = a.iter().map(|a| a.account_type.as_str()).collect();
        assert_eq!(types, ["CASH", "MARGIN"]);
        assert_eq!(a[0].account_id, CASH_ACCOUNT);
        assert_eq!(a[0].number.as_deref(), Some("…001"));
        let b = c.balance(MARGIN_ACCOUNT).unwrap();
        assert_eq!(b.buying_power.as_deref(), Some("200000"));

        let cid = accepted(c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "10", Some("100"))));
        assert_eq!(c.open_orders(CASH_ACCOUNT, 10).unwrap().len(), 1);
        f.fill(&cid, 4.0, 100.0).unwrap();
        let o = c.order(CASH_ACCOUNT, &cid).unwrap().unwrap();
        assert_eq!(
            (o.status, o.filled_quantity.as_str()),
            (Status::PartialFilled, "4")
        );
        f.fill(&cid, 6.0, 110.0).unwrap();
        let o = c.order(CASH_ACCOUNT, &cid).unwrap().unwrap();
        assert_eq!(o.status, Status::Filled);
        assert_eq!(o.filled_price.as_deref(), Some("106"));
        assert!(f.fill(&cid, 1.0, 1.0).is_err());
        assert!(c.open_orders(CASH_ACCOUNT, 10).unwrap().is_empty());
        let p = c.positions(CASH_ACCOUNT).unwrap();
        assert_eq!(
            (p[0].quantity.as_str(), p[0].cost_price.as_deref()),
            ("10", Some("106"))
        );
        assert_eq!(
            c.balance(CASH_ACCOUNT).unwrap().cash.as_deref(),
            Some("98940")
        );

        let s = accepted(c.place(CASH_ACCOUNT, &spec("me-2", Side::Sell, "0.5", None)));
        f.fill(&s, 0.5, 120.0).unwrap();
        assert_eq!(c.positions(CASH_ACCOUNT).unwrap()[0].quantity, "9.5");
        assert_eq!(
            c.balance(CASH_ACCOUNT).unwrap().cash.as_deref(),
            Some("99000")
        );
        assert!(c.positions(MARGIN_ACCOUNT).unwrap().is_empty());
    }

    #[test]
    fn an_accepted_order_can_fail_later_and_a_cancel_is_only_asked() {
        let (c, f) = client();
        let a = accepted(c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None)));
        let b = accepted(c.place(CASH_ACCOUNT, &spec("me-2", Side::Buy, "1", None)));
        f.move_to(&a, "FAILED").unwrap();
        let o = c.order(CASH_ACCOUNT, &a).unwrap().unwrap();
        assert_eq!(o.status, Status::Failed);
        assert!(o.status.ended());
        assert!(matches!(
            c.cancel(CASH_ACCOUNT, &a),
            Cancel::Refused { status: 400, .. }
        ));
        assert_eq!(c.cancel(CASH_ACCOUNT, &b), Cancel::Asked);
        assert!(f.cancel_asked(&b));
        assert_eq!(
            c.order(CASH_ACCOUNT, &b).unwrap().unwrap().status,
            Status::Submitted
        );
        f.move_to(&b, "CANCELLED").unwrap();
        assert_eq!(
            c.order(CASH_ACCOUNT, &b).unwrap().unwrap().status,
            Status::Cancelled
        );
        f.move_to(&b, "PENDING_REVIEW").unwrap();
        assert_eq!(
            c.order(CASH_ACCOUNT, &b).unwrap().unwrap().status,
            Status::Other("PENDING_REVIEW".into())
        );
        assert!(matches!(
            c.cancel(CASH_ACCOUNT, "me-9"),
            Cancel::Refused { status: 400, .. }
        ));
    }

    #[test]
    fn shares_in_an_open_sale_cannot_be_sold_twice() {
        let (c, f) = client();
        f.hold(CASH_ACCOUNT, "SPY", 10.0, 600.0);
        let sell = |cid: &str, qty: &str| {
            let p = c.place(CASH_ACCOUNT, &spec(cid, Side::Sell, qty, Some("610")));
            matches!(p, Placed::Accepted { .. })
        };
        assert!(sell("s-1", "6"));
        assert!(!sell("s-2", "5"));
        f.fill("s-1", 2.0, 610.0).unwrap();
        assert!(!sell("s-3", "5"));
        f.move_to("s-1", "CANCELLED").unwrap();
        assert!(sell("s-4", "8"));
    }

    #[test]
    fn an_asked_cancel_can_come_late_or_lose_to_a_fill() {
        let (c, f) = client();
        let state = |cid: &str| c.order(CASH_ACCOUNT, cid).unwrap().unwrap().status;
        let buy = |cid: &str| {
            accepted(c.place(CASH_ACCOUNT, &spec(cid, Side::Buy, "2", Some("600"))));
            assert_eq!(c.cancel(CASH_ACCOUNT, cid), Cancel::Asked);
        };
        f.cancels(Cancels::AfterReads(1));
        buy("b-1");
        assert_eq!(state("b-1"), Status::Submitted);
        assert_eq!(state("b-1"), Status::Cancelled);
        f.cancels(Cancels::Fills(599.0));
        buy("b-2");
        assert_eq!(state("b-2"), Status::Filled);
        assert_eq!(c.positions(CASH_ACCOUNT).unwrap()[0].quantity, "2");
    }

    #[test]
    fn an_option_is_listed_beside_its_stock() {
        let (c, f) = client();
        f.hold(CASH_ACCOUNT, "SPY", 3.0, 600.0);
        f.hold_option(CASH_ACCOUNT, "SPY", 5.0, 2.0);
        let p = c.positions(CASH_ACCOUNT).unwrap();
        let stock: Vec<&str> = p
            .iter()
            .filter(|p| p.asset == Asset::Stock)
            .map(|p| p.quantity.as_str())
            .collect();
        assert_eq!((p.len(), stock), (2, vec!["3"]));
    }

    #[test]
    fn a_refused_order_keeps_nothing() {
        let (c, f) = client();
        f.next_place(NextPlace::Refuse(417, "symbol is not tradable".into()));
        assert_eq!(
            c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None)),
            Placed::Refused {
                status: 417,
                words: "ORDER_REFUSED: symbol is not tradable".into()
            }
        );
        let short = c.place(CASH_ACCOUNT, &spec("me-2", Side::Sell, "1", None));
        assert!(
            matches!(&short, Placed::Refused { words, .. } if words.contains("INSUFFICIENT_POSITION")),
            "{short:?}"
        );
        f.set_cash(CASH_ACCOUNT, 10.0);
        assert!(matches!(
            c.place(CASH_ACCOUNT, &spec("me-3", Side::Buy, "1", Some("50"))),
            Placed::Refused { status: 400, .. }
        ));
        assert!(matches!(
            c.place("SBXNONE0009", &spec("me-4", Side::Buy, "1", None)),
            Placed::Refused { status: 400, .. }
        ));
        assert_eq!(f.orders_kept(), 0);
        assert!(
            c.balance("SBXNONE0009")
                .unwrap_err()
                .contains("ACCOUNT_NOT_FOUND")
        );
    }

    #[test]
    fn a_429_refuses_a_place_never_sent_again_and_a_read_is_busy() {
        let (c, f) = client();
        f.busy(Call::Place);
        let p = c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None));
        assert!(matches!(p, Placed::Refused { status: 429, .. }), "{p:?}");
        assert!(matches!(
            c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None)),
            Placed::NotSent(_)
        ));
        assert_eq!(f.count("POST"), 1);
        assert_eq!(f.orders_kept(), 0);
        f.busy(Call::Balance);
        assert_eq!(
            c.balance(CASH_ACCOUNT).unwrap_err(),
            "Webull is busy, try again"
        );
        f.answer_again(Call::Balance);
        assert!(c.balance(CASH_ACCOUNT).is_ok());
        assert_eq!(c.order(CASH_ACCOUNT, "me-1").unwrap(), None);
    }

    #[test]
    fn an_answer_lost_after_the_order_was_kept_is_found_by_its_client_order_id() {
        let (c, f) = client();
        f.next_place(NextPlace::KeptButLost(
            "the connection to Webull broke or timed out".into(),
        ));
        let p = c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None));
        assert!(matches!(p, Placed::Unclear { .. }), "{p:?}");
        assert!(matches!(
            c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None)),
            Placed::NotSent(_)
        ));
        assert_eq!(f.count("POST"), 1);
        let o = c.order(CASH_ACCOUNT, "me-1").unwrap().unwrap();
        assert_eq!(
            o.order_id,
            f.order("me-1").unwrap()["order_id"]
                .as_str()
                .map(String::from)
        );
    }

    #[test]
    fn an_answer_lost_before_the_order_was_kept_finds_nothing() {
        let (c, f) = client();
        f.next_place(NextPlace::LostBeforeKept("timed out".into()));
        assert!(matches!(
            c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None)),
            Placed::Unclear { .. }
        ));
        assert_eq!(c.order(CASH_ACCOUNT, "me-1").unwrap(), None);
        assert_eq!(f.count("POST"), 1);
        assert_eq!(f.orders_kept(), 0);
    }

    #[test]
    fn open_orders_paginates_across_has_next_and_refuses_past_the_page_cap() {
        let (c, f) = client();
        f.hold(CASH_ACCOUNT, "SPY", 10.0, 500.0);
        let old = spec("old-sell", Side::Sell, "6", Some("600"));
        accepted(c.place(CASH_ACCOUNT, &old));
        for i in 0..4 {
            let cid = format!("buy-{i}");
            let b = spec(&cid, Side::Buy, "1", Some("10"));
            accepted(c.place(CASH_ACCOUNT, &b));
        }
        let all = c.open_orders(CASH_ACCOUNT, 2).unwrap();
        assert_eq!(all.len(), 5);
        assert_eq!(all.last().unwrap().client_order_id, "old-sell");

        for i in 4..11 {
            let cid = format!("buy-{i}");
            let b = spec(&cid, Side::Buy, "1", Some("10"));
            accepted(c.place(CASH_ACCOUNT, &b));
        }
        let err = c.open_orders(CASH_ACCOUNT, 1).unwrap_err();
        assert!(err.contains("more than 10 pages"), "{err}");
    }

    #[test]
    fn a_server_error_or_garbled_answer_after_keeping_is_unclear() {
        let (c, f) = client();
        f.next_place(NextPlace::KeptThen(500));
        f.next_place(NextPlace::KeptThenGarbled);
        for cid in ["me-1", "me-2"] {
            let p = c.place(CASH_ACCOUNT, &spec(cid, Side::Buy, "1", None));
            assert!(matches!(p, Placed::Unclear { .. }), "{p:?}");
            assert!(c.order(CASH_ACCOUNT, cid).unwrap().is_some());
        }
        assert_eq!(f.orders_kept(), 2);
    }

    #[test]
    fn a_409_after_keeping_is_unclear_never_refused_and_is_found_by_its_client_order_id() {
        let (c, f) = client();
        f.next_place(NextPlace::KeptThen(409));
        let p = c.place(CASH_ACCOUNT, &spec("me-1", Side::Buy, "1", None));
        assert!(matches!(p, Placed::Unclear { .. }), "{p:?}");
        assert!(c.order(CASH_ACCOUNT, "me-1").unwrap().is_some());
        f.next_place(NextPlace::Refuse(400, "bad".into()));
        let p = c.place(CASH_ACCOUNT, &spec("me-2", Side::Buy, "1", None));
        assert!(matches!(p, Placed::Refused { status: 400, .. }), "{p:?}");
    }

    #[test]
    fn reads_can_be_lost_and_found_again() {
        let (c, f) = client();
        f.lose(Call::Accounts, "timed out");
        assert_eq!(
            c.accounts().unwrap_err(),
            "no answer from Webull: timed out"
        );
        f.answer_again(Call::Accounts);
        assert!(c.accounts().is_ok());
    }

    #[test]
    fn the_stand_in_refuses_a_repeated_id_a_reused_nonce_and_a_missing_header() {
        let f = Fake::sandbox();
        let c = Client::with(keys(), Arc::new(Fake::sandbox()));
        let req = Req {
            mode: crate::Mode::Paper,
            call: Call::Place,
            query: vec![],
            body: Some(spec("me-1", Side::Buy, "1", None).body(CASH_ACCOUNT)),
        };
        assert_eq!(f.call(&req, &c.headers(&req)).unwrap().status, 200);
        let again = f.call(&req, &c.headers(&req)).unwrap();
        assert!(again.body.contains("DUPLICATE_CLIENT_ORDER_ID"));
        assert_eq!(f.orders_kept(), 1);
        let get = Req {
            mode: crate::Mode::Paper,
            call: Call::Accounts,
            query: vec![],
            body: None,
        };
        let h = c.headers(&get);
        assert_eq!(f.call(&get, &h).unwrap().status, 200);
        assert_eq!(f.call(&get, &h).unwrap().status, 401);
        let bare = Headers(vec![]);
        assert_eq!(f.call(&get, &bare).unwrap().status, 401);
        let k = Keys::new("k", "s").unwrap();
        assert_eq!(format!("{k:?}"), "Keys([hidden])");
    }

    const CRYPTO: &str = "SBXACRYPTO1";

    fn btc_coin(c: &Client) -> crate::shapes::Coin {
        c.crypto_coins(&["BTCUSD"]).unwrap().remove(0)
    }

    fn crypto_spec(
        coin: &crate::shapes::Coin,
        cid: &str,
        side: Side,
        qty: &str,
        limit: Option<&str>,
    ) -> crate::spec::CryptoSpec {
        crate::spec::CryptoSpec::new(&crate::spec::CryptoDraft {
            coin,
            side,
            order_type: if limit.is_some() {
                OrderType::Limit
            } else {
                OrderType::Market
            },
            quantity: qty,
            limit_price: limit,
            ref_price: Some("80000"),
            client_order_id: cid,
        })
        .unwrap()
    }

    fn post(c: &Client, body: String) -> (u16, String) {
        let r = c.send(Call::Place, &[], Some(body)).unwrap();
        (r.status, r.body)
    }

    fn crypto_world() -> (Client, Arc<Fake>) {
        let (c, f) = client();
        f.add_crypto_account(CRYPTO, 1000.0);
        f.coin("BTCUSD", "OC", "0.01", "2");
        f.quote("BTCUSD", 80000.0, 79990.0, 80010.0, 1);
        (c, f)
    }

    #[test]
    fn the_crypto_account_lists_as_class_crypto_and_its_positions_read_crypto() {
        let (c, f) = crypto_world();
        let a = c.accounts().unwrap();
        let mine = a.iter().find(|a| a.account_id == CRYPTO).unwrap();
        assert_eq!(mine.account_type, "CASH");
        assert!(mine.is_crypto());
        assert_eq!(a[0].account_id, CRYPTO, "it sorts first");
        assert!(
            a.iter()
                .filter(|a| a.account_id != CRYPTO)
                .all(|a| !a.is_crypto())
        );
        f.hold(CRYPTO, "BTCUSD", 0.001, 80000.0);
        f.hold(CASH_ACCOUNT, "SPY", 1.0, 600.0);
        assert!(c.positions(CRYPTO).unwrap()[0].asset.is_crypto());
        assert_eq!(
            c.positions(CASH_ACCOUNT).unwrap()[0].asset,
            crate::shapes::Asset::Stock
        );
        f.add_account_of_class("SBXMARG3", "MARGIN", "INDIVIDUAL_MARGIN", 5.0);
        let a = c.accounts().unwrap();
        let m = a.iter().find(|a| a.account_id == "SBXMARG3").unwrap();
        assert_eq!(m.account_class.as_deref(), Some("INDIVIDUAL_MARGIN"));
    }

    #[test]
    fn coin_details_come_from_the_coin_list_call_and_bad_symbols_are_not_asked() {
        let (c, f) = crypto_world();
        f.coin("DOGEUSD", "CO", "0.00001", "2");
        let l = c.crypto_coins(&["BTCUSD", "DOGEUSD", "NONEUSD"]).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[1].status, crate::shapes::CoinStatus::LiquidateOnly);
        let last = f.sent.lock().unwrap().last().unwrap().clone();
        assert_eq!(
            last.url,
            "https://api.sandbox.webull.com/trading/instruments/crypto/profiles/list?symbols=BTCUSD,DOGEUSD,NONEUSD&category=US_CRYPTO"
        );
        assert_eq!(last.method, "GET");
        let n = f.sent.lock().unwrap().len();
        let many: Vec<&str> = vec!["BTCUSD"; 101];
        for bad in [vec![], vec!["BTC/USD"], vec!["AAPL"], vec!["btcusd"], many] {
            assert!(c.crypto_coins(&bad).is_err());
        }
        assert_eq!(f.sent.lock().unwrap().len(), n);
    }

    #[test]
    fn a_crypto_body_is_taken_only_by_the_crypto_account_and_a_stock_body_never_there() {
        let (c, f) = crypto_world();
        let coin = btc_coin(&c);
        let s = crypto_spec(&coin, "me-c1", Side::Buy, "0.001", Some("80000"));
        let (code, words) = post(&c, s.body(CASH_ACCOUNT));
        assert_eq!(code, 400, "{words}");
        assert!(words.contains("ACCOUNT_INSTRUMENT_MISMATCH"), "{words}");
        let st = spec("me-s1", Side::Buy, "1", Some("10"));
        assert_eq!(
            c.place(CRYPTO, &st),
            Placed::Refused {
                status: 400,
                words: "ACCOUNT_INSTRUMENT_MISMATCH: this account does not trade this instrument"
                    .into()
            }
        );
        assert_eq!(f.orders_kept(), 0);
        let (code, words) = post(&c, s.body(CRYPTO));
        assert_eq!(code, 200, "{words}");
        let o = c.order(CRYPTO, "me-c1").unwrap().unwrap();
        assert!(o.asset.is_crypto());
        assert_eq!(o.time_in_force.as_deref(), Some("DAY"));
        assert_eq!(o.status, Status::Submitted);
    }

    #[test]
    fn a_crypto_market_order_is_ioc_and_ends_with_what_filled() {
        let (c, f) = crypto_world();
        let coin = btc_coin(&c);
        f.ioc_fills_at_most("BTCUSD", 0.0004);
        let s = crypto_spec(&coin, "me-c2", Side::Buy, "0.001", None);
        assert_eq!(post(&c, s.body(CRYPTO)).0, 200);
        let o = c.order(CRYPTO, "me-c2").unwrap().unwrap();
        assert_eq!(o.status, Status::Cancelled);
        assert_eq!(o.filled_quantity, "0.0004");
        assert_eq!(o.time_in_force.as_deref(), Some("IOC"));
        assert_eq!(c.positions(CRYPTO).unwrap()[0].quantity, "0.0004");
        assert!(c.open_orders(CRYPTO, 10).unwrap().is_empty());
        let mut b: Value = serde_json::from_str(
            &crypto_spec(&coin, "me-c3", Side::Buy, "0.001", None).body(CRYPTO),
        )
        .unwrap();
        b["new_orders"][0]["time_in_force"] = json!("DAY");
        assert_eq!(post(&c, b.to_string()).0, 400);
        b["new_orders"][0]["time_in_force"] = json!("IOC");
        b["new_orders"][0]["support_trading_session"] = json!("ALL");
        assert_eq!(post(&c, b.to_string()).0, 400);
    }

    #[test]
    fn the_fake_holds_webull_s_two_dollar_floors_and_refused_coins() {
        let (c, f) = crypto_world();
        let coin = btc_coin(&c);
        let mut b: Value = serde_json::from_str(
            &crypto_spec(&coin, "me-c4", Side::Buy, "0.001", Some("80000")).body(CRYPTO),
        )
        .unwrap();
        b["new_orders"][0]["quantity"] = json!("0.00002");
        let (code, words) = post(&c, b.to_string());
        assert_eq!(code, 400);
        assert!(words.contains("$2.00"), "{words}");
        b["new_orders"][0]["quantity"] = json!("0.000000001");
        assert_eq!(post(&c, b.to_string()).0, 400);
        b["new_orders"][0]["quantity"] = json!("0.001");
        b["new_orders"][0]["symbol"] = json!("NONEUSD");
        let (_, words) = post(&c, b.to_string());
        assert!(words.contains("INSTRUMENT_NOT_SUPPORTED"), "{words}");
        f.hold(CRYPTO, "BTCUSD", 0.001, 80000.0);
        let sale = crypto_spec(&coin, "me-c5", Side::Sell, "0.00099", None);
        let (_, words) = post(&c, sale.body(CRYPTO));
        assert!(words.contains("POSITION_BELOW_MINIMUM"), "{words}");
        let all = crypto_spec(&coin, "me-c6", Side::Sell, "0.001", None);
        assert_eq!(post(&c, all.body(CRYPTO)).0, 200);
        assert!(c.positions(CRYPTO).unwrap().is_empty());
        f.coin("BTCUSD", "NT", "0.01", "2");
        let nt = crypto_spec(&coin, "me-c7", Side::Buy, "0.001", Some("80000"));
        let (_, words) = post(&c, nt.body(CRYPTO));
        assert!(words.contains("INSTRUMENT_NOT_TRADABLE"), "{words}");
    }

    #[test]
    fn the_fake_holds_each_coin_s_own_least_amount_lot_and_bounds() {
        let (c, f) = crypto_world();
        let coin = btc_coin(&c);
        let body = |q: &str| {
            let mut b: Value = serde_json::from_str(
                &crypto_spec(&coin, "me-c8", Side::Buy, "0.001", Some("80000")).body(CRYPTO),
            )
            .unwrap();
            b["new_orders"][0]["quantity"] = json!(q);
            b["new_orders"][0]["client_order_id"] = json!(format!("me-q{}", q.replace('.', "")));
            b.to_string()
        };
        f.coin("BTCUSD", "OC", "0.01", "100");
        let (code, words) = post(&c, body("0.001"));
        assert_eq!(code, 400, "$80 under the coin's own $100");
        assert!(words.contains("$100.00"), "{words}");
        f.coin("BTCUSD", "OC", "0.01", "2");
        f.coin_sizes("BTCUSD", "0.001", "0.002", "0.005", "300");
        for (q, why) in [
            ("0.0025", "off the lot"),
            ("0.001", "under the least"),
            ("0.006", "over the most"),
            ("0.004", "$320 over the most amount"),
        ] {
            assert_eq!(post(&c, body(q)).0, 400, "{why}");
        }
        assert_eq!(f.orders_kept(), 0);
        assert_eq!(post(&c, body("0.003")).0, 200);
    }
}
