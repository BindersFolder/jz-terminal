use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alerts::Messenger;
use alpaca::Mode;
use alpaca::calls::{Cancel, Placed, Which};
use alpaca::shapes::CryptoAsset;
use alpaca::shapes::{Order, Side};
use alpaca::spec::{CryptoDraft, CryptoSpec, CryptoTif, Draft, OrderSpec, OrderType};
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use engine::OrderPort;
use engine::sessions::Session;
use serde::Deserialize;
use serde_json::{Value, json};
use store::alpaca::{
    AlpacaAnswer, AlpacaKind, AlpacaOrderRow, Book, CoinTif, NewAlpacaOrder, Taken,
};
use store::alpaca_exits::ExitStart;
use store::asset::OrderAsset;
use store::crypto::CryptoTicket;

use crate::{Answer, ApiError, App, BY, Inner};

use crate::alpaca_exits::house;
use crate::broker::bad;
pub use crate::broker::{
    CancelBody, PressBody, PreviewBody, SendBody, dollars_words, units, units_text,
};

pub type Maker = Arc<dyn Fn(alpaca::Keys) -> alpaca::Client + Send + Sync>;

/// Reads Alpaca's latest crypto quote for one pair with a mode's own keys: the JSON body.
pub type CoinQuoter =
    Arc<dyn Fn(&std::path::Path, Mode, &str) -> Result<Vec<u8>, String> + Send + Sync>;

fn env_coin_quote(root: &std::path::Path, mode: Mode, pair: &str) -> Result<Vec<u8>, String> {
    let env = station_core::Env::load(root).map_err(|_| no_key(mode).to_string())?;
    match mode {
        Mode::Paper => crate::vendors::Alpaca::from_env(&env)
            .ok_or_else(|| NO_KEY.to_string())?
            .crypto_quote(pair),
        Mode::Live => crate::vendors::AlpacaLive::from_env(&env)
            .ok_or_else(|| NO_LIVE_KEY.to_string())?
            .into_data()
            .crypto_quote(pair),
    }
}

fn book(mode: Mode) -> Book {
    match mode {
        Mode::Paper => Book::Paper,
        Mode::Live => Book::Live,
    }
}

pub struct AState {
    maker: Mutex<Maker>,
    live_maker: Mutex<Maker>,
    pub(crate) flow: Arc<crate::broker::FlowState>,
    /// What the watcher of stops and targets knows in this run.
    pub(crate) exits: crate::exits::ExitState,
    tested: Mutex<Option<Instant>>,
    look: Mutex<Look>,
    live_look: Mutex<Look>,
    looking: tokio::sync::Mutex<()>,
    live_looking: tokio::sync::Mutex<()>,
    run_salt: String,
    store_salt: std::sync::OnceLock<String>,
    pins: crate::broker::Pins,
    coin_quotes: Mutex<CoinQuoter>,
    /// The pair details each coin Preview checked, by mode (LIVE or not) and client_order_id:
    /// its sale's Send places on them with no second read.
    coins_kept: Mutex<CoinsKept>,
    /// Per mode, paper then live: one coin read-back at a time and what the last one could not
    /// read.
    coin_lanes: [Arc<tokio::sync::Mutex<()>>; 2],
    coin_problem: Mutex<[Option<String>; 2]>,
    /// Per mode: the looks, Previews, Sends, Cancels and ends in this ticket's request handlers
    /// under way, counted for the money reader, which starts no read while any is.
    busy: [std::sync::atomic::AtomicUsize; 2],
    /// Per mode, the Accounts money reader's last try, its last read, and one read at a time.
    /// Kept apart from the look: no ticket or check reads them.
    money_tried: Mutex<[Option<DateTime<Utc>>; 2]>,
    money_read: Mutex<[Option<MoneyRead>; 2]>,
    money_reading: [Arc<tokio::sync::Mutex<()>>; 2],
    /// Per mode, the page's open read: under way, or why it was not read.
    money_pending: Mutex<[Option<crate::accounts::Pending>; 2]>,
    /// Per mode, a Cancel asked since the money reader last looked, and when it first saw one.
    worked: [std::sync::atomic::AtomicBool; 2],
    quiet_from: Mutex<[Option<DateTime<Utc>>; 2]>,
    /// Per mode, the page's open read of the working orders then the positions, both answered:
    /// shown on Accounts only, never read by a look or a check; why it was not read; and one
    /// such read at a time.
    money_held: Mutex<[Option<HeldRead>; 2]>,
    held_pending: Mutex<[Option<crate::accounts::Pending>; 2]>,
    held_reading: [Arc<tokio::sync::Mutex<()>>; 2],
    /// Per mode, the transfers read after the card's money, and the money read they were last
    /// tried for: for the Accounts page's periods only.
    transfers: Mutex<[Option<TransfersRead>; 2]>,
    transfers_tried: Mutex<[Option<DateTime<Utc>>; 2]>,
}

/// The transfers of the account kept under `days_key`, read while its cash was `cash`.
struct TransfersRead {
    days_key: String,
    number: String,
    cash: Option<f64>,
    list: Vec<crate::account_days::Transfer>,
}

/// The page's open read of one mode's working orders, then its positions.
#[derive(Clone)]
struct HeldRead {
    shelf: crate::broker::Shelf,
    orders: Vec<alpaca::shapes::Order>,
}

/// The money reader's last account read of one mode.
#[derive(Clone)]
struct MoneyRead {
    at: DateTime<Utc>,
    account: alpaca::shapes::Account,
}

/// One piece of a ticket's work under way, counted until it ends.
struct Busy<'a>(&'a std::sync::atomic::AtomicUsize);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

type CoinsKept = std::collections::HashMap<(bool, String), (CryptoAsset, DateTime<Utc>)>;

/// A working row a look did not find at Alpaca: in which account (its key), missed on how many
/// looks, and when it was last asked for by its id.
#[derive(Clone, Debug)]
struct Missed {
    id: String,
    cid: String,
    account: String,
    looks: u32,
    asked: DateTime<Utc>,
}

#[derive(Default, Clone)]
struct Look {
    at: Option<DateTime<Utc>>,
    account: Option<alpaca::shapes::Account>,
    shelf: crate::broker::Shelf,
    /// The open orders this look read, where that read answered in full: shown on Accounts.
    orders: Option<Vec<alpaca::shapes::Order>>,
    problem: Option<String>,
    /// The account, positions and orders reads of this look all answered.
    whole: bool,
    /// This ticket's working rows Alpaca said it does not have. One missed on two looks is gone:
    /// no longer counted, and asked for again only every GONE_AGAIN.
    missed: Vec<Missed>,
}

impl Look {
    fn gone(&self, key: &str) -> Vec<String> {
        self.missed
            .iter()
            .filter(|m| m.looks >= 2 && m.account == key)
            .map(|m| m.cid.clone())
            .collect()
    }
}

impl Default for AState {
    fn default() -> Self {
        Self {
            maker: Mutex::new(Arc::new(alpaca::Client::new)),
            live_maker: Mutex::new(Arc::new(|k| alpaca::Client::for_mode(Mode::Live, k))),
            flow: Arc::new(crate::broker::FlowState::new(READ_BACK_AFTER)),
            exits: Default::default(),
            tested: Mutex::new(None),
            look: Default::default(),
            live_look: Default::default(),
            looking: Default::default(),
            live_looking: Default::default(),
            run_salt: crate::broker::random_hex(16),
            store_salt: Default::default(),
            pins: Default::default(),
            coin_quotes: Mutex::new(Arc::new(env_coin_quote)),
            coins_kept: Default::default(),
            coin_lanes: Default::default(),
            coin_problem: Default::default(),
            busy: Default::default(),
            money_tried: Default::default(),
            money_read: Default::default(),
            money_reading: Default::default(),
            money_pending: Default::default(),
            worked: Default::default(),
            quiet_from: Default::default(),
            money_held: Default::default(),
            held_pending: Default::default(),
            held_reading: Default::default(),
            transfers: Default::default(),
            transfers_tried: Default::default(),
        }
    }
}

fn mode_index(mode: Mode) -> usize {
    match mode {
        Mode::Paper => 0,
        Mode::Live => 1,
    }
}

impl AState {
    fn keep_coin(&self, mode: Mode, cid: &str, asset: &CryptoAsset, now: DateTime<Utc>) {
        let mut kept = self.coins_kept.lock().expect("alpaca");
        kept.retain(|_, (_, at)| now - *at < COIN_KEPT_FOR);
        kept.insert((mode == Mode::Live, cid.to_string()), (asset.clone(), now));
    }

    fn kept_coin(&self, mode: Mode, cid: &str) -> Option<CryptoAsset> {
        let kept = self.coins_kept.lock().expect("alpaca");
        kept.get(&(mode == Mode::Live, cid.to_string()))
            .map(|(a, _)| a.clone())
    }

    pub fn use_client(&self, m: Maker) {
        *self.maker.lock().expect("alpaca") = m;
    }

    pub fn use_coin_quotes(&self, q: CoinQuoter) {
        *self.coin_quotes.lock().expect("alpaca") = q;
    }

    /// How often, and for how long, a stop's sale asks whether a cancel is over.
    pub fn use_cancel_looks(&self, every: Duration, within: Duration) {
        self.flow.use_cancel_looks(every, within);
    }

    pub fn use_live_client(&self, m: Maker) {
        *self.live_maker.lock().expect("alpaca") = m;
    }

    fn salt(&self, store: &store::Store) -> Option<&str> {
        if self.store_salt.get().is_none() {
            let s = store
                .alpaca_scope_salt(&crate::broker::random_hex(16))
                .ok()?;
            let _ = self.store_salt.set(s);
        }
        self.store_salt.get().map(String::as_str)
    }

    /// The account's private key: the same across starts, kept with a Preview and read again
    /// at Send, never sent to the screen. None while the store cannot give its salt.
    pub(crate) fn bind_key(
        &self,
        store: &store::Store,
        id: &alpaca::shapes::AccountId,
    ) -> Option<String> {
        Some(digest(
            &[b"alpaca bind:", self.salt(store)?.as_bytes(), id.bytes()],
            16,
        ))
    }

    /// The key a screen of this run is shown for the account `id`.
    pub fn screen_key(
        &self,
        store: &store::Store,
        id: &alpaca::shapes::AccountId,
    ) -> Option<String> {
        self.bind_key(store, id).map(|k| self.shown_key(&k))
    }

    /// The key the screen compares, made from the private one and this run's own salt.
    fn shown_key(&self, bound: &str) -> String {
        digest(&[self.run_salt.as_bytes(), bound.as_bytes()], 8)
    }

    fn look(&self, mode: Mode) -> &Mutex<Look> {
        match mode {
            Mode::Paper => &self.look,
            Mode::Live => &self.live_look,
        }
    }

    fn looking(&self, mode: Mode) -> &tokio::sync::Mutex<()> {
        match mode {
            Mode::Paper => &self.looking,
            Mode::Live => &self.live_looking,
        }
    }

    pub async fn hold_sends(&self) -> crate::broker::Turns {
        self.flow.hold_sends().await
    }

    /// Waits for the coin reads a view started after its answer.
    pub async fn coin_reads_done(&self) {
        for lane in &self.coin_lanes {
            drop(lane.lock().await);
        }
    }

    pub fn use_read_back_after(&self, d: Duration) {
        self.flow.use_read_back_after(d);
    }

    /// Waits for the Accounts money reads under way.
    pub async fn money_reads_done(&self) {
        for one in self.money_reading.iter().chain(&self.held_reading) {
            drop(one.lock().await);
        }
    }

    fn busy(&self, mode: Mode) -> Busy<'_> {
        let n = &self.busy[mode_index(mode)];
        n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Busy(n)
    }

    /// No look, Preview, Send, Cancel or end of this ticket under way in the mode.
    fn idle(&self, mode: Mode) -> bool {
        self.busy[mode_index(mode)].load(std::sync::atomic::Ordering::SeqCst) == 0
    }

    /// Said by a Cancel, which also clears the look's time. Reads no clock: the reader times its
    /// quiet from when it next sees it.
    fn worked(&self, mode: Mode) {
        self.worked[mode_index(mode)].store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// When the money reader first saw a Cancel in this mode, as of `now`.
    fn worked_at(&self, mode: Mode, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let i = mode_index(mode);
        let mut q = self.quiet_from.lock().expect("alpaca");
        if self.worked[i].swap(false, std::sync::atomic::Ordering::SeqCst) {
            q[i] = Some(now);
        }
        q[i]
    }
}

const LOOK_EVERY: chrono::Duration = chrono::Duration::seconds(10);
/// How long a coin Preview's pair details are kept for its Send (a builder default; a Preview
/// is held two minutes).
const COIN_KEPT_FOR: chrono::Duration = chrono::Duration::minutes(10);
/// How often a row Alpaca did not have is asked for again (a builder default).
const GONE_AGAIN: chrono::Duration = chrono::Duration::minutes(5);
const READ_BACK_AFTER: Duration = Duration::from_secs(2);
/// How long one coin read-back may take (a builder default).
const COIN_READS_WITHIN: Duration = Duration::from_secs(60);

const SRC_HELD_POSITIONS: &str =
    "Alpaca's paper positions less its working sells, as last read (GET /v2/positions, /v2/orders)";
const SRC_HELD_ACCOUNT: &str = "Alpaca's paper account, as last read (GET /v2/account)";
const SRC_HELD_ORDERS: &str = "table alpaca_orders (this ticket's own orders)";
const SRC_ROWS: &str = "table alpaca_orders (this ticket's own orders, read from Alpaca's paper account at most every 10 seconds)";
const SRC_LIVE_ROWS: &str = "table alpaca_live_orders (this ticket's own live orders, read from Alpaca's live account at most every 10 seconds)";

const SRC_SWITCH: &str =
    "table alpaca_trading, row 1 (signed with the seal key; no row or a bad signature is off)";

/// The switch read off inside a read or a check: what becomes of a Preview is the flow's to say.
fn trading_off(mode: Mode) -> String {
    crate::broker::switched_off(&FLOW, mode.into())
}

fn mode_words(mode: Mode) -> &'static str {
    match mode {
        Mode::Paper => "Alpaca paper",
        Mode::Live => "Alpaca LIVE",
    }
}

fn client_prefix(mode: Mode) -> &'static str {
    match mode {
        Mode::Paper => "jz-ap-",
        Mode::Live => "jz-al-",
    }
}

const SRC_LIVE_SWITCH: &str =
    "table alpaca_live_trading, row 1 (signed with the seal key; no row or a bad signature is off)";

const NO_KEY: &str = "the Alpaca Key ID and Secret are not both set (Setup, Alpaca)";
const NO_LIVE_KEY: &str =
    "the live Alpaca Key ID and Secret are not both saved (station vendor-key alpaca-live)";

fn trading_text(mode: Mode, on: bool, by: &str, at: &str) -> String {
    match mode {
        Mode::Paper => format!("alpaca_trading|{on}|{by}|{at}"),
        Mode::Live => format!("alpaca_live_trading|{on}|{by}|{at}"),
    }
}

fn cap_text(dollars: i64, at: &str) -> String {
    format!("alpaca_live_cap|{dollars}|{at}")
}

fn session<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    headers: &HeaderMap,
) -> Result<String, ApiError> {
    app.require(headers)?;
    app.token(headers)
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))
}

fn body<T>(b: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    b.map(|Json(x)| x).map_err(|_| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Reload this page: the program was updated",
        )
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// Alpaca's quote for a session's checks, and the same as the averaging-down check reads it.
    pub(crate) async fn alpaca_session_traded(
        &self,
        symbol: &str,
    ) -> Option<(engine::sessions::QuoteSeen, crate::broker::Traded)> {
        let seen = self.alpaca_session_quote(symbol).await?;
        // That has one time, the later of its two: the answer just kept has both. Only a kept
        // one is taken, so an exit never waits for a second read.
        let one = [symbol.to_string()];
        let kept = tokio::time::timeout(Duration::ZERO, self.alpaca_quotes_json(&one)).await;
        let traded = kept
            .ok()
            .and_then(|r| r.ok()?.0.into_iter().next())
            .map(|v| crate::broker::Traded::of(&v, "quote_time_ms", "last_trade_ms"));
        Some((seen, traded.unwrap_or_default()))
    }

    /// The same for the overnight session.
    pub(crate) async fn alpaca_night_traded(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
    ) -> Option<(engine::sessions::QuoteSeen, crate::broker::Traded)> {
        let v = self.alpaca_night_row(symbol, now).await?;
        let traded = crate::broker::Traded::of(&v, "quote_time_ms", "last_trade_ms");
        Some((crate::alpaca_market::quote_seen(symbol, &v), traded))
    }

    pub(crate) fn alpaca_replay_executions(
        &self,
        symbol: &str,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
        include_live: bool,
    ) -> Result<(Vec<crate::replays::BrokerExecution>, usize), String> {
        let number = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.);
        let widen = chrono::Duration::days(1);
        let q_from = crate::replays::stamp_utc(from - widen);
        let q_to = crate::replays::stamp_utc(to + widen);
        let rows = self
            .store()
            .alpaca_orders_between(symbol, &q_from, &q_to, include_live)
            .map_err(|e| format!("Alpaca executions unavailable: {e}"))?;
        let mut out = Vec::new();
        let mut skipped = 0usize;
        for (live, r) in rows {
            let raw_at = r.read_at.or(r.answered_at).unwrap_or(r.created_at);
            let Some(dt) = crate::replays::parse_broker_time(&raw_at) else {
                skipped += 1;
                continue;
            };
            if dt < from || dt > to {
                continue;
            }
            let filled_qty = r.filled_qty.as_deref().and_then(number);
            out.push(crate::replays::BrokerExecution {
                broker: "Alpaca".into(),
                mode: if live { "LIVE" } else { "PAPER" }.into(),
                account: if live { "live".into() } else { "paper".into() },
                symbol: r.symbol,
                side: r.side.to_ascii_uppercase(),
                order_type: r.order_type,
                qty: r
                    .qty
                    .as_deref()
                    .and_then(number)
                    .or(filled_qty)
                    .unwrap_or_default(),
                filled_qty,
                price: r.filled_avg_price.as_deref().and_then(number),
                limit_price: r.limit_price.as_deref().and_then(number),
                latest_limit_price: None,
                session: r.session,
                state: r.state.unwrap_or(r.status),
                latest_state: None,
                commission: None,
                strategy: None,
                at: crate::replays::stamp_utc(dt),
                src: format!("alpaca row {}", r.id),
            });
        }
        Ok((out, skipped))
    }

    fn apaper_on_row(&self, mode: Mode, r: Option<(bool, String, String, String)>) -> bool {
        let Some((on, by, at, sig)) = r else {
            return false;
        };
        on && engine::seal::row_signed(&self.root, &trading_text(mode, on, &by, &at), &sig)
    }

    pub(crate) fn alpaca_on(&self, mode: Mode) -> bool {
        let Ok(r) = self.store().apaper_trading(book(mode)) else {
            return false;
        };
        self.apaper_on_row(mode, r)
    }

    pub(crate) fn live_cap(&self) -> anyhow::Result<i64> {
        self.store()
            .alive_cap(&|d, at, sig| engine::seal::row_signed(&self.root, &cap_text(d, at), sig))
    }

    pub(crate) fn apaper_on(&self) -> bool {
        self.alpaca_on(Mode::Paper)
    }

    /// The 30 newest rows, and every working, sending or unclear row past them, as one read sees them.
    fn alpaca_shown(&self, book: Book) -> anyhow::Result<Vec<AlpacaOrderRow>> {
        // Newest first, so the first 30 are the 30 newest; past them only what may be at Alpaca.
        let rows = self.store().apaper_shown(book, 30, &ENDED)?;
        Ok(rows
            .into_iter()
            .enumerate()
            .filter(|(i, r)| *i < 30 || r.status != "sent" || working(r))
            .map(|(_, r)| r)
            .collect())
    }

    pub(crate) fn alpaca_held(&self) -> crate::held::Held {
        use crate::held::{Account, Fill, Held, Mode, Order, Position};
        const BROKER: &str = "Alpaca";
        let mut h = Held::default();
        let live = self.alpaca.live_look.lock().expect("alpaca").clone();
        let fresh = live.shelf.at.filter(|_| live.shelf.fresh(self.host.now()));
        h.live_reads.push((BROKER, fresh));
        if fresh.is_some() {
            let read_at = fresh.map(store::stamp);
            for (s, q) in &live.shelf.positions {
                h.positions.push(Position {
                    broker: BROKER,
                    mode: Mode::Live,
                    symbol: s.clone(),
                    qty: units_text(*q),
                    free: units_text(live.shelf.free(s, *q)),
                    avg_price: None,
                    value: None,
                    read_at: read_at.clone(),
                    src: SRC_HELD_POSITIONS,
                });
            }
        }
        let on = self.apaper_on();
        if on {
            let l = self.alpaca.look.lock().expect("alpaca").clone();
            let read_at = l.at.map(store::stamp);
            for (s, q) in &l.shelf.positions {
                h.positions.push(Position {
                    broker: BROKER,
                    mode: Mode::Paper,
                    symbol: s.clone(),
                    qty: units_text(*q),
                    free: units_text(l.shelf.free(s, *q)),
                    avg_price: None,
                    value: None,
                    read_at: read_at.clone(),
                    src: SRC_HELD_POSITIONS,
                });
            }
            if let Some(a) = &l.account {
                h.accounts.push(Account {
                    broker: BROKER,
                    mode: Mode::Paper,
                    buying_power: units(&a.buying_power).map(|n| n as f64 / 1e9),
                    cash: units(&a.cash).map(|n| n as f64 / 1e9),
                    blocked: a.trading_blocked || a.account_blocked,
                    read_at,
                    src: SRC_HELD_ACCOUNT,
                });
            }
        }
        let rows = self.alpaca_shown(Book::Paper).unwrap_or_default();
        // Crypto rows never reach ASKJ, the books, the bots or the alerts.
        for r in rows.into_iter().filter(|r| r.asset != OrderAsset::Crypto) {
            let state = r.state.clone().unwrap_or_else(|| r.status.clone());
            let pending = matches!(r.status.as_str(), "sending" | "unclear");
            if working(&r) || pending {
                h.orders.push(Order {
                    broker: BROKER,
                    mode: Mode::Paper,
                    symbol: r.symbol.clone(),
                    side: r.side.clone(),
                    order_type: r.order_type.clone(),
                    size: match (&r.qty, &r.notional) {
                        (Some(q), _) => format!("{q} shares"),
                        (_, Some(n)) => format!("${n}"),
                        _ => String::new(),
                    },
                    limit_price: r.limit_price.clone(),
                    state: if pending {
                        r.status.clone()
                    } else {
                        state.clone()
                    },
                    src: SRC_HELD_ORDERS,
                });
            }
            if r.filled_qty.as_deref().and_then(units).unwrap_or(0) > 0 {
                h.fills.push(Fill {
                    broker: BROKER,
                    mode: Mode::Paper,
                    symbol: r.symbol,
                    side: r.side,
                    qty: r.filled_qty.unwrap_or_default(),
                    avg_price: r.filled_avg_price,
                    state,
                    at: r.read_at.unwrap_or(r.created_at),
                    src: SRC_HELD_ORDERS,
                });
            }
        }
        h
    }

    pub(crate) async fn alpaca_look_read(
        &self,
    ) -> (crate::held::Held, Option<String>, Option<String>) {
        let mut read_ats = vec![];
        let mut problems = vec![];
        if self.apaper_on() {
            look(self, Mode::Paper).await;
            let l = self.alpaca.look.lock().expect("alpaca").clone();
            if let Some(at) = l.at {
                read_ats.push(store::stamp(at));
            }
            if let Some(p) = l.problem {
                problems.push(format!("PAPER: {p}"));
            }
        }
        if self.alpaca_on(Mode::Live) || self.live_open_orders() > 0 {
            look(self, Mode::Live).await;
            let l = self.alpaca.live_look.lock().expect("alpaca").clone();
            if let Some(at) = l.at {
                read_ats.push(store::stamp(at));
            }
            if let Some(p) = l.problem {
                problems.push(format!("LIVE: {p}"));
            }
        }
        let read_at = read_ats.into_iter().max();
        let problem = (!problems.is_empty()).then(|| problems.join("; "));
        (self.alpaca_held(), read_at, problem)
    }

    pub(crate) fn alpaca_client(&self, mode: Mode) -> Result<alpaca::Client, String> {
        if !self.alpaca_on(mode) {
            return Err(trading_off(mode));
        }
        self.alpaca_client_any(mode)
    }

    /// Whether this mode's keys are there at all.
    pub(crate) fn alpaca_keyed(&self, live: bool) -> bool {
        let mode = if live { Mode::Live } else { Mode::Paper };
        self.alpaca_client_any(mode).is_ok()
    }

    pub(crate) fn alpaca_client_any(&self, mode: Mode) -> Result<alpaca::Client, String> {
        let env = station_core::Env::load(&self.root);
        let env = env.map_err(|_| no_key(mode).to_string())?;
        let (keys, make) = match mode {
            Mode::Paper => (
                crate::vendors::Alpaca::from_env(&env)
                    .ok_or_else(|| NO_KEY.to_string())?
                    .trading_keys()?,
                self.alpaca.maker.lock().expect("alpaca").clone(),
            ),
            Mode::Live => (
                crate::vendors::AlpacaLive::from_env(&env)
                    .ok_or_else(|| NO_LIVE_KEY.to_string())?
                    .trading_keys()?,
                self.alpaca.live_maker.lock().expect("alpaca").clone(),
            ),
        };
        let client = make(keys);
        if client.mode() != mode {
            return Err(format!(
                "the client made for {} is not a {} client: nothing was asked",
                mode.word(),
                mode.word()
            ));
        }
        Ok(client)
    }

    /// The client of an order's checks: a stop that is on still sells with the switch off.
    fn alpaca_client_for(
        &self,
        held: &crate::broker::Held,
        mode: Mode,
    ) -> Result<alpaca::Client, String> {
        if held.exit_sale() {
            self.alpaca_client_any(mode)
        } else {
            self.alpaca_client(mode)
        }
    }

    fn alpaca_client_reading(&self, mode: Mode) -> Result<alpaca::Client, String> {
        match mode {
            Mode::Paper => self.alpaca_client(mode),
            Mode::Live => self.alpaca_client_any(mode),
        }
    }

    pub(crate) fn live_open_orders(&self) -> usize {
        let (working, sending) = self.live_counts();
        working + sending
    }

    /// Live orders working or unclear, and live Sends taken and not yet answered (they may still
    /// reach Alpaca), each read once.
    pub(crate) fn live_counts(&self) -> (usize, usize) {
        let s = self.store();
        let w = s
            .apaper_with(Book::Live, "sent")
            .unwrap_or_default()
            .iter()
            .filter(|r| working(r))
            .count();
        let n = |st: &str| s.apaper_with(Book::Live, st).map(|v| v.len()).unwrap_or(0);
        (w + n("unclear"), n("sending"))
    }

    /// This ticket's coin orders of a mode taken by a Send whose answer is not known yet; None
    /// when the store did not read.
    pub(crate) fn coin_sends_alpaca(&self, live: bool) -> Option<usize> {
        let b = if live { Book::Live } else { Book::Paper };
        let mut n = 0;
        for st in ["sending", "unclear"] {
            let rows = self.store().apaper_with(b, st).ok()?;
            n += rows
                .iter()
                .filter(|r| r.asset == OrderAsset::Crypto)
                .count();
        }
        Some(n)
    }

    fn apaper_client(&self) -> Result<alpaca::Client, String> {
        self.alpaca_client(Mode::Paper)
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// One mode's card for the Accounts page and the money strip: the ticket's own last look as
    /// published, never a read or a look of its own, so no request or lock a ticket needs is
    /// taken. With the switch off the money reader still reads it; the card says orders are
    /// blocked.
    pub(crate) fn alpaca_money_card(&self, live: bool, day: &str) -> crate::accounts::Acct {
        let mode = if live { Mode::Live } else { Mode::Paper };
        let blocked = (!self.alpaca_on(mode)).then_some(crate::accounts::TICKET_OFF);
        let l = self.alpaca.look(mode).lock().expect("alpaca").clone();
        // A Cancel clears the look's time so the ticket looks again at once; its positions keep
        // that look's time.
        let looked = l.at.or(l.shelf.at);
        // The money reader's read counts only when asked after the ticket's look and of the
        // account that look read.
        let read = self.alpaca.money_read.lock().expect("alpaca")[mode_index(mode)]
            .clone()
            .filter(|r| {
                looked.is_none_or(|t| r.at > t)
                    && l.account.as_ref().is_none_or(|x| x.id == r.account.id)
            });
        let (account, at, by) = match &read {
            Some(r) => (Some(&r.account), Some(r.at), "the money reader"),
            None => (l.account.as_ref(), looked, "the ticket"),
        };
        let pending = self.alpaca.money_pending.lock().expect("alpaca")[mode_index(mode)].clone();
        if at.is_none() {
            let mut a = crate::accounts::off(
                "Alpaca",
                live,
                "not read yet: read about once a minute while this shows, and by the ticket",
            );
            a.pending(pending.as_ref());
            a.blocked = blocked;
            return a;
        }
        let money = account.map(|x| crate::accounts::AlpacaMoney {
            number: x.number.clone(),
            cash: x.cash.clone(),
            buying_power: x.buying_power.clone(),
            equity: x.equity.clone(),
            last_equity: x.last_equity.clone(),
            figures: x.figures.clone(),
        });
        // Positions and working orders: the look's or the page's, whichever was read last.
        let page = self.alpaca.money_held.lock().expect("alpaca")[mode_index(mode)]
            .clone()
            .filter(|h| l.shelf.at.is_none_or(|t| h.shelf.at > Some(t)));
        let (shelf, orders, held_by) = match &page {
            Some(h) => (&h.shelf, Some(&h.orders), "the Accounts page"),
            None => (&l.shelf, l.orders.as_ref(), "the ticket"),
        };
        let mut a = crate::accounts::alpaca_acct_by(live, money.as_ref(), by, shelf, held_by, at);
        // Another account behind the same keys keeps days of its own.
        if let Some(k) = account.and_then(|x| self.alpaca.bind_key(self.store(), &x.id)) {
            a.days_key = format!("{}:{k}", a.key);
        }
        let src = format!(
            "Alpaca's {} working orders, GET /v2/orders?status=open, as {held_by} last read them: stocks and coins",
            if live { "live" } else { "paper" }
        );
        let rows = match orders {
            Some(o) if !o.is_empty() => self
                .store()
                .apaper_shown(book(mode), 30, &ENDED)
                .unwrap_or_default(),
            _ => vec![],
        };
        a.work(shelf.at, src, orders.map(|o| works(o, &rows)));
        a.held_pending(self.alpaca.held_pending.lock().expect("alpaca")[mode_index(mode)].as_ref());
        a.problem = match read {
            Some(_) => l.problem.and_then(|p| not_of_account(&p)),
            None => l.problem,
        };
        a.orders = accounts_counts(self.store(), live, day);
        a.pending(pending.as_ref());
        a.blocked = blocked;
        a
    }

    /// The money reader, started by a signed-in GET of the accounts, for each mode with a key,
    /// its ticket switch on or off. It reads only GET /v2/account, once, in the room coin read-backs take (never the
    /// room kept for Previews' and Sends' reads or for placing), at most every MONEY_READ_EVERY
    /// and one read at a time, only while the ticket has not looked for TICKET_QUIET_FOR and
    /// none of the looks, Previews, Sends, Cancels or ends in this ticket's request handlers is
    /// under way; a refused or failed read is dropped, never tried again or waited for. Its
    /// read's time is when it was asked. It takes no lock a ticket takes and writes nothing a
    /// ticket or a check reads.
    pub(crate) fn alpaca_money_reads(&self) {
        for mode in [Mode::Paper, Mode::Live] {
            self.alpaca_money_read(mode);
        }
    }

    fn alpaca_money_read(&self, mode: Mode) {
        use crate::accounts::MONEY_READ_EVERY;
        let now = self.host.now();
        if !self.alpaca_quiet(mode, now) {
            return;
        }
        let i = mode_index(mode);
        let Ok(one) = self.alpaca.money_reading[i].clone().try_lock_owned() else {
            return;
        };
        {
            let mut tried = self.alpaca.money_tried.lock().expect("alpaca");
            if tried[i].is_some_and(|t| now >= t && now - t < MONEY_READ_EVERY) {
                return;
            }
            tried[i] = Some(now);
        }
        // Read only, so the switch does not gate it; with no key nothing is asked.
        let Ok(client) = self.alpaca_client_any(mode) else {
            return;
        };
        let client = client.spare();
        let a = self.app();
        tokio::spawn(async move {
            let _one = one;
            let at = a.host.now();
            if !a.alpaca_quiet(mode, at) {
                return a.alpaca_read_ended(mode, at, Err(crate::accounts::TICKET_BUSY.into()));
            }
            let read = off_task(move || client.account()).await;
            a.alpaca_read_ended(mode, at, read.map_err(|e| format!("not read: {e}")));
        });
    }

    /// The ticket has not looked in this mode for TICKET_QUIET_FOR, nor cancelled since the
    /// reader first saw it, and none of its work is under way there.
    fn alpaca_quiet(&self, mode: Mode, now: DateTime<Utc>) -> bool {
        let at = self.alpaca.look(mode).lock().expect("alpaca").at;
        let worked = self.alpaca.worked_at(mode, now);
        self.alpaca.idle(mode)
            && [at, worked]
                .into_iter()
                .flatten()
                .all(|t| now >= t && now - t >= crate::accounts::TICKET_QUIET_FOR)
    }

    /// What is held at Alpaca, as the ticket or the Accounts page last read it.
    fn alpaca_held_stocks(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for mode in [Mode::Paper, Mode::Live] {
            let looked = self.alpaca.look(mode).lock().expect("alpaca");
            out.extend(looked.shelf.positions.iter().map(|p| p.0.clone()));
        }
        for h in self.alpaca.money_held.lock().expect("alpaca").iter() {
            let held = h.iter().flat_map(|h| &h.shelf.positions);
            out.extend(held.map(|p| p.0.clone()));
        }
        out
    }

    /// The page's open (and Refresh): each Alpaca mode with a key whose money, the look's or the
    /// reader's, is older than PAGE_READ_EVERY, read now as the money reader reads (GET
    /// /v2/account, once, in the same room), its card saying it is reading until it lands. The
    /// ticket's quiet after a look or Cancel does not hold it back; work under way in the ticket
    /// does, said on the card.
    pub(crate) fn alpaca_page_reads(&self) {
        for mode in [Mode::Paper, Mode::Live] {
            self.alpaca_page_read(mode);
            self.alpaca_page_held(mode);
        }
    }

    /// The page's open (and Refresh): each Alpaca mode's working orders, then its positions,
    /// where neither a look nor an earlier page read gave them within PAGE_READ_EVERY. Read in
    /// the spare room the money reader takes (never the room kept for Previews', Sends' and
    /// coin sales' reads), one such read at a time, only while no ticket work is under way
    /// (checked before each call: work that starts between them drops the pair), and kept only
    /// when both answered in full, apart from the look: no look or check reads it. Alpaca paces
    /// by the minute alone, so a sale after it waits for nothing.
    fn alpaca_page_held(&self, mode: Mode) {
        use crate::accounts::{PAGE_READ_EVERY, Pending, TICKET_BUSY};
        let i = mode_index(mode);
        let Ok(client) = self.alpaca_client_any(mode) else {
            return;
        };
        let now = self.host.now();
        let looked = {
            let l = self.alpaca.look(mode).lock().expect("alpaca");
            l.orders.as_ref().and(l.shelf.at)
        };
        let read = self.alpaca.money_held.lock().expect("alpaca")[i]
            .as_ref()
            .and_then(|h| h.shelf.at);
        if [looked, read]
            .into_iter()
            .flatten()
            .any(|t| now >= t && now - t < PAGE_READ_EVERY)
        {
            return;
        }
        let pending = |p: Option<Pending>| {
            self.alpaca.held_pending.lock().expect("alpaca")[i] = p;
        };
        let busy = |at: DateTime<Utc>| {
            Some(Pending::NotRead {
                why: TICKET_BUSY.into(),
                since: at,
            })
        };
        if !self.alpaca.idle(mode) {
            return pending(busy(now));
        }
        let Ok(one) = self.alpaca.held_reading[i].clone().try_lock_owned() else {
            return;
        };
        pending(Some(Pending::Reading));
        let client = Arc::new(client.spare());
        let a = self.app();
        tokio::spawn(async move {
            let _one = one;
            let at = a.host.now();
            let ended = |p: Option<Pending>| {
                a.alpaca.held_pending.lock().expect("alpaca")[i] = p;
            };
            let failed = |what: &str, e: &str| {
                Some(Pending::NotRead {
                    why: format!("positions and orders not read: {what}: {e}"),
                    since: at,
                })
            };
            if !a.alpaca.idle(mode) {
                return ended(busy(at));
            }
            let c = client.clone();
            let open = match off_task(move || c.open_orders(500)).await {
                Ok(o) if o.len() >= 500 => return ended(failed("open orders", "500 or more")),
                Ok(o) => o,
                Err(e) => return ended(failed("open orders", &e)),
            };
            if !a.alpaca.idle(mode) {
                return ended(busy(at));
            }
            let c = client.clone();
            let positions = match off_task(move || c.positions()).await {
                Ok(p) => p,
                Err(e) => return ended(failed("positions", &e)),
            };
            if let Some(bad) = positions
                .iter()
                .find(|p| p.side == "long" && units(&p.qty).is_none())
            {
                let e = format!("{} quantity did not read", bad.symbol);
                return ended(failed("positions", &e));
            }
            let mut shelf = crate::broker::Shelf::default();
            shelf.read(
                at,
                positions
                    .iter()
                    .filter(|p| p.side == "long" && !p.asset.is_crypto())
                    .filter_map(shelf_row),
            );
            a.alpaca.money_held.lock().expect("alpaca")[i] = Some(HeldRead {
                shelf,
                orders: open,
            });
            ended(None);
        });
    }

    fn alpaca_page_read(&self, mode: Mode) {
        use crate::accounts::{PAGE_READ_EVERY, Pending, TICKET_BUSY};
        let i = mode_index(mode);
        let Ok(client) = self.alpaca_client_any(mode) else {
            return;
        };
        let now = self.host.now();
        let looked = {
            let l = self.alpaca.look(mode).lock().expect("alpaca");
            l.account.as_ref().and(l.at)
        };
        let read = self.alpaca.money_read.lock().expect("alpaca")[i]
            .as_ref()
            .map(|r| r.at);
        if [looked, read]
            .into_iter()
            .flatten()
            .any(|t| now >= t && now - t < PAGE_READ_EVERY)
        {
            return;
        }
        let pending = |p: Option<Pending>| {
            self.alpaca.money_pending.lock().expect("alpaca")[i] = p;
        };
        if !self.alpaca.idle(mode) {
            return pending(Some(Pending::NotRead {
                why: TICKET_BUSY.into(),
                since: now,
            }));
        }
        let Ok(one) = self.alpaca.money_reading[i].clone().try_lock_owned() else {
            // The reader's own read is under way: it lands for this open.
            return pending(Some(Pending::Reading));
        };
        self.alpaca.money_tried.lock().expect("alpaca")[i] = Some(now);
        pending(Some(Pending::Reading));
        let client = client.spare();
        let a = self.app();
        tokio::spawn(async move {
            let _one = one;
            let at = a.host.now();
            if !a.alpaca.idle(mode) {
                return a.alpaca_read_ended(mode, at, Err(TICKET_BUSY.into()));
            }
            let read = off_task(move || client.account()).await;
            a.alpaca_read_ended(mode, at, read.map_err(|e| format!("not read: {e}")));
        });
    }

    /// The transfers read since this Alpaca card's cash last changed; None for any other card.
    pub(crate) fn alpaca_transfers_of(
        &self,
        a: &crate::accounts::Acct,
    ) -> Option<Vec<crate::account_days::Transfer>> {
        self.alpaca
            .transfers
            .lock()
            .expect("alpaca")
            .iter()
            .flatten()
            .find(|t| t.days_key == a.days_key && t.cash == a.figure("cash"))
            .map(|t| t.list.clone())
    }

    /// The transfers last listed for the account, though its cash changed since: a fill changes it
    /// too.
    pub(crate) fn alpaca_transfers_last(
        &self,
        days_key: &str,
    ) -> Option<Vec<crate::account_days::Transfer>> {
        let all = self.alpaca.transfers.lock().expect("alpaca");
        let mut read = all.iter().flatten();
        read.find(|t| t.days_key == days_key)
            .map(|t| t.list.clone())
    }

    /// The day's result the loss lockout goes by: Alpaca's figure less the transfers last listed.
    /// With none listed yet, or one that cannot be told, Alpaca's own: never unknown, which would
    /// let every buy through.
    pub(crate) fn alpaca_day(&self, live: bool, number: &str, raw: f64) -> f64 {
        let read = &self.alpaca.transfers.lock().expect("alpaca")[usize::from(live)];
        read.as_ref()
            .filter(|t| t.number == number)
            .and_then(|t| crate::account_days::day_less_moved(raw, &t.list, self.host.now()))
            .unwrap_or(raw)
    }

    /// Each mode's transfers, read once after each read of its card's money, in the spare room the
    /// money reader takes and only while no ticket work is under way. A failed read waits for the
    /// money's next. The live prices are told what is held along with it.
    pub(crate) async fn alpaca_transfers_read(&self) {
        self.alpaca_market.set_held(self.alpaca_held_stocks());
        let now = self.host.now();
        let from = crate::account_days::reach(now).to_string();
        for mode in [Mode::Paper, Mode::Live] {
            let i = mode_index(mode);
            let card =
                self.alpaca_money_card(mode == Mode::Live, &crate::ticket_guard::day_start(now));
            if card.read_at.is_none() || !self.alpaca.idle(mode) {
                continue;
            }
            let Ok(client) = self.alpaca_client_any(mode) else {
                continue;
            };
            {
                let mut tried = self.alpaca.transfers_tried.lock().expect("alpaca");
                if tried[i] == card.read_at {
                    continue;
                }
                tried[i] = card.read_at;
            }
            let (client, from) = (client.spare(), from.clone());
            if let Ok(list) = off_task(move || client.transfers(&from)).await {
                self.alpaca.transfers.lock().expect("alpaca")[i] = Some(TransfersRead {
                    cash: card.figure("cash"),
                    days_key: card.days_key,
                    number: card.label.replacen("Alpaca ", "", 1),
                    list: list
                        .into_iter()
                        .map(|t| crate::account_days::Transfer {
                            created_at: t.created_at,
                            date: t.date,
                            dollars: t.dollars,
                        })
                        .collect(),
                });
            }
        }
    }

    /// A read of the reader's or the page's open landed or failed: kept, and the page's mark
    /// ended.
    fn alpaca_read_ended(
        &self,
        mode: Mode,
        at: DateTime<Utc>,
        read: Result<alpaca::shapes::Account, String>,
    ) {
        use crate::accounts::Pending;
        let i = mode_index(mode);
        let mut p = self.alpaca.money_pending.lock().expect("alpaca");
        match read {
            Ok(account) => {
                self.alpaca.money_read.lock().expect("alpaca")[i] = Some(MoneyRead { at, account });
                p[i] = None;
                self.days.wake.notify_one();
            }
            Err(why) if p[i] == Some(Pending::Reading) => {
                p[i] = Some(Pending::NotRead { why, since: at });
            }
            Err(_) => {}
        }
    }
}

fn is_order(r: &AlpacaOrderRow, o: &alpaca::shapes::Order) -> bool {
    r.client_order_id == o.client_order_id && r.alpaca_id.as_deref() == Some(o.id.as_str())
}

/// The working orders of an open-orders read, for the Accounts card, each with the number of
/// the row in `rows` (the same mode's) that is that order and that Cancel takes.
fn works(orders: &[alpaca::shapes::Order], rows: &[AlpacaOrderRow]) -> Vec<crate::accounts::Work> {
    let shares = |q: &str| units(q).map(|u| u as f64 / 1e9);
    orders
        .iter()
        .filter(|o| !o.status.ended())
        .map(|o| (o, rows.iter().find(|r| is_order(r, o))))
        .map(|(o, row)| crate::accounts::Work {
            id: row.filter(|r| working(r)).map(|r| r.id),
            ours: row.is_some(),
            symbol: o.symbol.clone(),
            side: o.side.word().to_string(),
            qty: o.qty.as_deref().and_then(shares),
            filled: shares(&o.filled_qty),
            price: o.limit_price.as_deref().and_then(|p| p.parse().ok()),
            kind: o.order_type.clone(),
            status: o.status.word(),
        })
        .collect()
}

/// A look's problem without its account read's part, for a card whose money another read gave.
fn not_of_account(p: &str) -> Option<String> {
    let rest: Vec<&str> = p
        .split("; ")
        .filter(|s| !s.starts_with("account: "))
        .collect();
    (!rest.is_empty()).then(|| rest.join("; "))
}

/// The orders chip's counts for one mode: this ticket's own rows, today in New York.
fn accounts_counts(st: &store::Store, live: bool, day: &str) -> Option<crate::accounts::Counts> {
    let (b, table) = if live {
        (Book::Live, "alpaca_live_orders")
    } else {
        (Book::Paper, "alpaca_orders")
    };
    let rows = st.apaper_recent(b, crate::accounts::ROWS_COUNTED).ok()?;
    Some(crate::accounts::count(
        rows.iter().map(|r| {
            crate::accounts::bucket(
                &r.status,
                r.state.as_deref(),
                crate::accounts::filled_text(r.filled_qty.as_deref()),
                r.created_at.as_str() >= day,
            )
        }),
        format!(
            "table {table}: this ticket's own orders, the newest {}, today in New York",
            crate::accounts::ROWS_COUNTED
        ),
    ))
}

fn no_key(mode: Mode) -> &'static str {
    match mode {
        Mode::Paper => NO_KEY,
        Mode::Live => NO_LIVE_KEY,
    }
}

async fn off_task<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err("the Alpaca step did not finish".into()))
}

pub fn account_words(a: &alpaca::shapes::Account) -> String {
    let mut w = format!(
        "paper account ok, buying power {}",
        dollars_words(&a.buying_power)
    );
    if a.trading_blocked || a.account_blocked {
        w.push_str(" (Alpaca says trading is blocked on this account)");
    }
    w
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradingBody {
    on: bool,
    #[serde(default)]
    confirm: bool,
}

pub async fn get_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let set_at = app
        .store()
        .apaper_trading(Book::Paper)
        .ok()
        .flatten()
        .map(|r| r.2);
    Ok(Json(json!({
        "on": app.apaper_on(),
        "set_at": set_at,
        "src": SRC_SWITCH,
    })))
}

pub async fn live_get_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let set_at = app
        .store()
        .apaper_trading(Book::Live)
        .ok()
        .flatten()
        .map(|r| r.2);
    let keys = station_core::Env::load(&app.root)
        .ok()
        .and_then(|e| crate::vendors::AlpacaLive::from_env(&e))
        .is_some();
    let (working, sending) = app.live_counts();
    Ok(Json(json!({
        "on": app.alpaca_on(Mode::Live),
        "set_at": set_at,
        "keys": keys,
        "working": working,
        "sending": sending,
        "cap": app.live_cap().unwrap_or(1),
        "cap_default": store::alpaca::LIVE_CAP_DEFAULT,
        "src": SRC_LIVE_SWITCH,
    })))
}

pub async fn set_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<TradingBody>, JsonRejection>,
) -> Answer {
    session(&app, &headers)?;
    let b = body(b)?;
    if b.on && !b.confirm {
        return Err(ApiError::bad(
            "Turning Alpaca paper trading on needs its confirm: nothing was changed.",
        ));
    }
    write_switch(&app, Mode::Paper, b.on, peer, "/api/alpaca/trading")?;
    Ok(Json(json!({"saved": true, "on": app.apaper_on()})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveTradingBody {
    on: bool,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn live_set_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<LiveTradingBody>, JsonRejection>,
) -> Answer {
    session(&app, &headers)?;
    let b = body(b)?;
    let path = "/api/alpaca/live/trading";
    if b.on {
        if !b.confirm {
            return Err(ApiError::bad(
                "Turning Alpaca LIVE trading on (real money) needs its confirm: nothing was changed.",
            ));
        }
        if app.alpaca_client_any(Mode::Live).is_err() {
            return Err(ApiError::bad(NO_LIVE_KEY));
        }
        crate::proof::prove(
            &app,
            peer,
            &headers,
            crate::proof::action::ALPACA_LIVE_TRADING_ON,
            crate::proof::Proof::new(b.password, b.key),
            path,
        )
        .await?;
    }
    write_switch(&app, Mode::Live, b.on, peer, path)?;
    let (working, sending) = app.live_counts();
    let mut out = json!({
        "saved": true,
        "on": app.alpaca_on(Mode::Live),
        "working": working,
        "sending": sending,
    });
    // Stops already on still sell with trading off, so the ones open are named.
    if !b.on {
        let open = crate::exits::exits_open_json(&house(&app), Book::Live)?;
        if !open.is_empty() {
            out["exits"] = json!(open);
        }
    }
    Ok(Json(out))
}

fn write_switch<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
    on: bool,
    peer: SocketAddr,
    path: &str,
) -> Result<(), ApiError> {
    let at = store::stamp(Utc::now());
    let text = trading_text(mode, on, BY, &at);
    let sig = if on {
        let key = engine::seal::key(&app.root)
            .map_err(|e| ApiError::bad(format!("the seal key could not be read: {e:#}")))?
            .0;
        engine::seal::hmac_hex(&key, text.as_bytes())
    } else {
        engine::seal::sign_row(&app.root, &text).unwrap_or_default()
    };
    app.store()
        .set_apaper_trading(book(mode), on, BY, &at, &sig)?;
    let w = if on { "on" } else { "off" };
    let said = format!("{} trading {w}", mode_words(mode));
    app.log(path, peer, &said);
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapBody {
    dollars: i64,
    #[serde(default)]
    from: Option<i64>,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn live_set_cap<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<CapBody>, JsonRejection>,
) -> Answer {
    session(&app, &headers)?;
    let b = body(b)?;
    let now = app.live_cap()?;
    let path = "/api/alpaca/live/cap";
    let raise = b.dollars > now;
    if raise {
        if !b.confirm || b.from != Some(now) {
            return Err(ApiError::bad(format!(
                "Raising the live limit from ${now} to ${} (real money) needs its confirm, naming ${now}, and your screen password: nothing was changed.",
                b.dollars
            )));
        }
        crate::proof::prove(
            &app,
            peer,
            &headers,
            crate::proof::action::ALPACA_LIVE_CAP_RAISE,
            crate::proof::Proof::new(b.password, b.key),
            path,
        )
        .await?;
    }
    let at = store::stamp(Utc::now());
    let key = engine::seal::key(&app.root)
        .map_err(|e| ApiError::bad(format!("the seal key could not be read: {e:#}")))?
        .0;
    let sig = engine::seal::hmac_hex(&key, cap_text(b.dollars, &at).as_bytes());
    let genuine =
        |d: i64, a: &str, s: &str| engine::seal::row_signed(&app.root, &cap_text(d, a), s);
    let done = if raise {
        app.store()
            .alive_raise_cap(b.dollars, now, (BY, &at, &sig), &genuine)?
    } else {
        app.store()
            .alive_lower_cap(b.dollars, (BY, &at, &sig), &genuine)?
    };
    if !done {
        return Err(ApiError::bad(if raise {
            format!(
                "The live limit was not raised: it is ${} now, not the ${now} your confirm named. Nothing was changed.",
                app.live_cap()?
            )
        } else {
            "The live limit is a whole number of dollars, 1 or more: nothing was changed."
                .to_string()
        }));
    }
    app.log(
        path,
        peer,
        &format!(
            "Alpaca live limit {} to ${}",
            if raise { "raised" } else { "set" },
            b.dollars
        ),
    );
    Ok(Json(json!({"saved": true, "cap": app.live_cap()?})))
}

pub async fn test<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    session(&app, &headers)?;
    if !app.apaper_on() {
        return Ok(Json(json!({
            "ok": false,
            "detail": "Paper trading is off: the paper account was not read.",
        })));
    }
    {
        let mut last = app.alpaca.tested.lock().expect("alpaca");
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            return Ok(Json(
                json!({"ok": false, "wait": true, "detail": "one paper account test every 10 seconds; wait a moment"}),
            ));
        }
        *last = Some(Instant::now());
    }
    let r = match app.apaper_client() {
        Ok(c) => off_task(move || c.account()).await,
        Err(e) => Err(e),
    };
    let said = if r.is_ok() {
        "paper account read"
    } else {
        "paper account not read"
    };
    app.log("/api/alpaca/test", peer, said);
    Ok(Json(match r {
        Ok(a) => json!({"ok": true, "detail": account_words(&a)}),
        Err(e) => json!({"ok": false, "detail": format!("paper account: {e}")}),
    }))
}

const ENDED: [&str; 5] = ["filled", "canceled", "expired", "replaced", "rejected"];

fn ended(state: &str) -> bool {
    ENDED.contains(&state)
}

fn working(r: &AlpacaOrderRow) -> bool {
    r.status == "sent" && r.alpaca_id.is_some() && !r.state.as_deref().is_some_and(ended)
}

fn digest(parts: &[&[u8]], bytes: usize) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize()
        .iter()
        .take(bytes)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The account as a name the screen keeps its Risk $ and offset under: the same across starts,
/// never the key a Preview is bound by, and made with the store's own random salt so the
/// number cannot be worked back from it. None while the store cannot give the salt.
fn account_scope(s: &AState, store: &store::Store, a: &alpaca::shapes::Account) -> Option<String> {
    Some(digest(
        &[
            b"alpaca sizer scope:",
            s.salt(store)?.as_bytes(),
            a.id.bytes(),
        ],
        8,
    ))
}

/// A stock Send's own reads take the room the pace keeps for them; the client is the same.
fn send_room(held: &crate::broker::Held, c: Arc<alpaca::Client>) -> Arc<alpaca::Client> {
    if held.stock_send() {
        Arc::new(c.for_send())
    } else {
        c
    }
}

fn masked_account(number: &str) -> String {
    let t = number.trim().trim_start_matches('…');
    if t.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = t.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(4)..].iter().collect();
    format!("…{tail}")
}

/// Alpaca's day-trade count and flag are legacy fields and are not said.
fn account_facts(a: &alpaca::shapes::Account) -> String {
    format!(
        "Account {} · buying power {}",
        a.status,
        crate::broker::dollars_words(&a.buying_power)
    )
}

fn account_refusal(mode: Mode, a: &alpaca::shapes::Account) -> Option<String> {
    if a.trading_blocked || a.account_blocked {
        return Some(match mode {
            Mode::Paper => "Alpaca says trading is blocked on this paper account.".into(),
            Mode::Live => "Alpaca says trading is blocked on this live account.".into(),
        });
    }
    if mode == Mode::Live && !a.status.eq_ignore_ascii_case("ACTIVE") {
        return Some(format!(
            "Alpaca's live account is not ACTIVE (it says {}).",
            a.status
        ));
    }
    None
}

async fn look<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
) {
    let _busy = app.alpaca.busy(mode);
    let Ok(_one) = app.alpaca.looking(mode).try_lock() else {
        return;
    };
    let now = app.host.now();
    {
        let l = app.alpaca.look(mode).lock().expect("alpaca");
        if l.at.is_some_and(|t| now - t < LOOK_EVERY && now >= t) {
            return;
        }
    }
    let seen = crate::broker::look(app, &FLOW, app.app(), app.app(), mode.into()).await;
    spawn_coin_reads(app, mode, seen);
}

/// The mode's coin rows read back after the view's answer and never in its way, one read-back
/// at a time.
fn spawn_coin_reads<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    seen: Vec<String>,
) {
    let i = mode_index(mode);
    let Ok(lane) = app.alpaca.coin_lanes[i].clone().try_lock_owned() else {
        return;
    };
    let a = app.app();
    tokio::spawn(async move {
        let _lane = lane;
        let reads = crate::broker::coin_reads(&a, &FLOW, a.clone(), a.clone(), mode.into(), &seen);
        let problem = tokio::time::timeout(COIN_READS_WITHIN, reads)
            .await
            .unwrap_or_else(|_| Some("not all read in time".into()));
        a.alpaca.coin_problem.lock().expect("alpaca")[i] = problem;
    });
}

/// `by`: what made it, for a sale a stop or target made (`crate::exits::exit_sale_by`).
/// `checking`: how far the check is of a sale never answered (`crate::exits::checking_in`).
fn row_json(
    s: &AState,
    r: &AlpacaOrderRow,
    mode: Mode,
    by: Option<(&'static str, &'static str)>,
    checking: &str,
) -> Value {
    let state = r.state.clone().unwrap_or_default();
    let shown = match r.status.as_str() {
        "sent" if r.cancel_asked_at.is_some() && !ended(&state) => "cancel asked".to_string(),
        "sent" => state.clone(),
        other => other.to_string(),
    };
    let table = match mode {
        Mode::Paper => "alpaca_orders",
        Mode::Live => "alpaca_live_orders",
    };
    let mut words = neutral_order(r).words(&FLOW, mode.into());
    if let Some((_, w)) = by {
        words = format!("{words} · {w}");
    }
    if !checking.is_empty() {
        words = format!("{words} ·{checking}");
    }
    let mut out = json!({
        "id": r.id,
        "mode": mode.word(),
        "words": words,
        "symbol": r.symbol,
        "side": r.side,
        "qty": r.qty,
        "notional": r.notional,
        "order_type": r.order_type,
        "limit_price": r.limit_price,
        "status": r.status,
        "state": shown,
        "filled_qty": r.filled_qty,
        "filled_avg_price": r.filled_avg_price,
        "answer": r.answer,
        "working": working(r),
        "session": r.session,
        "account_key": r
            .account_key
            .as_deref()
            .filter(|k| !k.is_empty() && !k.starts_with(crate::broker::EXIT_KEY))
            .map(|k| s.shown_key(k)),
        "created_at": r.created_at,
        "answered_at": r.answered_at,
        "read_at": r.read_at,
        "src": format!("table {table}, row {}", r.id),
    });
    if let Some((kind, _)) = by {
        out["exit"] = json!(kind);
    }
    out
}

pub async fn view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    view_in(app, headers, Mode::Paper).await
}

pub async fn live_view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    view_in(app, headers, Mode::Live).await
}

async fn view_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    headers: HeaderMap,
    mode: Mode,
) -> Answer {
    app.require(&headers)?;
    let on = app.alpaca_on(mode);
    let follow = on || (mode == Mode::Live && app.live_open_orders() > 0);
    if follow {
        look(&app, mode).await;
    }
    let l = if follow {
        app.alpaca.look(mode).lock().expect("alpaca").clone()
    } else {
        Look::default()
    };
    // The stops are read with the orders, so a sale and its stop's state are of one moment.
    let stops = house(&app);
    let (snap_us, rows) = crate::broker::snapshot(app.host.now(), || {
        let rows = app.alpaca_shown(book(mode))?;
        let by = |r: &AlpacaOrderRow| {
            let id = &r.client_order_id;
            let lost = (r.status == "unclear").then_some([id.as_str()]);
            let lost = lost.map(|id| crate::exits::checking_in(&stops, book(mode), &id));
            let by = crate::exits::exit_sale_by(&stops, &r.preview_ref, id);
            (by, lost.unwrap_or_default())
        };
        let by: Vec<_> = rows.iter().map(by).collect();
        let exits = crate::exits::exit_rows_json(&stops, book(mode));
        anyhow::Ok((rows, by, exits))
    });
    let (rows, by, exits) = rows?;
    let words = mode.word();
    let account = match &l.account {
        Some(a) => json!({
            "masked": masked_account(&a.number),
            "key": app.alpaca.screen_key(app.store(), &a.id),
            "scope": account_scope(&app.alpaca, app.store(), a),
            "buying_power": units(&a.buying_power).map(|n| n as f64 / 1e9),
            "cash": units(&a.cash).map(|n| n as f64 / 1e9),
            "blocked": a.trading_blocked || a.account_blocked,
            "status": a.status,
            "pattern_day_trader": a.pattern_day_trader,
            "daytrade_count": a.daytrade_count,
            "src": format!("Alpaca's {words} account (GET /v2/account), read at most every 10 seconds"),
        }),
        None => Value::Null,
    };
    let positions = l.shelf.json(&format!(
        "Alpaca's {words} positions less its working sells (GET /v2/positions, /v2/orders)"
    ));
    let fresh = l.shelf.fresh(app.host.now());
    let (cap, src) = match mode {
        Mode::Paper => (crate::broker::PAPER_NOTE_DOLLARS, SRC_ROWS),
        Mode::Live => (app.live_cap().unwrap_or(1), SRC_LIVE_ROWS),
    };
    let risk_book = match mode {
        Mode::Paper => store::TicketGuardBook::AlpacaPaper,
        Mode::Live => store::TicketGuardBook::AlpacaReal,
    };
    let now = app.host.now();
    let costs = l.shelf.costs();
    let activity = app.store().ticket_guard_activity(
        risk_book,
        "",
        &crate::ticket_guard::day_start(now),
        &crate::ticket_guard::after_close(now),
        &costs,
    )?;
    let mut risk = crate::ticket_guard::RiskFacts::at(now, activity);
    risk.market = true;
    if let Some(a) = &l.account {
        let equity = a.equity.as_deref().and_then(units);
        let day = equity
            .zip(a.last_equity.as_deref().and_then(units))
            .map(|(equity, last)| {
                app.alpaca_day(mode == Mode::Live, &a.number, (equity - last) as f64 / 1e9)
            });
        risk.set_day(day, equity.map(|n| n as f64 / 1e9));
    }
    let risk_status = crate::ticket_guard::status(app.store(), &risk).map_err(bad)?;
    let orders = rows.iter().zip(by);
    let orders: Vec<_> = orders
        .map(|(r, (by, lost))| row_json(&app.alpaca, r, mode, by, &lost))
        .collect();
    let mut out = json!({
        "on": on,
        "crypto_on": app.crypto_trading_on(CryptoTicket::Alpaca, mode == Mode::Live),
        "mode": words,
        "account": account,
        "positions": positions,
        "positions_fresh": fresh,
        "orders": orders,
        "read_at": l.at.map(store::stamp),
        "phase": crate::schwab_market::phase(app.host.now()),
        "whole": l.whole,
        "snap_us": snap_us,
        "boot": crate::broker::boot(),
        "problem": l.problem,
        "cap": cap,
        "risk_status": risk_status,
        "src": src,
    });
    match exits {
        Ok(rows) => out["exits"] = json!(rows),
        // Left out, never an empty list: that would say there are none.
        Err(e) => eprintln!("Alpaca {words} stops did not read: {e:#}"),
    }
    if mode == Mode::Live {
        out["exits_live_on"] = json!(crate::exits::exits_live_on(&stops));
    }
    Ok(Json(out))
}

pub async fn cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<CancelBody>, JsonRejection>,
) -> Answer {
    cancel_in(app, peer, headers, b, Mode::Paper).await
}

pub async fn live_cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<CancelBody>, JsonRejection>,
) -> Answer {
    cancel_in(app, peer, headers, b, Mode::Live).await
}

async fn cancel_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<CancelBody>, JsonRejection>,
    mode: Mode,
) -> Answer {
    let _busy = app.alpaca.busy(mode);
    session(&app, &headers)?;
    let b = body(b)?;
    match mode {
        Mode::Paper => app.alpaca_client(mode),
        Mode::Live => app.alpaca_client_any(mode),
    }
    .map_err(bad)?;
    let out =
        crate::broker::cancel(&app, &FLOW, app.clone(), app.clone(), mode.into(), peer, b).await;
    if out.is_ok() {
        app.alpaca.look(mode).lock().expect("alpaca").at = None;
        app.alpaca.worked(mode);
    }
    out
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let app = app.clone();
    tokio::spawn(async move {
        recover(&app).await;
        // Only now is every sale left sending by the last run read back or marked unclear.
        crate::exits::start(&house(&app));
    });
}

fn flow_client_prefix(mode: crate::broker::Mode) -> &'static str {
    client_prefix(alpaca_mode(mode))
}

fn flow_table(mode: crate::broker::Mode) -> &'static str {
    match mode {
        crate::broker::Mode::Paper => "alpaca_orders",
        crate::broker::Mode::Live => "alpaca_live_orders",
    }
}

fn flow_risk_book(mode: crate::broker::Mode) -> store::TicketGuardBook {
    match mode {
        crate::broker::Mode::Paper => store::TicketGuardBook::AlpacaPaper,
        crate::broker::Mode::Live => store::TicketGuardBook::AlpacaReal,
    }
}

fn flow_preview_route(mode: crate::broker::Mode) -> &'static str {
    match mode {
        crate::broker::Mode::Paper => "/api/alpaca/preview",
        crate::broker::Mode::Live => "/api/alpaca/live/preview",
    }
}

fn flow_send_route(mode: crate::broker::Mode) -> &'static str {
    match mode {
        crate::broker::Mode::Paper => "/api/alpaca/send",
        crate::broker::Mode::Live => "/api/alpaca/live/send",
    }
}

fn flow_cancel_route(mode: crate::broker::Mode) -> &'static str {
    match mode {
        crate::broker::Mode::Paper => "/api/alpaca/cancel",
        crate::broker::Mode::Live => "/api/alpaca/live/cancel",
    }
}

fn flow_end_route(mode: crate::broker::Mode) -> &'static str {
    match mode {
        crate::broker::Mode::Paper => "/api/alpaca/end",
        crate::broker::Mode::Live => "/api/alpaca/live/end",
    }
}

fn flow_arm_json(until: &str) -> Value {
    json!({
        "ok": true,
        "armed_until": until,
        "arm_for_s": crate::broker::ARM_FOR.num_seconds(),
    })
}

/// Alpaca's crypto time in force, a builder default: LIMIT goes GTC, MARKET goes IOC.
fn crypto_tif(limit: bool) -> &'static str {
    if limit { "GTC" } else { "IOC" }
}

fn coin_tif(limit: bool) -> (CryptoTif, CoinTif) {
    if limit {
        (CryptoTif::Gtc, CoinTif::Gtc)
    } else {
        (CryptoTif::Ioc, CoinTif::Ioc)
    }
}

pub(crate) static FLOW: crate::broker::Flow = crate::broker::Flow {
    id: "alpaca",
    name: "Alpaca",
    paper_name: "Alpaca paper",
    live_name: "Alpaca LIVE",
    client_prefix: flow_client_prefix,
    table: flow_table,
    risk_book: flow_risk_book,
    routes: crate::broker::Routes {
        preview: flow_preview_route,
        send: flow_send_route,
        arm: "/api/alpaca/live/arm",
        cancel: flow_cancel_route,
        end: flow_end_route,
    },
    preview_keys: &["mode", "market_closed"],
    arm_json: flow_arm_json,
    crypto_tif,
};

impl From<Mode> for crate::broker::Mode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Paper => Self::Paper,
            Mode::Live => Self::Live,
        }
    }
}

fn alpaca_mode(mode: crate::broker::Mode) -> Mode {
    match mode {
        crate::broker::Mode::Paper => Mode::Paper,
        crate::broker::Mode::Live => Mode::Live,
    }
}

fn alpaca_book(mode: crate::broker::Mode) -> Book {
    book(alpaca_mode(mode))
}

fn neutral_side(side: Side) -> crate::broker::Side {
    match side {
        Side::Buy => crate::broker::Side::Buy,
        Side::Sell => crate::broker::Side::Sell,
    }
}

fn alpaca_side(side: crate::broker::Side) -> Side {
    match side {
        crate::broker::Side::Buy => Side::Buy,
        crate::broker::Side::Sell => Side::Sell,
    }
}

fn neutral_order(r: &AlpacaOrderRow) -> crate::broker::Order {
    crate::broker::Order {
        account: None,
        client_ref: r.client_order_id.clone(),
        symbol: r.symbol.clone(),
        side: if r.side == "sell" {
            crate::broker::Side::Sell
        } else {
            crate::broker::Side::Buy
        },
        limit: r.order_type == "limit",
        qty: r.qty.clone(),
        notional: r.notional.clone(),
        limit_price: r.limit_price.clone(),
        session: Session::parse(&r.session).unwrap_or(Session::Regular),
        stop_price: None,
        ref_price: r.ref_price.clone(),
        asset: neutral_asset(r.asset == store::asset::OrderAsset::Crypto),
    }
}

fn neutral_asset(crypto: bool) -> crate::broker::Asset {
    if crypto {
        crate::broker::Asset::Crypto
    } else {
        crate::broker::Asset::Stock
    }
}

/// A coin as its order names it: Alpaca may list a held coin as BTCUSD, its order as BTC/USD.
fn pair_of(symbol: &str, crypto: bool) -> String {
    match symbol.strip_suffix("USD") {
        Some(base) if crypto && !symbol.contains('/') && !base.is_empty() => format!("{base}/USD"),
        _ => symbol.to_string(),
    }
}

pub(crate) fn neutral_row(r: &AlpacaOrderRow) -> crate::broker::OrderRow {
    crate::broker::OrderRow {
        id: r.id,
        preview_ref: r.preview_ref.clone(),
        order: neutral_order(r),
        status: r.status.clone(),
        broker_ref: r.alpaca_id.clone(),
        state: r.state.clone(),
        filled_qty: r.filled_qty.clone(),
        filled_avg_price: r.filled_avg_price.clone(),
        answer: r.answer.clone(),
        created_at: r.created_at.clone(),
        expires_at: r.expires_at.clone(),
        read_at: r.read_at.clone(),
        cancel_asked_at: r.cancel_asked_at.clone(),
    }
}

fn neutral_rows(rows: Vec<AlpacaOrderRow>) -> Vec<crate::broker::OrderRow> {
    rows.iter().map(neutral_row).collect()
}

fn neutral_account(a: alpaca::shapes::Account) -> crate::broker::Account {
    crate::broker::Account {
        number: a.number,
        status: a.status,
        cash: a.cash,
        buying_power: a.buying_power,
        equity: a.equity,
        last_equity: a.last_equity,
        day_pnl: None,
        trading_blocked: a.trading_blocked,
        account_blocked: a.account_blocked,
        pattern_day_trader: a.pattern_day_trader,
        daytrade_count: a.daytrade_count,
        unsettled_cash: None,
    }
}

fn shelf_row(p: &alpaca::shapes::Position) -> Option<crate::broker::ShelfRow<'_>> {
    Some(crate::broker::ShelfRow {
        symbol: p.symbol.clone(),
        qty: units(&p.qty)?,
        avg: p.avg_entry_price.as_deref(),
        value: p.market_value.as_deref(),
        last: None,
        per: p.asset.shares_per(),
    })
}

pub(crate) fn neutral_position(p: alpaca::shapes::Position) -> crate::broker::Position {
    let crypto = p.asset.is_crypto();
    crate::broker::Position {
        symbol: pair_of(&p.symbol, crypto),
        asset: neutral_asset(crypto),
        qty: p.qty,
        long: p.side == "long",
        avg_price: p.avg_entry_price,
        market_value: p.market_value,
    }
}

pub(crate) fn neutral_remote(o: &Order) -> crate::broker::RemoteOrder {
    crate::broker::RemoteOrder {
        broker_ref: o.id.clone(),
        client_ref: o.client_order_id.clone(),
        symbol: pair_of(&o.symbol, o.asset.is_crypto()),
        asset: neutral_asset(o.asset.is_crypto()),
        side: Some(neutral_side(o.side)),
        qty: o.qty.clone(),
        filled_qty: o.filled_qty.clone(),
        filled_avg_price: o.filled_avg_price.clone(),
        state: o.status.word(),
        ended: o.status.ended(),
    }
}

fn order_spec(order: &crate::broker::Order) -> Result<OrderSpec, alpaca::spec::Refusal> {
    OrderSpec::new(&Draft {
        symbol: &order.symbol,
        side: alpaca_side(order.side),
        order_type: if order.limit {
            OrderType::Limit
        } else {
            OrderType::Market
        },
        qty: order.qty.as_deref(),
        notional: order.notional.as_deref(),
        limit_price: order.limit_price.as_deref(),
        client_order_id: &order.client_ref,
        extended_hours: order.session != Session::Regular,
    })
}

/// A coin order's spec, in coins only: a dollar or percent size was made coins at the Preview.
fn coin_spec(
    order: &crate::broker::Order,
    asset: &CryptoAsset,
) -> Result<CryptoSpec, alpaca::spec::CryptoRefusal> {
    CryptoSpec::new(&CryptoDraft {
        asset,
        side: alpaca_side(order.side),
        order_type: if order.limit {
            OrderType::Limit
        } else {
            OrderType::Market
        },
        qty: order.qty.as_deref(),
        notional: None,
        limit_price: order.limit_price.as_deref(),
        ref_price: order.ref_price.as_deref(),
        time_in_force: coin_tif(order.limit).0,
        client_order_id: &order.client_ref,
    })
}

pub async fn coins<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<crate::crypto_switch::CoinsQuery>,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(coins_json(&app, q.live).await))
}

/// The coin picker's list: Alpaca's own crypto pairs against USD, for this mode's own keys.
async fn coins_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    live: bool,
) -> Value {
    let mode = if live { Mode::Live } else { Mode::Paper };
    let src = "Alpaca's crypto assets (GET /v2/assets?asset_class=crypto)";
    let client = match app.alpaca_client_reading(mode) {
        Ok(c) => c,
        Err(e) => return json!({"coins": [], "problem": e, "src": src}),
    };
    match off_task(move || client.crypto_assets()).await {
        Ok(list) => json!({
            "coins": list
                .iter()
                .filter(|a| alpaca::spec::crypto_symbol_ok(&a.symbol))
                .map(|a| json!({
                    "symbol": a.symbol,
                    "tradable": a.tradable && a.status == "active",
                    "step": a.min_trade_increment,
                    "price_step": a.price_increment,
                    "least": a.min_order_size,
                }))
                .collect::<Vec<_>>(),
            "problem": Value::Null,
            "src": src,
        }),
        Err(e) => json!({"coins": [], "problem": e, "src": src}),
    }
}

/// Alpaca's latest quote for a pair, read with this mode's own keys.
async fn coin_quote<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    pair: &str,
    side: crate::broker::Side,
) -> Option<crate::broker::Quote> {
    if !alpaca::spec::crypto_symbol_ok(pair) {
        return None;
    }
    let read = app.alpaca.coin_quotes.lock().expect("alpaca").clone();
    let (root, p) = (app.root.clone(), pair.to_string());
    let bytes = off_task(move || read(&root, mode, &p)).await.ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let q = &v["quotes"][pair];
    let pos = |k: &str| q[k].as_f64().filter(|x| x.is_finite() && *x > 0.0);
    let (px, which) = match side {
        crate::broker::Side::Buy => (pos("ap")?, "ask"),
        crate::broker::Side::Sell => (pos("bp")?, "bid"),
    };
    let at_ms = q["t"]
        .as_str()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp_millis());
    let now_ms = app.host.now().timestamp_millis();
    Some(crate::broker::Quote {
        price: crate::broker::coin_price_text(px)?,
        ask: pos("ap"),
        bid: pos("bp"),
        last: None,
        age_s: at_ms.map(|t| ((now_ms - t) / 1000).max(0)),
        src: format!("Alpaca's crypto {which} for {pair}"),
        at_ms,
    })
}

/// A coin order's checks: the pair from Alpaca's own crypto list, and the coins held and working
/// in this account (read by their asset class, whatever form their symbol takes).
fn check_crypto<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    client: &alpaca::Client,
    mode: Mode,
    order: &crate::broker::Order,
    held: &crate::broker::Held,
) -> Result<(), crate::broker::Refusal> {
    use crate::broker::Refusal;
    if !alpaca::spec::crypto_symbol_ok(&order.symbol) {
        return Err(Refusal::Spec(format!(
            "{} is not an Alpaca coin pair such as BTC/USD",
            order.symbol
        )));
    }
    if !held.sized_later() && (order.qty.is_none() || order.notional.is_some()) {
        return Err(Refusal::Rule("enter the quantity in coins".into()));
    }
    // At a Send the order's terms were checked at its Preview; the place checks them again.
    let spec = |a: &CryptoAsset| {
        if held.sized_later() || !held.check_spec() {
            return Ok(());
        }
        coin_spec(order, a)
            .map(|_| ())
            .map_err(|r| Refusal::Spec(r.to_string()))
    };
    if !held.can_read() {
        return match held.coin::<CryptoAsset>() {
            Some(a) => spec(&a),
            None => Ok(()),
        };
    }
    // Switched off mid-check: the flow sees it and stops, no more reads. The crypto switch
    // stops buys only.
    if order.side == crate::broker::Side::Buy
        && !app.crypto_trading_on(CryptoTicket::Alpaca, mode == Mode::Live)
    {
        return Ok(());
    }
    // A sale's Send places on the pair details its Preview checked, with no second read.
    let kept = (order.side == crate::broker::Side::Sell && !held.check_spec())
        .then(|| app.alpaca.kept_coin(mode, &order.client_ref))
        .flatten();
    // Open orders first, so a fill between the two reads shows in the positions.
    let open = client.open_orders(500).map_err(Refusal::Read)?;
    let positions = client.positions().map_err(Refusal::Read)?;
    let asset = match kept {
        Some(a) => a,
        None => {
            let assets = client.crypto_assets().map_err(Refusal::Read)?;
            let Some(asset) = assets.into_iter().find(|a| a.symbol == order.symbol) else {
                return Err(Refusal::Spec(format!(
                    "{} is not a pair Alpaca lists",
                    order.symbol
                )));
            };
            asset
        }
    };
    spec(&asset)?;
    if held.check_spec() {
        app.alpaca
            .keep_coin(mode, &order.client_ref, &asset, app.host.now());
    }
    let step = asset
        .min_trade_increment
        .as_deref()
        .and_then(crate::broker::units)
        .filter(|s| *s > 0);
    held.write(|h| {
        h.positions = positions
            .into_iter()
            .filter(|p| p.asset.is_crypto())
            .map(neutral_position)
            .collect();
        h.open = open
            .iter()
            .filter(|o| o.asset.is_crypto())
            .map(neutral_remote)
            .collect();
        h.coin_step = step;
    });
    held.keep_coin(asset);
    Ok(())
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn read_account(
        &self,
        mode: Mode,
        held: &crate::broker::Held,
        client: &alpaca::Client,
    ) -> Result<(), crate::broker::Refusal> {
        use crate::broker::Refusal;
        let a = client.account().map_err(Refusal::Read)?;
        if let Some(why) = account_refusal(mode, &a) {
            return Err(Refusal::Rule(why));
        }
        held.write(|h| {
            if mode == Mode::Live {
                h.after_cap.push(account_facts(&a));
            }
            h.bound = self.alpaca.bind_key(self.store(), &a.id);
            h.shown = h.bound.as_deref().map(|k| self.alpaca.shown_key(k));
            h.account = Some(neutral_account(a));
        });
        Ok(())
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> crate::broker::Broker for Inner<P, M> {
    fn id(&self) -> &'static str {
        FLOW.id
    }

    fn flow_state(&self) -> Option<&crate::broker::FlowState> {
        Some(self.alpaca.flow.as_ref())
    }

    fn caps(&self, _mode: crate::broker::Mode) -> Option<crate::broker::Caps> {
        Some(crate::broker::Caps {
            order_types: &["market", "limit"],
            sessions: &[Session::Regular, Session::Extended, Session::Overnight],
            quoted: false,
            shorts: false,
            futures: None,
            dollars: true,
            places: 9,
            crypto: true,
        })
    }

    fn held(
        &self,
        mode: crate::broker::Mode,
        _account: Option<&str>,
    ) -> Result<crate::broker::Held, String> {
        let mode = alpaca_mode(mode);
        let client = match self.alpaca_client_reading(mode) {
            Ok(c) => c,
            Err(e) => {
                // No read: the last one is kept to show, but no longer whole.
                let mut l = self.alpaca.look(mode).lock().expect("alpaca");
                l.whole = false;
                l.problem = Some(e.clone());
                return Err(e);
            }
        };
        // Working orders before positions: a sale that fills between them is then counted twice,
        // never missed.
        let a = client.account();
        let open = client.orders(Which::Open, 500);
        let o = client.orders(Which::Recent, 100);
        let p = client.positions();
        let now = self.host.now();
        let missed_before = self
            .alpaca
            .look(mode)
            .lock()
            .expect("alpaca")
            .missed
            .clone();
        let mut look = Look {
            at: Some(now),
            ..Default::default()
        };
        let mut seen: Vec<alpaca::shapes::Order> = vec![];
        let mut problems = vec![];
        if let Ok(a) = &a {
            look.account = Some(a.clone());
        }
        if let Err(e) = &a {
            problems.push(format!("account: {e}"));
        }
        match &p {
            Ok(p) => {
                if let Some(bad) = p
                    .iter()
                    .find(|p| p.side == "long" && units(&p.qty).is_none())
                {
                    problems.push(format!(
                        "position {}: quantity {:?} did not read",
                        bad.symbol, bad.qty
                    ));
                }
                // The shelf is the stock view: a coin held is never on it.
                look.shelf.read(
                    now,
                    p.iter()
                        .filter(|p| p.side == "long" && !p.asset.is_crypto())
                        .filter_map(shelf_row),
                );
            }
            Err(e) => problems.push(format!("positions: {e}")),
        }
        match &o {
            Ok(orders) => seen = orders.clone(),
            Err(e) => problems.push(format!("orders: {e}")),
        }
        // Every working order, however old: the recent list alone can miss an older working sale.
        match &open {
            Ok(list) if list.len() >= 500 => {
                problems.push("open orders: 500 or more, not all read".into());
            }
            Ok(list) => {
                look.orders = Some(list.clone());
                for order in list {
                    if !seen.iter().any(|s| s.id == order.id) {
                        seen.push(order.clone());
                    }
                }
            }
            Err(e) => problems.push(format!("open orders: {e}")),
        }
        let rows = self
            .store()
            .apaper_with(book(mode), "sent")
            .unwrap_or_default();
        // A row Alpaca does not find in this account (keys for another account, a reset paper
        // account) is said and never holds the view back. A sale missed once may still work, so
        // it stays counted until a second look also misses it; gone, it is asked for again now
        // and then, and found again it counts again. Misses are kept per account: a look whose
        // account did not read counts none, and a row kept for another account is not asked for.
        let here = a
            .as_ref()
            .ok()
            .and_then(|acc| self.alpaca.bind_key(self.store(), &acc.id));
        look.missed = missed_before
            .iter()
            .filter(|m| here.as_deref() != Some(m.account.as_str()))
            .cloned()
            .collect();
        let mut maybe: Vec<&AlpacaOrderRow> = vec![];
        // Stock rows only: coin rows are read after the view's answer (spawn_coin_reads).
        let mut singles = 0;
        for r in rows
            .iter()
            .filter(|r| working(r) && r.asset != store::asset::OrderAsset::Crypto)
        {
            let id = r.alpaca_id.clone().unwrap_or_default();
            if seen.iter().any(|o| o.id == id) {
                continue;
            }
            let kept = r
                .account_key
                .as_deref()
                .map(|k| k.strip_prefix("exit:").unwrap_or(k))
                .filter(|k| !k.is_empty());
            if kept.zip(here.as_deref()).is_some_and(|(k, h)| k != h) {
                continue;
            }
            let before = here.as_deref().and_then(|h| {
                missed_before
                    .iter()
                    .find(|m| m.cid == r.client_order_id && m.account == h)
            });
            if let Some(m) = before.filter(|m| m.looks >= 2 && now - m.asked < GONE_AGAIN) {
                look.missed.push(m.clone());
                continue;
            }
            let keep_before = |look: &mut Look| {
                if let Some(m) = before {
                    look.missed.push(m.clone());
                }
            };
            if singles >= 5 {
                problems.push("more of this ticket's orders than one read looks up".into());
                keep_before(&mut look);
                if before.is_none_or(|m| m.looks < 2) {
                    maybe.push(r);
                }
                continue;
            }
            singles += 1;
            match (client.order(&id), &here) {
                (Ok(Some(order)), _) => seen.push(order),
                (Ok(None), Some(h)) => {
                    let looks = before.map_or(1, |m| (m.looks + 1).min(2));
                    look.missed.push(Missed {
                        id,
                        cid: r.client_order_id.clone(),
                        account: h.clone(),
                        looks,
                        asked: now,
                    });
                    if looks < 2 {
                        maybe.push(r);
                    }
                }
                (Ok(None), None) => maybe.push(r),
                (Err(e), _) => {
                    problems.push(format!("order {id}: {e}"));
                    keep_before(&mut look);
                    if before.is_none_or(|m| m.looks < 2) {
                        maybe.push(r);
                    }
                }
            }
        }
        // A sale that may still work holds its unfilled shares in the view too.
        for r in maybe
            .into_iter()
            .filter(|r| r.side == "sell" && r.asset != store::asset::OrderAsset::Crypto)
        {
            let all = r.qty.as_deref().and_then(units).unwrap_or(0);
            let filled = r.filled_qty.as_deref().and_then(units).unwrap_or(0);
            look.shelf.add_sell(&r.symbol, (all - filled).max(0));
        }
        let gone: Vec<String> = look
            .missed
            .iter()
            .filter(|m| here.as_deref() == Some(m.account.as_str()))
            .map(|m| format!("order {}: not at Alpaca in this account", m.id))
            .collect();
        for order in seen
            .iter()
            .filter(|o| o.side == Side::Sell && !o.status.ended() && !o.asset.is_crypto())
        {
            let Some(all) = order.qty.as_deref().and_then(units) else {
                problems.push(format!("working sale {}: no share count", order.id));
                continue;
            };
            let left = (all - units(&order.filled_qty).unwrap_or(0)).max(0);
            look.shelf.add_sell(&order.symbol, left);
        }
        look.whole = problems.is_empty();
        problems.extend(gone);
        let coins = self.alpaca.coin_problem.lock().expect("alpaca")[mode_index(mode)].clone();
        problems.extend(coins.map(|p| format!("coin orders: {p}")));
        if !problems.is_empty() {
            look.problem = Some(problems.join("; "));
        }
        *self.alpaca.look(mode).lock().expect("alpaca") = look;
        let held = crate::broker::Held::default();
        held.allow_reads();
        held.write(|h| {
            h.account = a.ok().map(neutral_account);
            h.positions = p
                .unwrap_or_default()
                .into_iter()
                .map(neutral_position)
                .collect();
            h.recent = seen.iter().map(neutral_remote).collect();
            h.read_at = Some(store::stamp(now));
        });
        Ok(held)
    }

    fn quote(
        &self,
        mode: crate::broker::Mode,
        instrument: &crate::broker::Instrument,
        side: crate::broker::Side,
    ) -> crate::broker::QuoteFuture<'_> {
        if instrument.asset != crate::broker::Asset::Crypto {
            return Box::pin(async { None });
        }
        let pair = instrument.symbol.clone();
        Box::pin(async move { coin_quote(self, alpaca_mode(mode), &pair, side).await })
    }

    fn quote_any(
        &self,
        mode: crate::broker::Mode,
        instrument: &crate::broker::Instrument,
        side: crate::broker::Side,
    ) -> crate::broker::QuoteFuture<'_> {
        crate::broker::Broker::quote(self, mode, instrument, side)
    }

    fn session_quote(
        &self,
        symbol: &str,
        session: Session,
        now: DateTime<Utc>,
    ) -> crate::broker::SessionQuoteFuture<'_> {
        let sym = symbol.to_string();
        Box::pin(async move {
            match session {
                Session::Overnight => self.alpaca_night_traded(&sym, now).await,
                _ => {
                    let read = self.alpaca_session_traded(&sym);
                    let read = tokio::time::timeout(crate::alpaca_market::DAY_WITHIN, read);
                    read.await.ok().flatten()
                }
            }
        })
    }

    fn session_words(&self, session: Session, now: DateTime<Utc>) -> String {
        session.words_to_day_end(now)
    }

    fn check(
        &self,
        mode: crate::broker::Mode,
        order: &crate::broker::Order,
        held: &crate::broker::Held,
    ) -> Result<(), crate::broker::Refusal> {
        use crate::broker::Refusal;

        let mode = alpaca_mode(mode);
        // A missing key or a switched-off flow is not this order's fault: Send keeps the Preview.
        let client = held
            .pinned(|| self.alpaca_client_for(held, mode))
            .map_err(Refusal::Read)?;
        let client = send_room(held, client);
        // The kept client skips the switch its maker reads: it is read again at each stage.
        if !held.exit_sale() && !self.alpaca_on(mode) {
            return Err(Refusal::Read(trading_off(mode)));
        }
        let crypto = order.asset == crate::broker::Asset::Crypto;
        if crypto {
            return check_crypto(self, &client, mode, order, held);
        }
        if held.check_spec() && !held.sized_later() {
            order_spec(order).map_err(|r| Refusal::Spec(r.to_string()))?;
        }
        if !held.can_read() {
            return Ok(());
        }
        let shelf = self.alpaca.look(mode).lock().expect("alpaca").shelf.clone();
        held.write(|h| {
            h.guard = shelf.guard(&order.symbol, self.host.now());
            h.costs = shelf.costs();
        });
        // Both sides: a buy may only cover a short. Open orders first, so a fill between
        // the two reads shows in the positions and the buy reads as opening.
        let rows = || Ok((client.open_orders(500)?, client.positions()?));
        let rows: Result<_, String> = if held.pressed() {
            // A press reads the account beside them. One that did not read is asked again by
            // identify or account, which say why.
            std::thread::scope(|s| {
                s.spawn(|| self.read_account(mode, held, &client).ok());
                rows()
            })
        } else {
            rows()
        };
        let (open, positions) = rows.map_err(Refusal::Read)?;
        if let Some(p) = positions
            .iter()
            .find(|p| p.symbol == order.symbol && p.side != "long" && p.side != "short")
        {
            return Err(Refusal::Read(format!(
                "Alpaca's position in {} has an unreadable side ({:?})",
                p.symbol, p.side
            )));
        }
        let signed = crate::broker::units;
        if let Some(p) = positions.iter().find(|p| {
            p.symbol == order.symbol
                && (signed(&p.qty).is_none()
                    || (p.side == "long" && signed(&p.qty).is_some_and(|q| q < 0))
                    || (p.side == "short" && signed(&p.qty).is_some_and(|q| q > 0)))
        }) {
            return Err(Refusal::Read(format!(
                "Alpaca's position in {} is unreadable: side {:?} with quantity {}",
                p.symbol, p.side, p.qty
            )));
        }
        // A five-letter symbol ending USD may be a coin's old form: asked here, before the
        // Send's last quote-age check, and never for the sale of a stock held under it.
        let sells_held_stock = order.side == crate::broker::Side::Sell
            && positions.iter().any(|p| {
                p.symbol == order.symbol
                    && !p.asset.is_crypto()
                    && p.side == "long"
                    && signed(&p.qty).is_some_and(|q| q > 0)
            });
        if !sells_held_stock && client.alpaca_says_crypto(&order.symbol) {
            return Err(Refusal::Rule(format!(
                "Alpaca lists {} as a crypto pair; a stock order never sends a coin.",
                order.symbol
            )));
        }
        held.write(|h| {
            // The guard's shares are from the ticket's last read: a stop may have sold them since.
            if !positions.iter().any(|p| p.symbol == order.symbol) {
                h.guard.held_qty = 0.0;
            }
            h.positions = positions.into_iter().map(neutral_position).collect();
            h.open = open.iter().map(neutral_remote).collect();
        });
        Ok(())
    }

    fn account(
        &self,
        mode: crate::broker::Mode,
        _order: &crate::broker::Order,
        held: &crate::broker::Held,
    ) -> Result<(), crate::broker::Refusal> {
        use crate::broker::Refusal;

        let mode = alpaca_mode(mode);
        let client = held
            .pinned(|| self.alpaca_client(mode))
            .map_err(Refusal::Read)?;
        let client = send_room(held, client);
        if !self.alpaca_on(mode) {
            return Err(Refusal::Read(trading_off(mode)));
        }
        if held.pressed() && held.account().is_some() {
            return Ok(());
        }
        self.read_account(mode, held, &client)
    }

    fn place(
        &self,
        mode: crate::broker::Mode,
        _account: Option<&str>,
        cleared: crate::broker::Cleared,
    ) -> crate::broker::Placed {
        let mode = alpaca_mode(mode);
        // Keys taken away since the checks stop the order even with their client kept.
        if let Err(e) = self.alpaca_client_any(mode) {
            return crate::broker::Placed::NotSent(format!("{e}."));
        }
        // Only through the client the Send's own checks read: new keys since are not used.
        let Some(client) = cleared
            .checked()
            .and_then(|h| h.pin::<alpaca::Client>())
            .filter(|c| c.mode() == mode)
        else {
            return crate::broker::Placed::NotSent(
                "the checks' client was not kept: preview again.".into(),
            );
        };
        let o = cleared.order();
        let stops_sale = cleared.checked().is_some_and(|h| h.exit_sale());
        let placed = if o.asset == crate::broker::Asset::Crypto {
            // Built from the pair details this Send's own checks read, with no read between.
            let Some(asset) = cleared.checked().and_then(|h| h.coin::<CryptoAsset>()) else {
                return crate::broker::Placed::NotSent(
                    "This Send's checks kept no pair details: preview it again. Nothing was sent."
                        .into(),
                );
            };
            let spec = match coin_spec(o, &asset) {
                Ok(s) => s,
                Err(r) => return crate::broker::Placed::NotSent(format!("{r}.")),
            };
            client.place_crypto(&spec)
        } else {
            let spec = match order_spec(o) {
                Ok(s) => s,
                Err(r) => return crate::broker::Placed::NotSent(format!("{r}.")),
            };
            client.place(&spec)
        };
        match placed {
            Placed::Taken(o) => crate::broker::Placed::Accepted(neutral_remote(&o)),
            // Neither says anything of the order: a stop's sale goes on trying.
            Placed::Refused { status, words } if stops_sale && [401, 429].contains(&status) => {
                crate::broker::Placed::NotSent(format!(
                    "Alpaca answered {status}: {words}. Nothing was sent."
                ))
            }
            Placed::Refused { status, words } => crate::broker::Placed::Refused { status, words },
            Placed::NotSent(w) => crate::broker::Placed::NotSent(w),
            Placed::Unclear { why, .. } => crate::broker::Placed::Unclear { why },
        }
    }

    fn find(
        &self,
        mode: crate::broker::Mode,
        _account: Option<&str>,
        client_ref: &str,
    ) -> crate::broker::Found {
        let client = match self.alpaca_client_reading(alpaca_mode(mode)) {
            Ok(c) => c,
            Err(e) => return crate::broker::Found::Unknown(e),
        };
        match client.order_by_client_id(client_ref) {
            Ok(Some(o)) => crate::broker::Found::Order(neutral_remote(&o)),
            Ok(None) => crate::broker::Found::None,
            Err(e) => crate::broker::Found::Unknown(e),
        }
    }

    fn find_spare(
        &self,
        mode: crate::broker::Mode,
        _account: Option<&str>,
        client_ref: &str,
    ) -> crate::broker::Found {
        let client = match self.alpaca_client_reading(alpaca_mode(mode)) {
            Ok(c) => c.spare(),
            Err(e) => return crate::broker::Found::Unknown(e),
        };
        match client.order_by_client_id(client_ref) {
            Ok(Some(o)) => crate::broker::Found::Order(neutral_remote(&o)),
            Ok(None) => crate::broker::Found::None,
            Err(e) => crate::broker::Found::Unknown(e),
        }
    }

    fn look_is_old(&self, mode: crate::broker::Mode, _account: Option<&str>) {
        let look = self.alpaca.look(alpaca_mode(mode));
        look.lock().expect("alpaca").at = None;
    }

    fn find_placed(
        &self,
        mode: crate::broker::Mode,
        account: Option<&str>,
        client_ref: &str,
        checked: Option<&crate::broker::Held>,
    ) -> crate::broker::Found {
        let am = alpaca_mode(mode);
        // The account it was placed in, even if the keys were replaced since.
        match checked
            .and_then(|h| h.pin::<alpaca::Client>())
            .filter(|c| c.mode() == am)
        {
            Some(client) => match client.order_by_client_id(client_ref) {
                Ok(Some(o)) => crate::broker::Found::Order(neutral_remote(&o)),
                Ok(None) => crate::broker::Found::None,
                Err(e) => crate::broker::Found::Unknown(e),
            },
            None => crate::broker::Broker::find(self, mode, account, client_ref),
        }
    }

    fn cancel(
        &self,
        mode: crate::broker::Mode,
        _account: Option<&str>,
        order_ref: &str,
        _client_ref: &str,
    ) -> crate::broker::CancelOutcome {
        let mode = alpaca_mode(mode);
        let client = match mode {
            Mode::Paper => self.alpaca_client(mode),
            Mode::Live => self.alpaca_client_any(mode),
        };
        let answer = match client {
            Ok(c) => c.cancel(order_ref),
            Err(e) => Cancel::NotSent(e),
        };
        crate::broker::CancelOutcome {
            asked: answer == Cancel::Asked,
            words: answer.to_string(),
        }
    }

    fn cancel_checked(
        &self,
        mode: crate::broker::Mode,
        broker_ref: &str,
        _client_ref: &str,
        checked: &crate::broker::Held,
    ) -> crate::broker::CancelOutcome {
        let mode = alpaca_mode(mode);
        let kept = checked
            .pin::<alpaca::Client>()
            .filter(|c| c.mode() == mode && checked.exit_sale());
        let answer = match kept {
            Some(c) => c.for_send().cancel(broker_ref),
            None => Cancel::NotSent("the checks' client was not kept".into()),
        };
        crate::broker::CancelOutcome {
            asked: answer == Cancel::Asked,
            words: answer.to_string(),
        }
    }

    fn bound(&self, held: &crate::broker::Held) -> Option<String> {
        held.bound()
    }

    fn binds(&self) -> bool {
        true
    }

    fn shown(&self, held: &crate::broker::Held) -> Option<String> {
        held.shown()
    }

    fn bound_current(&self, kept: &str) -> bool {
        kept.len() == 32
    }

    fn takes_exits(&self) -> bool {
        true
    }

    fn exit_plan<'a>(
        &'a self,
        mode: crate::broker::Mode,
        order: &'a crate::broker::Order,
        asked: &'a Value,
        held: &'a crate::broker::Held,
    ) -> crate::broker::ExitPlanFuture<'a> {
        Box::pin(async move {
            let stops = house(&self.app());
            crate::exits::exit_for_buy(&stops, alpaca_book(mode), order, asked, held).await
        })
    }

    fn exit_settle<'a>(
        &'a self,
        mode: crate::broker::Mode,
        order: &'a crate::broker::Order,
        held: &'a crate::broker::Held,
    ) -> crate::broker::ExitSettleFuture<'a> {
        Box::pin(async move {
            let stops = house(&self.app());
            crate::exits::exit_settle_in(&stops, alpaca_book(mode), order, held).await
        })
    }

    fn identify(
        &self,
        mode: crate::broker::Mode,
        held: &crate::broker::Held,
    ) -> Result<(), crate::broker::Unnamed> {
        use crate::broker::Unnamed;

        let client = held
            .pinned(|| self.alpaca_client_for(held, alpaca_mode(mode)))
            .map_err(Unnamed::NoClient)?;
        let client = send_room(held, client);
        if held.pressed() && held.bound().is_some() {
            return Ok(());
        }
        // The number alone: an answer missing the rest still says which account it is.
        let id = client
            .account_identity()
            .map_err(Unnamed::Unread)?
            .ok_or_else(|| Unnamed::Unread("the answer named no account".into()))?;
        let key = self
            .alpaca
            .bind_key(self.store(), &id)
            .ok_or_else(|| Unnamed::Unkeyed("the store did not give the account's salt".into()))?;
        let shown = self.alpaca.shown_key(&key);
        held.write(|h| {
            h.bound = Some(key);
            h.shown = Some(shown);
        });
        Ok(())
    }

    fn pins(&self) -> Option<&crate::broker::Pins> {
        Some(&self.alpaca.pins)
    }

    fn last_account(&self, mode: crate::broker::Mode) -> Option<crate::broker::Account> {
        let now = self.host.now();
        let l = self.alpaca.look(alpaca_mode(mode)).lock().expect("alpaca");
        let fresh =
            l.at.is_some_and(|t| now >= t && now - t <= chrono::Duration::seconds(60));
        l.account.clone().filter(|_| fresh).map(neutral_account)
    }

    fn gone(&self, mode: crate::broker::Mode, key: Option<&str>) -> Vec<String> {
        let Some(key) = key else { return vec![] };
        self.alpaca
            .look(alpaca_mode(mode))
            .lock()
            .expect("alpaca")
            .gone(key)
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> crate::broker::HoldStore
    for Inner<P, M>
{
    fn on(&self, mode: crate::broker::Mode) -> bool {
        self.alpaca_on(alpaca_mode(mode))
    }

    fn crypto_on(&self, mode: crate::broker::Mode) -> bool {
        self.crypto_trading_on(CryptoTicket::Alpaca, alpaca_mode(mode) == Mode::Live)
    }

    fn cap(&self) -> anyhow::Result<i64> {
        self.live_cap()
    }

    fn hold(
        &self,
        mode: crate::broker::Mode,
        n: &crate::broker::NewOrder,
    ) -> anyhow::Result<Option<i64>> {
        let o = &n.order;
        let live = alpaca_mode(mode) == Mode::Live;
        let kind = if o.asset == crate::broker::Asset::Crypto {
            AlpacaKind::Crypto(coin_tif(o.limit).1)
        } else {
            AlpacaKind::Stock
        };
        let gate = |r| self.crypto_on_row(CryptoTicket::Alpaca, live, r);
        self.store().apaper_hold_kind_while(
            alpaca_book(mode),
            &NewAlpacaOrder {
                preview_ref: &n.preview_ref,
                client_order_id: &o.client_ref,
                symbol: &o.symbol,
                side: o.side.word(),
                order_type: if o.limit { "limit" } else { "market" },
                qty: o.qty.as_deref(),
                notional: o.notional.as_deref(),
                limit_price: o.limit_price.as_deref(),
                created_at: &n.created_at,
                expires_at: &n.expires_at,
                session: o.session.word(),
            },
            n.bound.as_deref(),
            kind,
            n.quote.as_ref().map(|(t, s)| (*t, s.as_str())),
            o.ref_price.as_deref(),
            |r| self.apaper_on_row(alpaca_mode(mode), r),
            Some(&gate),
        )
    }

    fn quote_at(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
    ) -> anyhow::Result<Option<i64>> {
        self.store().apaper_quote_at(alpaca_book(mode), preview_ref)
    }

    fn status(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
    ) -> anyhow::Result<Option<(String, Option<String>)>> {
        self.store().apaper_status(alpaca_book(mode), preview_ref)
    }

    fn bound(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
    ) -> anyhow::Result<Option<String>> {
        self.store()
            .apaper_account_key(alpaca_book(mode), preview_ref)
    }

    fn rebind_exit(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
        key: &str,
    ) -> anyhow::Result<()> {
        self.store()
            .apaper_rebind_exit(alpaca_book(mode), preview_ref, key)
    }

    fn arm(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
        now: &str,
        until: &str,
    ) -> anyhow::Result<Option<bool>> {
        let live = alpaca_mode(mode) == Mode::Live;
        let gate = |r| self.crypto_on_row(CryptoTicket::Alpaca, live, r);
        self.store().apaper_arm_gated(
            alpaca_book(mode),
            preview_ref,
            now,
            until,
            |r| self.apaper_on_row(alpaca_mode(mode), r),
            Some(&gate),
        )
    }

    fn take(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
        now: &str,
        cost: Option<i128>,
        contracts: Option<crate::broker::Contracts>,
    ) -> anyhow::Result<crate::broker::Taken> {
        if contracts.is_some() {
            return Ok(crate::broker::Taken::OverContracts(
                "Alpaca takes no futures here".into(),
            ));
        }
        let genuine = |d: i64, at: &str, sig: &str| {
            engine::seal::row_signed(&self.root, &cap_text(d, at), sig)
        };
        let fits = |cap: i64| cost.is_none_or(|c| c <= i128::from(cap) * 1_000_000_000);
        // The live cap is read only for an order that opens or adds: an exit carries no cost.
        let limit = match mode {
            crate::broker::Mode::Live if cost.is_some() => Some((
                &genuine as store::alpaca::CapCheck,
                &fits as &dyn Fn(i64) -> bool,
            )),
            _ => None,
        };
        let live = alpaca_mode(mode) == Mode::Live;
        let gate = |r| self.crypto_on_row(CryptoTicket::Alpaca, live, r);
        // Stock and coin share this book's day count, so an opening counts it again in its take;
        // an exit carries no cost and never does.
        let most = match cost {
            Some(_) => crate::ticket_guard::trades_cap(self.store()).map_err(anyhow::Error::msg)?,
            None => None,
        };
        let since = crate::ticket_guard::day_start(self.host.now());
        let stops = house(&self.app());
        // With no stop kept by its Preview this is the ordinary take.
        let taken = match self.store().apaper_exit_take(
            alpaca_book(mode),
            preview_ref,
            now,
            |r| self.apaper_on_row(alpaca_mode(mode), r),
            Some(&gate),
            limit,
            most.map(|n| (n, since.as_str())),
            |s| crate::exits::exits_on_row(&stops, s),
            &engine::exits::prices,
        )? {
            ExitStart::Plain(taken) => taken,
            ExitStart::Started(order, _) => Taken::Sending(order),
            ExitStart::Not(no) => {
                let words = crate::exits::exit_not_started(&no);
                return Ok(crate::broker::Taken::ExitNot(words));
            }
        };
        Ok(match taken {
            Taken::Sending(r) => crate::broker::Taken::Sending(Box::new(neutral_row(&r))),
            Taken::Off => crate::broker::Taken::Off,
            Taken::Unknown => crate::broker::Taken::Unknown,
            Taken::Expired => crate::broker::Taken::Expired,
            Taken::Spent(s) => crate::broker::Taken::Spent(s),
            Taken::NotArmed => crate::broker::Taken::NotArmed,
            Taken::OverLimit(d) => crate::broker::Taken::OverLimit(d),
            Taken::OverTrades(n, most) => {
                crate::broker::Taken::OverTrades(crate::ticket_guard::max_trades_words(n, most))
            }
        })
    }

    fn spend(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
        words: &str,
        at: &str,
    ) -> anyhow::Result<bool> {
        self.store()
            .apaper_spend(alpaca_book(mode), preview_ref, words, at)
    }

    fn end(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
        words: &str,
        at: &str,
    ) -> anyhow::Result<bool> {
        self.store()
            .apaper_end(alpaca_book(mode), preview_ref, words, at)
    }

    fn keep(
        &self,
        mode: crate::broker::Mode,
        id: i64,
        a: &crate::broker::Answer,
        at: &str,
    ) -> anyhow::Result<()> {
        self.store().apaper_answer(
            alpaca_book(mode),
            id,
            &AlpacaAnswer {
                status: &a.status,
                alpaca_id: a.broker_ref.as_deref(),
                state: a.state.as_deref(),
                filled_qty: a.filled_qty.as_deref(),
                filled_avg_price: a.filled_avg_price.as_deref(),
                answer: &a.words,
            },
            at,
        )
    }

    fn read(
        &self,
        mode: crate::broker::Mode,
        id: i64,
        state: &str,
        filled_qty: &str,
        filled_avg_price: Option<&str>,
        at: &str,
    ) -> anyhow::Result<()> {
        self.store().apaper_read(
            alpaca_book(mode),
            id,
            state,
            filled_qty,
            filled_avg_price,
            at,
        )
    }

    fn cancel_asked(&self, mode: crate::broker::Mode, id: i64, at: &str) -> anyhow::Result<()> {
        self.store().apaper_cancel_asked(alpaca_book(mode), id, at)
    }

    fn row(
        &self,
        mode: crate::broker::Mode,
        id: i64,
    ) -> anyhow::Result<Option<crate::broker::OrderRow>> {
        Ok(self
            .store()
            .apaper_row(alpaca_book(mode), id)?
            .as_ref()
            .map(neutral_row))
    }

    fn with(
        &self,
        mode: crate::broker::Mode,
        status: &str,
    ) -> anyhow::Result<Vec<crate::broker::OrderRow>> {
        Ok(neutral_rows(
            self.store().apaper_with(alpaca_book(mode), status)?,
        ))
    }

    fn held(
        &self,
        mode: crate::broker::Mode,
        now: &str,
    ) -> anyhow::Result<Vec<crate::broker::OrderRow>> {
        Ok(neutral_rows(
            self.store().apaper_held(alpaca_book(mode), now)?,
        ))
    }

    fn stopped(
        &self,
        mode: crate::broker::Mode,
        words: &str,
        at: &str,
    ) -> anyhow::Result<Vec<crate::broker::OrderRow>> {
        Ok(neutral_rows(self.store().apaper_stopped_mid_send(
            alpaca_book(mode),
            words,
            at,
        )?))
    }

    fn exit_keep(
        &self,
        mode: crate::broker::Mode,
        preview_ref: &str,
        keep: &(dyn std::any::Any + Send + Sync),
        at: &str,
        expires_at: &str,
    ) -> anyhow::Result<()> {
        let stops = house(&self.app());
        crate::exits::exit_keep_in(&stops, alpaca_book(mode), preview_ref, keep, at, expires_at)
    }

    fn checking(&self, mode: crate::broker::Mode, client_refs: &[&str]) -> String {
        crate::exits::checking_in(&house(&self.app()), alpaca_book(mode), client_refs)
    }

    fn exit_kept(&self, _mode: crate::broker::Mode, preview_ref: &str) -> anyhow::Result<bool> {
        crate::exits::exit_kept_in(&house(&self.app()), preview_ref)
    }

    fn exit_by_hand(
        &self,
        mode: crate::broker::Mode,
        row: &crate::broker::OrderRow,
        checked: &crate::broker::Held,
        at: &str,
    ) -> anyhow::Result<()> {
        // An exit is not always read for its account: its Preview kept one then.
        let key = match checked.bound().filter(|k| !k.is_empty()) {
            Some(k) => k,
            None => {
                let kept = crate::broker::HoldStore::bound(self, mode, &row.preview_ref)?;
                let kept = kept.unwrap_or_default();
                let key = kept.strip_prefix(crate::broker::EXIT_KEY).unwrap_or(&kept);
                key.to_string()
            }
        };
        let stops = house(&self.app());
        crate::exits::exit_by_hand_in(&stops, alpaca_book(mode), &key, row, checked, at)
    }

    fn exit_now(
        &self,
        mode: crate::broker::Mode,
        id: i64,
        at: &str,
    ) -> anyhow::Result<Option<crate::broker::ExitNow>> {
        crate::exits::exit_now_in(&house(&self.app()), alpaca_book(mode), id, at)
    }

    fn exit_fire(
        &self,
        mode: crate::broker::Mode,
        ask: &crate::broker::ExitAsk,
        at: &str,
    ) -> anyhow::Result<Result<crate::broker::ExitNow, String>> {
        crate::exits::exit_fire_in(&house(&self.app()), alpaca_book(mode), ask, at)
    }

    fn exit_sale(
        &self,
        mode: crate::broker::Mode,
        id: i64,
        version: i64,
        n: &crate::broker::NewOrder,
    ) -> anyhow::Result<Result<crate::broker::OrderRow, String>> {
        let row = crate::alpaca_exits::exit_sale_in(self, alpaca_book(mode), id, version, n)?;
        Ok(row.map(|r| neutral_row(&r)))
    }

    fn note_listed(
        &self,
        mode: crate::broker::Mode,
        open: &[crate::broker::RemoteOrder],
        sent: &[crate::broker::OrderRow],
        at: &str,
    ) {
        for r in sent.iter().filter(|r| r.unresolved()) {
            if let Some(o) = open.iter().find(|o| o.client_ref == r.order.client_ref) {
                let _ = self.store().apaper_read(
                    alpaca_book(mode),
                    r.id,
                    &o.state,
                    &o.filled_qty,
                    o.filled_avg_price.as_deref(),
                    at,
                );
            }
        }
    }
}

pub async fn preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<PreviewBody>, JsonRejection>,
) -> Answer {
    preview_in(app, peer, headers, b, Mode::Paper).await
}

pub async fn live_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<PreviewBody>, JsonRejection>,
) -> Answer {
    preview_in(app, peer, headers, b, Mode::Live).await
}

async fn preview_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<PreviewBody>, JsonRejection>,
    mode: Mode,
) -> Answer {
    let _busy = app.alpaca.busy(mode);
    session(&app, &headers)?;
    let b = body(b)?;
    app.alpaca_client(mode).map_err(bad)?;
    let shows = crate::broker::shows_fees(&headers);
    crate::broker::preview(
        &app,
        &FLOW,
        app.clone(),
        app.clone(),
        mode.into(),
        peer,
        b,
        shows,
    )
    .await
}

pub async fn press<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<PressBody>, JsonRejection>,
) -> Answer {
    press_in(app, Mode::Paper, peer, headers, b).await
}

pub async fn live_press<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<PressBody>, JsonRejection>,
) -> Answer {
    press_in(app, Mode::Live, peer, headers, b).await
}

/// A pad key: priced, checked and sent in one request.
async fn press_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    mode: Mode,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<PressBody>, JsonRejection>,
) -> Answer {
    let began = std::time::Instant::now();
    let _busy = app.alpaca.busy(mode);
    session(&app, &headers).map_err(ApiError::not_sent)?;
    let b = body(b).map_err(ApiError::not_sent)?;
    app.alpaca_client(mode)
        .map_err(crate::broker::nothing_sent)?;
    let state = app.alpaca.flow.clone();
    let (broker, store) = (app.clone(), app.clone());
    let mode = mode.into();
    crate::broker::press(
        app.clone(),
        &FLOW,
        state,
        broker,
        store,
        mode,
        peer,
        b,
        true,
        began,
    )
    .await
}

pub async fn send<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    send_in(app, peer, headers, b, Mode::Paper).await
}

pub async fn live_send<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    send_in(app, peer, headers, b, Mode::Live).await
}

async fn send_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
    mode: Mode,
) -> Answer {
    let _busy = app.alpaca.busy(mode);
    session(&app, &headers)?;
    let b = body(b)?;
    crate::broker::send(
        &app,
        &FLOW,
        app.alpaca.flow.clone(),
        app.clone(),
        app.clone(),
        mode.into(),
        peer,
        b,
    )
    .await
}

pub async fn live_arm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    let _busy = app.alpaca.busy(Mode::Live);
    session(&app, &headers)?;
    let b = body(b)?;
    crate::broker::arm(&app, &FLOW, app.clone(), peer, b).await
}

pub async fn end<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    end_in(app, peer, headers, b, Mode::Paper).await
}

pub async fn live_end<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    end_in(app, peer, headers, b, Mode::Live).await
}

async fn end_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
    mode: Mode,
) -> Answer {
    let _busy = app.alpaca.busy(mode);
    session(&app, &headers)?;
    let b = body(b)?;
    crate::broker::end(&app, &FLOW, app.clone(), mode.into(), peer, b).await
}

pub async fn recover<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    crate::broker::recover(app, &FLOW, app.clone(), app.clone()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_card_lists_only_working_orders_never_ended_ones() {
        use alpaca::shapes::{Asset, Order, Side, Status};
        let order = |id: &str, status: Status| Order {
            id: id.into(),
            client_order_id: id.into(),
            symbol: "SPY".into(),
            side: Side::Sell,
            order_type: "limit".into(),
            time_in_force: "day".into(),
            qty: Some("2".into()),
            notional: None,
            limit_price: Some("51.5".into()),
            filled_qty: "0".into(),
            filled_avg_price: None,
            status,
            submitted_at: None,
            filled_at: None,
            asset: Asset::Stock,
        };
        let all = [
            order("a", Status::New),
            order("b", Status::Filled),
            order("c", Status::Canceled),
            order("d", Status::PartiallyFilled),
            order("e", Status::Expired),
            order("f", Status::Replaced),
            order("g", Status::Rejected),
        ];
        let shown: Vec<String> = works(&all, &[]).into_iter().map(|w| w.status).collect();
        assert_eq!(shown, [Status::New.word(), Status::PartiallyFilled.word()]);
    }
}
