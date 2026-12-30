use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use alerts::Messenger;
use axum::Json;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use engine::exits::SaleOrder;
use engine::sessions::Session;
use engine::{OrderPort, calendar, sessions};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{ApiError, App, Inner};

pub const HOLD_FOR: chrono::Duration = chrono::Duration::minutes(10);
pub const ARM_FOR: chrono::Duration = chrono::Duration::seconds(60);
/// A paper order over this many dollars is noted at Preview; nothing refuses it.
pub const PAPER_NOTE_DOLLARS: i64 = 5_000;
const UNCLEAR_FOR: chrono::Duration = chrono::Duration::days(1);
const SINGLE_READS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Paper,
    Live,
}

impl Mode {
    pub fn word(self) -> &'static str {
        match self {
            Mode::Paper => "paper",
            Mode::Live => "live",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn word(self) -> &'static str {
        match self {
            Side::Buy => "buy",
            Side::Sell => "sell",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Asset {
    #[default]
    Stock,
    Future,
    Crypto,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instrument {
    pub symbol: String,
    pub asset: Asset,
}

/// A fresh price for an order check: `price` is the reference price text.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quote {
    pub price: String,
    pub ask: Option<f64>,
    pub bid: Option<f64>,
    pub last: Option<f64>,
    pub age_s: Option<i64>,
    pub src: String,
    /// When the price itself was made, in ms: its quote's time, or a trade's for a last.
    pub at_ms: Option<i64>,
}

/// A quote as the averaging-down check reads it: of any age, with when its bid and ask were made
/// and when it last traded, which can be far apart.
#[derive(Debug, Clone, Default)]
pub struct Traded {
    pub last: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub quote_ms: Option<i64>,
    pub trade_ms: Option<i64>,
}

impl Traded {
    pub(crate) fn of(v: &Value, quote_time: &str, trade_time: &str) -> Self {
        Self {
            last: v["last"].as_f64(),
            bid: v["bid"].as_f64(),
            ask: v["ask"].as_f64(),
            quote_ms: v[quote_time].as_i64(),
            trade_ms: v[trade_time].as_i64(),
        }
    }

    /// What the stock trades at now. A last trade can be long past, so it is held inside the bid
    /// and ask of now, or to the one side there is; with neither, only a trade of now counts.
    fn price(&self, fresh: impl Fn(i64) -> bool) -> Option<f64> {
        let ok = |p: Option<f64>| p.filter(|p| p.is_finite() && *p > 0.0);
        let (last, bid, ask) = (ok(self.last), ok(self.bid), ok(self.ask));
        let sane = match (bid, ask) {
            (Some(b), Some(a)) => b <= a,
            (b, a) => b.or(a).is_some(),
        };
        if sane && self.quote_ms.is_some_and(&fresh) {
            // With no trade known, the ask is what the buy pays.
            let p = last.or(ask)?;
            let p = bid.map_or(p, |b| p.max(b));
            return Some(ask.map_or(p, |a| p.min(a)));
        }
        last.filter(|_| self.trade_ms.is_some_and(&fresh))
    }

    /// The newest price there is, of any age, and when it was made: the bid and ask unless the
    /// last trade came after them.
    pub(crate) fn newest(&self) -> Option<(f64, i64)> {
        let ok = |p: Option<f64>| p.filter(|p| p.is_finite() && *p > 0.0);
        let sane = match (ok(self.bid), ok(self.ask)) {
            (Some(b), Some(a)) => b <= a,
            (b, a) => b.or(a).is_some(),
        };
        let by_quote = self
            .quote_ms
            .filter(|_| sane && self.quote_ms >= self.trade_ms);
        let sides = by_quote.and_then(|t| Some((self.price(|_| true)?, t)));
        sides.or_else(|| Some((ok(self.last)?, self.trade_ms?)))
    }
}

/// A quote older than this by its own time is said to be old on the Preview it prices; it refuses
/// nothing.
pub const QUOTE_FRESH_MS: i64 = 15_000;

fn fresh_at(t: i64, now: DateTime<Utc>) -> bool {
    (-5_000..=QUOTE_FRESH_MS).contains(&(now.timestamp_millis() - t))
}

fn quote_fresh(q: &Quote, now: DateTime<Utc>) -> bool {
    q.at_ms.is_some_and(|t| fresh_at(t, now))
}

/// A spread over this, in hundredths of a percent of the middle, is said to be wide on the Preview
/// of a MARKET crypto order that opens or adds; it refuses nothing (the builder's default).
pub const SPREAD_MAX_BP: i128 = 100;

/// A coin's price as text, to the billionth: coins can be priced finer than a cent.
pub fn coin_price_text(px: f64) -> Option<String> {
    if !px.is_finite() || px <= 0.0 || px >= 1_000_000_000.0 {
        return None;
    }
    let u = (px * 1e9).round() as i128;
    (u > 0).then(|| units_text(u))
}

/// The spread line of a MARKET crypto opening, a note at any width. With no price at all: why not.
pub fn spread_check(symbol: &str, q: Option<&Quote>, held: bool) -> Result<String, String> {
    let text = |p: f64| units(&format!("{p:.9}"));
    let Some(q) = q else {
        return Err(format!(
            "No real-time bid and ask for {symbol} ({NO_FRESH_PRICE}). Nothing was {}.",
            if held { "held" } else { "sent" }
        ));
    };
    let (bid, ask) = match (q.bid.and_then(text), q.ask.and_then(text)) {
        (Some(b), Some(a)) if b > 0 && a >= b => (b, a),
        _ => {
            return Ok(format!(
                "Spread not known: no bid and ask that fit for {symbol}"
            ));
        }
    };
    // Compared exactly; shown rounded up, so a spread over the mark never shows as at it.
    let (top, mid2) = ((ask - bid) * 20_000, ask + bid);
    let shown_bp = (top + mid2 - 1) / mid2;
    let wide = if top > SPREAD_MAX_BP * mid2 {
        ": wide, a limit sets your own price"
    } else {
        ""
    };
    Ok(format!(
        "Spread {}.{:02}% (bid ${}, ask ${}){wide}",
        shown_bp / 100,
        shown_bp % 100,
        units_text(bid),
        units_text(ask)
    ))
}

/// What a Preview says of a quote older than QUOTE_FRESH_MS.
fn old_quote_note(q: &Quote, now: DateTime<Utc>) -> Option<String> {
    let s = (now.timestamp_millis() - q.at_ms.filter(|t| !fresh_at(*t, now))?) / 1000;
    let age = match s {
        0..=119 => format!("{s} seconds"),
        120..=7199 => format!("{} minutes", s / 60),
        _ => format!("{} hours", s / 3600),
    };
    Some(format!(
        "This quote is {age} old: the price may have moved since"
    ))
}

/// The client each held Preview of this run read through, so its Send places through the same
/// keys. Kept in this run only: after a restart a Preview has none.
#[derive(Default)]
pub struct Pins(Mutex<Vec<Pin>>, Mutex<Vec<(Mode, String)>>);

/// A held Preview's mode, ref, when it was held, and its client.
type Pin = (Mode, String, DateTime<Utc>, Pinned);

impl Pins {
    fn keep(&self, mode: Mode, preview_ref: &str, now: DateTime<Utc>, p: Pinned) {
        let mut v = self.0.lock().expect("pins");
        // A Preview past its hold has no Send left: its pin goes.
        v.retain(|(_, _, at, _)| now - *at <= HOLD_FOR + ARM_FOR);
        v.push((mode, preview_ref.to_string(), now, p));
    }

    fn get(&self, mode: Mode, preview_ref: &str) -> Option<Pinned> {
        let v = self.0.lock().expect("pins");
        v.iter()
            .find(|(m, r, _, _)| *m == mode && r == preview_ref)
            .map(|(_, _, _, p)| p.clone())
    }

    fn drop_ref(&self, mode: Mode, preview_ref: &str) {
        self.0
            .lock()
            .expect("pins")
            .retain(|(m, r, _, _)| !(*m == mode && r == preview_ref));
    }

    /// A ref this run took to send.
    fn sent(&self, mode: Mode, preview_ref: &str) {
        self.1
            .lock()
            .expect("pins")
            .push((mode, preview_ref.to_string()));
    }

    pub(crate) fn sent_here(&self, mode: Mode, preview_ref: &str) -> bool {
        self.1
            .lock()
            .expect("pins")
            .iter()
            .any(|(m, r)| *m == mode && r == preview_ref)
    }
}

/// Why an account read named no account this ticket can compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unnamed {
    /// The read failed: no answer named any account.
    Unread(String),
    /// An answer named an account that could not be compared.
    Unkeyed(String),
    /// No client could be made (keys taken away): nothing was asked.
    NoClient(String),
}

/// Said with every view: a view of another run of the service starts a new order of snap_us.
pub fn boot() -> &'static str {
    static BOOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BOOT.get_or_init(|| random_hex(8))
}

/// The key kept with a sell begins so, for a broker that binds one: it keeps its account too, apart
/// from an opening's.
pub const EXIT_KEY: &str = "exit:";

pub type QuoteFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Option<Quote>> + Send + 'a>>;

pub type SessionQuoteFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Option<(sessions::QuoteSeen, Traded)>> + Send + 'a>,
>;

pub type TradedFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Option<Traded>> + Send + 'a>>;

#[derive(Debug, Clone, Copy)]
pub struct Caps {
    pub order_types: &'static [&'static str],
    pub sessions: &'static [Session],
    /// Market buys by shares and fractions are priced from a quote.
    pub quoted: bool,
    /// A sale beyond what is held opens a short for this account and mode.
    pub shorts: bool,
    /// None: futures are not offered.
    pub futures: Option<store::FuturesCap>,
    /// A market buy may go in dollars.
    pub dollars: bool,
    /// Decimals a share count may carry; the broker's own spec still decides each order.
    pub places: u32,
    /// Crypto is offered: its own switch (HoldStore::crypto_on), no session, no short.
    pub crypto: bool,
}

/// What the account holds in one symbol and what already works on it, in billionths.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    pub long: i128,
    pub short: i128,
    pub selling: i128,
    /// None: a working buy's size is not known.
    pub buying: Option<i128>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Only reduces or closes a position.
    Exit,
    /// Opens or adds to a position: it meets every guard.
    Opening,
    /// A sale beyond what is free to sell, where no short can be opened.
    Over { held: i128, busy: i128, free: i128 },
}

/// The one test of an exit: a sell of at most the long shares free to sell, or a buy
/// of at most the short shares not already being bought back.
pub fn effect(side: Side, qty: Option<i128>, s: &Standing, shorts: bool) -> Effect {
    match side {
        Side::Sell => {
            let free = s.long - s.selling;
            match qty {
                Some(q) if q > 0 && q <= free => Effect::Exit,
                _ if shorts => Effect::Opening,
                _ => Effect::Over {
                    held: s.long,
                    busy: s.selling,
                    free,
                },
            }
        }
        Side::Buy => match (qty, s.buying) {
            (Some(q), Some(b)) if q > 0 && q <= s.short - b => Effect::Exit,
            _ => Effect::Opening,
        },
    }
}

/// A futures order's contracts and those open after it, checked again inside the take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contracts {
    pub order: i128,
    pub open_after: i128,
}

impl Contracts {
    pub fn over(&self, cap: store::FuturesCap) -> Option<String> {
        let cap = cap.clamped();
        if self.order > i128::from(cap.per_order) * 1_000_000_000 {
            return Some(format!(
                "{} contracts is over the cap of {} per order",
                units_text(self.order),
                cap.per_order
            ));
        }
        if self.open_after > i128::from(cap.open) * 1_000_000_000 {
            return Some(format!(
                "{} contracts open after it is over the cap of {} open",
                units_text(self.open_after),
                cap.open
            ));
        }
        None
    }
}

pub const NO_FRESH_PRICE: &str = "no fresh price: use a limit or try again";
pub const STOPPED: &str = "the program stopped while sending it: read back by its client_order_id; it is never sent again";
const NO_REF: &str = "No Preview has this ref: preview again. Nothing was sent.";
const EXPIRED: &str = "This Preview's 10 minutes are over: preview again. Nothing was sent.";
const SPENT: &str = "This Preview was used once already: nothing is sent again";
const CHANGED_AFTER_CHECKS: &str =
    "The order held is not the one its checks were made on: preview again. Nothing was sent.";
/// The statuses of a ref whose order never went to the broker, and never can once kept so.
const NEVER_WENT: [&str; 3] = ["previewed", "not_sent", "ended"];
const NOT_ARMED: &str = "This live Preview has no real-money confirm, or its minute is over: confirm it first (the second tap), then send within a minute. The Preview is still held.";
const ARM_MISSING: &str = "No live Preview is waiting for this confirm (it ran out, or was used): look at the order, or preview again.";
const NO_REF_HERE: &str =
    "No Preview has this ref here: look at the order on the ticket it was made on.";
/// Preview answer keys only some flows give.
const OWN_KEYS: [&str; 5] = ["mode", "market_closed", "account_id", "live", "cap"];

pub fn trading_off(flow: &Flow, mode: Mode) -> String {
    let (n, up) = (flow.name, flow.name.to_uppercase());
    match mode {
        Mode::Paper => format!(
            "{n} paper trading is off: switch it on on Setup ({up} PAPER TRADING). Nothing was sent."
        ),
        Mode::Live => format!(
            "{n} LIVE trading is off: switch it on on Setup ({up} LIVE TRADING, with your screen password or a key). Nothing was sent."
        ),
    }
}

/// The switch read off inside a Send's checks: no word yet of what becomes of the Preview.
pub fn switched_off(flow: &Flow, mode: Mode) -> String {
    trading_off(flow, mode).replace(" Nothing was sent.", "")
}

pub fn crypto_off(flow: &Flow, mode: Mode) -> String {
    let (n, up) = (flow.name, flow.name.to_uppercase());
    match mode {
        Mode::Paper => format!(
            "{n} crypto paper trading is off: switch it on on Setup ({up} CRYPTO PAPER). Nothing was sent."
        ),
        Mode::Live => format!(
            "{n} crypto LIVE trading is off: switch it on on Setup ({up} CRYPTO LIVE, with your screen password or a key). Nothing was sent."
        ),
    }
}

/// The switches an order of `asset` goes under: the ticket's, and for a coin buy the crypto
/// switch as well. A coin is never shorted, so a coin sale only reduces: the ticket's alone.
fn on_for(store: &dyn HoldStore, mode: Mode, asset: Asset, side: Side) -> bool {
    store.on(mode) && (asset != Asset::Crypto || side == Side::Sell || store.crypto_on(mode))
}

fn off_words(flow: &Flow, store: &dyn HoldStore, mode: Mode, asset: Asset, side: Side) -> String {
    if asset == Asset::Crypto && side == Side::Buy && store.on(mode) {
        crypto_off(flow, mode)
    } else {
        trading_off(flow, mode)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub account: Option<String>,
    pub client_ref: String,
    pub symbol: String,
    pub side: Side,
    pub limit: bool,
    pub qty: Option<String>,
    pub notional: Option<String>,
    pub limit_price: Option<String>,
    pub session: Session,
    pub stop_price: Option<String>,
    pub ref_price: Option<String>,
    pub asset: Asset,
}

impl Order {
    fn read(b: PreviewBody, client_ref: String) -> Result<Self, String> {
        let side = match b.side.as_str() {
            "buy" => Side::Buy,
            "sell" => Side::Sell,
            _ => return Err("the side is buy or sell".into()),
        };
        let asset = match b.asset.as_deref() {
            None | Some("stock") => Asset::Stock,
            Some("future") => Asset::Future,
            Some("crypto") => Asset::Crypto,
            Some(_) => return Err("the asset is stock, future or crypto".into()),
        };
        let limit = match b.order_type.as_str() {
            "limit" => true,
            "market" => false,
            _ => return Err("the type is market or limit".into()),
        };
        let session = Session::parse(b.session.as_deref().unwrap_or("regular"))
            .ok_or("the session is regular, extended or overnight")?;
        Ok(Self {
            account: typed(b.account_id),
            client_ref,
            symbol: b.symbol.trim().to_uppercase(),
            side,
            limit,
            qty: typed(b.qty),
            notional: typed(b.notional),
            limit_price: typed(b.limit_price),
            session,
            stop_price: typed(b.stop_price),
            ref_price: None,
            asset,
        })
    }

    fn whole(&self) -> bool {
        self.notional.is_none()
            && self
                .qty
                .as_deref()
                .and_then(units)
                .is_some_and(|q| q % 1_000_000_000 == 0)
    }

    fn needs_quote(&self) -> bool {
        // A crypto count is a fraction by nature: only a market order is priced from a quote.
        if self.asset == Asset::Crypto {
            return !self.limit;
        }
        self.qty.as_deref().is_some_and(|q| q.contains('.'))
            || (self.side == Side::Buy && !self.limit)
    }

    /// A market order with no quote (Alpaca) falls back to a fresh held price, so a stop above it is refused.
    fn entry(
        &self,
        quote: Option<&Quote>,
        pos: &crate::ticket_guard::PositionGuard,
    ) -> Option<f64> {
        if self.limit {
            self.limit_price.as_deref().and_then(|s| s.parse().ok())
        } else {
            quote
                .and_then(|q| q.ask.or(q.last))
                .or(pos.current_price.filter(|_| pos.fresh))
        }
    }

    pub fn of_row(r: &OrderRow) -> Self {
        r.order.clone()
    }

    pub fn words(&self, flow: &Flow, mode: Mode) -> String {
        let side = if self.side == Side::Buy {
            "BUY"
        } else {
            "SELL"
        };
        let size = match (&self.qty, &self.notional) {
            (Some(q), _) => format!("{q} {}", self.symbol),
            (None, Some(n)) => format!("{} of {}", dollars_words(n), self.symbol),
            _ => self.symbol.clone(),
        };
        let kind = match &self.limit_price {
            Some(p) if self.limit => format!("LIMIT {p}"),
            _ => "MARKET".into(),
        };
        if self.asset == Asset::Crypto {
            let tif = (flow.crypto_tif)(self.limit);
            return format!(
                "{side} {size}, {kind}, {tif} CRYPTO, {}",
                flow.mode_name(mode)
            );
        }
        let hours = match self.session {
            Session::Regular => "",
            Session::Extended => ", EXTENDED HOURS",
            Session::Overnight => ", OVERNIGHT",
        };
        format!(
            "{side} {size}, {kind}, DAY{hours}, {}",
            flow.mode_name(mode)
        )
    }

    fn cost(&self) -> Option<i128> {
        let price = if self.limit {
            &self.limit_price
        } else {
            &self.ref_price
        };
        match (&self.notional, &self.qty, price) {
            (Some(n), _, _) => units(n),
            (None, Some(q), Some(p)) => units(q).zip(units(p)).map(|(q, p)| q * p / 1_000_000_000),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderRow {
    pub id: i64,
    pub preview_ref: String,
    pub order: Order,
    pub status: String,
    pub broker_ref: Option<String>,
    pub state: Option<String>,
    pub filled_qty: Option<String>,
    pub filled_avg_price: Option<String>,
    pub answer: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub read_at: Option<String>,
    pub cancel_asked_at: Option<String>,
}

impl OrderRow {
    pub fn working(&self) -> bool {
        self.status == "sent"
            && self.broker_ref.is_some()
            && !self.state.as_deref().is_some_and(ended)
    }

    /// Sent and not known to have ended: its unfilled part may still work.
    pub fn unresolved(&self) -> bool {
        self.status == "sent" && !self.state.as_deref().is_some_and(ended)
    }

    pub fn unlisted(&self) -> bool {
        if self.status != "sent" || self.state.as_deref().is_some_and(ended) {
            return false;
        }
        self.read_at.is_none() || !self.state.as_deref().is_some_and(listed_open_state)
    }
}

#[derive(Debug, Clone)]
pub struct NewOrder {
    pub preview_ref: String,
    pub order: Order,
    pub created_at: String,
    pub expires_at: String,
    /// The key of the account read at Preview, for a broker that binds one (Broker::bound).
    pub bound: Option<String>,
    /// The quote an opening was priced or sized from: its time in ms and its source.
    pub quote: Option<(i64, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Answer {
    pub status: String,
    pub broker_ref: Option<String>,
    pub state: Option<String>,
    pub filled_qty: Option<String>,
    pub filled_avg_price: Option<String>,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Taken {
    Sending(Box<OrderRow>),
    Off,
    Unknown,
    Expired,
    Spent(String),
    NotArmed,
    OverLimit(i64),
    OverContracts(String),
    /// The ticket guard's most trades a day, counted in the take: its words.
    OverTrades(String),
    /// The stop this Preview showed cannot start as shown: why. Nothing was taken.
    ExitNot(String),
}

#[derive(Debug, Clone, Default)]
pub struct Account {
    pub number: String,
    pub status: String,
    pub cash: String,
    pub buying_power: String,
    pub equity: Option<String>,
    pub last_equity: Option<String>,
    /// Today's result where the broker says it itself; Alpaca's is equity less last_equity.
    pub day_pnl: Option<f64>,
    pub trading_blocked: bool,
    pub account_blocked: bool,
    pub pattern_day_trader: bool,
    pub daytrade_count: Option<i64>,
    pub unsettled_cash: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Position {
    pub symbol: String,
    pub asset: Asset,
    pub qty: String,
    pub long: bool,
    pub avg_price: Option<String>,
    pub market_value: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RemoteOrder {
    pub broker_ref: String,
    pub client_ref: String,
    pub symbol: String,
    pub asset: Asset,
    pub side: Option<Side>,
    pub qty: Option<String>,
    pub filled_qty: String,
    pub filled_avg_price: Option<String>,
    pub state: String,
    pub ended: bool,
}

/// What a stop goes by at a broker that may list an option under its stock's symbol.
#[derive(Debug, Clone, Default)]
pub struct StockRows {
    pub positions: Vec<Position>,
    pub open: Vec<RemoteOrder>,
    /// Symbols with a row that did not say what it is, or how many: their shares are not known.
    pub unsaid: std::collections::BTreeSet<String>,
}

#[derive(Debug, Default)]
pub struct HeldData {
    pub account: Option<Account>,
    pub positions: Vec<Position>,
    pub open: Vec<RemoteOrder>,
    /// None: every stock row in `positions` and `open` is of the stock itself.
    pub stocks: Option<StockRows>,
    pub recent: Vec<RemoteOrder>,
    pub read_at: Option<String>,
    pub guard: crate::ticket_guard::PositionGuard,
    pub costs: BTreeMap<String, f64>,
    /// The account the broker picked for this order, if it picks one.
    pub chosen: Option<String>,
    /// Facts the broker adds to the Preview, shown first.
    pub facts: Vec<String>,
    /// Facts the broker adds to a BUY Preview, shown after the cap line.
    pub after_cap: Vec<String>,
    /// The key of the account read, for a broker that binds one (Broker::bound).
    pub bound: Option<String>,
    /// The same account's key as the screen is shown it (Broker::shown).
    pub shown: Option<String>,
    /// The broker's account list did not read: the order's own account was used.
    pub list_unread: Option<String>,
    /// A crypto order's least step of coins, in billionths, as the broker's coin details give it.
    pub coin_step: Option<i128>,
    /// The broker's details of the coin this read checked (Held::keep_coin).
    coin: Option<Pinned>,
    /// Those details were kept from an earlier read, not read for this one.
    pub coin_cached: bool,
    /// The coin's details are to be read now, not taken from those kept.
    coin_again: bool,
    /// The spec refused what the coin's details decide (a fresh read of them may take it).
    pub details_refused: bool,
    seeded: bool,
    /// A press: something here was read before it (Held::may_use_kept).
    used_kept: bool,
    /// What was refused fits once the account shows the sale just before it.
    waits: bool,
}

/// What a press of a pad key brings to its reads.
#[derive(Debug, Clone, Copy)]
struct Press {
    /// The price now, by which its limit was made.
    price: Option<f64>,
    /// A stop or target goes with it.
    has_exit: bool,
    /// Nothing read before the press may serve.
    all_new: bool,
}

/// The one client a broker made for this read, kept so the Send that follows places
/// through the same keys its checks read.
#[derive(Clone)]
pub struct Pinned(Arc<dyn std::any::Any + Send + Sync>);

impl std::fmt::Debug for Pinned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pinned")
    }
}

/// One position as a broker listed it, its figures in the broker's own words.
pub struct ShelfRow<'a> {
    pub symbol: String,
    pub qty: i128,
    pub avg: Option<&'a str>,
    /// What the whole position is worth.
    pub value: Option<&'a str>,
    /// The price of one share, for a broker that gives no value.
    pub last: Option<&'a str>,
    /// Shares one unit held stands for: none where the broker does not say.
    pub per: Option<f64>,
}

/// Symbol, average cost, current price, and the shares one unit held stands for (none where the
/// broker does not say).
pub type PricedRow = (String, Option<f64>, Option<f64>, Option<f64>);

/// Long positions as a broker last listed them, less its working sells.
#[derive(Debug, Default, Clone)]
pub struct Shelf {
    pub at: Option<DateTime<Utc>>,
    pub positions: Vec<(String, i128)>,
    /// Row for row with `positions`.
    pub prices: Vec<PricedRow>,
    pub open_sells: Vec<(String, i128)>,
}

impl Shelf {
    /// Keeps positions read at `now`.
    pub fn read<'a>(&mut self, now: DateTime<Utc>, rows: impl Iterator<Item = ShelfRow<'a>>) {
        let num = |s: Option<&str>| s.and_then(|s| s.parse::<f64>().ok());
        let ok = |v: f64| v.is_finite() && v > 0.0;
        self.at = Some(now);
        self.positions.clear();
        self.prices.clear();
        for r in rows.filter(|r| r.qty > 0) {
            let cur = num(r.value)
                .map(|v| v / (r.qty as f64 / 1e9) / r.per.unwrap_or(1.0))
                .filter(|v| ok(*v))
                .or(num(r.last).filter(|v| ok(*v) && r.per.is_some()));
            let avg = num(r.avg).filter(|v| ok(*v));
            self.prices.push((r.symbol.clone(), avg, cur, r.per));
            self.positions.push((r.symbol, r.qty));
        }
    }

    pub fn add_sell(&mut self, symbol: &str, left: i128) {
        match self.open_sells.iter_mut().find(|(s, _)| s == symbol) {
            Some((_, n)) => *n += left,
            None => self.open_sells.push((symbol.to_string(), left)),
        }
    }

    pub fn fresh(&self, now: DateTime<Utc>) -> bool {
        self.at
            .is_some_and(|t| now >= t && now - t <= crate::held::LIVE_CURRENT_FOR)
    }

    pub fn free(&self, symbol: &str, q: i128) -> i128 {
        let busy = self
            .open_sells
            .iter()
            .find(|(x, _)| x == symbol)
            .map_or(0, |(_, n)| *n);
        (q - busy).max(0)
    }

    pub fn shares_per(&self, symbol: &str) -> Option<f64> {
        self.prices
            .iter()
            .find(|(s, _, _, per)| s == symbol && *per != Some(1.0))
            .map_or(Some(1.0), |(_, _, _, per)| *per)
    }

    /// The average and the current price, in the same unit: no price where the unit is not known.
    fn prices_of(&self, symbol: &str) -> (Option<f64>, Option<f64>) {
        let known = self.shares_per(symbol).is_some();
        self.prices
            .iter()
            .find(|(s, _, _, _)| s == symbol)
            .map_or((None, None), |(_, a, c, _)| (*a, c.filter(|_| known)))
    }

    pub fn guard(&self, symbol: &str, now: DateTime<Utc>) -> crate::ticket_guard::PositionGuard {
        let (avg_cost, current_price) = self.prices_of(symbol);
        // An average in a unit not known is never set against a share's price.
        let avg_cost = avg_cost.filter(|_| self.shares_per(symbol).is_some());
        crate::ticket_guard::PositionGuard {
            held_qty: self
                .positions
                .iter()
                .find(|(s, _)| s == symbol)
                .map_or(0.0, |(_, q)| *q as f64 / 1e9),
            avg_cost,
            current_price,
            fresh: self.fresh(now),
        }
    }

    pub fn costs(&self) -> BTreeMap<String, f64> {
        self.prices
            .iter()
            .filter_map(|(s, cost, _, _)| cost.map(|c| (s.clone(), c)))
            .collect()
    }

    pub fn json(&self, src: &str) -> Vec<Value> {
        self.positions
            .iter()
            .map(|(s, q)| {
                let (avg_cost, current_price) = self.prices_of(s);
                json!({
                    "symbol": s,
                    "qty": units_text(*q),
                    "free": units_text(self.free(s, *q)),
                    "avg_cost": avg_cost,
                    "current_price": current_price,
                    "src": src,
                })
            })
            .collect()
    }
}

#[derive(Debug)]
pub struct Held {
    readable: AtomicBool,
    check_spec: AtomicBool,
    sized_later: AtomicBool,
    stock_send: AtomicBool,
    /// Set for a stop's own sale, with the account it is in (ExitAsk::account).
    exit_sale: OnceLock<Option<String>>,
    press: OnceLock<Press>,
    data: Mutex<HeldData>,
    pinned: Mutex<Option<Pinned>>,
}

impl Default for Held {
    fn default() -> Self {
        Self {
            readable: AtomicBool::new(false),
            check_spec: AtomicBool::new(true),
            sized_later: AtomicBool::new(false),
            stock_send: AtomicBool::new(false),
            exit_sale: OnceLock::new(),
            press: OnceLock::new(),
            data: Default::default(),
            pinned: Mutex::new(None),
        }
    }
}

impl Held {
    pub fn allow_reads(&self) {
        self.readable.store(true, Ordering::Release);
    }

    pub fn can_read(&self) -> bool {
        self.readable.load(Ordering::Acquire)
    }

    pub fn skip_spec(&self) {
        self.check_spec.store(false, Ordering::Release);
    }

    pub fn check_spec(&self) -> bool {
        self.check_spec.load(Ordering::Acquire)
    }

    /// A percent order: no size yet, so the broker skips its size checks on this read.
    pub fn size_later(&self) {
        self.sized_later.store(true, Ordering::Release);
    }

    pub fn sized_later(&self) -> bool {
        self.sized_later.load(Ordering::Acquire)
    }

    /// The reads of a stock Send under its turn: a broker may keep room for them.
    pub fn for_stock_send(&self) {
        self.stock_send.store(true, Ordering::Release);
    }

    pub fn stock_send(&self) -> bool {
        self.stock_send.load(Ordering::Acquire)
    }

    /// The reads of a stop's own sale: a stop that is on still sells with the ticket's trading
    /// switch off, so a broker does not ask it here.
    fn for_exit_sale(&self, account: Option<String>) {
        let _ = self.exit_sale.set(account);
    }

    pub fn exit_sale(&self) -> bool {
        self.exit_sale.get().is_some()
    }

    /// The account a stop's own sale is in, for a broker whose keys reach several: every read and
    /// cancel of it is of that one.
    pub fn exit_account(&self) -> Option<&str> {
        self.exit_sale.get()?.as_deref()
    }

    /// The reads of a press of a pad key, made once, under its turn.
    fn for_press(press: Press) -> Self {
        let held = Self::default();
        let _ = held.press.set(press);
        held.for_stock_send();
        held
    }

    pub fn pressed(&self) -> bool {
        self.press.get().is_some()
    }

    pub fn press_has_exit(&self) -> bool {
        self.press.get().is_some_and(|p| p.has_exit)
    }

    /// What was read of the account just before may serve this buy: it is what the screen shows,
    /// it only ever lets an order go, and the broker still has the last word. An order refused by
    /// it is checked again on new reads (press).
    pub fn may_use_kept(&self) -> bool {
        self.press.get().is_some_and(|p| !p.all_new)
    }

    pub fn used_kept(&self) {
        self.write(|h| h.used_kept = true);
    }

    fn press_price(&self) -> Option<f64> {
        self.press.get()?.price
    }

    pub fn write(&self, f: impl FnOnce(&mut HeldData)) {
        f(&mut self.data.lock().expect("broker held"));
    }

    pub fn account(&self) -> Option<Account> {
        self.data.lock().expect("broker held").account.clone()
    }

    pub fn bound(&self) -> Option<String> {
        self.data.lock().expect("broker held").bound.clone()
    }

    pub fn shown(&self) -> Option<String> {
        self.data.lock().expect("broker held").shown.clone()
    }

    /// Keeps `c` as this read's client in place of any kept before.
    pub fn repin<T: std::any::Any + Send + Sync>(&self, c: T) -> Arc<T> {
        let c = Arc::new(c);
        *self.pinned.lock().expect("broker pinned") = Some(Pinned(c.clone()));
        c
    }

    /// The client kept for this read, made by `make` the first time it is asked for.
    /// `make` runs every time, so keys taken away refuse even a kept client.
    pub fn pinned<T: std::any::Any + Send + Sync>(
        &self,
        make: impl FnOnce() -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        let made = make();
        let mut p = self.pinned.lock().expect("broker pinned");
        if let Some(c) = p.as_ref().and_then(|c| c.0.clone().downcast::<T>().ok()) {
            made?;
            return Ok(c);
        }
        let c = Arc::new(made?);
        *p = Some(Pinned(c.clone()));
        Ok(c)
    }

    fn pin_handle(&self) -> Option<Pinned> {
        self.pinned.lock().expect("broker pinned").clone()
    }

    fn set_pin(&self, p: Pinned) {
        *self.pinned.lock().expect("broker pinned") = Some(p);
    }

    /// True when this read uses the client a Preview of this run kept.
    fn seeded(&self) -> bool {
        self.data.lock().expect("broker held").seeded
    }

    /// The client kept for this read, if one was made.
    pub fn pin<T: std::any::Any + Send + Sync>(&self) -> Option<Arc<T>> {
        let p = self.pinned.lock().expect("broker pinned");
        p.as_ref().and_then(|c| c.0.clone().downcast::<T>().ok())
    }

    fn guard(&self) -> crate::ticket_guard::PositionGuard {
        self.data.lock().expect("broker held").guard.clone()
    }

    fn costs(&self) -> BTreeMap<String, f64> {
        self.data.lock().expect("broker held").costs.clone()
    }

    fn positions_and_open(&self) -> (Vec<Position>, Vec<RemoteOrder>) {
        let d = self.data.lock().expect("broker held");
        (d.positions.clone(), d.open.clone())
    }

    /// Shares of a stock held long in this read, in billionths. None: this read did not say,
    /// which is never that none are held.
    pub fn long_shares(&self, symbol: &str) -> Option<i128> {
        let d = self.data.lock().expect("broker held");
        let rows = d.stocks.as_ref().map_or(&d.positions, |s| &s.positions);
        let row = rows
            .iter()
            .find(|p| p.symbol == symbol && p.asset == Asset::Stock && p.long);
        match (row, &d.stocks) {
            (Some(p), _) => units(&p.qty),
            (None, Some(s)) if s.unsaid.contains(symbol) => None,
            (None, _) => Some(0),
        }
    }

    /// The open orders on a stock in this read.
    pub(crate) fn open_of(&self, symbol: &str) -> Vec<RemoteOrder> {
        let mut open = {
            let d = self.data.lock().expect("broker held");
            d.stocks.as_ref().map_or(&d.open, |s| &s.open).clone()
        };
        open.retain(|o| o.symbol == symbol && o.asset == Asset::Stock && !o.ended);
        open
    }

    fn recent(&self) -> (Vec<RemoteOrder>, Option<String>) {
        let d = self.data.lock().expect("broker held");
        (d.recent.clone(), d.read_at.clone())
    }

    fn after_cap(&self) -> Vec<String> {
        self.data.lock().expect("broker held").after_cap.clone()
    }

    fn coin_step(&self) -> Option<i128> {
        self.data.lock().expect("broker held").coin_step
    }

    /// Keeps the broker's details of the coin this read checked: the spec its checks and its
    /// Send build is made from them, with no read between the last check and the order.
    pub fn keep_coin<T: std::any::Any + Send + Sync>(&self, c: T) {
        self.data.lock().expect("broker held").coin = Some(Pinned(Arc::new(c)));
    }

    pub fn coin<T: std::any::Any + Send + Sync>(&self) -> Option<Arc<T>> {
        let d = self.data.lock().expect("broker held");
        d.coin
            .as_ref()
            .and_then(|c| c.0.clone().downcast::<T>().ok())
    }

    fn coin_cached(&self) -> bool {
        self.data.lock().expect("broker held").coin_cached
    }

    /// True when the coin's details are to be read now rather than taken from those kept.
    pub fn coin_again(&self) -> bool {
        self.data.lock().expect("broker held").coin_again
    }

    fn chosen_and_facts(&self) -> (Option<String>, Vec<String>) {
        let d = self.data.lock().expect("broker held");
        (d.chosen.clone(), d.facts.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Spec(String),
    Read(String),
    Rule(String),
}

#[derive(Debug, Clone)]
pub enum Placed {
    Accepted(RemoteOrder),
    Refused { status: u16, words: String },
    NotSent(String),
    Unclear { why: String },
}

#[derive(Debug, Clone)]
pub enum Found {
    Order(RemoteOrder),
    None,
    Unknown(String),
}

#[derive(Debug, Clone)]
pub struct CancelOutcome {
    pub asked: bool,
    pub words: String,
}

pub struct Cleared {
    order: Order,
    mode: Mode,
    checked: Option<Arc<Held>>,
    _private: (),
}

impl Cleared {
    pub fn order(&self) -> &Order {
        &self.order
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The read this order's last checks were made on, with the client they used.
    pub fn checked(&self) -> Option<&Held> {
        self.checked.as_deref()
    }
}

pub trait Broker: Send + Sync {
    fn id(&self) -> &'static str;
    fn caps(&self, mode: Mode) -> Option<Caps>;
    fn held(&self, mode: Mode, account: Option<&str>) -> Result<Held, String>;
    fn quote(&self, mode: Mode, instrument: &Instrument, side: Side) -> QuoteFuture<'_>;
    /// The newest real-time price, of any age, where `quote` has none of now.
    fn quote_any(&self, _mode: Mode, _instrument: &Instrument, _side: Side) -> QuoteFuture<'_> {
        Box::pin(async { None })
    }
    /// A stock's quote for the averaging-down check: none at a broker whose check goes by the
    /// price in its positions.
    fn traded(&self, _symbol: &str) -> TradedFuture<'_> {
        Box::pin(async { None })
    }
    /// The broker's own quote for outside-session checks, when it provides one.
    fn session_quote(
        &self,
        _symbol: &str,
        _session: Session,
        _now: DateTime<Utc>,
    ) -> SessionQuoteFuture<'_> {
        Box::pin(async { None })
    }
    /// What the Preview says of an order outside the regular session.
    fn session_words(&self, session: Session, _now: DateTime<Utc>) -> String {
        session.words_unchecked()
    }
    fn check(&self, mode: Mode, order: &Order, held: &Held) -> Result<(), Refusal>;
    /// The account or balance read and its refusals: only for an order that opens or
    /// adds, or a percent buy, never for an exit.
    fn account(&self, mode: Mode, order: &Order, held: &Held) -> Result<(), Refusal>;
    fn place(&self, mode: Mode, account: Option<&str>, cleared: Cleared) -> Placed;
    /// Whether this program's own pace lets a coin order be placed now, taking nothing: asked
    /// in the Send's turn before its Preview is taken, so the pace never spends one.
    fn place_room(&self, _mode: Mode, _order: &Order) -> Result<(), String> {
        Ok(())
    }
    fn find(&self, mode: Mode, account: Option<&str>, client_ref: &str) -> Found;
    /// A coin row read back in the background: as find, in only the room the reads of Previews
    /// and Sends leave where they share one pace.
    fn find_spare(&self, mode: Mode, account: Option<&str>, client_ref: &str) -> Found {
        self.find(mode, account, client_ref)
    }
    /// The first read-back after an unclear Send: through the client that placed it, where kept.
    fn find_placed(
        &self,
        mode: Mode,
        account: Option<&str>,
        client_ref: &str,
        _checked: Option<&Held>,
    ) -> Found {
        self.find(mode, account, client_ref)
    }
    /// One of this ticket's own sales read again by its client ref, through this read's client
    /// where kept, before a sale is refused as over what is free.
    fn read_again(&self, mode: Mode, sale: &Order, checked: &Held) -> Found {
        let account = sale.account.as_deref();
        self.find_placed(mode, account, &sale.client_ref, Some(checked))
    }
    /// A sale read back filled more than the page's last look showed: the next view looks anew.
    fn look_is_old(&self, _mode: Mode, _account: Option<&str>) {}
    /// The flow's own state: where its rotating read-backs start.
    fn flow_state(&self) -> Option<&FlowState> {
        None
    }
    /// Alpaca cancels by the broker's id, Webull by our client_order_id: both are passed.
    fn cancel(
        &self,
        mode: Mode,
        account: Option<&str>,
        broker_ref: &str,
        client_ref: &str,
    ) -> CancelOutcome;
    /// A cancel made for a stop's sale, through the client its reads kept: the account checked
    /// is the account asked, with the trading switch on or off.
    fn cancel_checked(
        &self,
        _mode: Mode,
        _broker_ref: &str,
        _client_ref: &str,
        _checked: &Held,
    ) -> CancelOutcome {
        CancelOutcome {
            asked: false,
            words: NO_EXITS.into(),
        }
    }
    /// The key of the account a read named, for a broker whose order names no account: kept
    /// on a Preview that opens or adds, and checked against the account read before its Send.
    fn bound(&self, _held: &Held) -> Option<String> {
        None
    }
    /// True for a broker that binds every Preview to its account (Broker::bound): its Send needs
    /// the same key, and a Preview kept without one is not sent.
    fn binds(&self) -> bool {
        false
    }
    /// Whether a press could read the account's orders and shares now, this many times over, with
    /// no wait for the pace.
    fn press_room(&self, _mode: Mode, _times: usize) -> bool {
        true
    }
    /// Whether this press would wait for the pace now; `again`: an earlier sale is being read
    /// back, and the account after it.
    fn press_waits(&self, _mode: Mode, _b: &PressBody, _again: bool) -> bool {
        false
    }
    /// Reads which account the read's client is in, from that alone, for a binding broker.
    fn identify(&self, _mode: Mode, _held: &Held) -> Result<(), Unnamed> {
        Ok(())
    }
    /// Where a binding broker keeps each Preview's client for its Send.
    fn pins(&self) -> Option<&Pins> {
        None
    }
    /// The ticket's own last account read, for display beside a Preview; never asks the broker.
    fn last_account(&self, _mode: Mode) -> Option<Account> {
        None
    }
    /// The client refs of this ticket's working orders the broker said, on two looks, it does not
    /// have in the account `key` names; none while that account is not known.
    fn gone(&self, _mode: Mode, _key: Option<&str>) -> Vec<String> {
        vec![]
    }
    /// The account's key as the screen is shown it this run, never the key kept (Broker::bound).
    fn shown(&self, _held: &Held) -> Option<String> {
        None
    }
    /// False for a kept key made in a form this run no longer makes.
    fn bound_current(&self, _kept: &str) -> bool {
        true
    }
    /// Whether a stock buy here may carry a stop and a target this server watches.
    fn takes_exits(&self) -> bool {
        false
    }
    /// Works out the stop and target asked for with a stock buy that opens. Err: why it cannot.
    fn exit_plan<'a>(
        &'a self,
        _mode: Mode,
        _order: &'a Order,
        _asked: &'a Value,
        _held: &'a Held,
    ) -> ExitPlanFuture<'a> {
        Box::pin(async { Err(NO_EXITS.into()) })
    }
    /// Before a stock buy that opens: the open stop on that stock is brought down to the shares
    /// `held` read, so that it never takes the ones bought now for those already sold. Err: why a
    /// buy with a stop of its own has to wait; one without never does.
    fn exit_settle<'a>(
        &'a self,
        _mode: Mode,
        _order: &'a Order,
        _held: &'a Held,
    ) -> ExitSettleFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}

/// A stop and target asked for with a buy, worked out by the broker that watches them.
pub struct ExitPlanned {
    /// The stop in dollars, which the ticket guards check. None: the plan has only a target.
    pub stop: Option<String>,
    /// Its part of the Preview's answer.
    pub json: Value,
    /// What its owner reads.
    pub words: Vec<String>,
    /// What the store keeps with the Preview (HoldStore::exit_keep). None: nothing will be
    /// watched, and the Send is an ordinary one.
    pub keep: Option<Box<dyn std::any::Any + Send + Sync>>,
}

pub type ExitPlanFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<ExitPlanned, String>> + Send + 'a>>;

pub type ExitSettleFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>;

pub trait HoldStore: Send + Sync {
    fn on(&self, mode: Mode) -> bool;
    /// The crypto switch of this ticket and mode; hold, arm and take read it again in their own
    /// transaction for a crypto row.
    fn crypto_on(&self, _mode: Mode) -> bool {
        false
    }
    fn cap(&self) -> anyhow::Result<i64>;
    /// Holds it with the switch read in the same transaction: None, nothing held, when off.
    fn hold(&self, mode: Mode, order: &NewOrder) -> anyhow::Result<Option<i64>>;
    /// Arms it with the switch read in the same transaction: None when off, else whether it was armed.
    fn arm(
        &self,
        mode: Mode,
        preview_ref: &str,
        now: &str,
        until: &str,
    ) -> anyhow::Result<Option<bool>>;
    /// The status a ref is kept in and its words; None for no such ref.
    fn status(
        &self,
        mode: Mode,
        preview_ref: &str,
    ) -> anyhow::Result<Option<(String, Option<String>)>>;
    fn take(
        &self,
        mode: Mode,
        preview_ref: &str,
        now: &str,
        cost: Option<i128>,
        contracts: Option<Contracts>,
    ) -> anyhow::Result<Taken>;
    fn spend(&self, mode: Mode, preview_ref: &str, words: &str, at: &str) -> anyhow::Result<bool>;
    /// As spend, but the row becomes 'ended', which the lists of past orders leave out.
    fn end(&self, mode: Mode, preview_ref: &str, words: &str, at: &str) -> anyhow::Result<bool>;
    fn keep(&self, mode: Mode, id: i64, answer: &Answer, at: &str) -> anyhow::Result<()>;
    fn read(
        &self,
        mode: Mode,
        id: i64,
        state: &str,
        filled_qty: &str,
        filled_avg_price: Option<&str>,
        at: &str,
    ) -> anyhow::Result<()>;
    fn cancel_asked(&self, mode: Mode, id: i64, at: &str) -> anyhow::Result<()>;
    fn row(&self, mode: Mode, id: i64) -> anyhow::Result<Option<OrderRow>>;
    fn with(&self, mode: Mode, status: &str) -> anyhow::Result<Vec<OrderRow>>;
    fn held(&self, mode: Mode, now: &str) -> anyhow::Result<Vec<OrderRow>>;
    fn stopped(&self, mode: Mode, words: &str, at: &str) -> anyhow::Result<Vec<OrderRow>>;
    fn note_listed(&self, mode: Mode, open: &[RemoteOrder], sent: &[OrderRow], at: &str);
    /// The account key kept with a Preview (NewOrder::bound), if any.
    fn bound(&self, _mode: Mode, _preview_ref: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
    /// Keeps on a held exit that kept no account the one its Send found it in.
    fn rebind_exit(&self, _mode: Mode, _preview_ref: &str, _key: &str) -> anyhow::Result<()> {
        Ok(())
    }
    /// The time of the quote kept with a Preview (NewOrder::quote), if any.
    fn quote_at(&self, _mode: Mode, _preview_ref: &str) -> anyhow::Result<Option<i64>> {
        Ok(None)
    }
    /// The open stop `id`, brought up to its order rows. None: no exits here, or not that one.
    fn exit_now(&self, _mode: Mode, _id: i64, _at: &str) -> anyhow::Result<Option<ExitNow>> {
        Ok(None)
    }
    /// The stop goes from on to selling, decided on the ask's version: the one door to its sale.
    /// Err: why it did not.
    fn exit_fire(
        &self,
        _mode: Mode,
        _ask: &ExitAsk,
        _at: &str,
    ) -> anyhow::Result<Result<ExitNow, String>> {
        Ok(Err(NO_EXITS.into()))
    }
    /// Writes a stop's sale, as sending, before it goes: its order row and its place under the
    /// stop, together. Err: why nothing was written; the order must then not go.
    fn exit_sale(
        &self,
        _mode: Mode,
        _id: i64,
        _version: i64,
        _order: &NewOrder,
    ) -> anyhow::Result<Result<OrderRow, String>> {
        Ok(Err(NO_EXITS.into()))
    }
    /// Keeps what Broker::exit_plan worked out, before the Preview is held: a Preview that can be
    /// sent always has its stop beside it.
    fn exit_keep(
        &self,
        _mode: Mode,
        _preview_ref: &str,
        _keep: &(dyn std::any::Any + Send + Sync),
        _at: &str,
        _expires_at: &str,
    ) -> anyhow::Result<()> {
        anyhow::bail!(NO_EXITS)
    }
    /// How far the check is of whether these unanswered SELLs got to the broker, for their owner;
    /// empty for a broker that has none.
    fn checking(&self, _mode: Mode, _client_refs: &[&str]) -> String {
        String::new()
    }
    /// Whether a stop was kept with this Preview.
    fn exit_kept(&self, _mode: Mode, _preview_ref: &str) -> anyhow::Result<bool> {
        Ok(false)
    }
    /// Writes down a stock SELL its owner is about to send, under the open stop on that stock if
    /// there is one: what it fills is covered no more. `checked`: the read its Send went by.
    fn exit_by_hand(
        &self,
        _mode: Mode,
        _row: &OrderRow,
        _checked: &Held,
        _at: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

const NO_EXITS: &str = "no stops are watched here";

/// What a store says of an open stop, for its sale.
#[derive(Debug, Clone, PartialEq)]
pub struct ExitNow {
    pub id: i64,
    pub version: i64,
    pub symbol: String,
    /// The key of the account its shares are in (Broker::bound).
    pub account: String,
    pub selling: bool,
    /// The sale it is making is its target's.
    pub target: bool,
    /// The shares it covers that none of its own open sales holds.
    pub covers: String,
    /// The client refs of its buys that may still fill, and of its sales not known to be over.
    pub buys: Vec<String>,
    pub sales: Vec<String>,
}

/// A stop, a target or Sell now asking for its sale. It names no side, size or price: those
/// come from the row, the account and the terms, and the side is always a sale.
#[derive(Debug, Clone)]
pub struct ExitAsk {
    pub id: i64,
    /// The version of the row this was decided on: a change since refuses it.
    pub version: i64,
    pub target: bool,
    /// What set it off, as its owner reads it.
    pub words: String,
    /// The account its row is in, as `Order::account`. None: the keys alone say which it is.
    pub account: Option<String>,
}

pub type ExitTermsFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<SaleOrder, String>> + Send>>;

/// Reads the session, the halt and the price now for this many shares. Err: why nothing may go
/// now. Asked before the stop fires and again once every cancel is confirmed.
pub type ExitPrice = Arc<dyn Fn(String) -> ExitTermsFuture + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitDid {
    Sent,
    Refused,
    /// It may be at the broker: counted as sold in full until read back.
    Unclear,
    /// Written and then not sent: nothing went.
    NotSent,
    /// Nothing may go now by the session, the halt or the price.
    Wait,
    /// Nothing is free to sell: it is all in orders that are not cancelled here.
    NoneFree,
    /// The account holds none of it.
    NoneHeld,
    /// A cancel is not confirmed yet, or an earlier sale's answer is not known.
    Settling,
    /// The keys are another account's now.
    OtherAccount,
    /// The account did not read, or the turn did not come.
    Unread,
    /// The row changed since it was decided.
    Changed,
}

#[derive(Debug, Clone)]
pub struct ExitSold {
    pub did: ExitDid,
    pub words: String,
    /// The shares asked for, when an order was written.
    pub qty: Option<String>,
    /// The owner's own orders cancelled to make way.
    pub cancelled: Vec<String>,
    pub left: Option<Box<ExitLeft>>,
}

/// Covered shares a sale left, held by orders that are not cancelled here.
#[derive(Debug, Clone)]
pub struct ExitLeft {
    pub qty: String,
    /// Those orders that were never answered, by name (`unanswered`).
    pub by: Option<(String, &'static str)>,
}

impl ExitSold {
    fn of(did: ExitDid, words: impl Into<String>) -> Self {
        Self {
            did,
            words: words.into(),
            qty: None,
            cancelled: vec![],
            left: None,
        }
    }
}

/// SELLs whose answer never came, as their owner reads of them: "an unanswered SELL of 40 from Dec
/// 4", and "holds" or "hold". Each: its shares or dollars, and when it was made. None: no such.
pub(crate) fn unanswered(sells: &[(String, String)]) -> Option<(String, &'static str)> {
    let day = |t: &str| {
        let t = DateTime::parse_from_rfc3339(t).ok()?;
        let day = calendar::ny(t.with_timezone(&Utc)).0;
        Some(day.format(" from %b %-d").to_string())
    };
    let mut each = sells
        .iter()
        .map(|(n, at)| format!("{n}{}", day(at).unwrap_or_default()));
    let last = each.next_back()?;
    let first = each.collect::<Vec<_>>().join(", ");
    Some(if first.is_empty() {
        (format!("an unanswered SELL of {last}"), "holds")
    } else {
        (format!("unanswered SELLs of {first} and {last}"), "hold")
    })
}

/// The mark of what `unfilled` gave when a SELL of shares went out whose answer never came.
pub(crate) fn before_key(flow: &Flow, client_ref: &str) -> String {
    format!("{}_sell_before.{client_ref}", flow.id)
}

/// The shares of a SELL's stock its account would hold had no order of this ticket filled, of the
/// `held` one read shows: between two such reads only something else moves it.
pub(crate) fn unfilled(held: i128, sent: &[OrderRow], sell: &OrderRow) -> i128 {
    let same = |r: &&OrderRow| {
        r.order.asset == Asset::Stock
            && r.order.symbol == sell.order.symbol
            && r.order.account == sell.order.account
    };
    let filled = |r: &OrderRow| r.filled_qty.as_deref().and_then(units).unwrap_or(0);
    sent.iter()
        .filter(same)
        .fold(held, |n, r| match r.order.side {
            Side::Sell => n + filled(r),
            Side::Buy => n - filled(r),
        })
}

pub struct Routes {
    pub preview: fn(Mode) -> &'static str,
    pub send: fn(Mode) -> &'static str,
    pub arm: &'static str,
    pub cancel: fn(Mode) -> &'static str,
    pub end: fn(Mode) -> &'static str,
}

pub struct Flow {
    pub id: &'static str,
    pub name: &'static str,
    pub paper_name: &'static str,
    pub live_name: &'static str,
    pub client_prefix: fn(Mode) -> &'static str,
    pub table: fn(Mode) -> &'static str,
    pub risk_book: fn(Mode) -> store::TicketGuardBook,
    pub routes: Routes,
    /// Which of `OWN_KEYS` this flow's Preview answer carries.
    pub preview_keys: &'static [&'static str],
    pub arm_json: fn(&str) -> Value,
    /// A crypto order's time in force, for a limit (true) or a market order.
    pub crypto_tif: fn(bool) -> &'static str,
}

impl Flow {
    pub(crate) fn mode_name(&self, mode: Mode) -> &'static str {
        match mode {
            Mode::Paper => self.paper_name,
            Mode::Live => self.live_name,
        }
    }
}

/// Held by the one press of a stock that is going now.
type Line = Arc<tokio::sync::Mutex<()>>;

#[derive(Default)]
pub struct FlowState {
    /// A Send's turn, one per mode and per stock or coin: a coin Send's reads never hold back
    /// a stock Send, and paper never holds back LIVE.
    turns: [Arc<tokio::sync::Mutex<()>>; 4],
    read_back_after: Mutex<Duration>,
    /// How often, and for how long, a stop's sale asks whether a cancel is over.
    cancel_looks: Mutex<(Duration, Duration)>,
    /// When each row was last asked for alone, whoever asked: capped read-backs take the
    /// rows asked longest ago first.
    pub fair: Fair,
    /// The stock SELLs this run sent, oldest first.
    sold: Mutex<Vec<Sold>>,
    /// The last presses by their names, oldest first, and what each that went was answered.
    presses: Mutex<VecDeque<(String, Option<Value>)>>,
    /// The presses on one stock go one after another, as they were made; a press waits its turn
    /// (`turns`) inside this.
    lines: Mutex<HashMap<(usize, String), Line>>,
}

/// A stock SELL as it went out, the shares its account showed held just before, and those BUYs
/// working then or sent since may have added.
#[derive(Debug, Clone)]
struct Sold {
    mode: Mode,
    client_ref: String,
    symbol: String,
    account: Option<String>,
    held: i128,
    coming: i128,
    qty: String,
    at: DateTime<Utc>,
}

/// How long after it went a SELL may still be on its way to the broker, or its fill to the shares
/// held (a builder default). Past it one the broker does not have holds its shares as any
/// unanswered one, said by name, and the shares held are taken as they are.
const JUST_SENT: chrono::Duration = chrono::Duration::seconds(30);

impl Sold {
    fn is_of(&self, mode: Mode, order: &Order) -> bool {
        self.mode == mode && self.symbol == order.symbol && self.account == order.account
    }
}

/// More shares than any BUY adds: one in dollars, whose shares are not known.
const ANY: i128 = i128::MAX / 1024;

/// The most Sold rows kept (a builder default): past it the oldest half is let go.
const SOLD_KEPT: usize = 512;

/// Rows read back a few at a time are taken by when each was last asked for, never asked first,
/// so no row waits behind others for good, whatever list it is in.
#[derive(Default)]
pub struct Fair {
    asked: Mutex<Asked>,
}

/// The last number given, and each row's (by mode and client ref) when it was asked for.
type Asked = (u64, HashMap<(u8, String), u64>);

/// The most rows Fair keeps a time for (a builder default): past it the oldest half is let go.
const FAIR_KEPT: usize = 4096;

impl Fair {
    fn slot(mode: Mode) -> u8 {
        match mode {
            Mode::Paper => 0,
            Mode::Live => 1,
        }
    }

    /// `rows` in the order they are to be asked: by when each was last asked, never first.
    pub fn order<T>(&self, mode: Mode, rows: &mut [T], key: impl Fn(&T) -> &str) {
        let m = self.asked.lock().expect("fair");
        let k = |r: &T| (Self::slot(mode), key(r).to_string());
        rows.sort_by_key(|r| m.1.get(&k(r)).copied().unwrap_or(0));
    }

    /// One row was asked for now.
    pub fn asked(&self, mode: Mode, key: &str) {
        let mut m = self.asked.lock().expect("fair");
        m.0 += 1;
        let n = m.0;
        m.1.insert((Self::slot(mode), key.to_string()), n);
        if m.1.len() > FAIR_KEPT {
            let cut = n - (FAIR_KEPT as u64) / 2;
            m.1.retain(|_, v| *v > cut);
        }
    }
}

/// Turns held together, let go together.
pub struct Turns(#[allow(dead_code)] Vec<tokio::sync::OwnedMutexGuard<()>>);

impl FlowState {
    pub fn new(read_back_after: Duration) -> Self {
        Self {
            turns: Default::default(),
            read_back_after: Mutex::new(read_back_after),
            cancel_looks: Mutex::new((Duration::from_millis(400), Duration::from_secs(5))),
            fair: Fair::default(),
            sold: Mutex::default(),
            presses: Mutex::default(),
            lines: Mutex::default(),
        }
    }

    /// The line of this stock's presses.
    fn line(&self, mode: Mode, symbol: &str) -> Line {
        let mut lines = self.lines.lock().expect("broker lines");
        lines.retain(|_, l| Arc::strong_count(l) > 1);
        let of = (Self::turn_of(mode, false), symbol.trim().to_uppercase());
        lines.entry(of).or_default().clone()
    }

    /// Takes a press by its name, once: a browser may send one request twice. Err: it was taken
    /// before, with its answer where it has one.
    fn take_press(&self, id: &str) -> Result<(), Option<Value>> {
        const KEPT: usize = 1000;
        let mut all = self.presses.lock().expect("broker presses");
        if let Some((_, answer)) = all.iter().find(|(i, _)| i == id) {
            return Err(answer.clone());
        }
        if all.len() >= KEPT {
            all.pop_front();
        }
        all.push_back((id.to_string(), None));
        Ok(())
    }

    fn press_answered(&self, id: &str, answer: &Value) {
        let mut all = self.presses.lock().expect("broker presses");
        if let Some(p) = all.iter_mut().find(|(i, _)| i == id) {
            p.1 = Some(answer.clone());
        }
    }

    /// Notes a stock SELL about to go, or a BUY with the SELLs before it. A SELL whose account's
    /// shares were not read is not noted.
    fn note_sold(&self, mode: Mode, order: &Order, checked: Option<&Held>, at: DateTime<Utc>) {
        if order.asset != Asset::Stock {
            return;
        }
        let size = |q: Option<&str>| q.and_then(units).unwrap_or(ANY);
        let mut sold = self.sold.lock().expect("broker sold");
        if order.side == Side::Buy {
            for s in sold.iter_mut().filter(|s| s.is_of(mode, order)) {
                s.coming = ANY.min(s.coming + size(order.qty.as_deref()));
            }
            return;
        }
        let Some(checked) = checked else { return };
        let Some(held) = checked.long_shares(&order.symbol) else {
            return;
        };
        let (_, open) = checked.positions_and_open();
        let buys = open.iter().filter(|o| {
            o.asset == Asset::Stock && o.symbol == order.symbol && o.side == Some(Side::Buy)
        });
        let coming = buys.map(|o| size(o.qty.as_deref())).sum::<i128>().min(ANY);
        if sold.len() >= SOLD_KEPT {
            sold.drain(..SOLD_KEPT / 2);
        }
        sold.push(Sold {
            mode,
            client_ref: order.client_ref.clone(),
            symbol: order.symbol.clone(),
            account: order.account.clone(),
            held,
            coming,
            qty: order.qty.clone().unwrap_or_else(|| "some".into()),
            at,
        });
    }

    /// The SELLs noted of this order's stock in its account, in the order they went.
    fn sold(&self, mode: Mode, order: &Order) -> Vec<Sold> {
        let sold = self.sold.lock().expect("broker sold");
        let same = sold.iter().filter(|s| s.is_of(mode, order));
        same.cloned().collect()
    }

    fn turn_of(mode: Mode, coin: bool) -> usize {
        usize::from(Fair::slot(mode)) * 2 + usize::from(coin)
    }

    /// The turns a Send of this asset takes; an asset not known takes both of its mode's.
    fn turns_for(mode: Mode, asset: Option<Asset>) -> Vec<usize> {
        match asset {
            Some(a) => vec![Self::turn_of(mode, a == Asset::Crypto)],
            None => vec![Self::turn_of(mode, false), Self::turn_of(mode, true)],
        }
    }

    /// Takes the turns in their fixed order, all within `within`, else none.
    async fn take_turns(&self, which: &[usize], within: Duration) -> Option<Turns> {
        let until = tokio::time::Instant::now() + within;
        let mut held = vec![];
        for &i in which {
            let t = self.turns[i].clone().lock_owned();
            held.push(tokio::time::timeout_at(until, t).await.ok()?);
        }
        Some(Turns(held))
    }

    /// The turn of this mode's stock Sends: none goes, and none is half sent, until it is let go.
    pub(crate) async fn stock_turn(&self, mode: Mode) -> Option<Turns> {
        let which = Self::turns_for(mode, Some(Asset::Stock));
        self.take_turns(&which, EXIT_TURN_WITHIN).await
    }

    /// Every turn: no Send goes until they are let go.
    pub async fn hold_sends(&self) -> Turns {
        let all: Vec<usize> = (0..self.turns.len()).collect();
        let mut held = vec![];
        for i in all {
            held.push(self.turns[i].clone().lock_owned().await);
        }
        Turns(held)
    }

    pub fn use_cancel_looks(&self, every: Duration, within: Duration) {
        *self.cancel_looks.lock().expect("broker") = (every, within);
    }

    pub fn use_read_back_after(&self, d: Duration) {
        *self.read_back_after.lock().expect("broker") = d;
    }

    /// No coin Send under way in this mode.
    pub fn coins_quiet(&self, mode: Mode) -> bool {
        self.turns[Self::turn_of(mode, true)].try_lock().is_ok()
    }

    /// No stock Send under way in this mode.
    pub fn stocks_quiet(&self, mode: Mode) -> bool {
        self.turns[Self::turn_of(mode, false)].try_lock().is_ok()
    }

    fn read_back_after(&self) -> Duration {
        *self.read_back_after.lock().expect("broker")
    }
}

/// The header a screen sends with a Preview when it shows the fee and account lines.
pub const SHOWS_FEES: &str = "x-shows-fees";

pub fn shows_fees(headers: &axum::http::HeaderMap) -> bool {
    headers.get(SHOWS_FEES).is_some_and(|v| v == "1")
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewBody {
    pub symbol: String,
    pub side: String,
    pub order_type: String,
    #[serde(default)]
    pub qty: Option<String>,
    #[serde(default)]
    pub notional: Option<String>,
    #[serde(default)]
    pub percent: Option<String>,
    #[serde(default)]
    pub limit_price: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub stop_price: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub asset: Option<String>,
    /// The key of the account the screen showed, for a broker that binds one.
    #[serde(default)]
    pub account_key: Option<String>,
    /// A limit set from the quote, not typed: priced, and aged, from the server's own quote.
    #[serde(default)]
    pub follows_quote: Option<bool>,
    /// The quote price the page sized or priced this order from, for a broker that quotes.
    #[serde(default)]
    pub quote_price: Option<String>,
    /// The stop and target to watch once a stock buy fills, read by the broker that watches them.
    #[serde(default)]
    pub exit: Option<Value>,
}

/// One press of a pad key. Always a stock and always a LIMIT.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PressBody {
    pub symbol: String,
    pub side: String,
    #[serde(default)]
    pub qty: Option<String>,
    #[serde(default)]
    pub percent: Option<String>,
    /// Dollars a buy's limit stands over the last price.
    #[serde(default)]
    pub over: Option<f64>,
    /// The limit the page worked out, for when no price of now is heard here.
    #[serde(default)]
    pub limit_price: Option<String>,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub account_key: Option<String>,
    #[serde(default)]
    pub exit: Option<Value>,
    /// This press's own name: a request that comes twice is one order.
    #[serde(default)]
    pub press_id: Option<String>,
    /// The ref of a Preview still held on the ticket, ended first: it holds its shares.
    #[serde(default)]
    pub ends: Option<String>,
}

impl PressBody {
    fn at(self, limit: String) -> PreviewBody {
        PreviewBody {
            symbol: self.symbol,
            side: self.side,
            order_type: "limit".into(),
            qty: self.qty,
            notional: None,
            percent: self.percent,
            limit_price: Some(limit),
            session: self.session,
            stop_price: None,
            account_id: self.account_id,
            asset: None,
            account_key: self.account_key,
            follows_quote: None,
            quote_price: None,
            exit: self.exit,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendBody {
    #[serde(rename = "ref")]
    pub preview_ref: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelBody {
    pub id: i64,
}

fn typed(t: Option<String>) -> Option<String> {
    t.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub(crate) fn bad(w: impl Into<String>) -> ApiError {
    ApiError::bad(w)
}

pub(crate) fn stamp_now<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> String {
    store::stamp(app.host.now())
}

/// A view's order rows, read under one lock with a stamp in microseconds that only rises:
/// of two views, the one with the higher stamp read its rows later.
pub fn snapshot<T>(now: DateTime<Utc>, read: impl FnOnce() -> T) -> (i64, T) {
    static LAST: Mutex<i64> = Mutex::new(0);
    let mut last = LAST.lock().expect("snapshot");
    *last = now.timestamp_micros().max(*last + 1);
    let rows = read();
    (*last, rows)
}

pub fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).expect("system random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

async fn off_task<T: Send + 'static>(
    flow: &'static Flow,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| format!("the {} step did not finish", flow.name))
}

pub fn units(text: &str) -> Option<i128> {
    let t = text.trim();
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if whole.is_empty() && frac.is_empty() {
        return None;
    }
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || !digits(frac) || whole.len() > 18 {
        return None;
    }
    let mut f: String = frac.chars().take(9).collect();
    while f.len() < 9 {
        f.push('0');
    }
    let w: i128 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let n = w * 1_000_000_000 + f.parse::<i128>().ok()?;
    Some(if neg { -n } else { n })
}

pub fn units_text(n: i128) -> String {
    let neg = n < 0;
    let a = n.abs();
    let mut f = format!("{:09}", a % 1_000_000_000);
    while f.ends_with('0') {
        f.pop();
    }
    let w = a / 1_000_000_000;
    let s = if f.is_empty() {
        w.to_string()
    } else {
        format!("{w}.{f}")
    };
    if neg { format!("-{s}") } else { s }
}

pub fn dollars_words(text: &str) -> String {
    match units(text) {
        Some(n) => {
            let cents = n / 10_000_000;
            let neg = cents < 0;
            let c = cents.abs();
            let whole = (c / 100).to_string();
            let mut grouped = String::new();
            for (i, ch) in whole.chars().enumerate() {
                if i > 0 && (whole.len() - i) % 3 == 0 {
                    grouped.push(',');
                }
                grouped.push(ch);
            }
            format!("{}${grouped}.{:02}", if neg { "-" } else { "" }, c % 100)
        }
        None => format!("${text}"),
    }
}

fn ended(state: &str) -> bool {
    matches!(
        state,
        "filled" | "canceled" | "expired" | "replaced" | "rejected"
    )
}

fn listed_open_state(state: &str) -> bool {
    matches!(
        state,
        "new"
            | "accepted"
            | "pending_new"
            | "accepted_for_bidding"
            | "partially_filled"
            | "pending_cancel"
            | "pending_replace"
            | "held"
            | "calculated"
    )
}

fn cap_words(mode: Mode, cap: i128, bp_text: &str, live_cap: i64) -> String {
    match mode {
        Mode::Paper => format!(
            "the cap of {} (the paper account's buying power)",
            dollars_words(&units_text(cap))
        ),
        Mode::Live => format!(
            "the cap of {} (the lower of your live limit of ${live_cap} and the live account's buying power, {})",
            dollars_words(&units_text(cap)),
            dollars_words(bp_text)
        ),
    }
}

/// The dollars the ticket shows for the mode: on paper where the note starts, LIVE the limit the
/// user set.
fn buy_cap<S: HoldStore + ?Sized>(store: &S, mode: Mode) -> Result<i64, String> {
    match mode {
        Mode::Paper => Ok(PAPER_NOTE_DOLLARS),
        Mode::Live => store
            .cap()
            .map_err(|e| format!("the live cap could not be read: {e}")),
    }
}

/// The most an opening may cost: what the account can buy with, and LIVE the user's own limit.
fn most(mode: Mode, bp: i128, dollars: i64) -> i128 {
    match mode {
        Mode::Paper => bp,
        Mode::Live => bp.min(dollars as i128 * 1_000_000_000),
    }
}

/// Today's ticket-guard activity for one book and account: what every broker's guard reads.
pub fn risk_today(
    store: &store::Store,
    book: store::TicketGuardBook,
    account: &str,
    costs: &BTreeMap<String, f64>,
    now: DateTime<Utc>,
) -> Result<crate::ticket_guard::RiskFacts, String> {
    let activity = store
        .ticket_guard_activity(
            book,
            account,
            &crate::ticket_guard::day_start(now),
            &crate::ticket_guard::after_close(now),
            costs,
        )
        .map_err(|e| format!("could not read ticket risk activity: {e}"))?;
    Ok(crate::ticket_guard::RiskFacts::at(now, activity))
}

#[allow(clippy::too_many_arguments)]
fn risk_facts<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &Flow,
    mode: Mode,
    order: &Order,
    account: &Account,
    held: &Held,
    order_value: Option<f64>,
    quote: Option<&Quote>,
) -> Result<crate::ticket_guard::RiskFacts, String> {
    let mut facts = risk_today(
        app.store(),
        (flow.risk_book)(mode),
        order.account.as_deref().unwrap_or(""),
        &held.costs(),
        app.host.now(),
    )?;
    let equity = account.equity.as_deref().and_then(units);
    let worked = equity
        .zip(account.last_equity.as_deref().and_then(units))
        .map(|(equity, last)| {
            // Alpaca alone gives both.
            app.alpaca_day(
                mode == Mode::Live,
                &account.number,
                (equity - last) as f64 / 1e9,
            )
        });
    facts.set_day(account.day_pnl.or(worked), equity.map(|n| n as f64 / 1e9));
    facts.buying_power = units(&account.buying_power).map(|n| n as f64 / 1e9);
    facts.order_value = order_value;
    facts.market = !order.limit;
    facts.quote_age_s = quote.and_then(|q| q.age_s);
    Ok(facts)
}

async fn check<B: Broker + ?Sized + 'static>(
    flow: &'static Flow,
    broker: &Arc<B>,
    mode: Mode,
    order: &Order,
    held: &Arc<Held>,
) -> Result<Result<(), Refusal>, String> {
    let b = broker.clone();
    let o = order.clone();
    let h = held.clone();
    off_task(flow, move || b.check(mode, &o, &h)).await
}

async fn account_read<B: Broker + ?Sized + 'static>(
    flow: &'static Flow,
    broker: &Arc<B>,
    mode: Mode,
    order: &Order,
    held: &Arc<Held>,
) -> Result<Result<(), Refusal>, String> {
    let b = broker.clone();
    let o = order.clone();
    let h = held.clone();
    off_task(flow, move || b.account(mode, &o, &h)).await
}

async fn account_at_preview(
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    mode: Mode,
    order: &Order,
    held: &Arc<Held>,
) -> Result<(), ApiError> {
    account_read(flow, broker, mode, order, held)
        .await
        .map_err(bad)?
        .map_err(|r| preview_refusal(flow, mode, r))
}

/// Outside the regular session, for every order: the session is open now and it is a whole-share
/// limit. Gives that limit.
fn outside_session(order: &Order, now: DateTime<Utc>) -> Result<f64, String> {
    if let Some(w) = order.session.not_now(now) {
        return Err(format!("Not held: {w}."));
    }
    order
        .limit_price
        .as_deref()
        .and_then(|p| p.parse::<f64>().ok())
        .filter(|_| order.limit && order.whole())
        .ok_or_else(|| {
            "Not held: outside the regular session an order is a whole-share limit.".to_string()
        })
}

/// How long an order outside the regular session waits for the terminal's quote when the
/// broker's has no price of now.
const SECOND_LOOK_WITHIN: Duration = Duration::from_secs(3);

/// Outside the regular session: that the session takes this order now, and what the Preview says
/// of its limit beside the newest price there is. No price, or an old one, refuses nothing. Gives
/// that price too, for the averaging-down check.
async fn outside_checks<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    broker: &Arc<dyn Broker>,
    order: &Order,
    now: DateTime<Utc>,
) -> Result<(Vec<String>, Option<f64>), String> {
    let limit = outside_session(order, now)?;
    let made = |(q, t): &(sessions::QuoteSeen, Traded)| {
        let last = q.last.zip(q.at_ms);
        t.newest().or(last).map(|(_, at)| at)
    };
    let mut seen = broker
        .session_quote(&order.symbol, order.session, now)
        .await;
    // Judged by the clock after each read, not before it: a read can take seconds.
    let fresh = |t: i64| {
        let age = (app.host.now().timestamp_millis() - t).div_euclid(1000);
        (-5..=sessions::FRESH_SECS).contains(&age)
    };
    if !seen.as_ref().and_then(made).is_some_and(fresh) {
        let look = async {
            let q = app.session_quote(&order.symbol).await.ok()?;
            // `q` has one time, the later of its quote's and its last trade's: the answer just
            // kept has both.
            let kept = app
                .rest_quotes(std::slice::from_ref(&order.symbol), Duration::from_secs(60))
                .await
                .ok()
                .and_then(|m| {
                    Some(Traded::of(
                        m.get(&order.symbol)?,
                        "quote_time",
                        "trade_time",
                    ))
                });
            Some((q, kept.unwrap_or_default()))
        };
        let own = tokio::time::timeout(SECOND_LOOK_WITHIN, look).await;
        if let Some(own) = own.ok().flatten()
            && made(&own) > seen.as_ref().and_then(made)
        {
            seen = Some(own);
        }
    }
    let Some((q, t)) = seen else {
        let none = format!(
            "No price for {} could be read to compare this limit with",
            order.symbol
        );
        return Ok((vec![none], None));
    };
    let price = t.newest().map(|(p, at)| (p, Some(at)));
    let price = price.or(q.last.map(|p| (p, q.at_ms)));
    let notes = sessions::limit_notes(app.host.now(), &q, price, limit);
    Ok((notes, price.map(|(p, _)| p)))
}

fn standing(
    flow: &Flow,
    order: &Order,
    positions: &[Position],
    open: &[RemoteOrder],
    own: &[OrderRow],
) -> Result<Standing, String> {
    let symbol = &order.symbol;
    let mut s = Standing {
        buying: Some(0),
        ..Default::default()
    };
    // A coin and a stock never count against each other, whatever their symbols.
    let kind = |a: Asset| (a == Asset::Crypto) == (order.asset == Asset::Crypto);
    let positions = positions.iter().filter(|p| kind(p.asset));
    let open: Vec<&RemoteOrder> = open.iter().filter(|o| kind(o.asset)).collect();
    for p in positions.filter(|p| p.symbol == *symbol) {
        let q = units(&p.qty).unwrap_or(0).abs();
        if p.long {
            s.long += q;
        } else {
            s.short += q;
        }
    }
    for o in open.iter().filter(|o| o.symbol == *symbol && !o.ended) {
        let left = o
            .qty
            .as_deref()
            .and_then(units)
            .map(|q| q - units(&o.filled_qty).unwrap_or(0));
        match (o.side, left) {
            (Some(Side::Sell), Some(n)) => s.selling += n,
            (Some(Side::Sell), None) if order.side == Side::Sell => {
                return Err(format!(
                    "a dollar sale of {symbol} is working at {}: its shares are not known, so no sale is checked; cancel it or wait",
                    flow.name
                ));
            }
            (Some(Side::Buy), Some(n)) => s.buying = s.buying.map(|b| b + n),
            (Some(Side::Buy) | None, _) => s.buying = None,
            (Some(Side::Sell), None) => {}
        }
    }
    for r in own.iter().filter(|r| {
        r.order.symbol == *symbol
            && kind(r.order.asset)
            && r.order.account == order.account
            && !open.iter().any(|o| o.client_ref == r.order.client_ref)
    }) {
        let all = r.order.qty.as_deref().and_then(units);
        let filled = r.filled_qty.as_deref().and_then(units).unwrap_or(0);
        match (r.order.side, all) {
            (Side::Sell, a) => s.selling += (a.unwrap_or(0) - filled).max(0),
            (Side::Buy, Some(a)) => s.buying = s.buying.map(|b| b + (a - filled).max(0)),
            (Side::Buy, None) => s.buying = None,
        }
    }
    Ok(s)
}

/// Whether `order` only reduces what `held` read, net of what already works on it.
pub fn exit_of(
    flow: &Flow,
    order: &Order,
    held: &Held,
    own: &[OrderRow],
    shorts: bool,
) -> Result<(Effect, Standing), String> {
    let (positions, open) = held.positions_and_open();
    let s = standing(flow, order, &positions, &open, own)?;
    let q = order.qty.as_deref().and_then(units);
    Ok((effect(order.side, q, &s, shorts), s))
}

/// The most of this ticket's own sales read again at a time before a sale is refused as over
/// what is free (a builder default).
const READS_AGAIN: usize = 3;

/// What reading this ticket's own sales again found: one filled more or ended, one was
/// asked for and not read (not shown, or a read that failed), and one was not asked for this
/// time (past READS_AGAIN; the next try starts after those asked).
#[derive(Default)]
struct ReadAgain {
    learned: bool,
    failed: bool,
    skipped: bool,
    /// The client refs of the stock sales read this time and counted.
    known: Vec<String>,
    /// Those the broker says it does not have, JUST_SENT after they went: no answer is on its way.
    lost: Vec<String>,
}

impl ReadAgain {
    fn unread(&self) -> bool {
        self.failed || self.skipped
    }

    /// Why coins an earlier sale may hold are not known yet.
    fn words(&self, symbol: &str) -> String {
        if self.failed && self.skipped {
            format!(
                "An earlier sale of {symbol} by this ticket could not be read back and others were not asked for yet ({READS_AGAIN} are read back at a time), so the coins they hold are not known yet: try again to read the next."
            )
        } else if self.failed {
            format!(
                "An earlier sale of {symbol} by this ticket could not be read back, so the coins it holds are not known yet."
            )
        } else {
            format!(
                "Earlier sales of {symbol} by this ticket were not all asked for yet ({READS_AGAIN} are read back at a time), so the coins they hold are not known yet: try again to read the next."
            )
        }
    }
}

/// Coin rows, or the others, taken as sending whose Send is over with no answer kept: with
/// `in_turn` (a Send holds this mode's turn for them, so no other is under way) every such row;
/// else those sending while no Send held the turn. Empty when the turn is held by another.
fn stuck_sending(
    broker: &dyn Broker,
    store: &dyn HoldStore,
    mode: Mode,
    coins: bool,
    in_turn: bool,
) -> Vec<i64> {
    let list = || {
        store
            .with(mode, "sending")
            .unwrap_or_default()
            .into_iter()
            .filter(|r| (r.order.asset == Asset::Crypto) == coins)
            .map(|r| r.id)
            .collect()
    };
    if in_turn {
        return list();
    }
    let turn = broker
        .flow_state()
        .map(|s| s.turns[FlowState::turn_of(mode, coins)].try_lock());
    match turn {
        Some(Ok(_quiet)) => list(),
        _ => vec![],
    }
}

/// This ticket's own sales of the order's stock or coin in its account that the broker's open
/// list does not show and whose end is not known here: sent, unclear, or still being sent.
fn unread_sales(order: &Order, held: &Held, own: &[OrderRow]) -> Vec<OrderRow> {
    let (_, open) = held.positions_and_open();
    own.iter()
        .filter(|r| {
            r.order.asset == order.asset
                && r.order.side == Side::Sell
                && r.order.symbol == order.symbol
                && r.order.account == order.account
                && (matches!(r.status.as_str(), "sending" | "unclear") || r.unresolved())
                && !open.iter().any(|o| o.client_ref == r.order.client_ref)
        })
        .cloned()
        .collect()
}

/// A SELL of a stock with such sales before it: only then is anything more asked for it.
fn stock_unread(order: &Order, held: &Held, own: &[OrderRow]) -> bool {
    order.asset == Asset::Stock
        && order.side == Side::Sell
        && !unread_sales(order, held, own).is_empty()
}

/// Those of `unread_sales` whose Send is over are read again by their client refs, those asked
/// longest ago first. Only what the broker says is kept: one it does not show, or whose read
/// failed, still holds its shares or coins and is never sent again. A stock's answers are given
/// back, kept only once the account is seen to show them (shows_sold).
#[allow(clippy::too_many_arguments)]
async fn sales_again<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    store: &Arc<dyn HoldStore>,
    mode: Mode,
    order: &Order,
    held: &Arc<Held>,
    own: &[OrderRow],
    in_turn: bool,
) -> (ReadAgain, Vec<(OrderRow, RemoteOrder)>) {
    let coin = order.asset == Asset::Crypto;
    let stuck = stuck_sending(&**broker, &**store, mode, coin, in_turn);
    let mut rows = unread_sales(order, held, own);
    rows.retain(|r| r.status != "sending" || stuck.contains(&r.id));
    let mut out = ReadAgain {
        skipped: rows.len() > READS_AGAIN,
        ..Default::default()
    };
    let mut read = vec![];
    let mut sold = vec![];
    if let Some(s) = broker.flow_state() {
        s.fair.order(mode, &mut rows, |r| &r.order.client_ref);
        sold = s.sold(mode, order);
    }
    rows.truncate(READS_AGAIN);
    for r in rows {
        let (b, h, sale) = (broker.clone(), held.clone(), r.order.clone());
        let found = off_task(flow, move || b.read_again(mode, &sale, &h)).await;
        // Held back by this program's own pace, it was not asked: it stays first next time.
        let asked = !matches!(&found, Ok(Found::Unknown(e)) if paced_here(e));
        if asked && let Some(s) = broker.flow_state() {
            s.fair.asked(mode, &r.order.client_ref);
        }
        let o = match found {
            Ok(Found::Order(o))
                if o.client_ref == r.order.client_ref
                    && o.symbol == r.order.symbol
                    && o.side == Some(Side::Sell) =>
            {
                o
            }
            found => {
                out.failed = true;
                if !coin && r.status == "unclear" && matches!(found, Ok(Found::None)) {
                    let went = sold.iter().find(|s| s.client_ref == r.order.client_ref);
                    if went.is_none_or(|s| app.host.now() - s.at >= JUST_SENT) {
                        out.lost.push(r.order.client_ref.clone());
                    }
                }
                continue;
            }
        };
        if coin {
            keep_read(app, flow, &**store, mode, &r, &o, &mut out);
        } else {
            read.push((r, o));
        }
    }
    (out, read)
}

/// One sale's answer kept in its row: what it says is known from here on.
fn keep_read<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &Flow,
    store: &dyn HoldStore,
    mode: Mode,
    r: &OrderRow,
    o: &RemoteOrder,
    out: &mut ReadAgain,
) {
    let kept = if r.status != "sent" {
        let words = format!(
            "Read back by its client_order_id: at {}, {}.",
            flow.name, o.state
        );
        keep(app, store, mode, r.id, "sent", Some(o), &words).is_ok()
    } else {
        let at = stamp_now(app);
        let avg = o.filled_avg_price.as_deref();
        store
            .read(mode, r.id, &o.state, &o.filled_qty, avg, &at)
            .is_ok()
    };
    let was = units(r.filled_qty.as_deref().unwrap_or("0"));
    let moved = o.ended || was != units(&o.filled_qty);
    out.learned |= kept && moved;
    out.failed |= !kept;
    if kept {
        out.known.push(r.order.client_ref.clone());
    }
}

/// Whether the shares held in this read are already without what the sales in `read` filled. A
/// broker may say an order filled before its positions do: the fill would then free shares that
/// are gone, and they would be sold twice. So the shares held may be no more than were held when
/// the oldest sale that counts went out, less every fill known of it and of each sale after it.
/// More, or not known what was held then (sent by an earlier run): not shown.
fn shows_sold(
    sold: &[Sold],
    order: &Order,
    held: &Held,
    unread: &[OrderRow],
    sent: &[OrderRow],
    read: &[(OrderRow, RemoteOrder)],
) -> bool {
    let (_, open) = held.positions_and_open();
    let filled = |cid: &str| -> Option<i128> {
        let rows = unread.iter().chain(sent);
        let row = rows.filter(|r| r.order.client_ref == cid);
        let row = row.filter_map(|r| r.filled_qty.as_deref());
        let told = read.iter().map(|(_, o)| o).chain(&open);
        let told = told.filter(|o| o.client_ref == cid);
        let all = row.chain(told.map(|o| o.filled_qty.as_str()));
        all.map(units).try_fold(0, |most, q| Some(most.max(q?)))
    };
    // One unread with nothing known filled holds all its shares, so it frees none.
    let part = unread.iter();
    let part = part.filter(|r| filled(&r.order.client_ref) != Some(0));
    let mut first = sold.len();
    for r in read.iter().map(|(r, _)| r).chain(part) {
        let at = |s: &Sold| s.client_ref == r.order.client_ref;
        let Some(i) = sold.iter().position(at) else {
            return false;
        };
        first = first.min(i);
    }
    let (Some(now), Some(before)) = (held.long_shares(&order.symbol), sold.get(first)) else {
        return false;
    };
    let gone = sold[first..].iter().map(|s| filled(&s.client_ref));
    gone.sum::<Option<i128>>()
        .is_some_and(|gone| now <= before.held - gone)
}

/// A read this program's own pace held back before it reached the broker.
pub(crate) fn paced_here(e: &str) -> bool {
    e.contains("not asked") && e.contains("nothing more was sent")
}

/// A working sale of the order's stock or coin on the open list read, with some left on it.
fn listed_sale(order: &Order, held: &Held) -> Vec<(String, i128)> {
    let (_, open) = held.positions_and_open();
    open.iter()
        .filter(|o| {
            (o.asset == Asset::Crypto) == (order.asset == Asset::Crypto)
                && o.symbol == order.symbol
                && o.side == Some(Side::Sell)
                && !o.ended
        })
        .filter_map(|o| {
            let left = o.qty.as_deref().and_then(units)? - units(&o.filled_qty).unwrap_or(0);
            (left > 0).then(|| (o.client_ref.clone(), left))
        })
        .collect()
}

/// Where the positions still show shares that SELLs just sent are known to have sold: how many are
/// really held at most, and those SELLs' sizes. By the ticket's own look a fill may be known, and
/// the sale hold no shares, before the positions are without them. BUYs since may have added
/// theirs. Nothing is asked of the broker.
fn not_shown_yet(
    sold: &[Sold],
    order: &Order,
    held: &Held,
    sent: &[OrderRow],
    now: DateTime<Utc>,
) -> Option<(i128, Vec<String>)> {
    let shown = held.long_shares(&order.symbol)?;
    let (_, open) = held.positions_and_open();
    let (mut most, mut gone, mut sizes) = (shown, 0, vec![]);
    let late = sold.iter().rev().take_while(|s| now - s.at < JUST_SENT);
    for s in late {
        let row = sent.iter().filter(|r| r.order.client_ref == s.client_ref);
        let row = row.filter_map(|r| r.filled_qty.as_deref());
        let told = open.iter().filter(|o| o.client_ref == s.client_ref);
        let known = row.chain(told.map(|o| o.filled_qty.as_str()));
        let filled = known.filter_map(units).max().unwrap_or(0);
        if filled > 0 {
            gone += filled;
            most = most.min(s.held + s.coming - gone);
            sizes.insert(0, s.qty.clone());
        }
    }
    (most < shown).then_some((most.max(0), sizes))
}

/// Why a stock SELL of `qty`, or of a percent with none, waits for the positions to show the
/// SELLs just before it; None where it fits what is held without them.
#[allow(clippy::too_many_arguments)]
fn waits_for_positions(
    flow: &Flow,
    broker: &dyn Broker,
    store: &dyn HoldStore,
    mode: Mode,
    order: &Order,
    held: &Held,
    own: &[OrderRow],
    now: DateTime<Utc>,
) -> Result<Option<String>, String> {
    if order.asset != Asset::Stock || order.side != Side::Sell {
        return Ok(None);
    }
    let sold = broker.flow_state().map(|s| s.sold(mode, order));
    let sold = sold.unwrap_or_default();
    if sold.last().is_none_or(|s| now - s.at >= JUST_SENT) {
        return Ok(None);
    }
    let sent = store.with(mode, "sent").map_err(|e| e.to_string())?;
    let Some((most, sizes)) = not_shown_yet(&sold, order, held, &sent, now) else {
        return Ok(None);
    };
    let (positions, open) = held.positions_and_open();
    let busy = standing(flow, order, &positions, &open, own)?.selling;
    let free = (most - busy).max(0);
    if order
        .qty
        .as_deref()
        .and_then(units)
        .is_some_and(|q| q <= free)
    {
        return Ok(None);
    }
    let w = not_yet(&order.symbol, &sizes).unwrap_or_default();
    Ok(Some(format!(
        "{w} Until then {} of {} held are free to sell.",
        units_text(free),
        units_text(most)
    )))
}

/// A sale over what is free, or sized by a share of it (a coin's once its account is
/// bracketed): this ticket's own sales the open list does not show are read back, and after one
/// filled or ended the account is bracketed again and read back once more (two rounds at most).
/// `rows` makes this ticket's own rows from what `held` now holds. Only what the broker says
/// frees shares or coins, and shares only once the account read after it shows them gone.
#[allow(clippy::too_many_arguments)]
async fn over_again<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    store: &Arc<dyn HoldStore>,
    mode: Mode,
    order: &Order,
    held: &Arc<Held>,
    own: &mut Vec<OrderRow>,
    rows: &(dyn Fn(&Held) -> Result<Vec<OrderRow>, String> + Send + Sync),
    in_turn: bool,
) -> Result<Result<ReadAgain, Unsettled>, String> {
    let mut again = ReadAgain::default();
    for round in 0..2 {
        let (mut more, read) =
            sales_again(app, flow, broker, store, mode, order, held, own, in_turn).await;
        if !read.is_empty() {
            // A press keeps nobody waiting behind it: it comes back once there is room (press).
            if held.pressed() && !in_turn && !broker.press_room(mode, 1) {
                held.write(|h| h.waits = true);
                return Ok(Err(Unsettled::Moving(format!(
                    "Your earlier SELL of {} is still being read back: try again in a few seconds.",
                    order.symbol
                ))));
            }
            if let Err(u) = bracket(flow, broker, mode, order, held).await? {
                return Ok(Err(u));
            }
            let sold = broker.flow_state().map(|s| s.sold(mode, order));
            let sent = store.with(mode, "sent").map_err(|e| e.to_string())?;
            let unread = unread_sales(order, held, own);
            if shows_sold(
                &sold.unwrap_or_default(),
                order,
                held,
                &unread,
                &sent,
                &read,
            ) {
                for (r, o) in &read {
                    keep_read(app, flow, &**store, mode, r, o, &mut more);
                }
            } else {
                more.failed = true;
            }
            if more.learned {
                broker.look_is_old(mode, order.account.as_deref());
            }
        }
        again.learned |= more.learned;
        again.failed |= more.failed;
        again.skipped |= more.skipped;
        again.known.append(&mut more.known);
        again.lost.append(&mut more.lost);
        if !more.learned {
            break;
        }
        if order.asset == Asset::Crypto
            && let Err(u) = bracket(flow, broker, mode, order, held).await?
        {
            return Ok(Err(u));
        }
        *own = rows(held)?;
        if round == 1 {
            break;
        }
    }
    Ok(Ok(again))
}

/// Why what is free to sell is not known by this read.
enum Unsettled {
    /// The account kept moving while it was read: said in these words.
    Moving(String),
    /// A read again failed or refused.
    Refused(Refusal),
}

/// What decides what is free on one read: the working sales (client ref, how many left) and how
/// many are held.
fn sale_standing(order: &Order, held: &Held) -> (Vec<(String, i128)>, i128) {
    let mut listed = listed_sale(order, held);
    listed.sort();
    let (positions, _) = held.positions_and_open();
    let long = positions
        .iter()
        .filter(|p| (p.asset == Asset::Crypto) == (order.asset == Asset::Crypto))
        .filter(|p| p.long && p.symbol == order.symbol)
        .filter_map(|p| units(&p.qty))
        .sum();
    (listed, long)
}

/// The one source of a coin sale's free coins, at its Preview and its Send, and of a stock's once
/// an earlier sale of it was read back: the account (open orders, then positions) is read again
/// until two reads in a row agree on the working sales and how many are held, and the later read
/// is the one kept, so no amount a later read superseded is used. Not settled within READS_AGAIN more reads (a builder default):
/// nothing is authorized on it.
async fn bracket(
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    mode: Mode,
    order: &Order,
    held: &Arc<Held>,
) -> Result<Result<(), Unsettled>, String> {
    let mut last = sale_standing(order, held);
    for _ in 0..READS_AGAIN {
        if let Err(r) = holdings_again(flow, broker, mode, order, held).await? {
            return Ok(Err(Unsettled::Refused(r)));
        }
        let now = sale_standing(order, held);
        if now == last {
            return Ok(Ok(()));
        }
        last = now;
    }
    Ok(Err(Unsettled::Moving(format!(
        "{} kept changing at {} while the account was read ({} reads in a row differed), so what is free is not known by this read: try again.",
        order.symbol,
        flow.name,
        READS_AGAIN + 1
    ))))
}

/// The account's positions and open orders read again into `held`, as its check reads them.
async fn holdings_again(
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    mode: Mode,
    order: &Order,
    held: &Arc<Held>,
) -> Result<Result<(), Refusal>, String> {
    let again = Arc::new(Held::default());
    again.allow_reads();
    again.skip_spec();
    // A sale sized from what this read finds is still to be sized.
    if held.sized_later() && order.qty.is_none() {
        again.size_later();
    }
    if held.stock_send() {
        again.for_stock_send();
    }
    if let Some(p) = held.pin_handle() {
        again.set_pin(p);
    }
    let seeded = held.seeded();
    again.write(|h| h.seeded = seeded);
    if let Some(p) = held.press.get() {
        let _ = again.press.set(Press {
            all_new: true,
            ..*p
        });
    }
    let r = check(flow, broker, mode, order, &again).await?;
    if r.is_ok() {
        let (positions, open) = again.positions_and_open();
        let stocks = again.data.lock().expect("broker held").stocks.take();
        held.write(|h| {
            h.positions = positions;
            h.open = open;
            h.stocks = stocks;
        });
    }
    Ok(r)
}

/// An opening futures order against the contracts cap; None for any other asset.
/// The open count is the account's: this symbol after the order, and every other
/// futures symbol at its worst with what already works on it.
fn contracts_for(
    flow: &Flow,
    order: &Order,
    s: &Standing,
    held: &Held,
    own: &[OrderRow],
    caps: &Caps,
) -> Result<Option<Contracts>, String> {
    if order.asset != Asset::Future {
        return Ok(None);
    }
    let cap = caps.futures.ok_or("futures are not offered here")?;
    let q = order
        .qty
        .as_deref()
        .and_then(units)
        .ok_or("a futures order is by contracts")?;
    if q <= 0 || q % 1_000_000_000 != 0 {
        return Err("a futures order is by whole contracts".into());
    }
    let (dir, working) = match order.side {
        Side::Buy => (
            1,
            s.buying
                .ok_or("a working buy's contracts are not known, so the open contracts are not")?,
        ),
        Side::Sell => (-1, s.selling),
    };
    let mut open_after = (s.long - s.short + dir * (working + q)).abs();
    let (positions, open) = held.positions_and_open();
    let mut others = std::collections::BTreeSet::new();
    others.extend(
        positions
            .iter()
            .filter(|p| p.asset == Asset::Future)
            .map(|p| p.symbol.clone()),
    );
    others.extend(
        open.iter()
            .filter(|o| o.asset == Asset::Future && !o.ended)
            .map(|o| o.symbol.clone()),
    );
    others.extend(
        own.iter()
            .filter(|r| r.order.asset == Asset::Future && r.order.account == order.account)
            .map(|r| r.order.symbol.clone()),
    );
    others.remove(&order.symbol);
    for symbol in others {
        let other = Order {
            symbol,
            side: Side::Sell,
            ..order.clone()
        };
        let unknown = || {
            format!(
                "a working order's contracts in {} are not known, so the open contracts are not",
                other.symbol
            )
        };
        let o = standing(flow, &other, &positions, &open, own).map_err(|_| unknown())?;
        let net = o.long - o.short;
        let buying = o.buying.ok_or_else(unknown)?;
        open_after += (net + buying).abs().max((net - o.selling).abs());
    }
    let c = Contracts {
        order: q,
        open_after,
    };
    match c.over(cap) {
        Some(w) => Err(w),
        None => Ok(Some(c)),
    }
}

/// How long the averaging-down check waits for a quote: the mode's other Sends, exits too, wait
/// their turn behind the Send that asks.
const GUARD_QUOTE_WITHIN: Duration = Duration::from_secs(2);

/// The stock held, priced as it trades now (Traded::price) for the averaging-down check: by the
/// quote its session was checked on, by the order's own, or by one asked here where those give no
/// price. The price in the positions read is the last resort: before and after hours it can be
/// the regular session's.
async fn guard_now<B: Broker + ?Sized>(
    store: &store::Store,
    broker: &B,
    order: &Order,
    held: &Held,
    session_price: Option<f64>,
    quote: Option<&Quote>,
    now: Now<'_>,
) -> crate::ticket_guard::PositionGuard {
    let mut pos = held.guard();
    let checked = order.side == Side::Buy
        && pos.fresh
        && pos.held_qty > 0.0
        && pos.avg_cost.is_some()
        && !held.pressed()
        && crate::ticket_guard::load(store).is_ok_and(|c| c.no_avg_down);
    if !checked {
        return pos;
    }
    let price = |t: Traded| {
        let at = now();
        t.price(|ms| fresh_at(ms, at))
    };
    let own = quote.map(|q| Traded {
        last: q.last,
        bid: q.bid,
        ask: q.ask,
        quote_ms: q.at_ms,
        trade_ms: None,
    });
    let mut px = session_price.or_else(|| own.and_then(price));
    if px.is_none() {
        // Given up on, the read lets go of its turn at Schwab: the next one asks at once.
        let asked = tokio::time::timeout(GUARD_QUOTE_WITHIN, broker.traded(&order.symbol)).await;
        px = asked.ok().flatten().and_then(price);
    }
    pos.current_price = px.or(pos.current_price);
    pos
}

/// The ticket guards for an opening order; a short's stop sits above its entry.
fn opening_risk(
    store: &store::Store,
    order: &Order,
    stop: Option<&str>,
    pos: &crate::ticket_guard::PositionGuard,
    entry: Option<f64>,
    risk: &crate::ticket_guard::RiskFacts,
    pressed: bool,
) -> Result<(), String> {
    use crate::ticket_guard::{check_buy_risk, check_day, validate_stop};
    // A pad key buys as it is pressed (Jeszie, 2026-12-28): it plans no stop, and averaging down
    // does not refuse it. Both guards are for the orders made by hand.
    if order.side == Side::Buy && pressed {
        return match stop {
            Some(_) => check_buy_risk(store, &order.symbol, stop, None, entry, risk),
            None => check_day(store, risk),
        };
    }
    if order.side == Side::Buy {
        return check_buy_risk(store, &order.symbol, stop, Some(pos), entry, risk);
    }
    if let (Some(s), Some(e)) = (validate_stop(stop)?, entry)
        && e.is_finite()
        && e > 0.0
        && s <= e
    {
        return Err("Refused: SELL stop must be above the entry price (Ticket guards).".into());
    }
    check_buy_risk(store, &order.symbol, stop, None, None, risk)
        .map_err(|e| e.replace("BUY", "SELL"))
}

fn side_word(side: Side) -> &'static str {
    match side {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
    }
}

fn closed_warning(now: DateTime<Utc>) -> String {
    let (d, t) = calendar::ny(now);
    let when = if calendar::is_trading_day(d) && t < calendar::open_time() {
        "today's".to_string()
    } else {
        match calendar::next_trading_day(d) {
            Some(n) => format!("{}'s", n.format("%a %-d %b")),
            None => "the next".to_string(),
        }
    };
    format!(
        "The market is closed: this waits for {when} 9:30 open and then fills at the market price, real money."
    )
}

const ONE: i128 = 1_000_000_000;

/// The percent of a ticket that gives one, in billionths: more than 0, at most 100.
fn percent_of(text: &str, order: &Order) -> Result<i128, String> {
    if order.qty.is_some() || order.notional.is_some() {
        return Err("Give one size: shares, dollars or a percent. Nothing was held.".into());
    }
    if order.asset == Asset::Future {
        return Err("A futures order is by contracts, not a percent. Nothing was held.".into());
    }
    units(text)
        .filter(|p| *p > 0 && *p <= 100 * ONE)
        .ok_or_else(|| {
            format!("A percent is more than 0 and at most 100, not {text}. Nothing was held.")
        })
}

async fn spec_only(
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    mode: Mode,
    order: &Order,
) -> Result<Result<(), Refusal>, String> {
    check(flow, broker, mode, order, &Arc::new(Held::default())).await
}

/// A percent buy's dollars, cut to the cent, and the words of how they were made.
fn buying_share(flow: &Flow, held: &Held, pct: i128) -> Result<(i128, String), String> {
    let bp = held
        .account()
        .and_then(|a| units(&a.buying_power))
        .filter(|b| *b > 0)
        .ok_or_else(|| {
            format!(
                "{}'s buying power did not read: a percent buy needs it. Nothing was held.",
                flow.name
            )
        })?;
    let y = bp * pct / (100 * ONE) / 10_000_000 * 10_000_000;
    let said = format!(
        "{}% of buying power {} = {}",
        units_text(pct),
        dollars_words(&units_text(bp)),
        dollars_words(&units_text(y))
    );
    Ok((y, said))
}

/// The price a size is made from: the order's limit, or the quote it was given.
fn size_price(order: &Order) -> Option<i128> {
    if order.limit {
        order.limit_price.as_deref()
    } else {
        order.ref_price.as_deref()
    }
    .and_then(units)
    .filter(|p| *p > 0)
}

/// Fixes a percent order's size from this Preview's own read: a buy is that share of
/// buying power, a sale that share of the shares free to sell. Returns the Preview's line.
#[allow(clippy::too_many_arguments)]
async fn by_percent(
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    mode: Mode,
    caps: &Caps,
    order: &mut Order,
    pct: i128,
    held: &Held,
    own: &[OrderRow],
    quote: &mut Option<Quote>,
    now: Now<'_>,
) -> Result<String, String> {
    let x = units_text(pct);
    let line = match order.side {
        Side::Buy => {
            let (y, said) = buying_share(flow, held, pct)?;
            if caps.dollars && !order.limit {
                if y <= 0 {
                    return Err(format!("{said}: nothing to buy. Nothing was held."));
                }
                order.notional = Some(units_text(y));
                said
            } else {
                let price = size_price(order).ok_or_else(|| {
                    format!(
                        "{said}: a price for {} is needed to make it whole shares ({NO_FRESH_PRICE}). Nothing was held.",
                        order.symbol
                    )
                })?;
                let n = y / price;
                let at = dollars_words(&units_text(price));
                if n == 0 {
                    return Err(format!(
                        "{said}: under one share at {at}, nothing to buy. Nothing was held."
                    ));
                }
                order.qty = Some(n.to_string());
                format!(
                    "{said} = {n} shares at {at} ({} takes whole shares here)",
                    flow.name
                )
            }
        }
        Side::Sell => {
            let (positions, open) = held.positions_and_open();
            let s = standing(flow, order, &positions, &open, own)
                .map_err(|e| format!("{e}. Nothing was held."))?;
            let free = (s.long - s.selling).max(0);
            let exact = free * pct / (100 * ONE);
            let whole = exact - exact % ONE;
            let step = 10i128.pow(9 - caps.places.min(9));
            let mut m = exact - exact % step;
            let mut not_taken = None;
            if m != whole {
                // A fraction is priced from a quote of its own; rounded to whole shares it
                // keeps the quote it had.
                let before = (quote.clone(), order.ref_price.clone());
                order.qty = Some(units_text(m));
                if caps.quoted {
                    *quote = quote_for(&**broker, mode, order, false, now).await;
                    order.ref_price = sale_price(&**broker, mode, order, quote.as_ref()).await;
                }
                if let Err(r) = spec_only(flow, broker, mode, order).await? {
                    not_taken = Some(match r {
                        Refusal::Spec(w) | Refusal::Read(w) | Refusal::Rule(w) => w,
                    });
                    m = whole;
                    (*quote, order.ref_price) = before;
                }
            }
            if m <= 0 {
                return Err(match not_taken {
                    Some(w) => format!(
                        "{x}% of {} free shares is {} shares, which {} does not take ({w}); under one share it is nothing to sell. Nothing was held.",
                        units_text(free),
                        units_text(exact - exact % step),
                        flow.name
                    ),
                    None => format!(
                        "{x}% of {} free shares rounds to nothing to sell. Nothing was held.",
                        units_text(free)
                    ),
                });
            }
            order.qty = Some(units_text(m));
            let mut said = format!(
                "{x}% of {} free = {} shares",
                units_text(free),
                units_text(m)
            );
            if m < exact {
                said.push_str(&format!(
                    " ({} rounded down to what {} takes)",
                    units_text(exact),
                    flow.name
                ));
            }
            said
        }
    };
    spec_only(flow, broker, mode, order)
        .await?
        .map_err(|r| spec_words(flow, r))?;
    Ok(line)
}

/// A crypto order given in dollars or a percent, fixed to coins here from this Preview's own read
/// and never sized again at its Send: a buy of those dollars or that share of buying power, a sale
/// of that share of the coins free to sell or of those dollars, at the limit or the quote, rounded
/// down to the coin's step. Returns the Preview's line. Coin details kept from an earlier read
/// that refuse it are read once more, and it is sized again on those.
#[allow(clippy::too_many_arguments)]
async fn coins_of(
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    mode: Mode,
    caps: &Caps,
    order: &mut Order,
    pct: Option<i128>,
    held: &Arc<Held>,
    own: &[OrderRow],
) -> Result<String, String> {
    let before = order.clone();
    // Only a refusal the coin's details decide reads them again, and once.
    match coins_sized(flow, broker, mode, caps, order, pct, held, own).await {
        Err(Unsized::Details(_)) if held.coin_cached() => {
            *order = before;
            held.write(|h| h.coin_again = true);
            // Only the coin's details are taken from this read: the holdings stay the settled ones.
            let settled = held.positions_and_open();
            let read = check(flow, broker, mode, order, held).await?;
            held.write(|h| (h.positions, h.open) = settled);
            read.map_err(|r| refusal_words(flow, mode, r))?;
            coins_sized(flow, broker, mode, caps, order, pct, held, own)
                .await
                .map_err(Unsized::words)
        }
        other => other.map_err(Unsized::words),
    }
}

/// Why no size in coins was made: what the coin's details decide (its step, its terms), or
/// anything else.
enum Unsized {
    Details(String),
    Other(String),
}

impl Unsized {
    fn words(self) -> String {
        match self {
            Unsized::Details(w) | Unsized::Other(w) => w,
        }
    }
}

impl From<String> for Unsized {
    fn from(w: String) -> Self {
        Unsized::Other(w)
    }
}

#[allow(clippy::too_many_arguments)]
async fn coins_sized(
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    mode: Mode,
    caps: &Caps,
    order: &mut Order,
    pct: Option<i128>,
    held: &Held,
    own: &[OrderRow],
) -> Result<String, Unsized> {
    let step = held
        .coin_step()
        .filter(|s| *s > 0)
        .unwrap_or_else(|| 10i128.pow(9 - caps.places.min(9)));
    let price = size_price(order);
    let symbol = order.symbol.clone();
    let priced = |said: &str| {
        price.ok_or_else(|| {
            format!(
                "{said}: a price for {symbol} is needed to make it coins ({NO_FRESH_PRICE}): use a limit, or a size in coins. Nothing was held."
            )
        })
    };
    let (coins, said) = match (order.side, pct, order.notional.as_deref()) {
        (Side::Buy, Some(p), _) => {
            let (y, said) = buying_share(flow, held, p)?;
            let at = priced(&said)?;
            (y * ONE / at, format!("{said} at ${}", units_text(at)))
        }
        (Side::Sell, Some(p), _) => {
            let (positions, open) = held.positions_and_open();
            let s = standing(flow, order, &positions, &open, own)
                .map_err(|e| format!("{e}. Nothing was held."))?;
            let free = (s.long - s.selling).max(0);
            (
                free * p / (100 * ONE),
                format!("{}% of {} free", units_text(p), units_text(free)),
            )
        }
        (_, None, Some(n)) => {
            let y = units(n).filter(|y| *y > 0).ok_or_else(|| {
                format!("A dollar amount is more than 0, not {n}. Nothing was held.")
            })?;
            let said = dollars_words(n);
            let at = priced(&said)?;
            (y * ONE / at, format!("{said} at ${}", units_text(at)))
        }
        _ => {
            return Err(Unsized::Other(
                "Give one size: coins, dollars or a percent. Nothing was held.".into(),
            ));
        }
    };
    let made = coins - coins % step;
    if made <= 0 {
        let w = format!(
            "{said} is under this coin's least step of {}: nothing to {}. Nothing was held.",
            units_text(step),
            order.side.word()
        );
        return Err(if coins > 0 {
            Unsized::Details(w)
        } else {
            Unsized::Other(w)
        });
    }
    let coins = made;
    order.qty = Some(units_text(coins));
    order.notional = None;
    let line = format!("{said} = {} {}", units_text(coins), order.symbol);
    // The size made is checked against the broker's spec, from the coin details this read kept.
    let spec = Arc::new(Held::default());
    spec.write(|d| d.coin = held.data.lock().expect("broker held").coin.clone());
    match check(flow, broker, mode, order, &spec).await? {
        Ok(()) => Ok(line),
        Err(r) => {
            let details = matches!(r, Refusal::Spec(_))
                && spec.data.lock().expect("broker held").details_refused;
            let w = spec_words(flow, r);
            Err(if details {
                Unsized::Details(w)
            } else {
                Unsized::Other(w)
            })
        }
    }
}

type Now<'a> = &'a (dyn Fn() -> DateTime<Utc> + Send + Sync);

/// The newest quote with a time of its own for an order that is priced from one (or a limit that
/// follows it), whatever its age. One dated ahead of the clock says nothing of now.
async fn quote_for<B: Broker + ?Sized>(
    broker: &B,
    mode: Mode,
    order: &Order,
    follows: bool,
    now: Now<'_>,
) -> Option<Quote> {
    let quoted = |c: Caps| c.quoted || (c.crypto && order.asset == Asset::Crypto);
    if !broker.caps(mode).is_some_and(quoted) || !(order.needs_quote() || follows) {
        return None;
    }
    let instrument = Instrument {
        symbol: order.symbol.clone(),
        asset: order.asset,
    };
    let dated = |q: &Quote| {
        let at = now();
        q.at_ms
            .is_some_and(|t| t <= at.timestamp_millis() || fresh_at(t, at))
    };
    let q = broker.quote(mode, &instrument, order.side).await;
    if let Some(q) = q.filter(dated) {
        return Some(q);
    }
    let q = broker.quote_any(mode, &instrument, order.side).await;
    q.filter(dated)
}

/// A price for a sale's size checks where no quote with its own time came: at a broker that opens
/// no short a sale only reduces, so any real-time quote serves (it prices nothing that opens).
async fn sale_price<B: Broker + ?Sized>(
    broker: &B,
    mode: Mode,
    order: &Order,
    fresh: Option<&Quote>,
) -> Option<String> {
    if let Some(q) = fresh {
        return Some(q.price.clone());
    }
    let caps = broker.caps(mode)?;
    // A coin is never shorted: its sale only reduces wherever its stocks may short.
    let coin = caps.crypto && order.asset == Asset::Crypto;
    if !(caps.quoted || coin)
        || (caps.shorts && !coin)
        || order.side != Side::Sell
        || !order.needs_quote()
    {
        return None;
    }
    let instrument = Instrument {
        symbol: order.symbol.clone(),
        asset: order.asset,
    };
    broker
        .quote_any(mode, &instrument, order.side)
        .await
        .map(|q| q.price)
}

async fn identify_read<B: Broker + ?Sized + 'static>(
    flow: &'static Flow,
    broker: &Arc<B>,
    mode: Mode,
    held: &Arc<Held>,
) -> Result<Result<(), Unnamed>, String> {
    let b = broker.clone();
    let h = held.clone();
    off_task(flow, move || b.identify(mode, &h)).await
}

/// Whether one of this ticket's own rows holds shares in the account `scope` names (None: not
/// known). Only a row proven to be elsewhere holds none: one kept for another account. A row
/// that kept no account holds shares only while it is a sale this run sent and has not read back.
/// `kept` is the row's kept key, Err when it could not be read.
pub fn holds_shares(
    binds: bool,
    scope: Option<&str>,
    kept: Result<Option<&str>, ()>,
    sent_unread_here: bool,
) -> bool {
    if !binds {
        return true;
    }
    let Ok(kept) = kept else { return true };
    match kept
        .map(|k| k.strip_prefix(EXIT_KEY).unwrap_or(k))
        .filter(|k| !k.is_empty())
    {
        Some(k) => scope.is_none_or(|s| s == k),
        None => sent_unread_here,
    }
}

/// This ticket's own rows counted against the account `key` names, each once: rows the broker
/// did not find there on two looks are left out, and at a broker that binds so is every row
/// proven to be another account's (holds_shares).
fn in_account(
    broker: &dyn Broker,
    store: &dyn HoldStore,
    mode: Mode,
    key: Option<&str>,
    own: Vec<OrderRow>,
) -> Vec<OrderRow> {
    let key = key.filter(|k| !k.is_empty());
    let gone = broker.gone(mode, key);
    let binds = broker.binds();
    let mut seen = std::collections::HashSet::new();
    own.into_iter()
        .filter(|r| seen.insert(r.order.client_ref.clone()))
        .filter(|r| !gone.contains(&r.order.client_ref))
        .filter(|r| {
            let kept = if binds {
                store.bound(mode, &r.preview_ref).map_err(|_| ())
            } else {
                Ok(None)
            };
            let unread = matches!(r.status.as_str(), "sending" | "unclear")
                || (r.status == "sent" && r.read_at.is_none());
            let here = unread
                && broker
                    .pins()
                    .is_some_and(|p| p.sent_here(mode, &r.preview_ref));
            let kept = kept.as_ref().map(|k| k.as_deref()).map_err(|_| ());
            holds_shares(binds, key, kept, here)
        })
        .collect()
}

/// What a Preview counts as this ticket's own in the account it read: held Previews, Sends not
/// answered yet, and sales listed before and missing from this list, which may still work and
/// hold their unfilled shares until known to have ended (one the list shows counts from it).
fn preview_rows(
    broker: &dyn Broker,
    store: &dyn HoldStore,
    mode: Mode,
    held: &Held,
    stamp: &str,
) -> anyhow::Result<Vec<OrderRow>> {
    let (_, open) = held.positions_and_open();
    let mut own = store.held(mode, stamp)?;
    own.extend(store.with(mode, "sending")?);
    own.extend(store.with(mode, "unclear")?);
    let sent = store.with(mode, "sent")?;
    store.note_listed(mode, &open, &sent, stamp);
    own.extend(sent.into_iter().filter(OrderRow::unresolved));
    Ok(in_account(
        broker,
        store,
        mode,
        held.bound().as_deref(),
        own,
    ))
}

/// What a Send counts as this ticket's own: earlier held Previews, Sends not answered yet and
/// sent rows not known to have ended, never itself.
fn send_rows(
    store: &dyn HoldStore,
    mode: Mode,
    row: &OrderRow,
    waiting_rows: &[OrderRow],
    open: &[RemoteOrder],
    stamp: &str,
) -> Result<Vec<OrderRow>, String> {
    let mut own: Vec<OrderRow> = waiting_rows
        .iter()
        .filter(|r| r.id < row.id)
        .cloned()
        .collect();
    for status in ["sending", "unclear"] {
        own.extend(store.with(mode, status).map_err(|e| e.to_string())?);
    }
    let sent = store.with(mode, "sent").map_err(|e| e.to_string())?;
    store.note_listed(mode, open, &sent, stamp);
    own.extend(sent.into_iter().filter(OrderRow::unresolved));
    own.retain(|r| r.id != row.id);
    Ok(own)
}

fn preview_refusal(flow: &Flow, mode: Mode, r: Refusal) -> ApiError {
    bad(refusal_words(flow, mode, r))
}

/// A refusal in words, a failed read said to be the account's.
fn refusal_words(flow: &Flow, mode: Mode, r: Refusal) -> String {
    match r {
        Refusal::Read(e) => format!("The {} account could not be read: {e}", mode.word()),
        r => spec_words(flow, r),
    }
}

/// The same for a check of the order's terms alone, where a failed read says itself what failed.
fn spec_words(flow: &Flow, r: Refusal) -> String {
    match r {
        Refusal::Spec(w) => format!("Not an order {} takes: {w}.", flow.name),
        Refusal::Read(e) | Refusal::Rule(e) => e,
    }
}

/// Why what is free to sell of a coin is not known after its sales were read again.
fn coin_unknown(symbol: &str, again: &ReadAgain) -> Option<String> {
    again.unread().then(|| again.words(symbol))
}

/// Why what is free to sell of a stock is not known after its sales were read again: each one
/// still not read back holds its shares. One lost on its way is not waited for (lost_words).
fn stock_unknown(
    order: &Order,
    held: &Held,
    own: &[OrderRow],
    again: &ReadAgain,
) -> Option<String> {
    let mut rows = unread_sales(order, held, own);
    rows.retain(|r| {
        ![&again.known, &again.lost]
            .iter()
            .any(|l| l.contains(&r.order.client_ref))
    });
    let many = |r: &OrderRow| r.order.qty.clone().unwrap_or_else(|| "some".into());
    let sizes: Vec<String> = rows.iter().map(many).collect();
    not_yet(&order.symbol, &sizes)
}

/// The earlier SELLs of these sizes that a sale waits for, in a trader's words; None with none.
fn not_yet(symbol: &str, sizes: &[String]) -> Option<String> {
    let (last, rest) = sizes.split_last()?;
    let which = match rest {
        [] => format!("SELL of {last} {symbol} is"),
        _ => format!("SELLs of {} and {last} {symbol} are", rest.join(", ")),
    };
    Some(format!(
        "Your earlier {which} not read back yet: try again in a few seconds."
    ))
}

/// A sale's account that did not settle, said at its Preview: nothing held.
fn unsettled_preview(flow: &Flow, mode: Mode, u: Unsettled) -> ApiError {
    match u {
        Unsettled::Moving(w) => bad(format!("{w} Nothing was held.")),
        Unsettled::Refused(r) => preview_refusal(flow, mode, r),
    }
}

/// A sale's account that did not settle, said at its Send: the Preview stays held.
fn unsettled_send(mode: Mode, u: Unsettled) -> String {
    match u {
        Unsettled::Moving(w) => w,
        Unsettled::Refused(Refusal::Read(e)) => {
            format!("The {} account could not be read: {e}.", mode.word())
        }
        Unsettled::Refused(Refusal::Spec(e) | Refusal::Rule(e)) => {
            format!("The account read again refused it: {e}")
        }
    }
}

/// Two prices are the same price, read as decimals.
fn same_price(a: &str, b: &str) -> bool {
    units(a).is_some_and(|x| units(b) == Some(x))
}

/// The answer to a page whose price is not the server's quote now: never repriced.
fn not_the_quote(symbol: &str, ours: Option<&Quote>) -> String {
    match ours {
        Some(q) => format!(
            "The page's price for {symbol} is not the quote now (${}, {}): preview again. Nothing was held.",
            q.price, q.src
        ),
        None => format!(
            "No real-time bid or ask for {symbol} to check the page's price against ({NO_FRESH_PRICE}): preview again. Nothing was held."
        ),
    }
}

const EXIT_WITH_A_BUY: &str = "A stop and target go only with a stock BUY that opens or adds.";

#[allow(clippy::too_many_arguments)]
pub async fn preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    peer: SocketAddr,
    b: PreviewBody,
    shows_fees: bool,
) -> Result<Json<Value>, ApiError> {
    let held = Arc::new(Held::default());
    preview_on(app, flow, broker, store, mode, peer, b, shows_fees, held).await
}

/// A Preview whose reads are kept in `held`.
#[allow(clippy::too_many_arguments)]
async fn preview_on<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    peer: SocketAddr,
    b: PreviewBody,
    shows_fees: bool,
    held: Arc<Held>,
) -> Result<Json<Value>, ApiError> {
    let Some(caps) = broker.caps(mode).filter(|_| store.on(mode)) else {
        return Err(bad(trading_off(flow, mode)));
    };
    let cid = format!("{}{}", (flow.client_prefix)(mode), random_hex(8));
    let percent = typed(b.percent.clone());
    let shown_as = typed(b.account_key.clone());
    if shown_as.is_some() && !broker.binds() {
        return Err(bad(format!("{} takes no account key.", flow.name)));
    }
    if shown_as.is_none() && broker.binds() {
        return Err(bad(format!(
            "This Preview does not say which account the screen showed: wait for the ticket to read the {} account, then preview again. Nothing was held.",
            flow.mode_name(mode)
        )));
    }
    let now_fn = || app.host.now();
    let clock: Now<'_> = &now_fn;
    let follows = b.follows_quote == Some(true) && b.order_type == "limit" && caps.quoted;
    let page_price = typed(b.quote_price.clone()).filter(|_| caps.quoted);
    let mut b = b;
    let exits = b.exit.take();
    let mut order = Order::read(b, cid).map_err(bad)?;
    if exits.is_some() {
        if !broker.takes_exits() {
            return Err(bad(format!(
                "No stop or target is watched for {} here: take it off this ticket. Nothing was held.",
                flow.name
            )));
        }
        if order.side != Side::Buy || order.asset != Asset::Stock {
            return Err(bad(format!("{EXIT_WITH_A_BUY} Nothing was held.")));
        }
    }
    let pct = match percent {
        Some(t) => Some(percent_of(&t, &order).map_err(bad)?),
        None => None,
    };
    if order.asset == Asset::Future && caps.futures.is_none() {
        return Err(bad(format!(
            "{} takes no futures here. Nothing was held.",
            flow.name
        )));
    }
    let crypto = order.asset == Asset::Crypto;
    if crypto {
        if !caps.crypto {
            return Err(bad(format!(
                "{} takes no crypto here. Nothing was held.",
                flow.name
            )));
        }
        // A coin buy always opens; a sale is checked again below once it is known to close.
        if order.side == Side::Buy && !store.crypto_on(mode) {
            return Err(bad(crypto_off(flow, mode)));
        }
        if order.session != Session::Regular {
            return Err(bad(
                "A crypto order has no session: it trades around the clock. Nothing was held.",
            ));
        }
    }
    // A coin is never shorted: a sale by count or by a share of the coins free only reduces, so
    // no bid is read for it and none can refuse it; the broker prices it.
    let unpriced = crypto && order.side == Side::Sell && order.notional.is_none();
    let mut quote = if unpriced {
        None
    } else {
        quote_for(&*broker, mode, &order, follows, clock).await
    };
    // A coin buy always opens: with no price at all nothing can be sized from it.
    if crypto && !order.limit && order.side == Side::Buy {
        spread_check(&order.symbol, quote.as_ref(), true).map_err(bad)?;
    }
    if (caps.quoted || crypto) && !unpriced {
        order.ref_price = sale_price(&*broker, mode, &order, quote.as_ref()).await;
    }
    if pct.is_some() || (crypto && order.notional.is_some()) {
        held.size_later();
    }
    check(flow, &broker, mode, &order, &held)
        .await
        .map_err(bad)?
        .map_err(|r| bad(spec_words(flow, r)))?;
    if order.side == Side::Sell && order.qty.is_none() && pct.is_none() && !crypto {
        return Err(bad(
            "Sell by shares: a dollar sale cannot be checked against the shares held.",
        ));
    }
    let now = app.host.now();
    let mut facts = vec![];
    if order.session != Session::Regular && pct.is_none() {
        outside_session(&order, now).map_err(bad)?;
    }
    held.allow_reads();
    check(flow, &broker, mode, &order, &held)
        .await
        .map_err(bad)?
        .map_err(|r| preview_refusal(flow, mode, r))?;
    let (chosen, first) = held.chosen_and_facts();
    order.account = chosen;
    facts.splice(0..0, first);
    // Which account these keys reach, before anything is counted against it. Any answer that
    // names one is compared; only a read that failed leaves an exit unchecked.
    let ident = if broker.binds() {
        Some(
            identify_read(flow, &broker, mode, &held)
                .await
                .map_err(bad)?,
        )
    } else {
        None
    };
    match &ident {
        Some(Err(Unnamed::NoClient(e))) => {
            return Err(bad(format!(
                "The {} account was not asked: {e}. Nothing was held.",
                flow.mode_name(mode)
            )));
        }
        Some(Err(Unnamed::Unkeyed(e))) => {
            return Err(bad(format!(
                "The {} account's answer named an account that could not be checked ({e}). Nothing was held.",
                flow.mode_name(mode)
            )));
        }
        Some(Ok(())) => {
            if let (Some(want), Some(read)) = (&shown_as, broker.shown(&held))
                && *want != read
            {
                return Err(bad(format!(
                    "The {} account is not the one the screen showed: look at the ticket again. Nothing was held.",
                    flow.mode_name(mode)
                )));
            }
        }
        _ => {}
    }
    let stamp = store::stamp(now);
    let mut own = preview_rows(&*broker, &*store, mode, &held, &stamp)?;
    let coin_sale = crypto && order.side == Side::Sell;
    let rows = |h: &Held| -> Result<Vec<OrderRow>, String> {
        preview_rows(&*broker, &*store, mode, h, &stamp).map_err(|e| e.to_string())
    };
    // A coin sale's free coins come from a bracketed read of its account; one by a share of them
    // is sized after this ticket's own sales the open list did not show are read again.
    let mut unknown = None;
    if coin_sale {
        bracket(flow, &broker, mode, &order, &held)
            .await
            .map_err(bad)?
            .map_err(|u| unsettled_preview(flow, mode, u))?;
        own = rows(&held).map_err(bad)?;
    }
    if pct.is_some() && (coin_sale || stock_unread(&order, &held, &own)) {
        let again = over_again(
            app, flow, &broker, &store, mode, &order, &held, &mut own, &rows, false,
        )
        .await
        .map_err(bad)?
        .map_err(|u| unsettled_preview(flow, mode, u))?;
        // A percent of a count not known is never taken of a smaller one.
        if !coin_sale && let Some(w) = stock_unknown(&order, &held, &own, &again) {
            held.write(|h| h.waits = true);
            let (positions, open) = held.positions_and_open();
            let s = standing(flow, &order, &positions, &open, &own)
                .map_err(|e| bad(format!("{e}. Nothing was held.")))?;
            return Err(bad(format!(
                "{w} Until then {} of {} held are free to sell. Nothing was held.",
                units_text((s.long - s.selling).max(0)),
                units_text(s.long)
            )));
        }
        if coin_sale {
            unknown = coin_unknown(&order.symbol, &again);
        }
    }
    let waits = |order: &Order, own: &[OrderRow]| {
        let now = app.host.now();
        match waits_for_positions(flow, &*broker, &*store, mode, order, &held, own, now) {
            Ok(None) => Ok(()),
            Ok(Some(w)) => {
                held.write(|h| h.waits = true);
                Err(bad(format!("{w} Nothing was held.")))
            }
            Err(e) => Err(bad(format!("{e}. Nothing was held."))),
        }
    };
    if pct.is_some() {
        waits(&order, &own)?;
    }
    let account_first = pct.is_some() && order.side == Side::Buy;
    if account_first {
        account_at_preview(flow, &broker, mode, &order, &held).await?;
    }
    if crypto && (pct.is_some() || order.notional.is_some()) {
        let line = coins_of(flow, &broker, mode, &caps, &mut order, pct, &held, &own)
            .await
            .map_err(|e| match &unknown {
                Some(w) => bad(format!("{e} {w}")),
                None => bad(e),
            })?;
        facts.push(line);
    } else if let Some(p) = pct {
        let line = by_percent(
            flow, &broker, mode, &caps, &mut order, p, &held, &own, &mut quote, clock,
        )
        .await
        .map_err(bad)?;
        facts.push(line);
    }
    let shorts = caps.shorts && !crypto;
    let (mut effect, mut standing) =
        exit_of(flow, &order, &held, &own, shorts).map_err(|e| bad(format!("{e}.")))?;
    // Before a sale is refused as over what is free, the sales that may hold its shares or coins
    // are read again (over_again).
    let mut unread = String::new();
    if matches!(effect, Effect::Over { .. }) && (coin_sale || stock_unread(&order, &held, &own)) {
        let again = over_again(
            app, flow, &broker, &store, mode, &order, &held, &mut own, &rows, false,
        )
        .await
        .map_err(bad)?
        .map_err(|u| unsettled_preview(flow, mode, u))?;
        (effect, standing) =
            exit_of(flow, &order, &held, &own, shorts).map_err(|e| bad(format!("{e}.")))?;
        if coin_sale {
            unknown = coin_unknown(&order.symbol, &again);
        } else if let Some(w) = stock_unknown(&order, &held, &own, &again) {
            held.write(|h| h.waits = true);
            unread = format!("{w} ");
        }
    }
    if matches!(effect, Effect::Exit) {
        waits(&order, &own)?;
    }
    // A buy that ends a short leaves fewer shares than it buys for a stop to sell.
    if exits.is_some() && (matches!(effect, Effect::Exit) || standing.short > 0) {
        return Err(bad(format!("{EXIT_WITH_A_BUY} Nothing was held.")));
    }
    let mut planned = None;
    let mut session_price = held.press_price();
    if held.pressed() && order.session != Session::Regular {
        outside_session(&order, now).map_err(bad)?;
    } else if order.session != Session::Regular && !matches!(effect, Effect::Over { .. }) {
        let (seen, price) = outside_checks(app, &broker, &order, now)
            .await
            .map_err(bad)?;
        facts.extend(seen);
        session_price = price;
    }
    // The live cap is read only for an order that opens or adds; an exit shows what was read.
    let cap_read = buy_cap(&*store, mode);
    let q = order.qty.as_deref().and_then(units).unwrap_or(0);
    let what = side_word(order.side);
    let lost = lost_words(&*store, mode, &order, &held.positions_and_open().1, &own);
    // What made a percent come out smaller is said.
    if pct.is_some() && !lost.is_empty() {
        facts.push(lost.trim().to_string());
    }
    let opening = match effect {
        Effect::Over { held, busy, free } => {
            let more = unknown.map(|w| format!(" {w}")).unwrap_or_default();
            return Err(bad(format!(
                "{unread}Over what is free to sell: {} held, {} working to sell or held by a Preview, {} free.{more}{lost} Nothing was held.",
                units_text(held),
                units_text(busy),
                units_text(free.max(0))
            )));
        }
        Effect::Exit => false,
        Effect::Opening => true,
    };
    // The crypto switch stops coin orders that open or add; a sale of coins held still goes.
    if opening && crypto && !store.crypto_on(mode) {
        return Err(bad(crypto_off(flow, mode)));
    }
    if opening {
        // An opening priced or sized from a quote is priced from the server's own, never repriced.
        if follows
            && !quote
                .as_ref()
                .zip(order.limit_price.as_deref())
                .is_some_and(|(q, l)| same_price(l, &q.price))
        {
            return Err(bad(not_the_quote(&order.symbol, quote.as_ref())));
        }
        if let Some(p) = &page_price
            && !quote.as_ref().is_some_and(|q| same_price(p, &q.price))
        {
            return Err(bad(not_the_quote(&order.symbol, quote.as_ref())));
        }
        if crypto && !order.limit {
            facts.push(spread_check(&order.symbol, quote.as_ref(), true).map_err(bad)?);
        }
        if !account_first {
            account_at_preview(flow, &broker, mode, &order, &held).await?;
        }
        if let Err(w) = contracts_for(flow, &order, &standing, &held, &own, &caps) {
            return Err(bad(format!("Not held: {w}.")));
        }
        if !order.limit && order.qty.is_some() && order.ref_price.is_none() {
            return Err(bad(if caps.quoted || crypto {
                format!(
                    "A market {what} by shares needs a quote price for {} to check against the cap ({NO_FRESH_PRICE}).",
                    order.symbol
                )
            } else {
                format!(
                    "A market {what} by shares has no price to check against the cap: use dollars or a limit."
                )
            }));
        }
        let a = held
            .account()
            .ok_or_else(|| bad(format!("The {} account could not be read.", mode.word())))?;
        let bp = units(&a.buying_power)
            .ok_or_else(|| bad(format!("{}'s buying power did not read.", flow.name)))?;
        let cost = order
            .cost()
            .ok_or_else(|| bad("The amount did not read."))?;
        let dollars = cap_read.clone().map_err(bad)?;
        let cap = most(mode, bp, dollars);
        let cost_words = dollars_words(&units_text(cost));
        if cost > cap {
            return Err(bad(format!(
                "This {what} comes to {cost_words}: over {}. Nothing was held.",
                cap_words(mode, cap, &a.buying_power, dollars)
            )));
        }
        if mode == Mode::Paper && cost > PAPER_NOTE_DOLLARS as i128 * 1_000_000_000 {
            facts.push("Over $5,000 in one order: check the size.".into());
        }
        facts.push(match quote.as_ref().filter(|_| !order.limit) {
            Some(q) => format!("Comes to about {cost_words} at ${} ({})", q.price, q.src),
            None => format!("Comes to {cost_words}"),
        });
        facts.push(cap_words(mode, cap, &a.buying_power, dollars).replacen("the cap of", "Cap", 1));
        facts.extend(held.after_cap());
        if let Some(asked) = &exits {
            let p = broker
                .exit_plan(mode, &order, asked, &held)
                .await
                .map_err(|w| bad(format!("{w} Nothing was held.")))?;
            // One stop on a ticket: the one that is watched is the one the guards check.
            if p.stop.is_some() {
                order.stop_price = p.stop.clone();
            }
            facts.extend(p.words.iter().cloned());
            planned = Some(p);
        } else if order.asset == Asset::Stock && order.side == Side::Buy {
            // A buy without a stop waits for no other, and is told what may happen to it.
            if broker.exit_settle(mode, &order, &held).await.is_err() {
                facts.push(format!(
                    "Your account holds less {0} than your old stop on it covers, and that stop is not closed yet: it may take the shares bought now for its own. In a few seconds it is closed.",
                    order.symbol
                ));
            }
        }
        let risk = risk_facts(
            app,
            flow,
            mode,
            &order,
            &a,
            &held,
            Some(cost as f64 / 1e9),
            quote.as_ref(),
        )
        .map_err(bad)?;
        let pos = guard_now(
            app.store(),
            &*broker,
            &order,
            &held,
            session_price,
            quote.as_ref(),
            clock,
        )
        .await;
        opening_risk(
            app.store(),
            &order,
            order.stop_price.as_deref(),
            &pos,
            order.entry(quote.as_ref(), &held.guard()),
            &risk,
            held.pressed(),
        )
        .map_err(bad)?;
    } else if order.side == Side::Buy {
        facts.push(format!(
            "Buys back {} of {} short ({} already working to buy)",
            units_text(q),
            units_text(standing.short),
            units_text(standing.buying.unwrap_or(0))
        ));
    } else {
        let (held_qty, busy) = (standing.long, standing.selling);
        let free = held_qty - busy;
        if let Some(qt) = &quote {
            let worth = q * units(&qt.price).unwrap_or(0) / 1_000_000_000;
            facts.push(format!(
                "Worth about {} at ${} ({})",
                dollars_words(&units_text(worth)),
                qt.price,
                qt.src
            ));
        }
        facts.push(format!(
            "Free to sell {} ({} held less {} working)",
            units_text(free),
            units_text(held_qty),
            units_text(busy)
        ));
    }
    facts.extend(
        quote
            .as_ref()
            .and_then(|q| old_quote_note(q, app.host.now())),
    );
    let closed = mode == Mode::Live && !order.limit && !crypto && !calendar::is_open(now);
    if closed {
        facts.push(closed_warning(now));
    }
    // A binding broker keeps the account's key on an opening, and EXIT_KEY and the key on an
    // exit, whose account is read for that alone; an exit is never held back by that read, so
    // one whose account cannot be read keeps EXIT_KEY alone. A row with none (NULL) was made
    // before Previews said which they were.
    let bound = if opening {
        broker.bound(&held)
    } else if broker.binds() {
        let key = match &ident {
            Some(Ok(())) => broker.bound(&held).unwrap_or_default(),
            _ => String::new(),
        };
        Some(format!("{EXIT_KEY}{key}"))
    } else {
        None
    };
    if broker.binds() && opening && bound.as_deref().is_none_or(str::is_empty) {
        return Err(bad(format!(
            "The {} account did not say which it is. Nothing was held.",
            flow.mode_name(mode)
        )));
    }
    // Checked only when the account was read: an exit whose read failed still goes, said so.
    let checked = bound
        .as_deref()
        .is_some_and(|k| !k.is_empty() && k != EXIT_KEY);
    let shown = broker.shown(&held).filter(|_| checked);
    if let (Some(want), Some(read)) = (&shown_as, &shown)
        && want != read
    {
        return Err(bad(format!(
            "The {} account is not the one the screen showed: look at the ticket again. Nothing was held.",
            flow.mode_name(mode)
        )));
    }
    // An opening priced or sized from a quote keeps that quote's time and source with its hold;
    // an exit goes at the limit confirmed, whatever any quote's age.
    let priced_from = opening
        && (caps.quoted || crypto)
        && (order.needs_quote()
            || follows
            || page_price.is_some()
            || (pct.is_some() && !order.limit));
    let priced = quote
        .as_ref()
        .filter(|_| priced_from)
        .and_then(|q| q.at_ms.map(|t| (t, q.src.clone())));
    let preview_ref = random_hex(16);
    let expires = store::stamp(now + HOLD_FOR);
    if let Some(keep) = planned.as_ref().and_then(|p| p.keep.as_deref()) {
        store.exit_keep(mode, &preview_ref, keep, &store::stamp(now), &expires)?;
    }
    // The switch is read in the hold's own transaction: off, nothing is held.
    let Some(id) = store.hold(
        mode,
        &NewOrder {
            preview_ref: preview_ref.clone(),
            order: order.clone(),
            created_at: store::stamp(now),
            expires_at: expires.clone(),
            bound: bound.clone(),
            quote: priced,
        },
    )?
    else {
        return Err(bad(off_words(flow, &*store, mode, order.asset, order.side)));
    };
    if let (Some(pins), Some(p)) = (broker.pins(), held.pin_handle()) {
        pins.keep(mode, &preview_ref, now, p);
    }
    if opening {
        crate::ticket_guard::save_stop(app.store(), &preview_ref, order.stop_price.as_deref())
            .map_err(bad)?;
    }
    if order.session != Session::Regular {
        facts.push(broker.session_words(order.session, now));
    } else if !crypto && !calendar::is_open(now) {
        facts.push(calendar::QUEUED_WORDS.to_string());
    }
    let words = order.words(flow, mode);
    app.log((flow.routes.preview)(mode), peer, &format!("held: {words}"));
    let mut out = json!({
        "ok": true,
        "mode": mode.word(),
        "ref": preview_ref,
        "account_id": order.account,
        "words": words,
        "facts": facts,
        "market_closed": closed,
        "expires_at": expires,
        "hold_for_s": HOLD_FOR.num_seconds(),
        "live": mode == Mode::Live,
        "cap": cap_read.unwrap_or(0),
        "terms": {
            "side": order.side.word(),
            "symbol": order.symbol,
            "qty": order.qty,
            "notional": order.notional,
            "order_type": if order.limit { "limit" } else { "market" },
            "limit_price": order.limit_price.as_ref().filter(|_| order.limit),
            "session": order.session.word(),
        },
        "src": format!("table {}, row {id} (held as previewed for 10 minutes)", (flow.table)(mode)),
    });
    if let Some(o) = out.as_object_mut() {
        o.retain(|k, _| !OWN_KEYS.contains(&k.as_str()) || flow.preview_keys.contains(&k.as_str()));
        if let Some(p) = planned {
            o.insert("exit".into(), p.json);
        }
        if let Some(t) = o
            .get_mut("terms")
            .and_then(Value::as_object_mut)
            .filter(|_| crypto)
        {
            t.insert("asset".into(), Value::String("crypto".into()));
        }
        // The account as the screen knows it, for an opening and for an exit whose account was
        // read; and whether it was read, so an exit not checked is never shown as checked.
        if broker.binds() {
            if let Some(k) = shown {
                o.insert("account_key".into(), Value::String(k));
            }
            o.insert("opening".into(), Value::Bool(opening));
            o.insert("account_checked".into(), Value::Bool(checked));
        }
        // A screen loaded before the fee line reads the old shape only: it is told nothing new.
        if shows_fees {
            let acct = held
                .account()
                .or_else(|| broker.last_account(mode).filter(|_| checked));
            let g = held.guard();
            let held_price = g.current_price.filter(|_| g.fresh && g.held_qty > 0.0);
            let fees = crate::fees::preview_keys(
                flow.name,
                &order,
                quote.as_ref(),
                acct.as_ref(),
                &format!("the {} account read", flow.mode_name(mode)),
                held_price,
                now,
            );
            o.extend(fees.into_iter().map(|(k, v)| (k.to_string(), v)));
        }
    }
    Ok(Json(out))
}

enum Fit {
    /// Cost, contracts and the read.
    Fits(Option<i128>, Option<Contracts>, Arc<Held>),
    NoLonger(String),
    Off,
}

/// What the broker's check said at the Send: a failed read stops this try with the Preview still
/// held, the rest end it.
fn no_fit(mode: Mode, r: Refusal) -> Result<Fit, String> {
    match r {
        Refusal::Read(e) => Err(format!(
            "The {} account could not be read: {e}.",
            mode.word()
        )),
        Refusal::Spec(e) | Refusal::Rule(e) => Ok(Fit::NoLonger(format!("{e} Nothing was sent."))),
    }
}

/// The Send's checks.
#[allow(clippy::too_many_arguments)]
async fn fits_now<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    store: &Arc<dyn HoldStore>,
    mode: Mode,
    row: &OrderRow,
    waiting_rows: &[OrderRow],
    read: Option<Arc<Held>>,
) -> Result<Fit, String> {
    let mut order = row.order.clone();
    let not_sent = |e: String| {
        Fit::NoLonger(format!(
            "{} Nothing was sent.",
            e.replacen("Not held:", "Not sent:", 1)
        ))
    };
    if order.session != Session::Regular {
        let now = app.host.now();
        if let Some(w) = order.session.not_now(now) {
            return Ok(Fit::NoLonger(format!("Not sent: {w}.")));
        }
        if let Err(e) = outside_session(&order, now) {
            return Ok(not_sent(e));
        }
    }
    let pin = broker.pins().and_then(|p| p.get(mode, &row.preview_ref));
    let want = if broker.binds() {
        store
            .bound(mode, &row.preview_ref)
            .map_err(|e| e.to_string())?
    } else {
        None
    };
    // A row that kept no checked account (made before Previews kept one, an old exit, or an exit
    // whose read failed) has nothing to compare an account with once its Preview's client is
    // gone: it waits for a new Preview, and nothing is asked.
    // A BUY kept from before goes on to its own refusal below (opening or cover, it never goes).
    let unchecked = want
        .as_deref()
        .is_none_or(|k| k.strip_prefix(EXIT_KEY).unwrap_or(k).is_empty())
        && !(want.is_none() && order.side == Side::Buy);
    if broker.binds() && pin.is_none() && unchecked {
        return Ok(Fit::NoLonger(format!(
            "This {} Preview kept no checked account, and the client it was made with is not kept (the service started again since): preview it again. Nothing was sent.",
            flow.mode_name(mode)
        )));
    }
    let crypto = order.asset == Asset::Crypto;
    let quoted = broker
        .caps(mode)
        .is_some_and(|c| c.quoted || (c.crypto && crypto));
    let now_fn = || app.host.now();
    // A coin is never shorted: its sale only reduces, so it asks for no quote here and goes at
    // the price its Preview checked.
    let coin_sale = crypto && order.side == Side::Sell;
    let quote = if coin_sale {
        None
    } else {
        quote_for(&**broker, mode, &order, false, &now_fn).await
    };
    // An exit keeps the price confirmed at its Preview for the broker's size checks unless a
    // fresh one came; an opening is priced from the newest quote, set again below once it is
    // known to open.
    if quoted
        && let Some(q) = &quote
        && (order.side == Side::Buy || quote_fresh(q, now_fn()))
    {
        order.ref_price = Some(q.price.clone());
    }
    // A press was read under this same turn a moment ago: what follows is checked on those reads,
    // and only what needs none is asked again.
    let pressed = read.is_some();
    let held = read.unwrap_or_else(|| {
        let held = Held::default();
        held.allow_reads();
        held.skip_spec();
        if !crypto {
            held.for_stock_send();
        }
        Arc::new(held)
    });
    // The Preview's own client, when this run made it: new keys since are not used.
    if let Some(p) = pin {
        held.set_pin(p);
        held.write(|h| h.seeded = true);
    }
    let checks = if pressed {
        Arc::new(Held::default())
    } else {
        held.clone()
    };
    if let Err(r) = check(flow, broker, mode, &order, &checks).await? {
        return no_fit(mode, r);
    }
    if !on_for(&**store, mode, order.asset, order.side) {
        return Ok(Fit::Off);
    }
    // A coin sale's free coins come from a bracketed read; one that does not settle stops with
    // its Preview still held.
    if coin_sale && let Err(u) = bracket(flow, broker, mode, &order, &held).await? {
        return Err(unsettled_send(mode, u));
    }
    let (_, open) = held.positions_and_open();
    let stamp = stamp_now(app);
    let own = send_rows(&**store, mode, row, waiting_rows, &open, &stamp)?;
    let shorts = broker.caps(mode).is_some_and(|c| c.shorts) && !crypto;
    let not_asked = |e: String| format!("The {} account was not asked: {e}", flow.mode_name(mode));
    // Counted against the account this Preview was made in: a Send that reaches another is
    // refused below. One that kept no account goes in the account read now, so counts its rows.
    // The account is read once for this Send.
    let kept_scope = want
        .as_deref()
        .map(|k| k.strip_prefix(EXIT_KEY).unwrap_or(k))
        .filter(|k| !k.is_empty())
        .map(str::to_string);
    let mut named = (pressed && broker.bound(&held).is_some()).then_some(Ok(()));
    let scope = match kept_scope {
        Some(k) => Some(k),
        None if broker.binds() => {
            let n = identify_read(flow, broker, mode, &held).await?;
            let s = match &n {
                Ok(()) => broker.bound(&held),
                Err(Unnamed::NoClient(e)) => return Err(not_asked(e.clone())),
                Err(_) => None,
            };
            named = Some(n);
            s
        }
        None => None,
    };
    let scope = scope.as_deref();
    let mut own = in_account(&**broker, &**store, mode, scope, own);
    let no_longer =
        |e: String| Fit::NoLonger(format!("This sale no longer fits: {e}. Nothing was sent."));
    // A coin sale that does not fit by this read stops with its Preview still held: only the
    // broker refusing the order itself spends it.
    let (mut effect, mut standing) = match exit_of(flow, &order, &held, &own, shorts) {
        Ok(e) => e,
        Err(e) if coin_sale => return Err(format!("This sale does not fit by this read: {e}.")),
        Err(e) => return Ok(no_longer(e)),
    };
    // Before that, the sales that may hold its shares or coins are read again (over_again).
    if matches!(effect, Effect::Over { .. }) && (coin_sale || stock_unread(&order, &held, &own)) {
        let rows = |h: &Held| -> Result<Vec<OrderRow>, String> {
            let (_, open) = h.positions_and_open();
            let r = send_rows(&**store, mode, row, waiting_rows, &open, &stamp_now(app))?;
            Ok(in_account(&**broker, &**store, mode, scope, r))
        };
        let again = over_again(
            app, flow, broker, store, mode, &order, &held, &mut own, &rows, true,
        )
        .await?
        .map_err(|u| unsettled_send(mode, u))?;
        (effect, standing) = match exit_of(flow, &order, &held, &own, shorts) {
            Ok(e) => e,
            Err(e) if !coin_sale => return Ok(no_longer(e)),
            Err(e) => return Err(format!("This sale does not fit by this read: {e}.")),
        };
        // A stock sale over what is known to be free ends below, as one with nothing unread.
        if !coin_sale
            && matches!(effect, Effect::Over { .. })
            && let Some(w) = stock_unknown(&order, &held, &own, &again)
        {
            return Err(w);
        }
        if let Effect::Over { held, busy, free } = effect
            && coin_sale
        {
            let more = coin_unknown(&order.symbol, &again)
                .map(|w| format!(" {w}"))
                .unwrap_or_default();
            return Err(format!(
                "This sale does not fit by this read: {} held, {} working to sell or held by another Preview, {} free.{more}",
                units_text(held),
                units_text(busy),
                units_text(free.max(0))
            ));
        }
    }
    if matches!(effect, Effect::Exit)
        && let Some(w) = waits_for_positions(
            flow,
            &**broker,
            &**store,
            mode,
            &order,
            &held,
            &own,
            app.host.now(),
        )?
    {
        return Err(w);
    }
    let mut session_price = held.press_price();
    if order.session != Session::Regular && !pressed && !matches!(effect, Effect::Over { .. }) {
        match outside_checks(app, broker, &order, app.host.now()).await {
            Ok((_, price)) => session_price = price,
            Err(e) => return Ok(not_sent(e)),
        }
    }
    // A binding broker's key: EXIT_KEY and the account's for a Preview made as an exit, the
    // account's for one made as opening, empty for an exit made before exits kept theirs,
    // none (NULL) for one made before Previews said which.
    let made_before = broker.binds() && want.is_none();
    let kept_exit = want
        .as_deref()
        .and_then(|k| k.strip_prefix(EXIT_KEY))
        .map(str::to_string);
    let want = want.filter(|k| !k.is_empty() && !k.starts_with(EXIT_KEY));
    let kept = want.as_deref().or(kept_exit.as_deref()).unwrap_or("");
    if !kept.is_empty() && !broker.bound_current(kept) {
        return Ok(Fit::NoLonger(
            "This Preview was made before the service started again: preview it again. Nothing was sent.".into(),
        ));
    }
    match effect {
        // Previewed as opening, its account checks were made; as an exit now they are not.
        Effect::Exit if want.is_some() => {
            return Ok(Fit::NoLonger(format!(
                "This {} was previewed as one that opens and now only closes: preview it again. Nothing was sent.",
                side_word(order.side)
            )));
        }
        // What it was previewed as is not known: a BUY may have opened, so it is not taken for a cover.
        Effect::Exit if made_before && order.side == Side::Buy => {
            return Ok(Fit::NoLonger(
                "This BUY was previewed before the ticket kept whether it opens: preview it again. Nothing was sent.".into(),
            ));
        }
        // An exit goes only in the account it was previewed in: elsewhere it is not that exit.
        // Any answer that names an account is compared. Through the Preview's own client a read
        // that failed still lets it go; with no such client (the service started again) an
        // account not confirmed now waits for a Preview that checks it.
        Effect::Exit if broker.binds() && !made_before => {
            let kept = kept_exit.clone().unwrap_or_default();
            let named = match named {
                Some(n) => n,
                None => identify_read(flow, broker, mode, &held).await?,
            };
            let other = || {
                Ok(Fit::NoLonger(format!(
                    "The {} account is not the one this Preview was made in. Nothing was sent.",
                    flow.mode_name(mode)
                )))
            };
            let unconfirmed = || {
                Ok(Fit::NoLonger(format!(
                    "The {} account could not be checked since the service started again: preview it again. Nothing was sent.",
                    flow.mode_name(mode)
                )))
            };
            return match named {
                Err(Unnamed::NoClient(e)) => Err(not_asked(e)),
                Ok(()) if kept.is_empty() => {
                    if !held.seeded() {
                        return unconfirmed();
                    }
                    // Found now: its shares count in that account from here on.
                    if let Some(k) = broker.bound(&held) {
                        store.rebind_exit(mode, &row.preview_ref, &k).map_err(|e| {
                            format!("The store did not keep this sale's account: {e}")
                        })?;
                    }
                    Ok(Fit::Fits(None, None, held))
                }
                Ok(()) if broker.bound(&held).as_deref() == Some(kept.as_str()) => {
                    Ok(Fit::Fits(None, None, held))
                }
                Ok(()) => other(),
                Err(Unnamed::Unkeyed(e)) if held.seeded() => Err(format!(
                    "The {} account's answer named an account that could not be checked ({e})",
                    flow.mode_name(mode)
                )),
                Err(Unnamed::Unkeyed(_)) => unconfirmed(),
                Err(Unnamed::Unread(_)) if held.seeded() => Ok(Fit::Fits(None, None, held)),
                Err(Unnamed::Unread(_)) => unconfirmed(),
            };
        }
        Effect::Exit => return Ok(Fit::Fits(None, None, held)),
        Effect::Over { held, busy, free } => {
            return Ok(Fit::NoLonger(format!(
                "This sale no longer fits: {} held, {} working to sell or held by another Preview, {} free.{} Nothing was sent.",
                units_text(held),
                units_text(busy),
                units_text(free.max(0)),
                lost_words(&**store, mode, &order, &open, &own)
            )));
        }
        Effect::Opening if kept_exit.is_some() => {
            return Ok(Fit::NoLonger(format!(
                "This {} was previewed as one that only closes and now opens: preview it again. Nothing was sent.",
                side_word(order.side)
            )));
        }
        Effect::Opening => {}
    }
    if quoted {
        order.ref_price = quote.as_ref().map(|q| q.price.clone());
    }
    if crypto
        && !order.limit
        && let Err(w) = spread_check(&order.symbol, quote.as_ref(), false)
    {
        return Ok(Fit::NoLonger(w));
    }
    let list_unread = held.data.lock().expect("broker held").list_unread.clone();
    if let Some(e) = list_unread {
        return Err(format!("{}'s account list did not read: {e}", flow.name));
    }
    if !(pressed && held.account().is_some())
        && let Err(r) = account_read(flow, broker, mode, &order, &held).await?
    {
        return no_fit(mode, r);
    }
    if broker.binds() {
        let words = match (&want, broker.bound(&held)) {
            (Some(w), Some(h)) if *w == h => None,
            (None, _) => Some(format!(
                "This Preview keeps no {} account to check it against: preview it again. Nothing was sent.",
                flow.mode_name(mode)
            )),
            _ => Some(format!(
                "The {} account is not the one this Preview was made in. Nothing was sent.",
                flow.mode_name(mode)
            )),
        };
        if let Some(words) = words {
            return Ok(Fit::NoLonger(words));
        }
    }
    let what = side_word(order.side);
    let contracts = match broker.caps(mode) {
        Some(caps) => contracts_for(flow, &order, &standing, &held, &own, &caps),
        None => Err("futures are not offered here".into()),
    };
    let contracts = match contracts {
        Ok(c) => c,
        Err(w) => {
            return Ok(Fit::NoLonger(format!(
                "This {what} no longer fits: {w}. Nothing was sent."
            )));
        }
    };
    {
        let a = held
            .account()
            .ok_or_else(|| format!("The {} account could not be read.", mode.word()))?;
        let bp = units(&a.buying_power)
            .ok_or_else(|| format!("{}'s buying power did not read.", flow.name))?;
        let Some(cost) = order.cost() else {
            return Ok(Fit::NoLonger(format!(
                "This {what} no longer has a quote price for {} to check against the cap ({NO_FRESH_PRICE}). Nothing was sent.",
                order.symbol
            )));
        };
        let dollars = buy_cap(&**store, mode)?;
        let cap = most(mode, bp, dollars);
        if cost > cap {
            return Ok(Fit::NoLonger(format!(
                "This {what} no longer fits: {} against {}. Nothing was sent.",
                dollars_words(&units_text(cost)),
                cap_words(mode, cap, &a.buying_power, dollars)
            )));
        }
        let risk = risk_facts(
            app,
            flow,
            mode,
            &order,
            &a,
            &held,
            Some(cost as f64 / 1e9),
            quote.as_ref(),
        )?;
        let stop = app
            .store()
            .ticket_guard_stop(&row.preview_ref)
            .map_err(|e| e.to_string())?;
        let pos = guard_now(
            app.store(),
            &**broker,
            &order,
            &held,
            session_price,
            quote.as_ref(),
            &now_fn,
        )
        .await;
        if let Err(why) = opening_risk(
            app.store(),
            &order,
            stop.as_deref(),
            &pos,
            order.entry(quote.as_ref(), &held.guard()),
            &risk,
            held.pressed(),
        ) {
            return Ok(Fit::NoLonger(format!("{why} Nothing was sent.")));
        }
        Ok(Fit::Fits(Some(cost), contracts, held))
    }
}

pub async fn arm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    store: Arc<dyn HoldStore>,
    peer: SocketAddr,
    b: SendBody,
) -> Result<Json<Value>, ApiError> {
    // A confirm refused proves nothing of its Preview: what it is kept as, or no word at all.
    let off = || {
        bad(format!(
            "{} No confirm was given.",
            switched_off(flow, Mode::Live)
        ))
    };
    if !store.on(Mode::Live) {
        return Err(off());
    }
    let now = app.host.now();
    let until = store::stamp(now + ARM_FOR);
    match store.arm(Mode::Live, &b.preview_ref, &store::stamp(now), &until)? {
        // On here and off in the arm's own read: a crypto row whose own switch is off.
        None if store.on(Mode::Live) => {
            return Err(bad(format!(
                "{} No confirm was given.",
                crypto_off(flow, Mode::Live).replace(" Nothing was sent.", "")
            )));
        }
        None => return Err(off()),
        Some(false) => {
            return Err(match store.status(Mode::Live, &b.preview_ref) {
                Ok(Some((s, _))) if !NEVER_WENT.contains(&s.as_str()) => went(&s),
                _ => bad(ARM_MISSING),
            });
        }
        Some(true) => {}
    }
    app.log(flow.routes.arm, peer, "real-money confirm given");
    Ok(Json((flow.arm_json)(&until)))
}

pub const ENDED: &str = "Ended on the screen before Send: nothing was sent.";

/// Ends an unsent Preview of this ticket and mode, freeing what it held; it sends nothing.
pub async fn end<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    peer: SocketAddr,
    b: SendBody,
) -> Result<Json<Value>, ApiError> {
    if !store.end(mode, &b.preview_ref, ENDED, &stamp_now(app))? {
        return Err(bad(format!(
            "No Preview is held at {} with this ref: nothing ended.",
            flow.mode_name(mode)
        )));
    }
    app.log((flow.routes.end)(mode), peer, "preview ended, not sent");
    Ok(Json(
        json!({"ok": true, "words": "Preview ended: nothing was sent."}),
    ))
}

/// A Send refused before its take. "not_sent" is said only of a ref no later Send can change: a
/// held one is spent first, in one store write, and one already spent or ended keeps its words.
/// A ref taken by a Send is answered with the state it is kept in, never with "Nothing was sent".
fn refused(
    store: &dyn HoldStore,
    mode: Mode,
    preview_ref: &str,
    words: String,
    at: &str,
) -> ApiError {
    let unread = |e: anyhow::Error| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("What this Preview's Send did could not be read ({e}): look at the order."),
        )
    };
    for _ in 0..2 {
        match store.status(mode, preview_ref) {
            Ok(None) => {
                let other = [Mode::Paper, Mode::Live].into_iter().find(|m| {
                    *m != mode && store.status(*m, preview_ref).is_ok_and(|s| s.is_some())
                });
                return match other {
                    Some(m) => bad(format!(
                        "No {} Preview has this ref; it is a {} one: look at the order there.",
                        mode.word(),
                        m.word()
                    )),
                    // No row to prove it: absent, another ticket's, or a lookup that failed.
                    None => {
                        let why = words.trim().trim_end_matches("Nothing was sent.").trim();
                        bad(if why.is_empty() || words == NO_REF {
                            NO_REF_HERE.to_string()
                        } else {
                            format!("{why} {NO_REF_HERE}")
                        })
                    }
                };
            }
            Ok(Some((s, _))) if s == "previewed" => {
                match store.spend(mode, preview_ref, &words, at) {
                    Ok(true) => return bad(words).not_sent(),
                    Ok(false) => continue,
                    Err(e) => return unread(e),
                }
            }
            Ok(Some((s, kept))) if NEVER_WENT.contains(&s.as_str()) => {
                return bad(kept.unwrap_or(words)).not_sent();
            }
            Ok(Some((s, _))) => return went(&s),
            Err(e) => return unread(e),
        }
    }
    // Nothing proves what the ref is now, so no word that nothing went.
    let why = words.replace("Nothing was sent.", "");
    bad(format!(
        "{} Its state changed as it was read: look at the order.",
        why.trim()
    ))
}

/// A Send that stopped without spending its Preview: read back, "still held" only of one that is.
fn stopped(store: &dyn HoldStore, mode: Mode, preview_ref: &str, why: &str, now: &str) -> ApiError {
    let held = store
        .held(mode, now)
        .map(|v| v.iter().any(|r| r.preview_ref == preview_ref));
    if matches!(held, Ok(true)) {
        return bad(format!("{why}; the Preview is still held: send again.")).still_held();
    }
    match store.status(mode, preview_ref) {
        Ok(Some((s, _))) if s == "previewed" && held.is_err() => bad(format!(
            "{why}; whether its Preview is still held could not be read: look at the ticket."
        )),
        Ok(Some((s, _))) if s == "previewed" => bad(format!(
            "{why}; its Preview's 10 minutes are over: preview again."
        )),
        Ok(Some((s, kept))) if NEVER_WENT.contains(&s.as_str()) => {
            bad(kept.unwrap_or_else(|| format!("{why}."))).not_sent()
        }
        Ok(Some((s, _))) => went(&s),
        _ => bad(format!("{why}: look at the order.")),
    }
}

/// A ref a Send took already: its kept state, and never a word that nothing went.
fn went(state: &str) -> ApiError {
    bad(format!("{SPENT} (now {state}): look at the order.")).ref_state(state)
}

/// A Send refused before it reached the shared flow (the ticket's own first checks): waits for the
/// flow's turn so no earlier Send of this ref can still be taking it, then answers as `refused`.
pub async fn refuse_first(
    state: &FlowState,
    store: &dyn HoldStore,
    mode: Mode,
    preview_ref: &str,
    words: String,
    at: &str,
) -> ApiError {
    let Some(which) = turns_of_ref(store, mode, preview_ref) else {
        return refused(store, mode, preview_ref, words, at);
    };
    match state.take_turns(&which, Duration::from_secs(60)).await {
        Some(_turn) => refused(store, mode, preview_ref, words, at),
        None => busy(store, mode, preview_ref),
    }
}

/// The turns a Send of this ref takes: its own asset's while it is held. A ref no Send can take
/// any more (taken, spent, ended, or none here) takes none, since a ref never goes back to
/// held: its kept state answers at once, never after another asset's Send. A ref whose state
/// cannot be read takes both of its mode's.
fn turns_of_ref(store: &dyn HoldStore, mode: Mode, preview_ref: &str) -> Option<Vec<usize>> {
    if let Some(a) = asset_of(store, mode, preview_ref) {
        return Some(FlowState::turns_for(mode, Some(a)));
    }
    match store.status(mode, preview_ref) {
        Ok(Some((s, _))) if s == "previewed" => Some(FlowState::turns_for(mode, None)),
        Ok(_) => None,
        Err(_) => Some(FlowState::turns_for(mode, None)),
    }
}

/// The asset of a Preview held, read before its Send's turn: a ref's order never changes, so
/// this names the turn it is taken in. Its two minutes are judged after, with the turn held,
/// so no clock is read here. None when it is not held.
fn asset_of(store: &dyn HoldStore, mode: Mode, preview_ref: &str) -> Option<Asset> {
    store
        .held(mode, &store::stamp(chrono::DateTime::UNIX_EPOCH))
        .ok()?
        .iter()
        .find(|r| r.preview_ref == preview_ref)
        .map(|r| r.order.asset)
}

/// The flow's turn did not come: what the ref is kept as, and no word that nothing went.
fn busy(store: &dyn HoldStore, mode: Mode, preview_ref: &str) -> ApiError {
    match store.status(mode, preview_ref) {
        Ok(Some((s, _))) if !NEVER_WENT.contains(&s.as_str()) => went(&s),
        _ => ApiError::new(
            StatusCode::CONFLICT,
            "An earlier Send is still on its way, and this one may be it: look at the order before you preview again.",
        ),
    }
}

/// How long a press waits for room to read, and for the sale just before it to show in the
/// account; how often it looks for that sale, and for room.
const PRESS_WAITS: Duration = Duration::from_secs(5);
const PRESS_LOOKS_EVERY: Duration = Duration::from_millis(150);
const PRESS_ASKS_EVERY: Duration = Duration::from_millis(20);

/// One press of a pad key: this order's price, Preview, real-money confirm and Send in one request,
/// under one turn: presses go in the order they were made, each on what the one before it left. Its
/// account is read once for all of its checks. The press is the owner's word for all of them, and
/// it goes on by itself once asked, so a page that closes leaves nothing half done.
#[allow(clippy::too_many_arguments)]
pub async fn press<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    flow: &'static Flow,
    state: Arc<FlowState>,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    peer: SocketAddr,
    b: PressBody,
    any_source: bool,
    began: std::time::Instant,
) -> Result<Json<Value>, ApiError> {
    let asked = typed(b.account_id.clone());
    let id = typed(b.press_id.clone());
    if let Some(Err(before)) = id.as_deref().map(|id| state.take_press(id)) {
        let taken = "This press was taken already: look at the orders.";
        return before
            .map(Json)
            .ok_or_else(|| ApiError::new(StatusCode::CONFLICT, taken));
    }
    let line = state.line(mode, &b.symbol);
    tokio::spawn(async move {
        // While one of them waits with its turn let go, no later press on its stock passes it: a
        // buy never comes to a sale made before it.
        let _in_line = line.lock().await;
        let which = FlowState::turns_for(mode, Some(Asset::Stock));
        let (mut first_turn, mut again) = (None, false);
        let (turn, held, made, waited, priced) = 'made: loop {
            // The broker's pace is waited for with the turn let go: a stop's sale or a press on
            // another stock goes on meanwhile.
            let (turn, turn_at) = loop {
                let Some(turn) = state.take_turns(&which, Duration::from_secs(60)).await else {
                    return Err(nothing_sent("An earlier order is still on its way.".into()));
                };
                let at = *first_turn.get_or_insert_with(std::time::Instant::now);
                if at.elapsed() >= PRESS_WAITS || !broker.press_waits(mode, &b, again) {
                    break (turn, at);
                }
                drop(turn);
                tokio::time::sleep(PRESS_ASKS_EVERY).await;
            };
            let waited = began.elapsed().as_millis();
            if let Some(r) = typed(b.ends.clone()) {
                let ends = SendBody { preview_ref: r };
                end(&app, flow, store.clone(), mode, peer, ends).await.ok();
            }
            let limit = app.press_limit(&b, any_source).await;
            let (limit, price) = limit.map_err(nothing_sent)?;
            let priced = began.elapsed().as_millis();
            let body = b.clone().at(limit);
            let mut press = Press {
                price,
                has_exit: b.exit.is_some(),
                all_new: false,
            };
            loop {
                let held = Arc::new(Held::for_press(press));
                let (br, st, h) = (broker.clone(), store.clone(), held.clone());
                let made = preview_on(&app, flow, br, st, mode, peer, body.clone(), false, h);
                let e = match made.await {
                    Ok(Json(v)) => break 'made (turn, held, v, waited, priced),
                    Err(e) => e,
                };
                let (kept, waits) = {
                    let d = held.data.lock().expect("broker held");
                    (d.used_kept, d.waits)
                };
                if kept {
                    press.all_new = true;
                } else if waits && turn_at.elapsed() < PRESS_WAITS {
                    break;
                } else {
                    return Err(nothing_sent(e.1));
                }
            }
            drop(turn);
            again = true;
            tokio::time::sleep(PRESS_LOOKS_EVERY).await;
        };
        let checked = began.elapsed().as_millis();
        let Some(preview_ref) = made["ref"].as_str().map(str::to_string) else {
            return Err(nothing_sent("The checks of this order gave no ref.".into()));
        };
        let body = || SendBody {
            preview_ref: preview_ref.clone(),
        };
        let armed = if asked.is_some() && made["account_id"].as_str() != asked.as_deref() {
            Err("The order was not for the account picked.".to_string())
        } else if mode == Mode::Live {
            let armed = arm(&app, flow, store.clone(), peer, body()).await;
            armed.map(|_| ()).map_err(|e| e.1)
        } else {
            Ok(())
        };
        if let Err(why) = armed {
            end(&app, flow, store, mode, peer, body()).await.ok();
            return Err(nothing_sent(why));
        }
        let st = store.clone();
        let read = Some(held);
        let out =
            send_in_turn(&app, flow, state.clone(), broker, st, mode, peer, body(), turn, read)
                .await;
        let answered = began.elapsed().as_millis();
        app.log(
            (flow.routes.send)(mode),
            peer,
            &format!(
                "one press: its turn {waited} ms, priced {priced} ms, checked {checked} ms, answered {answered} ms"
            ),
        );
        match out {
            Ok(Json(mut v)) => {
                v["order"] = made["words"].clone();
                if let Some(id) = &id {
                    state.press_answered(id, &v);
                }
                Ok(Json(v))
            }
            // What a press could not send is ended, never left held for a later tap. Only an order
            // that never left can be ended.
            Err(e) => match end(&app, flow, store, mode, peer, body()).await {
                Ok(_) => Err(nothing_sent(
                    e.1.replace("; the Preview is still held: send again.", "."),
                )),
                Err(_) => Err(e),
            },
        }
    })
    .await
    .map_err(|_| {
        bad(format!(
            "The {} press stopped: look at the orders.",
            flow.name
        ))
    })?
}

pub(crate) fn nothing_sent(why: String) -> ApiError {
    let mut why = why.replace("Nothing was held.", "").trim().to_string();
    if !why.contains("Nothing was sent") {
        why.push_str(" Nothing was sent.");
    }
    bad(why).not_sent()
}

#[allow(clippy::too_many_arguments)]
pub async fn send<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    state: Arc<FlowState>,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    peer: SocketAddr,
    b: SendBody,
) -> Result<Json<Value>, ApiError> {
    // The turn first: with it held, no other Send can take this ref, so a refusal can prove nothing went.
    let Some(which) = turns_of_ref(&*store, mode, &b.preview_ref) else {
        let words = if store.on(mode) {
            NO_REF.into()
        } else {
            trading_off(flow, mode)
        };
        return Err(refused(
            &*store,
            mode,
            &b.preview_ref,
            words,
            &stamp_now(app),
        ));
    };
    let Some(turn) = state.take_turns(&which, Duration::from_secs(60)).await else {
        return Err(busy(&*store, mode, &b.preview_ref));
    };
    send_in_turn(app, flow, state, broker, store, mode, peer, b, turn, None).await
}

/// A Send with its turn taken. `read`: a press's own reads, made under that turn.
#[allow(clippy::too_many_arguments)]
async fn send_in_turn<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    state: Arc<FlowState>,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    peer: SocketAddr,
    b: SendBody,
    turn: Turns,
    read: Option<Arc<Held>>,
) -> Result<Json<Value>, ApiError> {
    let no = |w: String| refused(&*store, mode, &b.preview_ref, w, &stamp_now(app));
    let off = || no(trading_off(flow, mode));
    if !store.on(mode) {
        return Err(off());
    }
    let now = stamp_now(app);
    let held = store.held(mode, &now)?;
    let route = (flow.routes.send)(mode);
    // A refusal that ends this Preview: kept with it, logged and answered.
    let ended = |words: String, at: &str| {
        if let Err(e) = store.spend(mode, &b.preview_ref, &words, at) {
            return e.into();
        }
        app.log(route, peer, &format!("refused: {words}"));
        no(words)
    };
    let (mut cost, mut contracts, mut checked) = (None, None, None);
    let found = held.iter().find(|r| r.preview_ref == b.preview_ref);
    let (asset, side) = found.map_or((Asset::Stock, Side::Buy), |h| (h.order.asset, h.order.side));
    let off = || no(off_words(flow, &*store, mode, asset, side));
    if let Some(h) = found {
        match fits_now(app, flow, &broker, &store, mode, h, &held, read).await {
            Ok(Fit::Off) => return Err(off()),
            // A read that failed (the switch read off inside one included): this try stops and
            // nothing is spent; the answer says what the Preview is kept as now.
            Err(e) => {
                return Err(stopped(
                    &*store,
                    mode,
                    &b.preview_ref,
                    &format!("{e} This Send stopped before {} was asked", flow.name),
                    &stamp_now(app),
                ));
            }
            Ok(Fit::NoLonger(words)) => {
                if !on_for(&*store, mode, asset, side) {
                    return Err(off());
                }
                return Err(ended(words, &now));
            }
            Ok(Fit::Fits(c, n, h)) => (cost, contracts, checked) = (c, n, Some(h)),
        }
        if h.order.asset == Asset::Stock
            && h.order.side == Side::Buy
            && let Some(read) = &checked
            && let Err(w) = broker.exit_settle(mode, &h.order, read).await
            && store.exit_kept(mode, &h.preview_ref).unwrap_or(true)
        {
            return Err(ended(format!("{w} Nothing was sent."), &stamp_now(app)));
        }
        if h.order.asset == Asset::Crypto
            && let Err(e) = broker.place_room(mode, &h.order)
        {
            return Err(stopped(
                &*store,
                mode,
                &b.preview_ref,
                &format!(
                    "This program's own pace holds it back ({e}). This Send stopped before {} was asked",
                    flow.name
                ),
                &stamp_now(app),
            ));
        }
    }
    // Not held at `now`: take at that same time, so a clock that steps back cannot revive it.
    let at = if found.is_some() { stamp_now(app) } else { now };
    let row = match store.take(mode, &b.preview_ref, &at, cost, contracts)? {
        Taken::Sending(r) => *r,
        Taken::Off => return Err(off()),
        Taken::Unknown => return Err(no(NO_REF.into())),
        Taken::Expired => return Err(no(EXPIRED.into())),
        Taken::Spent(s) => {
            return Err(no(format!("{SPENT} (now {s}).")));
        }
        // Still held: a confirm may arm it yet, so nothing is promised of the ref.
        Taken::NotArmed => return Err(bad(NOT_ARMED).still_held()),
        Taken::OverLimit(d) => {
            let words =
                format!("This BUY no longer fits: the live limit is ${d} now. Nothing was sent.");
            return Err(ended(words, &stamp_now(app)));
        }
        Taken::OverContracts(w) => {
            let words = format!("This order no longer fits: {w}. Nothing was sent.");
            return Err(ended(words, &stamp_now(app)));
        }
        Taken::OverTrades(w) | Taken::ExitNot(w) => {
            return Err(ended(format!("{w} Nothing was sent."), &stamp_now(app)));
        }
    };
    if let Some(p) = broker.pins() {
        p.drop_ref(mode, &b.preview_ref);
        p.sent(mode, &b.preview_ref);
    }
    // What goes is exactly what its checks were made on: the order as held at Preview, size and all.
    if found.is_none_or(|h| h.order != row.order) {
        keep(
            app,
            &*store,
            mode,
            row.id,
            "not_sent",
            None,
            CHANGED_AFTER_CHECKS,
        )?;
        app.log(route, peer, &format!("refused: {CHANGED_AFTER_CHECKS}"));
        return Err(no(CHANGED_AFTER_CHECKS.into()));
    }
    if row.order.asset == Asset::Stock
        && row.order.side == Side::Sell
        && let Some(read) = &checked
        && let Err(e) = store.exit_by_hand(mode, &row, read, &stamp_now(app))
    {
        // The owner's sell goes all the same: the positions show what it sold.
        let said = format!("the stop on {} missed this sell: {e}", row.order.symbol);
        app.log(route, peer, &said);
    }
    let app_run = app.clone();
    let handle = tokio::spawn(async move {
        let _turn = turn;
        let out = place_once(&app_run, flow, &state, broker, store, mode, &row, checked).await?;
        let said = format!("{}: {}", row.order.client_ref, out["status"]);
        app_run.log(route, peer, &said);
        Ok::<Value, ApiError>(out)
    });
    let out = handle
        .await
        .map_err(|_| bad(format!("the {} send task stopped", flow.name)))??;
    Ok(Json(out))
}

#[allow(clippy::too_many_arguments)]
async fn place_once<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    state: &FlowState,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    row: &OrderRow,
    checked: Option<Arc<Held>>,
) -> Result<Value, ApiError> {
    if let Some(w) = row
        .order
        .session
        .not_now(app.host.now())
        .filter(|_| row.order.session != Session::Regular)
    {
        let words = format!("Not sent: {w}. Nothing was sent.");
        keep(app, &*store, mode, row.id, "not_sent", None, &words)?;
        return Ok(json!({"ok": false, "status": "not_sent", "words": words}));
    }
    let b = broker.clone();
    let sent = place_now(app, flow, state, broker, store, mode, row, checked).await;
    // The next SELL is sized from the page: its next view shows what this one left.
    if row.order.side == Side::Sell && row.order.asset == Asset::Stock {
        b.look_is_old(mode, row.order.account.as_deref());
    }
    sent
}

/// Keeps the shares held before a stock SELL, by which one that is never answered is looked for,
/// and gives the mark's key. It is kept before the order goes, for a program that ends meanwhile.
fn keep_before<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    flow: &Flow,
    store: &dyn HoldStore,
    mode: Mode,
    row: &OrderRow,
    checked: Option<&Held>,
) -> Option<String> {
    let of = &row.order;
    if of.side != Side::Sell || of.asset != Asset::Stock {
        return None;
    }
    let held = checked?.long_shares(&of.symbol)?;
    let sent = store.with(mode, "sent").ok()?;
    let key = before_key(flow, &of.client_ref);
    let before = unfilled(held, &sent, row).to_string();
    app.store().set_mark(&key, Some(&before)).ok()?;
    Some(key)
}

/// The one place an order leaves from, its session already checked.
#[allow(clippy::too_many_arguments)]
async fn place_now<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    state: &FlowState,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    row: &OrderRow,
    checked: Option<Arc<Held>>,
) -> Result<Value, ApiError> {
    let account = row.order.account.clone();
    let placing = checked.clone();
    let mark = keep_before(app, flow, &*store, mode, row, checked.as_deref());
    state.note_sold(mode, &row.order, checked.as_deref(), app.host.now());
    let answered = || {
        if let Some(key) = &mark {
            let _ = app.store().set_mark(key, None);
        }
    };
    let cleared = Cleared {
        order: row.order.clone(),
        mode,
        checked,
        _private: (),
    };
    let b = broker.clone();
    let placed = off_task(flow, move || {
        Broker::place(&*b, mode, account.as_deref(), cleared)
    })
    .await
    .unwrap_or_else(|_| Placed::Unclear {
        why: "the send did not finish".into(),
    });
    match placed {
        Placed::Accepted(o) => {
            let words = format!("Sent to {}: {}.", flow.mode_name(mode), o.state);
            keep(app, &*store, mode, row.id, "sent", Some(&o), &words)?;
            answered();
            Ok(json!({"ok": true, "status": "sent", "words": words}))
        }
        Placed::Refused { status, words } => {
            let words = format!("{} refused it ({status}): {words}", flow.name);
            keep(app, &*store, mode, row.id, "refused", None, &words)?;
            answered();
            Ok(json!({"ok": false, "status": "refused", "words": words}))
        }
        Placed::NotSent(w) => {
            let words = format!("Not sent: {w}");
            keep(app, &*store, mode, row.id, "not_sent", None, &words)?;
            answered();
            Ok(json!({"ok": false, "status": "not_sent", "words": words}))
        }
        Placed::Unclear { why } => {
            tokio::time::sleep(state.read_back_after()).await;
            let b = broker.clone();
            let account = row.order.account.clone();
            let cid = row.order.client_ref.clone();
            let read = placing.clone();
            let found = off_task(flow, move || {
                Broker::find_placed(&*b, mode, account.as_deref(), &cid, read.as_deref())
            })
            .await;
            let (status, words) = match &found {
                Ok(Found::Order(o)) => (
                    "sent",
                    format!(
                        "The answer was not clear ({why}); read back by its client_order_id: at {}, {}.",
                        flow.name, o.state
                    ),
                ),
                Ok(Found::None) => (
                    "unclear",
                    format!(
                        "The answer was not clear ({why}); {} does not show it by its client_order_id yet. It is never sent again; it is read again while the ticket is open.",
                        flow.name
                    ),
                ),
                Ok(Found::Unknown(e)) | Err(e) => (
                    "unclear",
                    format!(
                        "The answer was not clear ({why}); its read back failed: {e}. It is never sent again; it is read again while the ticket is open."
                    ),
                ),
            };
            let o = found.ok().and_then(|f| match f {
                Found::Order(o) => Some(o),
                _ => None,
            });
            keep(app, &*store, mode, row.id, status, o.as_ref(), &words)?;
            if status == "sent" {
                answered();
            }
            Ok(json!({"ok": status == "sent", "status": status, "words": words}))
        }
    }
}

fn keep<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    store: &dyn HoldStore,
    mode: Mode,
    id: i64,
    status: &str,
    o: Option<&RemoteOrder>,
    words: &str,
) -> Result<(), ApiError> {
    let a = Answer {
        status: status.to_string(),
        broker_ref: o.map(|o| o.broker_ref.clone()),
        state: o.map(|o| o.state.clone()),
        filled_qty: o.map(|o| o.filled_qty.clone()),
        filled_avg_price: o.and_then(|o| o.filled_avg_price.clone()),
        words: words.to_string(),
    };
    store.keep(mode, id, &a, &stamp_now(app))?;
    Ok(())
}

pub async fn recover<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
) {
    for mode in [Mode::Paper, Mode::Live] {
        let _ = store.stopped(mode, STOPPED, &stamp_now(app));
        settle_unclear(app, flow, &broker, &store, mode, true).await;
    }
}

/// Unclear rows read back by their client refs. Coin rows only with `coins`: a view leaves
/// them to coin_reads, after its answer.
async fn settle_unclear<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    flow: &'static Flow,
    broker: &Arc<dyn Broker>,
    store: &Arc<dyn HoldStore>,
    mode: Mode,
    coins: bool,
) {
    let since = store::stamp(app.host.now() - UNCLEAR_FOR);
    let mut rows = store.with(mode, "unclear").unwrap_or_default();
    let live = mode == Mode::Live;
    // Coin rows unclear or stuck as sending hold their coins until known, so are read whatever
    // their age, in either mode, SINGLE_READS at a time, those asked longest ago first.
    let stuck = if coins {
        stuck_sending(&**broker, &**store, mode, true, false)
    } else {
        vec![]
    };
    rows.extend(
        store
            .with(mode, "sending")
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.order.asset == Asset::Crypto && stuck.contains(&r.id)),
    );
    let (mut coin_rows, rest): (Vec<OrderRow>, Vec<OrderRow>) = rows
        .into_iter()
        .partition(|r| r.order.asset == Asset::Crypto);
    if !coins {
        coin_rows.clear();
    }
    let fair = broker.flow_state().map(|s| &s.fair);
    if let Some(f) = fair {
        f.order(mode, &mut coin_rows, |r| &r.order.client_ref);
    }
    coin_rows.truncate(SINGLE_READS);
    for row in rest
        .into_iter()
        .filter(|r| live || r.created_at >= since)
        .take(if live { usize::MAX } else { SINGLE_READS })
        .chain(coin_rows)
    {
        let b = broker.clone();
        let account = row.order.account.clone();
        let cid = row.order.client_ref.clone();
        let coin = row.order.asset == Asset::Crypto;
        let found = off_task(flow, move || {
            if coin {
                Broker::find_spare(&*b, mode, account.as_deref(), &cid)
            } else {
                Broker::find(&*b, mode, account.as_deref(), &cid)
            }
        })
        .await;
        let went = !matches!(&found, Ok(Found::Unknown(e)) if paced_here(e));
        if row.order.asset == Asset::Crypto
            && went
            && let Some(f) = fair
        {
            f.asked(mode, &row.order.client_ref);
        }
        if let Ok(Found::Order(o)) = found {
            let words = format!(
                "Read back by its client_order_id: at {}, {}.",
                flow.name, o.state
            );
            let _ = keep(app, &**store, mode, row.id, "sent", Some(&o), &words);
        }
    }
}

/// The broker's ids of the orders a view read, after the stock rows it saw are kept. Coin
/// rows are not read here (coin_reads).
pub async fn look<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    flow: &'static Flow,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
) -> Vec<String> {
    let b = broker.clone();
    let Ok(held) = off_task(flow, move || Broker::held(&*b, mode, None)).await else {
        return vec![];
    };
    let Ok(held) = held else {
        return vec![];
    };
    let (seen, read_at) = held.recent();
    let at = read_at.unwrap_or_else(|| stamp_now(app));
    let rows = store.with(mode, "sent").unwrap_or_default();
    for r in rows.iter().filter(|r| r.working()) {
        let id = r.broker_ref.clone().unwrap_or_default();
        if let Some(o) = seen.iter().find(|o| o.broker_ref == id) {
            let _ = store.read(
                mode,
                r.id,
                &o.state,
                &o.filled_qty,
                o.filled_avg_price.as_deref(),
                &at,
            );
        }
    }
    settle_unclear(app, flow, &broker, &store, mode, false).await;
    seen.iter().map(|o| o.broker_ref.clone()).collect()
}

/// The mode's coin rows a view did not see (working, unclear, or stuck as sending) read alone
/// by their client refs, SINGLE_READS at a time, those asked longest ago first; a row is
/// counted asked only once its read went out. What it could not read is said, never in the
/// view's way.
pub async fn coin_reads<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    flow: &'static Flow,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    seen: &[String],
) -> Option<String> {
    let coin = |r: &OrderRow| r.order.asset == Asset::Crypto;
    let mut rows: Vec<OrderRow> = store
        .with(mode, "sent")
        .unwrap_or_default()
        .into_iter()
        .filter(|r| coin(r) && r.working())
        .filter(|r| !r.broker_ref.as_ref().is_some_and(|b| seen.contains(b)))
        .collect();
    rows.extend(
        store
            .with(mode, "unclear")
            .unwrap_or_default()
            .into_iter()
            .filter(coin),
    );
    let stuck = stuck_sending(&*broker, &*store, mode, true, false);
    rows.extend(
        store
            .with(mode, "sending")
            .unwrap_or_default()
            .into_iter()
            .filter(|r| stuck.contains(&r.id)),
    );
    if rows.is_empty() {
        return None;
    }
    let fair = broker.flow_state().map(|s| &s.fair);
    if let Some(f) = fair {
        f.order(mode, &mut rows, |r| &r.order.client_ref);
    }
    let mut problems = vec![];
    if rows.len() > SINGLE_READS {
        problems.push("more of this ticket's coin orders than one read looks up".to_string());
        rows.truncate(SINGLE_READS);
    }
    for row in rows {
        let b = broker.clone();
        let account = row.order.account.clone();
        let cid = row.order.client_ref.clone();
        let found = off_task(flow, move || {
            Broker::find_spare(&*b, mode, account.as_deref(), &cid)
        })
        .await;
        let cid = &row.order.client_ref;
        let went = !matches!(&found, Ok(Found::Unknown(e)) if paced_here(e));
        if went && let Some(f) = fair {
            f.asked(mode, cid);
        }
        match found {
            Ok(Found::Order(o)) if row.status == "sent" => {
                let at = stamp_now(app);
                let _ = store.read(
                    mode,
                    row.id,
                    &o.state,
                    &o.filled_qty,
                    o.filled_avg_price.as_deref(),
                    &at,
                );
            }
            Ok(Found::Order(o)) => {
                let words = format!(
                    "Read back by its client_order_id: at {}, {}.",
                    flow.name, o.state
                );
                let _ = keep(app, &*store, mode, row.id, "sent", Some(&o), &words);
            }
            Ok(Found::None) if row.status == "sent" => {
                problems.push(format!("order {cid}: not at {} in this account", flow.name));
            }
            Ok(Found::None) => {}
            Ok(Found::Unknown(e)) => problems.push(format!("order {cid}: {e}")),
            Err(e) => problems.push(format!("order {cid}: {e}")),
        }
    }
    (!problems.is_empty()).then(|| problems.join("; "))
}

pub async fn cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    peer: SocketAddr,
    b: CancelBody,
) -> Result<Json<Value>, ApiError> {
    let row = store
        .row(mode, b.id)?
        .ok_or_else(|| bad(format!("No such {} order here.", flow.name)))?;
    if !row.working() {
        return Err(bad(format!(
            "It is not working at {} now: nothing to cancel.",
            flow.name
        )));
    }
    let id = row.broker_ref.clone().unwrap_or_default();
    let cid = row.order.client_ref.clone();
    let account = row.order.account.clone();
    let answer = off_task(flow, move || {
        Broker::cancel(&*broker, mode, account.as_deref(), &id, &cid)
    })
    .await
    .unwrap_or_else(|_| CancelOutcome {
        asked: false,
        words: "cancel unclear, read the order: the cancel did not finish".into(),
    });
    if answer.asked {
        store.cancel_asked(mode, row.id, &stamp_now(app))?;
    }
    let said = format!("{}: {}", row.order.client_ref, answer.words);
    app.log((flow.routes.cancel)(mode), peer, &said);
    Ok(Json(json!({"ok": answer.asked, "words": answer.words})))
}

/// How long a stop's sale waits for its turn before the next look tries again.
const EXIT_TURN_WITHIN: Duration = Duration::from_secs(20);
/// The most orders one sale reads alone or cancels; the next look goes on from there.
const EXIT_ORDERS: usize = 20;

/// Sells for a stop that is on: the only way an order goes with no Preview and no Send. It takes
/// no side and no size from its caller. What goes is a sale, of shares its account holds long,
/// that no other sale holds, covered by the open row; anything else is not written.
///
/// It runs to its end on a task of its own, inside the turn every stock Send of the mode takes,
/// so a manual Close and a stop never both sell the same shares.
#[allow(clippy::too_many_arguments)]
pub async fn sell_for_exit<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    state: Arc<FlowState>,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    ask: ExitAsk,
    price: ExitPrice,
) -> ExitSold {
    let app = app.clone();
    tokio::spawn(async move {
        let Some(_turn) = state.stock_turn(mode).await else {
            return ExitSold::of(ExitDid::Unread, "Another order is still being sent.");
        };
        let s = ExitSale {
            app: &app,
            flow,
            state: &state,
            broker,
            store,
            mode,
            account_id: ask.account.clone(),
        };
        s.sell(ask, price).await.unwrap_or_else(|out| out)
    })
    .await
    .unwrap_or_else(|_| ExitSold::of(ExitDid::Unread, "The sale's own task stopped."))
}

/// Takes down the working sales of the stop `id` and waits until the broker shows each as over,
/// keeping what they filled: a target that did not fill, or a stop its owner stops. Err: why one
/// may still sell.
#[allow(clippy::too_many_arguments)]
pub async fn end_exit_sales<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    flow: &'static Flow,
    state: Arc<FlowState>,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    id: i64,
    account: Option<String>,
) -> Result<ExitNow, ExitSold> {
    let app = app.clone();
    tokio::spawn(async move {
        let Some(_turn) = state.stock_turn(mode).await else {
            return Err(ExitSold::of(
                ExitDid::Unread,
                "Another order is still being sent.",
            ));
        };
        let s = ExitSale {
            app: &app,
            flow,
            state: &state,
            broker,
            store,
            mode,
            account_id: account,
        };
        let now = s.row(id)?;
        if now.sales.is_empty() {
            return Ok(now);
        }
        let held = s.reads();
        s.account(&held, &now).await?;
        let mut told = vec![];
        s.end_sales(&held, &now, &mut told).await?;
        s.settled(id)
    })
    .await
    .unwrap_or_else(|_| {
        Err(ExitSold::of(
            ExitDid::Unread,
            "The cancel's own task stopped.",
        ))
    })
}

/// One pass of a stop's sale, its turn held.
struct ExitSale<'a, P: OrderPort + 'static, M: Messenger + Clone + 'static> {
    app: &'a App<P, M>,
    flow: &'static Flow,
    state: &'a FlowState,
    broker: Arc<dyn Broker>,
    store: Arc<dyn HoldStore>,
    mode: Mode,
    account_id: Option<String>,
}

/// An order to be over before a stop's sale goes. `ask`: a cancel is asked for; else it is only
/// read, since the broker no longer lists it.
struct Going {
    row: Option<i64>,
    broker_ref: String,
    client_ref: String,
    ask: bool,
    /// The owner's own order, not the stop's: they are told.
    words: Option<String>,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> ExitSale<'_, P, M> {
    fn row(&self, id: i64) -> Result<ExitNow, ExitSold> {
        match self.store.exit_now(self.mode, id, &stamp_now(self.app)) {
            Ok(Some(n)) => Ok(n),
            Ok(None) => Err(ExitSold::of(ExitDid::Changed, "This stop is over.")),
            Err(e) => Err(ExitSold::of(
                ExitDid::Unread,
                format!("The stop could not be read: {e}."),
            )),
        }
    }

    /// The row once none of its own sales may still work.
    fn settled(&self, id: i64) -> Result<ExitNow, ExitSold> {
        let now = self.row(id)?;
        if now.sales.is_empty() {
            return Ok(now);
        }
        Err(ExitSold::of(
            ExitDid::Settling,
            format!(
                "{} has not said how its last sale ended yet.",
                self.flow.name
            ),
        ))
    }

    fn reads(&self) -> Arc<Held> {
        let held = Arc::new(Held::default());
        held.for_exit_sale(self.account_id.clone());
        held.for_stock_send();
        held.skip_spec();
        held.allow_reads();
        held
    }

    /// Keeps one client for every read, cancel and sale of this pass, and only if it is in the
    /// account the row's shares are in.
    async fn account(&self, held: &Arc<Held>, now: &ExitNow) -> Result<(), ExitSold> {
        let unread = |w: String| ExitSold::of(ExitDid::Unread, w);
        identify_read(self.flow, &self.broker, self.mode, held)
            .await
            .map_err(unread)?
            .map_err(|u| {
                unread(match u {
                    Unnamed::Unread(w) | Unnamed::Unkeyed(w) | Unnamed::NoClient(w) => {
                        format!("The {} account could not be read: {w}.", self.mode.word())
                    }
                })
            })?;
        let key = self.broker.bound(held).filter(|k| !k.is_empty());
        if key.as_deref() != Some(now.account.as_str()) || !self.broker.binds() {
            return Err(ExitSold::of(
                ExitDid::OtherAccount,
                format!(
                    "The {} keys are for another account now.",
                    self.flow.mode_name(self.mode)
                ),
            ));
        }
        Ok(())
    }

    fn sale(&self, now: &ExitNow, t: &SaleOrder) -> Order {
        Order {
            account: self.account_id.clone(),
            client_ref: format!("{}{}", (self.flow.client_prefix)(self.mode), random_hex(8)),
            symbol: now.symbol.clone(),
            side: Side::Sell,
            limit: t.limit.is_some(),
            qty: Some(t.qty.clone()),
            notional: None,
            limit_price: t.limit.clone(),
            session: t.session,
            stop_price: None,
            ref_price: t.ref_price.clone(),
            asset: Asset::Stock,
        }
    }

    /// Open orders, then positions, then the ticket's own rows that may hold shares: those the
    /// broker does not list are read alone first, so an order long over holds nothing. With the
    /// turn held no other Send is under way, so one still sending is one whose answer was lost.
    async fn read(&self, held: &Arc<Held>, order: &Order) -> Result<Vec<OrderRow>, ExitSold> {
        let unread = |w: String| ExitSold::of(ExitDid::Unread, w);
        check(self.flow, &self.broker, self.mode, order, held)
            .await
            .map_err(unread)?
            .map_err(|r| match r {
                Refusal::Spec(w) | Refusal::Read(w) | Refusal::Rule(w) => {
                    unread(format!("The account could not be read: {w}."))
                }
            })?;
        let (_, open) = held.positions_and_open();
        let own = self.own(held, order, &open)?;
        let missing: Vec<Going> = own
            .iter()
            .filter(|r| !open.iter().any(|o| o.client_ref == r.order.client_ref))
            .map(|r| Going {
                row: Some(r.id),
                broker_ref: r.broker_ref.clone().unwrap_or_default(),
                client_ref: r.order.client_ref.clone(),
                ask: false,
                words: None,
            })
            .take(EXIT_ORDERS)
            .collect();
        if missing.is_empty() {
            return Ok(own);
        }
        for g in &missing {
            self.look(held, g).await;
        }
        self.own(held, order, &open)
    }

    /// The ticket's own rows in this account and stock that are not known to be over. No unsent
    /// Preview is one: a forgotten one must not make the stop sell less.
    fn own(
        &self,
        held: &Held,
        order: &Order,
        open: &[RemoteOrder],
    ) -> Result<Vec<OrderRow>, ExitSold> {
        let unread =
            |w: String| ExitSold::of(ExitDid::Unread, format!("The orders did not read: {w}."));
        let mut own = vec![];
        for status in ["sending", "unclear"] {
            let rows = self.store.with(self.mode, status);
            own.extend(rows.map_err(|e| unread(e.to_string()))?);
        }
        let sent = self.store.with(self.mode, "sent");
        let sent = sent.map_err(|e| unread(e.to_string()))?;
        self.store
            .note_listed(self.mode, open, &sent, &stamp_now(self.app));
        own.extend(sent.into_iter().filter(OrderRow::unresolved));
        own.retain(|r| r.order.symbol == order.symbol && r.order.asset != Asset::Crypto);
        let key = held.bound();
        Ok(in_account(
            &*self.broker,
            &*self.store,
            self.mode,
            key.as_deref(),
            own,
        ))
    }

    /// Reads one order alone and keeps what it says; its state once it is over.
    async fn look(&self, held: &Arc<Held>, g: &Going) -> Option<String> {
        let (b, h, cid) = (self.broker.clone(), held.clone(), g.client_ref.clone());
        let (mode, account) = (self.mode, self.account_id.clone());
        let find = move || b.find_placed(mode, account.as_deref(), &cid, Some(&h));
        let found = off_task(self.flow, find).await;
        let Ok(Found::Order(o)) = found else {
            return None;
        };
        let Some(id) = g.row else {
            return o.ended.then_some(o.state);
        };
        let kept = match self.store.row(self.mode, id) {
            Ok(Some(r)) if r.status == "sent" => self
                .store
                .read(
                    self.mode,
                    id,
                    &o.state,
                    &o.filled_qty,
                    o.filled_avg_price.as_deref(),
                    &stamp_now(self.app),
                )
                .is_ok(),
            Ok(Some(_)) => {
                let words = format!(
                    "Read back by its client_order_id: at {}, {}.",
                    self.flow.name, o.state
                );
                keep(
                    self.app,
                    &*self.store,
                    self.mode,
                    id,
                    "sent",
                    Some(&o),
                    &words,
                )
                .is_ok()
            }
            _ => false,
        };
        // Over, but not kept: its shares would still count as held by it.
        (o.ended && kept).then_some(o.state)
    }

    /// Asks for each cancel and waits until the broker shows the order over. "Asked" is not over.
    async fn end_all(
        &self,
        held: &Arc<Held>,
        going: Vec<Going>,
        told: &mut Vec<String>,
    ) -> Result<(), ExitSold> {
        for g in going.iter().filter(|g| g.ask) {
            let (b, h, mode) = (self.broker.clone(), held.clone(), self.mode);
            let (id, cid) = (g.broker_ref.clone(), g.client_ref.clone());
            let out = off_task(self.flow, move || b.cancel_checked(mode, &id, &cid, &h)).await;
            if out.is_ok_and(|o| o.asked)
                && let Some(row) = g.row
            {
                let _ = self
                    .store
                    .cancel_asked(self.mode, row, &stamp_now(self.app));
            }
        }
        let (every, within) = *self.state.cancel_looks.lock().expect("broker");
        let until = tokio::time::Instant::now() + within;
        let mut left = going;
        loop {
            let mut still = vec![];
            for g in left {
                match self.look(held, &g).await {
                    // One that filled first was not cancelled.
                    Some(s) => told.extend(g.words.filter(|_| s == "canceled")),
                    None => still.push(g),
                }
            }
            left = still;
            if left.is_empty() {
                return Ok(());
            }
            if tokio::time::Instant::now() >= until {
                return Err(ExitSold::of(
                    ExitDid::Settling,
                    format!(
                        "{} has not confirmed a cancel yet, so nothing more was sent.",
                        self.flow.name
                    ),
                ));
            }
            tokio::time::sleep(every).await;
        }
    }

    /// The stop's own sales taken down and confirmed over.
    async fn end_sales(
        &self,
        held: &Arc<Held>,
        now: &ExitNow,
        told: &mut Vec<String>,
    ) -> Result<(), ExitSold> {
        let going = self.mine(&now.sales, true)?;
        self.end_all(held, going, told).await
    }

    /// The rows behind these client refs, each to be cancelled where the broker gave it an id. One
    /// still sending or unclear has none: it is only read.
    fn mine(&self, refs: &[String], ask: bool) -> Result<Vec<Going>, ExitSold> {
        let mut out = vec![];
        for status in ["sending", "unclear", "sent"] {
            let rows = self.store.with(self.mode, status).map_err(|e| {
                ExitSold::of(ExitDid::Unread, format!("The orders did not read: {e}."))
            })?;
            out.extend(
                rows.into_iter()
                    .filter(|r| refs.contains(&r.order.client_ref))
                    .filter(|r| status != "sent" || r.unresolved())
                    .map(|r| Going {
                        row: Some(r.id),
                        ask: ask && r.broker_ref.is_some(),
                        broker_ref: r.broker_ref.unwrap_or_default(),
                        client_ref: r.order.client_ref,
                        words: None,
                    }),
            );
        }
        Ok(out)
    }

    async fn sell(&self, ask: ExitAsk, price: ExitPrice) -> Result<ExitSold, ExitSold> {
        let changed = || ExitSold::of(ExitDid::Changed, "The stop changed, so nothing was sent.");
        let gone = || ExitSold::of(ExitDid::Changed, "Its own sale filled first.");
        let mut now = self.row(ask.id)?;
        if now.version != ask.version {
            return Err(changed());
        }
        let held = self.reads();
        self.account(&held, &now).await?;
        let mut told = vec![];
        // A target's sale still resting when the stop is hit: over, with what it filled counted,
        // before the stop fires.
        if now.selling && now.target && !ask.target && !now.sales.is_empty() {
            self.end_sales(&held, &now, &mut told).await?;
            now = self.settled(ask.id)?;
            if units(&now.covers) == Some(0) {
                return Err(gone());
            }
        }
        if now.selling && !now.target && ask.target {
            return Err(changed());
        }
        let probe = self.sale(
            &now,
            &SaleOrder {
                session: Session::Regular,
                limit: None,
                qty: now.covers.clone(),
                ref_price: None,
            },
        );
        let own = self.read(&held, &probe).await?;
        now = self.row(ask.id)?;
        if now.version != ask.version {
            return Err(changed());
        }
        let (positions, open) = held.positions_and_open();
        let unread = |w: String| ExitSold::of(ExitDid::Unread, format!("{w}."));
        let s = standing(self.flow, &probe, &positions, &open, &own).map_err(unread)?;
        // What the owner sold by hand is off the row as soon as that order is read.
        if now.sales.is_empty() && units(&now.covers) == Some(0) {
            return Err(sold_first());
        }
        if s.long <= 0 || s.short > 0 {
            return Err(none_held(&now));
        }
        let listed = |cid: &String| open.iter().any(|o| o.client_ref == *cid);
        if !now.sales.iter().all(listed) {
            return Err(ExitSold::of(
                ExitDid::Settling,
                format!(
                    "{} has not said how its last sale ended yet.",
                    self.flow.name
                ),
            ));
        }
        let way = self.in_the_way(&now, &open, &own);
        let left = |all: bool| -> i128 {
            let sells = way.sells.iter().filter(|w| all || w.mine);
            sells.map(|w| w.left).sum()
        };
        // What the stop covers, its own open sale's shares too, and what of it can be free once
        // every order that may be cancelled is over.
        let want = (units(&now.covers).unwrap_or(0) + left(false)).min(s.long);
        let most = s.long - s.selling + left(true);
        if most <= 0 || want <= 0 {
            return Err(none_free(&now, &own));
        }
        let wait = |w: String| ExitSold::of(ExitDid::Wait, w);
        let terms = price(units_text(want.min(most))).await.map_err(wait)?;
        if !now.selling || (now.target && !ask.target) {
            let at = stamp_now(self.app);
            now = self
                .store
                .exit_fire(self.mode, &ask, &at)
                .map_err(|e| unread(format!("The stop could not be kept: {e}")))?
                .map_err(|w| ExitSold::of(ExitDid::Changed, w))?;
        }
        // A buy with no id yet cannot be cancelled, and must not hold the stop back.
        let mut going = self.mine(&now.buys, true)?;
        going.retain(|g| g.ask);
        going.extend(self.mine(&now.sales, true)?);
        let short = want - (s.long - s.selling + left(false));
        going.extend(way.owners(short, terms.limit.as_deref()));
        let more = going.len() > EXIT_ORDERS;
        going.truncate(EXIT_ORDERS);
        let ended = self.end_all(&held, going, &mut told).await;
        let with = |mut o: ExitSold, told: &[String]| {
            o.cancelled = told.to_vec();
            o
        };
        ended.map_err(|o| with(o, &told))?;
        if more {
            let w = "There are more orders to cancel first.";
            return Err(with(ExitSold::of(ExitDid::Settling, w), &told));
        }
        let out = self.send(now, ask, price, &held, &probe).await;
        match out {
            Ok(o) => Ok(with(o, &told)),
            Err(o) => Err(with(o, &told)),
        }
    }

    /// Everything in the way is over: reads the account again, works out the size, writes the
    /// sale, checks the session once more, and sends it.
    async fn send(
        &self,
        fired: ExitNow,
        ask: ExitAsk,
        price: ExitPrice,
        held: &Arc<Held>,
        probe: &Order,
    ) -> Result<ExitSold, ExitSold> {
        let own = self.read(held, probe).await?;
        let now = self.settled(ask.id)?;
        if now.version != fired.version || !now.selling || now.target != ask.target {
            return Err(ExitSold::of(
                ExitDid::Changed,
                "The stop changed, so nothing was sent.",
            ));
        }
        let (positions, open) = held.positions_and_open();
        let s = standing(self.flow, probe, &positions, &open, &own)
            .map_err(|w| ExitSold::of(ExitDid::Unread, format!("{w}.")))?;
        let covers = units(&now.covers).unwrap_or(0);
        if covers == 0 {
            return Err(sold_first());
        }
        let free = covers.min(s.long - s.selling);
        if s.long <= 0 {
            return Err(none_held(&now));
        }
        if free <= 0 {
            return Err(none_free(&now, &own));
        }
        let terms = price(units_text(free))
            .await
            .map_err(|w| ExitSold::of(ExitDid::Wait, w))?;
        let order = self.sale(&now, &terms);
        exit_only(self.flow, &order, &now, held, &own)
            .map_err(|w| ExitSold::of(ExitDid::NotSent, format!("Not sent: {w}.")))?;
        let at = stamp_now(self.app);
        let new = NewOrder {
            preview_ref: format!("exit-{}", random_hex(16)),
            order: order.clone(),
            created_at: at.clone(),
            expires_at: at,
            bound: Some(now.account.clone()),
            quote: None,
        };
        let row = self
            .store
            .exit_sale(self.mode, now.id, now.version, &new)
            .map_err(|e| ExitSold::of(ExitDid::Unread, format!("The sale was not kept: {e}.")))?
            .map_err(|w| ExitSold::of(ExitDid::Changed, w))?;
        let mut out = ExitSold::of(ExitDid::NotSent, "");
        out.qty = Some(terms.qty.clone());
        let left = covers.min(s.long) - free;
        out.left = (left > 0).then(|| {
            Box::new(ExitLeft {
                qty: units_text(left),
                by: lost_among(&own),
            })
        });
        // From here the row is written as sending: every way out settles it.
        let stop = if row.order != order {
            Some(CHANGED_AFTER_CHECKS.to_string())
        } else {
            exit_session(terms.session, self.app.host.now())
        };
        if let Some(w) = stop {
            out.words = format!("Not sent: {w}. Nothing was sent.");
            let kept = keep(
                self.app,
                &*self.store,
                self.mode,
                row.id,
                "not_sent",
                None,
                &out.words,
            );
            if kept.is_err() {
                out.did = ExitDid::Settling;
            }
            return Ok(out);
        }
        let sent = place_now(
            self.app,
            self.flow,
            self.state,
            self.broker.clone(),
            self.store.clone(),
            self.mode,
            &row,
            Some(held.clone()),
        )
        .await;
        let sent = match sent {
            Ok(v) => v,
            // Its answer was not kept: the row stays as sending, and is read back like one.
            Err(_) => {
                out.did = ExitDid::Unclear;
                out.words = "The answer to the sale could not be kept.".into();
                return Ok(out);
            }
        };
        out.words = sent["words"].as_str().unwrap_or_default().to_string();
        out.did = match sent["status"].as_str() {
            Some("sent") => ExitDid::Sent,
            Some("refused") => ExitDid::Refused,
            Some("not_sent") => ExitDid::NotSent,
            _ => ExitDid::Unclear,
        };
        Ok(out)
    }

    /// The orders of this ticket on the stock that a stop's sale may cancel. One made outside
    /// this program never is.
    fn in_the_way(&self, now: &ExitNow, open: &[RemoteOrder], own: &[OrderRow]) -> InTheWay {
        let prefix = (self.flow.client_prefix)(self.mode);
        let mut way = InTheWay::default();
        for o in open.iter().filter(|o| {
            o.symbol == now.symbol
                && o.asset != Asset::Crypto
                && !o.ended
                && o.client_ref.starts_with(prefix)
        }) {
            let row = own.iter().find(|r| r.order.client_ref == o.client_ref);
            let left =
                o.qty.as_deref().and_then(units).unwrap_or(0) - units(&o.filled_qty).unwrap_or(0);
            let w = Way {
                row: row.map(|r| r.id),
                broker_ref: o.broker_ref.clone(),
                client_ref: o.client_ref.clone(),
                left: left.max(0),
                mine: now.sales.contains(&o.client_ref) || now.buys.contains(&o.client_ref),
                limit: row.map(|r| r.order.limit_price.clone().filter(|_| r.order.limit)),
            };
            match o.side {
                Some(Side::Sell) => way.sells.push(w),
                Some(Side::Buy) => way.buys.push(w),
                None => {}
            }
        }
        way
    }
}

/// One open order of this ticket on the stock.
struct Way {
    row: Option<i64>,
    broker_ref: String,
    client_ref: String,
    left: i128,
    /// The stop's own buy or sale, not another order of the owner's.
    mine: bool,
    /// Its limit; Some(None) at the market, None when it is not known here.
    limit: Option<Option<String>>,
}

impl Way {
    fn going(&self, side: &str) -> Going {
        let at = match &self.limit {
            Some(Some(p)) => format!(" at {p}"),
            _ => String::new(),
        };
        Going {
            row: self.row,
            broker_ref: self.broker_ref.clone(),
            client_ref: self.client_ref.clone(),
            ask: true,
            words: Some(format!(
                "your {side} order for {} share{}{at}",
                units_text(self.left),
                if self.left == 1_000_000_000 { "" } else { "s" }
            )),
        }
    }
}

#[derive(Default)]
struct InTheWay {
    sells: Vec<Way>,
    buys: Vec<Way>,
}

impl InTheWay {
    /// The owner's other orders to cancel: sells only until `short` more shares are free, the
    /// fewest that do it, and buys only where the sale could meet them (`limit` None: at the
    /// market, which meets any).
    fn owners(&self, mut short: i128, limit: Option<&str>) -> Vec<Going> {
        let mut out = vec![];
        let mut sells: Vec<&Way> = self
            .sells
            .iter()
            .filter(|w| !w.mine && w.left > 0)
            .collect();
        sells.sort_by_key(|w| w.left);
        while short > 0 && !sells.is_empty() {
            let i = sells
                .iter()
                .position(|w| w.left >= short)
                .unwrap_or(sells.len() - 1);
            let w = sells.remove(i);
            short -= w.left;
            out.push(w.going("sell"));
        }
        let ask = limit.and_then(units);
        let meets = |w: &&Way| match (ask, &w.limit) {
            (Some(ask), Some(Some(bid))) => units(bid).is_none_or(|b| b >= ask),
            _ => true,
        };
        out.extend(
            self.buys
                .iter()
                .filter(|w| !w.mine)
                .filter(meets)
                .map(|w| w.going("buy")),
        );
        out
    }
}

fn sold_first() -> ExitSold {
    let words = "The shares it covered were sold first, so nothing was sent.";
    ExitSold::of(ExitDid::Changed, words)
}

/// The sells among these rows that were never answered, by name.
fn lost_among(own: &[OrderRow]) -> Option<(String, &'static str)> {
    let lost = own.iter().filter(|r| {
        r.order.side == Side::Sell && matches!(r.status.as_str(), "sending" | "unclear")
    });
    let each: Vec<(String, String)> = lost
        .map(|r| {
            let dollars = r.order.notional.as_deref().map(dollars_words);
            let size = r.order.qty.clone().or(dollars);
            (size.unwrap_or_default(), r.created_at.clone())
        })
        .collect();
    unanswered(&each)
}

/// The unanswered SELLs that count against a sale of a stock, said in its refusal; empty with none.
fn lost_words(
    store: &dyn HoldStore,
    mode: Mode,
    order: &Order,
    open: &[RemoteOrder],
    own: &[OrderRow],
) -> String {
    let mut lost = own.to_vec();
    lost.retain(|r| {
        r.status == "unclear"
            && order.asset == Asset::Stock
            && r.order.asset == Asset::Stock
            && r.order.symbol == order.symbol
            && r.order.account == order.account
            && !open.iter().any(|o| o.client_ref == r.order.client_ref)
    });
    lost_among(&lost).map_or(String::new(), |(names, _)| {
        let refs: Vec<&str> = lost.iter().map(|r| r.order.client_ref.as_str()).collect();
        let checking = store.checking(mode, &refs);
        format!(" {} shares still wait on {names}.{checking}", order.symbol)
    })
}

fn none_free(now: &ExitNow, own: &[OrderRow]) -> ExitSold {
    let by = lost_among(own).map_or(String::new(), |(names, _)| format!(": {names}"));
    let words = format!(
        "Every {} share is in an order that is not cancelled here{by}.",
        now.symbol
    );
    ExitSold::of(ExitDid::NoneFree, words)
}

fn none_held(now: &ExitNow) -> ExitSold {
    let words = format!("The account holds no {}.", now.symbol);
    ExitSold::of(ExitDid::NoneHeld, words)
}

/// Whether this is a stop's sale and nothing else. Err: what is wrong with it.
fn exit_only(
    flow: &Flow,
    order: &Order,
    now: &ExitNow,
    held: &Held,
    own: &[OrderRow],
) -> Result<(), String> {
    let qty = order.qty.as_deref().and_then(units).unwrap_or(0);
    if order.side != Side::Sell || order.asset != Asset::Stock || order.notional.is_some() {
        return Err("only a sale of shares goes for a stop".into());
    }
    if order.symbol != now.symbol || !now.selling {
        return Err("no stop is selling this".into());
    }
    if held.bound().as_deref() != Some(now.account.as_str()) {
        return Err("the keys are for another account".into());
    }
    if qty <= 0 || units(&now.covers).is_none_or(|c| qty > c) {
        return Err("it is more than the stop covers".into());
    }
    if order.session != Session::Regular && !(order.limit && order.whole()) {
        return Err("outside the regular session a sale is a whole-share limit".into());
    }
    match exit_of(flow, order, held, own, false)? {
        (Effect::Exit, _) => Ok(()),
        _ => Err("it is more than is free to sell".into()),
    }
}

/// Why a stop's sale built for `s` may not go at `now`, if so. A Send's Regular order may wait
/// for the open; a stop's never does, so the regular session must be on, with enough of it left.
/// Just before the close the after-hours limit goes early, which a Send's may not.
pub(crate) fn exit_session(s: Session, now: DateTime<Utc>) -> Option<String> {
    let phase = calendar::session_phase(now);
    let closing = phase == calendar::Phase::Regular && engine::exits::closing(now);
    let ok = match s {
        Session::Regular => phase == calendar::Phase::Regular && !closing,
        Session::Extended => closing || s.sendable(phase),
        Session::Overnight => s.sendable(phase),
    };
    (!ok).then(|| "the session changed while the sale was being made".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_paper_coin_send_never_holds_a_live_or_stock_send_back() {
        let s = FlowState::new(Duration::from_secs(2));
        let coin = FlowState::turns_for(Mode::Paper, Some(Asset::Crypto));
        let _paper_coin = s.take_turns(&coin, Duration::from_millis(50)).await;
        assert!(_paper_coin.is_some());
        assert!(!s.coins_quiet(Mode::Paper));
        assert!(s.coins_quiet(Mode::Live));
        let quick = Duration::from_millis(50);
        for (mode, asset) in [
            (Mode::Live, Some(Asset::Stock)),
            (Mode::Live, Some(Asset::Crypto)),
            (Mode::Live, None),
            (Mode::Paper, Some(Asset::Stock)),
        ] {
            let which = FlowState::turns_for(mode, asset);
            assert!(
                s.take_turns(&which, quick).await.is_some(),
                "{mode:?} {asset:?} waited"
            );
        }
        // An asset not known takes both of its mode's turns, so waits on the coin Send.
        let unknown = FlowState::turns_for(Mode::Paper, None);
        assert!(s.take_turns(&unknown, quick).await.is_none());
    }

    #[test]
    fn an_old_last_trade_is_held_to_what_is_known_of_the_bid_and_ask_now() {
        let at = |last, bid, ask, quote_ms, trade_ms| {
            let t = Traded {
                last,
                bid,
                ask,
                quote_ms,
                trade_ms,
            };
            t.price(|ms| ms > 0)
        };
        let (new, old) = (Some(1), Some(0));
        let p = Some;
        // Fresh bid and ask, whatever the trade's age.
        for trade in [new, old, None] {
            assert_eq!(at(p(10.05), p(9.40), p(9.45), new, trade), p(9.45));
            assert_eq!(at(p(9.95), p(10.30), p(10.32), new, trade), p(10.30));
            assert_eq!(at(p(9.42), p(9.40), p(9.45), new, trade), p(9.42));
        }
        // One side only, or one that is no price.
        for none in [None, p(0.0), p(-1.0), p(f64::NAN), p(f64::INFINITY)] {
            assert_eq!(at(p(10.05), none, p(9.45), new, old), p(9.45));
            assert_eq!(at(p(9.95), p(10.30), none, new, old), p(10.30));
            assert_eq!(at(none, p(9.40), p(9.45), new, old), p(9.45));
            assert_eq!(at(p(10.05), none, none, new, old), None);
            assert_eq!(at(none, p(9.40), none, new, new), None);
        }
        // A crossed or an old bid and ask: the trade alone, and only one of now.
        for (bid, ask, quote) in [
            (p(10.32), p(10.30), new),
            (p(10.30), p(10.32), old),
            (p(10.30), p(10.32), None),
        ] {
            assert_eq!(at(p(9.80), bid, ask, quote, new), p(9.80));
            assert_eq!(at(p(9.80), bid, ask, quote, old), None);
            assert_eq!(at(p(9.80), bid, ask, quote, None), None);
        }
    }

    // The spread check's 1% is compared exactly, never after rounding.
    #[test]
    fn the_spread_is_compared_exactly_just_below_at_and_above_one_percent() {
        let q = |bid: f64, ask: f64| Quote {
            price: "100".into(),
            bid: Some(bid),
            ask: Some(ask),
            last: None,
            age_s: Some(0),
            src: "test".into(),
            at_ms: Some(0),
        };
        let below = spread_check("BTCUSD", Some(&q(99.50, 100.49)), false).unwrap();
        assert!(below.starts_with("Spread 1.00%"), "{below}");
        let at = spread_check("BTCUSD", Some(&q(99.50, 100.50)), false).unwrap();
        assert!(at.starts_with("Spread 1.00%"), "exactly 1%: {at}");
        assert!(!below.contains("wide") && !at.contains("wide"), "{at}");
        let above = spread_check("BTCUSD", Some(&q(99.50, 100.51)), false).unwrap();
        assert!(
            above.starts_with("Spread 1.01%"),
            "said rounded up: {above}"
        );
        assert!(above.contains("wide"), "a note, not a refusal: {above}");
        let just = spread_check("BTCUSD", Some(&q(99.50, 100.5001)), false).unwrap();
        assert!(just.contains("wide"), "1.0001% is over: {just}");
        let near = spread_check("BTCUSD", Some(&q(50_000.0, 50_010.0)), false).unwrap();
        assert!(!near.contains("wide"), "{near}");
        let one_sided = spread_check("BTCUSD", Some(&q(0.0, 100.0)), false).unwrap();
        assert!(one_sided.starts_with("Spread not known"), "{one_sided}");
        assert!(spread_check("BTCUSD", None, false).is_err(), "no price");
    }

    #[test]
    fn only_a_row_proven_to_be_elsewhere_holds_no_shares() {
        let k = Ok(Some("exit:aaaa"));
        assert!(holds_shares(true, Some("aaaa"), k, false));
        assert!(
            !holds_shares(true, Some("bbbb"), k, true),
            "another account's"
        );
        assert!(holds_shares(true, None, k, false), "this account not known");
        assert!(
            holds_shares(true, Some("bbbb"), Err(()), false),
            "key unread"
        );
        for none in [Ok(None), Ok(Some("")), Ok(Some("exit:"))] {
            assert!(!holds_shares(true, Some("aaaa"), none, false));
            assert!(
                holds_shares(true, Some("aaaa"), none, true),
                "sent here, unread"
            );
            assert!(holds_shares(true, None, none, true));
        }
        assert!(
            holds_shares(false, Some("aaaa"), Ok(None), false),
            "no binding"
        );
    }

    #[test]
    fn decimal_text_reads_in_billionths_without_floats() {
        assert_eq!(units("5000"), Some(5_000_000_000_000));
        assert_eq!(units("5000.01"), Some(5_000_010_000_000));
        assert_eq!(units("0.000000001"), Some(1));
        assert_eq!(units("-2.5"), Some(-2_500_000_000));
        assert_eq!(units("1.1234567891"), Some(1_123_456_789));
        assert_eq!(units("1e3"), None);
        assert_eq!(units(""), None);
        assert_eq!(units("."), None);
        assert_eq!(units_text(2_500_000_000), "2.5");
        assert_eq!(units_text(10_000_000_000), "10");
        assert_eq!(dollars_words("198001.5"), "$198,001.50");
        assert_eq!(dollars_words("12"), "$12.00");
        assert_eq!(dollars_words("1234567"), "$1,234,567.00");
    }

    const ONE: i128 = 1_000_000_000;

    /// Two SELLs of one stock, each filled, known, read back and shown by the positions in every
    /// way there is, and a BUY between them and now: whenever a read-back is taken, what it
    /// calls free is never more than is really free; nor is what is free by the fills known
    /// before it, however late the positions are.
    #[test]
    fn a_sale_read_back_never_frees_shares_that_are_gone() {
        const HELD: i128 = 4;
        let order = |cid: &str, q: i128| Order {
            client_ref: cid.into(),
            symbol: "SPY".into(),
            side: Side::Sell,
            qty: Some(q.to_string()),
            ..test_row().order
        };
        // Of one SELL: its size, filled, known filled before, shown gone when the next went out,
        // shown gone now, whether its rest is cancelled, and whether it is read back.
        let mut each = vec![];
        for q in 1..=2 {
            for f in 0..=q {
                for k in 0..=f {
                    for (then, now) in [(0, 0), (0, 1), (1, 1), (0, 2), (1, 2), (2, 2)] {
                        for (over, read) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                            if now <= f {
                                each.push([q, f, k, then, now, over, read]);
                            }
                        }
                    }
                }
            }
        }
        let (mut taken, mut whole) = (0, 0);
        for a in &each {
            for b in &each {
                if a[6] + b[6] == 0 || a[1] + b[1] > HELD {
                    continue;
                }
                for (bought, seen) in [(0, 0), (1, 0), (1, 1)] {
                    let sold: Vec<Sold> = [("a", HELD), ("b", HELD - a[3])]
                        .map(|(cid, held)| Sold {
                            mode: Mode::Paper,
                            client_ref: cid.into(),
                            symbol: "SPY".into(),
                            account: None,
                            held: held * ONE,
                            coming: 0,
                            qty: "1".into(),
                            at: DateTime::UNIX_EPOCH,
                        })
                        .into();
                    let shown = HELD - a[4] - b[4] + seen;
                    let held = Held::default();
                    held.write(|h| {
                        h.positions = vec![Position {
                            symbol: "SPY".into(),
                            qty: shown.to_string(),
                            long: true,
                            ..Default::default()
                        }]
                    });
                    let (mut unread, mut read) = (vec![], vec![]);
                    let mut holds = 0;
                    let mut known = 0;
                    let mut really = HELD + bought;
                    for (cid, s) in [("a", a), ("b", b)] {
                        let [q, f, k, _, _, over, asked] = *s;
                        let row = OrderRow {
                            order: order(cid, q),
                            status: "sent".into(),
                            filled_qty: Some(k.to_string()),
                            ..test_row()
                        };
                        let ended = over == 1 || f == q;
                        let rest = if ended { 0 } else { q - f };
                        really -= f + rest;
                        holds += if asked == 1 { rest } else { q - k };
                        known += if over == 1 && k == f { 0 } else { q - k };
                        if asked == 1 {
                            let o = RemoteOrder {
                                client_ref: cid.into(),
                                symbol: "SPY".into(),
                                side: Some(Side::Sell),
                                filled_qty: f.to_string(),
                                ended,
                                ..Default::default()
                            };
                            read.push((row.clone(), o));
                        }
                        unread.push(row);
                    }
                    let sale = order("c", 1);
                    let now = DateTime::UNIX_EPOCH + chrono::Duration::seconds(29);
                    let late = not_shown_yet(&sold, &sale, &held, &unread, now);
                    let most = late.map_or(shown, |(most, _)| most / ONE);
                    assert!(most - known <= really, "{a:?} {b:?} {bought} {seen}");
                    if shows_sold(&sold, &sale, &held, &unread, &unread, &read) {
                        taken += 1;
                        assert!(shown - holds <= really, "{a:?} {b:?} {bought} {seen}");
                    } else if a[4] == a[1] && b[4] == b[1] && bought == 0 {
                        panic!("all shown and not taken: {a:?} {b:?}");
                    } else {
                        whole += 1;
                    }
                    // A SELL this run did not note is never taken as shown.
                    if a[6] == 1 {
                        let b = &sold[1..];
                        assert!(!shows_sold(b, &sale, &held, &unread, &unread, &read));
                    }
                }
            }
        }
        assert!(taken > 1000 && whole > 1000, "{taken} {whole}");
    }

    fn test_row() -> OrderRow {
        OrderRow {
            id: 1,
            preview_ref: String::new(),
            order: Order {
                account: None,
                client_ref: String::new(),
                symbol: String::new(),
                side: Side::Sell,
                limit: false,
                qty: None,
                notional: None,
                limit_price: None,
                session: Session::Regular,
                stop_price: None,
                ref_price: None,
                asset: Asset::Stock,
            },
            status: String::new(),
            broker_ref: None,
            state: None,
            filled_qty: None,
            filled_avg_price: None,
            answer: None,
            created_at: String::new(),
            expires_at: String::new(),
            read_at: None,
            cancel_asked_at: None,
        }
    }

    fn standing(long: i128, short: i128, selling: i128, buying: Option<i128>) -> Standing {
        Standing {
            long: long * ONE,
            short: short * ONE,
            selling: selling * ONE,
            buying: buying.map(|b| b * ONE),
        }
    }

    #[test]
    fn a_sell_of_what_is_held_is_an_exit() {
        let s = standing(10, 0, 3, Some(0));
        assert_eq!(effect(Side::Sell, Some(7 * ONE), &s, false), Effect::Exit);
        assert_eq!(effect(Side::Sell, Some(ONE / 2), &s, false), Effect::Exit);
        assert_eq!(effect(Side::Sell, Some(7 * ONE), &s, true), Effect::Exit);
    }

    #[test]
    fn a_sell_beyond_what_is_held_is_not_an_exit() {
        let s = standing(10, 0, 3, Some(0));
        assert_eq!(
            effect(Side::Sell, Some(8 * ONE), &s, false),
            Effect::Over {
                held: 10 * ONE,
                busy: 3 * ONE,
                free: 7 * ONE
            }
        );
        assert_eq!(effect(Side::Sell, Some(8 * ONE), &s, true), Effect::Opening);
        let short = standing(0, 5, 0, Some(0));
        assert_eq!(effect(Side::Sell, Some(ONE), &short, true), Effect::Opening);
        assert_ne!(effect(Side::Sell, None, &s, false), Effect::Exit);
        assert_ne!(effect(Side::Sell, Some(0), &s, false), Effect::Exit);
    }

    #[test]
    fn a_buy_that_covers_a_short_is_an_exit() {
        let s = standing(0, 5, 0, Some(2));
        assert_eq!(effect(Side::Buy, Some(3 * ONE), &s, false), Effect::Exit);
        assert_eq!(effect(Side::Buy, Some(4 * ONE), &s, false), Effect::Opening);
        let unknown = standing(0, 5, 0, None);
        assert_eq!(
            effect(Side::Buy, Some(ONE), &unknown, false),
            Effect::Opening
        );
        assert_eq!(effect(Side::Buy, None, &s, false), Effect::Opening);
        let long = standing(4, 0, 0, Some(0));
        assert_eq!(effect(Side::Buy, Some(ONE), &long, false), Effect::Opening);
    }

    #[test]
    fn contracts_over_either_cap_are_named() {
        let cap = store::FuturesCap::default();
        let c = |order: i128, open_after: i128| Contracts {
            order: order * ONE,
            open_after: open_after * ONE,
        };
        assert_eq!(c(1, 2).over(cap), None);
        assert!(c(2, 2).over(cap).unwrap().contains("1 per order"));
        assert!(c(1, 3).over(cap).unwrap().contains("2 open"));
    }

    fn a_flow() -> Flow {
        Flow {
            id: "x",
            name: "X",
            paper_name: "X paper",
            live_name: "X LIVE",
            client_prefix: |_| "x-",
            table: |_| "x",
            risk_book: |_| store::TicketGuardBook::Schwab,
            routes: Routes {
                preview: |_| "",
                send: |_| "",
                arm: "",
                cancel: |_| "",
                end: |_| "",
            },
            preview_keys: &[],
            arm_json: |_| Value::Null,
            crypto_tif: |_| "",
        }
    }

    #[test]
    fn a_stops_sale_is_only_ever_a_sale_of_covered_shares_held_long() {
        let flow = a_flow();
        let now = ExitNow {
            id: 1,
            version: 1,
            symbol: "SPY".into(),
            account: "key".into(),
            selling: true,
            target: false,
            covers: "10.5".into(),
            buys: vec![],
            sales: vec![],
        };
        let sale = Order {
            account: None,
            client_ref: "x-1".into(),
            symbol: "SPY".into(),
            side: Side::Sell,
            limit: false,
            qty: Some("10".into()),
            notional: None,
            limit_price: None,
            session: Session::Regular,
            stop_price: None,
            ref_price: None,
            asset: Asset::Stock,
        };
        let held = |qty: &str, long: bool| {
            let h = Held::default();
            h.write(|d| {
                d.bound = Some("key".into());
                d.positions = vec![Position {
                    symbol: "SPY".into(),
                    asset: Asset::Stock,
                    qty: qty.into(),
                    long,
                    avg_price: None,
                    market_value: None,
                }];
            });
            h
        };
        let hundred = held("100", true);
        let ok = |o: &Order, n: &ExitNow, h: &Held| exit_only(&flow, o, n, h, &[]).is_ok();
        assert!(ok(&sale, &now, &hundred));
        let with = |f: fn(&mut Order)| {
            let mut o = sale.clone();
            f(&mut o);
            o
        };
        for bad in [
            with(|o| o.side = Side::Buy),
            with(|o| o.asset = Asset::Crypto),
            with(|o| o.asset = Asset::Future),
            with(|o| (o.qty, o.notional) = (None, Some("100".into()))),
            with(|o| o.symbol = "AMD".into()),
            with(|o| o.qty = Some("10.6".into())),
            with(|o| o.qty = Some("0".into())),
            with(|o| o.qty = Some("-5".into())),
            with(|o| o.qty = None),
            // Outside the regular session: at the market, and part of a share.
            with(|o| o.session = Session::Extended),
            with(|o| {
                o.session = Session::Overnight;
                (o.limit, o.limit_price) = (true, Some("9".into()));
                o.qty = Some("0.5".into());
            }),
        ] {
            assert!(!ok(&bad, &now, &hundred), "{bad:?}");
        }
        let late = with(|o| {
            o.session = Session::Extended;
            (o.limit, o.limit_price) = (true, Some("9".into()));
        });
        assert!(ok(&late, &now, &hundred));
        // A stop that is not selling, one for another account, and shares that are not there.
        let not = |f: fn(&mut ExitNow)| {
            let mut n = now.clone();
            f(&mut n);
            n
        };
        assert!(!ok(&sale, &not(|n| n.selling = false), &hundred));
        assert!(!ok(&sale, &not(|n| n.account = "other".into()), &hundred));
        assert!(!ok(&sale, &not(|n| n.covers = "9".into()), &hundred));
        assert!(!ok(&sale, &now, &held("9", true)));
        assert!(!ok(&sale, &now, &held("100", false)));
        assert!(!ok(&sale, &now, &held("0", true)));
        // Shares another sale holds are not free.
        hundred.write(|d| {
            d.open = vec![RemoteOrder {
                broker_ref: "1".into(),
                client_ref: "elsewhere".into(),
                symbol: "SPY".into(),
                side: Some(Side::Sell),
                qty: Some("91".into()),
                filled_qty: "0".into(),
                state: "accepted".into(),
                ..Default::default()
            }];
        });
        assert!(!ok(&sale, &now, &hundred));
    }

    #[test]
    fn a_count_of_shares_that_was_not_said_is_never_none_held() {
        let row = |symbol: &str, qty: &str| Position {
            symbol: symbol.into(),
            qty: qty.into(),
            long: true,
            ..Default::default()
        };
        let h = Held::default();
        h.write(|d| d.positions = vec![row("AMD", "5"), row("SPY", "?")]);
        let shares = |sym: &str| h.long_shares(sym).map(units_text);
        assert_eq!(shares("AMD").as_deref(), Some("5"));
        assert_eq!(shares("SPY"), None);
        assert_eq!(shares("QQQ").as_deref(), Some("0"));
        // Rows of the stock itself, where the plain ones may be of its options too.
        h.write(|d| {
            d.stocks = Some(StockRows {
                positions: vec![row("AMD", "3")],
                unsaid: ["AMD".to_string(), "QQQ".to_string()].into(),
                ..Default::default()
            });
        });
        assert_eq!(shares("AMD").as_deref(), Some("3"));
        assert_eq!(shares("QQQ"), None);
        assert_eq!(shares("SPY").as_deref(), Some("0"));
    }

    #[test]
    fn a_stops_sale_goes_only_in_the_session_it_was_made_for() {
        let at = |h, m, s| {
            let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
            calendar::ny_time(day, h, m) + chrono::Duration::seconds(s)
        };
        let ok = |s, t| exit_session(s, t).is_none();
        for (s, good, bad) in [
            (
                Session::Regular,
                vec![at(9, 30, 0), at(15, 59, 29)],
                vec![at(9, 29, 59), at(15, 59, 59), at(16, 0, 0), at(20, 0, 0)],
            ),
            (
                Session::Extended,
                vec![at(4, 0, 0), at(15, 59, 59), at(16, 0, 0), at(19, 59, 0)],
                vec![at(3, 59, 59), at(12, 0, 0), at(20, 0, 0)],
            ),
            (
                Session::Overnight,
                vec![at(0, 1, 0), at(3, 0, 0)],
                vec![at(4, 0, 0), at(12, 0, 0), at(20, 0, 0)],
            ),
        ] {
            for t in good {
                assert!(ok(s, t), "{s:?} at {t}");
            }
            for t in bad {
                assert!(!ok(s, t), "{s:?} at {t}");
            }
        }
    }

    #[test]
    fn only_the_orders_a_stops_sale_needs_gone_are_cancelled() {
        let w = |cid: &str, left: i128, limit: Option<Option<&str>>, mine| Way {
            row: Some(1),
            broker_ref: cid.into(),
            client_ref: cid.into(),
            left: left * 1_000_000_000,
            mine,
            limit: limit.map(|l| l.map(str::to_string)),
        };
        let way = InTheWay {
            sells: vec![
                w("s30", 30, Some(Some("11")), false),
                w("s10", 10, Some(Some("12")), false),
                w("own", 50, Some(None), true),
                w("s60", 60, Some(Some("13")), false),
            ],
            buys: vec![
                w("b9", 5, Some(Some("9")), false),
                w("b10", 5, Some(Some("10")), false),
                w("market", 5, Some(None), false),
                w("unknown", 5, None, false),
                w("own buy", 5, Some(Some("10")), true),
            ],
        };
        let gone = |short: i128, limit| -> Vec<String> {
            let out = way.owners(short * 1_000_000_000, limit);
            out.into_iter().map(|g| g.client_ref).collect()
        };
        let buys = ["b10", "market", "unknown"];
        let and = |sells: &[&'static str]| [sells, &buys].concat();
        assert_eq!(gone(0, Some("9.50")), and(&[]));
        assert_eq!(gone(-5, Some("9.50")), and(&[]));
        // One order that is enough, the smallest such.
        assert_eq!(gone(10, Some("9.50")), and(&["s10"]));
        assert_eq!(gone(25, Some("9.50")), and(&["s30"]));
        assert_eq!(gone(75, Some("9.50")), and(&["s60", "s30"]));
        assert_eq!(gone(500, Some("9.50")), and(&["s60", "s30", "s10"]));
        // At the market it could meet any buy.
        assert_eq!(gone(0, None), ["b9", "b10", "market", "unknown"]);
    }
}
