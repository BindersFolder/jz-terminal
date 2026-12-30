use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use engine::sessions::Session;
use engine::{OrderPort, calendar};
use serde::Deserialize;
use serde_json::{Value, json};
use store::asset::OrderAsset;
use store::crypto::CryptoTicket;
use store::webull::{Book, NewWebullOrder, Taken, WebullAnswer, WebullOrderRow};
use store::webull_exits::ExitStart;

pub use crate::broker::{
    CancelBody, PressBody, PreviewBody, SendBody, dollars_words, units, units_text,
};
use crate::broker::{
    CancelOutcome, Found, Mode as BMode, NO_FRESH_PRICE, Refusal, STOPPED, Side as BSide, Traded,
    bad, stamp_now,
};
use webull::Mode;
use webull::calls::Cancel;
use webull::market::Category;
use webull::shapes::{Account, Balance, Coin, Order, Side};
use webull::spec::{
    CryptoDraft, CryptoRefusal, CryptoSpec, Draft, OrderSpec, OrderType, Refusal as SpecRefusal,
    TradingSession,
};

use crate::webull_exits::house;
use crate::{Answer, ApiError, App, BY, Inner};

pub type Maker = Arc<dyn Fn(webull::Keys) -> webull::Client + Send + Sync>;

type KeptAccounts = Option<(Option<String>, DateTime<Utc>, Vec<Account>)>;

fn book(mode: Mode) -> Book {
    match mode {
        Mode::Paper => Book::Paper,
        Mode::Live => Book::Live,
    }
}

pub struct WState {
    maker: Mutex<Maker>,
    live_maker: Mutex<Maker>,
    pub(crate) flow: Arc<crate::broker::FlowState>,
    pub(crate) exits: crate::exits::ExitState,
    tested: Mutex<Option<Instant>>,
    accounts: Mutex<KeptAccounts>,
    live_accounts: Mutex<KeptAccounts>,
    looks: Mutex<HashMap<String, Look>>,
    live_looks: Mutex<HashMap<String, Look>>,
    looking: tokio::sync::Mutex<()>,
    live_looking: tokio::sync::Mutex<()>,
    turns: Mutex<[usize; 2]>,
    missed: Mutex<[Vec<Missed>; 2]>,
    /// The limit Webull last gave an order changed in its own app, by mode and row: the row
    /// keeps the price it was sent with.
    limits: Mutex<[HashMap<i64, String>; 2]>,
    pub(crate) market: crate::webull_market::MState,
    /// The coin details each coin Preview checked, by mode and client_order_id: its sale's Send
    /// places on them with no second read.
    coins_kept: Mutex<CoinsKept>,
    /// The coin details last read for each coin, by mode, key and symbol: a sale is checked on
    /// them.
    coins_seen: Mutex<CoinsSeen>,
    /// Per mode, when coin rows were last read back after a view.
    coins_followed: Mutex<[Option<DateTime<Utc>>; 2]>,
    /// Per mode, the read-back of coin rows that runs after a view's answer: one at a time.
    coin_lanes: [Arc<tokio::sync::Mutex<()>>; 2],
    /// Per mode, what the last such read-back could not read.
    coin_problem: Mutex<[Option<String>; 2]>,
    /// Per mode, the Accounts money reader's own account list, tries and Balance reads. Kept
    /// apart from the looks: no check reads them, and a look takes a read only as look_balance
    /// says.
    money: Mutex<[MoneyState; 2]>,
    money_reading: [Arc<tokio::sync::Mutex<()>>; 2],
    /// Per mode, the page's open reading every account: one at a time.
    money_burst: [Arc<tokio::sync::Mutex<()>>; 2],
    /// Per mode, this ticket's request handlers under way.
    busy: [std::sync::atomic::AtomicUsize; 2],
    /// Per mode, a Send placed or a Cancel asked since the money reader last looked.
    worked: [std::sync::atomic::AtomicBool; 2],
    /// Per mode, how many Sends placed and Cancels asked: a look takes no balance read asked
    /// before the last of them.
    worked_seq: [std::sync::atomic::AtomicU64; 2],
    /// Per mode and account, what was last read of it, kept when a Send takes its look away: a
    /// press of a pad key buys by it (kept_for_press).
    last_read: Mutex<HashMap<(usize, String), LastRead>>,
    /// The LIVE access that Webull refused the stops while its record reads as good, by the name
    /// of its token, and when.
    denied: Mutex<Option<(String, DateTime<Utc>)>>,
}

/// What one read said, when it was asked for, and the mode's count of Sends and Cancels then.
struct Read<T> {
    at: DateTime<Utc>,
    worked: u64,
    said: T,
}

#[derive(Default)]
struct LastRead {
    balance: Option<Read<Balance>>,
    stocks: Option<Read<Rows>>,
}

/// The working orders, and the positions read right after them.
type Rows = (Vec<Order>, Vec<webull::shapes::Position>);

/// How old a read may be for a press to buy a count of shares by it, and for one to take a percent
/// of it with no Send since. Either way Webull has the last word on what the account can pay.
const KEPT_FOR_SHARES: chrono::Duration = chrono::Duration::seconds(60);
const KEPT_FOR_PERCENT: chrono::Duration = chrono::Duration::seconds(15);
/// How old a read of the shares may be, with no Send since, to be a press's own read of them.
const KEPT_AS_NEW: chrono::Duration = chrono::Duration::seconds(2);
/// Ends a press's wait for its turn to read: the ticket's own look read it meanwhile.
const LOOK_CAME: &str = "the ticket's look came first";

#[derive(Default)]
struct MoneyState {
    /// The ticket's account list as last kept, or as the page's open read it: still known with
    /// the switch off.
    list: KeptAccounts,
    reads: HashMap<String, MoneyRead>,
    tried: HashMap<String, DateTime<Utc>>,
    /// Accounts a page's open could not read, $0 ones included: the reader takes them first.
    asked: std::collections::HashSet<String>,
    /// When each of the readers' Balance calls of the last minute was made, and the last one by
    /// the steady clock Webull's pace keeps.
    asks: Vec<DateTime<Utc>>,
    last_ask: Option<Instant>,
    /// The page's open read of each account, and of the account list while it is not known.
    pending: HashMap<String, crate::accounts::Pending>,
    list_pending: Option<crate::accounts::Pending>,
    /// When the reader first saw a Send or Cancel: it stays quiet TICKET_QUIET_FOR from then.
    quiet_from: Option<DateTime<Utc>>,
}

/// The page never reads Webull's working orders or positions: Webull paces those calls two
/// seconds apart in a mode, so a sale's own check right after would wait. A card shows the
/// ticket's last look of them.
const TICKET_READS_HELD: &str = "positions and orders: read by the ticket only";

/// Of Webull's 15 Balance calls a minute in a mode, the most the money reader makes, so the
/// ticket keeps ten for its looks and checks (a builder default).
const MONEY_READS_A_MINUTE: usize = 5;
/// The most the money reader and the page's open make together in a minute and a mode, so the
/// ticket keeps seven (a builder default). An account past them is said not read.
const PAGE_READS_A_MINUTE: usize = 8;
/// A page-open read past PAGE_READS_A_MINUTE.
const MINUTE_USED: &str = "not read: Webull's minute is used, Refresh";
/// Webull's own Balance calls a minute in a mode.
const WEBULL_BALANCES_A_MINUTE: usize = 15;
/// An account looked at within this long counts as a view still open, looking every LOOK_EVERY
/// (a builder default).
const VIEW_OPEN_FOR: chrono::Duration = chrono::Duration::seconds(20);
/// A page-open read left for the ticket's looks.
const KEPT_FOR_LOOKS: &str = "not read: Webull's minute is kept for the ticket's looks, Refresh";

/// The money reader's or the page's open Balance read of one account, timed when it was asked,
/// with who asked and the mode's count of Sends and Cancels then.
#[derive(Clone)]
struct MoneyRead {
    at: DateTime<Utc>,
    by: &'static str,
    worked: u64,
    balance: Balance,
}

const BY_READER: &str = "the money reader";
const BY_PAGE: &str = "the Accounts page's open";

impl MoneyState {
    fn read_landed(&mut self, aid: String, read: MoneyRead) {
        self.asked.remove(&aid);
        self.pending.remove(&aid);
        self.reads.insert(aid, read);
    }

    /// Whether the readers may make one more Balance call in the minute to `now`, of `most`;
    /// if so it is counted.
    fn ask(&mut self, now: DateTime<Utc>, most: usize) -> bool {
        self.asks
            .retain(|t| now >= *t && now - *t < chrono::Duration::seconds(60));
        if self.asks.len() >= most {
            return false;
        }
        self.asks.push(now);
        self.last_ask = Some(Instant::now());
        true
    }
}

/// Said on a card whose page-open read stopped without an answer.
const NOT_FINISHED: &str = "not read: the read did not finish, Refresh";

/// Ends a page-open read: a card it left marked reading says it was not read.
struct PageReadEnds<P: OrderPort + 'static, M: Messenger + Clone + 'static> {
    money: App<P, M>,
    mode: Mode,
    since: DateTime<Utc>,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Drop for PageReadEnds<P, M> {
    fn drop(&mut self) {
        use crate::accounts::Pending;
        let Ok(mut m) = self.money.webull.money.lock() else {
            return;
        };
        let m = &mut m[mode_index(self.mode)];
        for p in m.pending.values_mut().chain(m.list_pending.iter_mut()) {
            if *p == Pending::Reading {
                *p = Pending::NotRead {
                    why: NOT_FINISHED.into(),
                    since: self.since,
                };
            }
        }
    }
}

/// One of this ticket's request handlers under way, counted until it ends.
struct Busy<'a>(&'a std::sync::atomic::AtomicUsize);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A balance that shows no money: every money figure it gives is $0 or less.
fn shows_no_money(b: &Balance) -> bool {
    let figs: Vec<i128> = [&b.cash, &b.net_liquidation]
        .into_iter()
        .filter_map(|x| x.as_deref().and_then(units))
        .collect();
    !figs.is_empty() && figs.iter().all(|v| *v <= 0)
}

type CoinsKept = HashMap<(usize, String), (Coin, DateTime<Utc>)>;
type CoinsSeen = HashMap<(usize, u64, String), (Coin, DateTime<Utc>)>;

/// A working row Webull did not show when asked for it alone: its account and client_order_id,
/// on how many looks in a row, and when last asked. Missed on two it is gone: no longer counted,
/// and asked for again only every GONE_AGAIN.
#[derive(Clone, Debug)]
struct Missed {
    aid: String,
    cid: String,
    looks: u32,
    asked: DateTime<Utc>,
}

#[derive(Default, Clone)]
struct Look {
    at: Option<DateTime<Utc>>,
    balance: Option<Balance>,
    /// When the money reader or the page's open asked for the balance this look took from it,
    /// and which.
    balance_at: Option<DateTime<Utc>>,
    balance_by: Option<&'static str>,
    shelf: crate::broker::Shelf,
    /// What each row of the shelf is, row for row: none where Webull did not say.
    kinds: Vec<Option<&'static str>>,
    /// The open orders this look read, where that read answered in full: shown on Accounts.
    orders: Option<Vec<Order>>,
    problem: Option<String>,
    /// The balance, positions and open-orders reads of this look all answered.
    whole: bool,
}

impl Default for WState {
    fn default() -> Self {
        Self {
            maker: Mutex::new(Arc::new(webull::Client::new)),
            live_maker: Mutex::new(Arc::new(|k| webull::Client::for_mode(Mode::Live, k))),
            flow: Arc::new(crate::broker::FlowState::new(READ_BACK_AFTER)),
            exits: Default::default(),
            tested: Mutex::new(None),
            accounts: Mutex::new(None),
            live_accounts: Mutex::new(None),
            looks: Default::default(),
            live_looks: Default::default(),
            looking: Default::default(),
            live_looking: Default::default(),
            turns: Mutex::new([0, 0]),
            missed: Default::default(),
            limits: Default::default(),
            market: Default::default(),
            coins_kept: Default::default(),
            coins_seen: Default::default(),
            coins_followed: Default::default(),
            coin_lanes: Default::default(),
            coin_problem: Default::default(),
            money: Default::default(),
            money_reading: Default::default(),
            money_burst: Default::default(),
            busy: Default::default(),
            worked: Default::default(),
            worked_seq: Default::default(),
            last_read: Default::default(),
            denied: Default::default(),
        }
    }
}

impl WState {
    pub fn use_client(&self, m: Maker) {
        *self.maker.lock().expect("wpaper") = m;
    }

    pub fn use_live_client(&self, m: Maker) {
        *self.live_maker.lock().expect("wpaper") = m;
    }

    fn accounts(&self, mode: Mode) -> &Mutex<KeptAccounts> {
        match mode {
            Mode::Paper => &self.accounts,
            Mode::Live => &self.live_accounts,
        }
    }

    /// An account as `webullname.ts` names it, from the list last read; its end alone before that.
    pub(crate) fn account_name(&self, mode: Mode, id: &str) -> String {
        let from = id.char_indices().rev().nth(3).map_or(0, |(i, _)| i);
        let end = format!("…{}", &id[from..]);
        let kept = self.accounts(mode).lock().expect("wpaper");
        let list = kept.as_ref().map_or(&[][..], |(_, _, l)| l);
        match list.iter().position(|a| a.account_id == id) {
            Some(i) => format!("{} ({end})", account_label(&list[i], i)),
            None => end,
        }
    }

    fn keep_coin(&self, mode: Mode, cid: &str, coin: &Coin, now: DateTime<Utc>) {
        let mut kept = self.coins_kept.lock().expect("wpaper");
        kept.retain(|_, (_, at)| now - *at < COIN_KEPT_FOR);
        kept.insert((mode_index(mode), cid.to_string()), (coin.clone(), now));
    }

    fn kept_coin(&self, mode: Mode, cid: &str) -> Option<Coin> {
        let kept = self.coins_kept.lock().expect("wpaper");
        kept.get(&(mode_index(mode), cid.to_string()))
            .map(|(c, _)| c.clone())
    }

    fn saw_coins(&self, mode: Mode, key: u64, coins: &[Coin], now: DateTime<Utc>) {
        let mut seen = self.coins_seen.lock().expect("wpaper");
        seen.retain(|_, (_, at)| now - *at < COIN_KEPT_FOR);
        for c in coins {
            seen.insert((mode_index(mode), key, c.symbol.clone()), (c.clone(), now));
        }
    }

    fn seen_coin(&self, mode: Mode, key: u64, symbol: &str, now: DateTime<Utc>) -> Option<Coin> {
        let seen = self.coins_seen.lock().expect("wpaper");
        seen.get(&(mode_index(mode), key, symbol.to_string()))
            .filter(|(c, at)| c.symbol == symbol && now >= *at && now - *at < COIN_KEPT_FOR)
            .map(|(c, _)| c.clone())
    }

    fn looks(&self, mode: Mode) -> &Mutex<HashMap<String, Look>> {
        match mode {
            Mode::Paper => &self.looks,
            Mode::Live => &self.live_looks,
        }
    }

    fn turn(&self, mode: Mode) -> usize {
        self.turns.lock().expect("wpaper")[mode_index(mode)]
    }

    /// Waits for any read-back of coin rows running after a view's answer to end.
    pub async fn coin_reads_done(&self) {
        for lane in &self.coin_lanes {
            drop(lane.lock().await);
        }
    }

    /// The miss kept for this account's row, if any.
    fn missed_of(&self, mode: Mode, aid: &str, cid: &str) -> Option<Missed> {
        self.missed.lock().expect("wpaper")[mode_index(mode)]
            .iter()
            .find(|m| m.aid == aid && m.cid == cid)
            .cloned()
    }

    /// What one lookup of a row said: found (None) clears its miss, not found counts one more.
    fn note_miss(&self, mode: Mode, aid: &str, cid: &str, missed_at: Option<DateTime<Utc>>) {
        let mut all = self.missed.lock().expect("wpaper");
        let v = &mut all[mode_index(mode)];
        let before = v.iter().position(|m| m.aid == aid && m.cid == cid);
        let looks = before.map_or(0, |i| v[i].looks);
        if let Some(i) = before {
            v.remove(i);
        }
        if let Some(at) = missed_at {
            v.push(Missed {
                aid: aid.to_string(),
                cid: cid.to_string(),
                looks: (looks + 1).min(2),
                asked: at,
            });
        }
    }

    fn gone(&self, mode: Mode) -> Vec<String> {
        self.missed.lock().expect("wpaper")[mode_index(mode)]
            .iter()
            .filter(|m| m.looks >= 2)
            .map(|m| m.cid.clone())
            .collect()
    }

    fn move_turn(&self, mode: Mode, by: usize) {
        let mut t = self.turns.lock().expect("wpaper");
        let i = mode_index(mode);
        t[i] = t[i].wrapping_add(by);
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

    /// Waits for the Accounts money reads under way, the page's open included.
    pub async fn money_reads_done(&self) {
        for one in self.money_burst.iter().chain(&self.money_reading) {
            drop(one.lock().await);
        }
    }

    /// Reads no clock, so a ticket's own clock reads are as without it.
    fn busy(&self, mode: Mode) -> Busy<'_> {
        let i = mode_index(mode);
        self.busy[i].fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Busy(&self.busy[i])
    }

    fn idle(&self, mode: Mode) -> bool {
        self.busy[mode_index(mode)].load(std::sync::atomic::Ordering::SeqCst) == 0
    }

    /// Said by a Send placed or a Cancel asked, which also take the account's look away. Reads no
    /// clock: the reader times its quiet from when it next sees it.
    fn worked(&self, mode: Mode) {
        let i = mode_index(mode);
        self.worked_seq[i].fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.worked[i].store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn worked_seq(&self, mode: Mode) -> u64 {
        self.worked_seq[mode_index(mode)].load(std::sync::atomic::Ordering::SeqCst)
    }

    fn keep_stocks(&self, mode: Mode, aid: &str, at: DateTime<Utc>, worked: u64, rows: &Rows) {
        // A hundred working orders may not be all of them.
        if rows.0.len() < 100 {
            let said = rows.clone();
            self.keep_last(mode, aid, |l| l.stocks = Some(Read { at, worked, said }));
        }
    }

    fn keep_last(&self, mode: Mode, aid: &str, keep: impl FnOnce(&mut LastRead)) {
        let mut last = self.last_read.lock().expect("wpaper");
        keep(last.entry((mode_index(mode), aid.to_string())).or_default());
    }

    /// The part `of` an account last read, if read within `keep`: `exact` when no Send may have
    /// changed it since.
    fn kept_for_press<T: Clone>(
        &self,
        mode: Mode,
        aid: &str,
        now: DateTime<Utc>,
        (keep, exact): (chrono::Duration, bool),
        of: impl Fn(&LastRead) -> Option<&Read<T>>,
    ) -> Option<Read<T>> {
        let worked = self.worked_seq(mode);
        let last = self.last_read.lock().expect("wpaper");
        let r = of(last.get(&(mode_index(mode), aid.to_string()))?)?;
        (now >= r.at && now - r.at < keep && !(exact && r.worked != worked)).then(|| Read {
            at: r.at,
            worked: r.worked,
            said: r.said.clone(),
        })
    }

    /// Whether one more Balance call by the readers leaves room in Webull's minute for every such
    /// call made in it, the ticket's too (counted by the shared pace), and for the looks each
    /// open view makes in a minute.
    fn room_for_looks(&self, client: &webull::Client, mode: Mode, now: DateTime<Utc>) -> bool {
        let views = self
            .looks(mode)
            .lock()
            .expect("wpaper")
            .values()
            .filter(|l| l.at.is_some_and(|t| now >= t && now - t < VIEW_OPEN_FOR))
            .count();
        let a_view = (60 / LOOK_EVERY.num_seconds()) as usize;
        client.minute_used(webull::Call::Balance) + 1 + views * a_view <= WEBULL_BALANCES_A_MINUTE
    }

    /// No look, Preview, Send, Cancel, end or view of this ticket under way in the mode, no look
    /// there for TICKET_QUIET_FOR, and none since a Send or Cancel was first seen there.
    fn quiet(&self, mode: Mode, now: DateTime<Utc>) -> bool {
        let i = mode_index(mode);
        let looked = self
            .looks(mode)
            .lock()
            .expect("wpaper")
            .values()
            .filter_map(|l| l.at)
            .max();
        let worked = {
            let mut m = self.money.lock().expect("wpaper");
            if self.worked[i].swap(false, std::sync::atomic::Ordering::SeqCst) {
                m[i].quiet_from = Some(now);
            }
            m[i].quiet_from
        };
        self.idle(mode)
            && [looked, worked]
                .into_iter()
                .flatten()
                .all(|t| now >= t && now - t >= crate::accounts::TICKET_QUIET_FOR)
    }

    /// The money reader's or the page's open Balance of this account, if asked under
    /// PAGE_READ_EVERY ago (30 seconds, a builder default) and after the mode's last Send or
    /// Cancel: a look takes it for its view instead of asking, which Webull would pace behind
    /// any other Balance read of the mode. No check reads a look's balance: an opening Preview
    /// or Send reads its own, and an exit reads none.
    fn money_fresh(&self, mode: Mode, account_id: &str, now: DateTime<Utc>) -> Option<MoneyRead> {
        let worked = self.worked_seq(mode);
        self.money.lock().expect("wpaper")[mode_index(mode)]
            .reads
            .get(account_id)
            .filter(|r| {
                r.worked == worked && now >= r.at && now - r.at < crate::accounts::PAGE_READ_EVERY
            })
            .cloned()
    }

    pub fn use_read_back_after(&self, d: Duration) {
        self.flow.use_read_back_after(d);
    }

    pub fn forget_last_ask(&self) {
        self.market.forget_last_ask();
    }

    fn clear_caches(&self, mode: Mode) {
        *self.accounts(mode).lock().expect("wpaper") = None;
        self.looks(mode).lock().expect("wpaper").clear();
        let i = mode_index(mode);
        self.last_read
            .lock()
            .expect("wpaper")
            .retain(|(m, _), _| *m != i);
        self.coins_followed.lock().expect("wpaper")[i] = None;
        self.coins_seen
            .lock()
            .expect("wpaper")
            .retain(|(m, _, _), _| *m != i);
    }
}

fn mode_index(mode: Mode) -> usize {
    match mode {
        Mode::Paper => 0,
        Mode::Live => 1,
    }
}

const ORDER_QUOTE_FOR: Duration = Duration::from_secs(15);
const ORDER_QUOTE_REFRESH: Duration = Duration::from_secs(3);
const LOOK_EVERY: chrono::Duration = chrono::Duration::seconds(10);
const ACCOUNTS_FOR: chrono::Duration = chrono::Duration::seconds(60);
/// How long a coin Preview's coin details are kept for its Send, and a coin's details last read
/// for a sale's Preview (a builder default; a Preview is held two minutes).
const COIN_KEPT_FOR: chrono::Duration = chrono::Duration::minutes(10);
const READ_BACK_AFTER: Duration = Duration::from_secs(2);
const UNCLEAR_FOR: chrono::Duration = chrono::Duration::days(1);
const SINGLE_READS: usize = 5;
/// Coin rows are read back after a view's answer, never before it, in the coin lane: at most
/// this long for one such read-back (a builder default).
const COIN_READS_WITHIN: Duration = Duration::from_secs(20);
/// The stops are watched from this long after a start at the latest (a builder default).
const RECOVER_WITHIN: Duration = Duration::from_secs(20);
const NOT_IN_TIME: &str =
    "coin orders were not all read back in time; they are read again after the next view";
/// How often a row missed on two looks is asked for again (a builder default).
const GONE_AGAIN: chrono::Duration = chrono::Duration::minutes(5);
/// Between two Balance reads of a mode, as Webull's client paces them.
const BALANCE_GAP: Duration = Duration::from_millis(2050);
const NO_LONGER_READ: &str = "Its state at Webull is not known, and a day on it is no longer read here: check the Webull app.";
const NO_LONGER_READ_STATE: &str = "unclear: no longer read a day on; check the Webull app";
const LIVE_MARKET_CLOSED: &str =
    "A live market order goes only while the market is open; use a limit order.";
const SENDING_STUCK: chrono::Duration = chrono::Duration::minutes(1);
const NOT_KEPT: &str = "The answer to this send could not be kept";
const NEVER_AGAIN: &str = "It is never sent again; it is read again while the ticket is open.";
const UNKNOWN_YET: &str = "Its state at Webull is not known yet: it is read again by its client_order_id while the ticket is open.";
const NOT_FOLLOWED: &str = "Live orders are not being read from Webull";
const NOT_READ_NOW: &str = "Live orders could not be read from Webull";

const GATEWAY_ACCEPTED: &str = "accepted by Webull's gateway";

const SRC_HELD_POSITIONS: &str = "Webull's sandbox positions less its working sells, as last read (GET /trading/assets/positions/list, /trading/orders/open-orders/list)";
const SRC_HELD_ACCOUNT: &str =
    "Webull's sandbox balance, as last read (GET /trading/assets/balances/get)";
const SRC_HELD_ORDERS: &str = "table webull_orders (this ticket's own orders)";
const SRC_ROWS: &str = "table webull_orders (this ticket's own orders, read from Webull's sandbox at most every 10 seconds)";

const SRC_SWITCH: &str =
    "table webull_trading, row 1 (signed with the seal key; no row or a bad signature is off)";

/// The switch read off inside a read or a check: what becomes of a Preview is the flow's to say.
pub(crate) fn trading_off(mode: Mode) -> String {
    crate::broker::switched_off(&FLOW, mode.into())
}

fn mode_words(mode: Mode) -> &'static str {
    match mode {
        Mode::Paper => "Webull paper",
        Mode::Live => "Webull LIVE",
    }
}

fn acct_words(mode: Mode) -> &'static str {
    match mode {
        Mode::Paper => "sandbox",
        Mode::Live => "live",
    }
}

fn client_prefix(mode: BMode) -> &'static str {
    match mode {
        BMode::Paper => "jz-wb-",
        BMode::Live => "jz-wl-",
    }
}

fn orders_table(mode: BMode) -> &'static str {
    match mode {
        BMode::Paper => "webull_orders",
        BMode::Live => "webull_live_orders",
    }
}

const SRC_LIVE_SWITCH: &str =
    "table webull_live_trading, row 1 (signed with the seal key; no row or a bad signature is off)";
const SRC_LIVE_ROWS: &str = "table webull_live_orders (this ticket's own live orders, read from Webull's live account at most every 10 seconds)";
const NO_LIVE_KEY: &str =
    "the live Webull App Key and App Secret are not both saved (station vendor-key webull-live)";

const NO_KEY: &str = "the Webull App Key and App Secret are not both set (Setup, Webull)";

/// What a mode's trading switch signature covers: each mode its own text,
/// so a paper row's signature never reads as a live one.
fn trading_text(mode: Mode, on: bool, by: &str, at: &str) -> String {
    match mode {
        Mode::Paper => format!("webull_trading|{on}|{by}|{at}"),
        Mode::Live => format!("webull_live_trading|{on}|{by}|{at}"),
    }
}

fn cap_text(dollars: i64, at: &str) -> String {
    format!("webull_live_cap|{dollars}|{at}")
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
    b.map(|Json(x)| x).map_err(|_| reload())
}

fn reload() -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "Reload this page: the program was updated",
    )
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn webull_replay_executions(
        &self,
        symbol: &str,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
        include_live: bool,
    ) -> Result<(Vec<crate::replays::BrokerExecution>, usize), String> {
        fn masked(id: &str) -> String {
            let chars: Vec<_> = id.chars().filter(char::is_ascii_alphanumeric).collect();
            if chars.len() <= 4 {
                return String::new();
            }
            format!("…{}", chars[chars.len() - 4..].iter().collect::<String>())
        }
        let number = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.);
        let widen = chrono::Duration::days(1);
        let q_from = crate::replays::stamp_utc(from - widen);
        let q_to = crate::replays::stamp_utc(to + widen);
        let rows = self
            .store()
            .webull_orders_between(symbol, &q_from, &q_to, include_live)
            .map_err(|e| format!("Webull executions unavailable: {e}"))?;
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
                broker: "Webull".into(),
                mode: if live { "LIVE" } else { "PAPER" }.into(),
                account: masked(&r.account_id),
                symbol: r.symbol,
                side: r.side.to_ascii_uppercase(),
                order_type: r.order_type,
                qty: number(&r.qty).or(filled_qty).unwrap_or_default(),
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
                src: format!("webull row {}", r.id),
            });
        }
        Ok((out, skipped))
    }

    fn wpaper_on_row(&self, mode: Mode, r: Option<(bool, String, String, String)>) -> bool {
        let Some((on, by, at, sig)) = r else {
            return false;
        };
        on && engine::seal::row_signed(&self.root, &trading_text(mode, on, &by, &at), &sig)
    }

    pub(crate) fn webull_on(&self, mode: Mode) -> bool {
        let Ok(r) = self.store().wpaper_trading(book(mode)) else {
            return false;
        };
        self.wpaper_on_row(mode, r)
    }

    pub(crate) fn wpaper_on(&self) -> bool {
        self.webull_on(Mode::Paper)
    }

    pub(crate) fn webull_live_cap(&self) -> anyhow::Result<i64> {
        self.store()
            .wlive_cap(&|d, at, sig| engine::seal::row_signed(&self.root, &cap_text(d, at), sig))
    }

    /// Live orders working or unclear, and live Sends taken and not yet answered (they may still
    /// reach Webull), each read once.
    pub(crate) fn webull_live_counts(&self) -> (usize, usize) {
        let s = self.store();
        let w = s
            .wpaper_with(Book::Live, "sent")
            .unwrap_or_default()
            .iter()
            .filter(|r| working(r))
            .count();
        let n = |st: &str| s.wpaper_with(Book::Live, st).map(|v| v.len()).unwrap_or(0);
        (w + n("unclear"), n("sending"))
    }

    /// This ticket's coin orders of a mode taken by a Send whose answer is not known yet; None
    /// when the store did not read.
    pub(crate) fn coin_sends_webull(&self, live: bool) -> Option<usize> {
        let b = if live { Book::Live } else { Book::Paper };
        let mut n = 0;
        for st in ["sending", "unclear"] {
            let rows = self.store().wpaper_with(b, st).ok()?;
            n += rows
                .iter()
                .filter(|r| r.asset == OrderAsset::Crypto)
                .count();
        }
        Some(n)
    }

    /// The 30 newest rows, and every working, sending or unclear row past them, as one read sees
    /// them, each at the limit Webull last gave for it.
    fn webull_shown(&self, book: Book) -> anyhow::Result<Vec<WebullOrderRow>> {
        // Newest first, so the first 30 are the 30 newest; past them only what may be at Webull.
        let rows = self.store().wpaper_shown(book, 30, &ENDED)?;
        let limits = self.webull.limits.lock().expect("wpaper");
        let limits = &limits[usize::from(book == Book::Live)];
        Ok(rows
            .into_iter()
            .enumerate()
            .filter(|(i, r)| *i < 30 || r.status != "sent" || working(r))
            .map(|(_, mut r)| {
                if let Some(p) = limits.get(&r.id) {
                    r.limit_price = Some(p.clone());
                }
                r
            })
            .collect())
    }

    pub(crate) fn webull_held(&self) -> crate::held::Held {
        use crate::held::{Account, Fill, Held, Mode, Order, Position};
        const BROKER: &str = "Webull";
        let mut h = Held::default();
        if self.wpaper_on() {
            let looks = self.webull.looks.lock().expect("wpaper").clone();
            let mut ids: Vec<&String> = looks.keys().collect();
            ids.sort();
            for id in ids {
                let l = &looks[id];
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
                if let Some(b) = &l.balance {
                    h.accounts.push(Account {
                        broker: BROKER,
                        mode: Mode::Paper,
                        buying_power: b
                            .buying_power
                            .as_deref()
                            .and_then(units)
                            .map(|n| n as f64 / 1e9),
                        cash: b.cash.as_deref().and_then(units).map(|n| n as f64 / 1e9),
                        blocked: false,
                        read_at,
                        src: SRC_HELD_ACCOUNT,
                    });
                }
            }
        }
        let rows = self.webull_shown(Book::Paper).unwrap_or_default();
        // Crypto rows never reach ASKJ, the books, the bots or the alerts.
        for r in rows.into_iter().filter(|r| r.asset != OrderAsset::Crypto) {
            let state = r
                .state
                .clone()
                .unwrap_or_else(|| GATEWAY_ACCEPTED.to_string());
            let pending = matches!(r.status.as_str(), "sending" | "unclear");
            if working(&r) || pending {
                h.orders.push(Order {
                    broker: BROKER,
                    mode: Mode::Paper,
                    symbol: r.symbol.clone(),
                    side: r.side.clone(),
                    order_type: r.order_type.clone(),
                    size: format!("{} shares", r.qty),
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

    pub(crate) async fn webull_look_read(
        &self,
    ) -> (crate::held::Held, Option<String>, Option<String>) {
        let mut read_at = None;
        let mut problem = None;
        if self.wpaper_on() {
            match self.webull_client(Mode::Paper) {
                Ok(c) => {
                    let client = Arc::new(c);
                    let (a, c) = (self.app(), client.clone());
                    match off_task(move || sandbox_accounts(&a, &c)).await {
                        Ok(list) => match choose_account(Mode::Paper, &list, None) {
                            Ok(acct) => {
                                look(self, &client, &acct.account_id).await;
                                let l = self
                                    .webull
                                    .looks(Mode::Paper)
                                    .lock()
                                    .expect("wpaper")
                                    .get(&acct.account_id)
                                    .cloned()
                                    .unwrap_or_default();
                                read_at = l.at.map(store::stamp);
                                problem = l.problem.map(|p| {
                                    self.wpaper_scrub(&p).replace(&acct.account_id, "[account]")
                                });
                            }
                            Err(e) => problem = Some(self.wpaper_scrub(&e)),
                        },
                        Err(e) => problem = Some(self.wpaper_scrub(&format!("accounts: {e}"))),
                    }
                }
                Err(e) => problem = Some(self.wpaper_scrub(&e)),
            }
        }
        (self.webull_held(), read_at, problem)
    }

    /// The column's looks at the accounts it looked into before, or at the one it opens with, in
    /// each mode whose orders are on.
    pub(crate) async fn webull_look_again(&self) {
        for mode in [Mode::Paper, Mode::Live] {
            let Ok(client) = self.webull_client(mode).map(Arc::new) else {
                continue;
            };
            let (a, c) = (self.app(), client.clone());
            let Ok(list) = off_task(move || sandbox_accounts(&a, &c)).await else {
                continue;
            };
            let looks = self.webull.looks(mode);
            let mut ids: Vec<String> = looks.lock().expect("wpaper").keys().cloned().collect();
            ids.retain(|id| choose_account(mode, &list, Some(id)).is_ok());
            if ids.is_empty() {
                ids.extend(choose_account(mode, &list, None).map(|a| a.account_id));
            }
            for id in ids {
                look(self, &client, &id).await;
            }
        }
    }

    pub(crate) fn webull_client(&self, mode: Mode) -> Result<webull::Client, String> {
        if !self.webull_on(mode) {
            return Err(trading_off(mode));
        }
        match mode {
            Mode::Paper => self.webull_client_any(mode, false),
            Mode::Live => self.webull_client_any(mode, true),
        }
    }

    /// A mode's App Key and App Secret, as they are saved now.
    fn webull_keys(&self, mode: Mode) -> Result<webull::Keys, String> {
        let env = station_core::Env::load(&self.root).ok();
        let env = env.as_ref();
        match mode {
            Mode::Paper => env
                .and_then(crate::vendors::Webull::from_env)
                .ok_or(NO_KEY)?
                .trading_keys(),
            Mode::Live => env
                .and_then(crate::vendors::WebullLive::from_env)
                .ok_or(NO_LIVE_KEY)?
                .trading_keys(),
        }
    }

    /// Why nothing can be asked of Webull in this mode for want of its keys, if so.
    pub(crate) fn no_webull_keys(&self, mode: Mode) -> Option<String> {
        let no = self.webull_keys(mode).err()?;
        Some(crate::exits::capital(&no))
    }

    pub(crate) fn webull_keyed(&self, live: bool) -> bool {
        let mode = if live { Mode::Live } else { Mode::Paper };
        self.no_webull_keys(mode).is_none()
    }

    pub(crate) fn webull_client_any(
        &self,
        mode: Mode,
        need_token: bool,
    ) -> Result<webull::Client, String> {
        let keys = self.webull_keys(mode)?;
        let (keys, make) = match mode {
            Mode::Paper => (keys, self.webull.maker.lock().expect("wpaper").clone()),
            Mode::Live => {
                let keys = match crate::webull_market::usable_token(self) {
                    Ok(t) => keys.with_token(&t)?,
                    Err(e) if need_token => return Err(e),
                    Err(_) => match crate::webull_market::kept_token(&self.root) {
                        Some(t) => keys.with_token(&t)?,
                        None => keys,
                    },
                };
                (keys, self.webull.live_maker.lock().expect("wpaper").clone())
            }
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

    fn webull_client_reading(&self, mode: Mode) -> Result<webull::Client, String> {
        match mode {
            Mode::Paper => self.webull_client(mode),
            Mode::Live => self.webull_client_any(mode, false),
        }
    }

    fn wpaper_client(&self) -> Result<webull::Client, String> {
        self.webull_client(Mode::Paper)
    }

    pub(crate) fn wpaper_scrub(&self, text: &str) -> String {
        let Ok(env) = station_core::Env::load(&self.root) else {
            return text.to_string();
        };
        let mut out = text.to_string();
        if let Some(Ok(keys)) = crate::vendors::Webull::from_env(&env).map(|w| w.trading_keys()) {
            out = keys.scrub(&out);
        }
        if let Some(w) = crate::vendors::WebullLive::from_env(&env) {
            if let Ok(k) = w.trading_keys() {
                out = k.scrub(&out);
            }
            if let (Some(t), Ok(k)) = (
                crate::webull_market::kept_token(&self.root),
                w.trading_keys(),
            ) && let Ok(k) = k.with_token(&t)
            {
                out = k.scrub(&out);
            }
        }
        out
    }
}

fn money_of(b: &Balance) -> crate::accounts::WebullMoney {
    crate::accounts::WebullMoney {
        cash: b.cash.clone(),
        settled_cash: b.settled_cash.clone(),
        unsettled_cash: b.unsettled_cash.clone(),
        buying_power: b.buying_power.clone(),
        net_liquidation: b.net_liquidation.clone(),
        figures: b.figures.clone(),
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// Each account of a mode for the Accounts page and the money strip: the account list the
    /// ticket last kept, each stock account's last look as published, and the money reader's
    /// newer Balance read where there is one. Nothing is read from Webull here and no lock a
    /// ticket waits on is taken. The crypto account is named, never read. With the switch off
    /// the reader still reads; the card says orders are blocked.
    pub(crate) fn webull_money_cards(&self, live: bool, day: &str) -> Vec<crate::accounts::Acct> {
        use crate::accounts::{TICKET_OFF, off, webull_acct, webull_coin_acct};
        let mode = if live { Mode::Live } else { Mode::Paper };
        let blocked = (!self.webull_on(mode)).then_some(TICKET_OFF);
        let unread = |why: &str| {
            let mut a = off("Webull", live, why);
            a.blocked = blocked;
            vec![a]
        };
        let Some(list) = self.webull_money_list(mode) else {
            let p = self.webull.money.lock().expect("wpaper")[mode_index(mode)]
                .list_pending
                .clone();
            let mut v = unread(match &p {
                Some(crate::accounts::Pending::NotRead { why, .. }) => why,
                _ => {
                    "not read yet: the accounts are listed when this page opens or the ticket does"
                }
            });
            v[0].reading = p == Some(crate::accounts::Pending::Reading);
            return v;
        };
        if list.is_empty() {
            return unread("no account listed");
        }
        let (reads, pending) = {
            let m = &self.webull.money.lock().expect("wpaper")[mode_index(mode)];
            (m.reads.clone(), m.pending.clone())
        };
        let any_open = self
            .webull
            .looks(mode)
            .lock()
            .expect("wpaper")
            .values()
            .any(|l| l.orders.as_ref().is_some_and(|o| !o.is_empty()));
        let rows = if any_open {
            self.store()
                .wpaper_shown(book(mode), 30, &ENDED)
                .unwrap_or_default()
        } else {
            vec![]
        };
        let mut out = vec![];
        for (i, acct) in list.iter().enumerate() {
            let label = account_label(acct, i);
            if acct.is_crypto() {
                out.push(webull_coin_acct(live, &acct.account_id, &label));
                continue;
            }
            let l = self
                .webull
                .looks(mode)
                .lock()
                .expect("wpaper")
                .get(&acct.account_id)
                .cloned()
                .unwrap_or_default();
            // A look that took the reader's balance shows it at the reader's time, as the reader's.
            let looked = l.balance.as_ref().and(l.balance_at.or(l.at));
            let read = reads
                .get(&acct.account_id)
                .filter(|r| looked.is_none_or(|t| r.at > t));
            let (balance, at, by) = match read {
                Some(r) => (Some(&r.balance), Some(r.at), r.by),
                None if l.balance.is_some() && l.balance_at.is_some() => (
                    l.balance.as_ref(),
                    l.balance_at,
                    l.balance_by.unwrap_or(BY_READER),
                ),
                None => (l.balance.as_ref(), l.at, "the ticket"),
            };
            let money = balance.map(money_of);
            let mut a = webull_acct(
                live,
                &acct.account_id,
                &label,
                money.as_ref(),
                by,
                &l.shelf,
                at,
            );
            let src = format!(
                "Webull's {} working orders, GET /trading/orders/open-orders/list, as the ticket last read them",
                if live { "live" } else { "paper" }
            );
            a.work(
                l.orders.as_ref().and(l.at),
                src,
                l.orders
                    .as_ref()
                    .map(|o| works(o, &rows, mode, &acct.account_id)),
            );
            match (l.at, l.shelf.at) {
                (None, _) => a.held_why = Some(TICKET_READS_HELD.into()),
                (Some(t), None) => {
                    a.positions_src = format!(
                        "{}; not read by the ticket's last look, at {}",
                        a.positions_src,
                        store::stamp(t)
                    )
                }
                _ => {}
            }
            let problem = match read {
                Some(_) => l.problem.and_then(|p| not_of_balance(&p)),
                None => l.problem,
            };
            a.problem = match (at, problem) {
                (None, _) => Some(
                    "not read yet: read about once a minute while this shows, and by the ticket"
                        .into(),
                ),
                (_, p) => p.map(|p| self.wpaper_scrub(&p).replace(&acct.account_id, "[account]")),
            };
            if balance.is_some_and(shows_no_money) {
                a.note = Some(NO_MONEY.into());
            }
            a.pending(pending.get(&acct.account_id));
            a.blocked = blocked;
            a.orders = accounts_counts(self.store(), live, &acct.account_id, day);
            out.push(a);
        }
        out
    }

    /// The stamp a kept account list carries: the paper key's, or LIVE's.
    fn webull_list_stamp(&self, mode: Mode) -> Option<String> {
        match mode {
            Mode::Paper => self.key_stamp_of(crate::vendors::WEBULL_VENDOR),
            Mode::Live => Some("live".to_string()),
        }
    }

    /// The accounts of this mode the reader may read: the ticket's list as last kept (copied to
    /// the reader's own), or the reader's copy once the switch off has cleared the ticket's.
    fn webull_money_list(&self, mode: Mode) -> Option<Vec<Account>> {
        let stamp = self.webull_list_stamp(mode);
        let kept = self.webull.accounts(mode).lock().expect("wpaper").clone();
        let mut m = self.webull.money.lock().expect("wpaper");
        let m = &mut m[mode_index(mode)];
        if let Some(k) = kept.filter(|(s, _, _)| *s == stamp) {
            m.list = Some(k);
        }
        match &m.list {
            Some((s, _, list)) if *s == stamp => Some(list.clone()),
            _ => None,
        }
    }

    /// The money reader, started by a signed-in GET of the accounts, for each mode with a key
    /// (and LIVE with its access token), its switch on or off. It reads only Webull's Balance,
    /// in the main lane, of one stock account a GET and never the crypto account: never
    /// positions, open orders, the account list or the coin lane. An account is read at most
    /// every MONEY_READ_EVERY, and no more than MONEY_READS_A_MINUTE reads a minute in all; one
    /// whose last read showed $0 only once a page's open could not read it (`asked`) or a
    /// ticket look finds money there again; and only while the ticket is quiet: no look,
    /// Preview, Send, Cancel, end or view under way in the mode, no look there in the last
    /// TICKET_QUIET_FOR and none since a Send or Cancel was first seen. It waits while the
    /// page's open reads. A paced, refused or failed read is dropped, never tried again at once
    /// or waited for, and an asked account stays asked. It takes no lock a ticket takes and
    /// writes only its own reads.
    pub(crate) fn webull_money_reads(&self) {
        for mode in [Mode::Paper, Mode::Live] {
            self.webull_money_read(mode);
        }
    }

    fn webull_money_read(&self, mode: Mode) {
        use crate::accounts::MONEY_READ_EVERY;
        let i = mode_index(mode);
        let Some(list) = self.webull_money_list(mode) else {
            return;
        };
        let stock: Vec<String> = list
            .iter()
            .filter(|a| !a.is_crypto())
            .map(|a| a.account_id.clone())
            .collect();
        let no_money: Vec<String> = stock
            .iter()
            .filter(|a| self.webull_shows_no_money(mode, a))
            .cloned()
            .collect();
        if self.webull.money_burst[i].try_lock().is_err() {
            return;
        }
        let now = self.host.now();
        if !self.webull.quiet(mode, now) {
            return;
        }
        let Ok(one) = self.webull.money_reading[i].clone().try_lock_owned() else {
            return;
        };
        // Read only, so the switch does not gate it; with no key, or LIVE with no usable access
        // token, nothing is asked.
        let Ok(client) = self.webull_client_any(mode, mode == Mode::Live) else {
            return;
        };
        if !self.webull.room_for_looks(&client, mode, now) {
            return;
        }
        let aid = {
            let mut m = self.webull.money.lock().expect("wpaper");
            let m = &mut m[i];
            let due = |a: &String| {
                m.tried
                    .get(a)
                    .is_none_or(|t| !(now >= *t && now - *t < MONEY_READ_EVERY))
            };
            let asked_one = stock
                .iter()
                .filter(|a| m.asked.contains(*a) && due(a))
                .min_by_key(|a| m.tried.get(*a).copied());
            let funded = stock
                .iter()
                .filter(|a| !no_money.contains(*a) && due(a))
                .min_by_key(|a| m.tried.get(*a).copied());
            let Some(aid) = asked_one.or(funded).cloned() else {
                return;
            };
            if !m.ask(now, MONEY_READS_A_MINUTE) {
                return;
            }
            m.tried.insert(aid.clone(), now);
            aid
        };
        let a = self.app();
        tokio::spawn(async move {
            let _one = one;
            let at = a.host.now();
            if !a.webull.quiet(mode, at) {
                return;
            }
            let worked = a.webull.worked_seq(mode);
            let id = aid.clone();
            let read = off_task(move || client.balance(&id)).await;
            if let Ok(balance) = read {
                a.webull.money.lock().expect("wpaper")[i].read_landed(
                    aid,
                    MoneyRead {
                        at,
                        by: BY_READER,
                        worked,
                        balance,
                    },
                );
            }
        });
    }

    /// The page's open (and Refresh): every stock account of each mode, $0 ones included, whose
    /// newest balance is older than PAGE_READ_EVERY, read now, one after another at Webull's
    /// Balance pace, each card saying it is reading until its read lands.
    pub(crate) fn webull_page_reads(&self) {
        for mode in [Mode::Paper, Mode::Live] {
            self.webull_page_read(mode);
        }
    }

    /// The ticket's quiet after a look or a Send does not hold it back (Jeszie asked for the
    /// read), but a ticket handler under way does: before the list read and each balance, and
    /// once one starts the reads left stop, said on their cards, and are asked of the reader.
    /// It reads the account list once when none is known (main lane, kept as the reader's own
    /// and, with the switch on, for the ticket where it has none newer), then Balance only:
    /// never positions, open orders, the coin lane or the crypto account (TICKET_READS_HELD).
    /// With the money reader it makes at most PAGE_READS_A_MINUTE balance calls a minute in a
    /// mode, and none past room_for_looks; an account past them is said not read. A paced read
    /// is asked once more after Webull's two seconds; a failed one is said on its card.
    fn webull_page_read(&self, mode: Mode) {
        let i = mode_index(mode);
        let stamp = self.webull_list_stamp(mode);
        let Ok(client) = self.webull_client_any(mode, mode == Mode::Live) else {
            return;
        };
        let Ok(burst) = self.webull.money_burst[i].clone().try_lock_owned() else {
            return;
        };
        let now = self.host.now();
        let todo = self.webull_money_list(mode).map(|list| {
            list.iter()
                .filter(|a| !a.is_crypto() && !self.webull_money_new(mode, &a.account_id, now))
                .map(|a| a.account_id.clone())
                .collect::<Vec<_>>()
        });
        {
            let mut m = self.webull.money.lock().expect("wpaper");
            let m = &mut m[i];
            match &todo {
                None => m.list_pending = Some(crate::accounts::Pending::Reading),
                Some(t) => {
                    for aid in t {
                        m.pending
                            .insert(aid.clone(), crate::accounts::Pending::Reading);
                    }
                }
            }
        }
        if todo.as_ref().is_some_and(|t| t.is_empty()) {
            return;
        }
        let a = self.app();
        tokio::spawn(async move {
            let _burst = burst;
            let _ends = PageReadEnds {
                money: a.clone(),
                mode,
                since: now,
            };
            a.webull_page_burst(mode, (Arc::new(client), stamp), todo, now)
                .await;
        });
    }

    async fn webull_page_burst(
        &self,
        mode: Mode,
        (client, stamp): (Arc<webull::Client>, Option<String>),
        todo: Option<Vec<String>>,
        since: DateTime<Utc>,
    ) {
        use crate::accounts::{Pending, TICKET_BUSY};
        let i = mode_index(mode);
        let not_read = |left: &[String], why: &str| {
            let mut m = self.webull.money.lock().expect("wpaper");
            let m = &mut m[i];
            for aid in left {
                let why = why.replace(aid.as_str(), "[account]");
                m.pending
                    .insert(aid.clone(), Pending::NotRead { why, since });
                m.asked.insert(aid.clone());
            }
        };
        let todo = match todo {
            Some(t) => t,
            None => {
                let listed = if !self.webull.idle(mode) {
                    Err(TICKET_BUSY.to_string())
                } else {
                    let c = client.clone();
                    match off_task(move || c.accounts()).await {
                        Ok(l)
                            if mode == Mode::Paper && l.iter().any(|a| !sandbox_account_ok(a)) =>
                        {
                            Err(
                                "Webull returned an account marked live or production; refused"
                                    .to_string(),
                            )
                        }
                        Ok(l) => Ok(l),
                        Err(e) => Err(format!("not read: accounts: {}", self.wpaper_scrub(&e))),
                    }
                };
                let listed = match listed {
                    Ok(_) if self.webull_list_stamp(mode) != stamp => {
                        Err("not read: the key changed while the list was read".to_string())
                    }
                    other => other,
                };
                if let Ok(list) = &listed {
                    // The ticket takes this list as its own read: its first look or check right
                    // after asks for none, so waits behind none. The switch is read under the
                    // lock a switch-off clears.
                    let mut kept = self.webull.accounts(mode).lock().expect("wpaper");
                    if self.webull_on(mode)
                        && kept
                            .as_ref()
                            .is_none_or(|(s, at, _)| *s != stamp || *at < since)
                    {
                        *kept = Some((stamp.clone(), since, list.clone()));
                    }
                }
                let mut m = self.webull.money.lock().expect("wpaper");
                let m = &mut m[i];
                match listed {
                    Ok(list) => {
                        m.list_pending = None;
                        let stock: Vec<String> = list
                            .iter()
                            .filter(|a| !a.is_crypto())
                            .map(|a| a.account_id.clone())
                            .collect();
                        m.list = Some((stamp, since, list));
                        for aid in &stock {
                            m.pending.insert(aid.clone(), Pending::Reading);
                        }
                        stock
                    }
                    Err(why) => {
                        m.list_pending = Some(Pending::NotRead { why, since });
                        return;
                    }
                }
            }
        };
        // Before each Balance: Webull's two seconds since the readers' last, no ticket work under
        // way, room in the minute for the ticket's calls and its open views' looks, and in the
        // readers' own.
        let turn = |aid: &str| {
            let at = self.host.now();
            let room = self.webull.room_for_looks(&client, mode, at);
            let worked = self.webull.worked_seq(mode);
            let mut m = self.webull.money.lock().expect("wpaper");
            let m = &mut m[i];
            if !self.webull.idle(mode) {
                return Err(TICKET_BUSY);
            }
            if !room {
                return Err(KEPT_FOR_LOOKS);
            }
            if !m.ask(at, PAGE_READS_A_MINUTE) {
                return Err(MINUTE_USED);
            }
            m.tried.insert(aid.to_string(), at);
            Ok((at, worked))
        };
        let gap = || {
            let last = self.webull.money.lock().expect("wpaper")[i].last_ask;
            tokio::time::sleep(
                last.map_or(Duration::ZERO, |t| BALANCE_GAP.saturating_sub(t.elapsed())),
            )
        };
        for (k, aid) in todo.iter().enumerate() {
            let left = &todo[k..];
            gap().await;
            let mut at = match turn(aid) {
                Ok(at) => at,
                Err(why) => return not_read(left, why),
            };
            let _one = self.webull.money_reading[i].clone().lock_owned().await;
            let ask = || {
                let (c, id) = (client.clone(), aid.clone());
                off_task(move || c.balance(&id))
            };
            let mut read = ask().await;
            if let Some(wait) = read.as_ref().err().and_then(|e| webull::paced_wait(e)) {
                tokio::time::sleep(wait).await;
                at = match turn(aid) {
                    Ok(at) => at,
                    Err(why) => return not_read(left, why),
                };
                read = ask().await;
            }
            match read {
                Ok(balance) => self.webull.money.lock().expect("wpaper")[i].read_landed(
                    aid.clone(),
                    MoneyRead {
                        at: at.0,
                        by: BY_PAGE,
                        worked: at.1,
                        balance,
                    },
                ),
                Err(e) => not_read(
                    std::slice::from_ref(aid),
                    &format!("not read: {}", self.wpaper_scrub(&e)),
                ),
            }
        }
    }

    /// This account's newest balance, a look's or the reader's, is under PAGE_READ_EVERY old.
    fn webull_money_new(&self, mode: Mode, account_id: &str, now: DateTime<Utc>) -> bool {
        let look = self
            .webull
            .looks(mode)
            .lock()
            .expect("wpaper")
            .get(account_id)
            .and_then(|l| l.balance.as_ref().and(l.balance_at.or(l.at)));
        let read = self.webull.money.lock().expect("wpaper")[mode_index(mode)]
            .reads
            .get(account_id)
            .map(|r| r.at);
        [look, read]
            .into_iter()
            .flatten()
            .any(|t| now >= t && now - t < crate::accounts::PAGE_READ_EVERY)
    }

    /// The newest Balance of this account, the reader's or a look's, showed no money.
    fn webull_shows_no_money(&self, mode: Mode, account_id: &str) -> bool {
        let look = self
            .webull
            .looks(mode)
            .lock()
            .expect("wpaper")
            .get(account_id)
            .and_then(|l| Some((l.at?, l.balance.clone()?)));
        let read = self.webull.money.lock().expect("wpaper")[mode_index(mode)]
            .reads
            .get(account_id)
            .map(|r| (r.at, r.balance.clone()));
        let newest = match (look, read) {
            (Some(l), Some(r)) => Some(if r.0 > l.0 { r } else { l }),
            (l, r) => l.or(r),
        };
        newest.is_some_and(|(_, b)| shows_no_money(&b))
    }
}

/// The working orders of one account's open-orders read, for its Accounts card, each with the
/// number of the row in `rows` (the same mode's) that is that order and that Cancel takes.
fn works(
    orders: &[Order],
    rows: &[WebullOrderRow],
    mode: Mode,
    account_id: &str,
) -> Vec<crate::accounts::Work> {
    let shares = |q: &str| units(q).map(|u| u as f64 / 1e9);
    orders
        .iter()
        .filter(|o| !o.status.ended())
        .map(|o| {
            let mine = |r: &&WebullOrderRow| {
                r.client_order_id == o.client_order_id && r.account_id == account_id
            };
            (o, rows.iter().find(mine))
        })
        .map(|(o, row)| crate::accounts::Work {
            id: row.filter(|r| cancelable(r, mode)).map(|r| r.id),
            ours: row.is_some(),
            symbol: o.symbol.clone(),
            side: o.side.word().to_string(),
            qty: o.quantity.as_deref().and_then(shares),
            filled: shares(&o.filled_quantity),
            price: o.limit_price.as_deref().and_then(|p| p.parse().ok()),
            kind: o.order_type.clone(),
            status: o.status.word(),
        })
        .collect()
}

/// Said on a card whose newest Balance showed no money: the reader skips it until asked.
const NO_MONEY: &str = "$0: read when opened";

/// A look's problem without its balance read's part, for a card whose money the reader gave.
fn not_of_balance(p: &str) -> Option<String> {
    let rest: Vec<&str> = p
        .split("; ")
        .filter(|s| !s.starts_with("balance: "))
        .collect();
    (!rest.is_empty()).then(|| rest.join("; "))
}

/// The orders chip's counts for one account: this ticket's own rows in it, today in New York.
fn accounts_counts(
    st: &store::Store,
    live: bool,
    account_id: &str,
    day: &str,
) -> Option<crate::accounts::Counts> {
    let (b, table) = if live {
        (Book::Live, "webull_live_orders")
    } else {
        (Book::Paper, "webull_orders")
    };
    let rows = st.wpaper_recent(b, crate::accounts::ROWS_COUNTED).ok()?;
    Some(crate::accounts::count(
        rows.iter().filter(|r| r.account_id == account_id).map(|r| {
            crate::accounts::bucket(
                &r.status,
                r.state.as_deref(),
                crate::accounts::filled_text(r.filled_qty.as_deref()),
                r.created_at.as_str() >= day,
            )
        }),
        format!(
            "table {table}: this ticket's own orders in this account, the newest {}, today in New York",
            crate::accounts::ROWS_COUNTED
        ),
    ))
}

pub fn clear_quotes<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    app.quotes.lock().expect("quotes").clear();
    app.webull.market.clear_quotes();
    app.clear_schwab_quotes();
}

pub fn age_quotes<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    by: Duration,
) {
    for (at, _) in app.quotes.lock().expect("quotes").values_mut() {
        *at = at.checked_sub(by).expect("uptime exceeds quote age");
    }
    app.age_schwab_quotes(by);
}

async fn off_task<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err("the Webull step did not finish".into()))
}

/// A read the pace refused for a second or two is asked once more after them. Blocking.
pub(crate) fn paced<P: OrderPort + 'static, M: Messenger + Clone + 'static, T>(
    app: &Inner<P, M>,
    mode: Mode,
    f: impl Fn() -> Result<T, String>,
) -> Result<T, String> {
    let first = f();
    let Some(wait) = first.as_ref().err().and_then(|e| webull::paced_wait(e)) else {
        return first;
    };
    std::thread::sleep(wait);
    if !app.webull_on(mode) {
        return Err(trading_off(mode));
    }
    f()
}

fn sandbox_account_ok(a: &Account) -> bool {
    let bad = |s: &str| {
        let u = s.to_ascii_uppercase();
        u.contains("LIVE") || u.contains("PROD")
    };
    !a.account_id.is_empty()
        && !bad(&a.account_id)
        && !bad(&a.account_type)
        && !a.account_class.as_deref().is_some_and(bad)
}

pub fn accounts_words(list: &[Account]) -> String {
    if list.is_empty() {
        return "sandbox accounts ok: 0 accounts".into();
    }
    let types: Vec<String> = list
        .iter()
        .map(|a| {
            let raw = if !a.account_type.is_empty() {
                a.account_type.as_str()
            } else {
                a.account_class.as_deref().unwrap_or("untyped")
            };
            webull::shapes::clip(raw)
        })
        .collect();
    format!("sandbox accounts ok ({}): {}", list.len(), types.join(", "))
}

/// Why the account list gave nothing to use.
enum ListErr {
    /// No list came.
    Unread(String),
    /// A sandbox list named an account live or production.
    Marked(String),
}

fn sandbox_accounts<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    client: &webull::Client,
) -> Result<Vec<Account>, String> {
    sandbox_list(app, client).map_err(|e| match e {
        ListErr::Unread(w) | ListErr::Marked(w) => w,
    })
}

/// The working orders and positions as good as read now: read a moment ago, with no Send since and
/// no buy of the stock working that could have filled.
fn stocks_as_new<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    aid: &str,
    symbol: &str,
) -> Option<Read<Rows>> {
    let (now, by) = (app.host.now(), (KEPT_AS_NEW, true));
    let r = app
        .webull
        .kept_for_press(mode, aid, now, by, |l| l.stocks.as_ref())?;
    let buys = |o: &Order| o.symbol == symbol && o.side == Side::Buy && !o.status.ended();
    (!r.said.0.iter().any(buys)).then_some(r)
}

/// The balance a press may buy by: a count of shares only has to fit what the account can pay, a
/// percent is of what is left.
fn balance_kept<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    aid: &str,
    percent: bool,
) -> Option<Read<Balance>> {
    let by = match percent {
        true => (KEPT_FOR_PERCENT, true),
        false => (KEPT_FOR_SHARES, false),
    };
    let now = app.host.now();
    app.webull
        .kept_for_press(mode, aid, now, by, |l| l.balance.as_ref())
}

/// The accounts last listed on this key, however long ago: a press does not wait for a new list.
fn accounts_known<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
) -> Option<Vec<Account>> {
    let stamp = accounts_stamp(app, mode);
    let kept = app.webull.accounts(mode).lock().expect("wpaper");
    kept.as_ref()
        .filter(|(s, _, _)| *s == stamp)
        .map(|(_, _, list)| list.clone())
}

fn accounts_stamp<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
) -> Option<String> {
    match mode {
        Mode::Paper => app.key_stamp_of(crate::vendors::WEBULL_VENDOR),
        Mode::Live => Some("live".to_string()),
    }
}

/// Blocking: the accounts on this key, kept a minute.
fn sandbox_list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    client: &webull::Client,
) -> Result<Vec<Account>, ListErr> {
    let mode = client.mode();
    let stamp = accounts_stamp(app, mode);
    let now = app.host.now();
    {
        let kept = app.webull.accounts(mode).lock().expect("wpaper");
        if let Some((s, at, list)) = kept.as_ref()
            && *s == stamp
            && now >= *at
            && now - *at < ACCOUNTS_FOR
        {
            return Ok(list.clone());
        }
    }
    let list = paced(app, mode, || client.accounts()).map_err(ListErr::Unread)?;
    if mode == Mode::Paper && list.iter().any(|a| !sandbox_account_ok(a)) {
        return Err(ListErr::Marked(
            "Webull returned an account marked live or production; refused".into(),
        ));
    }
    *app.webull.accounts(mode).lock().expect("wpaper") = Some((stamp, now, list.clone()));
    Ok(list)
}

fn choose_account(
    mode: Mode,
    accounts: &[Account],
    asked: Option<&str>,
) -> Result<Account, String> {
    let w = acct_words(mode);
    let ok = |a: &Account| !a.is_crypto() && (mode == Mode::Live || sandbox_account_ok(a));
    if accounts.is_empty() {
        return Err(format!("Webull listed no {w} accounts on this key."));
    }
    if let Some(id) = asked.map(str::trim).filter(|s| !s.is_empty()) {
        if accounts.iter().any(|a| a.account_id == id && a.is_crypto()) {
            return Err(
                "That Webull account is the crypto account; a stock order never goes there.".into(),
            );
        }
        return accounts
            .iter()
            .find(|a| a.account_id == id && ok(a))
            .cloned()
            .ok_or_else(|| format!("Not one of this key's Webull {w} accounts."));
    }
    accounts
        .iter()
        .find(|a| a.account_type.eq_ignore_ascii_case("CASH") && ok(a))
        .or_else(|| accounts.iter().find(|a| ok(a)))
        .cloned()
        .ok_or_else(|| {
            if accounts.iter().all(Account::is_crypto) {
                format!(
                    "Webull's {w} account list has only the crypto account; a stock order never goes there."
                )
            } else {
                format!("Webull listed no {w} stock account on this key.")
            }
        })
}

/// A crypto order's account: only one of class CRYPTO, the one asked or else the first listed.
fn choose_crypto_account(
    mode: Mode,
    accounts: &[Account],
    asked: Option<&str>,
) -> Result<Account, String> {
    let w = acct_words(mode);
    let ok = |a: &Account| a.is_crypto() && (mode == Mode::Live || sandbox_account_ok(a));
    if let Some(id) = asked.map(str::trim).filter(|s| !s.is_empty()) {
        if accounts
            .iter()
            .any(|a| a.account_id == id && !a.is_crypto())
        {
            return Err(
                "That Webull account is not the crypto account; a crypto order goes only there."
                    .into(),
            );
        }
        return accounts
            .iter()
            .find(|a| a.account_id == id && ok(a))
            .cloned()
            .ok_or_else(|| format!("Not one of this key's Webull {w} crypto accounts."));
    }
    accounts
        .iter()
        .find(|a| ok(a))
        .cloned()
        .ok_or_else(|| format!("Webull's {w} account list has no crypto account on this key."))
}

fn account_label(a: &Account, index: usize) -> String {
    let ty = if a.account_type.is_empty() {
        a.account_class.as_deref().unwrap_or("SANDBOX")
    } else {
        a.account_type.as_str()
    };
    match &a.number {
        Some(n) if !n.is_empty() => format!("{ty} · {n}"),
        _ => format!("{ty} #{}", index + 1),
    }
}

#[derive(Clone)]
struct QuoteRef {
    price_text: String,
    bid: Option<f64>,
    ask: Option<f64>,
    last: Option<f64>,
    age_s: Option<i64>,
    src: String,
    /// When the price itself was made: the quote's time for a bid or ask, the trade's for a last.
    at_ms: Option<i64>,
}

fn format_ref_price(px: f64) -> Option<(String, i128)> {
    if !px.is_finite() || px <= 0.0 || px >= 1_000_000_000.0 {
        return None;
    }
    let scaled4 = (px * 10_000.0).round() as i128;
    if scaled4 <= 0 {
        return None;
    }
    let u = scaled4 * 100_000;
    Some((units_text(u), u))
}

fn schwab_fresh(v: &Value, now: chrono::DateTime<Utc>) -> bool {
    v["quote_time"]
        .as_i64()
        .is_some_and(|qt| (-5..15).contains(&crate::schwab_market::age_s(now, qt)))
}

/// The price an order check may use: a Schwab quote Schwab calls real-time, with its own
/// recent time, and only its ask for a buy or its bid for a sale. An IBKR snapshot has no
/// quote time, so none is asked for here.
fn order_check_price(
    schwab: Option<&Value>,
    side: Side,
    now: chrono::DateTime<Utc>,
) -> Option<(f64, &'static str)> {
    let v = schwab
        .filter(|v| v["realtime"].as_bool() == Some(true))
        .filter(|v| schwab_fresh(v, now))?;
    pick_quote_side(v, side, true)
}

fn pick_quote_side(v: &Value, side: Side, for_order: bool) -> Option<(f64, &'static str)> {
    let pos = |k: &str| v[k].as_f64().filter(|x| x.is_finite() && *x > 0.0);
    let first = match side {
        Side::Buy => pos("ask").map(|p| (p, "ask")),
        Side::Sell => pos("bid").map(|p| (p, "bid")),
    };
    if for_order {
        return first;
    }
    first
        .or_else(|| pos("last").map(|p| (p, "last")))
        .or_else(|| pos("close").map(|p| (p, "close")))
}

async fn quote_for_symbol<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    sym: &str,
    side: Side,
    for_order: bool,
) -> Option<QuoteRef> {
    if !crate::symbol_ok(sym) {
        return None;
    }
    let now = app.host.now();
    let open = calendar::is_open(now);
    let ttl = if open {
        Duration::from_secs(20)
    } else {
        Duration::from_secs(300)
    };
    let pos = |v: &Value, k: &str| v[k].as_f64().filter(|x| x.is_finite() && *x > 0.0);

    if schwab::market::signed_in(&app.root, Utc::now()) {
        let fresh_ttl = if for_order { ORDER_QUOTE_REFRESH } else { ttl };
        let map = match app.rest_quotes(&[sym.to_string()], fresh_ttl).await {
            Ok(m) => Ok(m),
            Err(_) if for_order => app.rest_quotes(&[sym.to_string()], ORDER_QUOTE_FOR).await,
            Err(e) => Err(e),
        };
        if let Ok(map) = map
            && let Some(v) = map.get(sym)
            && let Some((px, which)) = if for_order {
                // Aged against the clock as it is once the quote is here, not as the read began.
                order_check_price(Some(v), side, app.host.now())
            } else {
                pick_quote_side(v, side, false)
            }
            && let Some((price_text, _)) = format_ref_price(px)
        {
            let now = app.host.now();
            return Some(QuoteRef {
                price_text,
                bid: pos(v, "bid"),
                ask: pos(v, "ask"),
                last: pos(v, "last"),
                age_s: v["quote_time"]
                    .as_i64()
                    .map(|qt| crate::schwab_market::age_s(now, qt).max(0)),
                src: format!("Schwab's {which} quote for {sym}"),
                at_ms: match which {
                    "last" => v["trade_time"].as_i64(),
                    _ => v["quote_time"].as_i64(),
                },
            });
        }
    }

    if for_order {
        return None;
    }

    let quiet = calendar::gateway_quiet(now);
    let cached = app.quotes.lock().expect("quotes").get(sym).cloned();
    let keep = if quiet { Duration::from_secs(300) } else { ttl };
    let v = match cached {
        Some((at, v)) if at.elapsed() < keep => Some(v),
        _ if !quiet => {
            let read_at = Utc::now().to_rfc3339();
            let q = app.read("quote", app.host.engine.quote(sym)).await;
            if q.is_ok() {
                app.keep_quote(sym, &q, &read_at);
                app.quotes
                    .lock()
                    .expect("quotes")
                    .get(sym)
                    .map(|(_, v)| v.clone())
            } else {
                cached.map(|(_, v)| v)
            }
        }
        other => other.map(|(_, v)| v),
    }?;

    let (px, which) = pick_quote_side(&v, side, false)?;
    let (price_text, _) = format_ref_price(px)?;
    Some(QuoteRef {
        price_text,
        bid: pos(&v, "bid"),
        ask: pos(&v, "ask"),
        last: pos(&v, "last"),
        age_s: None,
        src: format!("IBKR's {which} quote for {sym}"),
        at_ms: None,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradingBody {
    on: bool,
    #[serde(default)]
    confirm: bool,
    /// Turning off: the stops that end with it.
    #[serde(default)]
    ids: Option<Vec<i64>>,
}

pub async fn get_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let set_at = app
        .store()
        .wpaper_trading(Book::Paper)
        .ok()
        .flatten()
        .map(|r| r.2);
    Ok(Json(json!({
        "on": app.wpaper_on(),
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
        .wpaper_trading(Book::Live)
        .ok()
        .flatten()
        .map(|r| r.2);
    let keys = station_core::Env::load(&app.root)
        .ok()
        .and_then(|e| crate::vendors::WebullLive::from_env(&e))
        .is_some();
    let (working, sending) = app.webull_live_counts();
    Ok(Json(json!({
        "on": app.webull_on(Mode::Live),
        "set_at": set_at,
        "keys": keys,
        "access": crate::webull_market::access_json(&app),
        "working": working,
        "sending": sending,
        "cap": app.webull_live_cap().unwrap_or(1),
        "cap_default": store::webull::LIVE_CAP_DEFAULT,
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
    let path = "/api/webull/trading";
    if !b.on {
        return switch_off(&app, Mode::Paper, b.ids, peer, path)
            .await
            .map(Json);
    }
    if !b.confirm || b.ids.is_some() {
        return Err(ApiError::bad(
            "Turning Webull paper trading on needs its confirm: nothing was changed.",
        ));
    }
    write_switch(&app, Mode::Paper, true, peer, path)?;
    Ok(Json(json!({"saved": true, "on": app.wpaper_on()})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveTradingBody {
    on: bool,
    #[serde(default)]
    confirm: bool,
    /// Turning off: the stops that end with it.
    #[serde(default)]
    ids: Option<Vec<i64>>,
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
    let path = "/api/webull/live/trading";
    let mut out = if b.on {
        if !b.confirm || b.ids.is_some() {
            return Err(ApiError::bad(
                "Turning Webull LIVE trading on (real money) needs its confirm: nothing was changed.",
            ));
        }
        app.webull_client_any(Mode::Live, true)
            .map_err(|e| ApiError::bad(format!("{e}: nothing was changed.")))?;
        crate::proof::prove(
            &app,
            peer,
            &headers,
            crate::proof::action::WEBULL_LIVE_TRADING_ON,
            crate::proof::Proof::new(b.password, b.key),
            path,
        )
        .await?;
        write_switch(&app, Mode::Live, true, peer, path)?;
        json!({"saved": true, "on": app.webull_on(Mode::Live)})
    } else {
        switch_off(&app, Mode::Live, b.ids, peer, path).await?
    };
    let (working, sending) = app.webull_live_counts();
    (out["working"], out["sending"]) = (json!(working), json!(sending));
    Ok(Json(out))
}

/// Trading off, and the stops of `ids` with it: with it off nothing is asked of Webull, so none
/// could sell. With stops on and no `ids` nothing is changed: they are named, to be asked about.
async fn switch_off<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
    ids: Option<Vec<i64>>,
    peer: SocketAddr,
    path: &'static str,
) -> Result<Value, ApiError> {
    let stops: store::exits::Book = book(mode).into();
    let open = move |app: &App<P, M>| {
        // One that does not read never keeps the switch on.
        crate::exits::exits_open_json(&house(app), stops).unwrap_or_default()
    };
    if ids.is_none() && app.webull_on(mode) {
        let named = open(app);
        if !named.is_empty() {
            return Ok(json!({"saved": false, "on": true, "exits": named}));
        }
    }
    let app = app.clone();
    // On a task of its own: a page that goes away leaves no half of it done.
    let done = tokio::spawn(async move {
        let words = format!("You turned {} trading off.", mode_words(mode));
        let named = ids.is_some();
        let ids = ids.unwrap_or_default();
        let over = crate::exits::end_named(&house(&app), stops, &ids, &words).await;
        write_switch(&app, mode, false, peer, path)?;
        let mut out = json!({"saved": true, "on": app.webull_on(mode)});
        let left = open(&app);
        if named || !left.is_empty() {
            let n = over.ended.len();
            app.log(path, peer, &format!("{n} stops ended with it"));
            (out["ended"], out["left"]) = (json!(over.ended), json!(left));
            out["sold"] = json!(over.sold);
        }
        Ok(out)
    });
    done.await.unwrap_or_else(|_| {
        Err(ApiError::bad(
            "Turning it off did not finish: look at the switch.",
        ))
    })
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
        .set_wpaper_trading(book(mode), on, BY, &at, &sig)?;
    if on {
        app.webull.looks(mode).lock().expect("wpaper").clear();
    } else {
        app.webull.clear_caches(mode);
    }
    let w = if on { "on" } else { "off" };
    app.log(path, peer, &format!("{} trading {w}", mode_words(mode)));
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
    if b.dollars < 1 {
        return Err(ApiError::bad(CAP_WHOLE));
    }
    let now = app.webull_live_cap()?;
    let path = "/api/webull/live/cap";
    let raise = b.dollars > now;
    if raise {
        if !b.confirm || b.from != Some(now) {
            return Err(ApiError::bad(format!(
                "Raising the Webull live limit from ${now} to ${} (real money) needs its confirm, naming ${now}, and your screen password or a key: nothing was changed.",
                b.dollars
            )));
        }
        crate::proof::prove(
            &app,
            peer,
            &headers,
            crate::proof::action::WEBULL_LIVE_CAP_RAISE,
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
            .wlive_raise_cap(b.dollars, now, (BY, &at, &sig), &genuine)?
    } else {
        app.store()
            .wlive_lower_cap(b.dollars, (BY, &at, &sig), &genuine)?
    };
    if !done {
        return Err(ApiError::bad(if raise {
            format!(
                "The Webull live limit was not raised: it is ${} now, not the ${now} your confirm named. Nothing was changed.",
                app.webull_live_cap()?
            )
        } else {
            lower_refused(b.dollars, app.webull_live_cap()?)
        }));
    }
    app.log(
        path,
        peer,
        &format!(
            "Webull live limit {} to ${}",
            if raise { "raised" } else { "set" },
            b.dollars
        ),
    );
    Ok(Json(json!({"saved": true, "cap": app.webull_live_cap()?})))
}

const CAP_WHOLE: &str =
    "The Webull live limit is a whole number of dollars, 1 or more: nothing was changed.";

fn lower_refused(asked: i64, now: i64) -> String {
    format!(
        "The Webull live limit was not set to ${asked}: it is ${now} now, lower than that, and raising it needs its confirm. Nothing was changed."
    )
}

pub async fn test<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    session(&app, &headers)?;
    if !app.wpaper_on() {
        return Ok(Json(json!({
            "ok": false,
            "detail": "Paper trading is off: turn WEBULL PAPER TRADING on first; nothing was asked of Webull.",
        })));
    }
    {
        let mut last = app.webull.tested.lock().expect("wpaper");
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            return Ok(Json(
                json!({"ok": false, "wait": true, "detail": "one sandbox account test every 10 seconds; wait a moment"}),
            ));
        }
        *last = Some(Instant::now());
    }
    let began = app.test_begins(crate::vendors::WEBULL_VENDOR);
    let r = match app.wpaper_client() {
        Ok(c) => off_task(move || c.accounts()).await,
        Err(e) => Err(e),
    };
    let r = match r {
        Ok(list) if list.iter().any(|a| !sandbox_account_ok(a)) => {
            Err("Webull returned an account marked live or production; refused".into())
        }
        other => other,
    };
    match &r {
        Ok(list) => {
            *app.webull.accounts(Mode::Paper).lock().expect("wpaper") =
                Some((began.clone(), app.host.now(), list.clone()));
            app.keep_test(
                crate::vendors::WEBULL_VENDOR,
                began,
                crate::logins::Check::Ok,
            );
        }
        Err(e) => {
            let check = if e.contains("answered 401:") || e.contains("answered 403:") {
                crate::logins::Check::Wrong(e.clone())
            } else {
                crate::logins::Check::Blip(e.clone())
            };
            app.keep_test(crate::vendors::WEBULL_VENDOR, began, check);
        }
    }
    let said = if r.is_ok() {
        "sandbox accounts read"
    } else {
        "sandbox accounts not read"
    };
    app.log("/api/webull/test", peer, said);
    Ok(Json(match r {
        Ok(list) => {
            let words = app.wpaper_scrub(&accounts_words(&list));
            json!({"ok": true, "detail": words})
        }
        Err(e) => {
            let words = format!("sandbox accounts: {}", app.wpaper_scrub(&e));
            json!({"ok": false, "detail": words})
        }
    }))
}

const ENDED: [&str; 3] = ["FILLED", "CANCELLED", "FAILED"];

fn ended(state: &str) -> bool {
    ENDED.contains(&state)
}

fn working(r: &WebullOrderRow) -> bool {
    r.status == "sent" && !r.state.as_deref().is_some_and(ended)
}

/// A row the Cancel route takes.
fn cancelable(r: &WebullOrderRow, mode: Mode) -> bool {
    working(r) || (r.status == "unclear" && mode == Mode::Live)
}

fn shelf_row(p: &webull::shapes::Position) -> Option<crate::broker::ShelfRow<'_>> {
    Some(crate::broker::ShelfRow {
        symbol: p.symbol.clone(),
        qty: units(&p.quantity)?,
        avg: p.cost_price.as_deref(),
        value: p.market_value.as_deref(),
        last: p.last_price.as_deref(),
        per: p.asset.shares_per(),
    })
}

fn kind_word(p: &webull::shapes::Position) -> Option<&'static str> {
    use webull::shapes::Asset;
    p.asset_said.then_some(match p.asset {
        Asset::Stock => "stock",
        Asset::Crypto => "crypto",
        Asset::Other(_) => "other",
    })
}

fn look_shelf<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    account_id: &str,
) -> crate::broker::Shelf {
    let looks = app.webull.looks(mode).lock().expect("wpaper");
    looks
        .get(account_id)
        .map(|l| l.shelf.clone())
        .unwrap_or_default()
}

/// What an account made or lost today, and its value now. Webull's own figure is today's only from
/// the open to 8 PM; at other hours the value is held against the last close's, where it was kept.
fn day_of(
    store: &store::Store,
    mode: Mode,
    account_id: &str,
    b: &Balance,
    now: DateTime<Utc>,
) -> (Option<f64>, Option<f64>) {
    let dollars = |s: &str| units(s).map(|n| n as f64 / 1e9);
    let value = b.net_liquidation.as_deref().and_then(dollars);
    let (date, t) = calendar::ny(now);
    let hm = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).expect("time");
    let own = b.figures.iter().find(|(k, _)| *k == "day_profit_loss");
    let own = own
        .filter(|_| calendar::is_trading_day(date) && t >= hm(9, 30) && t < hm(20, 0))
        .and_then(|(_, v)| dollars(v));
    let key = format!(
        "webull:{}:{account_id}",
        crate::accounts::mode_word(mode == Mode::Live)
    );
    let worked = || {
        let was = crate::account_days::value_before_today(store, &key, now)?;
        Some(value? - was)
    };
    (own.or_else(worked), value)
}

fn risk_facts<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
    account_id: &str,
    buying_power: Option<f64>,
) -> Result<crate::ticket_guard::RiskFacts, String> {
    let mut facts = crate::broker::risk_today(
        app.store(),
        flow_risk_book(mode.into()),
        account_id,
        &look_shelf(app, mode, account_id).costs(),
        app.host.now(),
    )?;
    facts.buying_power = buying_power;
    Ok(facts)
}

pub async fn preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<PreviewBody>, JsonRejection>,
) -> Answer {
    preview_in(app, Mode::Paper, peer, headers, b).await
}

pub async fn live_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<PreviewBody>, JsonRejection>,
) -> Answer {
    preview_in(app, Mode::Live, peer, headers, b).await
}

async fn preview_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    mode: Mode,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<PreviewBody>, JsonRejection>,
) -> Answer {
    let _busy = app.webull.busy(mode);
    session(&app, &headers)?;
    let b = body(b)?;
    // Stocks go in whole shares; a coin's dollars are made coins at this Preview.
    if b.notional.is_some() && b.asset.as_deref() != Some("crypto") {
        return Err(reload());
    }
    app.webull_client(mode).map_err(bad)?;
    let a = ticket(&app);
    let shows = crate::broker::shows_fees(&headers);
    crate::broker::preview(&app, &FLOW, a.clone(), a, mode.into(), peer, b, shows).await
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
    let _busy = app.webull.busy(mode);
    session(&app, &headers).map_err(ApiError::not_sent)?;
    let b = body(b).map_err(ApiError::not_sent)?;
    app.webull_client(mode)
        .map_err(crate::broker::nothing_sent)?;
    let state = app.webull.flow.clone();
    let broker = ticket(&app);
    let store = broker.clone();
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
        false,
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
    send_in(app, Mode::Paper, peer, headers, b).await
}

pub async fn live_send<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    send_in(app, Mode::Live, peer, headers, b).await
}

pub async fn end<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    end_in(app, Mode::Paper, peer, headers, b).await
}

pub async fn live_end<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    end_in(app, Mode::Live, peer, headers, b).await
}

async fn end_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    mode: Mode,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    let _busy = app.webull.busy(mode);
    session(&app, &headers)?;
    let b = body(b)?;
    let a = ticket(&app);
    crate::broker::end(&app, &FLOW, a, mode.into(), peer, b).await
}

pub async fn live_arm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    let _busy = app.webull.busy(Mode::Live);
    session(&app, &headers)?;
    let b = body(b)?;
    crate::broker::arm(&app, &FLOW, ticket(&app), peer, b).await
}

async fn send_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    mode: Mode,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<SendBody>, JsonRejection>,
) -> Answer {
    let _busy = app.webull.busy(mode);
    session(&app, &headers)?;
    let b = body(b)?;
    let a = ticket(&app);
    let state = app.webull.flow.clone();
    let first = if !app.webull_on(mode) {
        Some(crate::broker::trading_off(&FLOW, mode.into()))
    } else {
        app.webull_client(mode)
            .err()
            .map(|e| format!("{e} Nothing was sent."))
    };
    if let Some(w) = first {
        let store: &dyn crate::broker::HoldStore = &*a;
        return Err(crate::broker::refuse_first(
            &state,
            store,
            mode.into(),
            &b.preview_ref,
            w,
            &crate::broker::stamp_now(&app),
        )
        .await);
    }
    crate::broker::send(&app, &FLOW, state, a.clone(), a, mode.into(), peer, b).await
}

fn flow_risk_book(mode: BMode) -> store::TicketGuardBook {
    match mode {
        BMode::Paper => store::TicketGuardBook::WebullPaper,
        BMode::Live => store::TicketGuardBook::WebullLive,
    }
}

fn flow_preview_route(mode: BMode) -> &'static str {
    match mode {
        BMode::Paper => "/api/webull/preview",
        BMode::Live => "/api/webull/live/preview",
    }
}

fn flow_send_route(mode: BMode) -> &'static str {
    match mode {
        BMode::Paper => "/api/webull/send",
        BMode::Live => "/api/webull/live/send",
    }
}

fn flow_cancel_route(mode: BMode) -> &'static str {
    match mode {
        BMode::Paper => "/api/webull/cancel",
        BMode::Live => "/api/webull/live/cancel",
    }
}

fn flow_end_route(mode: BMode) -> &'static str {
    match mode {
        BMode::Paper => "/api/webull/end",
        BMode::Live => "/api/webull/live/end",
    }
}

fn flow_arm_json(until: &str) -> Value {
    json!({
        "armed": true,
        "until": until,
        "arm_for_s": crate::broker::ARM_FOR.num_seconds(),
        "words": "REAL MONEY: press Confirm within one minute to send this order to your Webull live account.",
    })
}

pub(crate) static FLOW: crate::broker::Flow = crate::broker::Flow {
    id: crate::vendors::WEBULL_VENDOR,
    name: "Webull",
    paper_name: "Webull paper",
    live_name: "Webull LIVE",
    client_prefix,
    table: orders_table,
    risk_book: flow_risk_book,
    routes: crate::broker::Routes {
        preview: flow_preview_route,
        send: flow_send_route,
        arm: "/api/webull/live/arm",
        cancel: flow_cancel_route,
        end: flow_end_route,
    },
    preview_keys: &["account_id", "live", "cap"],
    arm_json: flow_arm_json,
    crypto_tif,
};

/// Webull's crypto time in force, as its CryptoSpec writes it: LIMIT goes DAY, MARKET goes IOC.
fn crypto_tif(limit: bool) -> &'static str {
    if limit { "DAY" } else { "IOC" }
}

impl From<Mode> for BMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Paper => Self::Paper,
            Mode::Live => Self::Live,
        }
    }
}

fn webull_mode(mode: BMode) -> Mode {
    match mode {
        BMode::Paper => Mode::Paper,
        BMode::Live => Mode::Live,
    }
}

/// Webull's words for an order's state beside the shared flow's.
const STATES: [(&str, &str); 5] = [
    ("SUBMITTED", "new"),
    ("PARTIAL_FILLED", "partially_filled"),
    ("FILLED", "filled"),
    ("CANCELLED", "canceled"),
    ("FAILED", "rejected"),
];

/// Webull's order words in the shared flow's words (its rows keep Webull's).
fn neutral_state(state: &str) -> String {
    let known = STATES.iter().find(|(webull, _)| *webull == state);
    known.map_or(state, |(_, shared)| shared).to_string()
}

/// The way back: what its rows keep of a state said in either's words.
fn webull_state(state: &str) -> &str {
    let known = STATES.iter().find(|(_, shared)| *shared == state);
    known.map_or(state, |(webull, _)| webull)
}

fn neutral_order(r: &WebullOrderRow) -> crate::broker::Order {
    crate::broker::Order {
        account: Some(r.account_id.clone()),
        client_ref: r.client_order_id.clone(),
        symbol: r.symbol.clone(),
        side: if r.side == "sell" {
            BSide::Sell
        } else {
            BSide::Buy
        },
        limit: r.order_type == "limit",
        qty: Some(r.qty.clone()),
        notional: None,
        limit_price: r.limit_price.clone(),
        session: Session::parse(&r.session).unwrap_or(Session::Regular),
        stop_price: None,
        ref_price: r.ref_price.clone(),
        asset: match r.asset {
            store::asset::OrderAsset::Crypto => crate::broker::Asset::Crypto,
            store::asset::OrderAsset::Stock => crate::broker::Asset::Stock,
        },
    }
}

pub(crate) fn neutral_row(r: &WebullOrderRow) -> crate::broker::OrderRow {
    crate::broker::OrderRow {
        id: r.id,
        preview_ref: r.preview_ref.clone(),
        order: neutral_order(r),
        status: r.status.clone(),
        broker_ref: r.webull_id.clone(),
        state: r.state.as_deref().map(neutral_state),
        filled_qty: r.filled_qty.clone(),
        filled_avg_price: r.filled_avg_price.clone(),
        answer: r.answer.clone(),
        created_at: r.created_at.clone(),
        expires_at: r.expires_at.clone(),
        read_at: r.read_at.clone(),
        cancel_asked_at: r.cancel_asked_at.clone(),
    }
}

fn neutral_rows(rows: Vec<WebullOrderRow>) -> Vec<crate::broker::OrderRow> {
    rows.iter().map(neutral_row).collect()
}

fn neutral_remote(o: &Order) -> crate::broker::RemoteOrder {
    crate::broker::RemoteOrder {
        broker_ref: o.order_id.clone().unwrap_or_default(),
        client_ref: o.client_order_id.clone(),
        symbol: o.symbol.clone(),
        asset: if o.asset.is_crypto() {
            crate::broker::Asset::Crypto
        } else {
            crate::broker::Asset::Stock
        },
        side: Some(match o.side {
            Side::Buy => BSide::Buy,
            Side::Sell => BSide::Sell,
        }),
        qty: o.quantity.clone(),
        filled_qty: o.filled_quantity.clone(),
        filled_avg_price: o.filled_price.clone(),
        state: o.status.word(),
        ended: o.status.ended(),
    }
}

/// The same with its state in the shared flow's words, as the stops compare it.
pub(crate) fn neutral_said(o: &Order) -> crate::broker::RemoteOrder {
    let o = neutral_remote(o);
    crate::broker::RemoteOrder {
        state: neutral_state(&o.state),
        ..o
    }
}

/// An account's rows as a stop goes by them. An option can be listed under its stock's own
/// symbol, and a row can leave out what it is of: neither is shares.
pub(crate) fn shares_of(
    positions: &[webull::shapes::Position],
    open: &[Order],
) -> crate::broker::StockRows {
    use webull::shapes::Asset;
    let mut out = crate::broker::StockRows::default();
    for p in positions.iter().filter(|p| p.asset == Asset::Stock) {
        match units(&p.quantity) {
            Some(0) => {}
            Some(n) if p.asset_said && n > 0 => out.positions.push(crate::broker::Position {
                symbol: p.symbol.clone(),
                qty: p.quantity.clone(),
                long: true,
                avg_price: p.cost_price.clone(),
                market_value: p.market_value.clone(),
                ..Default::default()
            }),
            Some(_) if p.asset_said => {}
            _ => {
                out.unsaid.insert(p.symbol.clone());
            }
        }
    }
    let stocks = open.iter().filter(|o| o.asset == Asset::Stock);
    out.open = stocks.map(neutral_said).collect();
    out
}

/// The account a stop's own calls are made in: the one its row keeps, or none.
pub(crate) fn stop_account(mode: Mode, key: Option<&str>) -> Result<String, String> {
    let id = key.filter(|k| !k.is_empty());
    let id = id.ok_or("the stop does not say which Webull account it is in")?;
    let only = Account {
        account_id: id.to_string(),
        account_type: String::new(),
        account_class: None,
        number: None,
    };
    if mode == Mode::Paper && !sandbox_account_ok(&only) {
        return Err("the stop's account is marked live or production; refused".into());
    }
    Ok(only.account_id)
}

fn unsaid_words(sym: &str) -> String {
    format!("Webull did not say what its {sym} row is of, or how many")
}

fn order_spec(o: &crate::broker::Order) -> Result<OrderSpec, SpecRefusal> {
    OrderSpec::new(&Draft {
        symbol: &o.symbol,
        side: match o.side {
            BSide::Buy => Side::Buy,
            BSide::Sell => Side::Sell,
        },
        order_type: if o.limit {
            OrderType::Limit
        } else {
            OrderType::Market
        },
        quantity: o.qty.as_deref().unwrap_or_default(),
        limit_price: o.limit_price.as_deref(),
        ref_price: o.ref_price.as_deref(),
        client_order_id: &o.client_ref,
        session: match o.session {
            Session::Regular => TradingSession::Core,
            Session::Extended => TradingSession::All,
            Session::Overnight => TradingSession::Night,
        },
    })
}

/// A live regular-session market order while that session is closed: never
/// held or sent (it would trade at the open's price, past every check made now).
fn live_market_closed(mode: Mode, o: &crate::broker::Order, now: DateTime<Utc>) -> bool {
    mode == Mode::Live
        && o.asset != crate::broker::Asset::Crypto
        && o.session == Session::Regular
        && !o.limit
        && !calendar::is_open(now)
}

fn coin_spec(o: &crate::broker::Order, coin: &Coin) -> Result<CryptoSpec, CryptoRefusal> {
    CryptoSpec::new(&CryptoDraft {
        coin,
        side: match o.side {
            BSide::Buy => Side::Buy,
            BSide::Sell => Side::Sell,
        },
        order_type: if o.limit {
            OrderType::Limit
        } else {
            OrderType::Market
        },
        quantity: o.qty.as_deref().unwrap_or_default(),
        limit_price: o.limit_price.as_deref(),
        ref_price: o.ref_price.as_deref(),
        client_order_id: &o.client_ref,
    })
}

/// Webull's own crypto snapshot for a coin, through this mode's client only: a paper order is
/// priced from the sandbox's answer, never from live.
async fn coin_quote<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
    symbol: &str,
    side: BSide,
) -> Option<crate::broker::Quote> {
    if !webull::spec::crypto_symbol_ok(symbol) {
        return None;
    }
    let client = app.webull_client_reading(mode).ok()?;
    let s = symbol.to_string();
    let list = off_task(move || client.other_snapshots(&[s.as_str()], Category::UsCrypto))
        .await
        .ok()?;
    let q = list.into_iter().find(|q| q.symbol == symbol)?;
    let pos = |x: Option<f64>| x.filter(|v| v.is_finite() && *v > 0.0);
    let (px, which) = match side {
        BSide::Buy => (pos(q.ask)?, "ask"),
        BSide::Sell => (pos(q.bid)?, "bid"),
    };
    let now_ms = app.host.now().timestamp_millis();
    Some(crate::broker::Quote {
        price: crate::broker::coin_price_text(px)?,
        ask: pos(q.ask),
        bid: pos(q.bid),
        last: pos(q.price),
        age_s: q.quote_time_ms.map(|t| ((now_ms - t) / 1000).max(0)),
        src: format!("Webull's crypto {which} for {symbol}"),
        at_ms: q.quote_time_ms,
    })
}

/// The coins the picker asks Webull about (its coin list is asked by symbol); only those Webull
/// lists are shown. A builder default.
const COINS_ASKED: [&str; 20] = [
    "BTCUSD", "ETHUSD", "SOLUSD", "XRPUSD", "DOGEUSD", "LTCUSD", "BCHUSD", "ADAUSD", "AVAXUSD",
    "LINKUSD", "DOTUSD", "XLMUSD", "UNIUSD", "AAVEUSD", "SHIBUSD", "PEPEUSD", "SUIUSD", "HBARUSD",
    "ETCUSD", "USDCUSD",
];

pub async fn coins<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<crate::crypto_switch::CoinsQuery>,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(coins_json(&app, q.live).await))
}

/// The coin picker's list, as Webull's coin list answers for this mode's own key.
async fn coins_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    live: bool,
) -> Value {
    let mode = if live { Mode::Live } else { Mode::Paper };
    let src = "Webull's coin details (GET /trading/instruments/crypto/profiles/list), asked for the picker's coins";
    let client = match app.webull_client_reading(mode) {
        Ok(c) => c,
        Err(e) => return json!({"coins": [], "problem": app.wpaper_scrub(&e), "src": src}),
    };
    let key = client.key_tag();
    let read = off_task(move || client.crypto_coins_not_a_sale(&COINS_ASKED)).await;
    if let Ok(list) = &read {
        app.webull.saw_coins(mode, key, list, app.host.now());
    }
    match read {
        Ok(list) => json!({
            "coins": list.iter().map(|c| json!({
                "symbol": c.symbol,
                "tradable": c.status == webull::shapes::CoinStatus::Tradable,
                "step": c.lot_size,
                "price_step": c.price_step,
                "min_dollars": c.min_trade_amt,
            })).collect::<Vec<_>>(),
            "problem": Value::Null,
            "src": src,
        }),
        Err(e) => json!({"coins": [], "problem": app.wpaper_scrub(&e), "src": src}),
    }
}

/// A crypto order's checks: the crypto account only (its class read again at the Send), the
/// coin from Webull's own list, and what that account holds and has working.
fn check_crypto<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
    order: &crate::broker::Order,
    held: &crate::broker::Held,
) -> Result<(), Refusal> {
    use crate::broker::Asset;
    if !webull::spec::crypto_symbol_ok(&order.symbol) {
        return Err(Refusal::Spec(format!(
            "{} is not a Webull coin symbol such as BTCUSD",
            order.symbol
        )));
    }
    if !held.sized_later() && (order.qty.is_none() || order.notional.is_some()) {
        return Err(Refusal::Rule("enter the quantity in coins".into()));
    }
    // At a Send the order's terms were checked at its Preview; the place checks them again.
    let spec = |coin: &Coin| {
        if held.sized_later() || !held.check_spec() {
            return Ok(());
        }
        coin_spec(order, coin).map(|_| ()).map_err(|r| {
            if details_decide(&r) {
                held.write(|h| h.details_refused = true);
            }
            Refusal::Spec(r.to_string())
        })
    };
    if !held.can_read() {
        return match held.coin::<Coin>() {
            Some(c) => spec(&c),
            None => Ok(()),
        };
    }
    let client = app.webull_client(mode).map_err(Refusal::Read)?.coin_lane();
    // A Send already names the crypto account its Preview read: with the list unread it reads
    // that account alone, and only a sale may go on it (the flow refuses an opening).
    let bound = order
        .account
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty() && !held.check_spec());
    let (acct, idx, list_unread) = match (sandbox_list(app, &client), bound) {
        (Ok(accounts), _) => {
            let acct = choose_crypto_account(mode, &accounts, order.account.as_deref())
                .map_err(Refusal::Rule)?;
            let idx = accounts
                .iter()
                .position(|a| a.account_id == acct.account_id)
                .unwrap_or(0);
            (acct, idx, None)
        }
        (Err(ListErr::Marked(w)), _) => return Err(Refusal::Rule(w)),
        (Err(ListErr::Unread(e)), Some(id)) => {
            let only = Account {
                account_id: id.to_string(),
                account_type: String::new(),
                account_class: None,
                number: None,
            };
            if mode == Mode::Paper && !sandbox_account_ok(&only) {
                return Err(Refusal::Rule(
                    "the account this Preview named is marked live or production; refused".into(),
                ));
            }
            (only, 0, Some(e))
        }
        (Err(ListErr::Unread(e)), None) => return Err(Refusal::Read(e)),
    };
    let aid = acct.account_id.clone();
    held.write(|h| {
        h.list_unread = list_unread;
        h.facts.push(match mode {
            Mode::Paper => format!("Sandbox crypto account {}", account_label(&acct, idx)),
            Mode::Live => format!(
                "LIVE crypto account {} (real money)",
                account_label(&acct, idx)
            ),
        });
        h.costs = look_shelf(app, mode, &aid).costs();
        h.chosen = Some(aid.clone());
    });
    // Switched off mid-check: the flow sees it and stops, no more reads. The crypto switch
    // stops buys only.
    let buy_off = order.side == BSide::Buy
        && !app.crypto_trading_on(CryptoTicket::Webull, mode == Mode::Live);
    if !app.webull_on(mode) || buy_off {
        return Ok(());
    }
    // A sale's Send places on the coin details its Preview checked, and a sale's Preview on
    // those last read for this coin in this mode; only one with neither reads them, in the
    // reads kept for sales. A buy always reads its own, leaving those.
    let sale = order.side == BSide::Sell;
    let key = client.key_tag();
    let kept = if sale && !held.coin_again() {
        (!held.check_spec())
            .then(|| app.webull.kept_coin(mode, &order.client_ref))
            .flatten()
            .or_else(|| {
                app.webull
                    .seen_coin(mode, key, &order.symbol, app.host.now())
            })
    } else {
        None
    };
    let want = kept.is_none();
    let symbols = [order.symbol.as_str()];
    // Open orders first, so a fill between the two reads shows in the positions.
    let (open, positions, coins) = paced(app, mode, || {
        let open = client.open_orders(&aid, 100)?;
        let positions = client.positions(&aid)?;
        let coins = match (want, sale) {
            (false, _) => vec![],
            (true, true) => client.crypto_coins(&symbols)?,
            (true, false) => client.crypto_coins_not_a_sale(&symbols)?,
        };
        Ok((open, positions, coins))
    })
    .map_err(Refusal::Read)?;
    if want {
        app.webull.saw_coins(mode, key, &coins, app.host.now());
    }
    let mut cached = kept.is_some();
    let Some(mut coin) = kept.or_else(|| coins.into_iter().find(|c| c.symbol == order.symbol))
    else {
        return Err(Refusal::Spec(format!(
            "{} is not a coin Webull lists",
            order.symbol
        )));
    };
    // Kept details that would refuse this sale are read once more, in the room kept for sales;
    // a read that fails leaves them as they were. A read of the holdings alone checks no terms,
    // so reads none.
    let again = cached && held.check_spec() && kept_refuses(order, held, &coin);
    if again && let Ok(read) = paced(app, mode, || client.crypto_coins(&symbols)) {
        app.webull.saw_coins(mode, key, &read, app.host.now());
        if let Some(c) = read.into_iter().find(|c| c.symbol == order.symbol) {
            coin = c;
            cached = false;
        }
    }
    // Read once more already: the sizing does not read them again.
    held.write(|h| h.coin_cached = cached && !again);
    spec(&coin)?;
    if held.check_spec() {
        app.webull
            .keep_coin(mode, &order.client_ref, &coin, app.host.now());
    }
    // Everything in the crypto account is a coin, whatever its row says.
    held.write(|h| {
        h.positions = positions
            .into_iter()
            .filter(|p| units(&p.quantity).is_some_and(|q| q > 0))
            .map(|p| crate::broker::Position {
                long: true,
                symbol: p.symbol,
                asset: Asset::Crypto,
                qty: p.quantity,
                ..Default::default()
            })
            .collect();
        h.open = open
            .iter()
            .map(|o| crate::broker::RemoteOrder {
                asset: Asset::Crypto,
                ..neutral_remote(o)
            })
            .collect();
        h.coin_step = Some(
            coin.lot_size
                .as_deref()
                .and_then(units)
                .filter(|s| *s > 0)
                .unwrap_or(10),
        );
    });
    held.keep_coin(coin);
    Ok(())
}

/// A refusal the coin's details decide (its status, steps, least and most), which a fresh read
/// of them may change; not one of the order's own numbers.
fn details_decide(r: &CryptoRefusal) -> bool {
    !matches!(
        r,
        CryptoRefusal::Number(_)
            | CryptoRefusal::Symbol
            | CryptoRefusal::ClientOrderId
            | CryptoRefusal::MarketNeedsPrice
    )
}

/// Kept coin details that would refuse this sale: a status that takes no sale, or, once it is
/// sized, terms the details decide.
fn kept_refuses(order: &crate::broker::Order, held: &crate::broker::Held, coin: &Coin) -> bool {
    use webull::shapes::CoinStatus;
    let sells = matches!(
        coin.status,
        CoinStatus::Tradable | CoinStatus::LiquidateOnly
    );
    !sells || (!held.sized_later() && coin_spec(order, coin).is_err_and(|e| details_decide(&e)))
}

/// Webull as a broker of the shared order flow, with its own order tables.
pub(crate) struct Adapter<P: OrderPort + 'static, M: Messenger + Clone + 'static> {
    app: App<P, M>,
    caller: Caller,
}

/// Who asks through an Adapter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Caller {
    /// Each order names its account itself, and states are kept and said in Webull's words.
    Ticket,
    /// A stop's sale: bound to the one account its row keeps, and told states in the shared
    /// flow's words, which its rules compare.
    Stops,
}

fn ticket<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Arc<Adapter<P, M>> {
    Arc::new(Adapter {
        app: app.clone(),
        caller: Caller::Ticket,
    })
}

/// The switch, asked again by a client that waits for its room just before each request: turned
/// off meanwhile, nothing goes.
fn still_on<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
) -> webull::Still {
    let app = app.clone();
    Arc::new(move || match app.webull_on(mode) {
        true => Ok(()),
        false => Err(trading_off(mode)),
    })
}

/// Hears from each answer to the stops whether Webull still takes the LIVE access. A 401 is no;
/// only an answer to what was asked is yes.
fn hears<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
) -> webull::Heard {
    let live = Some(mode).filter(|m| *m == Mode::Live);
    let name = live.and_then(|_| crate::webull_market::access_name(app));
    let app = app.clone();
    Arc::new(move |status| {
        let Some(name) = &name else { return };
        let mut denied = app.webull.denied.lock().expect("wpaper");
        match status {
            401 => *denied = Some((name.clone(), app.host.now())),
            200..=299 => *denied = None,
            _ => {}
        }
    })
}

/// When Webull last refused the LIVE access that is still the one in use.
pub(crate) fn access_denied<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Option<DateTime<Utc>> {
    let (name, at) = app.webull.denied.lock().expect("wpaper").clone()?;
    let now = crate::webull_market::access_name(app)?;
    (now == name).then_some(at)
}

/// The client of a stop's sale and of what it waits for: it waits its turn, ahead of the rest.
pub(crate) fn sale_client<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
) -> Result<webull::Client, String> {
    let client = app.webull_client(mode)?.heard_by(hears(app, mode));
    Ok(client.in_turn(still_on(app, mode)))
}

/// A client that waits for its room behind the rest, and leaves `keep` of its minute to them.
pub(crate) fn patient_client<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
    keep: usize,
) -> Result<webull::Client, String> {
    let client = app.webull_client(mode)?.heard_by(hears(app, mode));
    Ok(client.patient(keep, still_on(app, mode)))
}

/// The Adapter the stops' own sales go through (`crate::webull_exits`).
pub(crate) fn for_stops<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Arc<Adapter<P, M>> {
    Arc::new(Adapter {
        app: app.clone(),
        caller: Caller::Stops,
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> crate::broker::Broker
    for Adapter<P, M>
{
    fn id(&self) -> &'static str {
        FLOW.id
    }

    fn flow_state(&self) -> Option<&crate::broker::FlowState> {
        Some(self.app.webull.flow.as_ref())
    }

    fn caps(&self, _mode: BMode) -> Option<crate::broker::Caps> {
        Some(crate::broker::Caps {
            order_types: &["market", "limit"],
            sessions: &[Session::Regular, Session::Extended, Session::Overnight],
            quoted: true,
            shorts: false,
            futures: None,
            dollars: false,
            places: 5,
            crypto: true,
        })
    }

    fn held(&self, _mode: BMode, _account: Option<&str>) -> Result<crate::broker::Held, String> {
        Err("Webull's holdings are read by its own ticket look".into())
    }

    fn quote(
        &self,
        mode: BMode,
        instrument: &crate::broker::Instrument,
        side: BSide,
    ) -> crate::broker::QuoteFuture<'_> {
        let symbol = instrument.symbol.clone();
        if instrument.asset == crate::broker::Asset::Crypto {
            let mode = webull_mode(mode);
            return Box::pin(async move { coin_quote(&self.app, mode, &symbol, side).await });
        }
        let side = match side {
            BSide::Buy => Side::Buy,
            BSide::Sell => Side::Sell,
        };
        Box::pin(async move {
            let q = quote_for_symbol(&self.app, &symbol, side, true).await?;
            Some(crate::broker::Quote {
                price: q.price_text,
                ask: q.ask,
                bid: q.bid,
                last: q.last,
                age_s: q.age_s,
                src: q.src,
                at_ms: q.at_ms,
            })
        })
    }

    fn traded(&self, symbol: &str) -> crate::broker::TradedFuture<'_> {
        let symbol = symbol.to_string();
        Box::pin(async move {
            let app = &self.app;
            if !crate::symbol_ok(&symbol) || !schwab::market::signed_in(&app.root, Utc::now()) {
                return None;
            }
            let one = std::slice::from_ref(&symbol);
            let map = match app.rest_quotes(one, ORDER_QUOTE_REFRESH).await {
                Ok(m) => m,
                Err(_) => app.rest_quotes(one, ORDER_QUOTE_FOR).await.ok()?,
            };
            let v = map
                .get(&symbol)
                .filter(|v| v["realtime"].as_bool() == Some(true))?;
            Some(Traded::of(v, "quote_time", "trade_time"))
        })
    }

    fn session_quote(
        &self,
        symbol: &str,
        session: Session,
        now: DateTime<Utc>,
    ) -> crate::broker::SessionQuoteFuture<'_> {
        let sym = symbol.to_string();
        Box::pin(async move {
            let own = self.own_quote(&sym, session).await;
            let fresh = |q: &engine::sessions::QuoteSeen| {
                engine::sessions::quote_fresh(self.app.host.now(), q)
            };
            if own.as_ref().is_some_and(|(q, _)| fresh(q)) {
                return own;
            }
            // Webull gives a program no overnight prices without its own subscription.
            let al_q = if session == Session::Overnight {
                self.app.alpaca_night_traded(&sym, now).await
            } else {
                self.app.alpaca_session_traded(&sym).await
            };
            // The newer of the two, whatever its age.
            let made = |s: &Option<(engine::sessions::QuoteSeen, Traded)>| {
                let (q, t) = s.as_ref()?;
                t.newest().map(|(_, at)| at).or(q.last.and(q.at_ms))
            };
            if made(&al_q) > made(&own) {
                al_q
            } else {
                own.or(al_q)
            }
        })
    }

    fn quote_any(
        &self,
        mode: BMode,
        instrument: &crate::broker::Instrument,
        side: BSide,
    ) -> crate::broker::QuoteFuture<'_> {
        let symbol = instrument.symbol.clone();
        if instrument.asset == crate::broker::Asset::Crypto {
            let mode = webull_mode(mode);
            return Box::pin(async move { coin_quote(&self.app, mode, &symbol, side).await });
        }
        let side = match side {
            BSide::Buy => Side::Buy,
            BSide::Sell => Side::Sell,
        };
        Box::pin(async move {
            let app = &self.app;
            if !crate::symbol_ok(&symbol) || !schwab::market::signed_in(&app.root, Utc::now()) {
                return None;
            }
            let map = app
                .rest_quotes(std::slice::from_ref(&symbol), ORDER_QUOTE_FOR)
                .await
                .ok()?;
            let v = map
                .get(&symbol)
                .filter(|v| v["realtime"].as_bool() == Some(true))?;
            let (px, which) = pick_quote_side(v, side, true)?;
            let (price, _) = format_ref_price(px)?;
            let pos = |k: &str| v[k].as_f64().filter(|x| x.is_finite() && *x > 0.0);
            let now = app.host.now();
            Some(crate::broker::Quote {
                price,
                ask: pos("ask"),
                bid: pos("bid"),
                last: pos("last"),
                age_s: v["quote_time"]
                    .as_i64()
                    .map(|qt| crate::schwab_market::age_s(now, qt).max(0)),
                src: format!("Schwab's {which} quote for {symbol}"),
                at_ms: v["quote_time"].as_i64(),
            })
        })
    }

    fn check(
        &self,
        mode: BMode,
        order: &crate::broker::Order,
        held: &crate::broker::Held,
    ) -> Result<(), Refusal> {
        let (app, mode) = (&self.app, webull_mode(mode));
        if held.exit_sale() {
            return self.check_sale(mode, order, held);
        }
        if order.asset == crate::broker::Asset::Crypto {
            return check_crypto(app, mode, order, held);
        }
        if !held.sized_later() && (order.qty.is_none() || order.notional.is_some()) {
            return Err(Refusal::Rule("enter the quantity in shares".into()));
        }
        if live_market_closed(mode, order, app.host.now()) {
            return Err(Refusal::Rule(LIVE_MARKET_CLOSED.into()));
        }
        if !held.sized_later() {
            order_spec(order).map_err(|r| {
                Refusal::Spec(if r == SpecRefusal::FractionNeedsPrice {
                    format!(
                        "a fraction of a share needs a quote price of at least $5.00 for {} ({NO_FRESH_PRICE})",
                        order.symbol
                    )
                } else {
                    r.to_string()
                })
            })?;
        }
        if !held.can_read() {
            return Ok(());
        }
        let client = self
            .reader_of(mode, held, |_| false)
            .map_err(Refusal::Read)?;
        // A Send already names the account its Preview read: with the list unread it reads that
        // account alone, and only an order that reduces may go on it (the flow says which).
        let bound = order
            .account
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && !held.check_spec());
        // Only a list that did not come keeps the bound account alone; one that names any
        // account live or production refuses.
        let known = held.pressed().then(|| accounts_known(app, mode)).flatten();
        let listed = known.map_or_else(|| sandbox_list(app, &client), Ok);
        let (accounts, list_unread) = match (listed, bound) {
            (Ok(list), _) => (list, None),
            (Err(ListErr::Marked(e)), _) => return Err(Refusal::Rule(e)),
            (Err(ListErr::Unread(e)), Some(id)) => {
                let only = Account {
                    account_id: id.to_string(),
                    account_type: String::new(),
                    account_class: None,
                    number: None,
                };
                if mode == Mode::Paper && !sandbox_account_ok(&only) {
                    return Err(Refusal::Rule(
                        "the account this Preview named is marked live or production; refused"
                            .into(),
                    ));
                }
                (vec![only], Some(e))
            }
            (Err(ListErr::Unread(e)), None) => return Err(Refusal::Read(e)),
        };
        let acct =
            choose_account(mode, &accounts, order.account.as_deref()).map_err(Refusal::Rule)?;
        let aid = acct.account_id.clone();
        let idx = accounts
            .iter()
            .position(|a| a.account_id == aid)
            .unwrap_or(0);
        held.write(|h| {
            h.list_unread = list_unread;
            h.facts.push(match mode {
                Mode::Paper => format!("Sandbox account {}", account_label(&acct, idx)),
                Mode::Live => format!("LIVE account {} (real money)", account_label(&acct, idx)),
            });
            h.costs = look_shelf(app, mode, &aid).costs();
            h.chosen = Some(aid.clone());
        });
        if !app.webull_on(mode) {
            return Ok(()); // switched off mid-check: the flow sees it and stops, no more reads
        }
        let ((open, positions), read_at, of_now) = self.stocks_of(mode, &aid, order, held)?;
        // A symbol a coin could also have is asked of Webull's coin list, except the sale of a
        // stock already held there.
        let sells_held_stock = order.side == BSide::Sell
            && positions.iter().any(|p| {
                p.symbol == order.symbol
                    && !p.asset.is_crypto()
                    && units(&p.quantity).is_some_and(|q| q > 0)
            });
        if webull::spec::coin_or_stock(&order.symbol) && !sells_held_stock {
            let coins = paced(app, mode, || client.crypto_coins(&[order.symbol.as_str()]))
                .map_err(Refusal::Read)?;
            if coins.iter().any(|c| c.symbol == order.symbol) {
                return Err(Refusal::Rule(format!(
                    "Webull lists {} as a coin; a stock order never sends a coin.",
                    order.symbol
                )));
            }
        }
        // Webull's rows carry no instrument type: a negative row is not known to be a
        // stock short, so it is left out and no buy reads as a cover.
        // The guard goes by this read, not the page's last look: a look is dropped once an order
        // is taken, and an option can be listed under its stock's symbol.
        let now = app.host.now();
        let mut shelf = crate::broker::Shelf::default();
        let stocks = positions
            .iter()
            .filter(|p| p.asset == webull::shapes::Asset::Stock);
        shelf.read(read_at, stocks.filter_map(shelf_row));
        let mut stocks = shares_of(&positions, &open);
        if !of_now {
            // Never taken for how many are held now: an open stop is not cut down to an old read.
            stocks = crate::broker::StockRows {
                unsaid: [order.symbol.clone()].into(),
                ..Default::default()
            };
        }
        held.write(|h| {
            h.guard = shelf.guard(&order.symbol, now);
            h.costs.extend(shelf.costs());
            // Only with the rows it was read for: an account not read never shows none held.
            h.bound = Some(aid);
            h.stocks = Some(stocks);
            // An option can be listed under its stock's own symbol: it is not shares.
            h.positions = positions
                .into_iter()
                .filter(|p| p.asset == webull::shapes::Asset::Stock)
                .filter(|p| units(&p.quantity).is_some_and(|q| q > 0))
                .map(|p| crate::broker::Position {
                    long: true,
                    symbol: p.symbol,
                    qty: p.quantity,
                    ..Default::default()
                })
                .collect();
            h.open = open.iter().map(neutral_remote).collect();
        });
        Ok(())
    }

    fn account(
        &self,
        mode: BMode,
        order: &crate::broker::Order,
        held: &crate::broker::Held,
    ) -> Result<(), Refusal> {
        let (app, mode) = (&self.app, webull_mode(mode));
        if !app.webull_on(mode) {
            return Ok(()); // switched off mid-check: the flow sees it and stops, no more reads
        }
        let aid = order
            .account
            .clone()
            .ok_or_else(|| Refusal::Read("no Webull account was chosen".into()))?;
        let percent = held.sized_later();
        let kept = move |app: &Inner<P, M>, aid: &str| balance_kept(app, mode, aid, percent);
        let id = aid.clone();
        let came = move |app: &App<P, M>| kept(app, &id).is_some();
        let client = self.reader_of(mode, held, came).map_err(Refusal::Read)?;
        let crypto = order.asset == crate::broker::Asset::Crypto;
        let client = if crypto { client.coin_lane() } else { client };
        let b = loop {
            if held.may_use_kept()
                && let Some(r) = kept(app, &aid)
            {
                held.used_kept();
                break r.said;
            }
            let (at, worked) = (app.host.now(), app.webull.worked_seq(mode));
            let said = match paced(app, mode, || client.balance(&aid)) {
                Err(e) if e.contains(LOOK_CAME) => continue,
                said => said.map_err(Refusal::Read)?,
            };
            if !crypto {
                let said = said.clone();
                app.webull.keep_last(mode, &aid, |l| {
                    l.balance = Some(Read { at, worked, said });
                });
            }
            break said;
        };
        if !b.currency.eq_ignore_ascii_case("USD") {
            return Err(Refusal::Rule(format!(
                "Webull's balance is in {}, not USD.",
                b.currency
            )));
        }
        let (day_pnl, _) = day_of(app.store(), mode, &aid, &b, app.host.now());
        held.write(|h| {
            h.account = Some(crate::broker::Account {
                day_pnl,
                equity: b.net_liquidation,
                buying_power: b.buying_power.unwrap_or_default(),
                unsettled_cash: b.unsettled_cash.clone(),
                ..Default::default()
            })
        });
        Ok(())
    }

    fn place(
        &self,
        mode: BMode,
        account: Option<&str>,
        cleared: crate::broker::Cleared,
    ) -> crate::broker::Placed {
        use crate::broker::Placed as Out;
        let (app, mode, o) = (&self.app, webull_mode(mode), cleared.order());
        let client = match self.client(mode) {
            Ok(c) if o.asset == crate::broker::Asset::Crypto => c.coin_lane(),
            Ok(c) => c,
            Err(e) => return Out::NotSent(e),
        };
        // Kept with the checks, so an unclear answer is read back by the client that placed it.
        let client = match cleared.checked() {
            Some(h) => h.repin(client),
            None => Arc::new(client),
        };
        let aid = account.unwrap_or_default();
        let placed = if o.asset == crate::broker::Asset::Crypto {
            // Built from the coin details this Send's own checks read, with no read between.
            let Some(coin) = cleared.checked().and_then(|h| h.coin::<Coin>()) else {
                return Out::NotSent(
                    "This Send's checks kept no coin details: preview it again. Nothing was sent."
                        .into(),
                );
            };
            let spec = match coin_spec(o, &coin) {
                Ok(s) => s,
                Err(r) => return Out::NotSent(format!("{r}.")),
            };
            client.place_crypto(aid, &spec)
        } else {
            let spec = match order_spec(o) {
                Ok(s) => s,
                Err(r) => return Out::NotSent(format!("{r}.")),
            };
            // A stop's sale can wait here, so what must be true as it goes is asked after.
            let turn = match client.place_turn() {
                Ok(t) => t,
                Err(e) => return Out::NotSent(e),
            };
            let now = app.host.now();
            if live_market_closed(mode, o, now) {
                return Out::NotSent(format!("{LIVE_MARKET_CLOSED} Nothing was sent."));
            }
            if self.caller == Caller::Stops
                && let Some(w) = crate::broker::exit_session(o.session, now)
            {
                return Out::NotSent(format!("{w}. Nothing was sent."));
            }
            client.place_in(turn, aid, &spec)
        };
        // An order with no clear answer may be there: nothing read before it is of now.
        if matches!(placed, webull::calls::Placed::Unclear { .. }) {
            app.webull.worked(mode);
        }
        match placed {
            webull::calls::Placed::Accepted { order_id, .. } => {
                app.webull.looks(mode).lock().expect("wpaper").remove(aid);
                app.webull.worked(mode);
                Out::Accepted(crate::broker::RemoteOrder {
                    broker_ref: order_id.unwrap_or_default(),
                    client_ref: o.client_ref.clone(),
                    symbol: o.symbol.clone(),
                    asset: o.asset,
                    side: Some(o.side),
                    qty: o.qty.clone(),
                    state: GATEWAY_ACCEPTED.into(),
                    ..Default::default()
                })
            }
            // Neither says anything of the order: a stop's sale goes on trying.
            webull::calls::Placed::Refused { status, words }
                if self.caller == Caller::Stops && [401, 429].contains(&status) =>
            {
                Out::NotSent(format!(
                    "Webull answered {status}: {words}. Nothing was sent."
                ))
            }
            webull::calls::Placed::Refused { status, words } => Out::Refused { status, words },
            webull::calls::Placed::NotSent(w) => Out::NotSent(w),
            webull::calls::Placed::Unclear { why, .. } => Out::Unclear { why },
        }
    }

    fn place_room(&self, mode: BMode, order: &crate::broker::Order) -> Result<(), String> {
        if order.asset != crate::broker::Asset::Crypto {
            return Ok(());
        }
        self.app
            .webull_client(webull_mode(mode))?
            .coin_lane()
            .place_room()
    }

    fn find_placed(
        &self,
        mode: BMode,
        account: Option<&str>,
        client_ref: &str,
        checked: Option<&crate::broker::Held>,
    ) -> Found {
        let wm = webull_mode(mode);
        if self.caller == Caller::Stops && !self.app.webull_on(wm) {
            return Found::Unknown(trading_off(wm));
        }
        match checked
            .and_then(|h| h.pin::<webull::Client>())
            .filter(|c| c.mode() == wm)
        {
            Some(client) => match client.order(account.unwrap_or_default(), client_ref) {
                Ok(Some(o)) => Found::Order(self.remote(&o)),
                Ok(None) => Found::None,
                Err(e) => Found::Unknown(e),
            },
            None => crate::broker::Broker::find(self, mode, account, client_ref),
        }
    }

    fn look_is_old(&self, mode: BMode, account: Option<&str>) {
        let mut looks = self
            .app
            .webull
            .looks(webull_mode(mode))
            .lock()
            .expect("wpaper");
        looks.remove(account.unwrap_or_default());
    }

    fn read_again(
        &self,
        mode: BMode,
        sale: &crate::broker::Order,
        _checked: &crate::broker::Held,
    ) -> Found {
        let (app, wm) = (&self.app, webull_mode(mode));
        let client = match app.webull_client_reading(wm) {
            Ok(c) if sale.asset == crate::broker::Asset::Crypto => c.coin_lane(),
            Ok(c) => c,
            Err(e) => return Found::Unknown(e),
        };
        let aid = sale.account.as_deref().unwrap_or_default();
        match paced(app, wm, || client.order(aid, &sale.client_ref)) {
            Ok(Some(o)) => Found::Order(self.remote(&o)),
            Ok(None) => Found::None,
            Err(e) => Found::Unknown(e),
        }
    }

    fn find(&self, mode: BMode, account: Option<&str>, client_ref: &str) -> Found {
        let client = match self.app.webull_client_reading(webull_mode(mode)) {
            Ok(c) => c,
            Err(e) => return Found::Unknown(e),
        };
        match client.order(account.unwrap_or_default(), client_ref) {
            Ok(Some(o)) => Found::Order(self.remote(&o)),
            Ok(None) => Found::None,
            Err(e) => Found::Unknown(e),
        }
    }

    fn cancel(
        &self,
        mode: BMode,
        account: Option<&str>,
        _broker_ref: &str,
        client_ref: &str,
    ) -> CancelOutcome {
        let mode = webull_mode(mode);
        // A coin order's cancel, sent or unclear, is paced with the coin calls.
        let s = self.app.store();
        let coin = ["sent", "unclear"].into_iter().any(|status| {
            s.wpaper_with(book(mode), status)
                .unwrap_or_default()
                .iter()
                .any(|r| r.client_order_id == client_ref && r.asset == OrderAsset::Crypto)
        });
        self.cancel_as(mode, account, client_ref, coin)
    }

    /// Only for a stop's sale, in the lane of stocks.
    fn cancel_checked(
        &self,
        mode: BMode,
        _broker_ref: &str,
        client_ref: &str,
        checked: &crate::broker::Held,
    ) -> CancelOutcome {
        let mode = webull_mode(mode);
        let client = checked.pin::<webull::Client>();
        let client = client.filter(|c| c.mode() == mode && checked.exit_sale());
        let answer = match (client, stop_account(mode, checked.exit_account())) {
            _ if !self.app.webull_on(mode) => Cancel::NotSent(trading_off(mode)),
            (Some(c), Ok(aid)) => c.cancel(&aid, client_ref),
            (None, _) => Cancel::NotSent("the checks' client was not kept".into()),
            (_, Err(e)) => Cancel::NotSent(e),
        };
        CancelOutcome {
            asked: answer == Cancel::Asked,
            words: answer.to_string(),
        }
    }

    fn gone(&self, mode: BMode, _key: Option<&str>) -> Vec<String> {
        self.app.webull.gone(webull_mode(mode))
    }

    fn binds(&self) -> bool {
        self.caller == Caller::Stops
    }

    fn bound(&self, held: &crate::broker::Held) -> Option<String> {
        held.bound().filter(|_| self.caller == Caller::Stops)
    }

    /// The account is named by the stop's row, so nothing is asked: Webull refuses an account
    /// that these keys do not reach.
    fn identify(
        &self,
        mode: BMode,
        held: &crate::broker::Held,
    ) -> Result<(), crate::broker::Unnamed> {
        use crate::broker::Unnamed;
        let mode = webull_mode(mode);
        let aid = stop_account(mode, held.exit_account()).map_err(Unnamed::Unread)?;
        held.pinned(|| self.client(mode))
            .map_err(Unnamed::NoClient)?;
        held.write(|h| h.bound = Some(aid));
        Ok(())
    }

    fn takes_exits(&self) -> bool {
        true
    }

    fn press_room(&self, mode: BMode, times: usize) -> bool {
        let client = self.app.webull_client(webull_mode(mode));
        client.is_ok_and(|c| c.press_room(times))
    }

    fn press_waits(&self, mode: BMode, b: &PressBody, again: bool) -> bool {
        let (app, on) = (&self.app, webull_mode(mode));
        let aid = b.account_id.as_deref().unwrap_or_default().trim();
        if b.side == "buy" {
            // A percent is of the money left now; a count goes by what was last read (account).
            if b.percent.is_some()
                && balance_kept(app, on, aid, true).is_none()
                && !app.webull_client(on).is_ok_and(|c| c.balance_room())
            {
                return true;
            }
            // So does the stock's own part of a buy with no stop (stocks_of).
            if b.exit.is_none() {
                return false;
            }
        }
        let sym = b.symbol.trim().to_ascii_uppercase();
        let new = stocks_as_new(app, on, aid, &sym).is_some();
        let times = usize::from(!new) + usize::from(again);
        times > 0 && !self.press_room(mode, times)
    }

    fn exit_plan<'a>(
        &'a self,
        mode: BMode,
        order: &'a crate::broker::Order,
        asked: &'a Value,
        held: &'a crate::broker::Held,
    ) -> crate::broker::ExitPlanFuture<'a> {
        let book = book(webull_mode(mode)).into();
        Box::pin(async move {
            let stops = house(&self.app);
            crate::exits::exit_for_buy(&stops, book, order, asked, held).await
        })
    }

    fn exit_settle<'a>(
        &'a self,
        mode: BMode,
        order: &'a crate::broker::Order,
        held: &'a crate::broker::Held,
    ) -> crate::broker::ExitSettleFuture<'a> {
        let book = book(webull_mode(mode)).into();
        Box::pin(async move {
            let stops = house(&self.app);
            crate::exits::exit_settle_in(&stops, book, order, held).await
        })
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Adapter<P, M> {
    /// The client of a Preview's or a Send's reads. A press's go ahead of the looks, and wait no
    /// longer once a look `came` with what they would read.
    fn reader_of(
        &self,
        mode: Mode,
        held: &crate::broker::Held,
        came: impl Fn(&App<P, M>) -> bool + Send + Sync + 'static,
    ) -> Result<webull::Client, String> {
        let client = self.app.webull_client(mode)?;
        if !held.pressed() {
            return Ok(client);
        }
        let (app, on, kept) = (
            self.app.clone(),
            still_on(&self.app, mode),
            held.may_use_kept(),
        );
        Ok(client.pressed(Arc::new(move || {
            on()?;
            if kept && came(&app) {
                return Err(LOOK_CAME.into());
            }
            Ok(())
        })))
    }

    /// The working orders and positions a check goes by, when they were read, and whether they are
    /// of now. A press that buys with no stop needs them only to tell a buy from one that closes a
    /// short, so what was read a while ago serves it; any other press reads them, unless a look
    /// just did.
    fn stocks_of(
        &self,
        mode: Mode,
        aid: &str,
        order: &crate::broker::Order,
        held: &crate::broker::Held,
    ) -> Result<(Rows, DateTime<Utc>, bool), Refusal> {
        let app = &self.app;
        let (id, symbol) = (aid.to_string(), order.symbol.clone());
        let came = move |app: &App<P, M>| stocks_as_new(app, mode, &id, &symbol).is_some();
        let client = self.reader_of(mode, held, came).map_err(Refusal::Read)?;
        loop {
            if held.may_use_kept() {
                let new = stocks_as_new(app, mode, aid, &order.symbol).map(|r| (r, true));
                let kept = new.or_else(|| {
                    if order.side != BSide::Buy || held.press_has_exit() {
                        return None;
                    }
                    let (now, by) = (app.host.now(), (KEPT_FOR_SHARES, false));
                    let r = app
                        .webull
                        .kept_for_press(mode, aid, now, by, |l| l.stocks.as_ref())?;
                    Some((r, false))
                });
                if let Some((mut r, new)) = kept {
                    held.used_kept();
                    if !new {
                        // What worked a while ago may have ended since: no row is marked by it.
                        r.said.0.clear();
                    }
                    return Ok((r.said, r.at, new));
                }
            }
            let (at, worked) = (app.host.now(), app.webull.worked_seq(mode));
            // Open orders first, so a fill between the two reads shows in the positions.
            let rows = paced(app, mode, || {
                let open = client.open_orders(aid, 100)?;
                Ok((open, client.positions(aid)?))
            });
            let rows = match rows {
                Err(e) if e.contains(LOOK_CAME) => continue,
                rows => rows.map_err(Refusal::Read)?,
            };
            app.webull.keep_stocks(mode, aid, at, worked, &rows);
            return Ok((rows, app.host.now(), true));
        }
    }

    fn client(&self, mode: Mode) -> Result<webull::Client, String> {
        match self.caller {
            Caller::Ticket => self.app.webull_client(mode),
            Caller::Stops => sale_client(&self.app, mode),
        }
    }

    fn remote(&self, o: &Order) -> crate::broker::RemoteOrder {
        match self.caller {
            Caller::Ticket => neutral_remote(o),
            Caller::Stops => neutral_said(o),
        }
    }

    /// The reads of a stop's own sale, in the one account its row names and of shares alone.
    /// `order` is only a probe there: its session and size are not the sale's yet.
    fn check_sale(
        &self,
        mode: Mode,
        order: &crate::broker::Order,
        held: &crate::broker::Held,
    ) -> Result<(), Refusal> {
        let aid = stop_account(mode, held.exit_account()).map_err(Refusal::Read)?;
        // The switch is asked each time: turned off midway, nothing is read, never none held.
        let client = held.pinned(|| self.client(mode)).map_err(Refusal::Read)?;
        // Open orders first, so a fill between the two reads shows in the positions.
        let open = client.open_orders(&aid, 100).map_err(Refusal::Read)?;
        let positions = client.positions(&aid).map_err(Refusal::Read)?;
        let rows = shares_of(&positions, &open);
        let sym = &order.symbol;
        if rows.unsaid.contains(sym) && !rows.positions.iter().any(|p| p.symbol == *sym) {
            return Err(Refusal::Read(unsaid_words(sym)));
        }
        held.write(|h| (h.positions, h.open) = (rows.positions, rows.open));
        Ok(())
    }

    /// Webull's own quote for an order outside the regular session.
    fn own_quote(&self, symbol: &str, session: Session) -> crate::broker::SessionQuoteFuture<'_> {
        let sym = symbol.to_string();
        Box::pin(async move {
            self.app
                .webull_quotes_json(
                    std::slice::from_ref(&sym),
                    webull::market::Category::UsStock,
                )
                .await
                .ok()
                .and_then(|v| v.into_iter().next())
                .map(|v| {
                    let pos = |k: &str| v[k].as_f64().filter(|x| x.is_finite() && *x > 0.0);
                    let quote_ms = v["quote_time_ms"].as_i64();
                    let (last, bid, ask, trade_ms, by_quote) = match session {
                        Session::Overnight => {
                            if let Some(ovn) = pos("overnight_last") {
                                (
                                    Some(ovn),
                                    pos("overnight_bid").or_else(|| pos("bid")),
                                    pos("overnight_ask").or_else(|| pos("ask")),
                                    v["overnight_trade_ms"].as_i64(),
                                    true,
                                )
                            } else if let Some(ext) = pos("ext_last") {
                                (
                                    Some(ext),
                                    pos("bid"),
                                    pos("ask"),
                                    v["ext_trade_ms"].as_i64(),
                                    false,
                                )
                            } else {
                                (
                                    pos("last"),
                                    pos("bid"),
                                    pos("ask"),
                                    v["last_trade_ms"].as_i64(),
                                    false,
                                )
                            }
                        }
                        _ => {
                            if let Some(ext) = pos("ext_last") {
                                (
                                    Some(ext),
                                    pos("bid"),
                                    pos("ask"),
                                    v["ext_trade_ms"].as_i64(),
                                    true,
                                )
                            } else {
                                (
                                    pos("last"),
                                    pos("bid"),
                                    pos("ask"),
                                    v["last_trade_ms"].as_i64(),
                                    true,
                                )
                            }
                        }
                    };
                    let seen = engine::sessions::QuoteSeen {
                        last,
                        bid,
                        ask,
                        at_ms: trade_ms.max(quote_ms.filter(|_| by_quote)),
                        src: format!("Webull's quote for {sym}"),
                    };
                    // The one quote time says nothing of a bid and ask from another session.
                    let (bid, ask) = if session == Session::Overnight {
                        (pos("overnight_bid"), pos("overnight_ask"))
                    } else {
                        (bid, ask)
                    };
                    let traded = Traded {
                        last,
                        bid,
                        ask,
                        quote_ms: quote_ms.filter(|_| by_quote),
                        trade_ms,
                    };
                    (seen, traded)
                })
        })
    }

    /// A cancel in the lane of the order's own asset.
    fn cancel_as(
        &self,
        mode: Mode,
        account: Option<&str>,
        client_ref: &str,
        coin: bool,
    ) -> CancelOutcome {
        let client = match mode {
            Mode::Paper => self.app.webull_client(mode),
            Mode::Live => self.app.webull_client_any(mode, false),
        };
        let client = client.map(|c| if coin { c.coin_lane() } else { c });
        let answer = match client {
            Ok(c) => c.cancel(account.unwrap_or_default(), client_ref),
            Err(e) => Cancel::NotSent(e),
        };
        CancelOutcome {
            asked: answer == Cancel::Asked,
            words: answer.to_string(),
        }
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> crate::broker::HoldStore
    for Adapter<P, M>
{
    fn on(&self, mode: BMode) -> bool {
        self.app.webull_on(webull_mode(mode))
    }

    fn crypto_on(&self, mode: BMode) -> bool {
        self.app
            .crypto_trading_on(CryptoTicket::Webull, webull_mode(mode) == Mode::Live)
    }

    fn cap(&self) -> anyhow::Result<i64> {
        self.app.webull_live_cap()
    }

    fn hold(&self, mode: BMode, n: &crate::broker::NewOrder) -> anyhow::Result<Option<i64>> {
        let o = &n.order;
        let m = webull_mode(mode);
        let crypto = o.asset == crate::broker::Asset::Crypto;
        // A coin's spec was checked from Webull's coin list by this Preview's own read.
        let spec = if crypto {
            None
        } else {
            Some(order_spec(o).map_err(|r| anyhow::anyhow!("{r}"))?)
        };
        let (cid, symbol, qty, limit) = match &spec {
            Some(s) => (
                s.client_order_id(),
                s.symbol(),
                s.quantity(),
                s.limit_price(),
            ),
            None => (
                o.client_ref.as_str(),
                o.symbol.as_str(),
                o.qty.as_deref().unwrap_or_default(),
                o.limit_price.as_deref(),
            ),
        };
        let gate = |r| {
            self.app
                .crypto_on_row(CryptoTicket::Webull, m == Mode::Live, r)
        };
        self.app.store().wpaper_hold_asset_while(
            book(m),
            &NewWebullOrder {
                preview_ref: &n.preview_ref,
                client_order_id: cid,
                account_id: o.account.as_deref().unwrap_or_default(),
                symbol,
                side: o.side.word(),
                order_type: if o.limit { "limit" } else { "market" },
                qty,
                limit_price: limit,
                ref_price: o.ref_price.as_deref(),
                created_at: &n.created_at,
                expires_at: &n.expires_at,
                session: o.session.word(),
            },
            if crypto {
                OrderAsset::Crypto
            } else {
                OrderAsset::Stock
            },
            n.quote.as_ref().map(|(t, s)| (*t, s.as_str())),
            |r| self.app.wpaper_on_row(m, r),
            Some(&gate),
        )
    }

    fn quote_at(&self, mode: BMode, preview_ref: &str) -> anyhow::Result<Option<i64>> {
        self.app
            .store()
            .wpaper_quote_at(book(webull_mode(mode)), preview_ref)
    }

    fn status(
        &self,
        mode: BMode,
        preview_ref: &str,
    ) -> anyhow::Result<Option<(String, Option<String>)>> {
        self.app
            .store()
            .wpaper_status(book(webull_mode(mode)), preview_ref)
    }

    fn arm(
        &self,
        mode: BMode,
        preview_ref: &str,
        now: &str,
        until: &str,
    ) -> anyhow::Result<Option<bool>> {
        let m = webull_mode(mode);
        let gate = |r| {
            self.app
                .crypto_on_row(CryptoTicket::Webull, m == Mode::Live, r)
        };
        self.app.store().wpaper_arm_gated(
            book(m),
            preview_ref,
            now,
            until,
            |r| self.app.wpaper_on_row(m, r),
            Some(&gate),
        )
    }

    fn take(
        &self,
        mode: BMode,
        preview_ref: &str,
        now: &str,
        cost: Option<i128>,
        contracts: Option<crate::broker::Contracts>,
    ) -> anyhow::Result<crate::broker::Taken> {
        use crate::broker::Taken as Out;
        if contracts.is_some() {
            return Ok(Out::OverContracts("Webull takes no futures here".into()));
        }
        let m = webull_mode(mode);
        let genuine = |d: i64, at: &str, sig: &str| {
            engine::seal::row_signed(&self.app.root, &cap_text(d, at), sig)
        };
        let fits = |cap: i64| cost.is_none_or(|c| c <= i128::from(cap) * 1_000_000_000);
        // The live cap is read only for an order that opens or adds: an exit carries no cost.
        let limit = match m {
            Mode::Live if cost.is_some() => Some((
                &genuine as store::webull::CapCheck,
                &fits as &dyn Fn(i64) -> bool,
            )),
            _ => None,
        };
        let gate = |r| {
            self.app
                .crypto_on_row(CryptoTicket::Webull, m == Mode::Live, r)
        };
        let (st, bk) = (self.app.store(), book(m));
        let on_ok = |r| self.app.wpaper_on_row(m, r);
        // A stop is kept before its Preview is held, so one is never missed here.
        let taken = if st.wpaper_exits().exit_planned(preview_ref)? {
            let stops = house(&self.app);
            match st.wpaper_exit_take(
                bk,
                preview_ref,
                now,
                on_ok,
                limit,
                Some(&gate),
                |s| crate::exits::exits_on_row(&stops, s),
                &engine::exits::prices,
            )? {
                ExitStart::Plain(taken) => taken,
                ExitStart::Started(order, _) => Taken::Sending(order),
                ExitStart::Not(no) => return Ok(Out::ExitNot(crate::exits::exit_not_started(&no))),
            }
        } else {
            st.wpaper_take_within(bk, preview_ref, now, on_ok, limit, Some(&gate))?
        };
        Ok(match taken {
            Taken::Sending(r) => Out::Sending(Box::new(neutral_row(&r))),
            Taken::Off => Out::Off,
            Taken::Unknown => Out::Unknown,
            Taken::Expired => Out::Expired,
            Taken::Spent(s) => Out::Spent(s),
            Taken::NotArmed => Out::NotArmed,
            Taken::OverLimit(d) => Out::OverLimit(d),
            // Never here: this take is given no day's count.
            Taken::OverTrades(n, most) => {
                Out::OverTrades(crate::ticket_guard::max_trades_words(n, most))
            }
        })
    }

    fn spend(&self, mode: BMode, preview_ref: &str, words: &str, at: &str) -> anyhow::Result<bool> {
        self.app
            .store()
            .wpaper_spend(book(webull_mode(mode)), preview_ref, words, at)
    }

    fn end(&self, mode: BMode, preview_ref: &str, words: &str, at: &str) -> anyhow::Result<bool> {
        self.app
            .store()
            .wpaper_end(book(webull_mode(mode)), preview_ref, words, at)
    }

    fn keep(
        &self,
        mode: BMode,
        id: i64,
        a: &crate::broker::Answer,
        at: &str,
    ) -> anyhow::Result<()> {
        let bk = book(webull_mode(mode));
        self.app.store().wpaper_answer(
            bk,
            id,
            &WebullAnswer {
                status: &a.status,
                webull_id: a.broker_ref.as_deref().filter(|s| !s.is_empty()),
                state: a.state.as_deref().map(webull_state),
                filled_qty: a.filled_qty.as_deref().filter(|s| !s.is_empty()),
                filled_avg_price: a.filled_avg_price.as_deref(),
                answer: &a.words,
            },
            at,
        )?;
        crate::webull_exits::follow_order(&self.app, bk, id, at);
        Ok(())
    }

    fn read(
        &self,
        mode: BMode,
        id: i64,
        state: &str,
        filled_qty: &str,
        filled_avg_price: Option<&str>,
        at: &str,
    ) -> anyhow::Result<()> {
        let bk = book(webull_mode(mode));
        self.app.store().wpaper_read(
            bk,
            id,
            None,
            webull_state(state),
            filled_qty,
            filled_avg_price,
            at,
        )?;
        crate::webull_exits::follow_order(&self.app, bk, id, at);
        Ok(())
    }

    fn cancel_asked(&self, mode: BMode, id: i64, at: &str) -> anyhow::Result<()> {
        self.app
            .store()
            .wpaper_cancel_asked(book(webull_mode(mode)), id, at)
    }

    fn row(&self, mode: BMode, id: i64) -> anyhow::Result<Option<crate::broker::OrderRow>> {
        Ok(self
            .app
            .store()
            .wpaper_row(book(webull_mode(mode)), id)?
            .as_ref()
            .map(neutral_row))
    }

    fn with(&self, mode: BMode, status: &str) -> anyhow::Result<Vec<crate::broker::OrderRow>> {
        Ok(neutral_rows(
            self.app
                .store()
                .wpaper_with(book(webull_mode(mode)), status)?,
        ))
    }

    fn held(&self, mode: BMode, now: &str) -> anyhow::Result<Vec<crate::broker::OrderRow>> {
        Ok(neutral_rows(
            self.app.store().wpaper_held(book(webull_mode(mode)), now)?,
        ))
    }

    fn stopped(
        &self,
        mode: BMode,
        words: &str,
        at: &str,
    ) -> anyhow::Result<Vec<crate::broker::OrderRow>> {
        Ok(neutral_rows(self.app.store().wpaper_stopped_mid_send(
            book(webull_mode(mode)),
            words,
            at,
        )?))
    }

    fn note_listed(
        &self,
        mode: BMode,
        open: &[crate::broker::RemoteOrder],
        sent: &[crate::broker::OrderRow],
        at: &str,
    ) {
        let bk = book(webull_mode(mode));
        for r in sent.iter().filter(|r| r.unresolved()) {
            if let Some(o) = open.iter().find(|o| o.client_ref == r.order.client_ref) {
                let _ = self.app.store().wpaper_read(
                    bk,
                    r.id,
                    Some(o.broker_ref.as_str()).filter(|s| !s.is_empty()),
                    webull_state(&o.state),
                    &o.filled_qty,
                    o.filled_avg_price.as_deref(),
                    at,
                );
                crate::webull_exits::follow_order(&self.app, bk, r.id, at);
            }
        }
    }

    /// The account a row's order was made in.
    fn bound(&self, mode: BMode, preview_ref: &str) -> anyhow::Result<Option<String>> {
        let row = self
            .app
            .store()
            .wpaper_ref(book(webull_mode(mode)), preview_ref)?;
        Ok(row.map(|r| r.account_id))
    }

    fn exit_keep(
        &self,
        mode: BMode,
        preview_ref: &str,
        keep: &(dyn std::any::Any + Send + Sync),
        at: &str,
        expires_at: &str,
    ) -> anyhow::Result<()> {
        let (stops, book) = (house(&self.app), book(webull_mode(mode)).into());
        crate::exits::exit_keep_in(&stops, book, preview_ref, keep, at, expires_at)
    }

    fn checking(&self, mode: BMode, client_refs: &[&str]) -> String {
        let book = book(webull_mode(mode)).into();
        crate::exits::checking_in(&house(&self.app), book, client_refs)
    }

    fn exit_kept(&self, _mode: BMode, preview_ref: &str) -> anyhow::Result<bool> {
        crate::exits::exit_kept_in(&house(&self.app), preview_ref)
    }

    fn exit_by_hand(
        &self,
        mode: BMode,
        row: &crate::broker::OrderRow,
        checked: &crate::broker::Held,
        at: &str,
    ) -> anyhow::Result<()> {
        let (stops, book) = (house(&self.app), book(webull_mode(mode)).into());
        let account = row.order.account.as_deref().unwrap_or_default();
        crate::exits::exit_by_hand_in(&stops, book, account, row, checked, at)
    }

    fn exit_now(
        &self,
        mode: BMode,
        id: i64,
        at: &str,
    ) -> anyhow::Result<Option<crate::broker::ExitNow>> {
        let book = book(webull_mode(mode)).into();
        crate::exits::exit_now_in(&house(&self.app), book, id, at)
    }

    fn exit_fire(
        &self,
        mode: BMode,
        ask: &crate::broker::ExitAsk,
        at: &str,
    ) -> anyhow::Result<Result<crate::broker::ExitNow, String>> {
        let book = book(webull_mode(mode)).into();
        crate::exits::exit_fire_in(&house(&self.app), book, ask, at)
    }

    fn exit_sale(
        &self,
        mode: BMode,
        id: i64,
        version: i64,
        n: &crate::broker::NewOrder,
    ) -> anyhow::Result<Result<crate::broker::OrderRow, String>> {
        let book = book(webull_mode(mode));
        let row = crate::webull_exits::exit_sale_in(&self.app, book, id, version, n)?;
        Ok(row.map(|r| neutral_row(&r)))
    }
}

#[allow(clippy::too_many_arguments)]
fn keep_outcome<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    id: i64,
    status: &str,
    webull_id: Option<&str>,
    state: Option<&str>,
    o: Option<&Order>,
    words: &str,
) -> Result<(), ApiError> {
    let a = WebullAnswer {
        status,
        webull_id,
        state,
        filled_qty: o.map(|o| o.filled_quantity.as_str()),
        filled_avg_price: o.and_then(|o| o.filled_price.as_deref()),
        answer: words,
    };
    let at = stamp_now(app);
    app.store().wpaper_answer(book(mode), id, &a, &at)?;
    crate::webull_exits::follow_order(app, book(mode), id, &at);
    Ok(())
}

pub async fn recover<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    recover_stocks(app).await;
    recover_coins(app).await;
}

/// Marks what the last run left sending in both modes, then reads the unclear stock orders.
async fn recover_stocks<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    for mode in [Mode::Paper, Mode::Live] {
        let _ = app
            .store()
            .wpaper_stopped_mid_send(book(mode), STOPPED, &stamp_now(app));
    }
    tokio::join!(
        read_singles(app, Mode::Paper, &[], vec![]),
        read_singles(app, Mode::Live, &[], vec![]),
    );
}

async fn recover_coins<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    for mode in [Mode::Paper, Mode::Live] {
        coin_singles(app, mode, vec![]).await;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Single {
    Stuck,
    Unclear,
    Working,
}

async fn read_again_once<P, M, T>(
    app: &Inner<P, M>,
    mode: Mode,
    f: impl Fn() -> Result<T, String> + Send + Sync + 'static,
) -> Result<T, String>
where
    P: OrderPort + 'static,
    M: Messenger + Clone + 'static,
    T: Send + 'static,
{
    let f = Arc::new(f);
    let first = {
        let f = f.clone();
        off_task(move || f()).await
    };
    let Some(wait) = first.as_ref().err().and_then(|e| webull::paced_wait(e)) else {
        return first;
    };
    tokio::time::sleep(wait).await;
    if mode == Mode::Paper && !app.webull_on(mode) {
        return Err(trading_off(mode));
    }
    off_task(move || f()).await
}

/// A look's balance, as read_again_once reads it, except that a Balance of this account the money
/// reader or the page's open read is taken instead of asking, as money_fresh says. Paced, it
/// waits no longer than read_again_once does, and takes such a read of this account if one under
/// way lands meanwhile. A read taken comes with the time it was asked for and who asked.
async fn look_balance<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    client: &Arc<webull::Client>,
    account_id: &str,
) -> Result<(Balance, Option<(DateTime<Utc>, &'static str)>), String> {
    let mode = client.mode();
    let taken = |r: MoneyRead| Ok((r.balance, Some((r.at, r.by))));
    if let Some(r) = app.webull.money_fresh(mode, account_id, app.host.now()) {
        return taken(r);
    }
    let ask = || {
        let (c, aid) = (client.clone(), account_id.to_string());
        off_task(move || c.balance(&aid))
    };
    let first = ask().await;
    let Some(wait) = first.as_ref().err().and_then(|e| webull::paced_wait(e)) else {
        return first.map(|b| (b, None));
    };
    let paced_at = Instant::now();
    let reading = app.webull.money_reading[mode_index(mode)].clone();
    drop(tokio::time::timeout(wait, reading.lock_owned()).await);
    if let Some(r) = app.webull.money_fresh(mode, account_id, app.host.now()) {
        return taken(r);
    }
    tokio::time::sleep(wait.saturating_sub(paced_at.elapsed())).await;
    if mode == Mode::Paper && !app.webull_on(mode) {
        return Err(trading_off(mode));
    }
    ask().await.map(|b| (b, None))
}

fn keep_found<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    r: &WebullOrderRow,
    o: &Order,
    how: &str,
) {
    let state = o.status.word();
    let words = format!("{how}: at Webull, {state}.");
    let _ = keep_outcome(
        app,
        mode,
        r.id,
        "sent",
        o.order_id.as_deref(),
        Some(&state),
        Some(o),
        &words,
    );
}

fn keep_read<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    r: &WebullOrderRow,
    o: &Order,
    at: &str,
) {
    let state = o.status.word();
    if let Some(now) = o.limit_price.as_ref().filter(|p| units(p) > Some(0)) {
        let mut limits = app.webull.limits.lock().expect("wpaper");
        let limits = &mut limits[mode_index(mode)];
        if r.limit_price.as_deref().and_then(units) == units(now) {
            limits.remove(&r.id);
        } else if r.limit_price.is_some() {
            limits.insert(r.id, now.clone());
        }
    }
    let _ = app.store().wpaper_read(
        book(mode),
        r.id,
        o.order_id.as_deref(),
        &state,
        &o.filled_quantity,
        o.filled_price.as_deref(),
        at,
    );
    crate::webull_exits::follow_order(app, book(mode), r.id, at);
}

/// Whether an order whose answer was lost is still looked for: for a day, and one of an open
/// stop's until it is answered, since the stop waits for it.
fn still_read<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    r: &WebullOrderRow,
    now: DateTime<Utc>,
) -> bool {
    r.created_at >= store::stamp(now - UNCLEAR_FOR)
        || crate::webull_exits::stop_of(app, book(mode), r).is_ok_and(|s| s.is_some())
}

/// Stock rows looked up alone by their client_order_id. Coin rows are coin_singles'.
async fn read_singles<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    seen: &[(String, Vec<Order>)],
    working_rows: Vec<WebullOrderRow>,
) -> Option<String> {
    let bk = book(mode);
    let now = app.host.now();
    let mut rows: Vec<(Single, WebullOrderRow)> = vec![];
    let quiet = app.webull.flow.stocks_quiet(mode.into());
    if quiet {
        let before = store::stamp(now - SENDING_STUCK);
        rows.extend(
            app.store()
                .wpaper_with(bk, "sending")
                .unwrap_or_default()
                .into_iter()
                .filter(|r| r.sending_at.as_deref().is_some_and(|t| t < before.as_str()))
                .map(|r| (Single::Stuck, r)),
        );
    }
    rows.extend(
        app.store()
            .wpaper_with(bk, "unclear")
            .unwrap_or_default()
            .into_iter()
            .map(|r| (Single::Unclear, r)),
    );
    rows.retain(|(_, r)| r.asset != OrderAsset::Crypto && still_read(app, mode, r, now));
    let listed = |r: &WebullOrderRow| {
        seen.iter()
            .filter(|(aid, _)| *aid == r.account_id)
            .flat_map(|(_, list)| list.iter())
            .find(|o| o.client_order_id == r.client_order_id)
            .cloned()
    };
    let mut first: Vec<(Single, WebullOrderRow)> = vec![];
    let mut rest: Vec<(Single, WebullOrderRow)> = vec![];
    for (kind, r) in rows {
        if let Some(o) = listed(&r) {
            keep_found(
                app,
                mode,
                &r,
                &o,
                "Found in Webull's open orders by its client_order_id",
            );
        } else if kind == Single::Stuck {
            first.push((kind, r));
        } else {
            rest.push((kind, r));
        }
    }
    let at = store::stamp(now);
    // A working row missed on two looks is gone: asked for again only every GONE_AGAIN.
    let mut maybe: Vec<WebullOrderRow> = vec![];
    for r in working_rows {
        if rest.iter().any(|(_, x)| x.id == r.id) {
            continue;
        }
        match listed(&r) {
            Some(o) => {
                app.webull
                    .note_miss(mode, &r.account_id, &r.client_order_id, None);
                keep_read(app, mode, &r, &o, &at)
            }
            None => {
                let before = app
                    .webull
                    .missed_of(mode, &r.account_id, &r.client_order_id);
                if !before.is_some_and(|m| m.looks >= 2 && now - m.asked < GONE_AGAIN) {
                    rest.push((Single::Working, r));
                }
            }
        }
    }
    if first.is_empty() && rest.is_empty() {
        return None;
    }
    let client = match app.webull_client_reading(mode) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            maybe.extend(
                rest.into_iter()
                    .filter(|(k, _)| *k == Single::Working)
                    .map(|(_, r)| r),
            );
            hold_in_looks(app, mode, &maybe);
            return Some(e);
        }
    };
    if !rest.is_empty() {
        let start = app.webull.turn(mode) % rest.len();
        rest.rotate_left(start);
    }
    let mut problems: Vec<String> = vec![];
    let mut moved = 0;
    let all: Vec<(Single, WebullOrderRow)> = first.into_iter().chain(rest).collect();
    let (mut asked, mut paced) = (0, false);
    for (kind, r) in all {
        if asked >= SINGLE_READS || paced {
            if kind == Single::Working {
                maybe.push(r);
            }
            continue;
        }
        asked += 1;
        let c = client.clone();
        let aid = r.account_id.clone();
        let cid = r.client_order_id.clone();
        let found = read_again_once(app, mode, move || c.order(&aid, &cid)).await;
        if let Err(e) = &found
            && webull::is_paced(e)
        {
            problems.push(format!("order: {e}"));
            paced = true;
            if kind == Single::Working {
                maybe.push(r);
            }
            continue;
        }
        if kind != Single::Stuck {
            moved += 1;
        }
        match (kind, found) {
            (Single::Working, Ok(Some(o))) => {
                app.webull
                    .note_miss(mode, &r.account_id, &r.client_order_id, None);
                keep_read(app, mode, &r, &o, &at);
                if o.side == Side::Sell && !o.status.ended() {
                    let all = o.quantity.as_deref().and_then(units).unwrap_or(0);
                    let left = (all - units(&o.filled_quantity).unwrap_or(0)).max(0);
                    add_look_sell(app, mode, &r.account_id, &o.symbol, left);
                }
            }
            (Single::Working, Ok(None)) if just_sent(&r, now) => maybe.push(r),
            (Single::Working, Ok(None)) => {
                app.webull
                    .note_miss(mode, &r.account_id, &r.client_order_id, Some(now));
                if app
                    .webull
                    .missed_of(mode, &r.account_id, &r.client_order_id)
                    .is_some_and(|m| m.looks < 2)
                {
                    maybe.push(r);
                }
            }
            (Single::Working, Err(e)) => {
                let p = format!("order: {e}");
                if !problems.contains(&p) {
                    problems.push(p);
                }
                maybe.push(r);
            }
            (_, Ok(Some(o))) => keep_found(app, mode, &r, &o, "Read back by its client_order_id"),
            (Single::Stuck, found) => {
                let words = match found {
                    Err(e) => format!("{NOT_KEPT}; its read back failed: {e}. {NEVER_AGAIN}"),
                    Ok(_) => format!(
                        "{NOT_KEPT}; Webull does not show it by its client_order_id yet. {NEVER_AGAIN}"
                    ),
                };
                let _ = keep_outcome(app, mode, r.id, "unclear", None, None, None, &words);
            }
            (_, Err(e)) => {
                let p = format!("order: {e}");
                if !problems.contains(&p) {
                    problems.push(p);
                }
            }
            (_, Ok(None)) => {}
        }
    }
    hold_in_looks(app, mode, &maybe);
    app.webull.move_turn(mode, moved);
    (!problems.is_empty()).then(|| problems.join("; "))
}

/// This ticket's coin rows not known yet (left sending with no Send under way, unclear, or
/// working), any age, each looked up alone in the coin lane: those asked longest ago first, at
/// most SINGLE_READS. One try each, never a wait: a read this program's pace holds back ends the
/// run, is said, and is not counted as asked, so its row comes first next time.
async fn coin_singles<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    working_rows: Vec<WebullOrderRow>,
) -> Option<String> {
    let bk = book(mode);
    let now = app.host.now();
    let coin = |r: &WebullOrderRow| r.asset == OrderAsset::Crypto;
    let mut rows: Vec<(Single, WebullOrderRow)> = vec![];
    if app.webull.flow.coins_quiet(mode.into()) {
        let before = store::stamp(now - SENDING_STUCK);
        rows.extend(
            app.store()
                .wpaper_with(bk, "sending")
                .unwrap_or_default()
                .into_iter()
                .filter(coin)
                .filter(|r| r.sending_at.as_deref().is_some_and(|t| t < before.as_str()))
                .map(|r| (Single::Stuck, r)),
        );
    }
    rows.extend(
        app.store()
            .wpaper_with(bk, "unclear")
            .unwrap_or_default()
            .into_iter()
            .filter(coin)
            .map(|r| (Single::Unclear, r)),
    );
    for r in working_rows.into_iter().filter(coin) {
        if rows.iter().any(|(_, x)| x.id == r.id) {
            continue;
        }
        let before = app
            .webull
            .missed_of(mode, &r.account_id, &r.client_order_id);
        if !before.is_some_and(|m| m.looks >= 2 && now - m.asked < GONE_AGAIN) {
            rows.push((Single::Working, r));
        }
    }
    if rows.is_empty() {
        return None;
    }
    let client = match app.webull_client_reading(mode) {
        Ok(c) => Arc::new(c.coin_lane()),
        Err(e) => return Some(e),
    };
    let fair = &app.webull.flow.fair;
    fair.order(mode.into(), &mut rows, |(_, r)| &r.client_order_id);
    rows.sort_by_key(|(k, _)| *k != Single::Stuck);
    let at = store::stamp(now);
    let mut problems: Vec<String> = vec![];
    for (kind, r) in rows.into_iter().take(SINGLE_READS) {
        let c = client.clone();
        let aid = r.account_id.clone();
        let cid = r.client_order_id.clone();
        let found = off_task(move || c.order(&aid, &cid)).await;
        if let Err(e) = &found
            && webull::is_paced(e)
        {
            problems.push(format!(
                "not all read now ({e}); read again after the next view"
            ));
            break;
        }
        fair.asked(mode.into(), &r.client_order_id);
        match (kind, found) {
            (Single::Working, Ok(Some(o))) => {
                app.webull
                    .note_miss(mode, &r.account_id, &r.client_order_id, None);
                keep_read(app, mode, &r, &o, &at);
            }
            (Single::Working, Ok(None)) if just_sent(&r, now) => {}
            (Single::Working, Ok(None)) => {
                app.webull
                    .note_miss(mode, &r.account_id, &r.client_order_id, Some(now));
            }
            (_, Ok(Some(o))) => keep_found(app, mode, &r, &o, "Read back by its client_order_id"),
            (Single::Stuck, found) => {
                let words = match found {
                    Err(e) => format!("{NOT_KEPT}; its read back failed: {e}. {NEVER_AGAIN}"),
                    Ok(_) => format!(
                        "{NOT_KEPT}; Webull does not show it by its client_order_id yet. {NEVER_AGAIN}"
                    ),
                };
                let _ = keep_outcome(app, mode, r.id, "unclear", None, None, None, &words);
            }
            (_, Err(e)) => {
                let p = format!("order: {e}");
                if !problems.contains(&p) {
                    problems.push(p);
                }
            }
            (_, Ok(None)) => {}
        }
    }
    (!problems.is_empty()).then(|| problems.join("; "))
}

/// Webull may not show yet an order it has just taken, so its "no such order" is no miss of one sent
/// less than five minutes ago.
fn just_sent(r: &WebullOrderRow, now: DateTime<Utc>) -> bool {
    let after = store::stamp(now - chrono::Duration::minutes(5));
    r.sending_at.as_deref().is_some_and(|t| t > after.as_str())
}

/// Working sales that may still work (missed once, just sent, or not asked this time) hold their
/// unfilled shares in their account's view.
fn hold_in_looks<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    rows: &[WebullOrderRow],
) {
    for r in rows.iter().filter(|r| r.side == "sell") {
        let all = units(&r.qty).unwrap_or(0);
        let filled = r.filled_qty.as_deref().and_then(units).unwrap_or(0);
        add_look_sell(app, mode, &r.account_id, &r.symbol, (all - filled).max(0));
    }
}

fn add_look_sell<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    account_id: &str,
    symbol: &str,
    left: i128,
) {
    if let Some(l) = app
        .webull
        .looks(mode)
        .lock()
        .expect("wpaper")
        .get_mut(account_id)
    {
        l.shelf.add_sell(symbol, left);
    }
}

struct Looked {
    at: DateTime<Utc>,
    account_id: String,
    seen: Vec<Order>,
    misses: Vec<WebullOrderRow>,
}

/// A look into one stock account, its own stock rows looked up alone in it. Coin rows, of the
/// crypto account, are not read here (spawn_coin_reads).
async fn look<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    client: &Arc<webull::Client>,
    account_id: &str,
) {
    let mode = client.mode();
    if let Some(l) = look_only(app, client, account_id).await {
        let problem =
            read_singles(app, mode, &[(l.account_id, l.seen)], stock_rows(l.misses)).await;
        finish_look(app, mode, account_id, l.at, problem);
    }
}

fn stock_rows(rows: Vec<WebullOrderRow>) -> Vec<WebullOrderRow> {
    rows.into_iter()
        .filter(|r| r.asset != OrderAsset::Crypto)
        .collect()
}

/// A look whose own orders were still being looked up alone is whole only once they all were.
fn finish_look<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    account_id: &str,
    at: DateTime<Utc>,
    problem: Option<String>,
) {
    match problem {
        Some(p) => add_look_problem(app, mode, account_id, p),
        None => {
            if let Some(l) = app
                .webull
                .looks(mode)
                .lock()
                .expect("wpaper")
                .get_mut(account_id)
                && l.at == Some(at)
                && l.problem.is_none()
            {
                l.whole = true;
            }
        }
    }
}

fn add_look_problem<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    mode: Mode,
    account_id: &str,
    p: String,
) {
    if let Some(l) = app
        .webull
        .looks(mode)
        .lock()
        .expect("wpaper")
        .get_mut(account_id)
    {
        add_problem(l, p);
    }
}

async fn look_only<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    client: &Arc<webull::Client>,
    account_id: &str,
) -> Option<Looked> {
    let mode = client.mode();
    let _busy = app.webull.busy(mode);
    let bk = book(mode);
    let Ok(_one) = app.webull.looking(mode).try_lock() else {
        return None;
    };
    let now = app.host.now();
    {
        let looks = app.webull.looks(mode).lock().expect("wpaper");
        if let Some(l) = looks.get(account_id)
            && l.at.is_some_and(|t| now - t < LOOK_EVERY && now >= t)
        {
            return None;
        }
    }
    let worked = app.webull.worked_seq(mode);
    let b = look_balance(app, client, account_id).await;
    // Working orders before positions: a sale that fills between them is then counted twice,
    // never missed.
    let (rows_at, rows_worked) = (app.host.now(), app.webull.worked_seq(mode));
    let (c, aid) = (client.clone(), account_id.to_string());
    let o = read_again_once(app, mode, move || c.open_orders(&aid, 100)).await;
    let (c, aid) = (client.clone(), account_id.to_string());
    let p = read_again_once(app, mode, move || c.positions(&aid)).await;
    if let (Ok(o), Ok(p)) = (&o, &p) {
        let rows = (o.clone(), p.clone());
        app.webull
            .keep_stocks(mode, account_id, rows_at, rows_worked, &rows);
    }
    let mut l = Look {
        at: Some(now),
        ..Default::default()
    };
    let mut seen: Vec<Order> = vec![];
    let mut problems = vec![];
    match b {
        Ok((b, from_reader)) => {
            app.webull.keep_last(mode, account_id, |l| {
                l.balance = Some(Read {
                    at: from_reader.map_or(now, |(at, _)| at),
                    worked,
                    said: b.clone(),
                });
            });
            l.balance = Some(b);
            l.balance_at = from_reader.map(|(at, _)| at);
            l.balance_by = from_reader.map(|(_, by)| by);
        }
        Err(e) => problems.push(format!("balance: {e}")),
    }
    match p {
        Ok(p) => {
            if let Some(bad) = p.iter().find(|p| units(&p.quantity).is_none()) {
                problems.push(format!(
                    "position {}: quantity {:?} did not read",
                    bad.symbol, bad.quantity
                ));
            }
            l.shelf.read(now, p.iter().filter_map(shelf_row));
            let held = p.iter().filter(|p| units(&p.quantity) > Some(0));
            l.kinds = held.map(kind_word).collect();
        }
        Err(e) => problems.push(format!("positions: {e}")),
    }
    match o {
        Ok(o) if o.len() >= 100 => {
            problems.push("open orders: 100 or more, not all read".into());
            seen = o;
        }
        Ok(o) => {
            l.orders = Some(o.clone());
            seen = o;
        }
        Err(e) => problems.push(format!("orders: {e}")),
    }
    for o in seen
        .iter()
        .filter(|o| o.side == Side::Sell && !o.status.ended())
    {
        let Some(all) = o.quantity.as_deref().and_then(units) else {
            problems.push(format!(
                "working sale {}: no share count",
                o.client_order_id
            ));
            continue;
        };
        let left = (all - units(&o.filled_quantity).unwrap_or(0)).max(0);
        l.shelf.add_sell(&o.symbol, left);
    }
    let at = store::stamp(now);
    let rows = app.store().wpaper_with(bk, "sent").unwrap_or_default();
    let mut misses = vec![];
    for r in rows.into_iter().filter(working) {
        let listed = if r.account_id == account_id {
            seen.iter().find(|o| o.client_order_id == r.client_order_id)
        } else {
            None
        };
        match listed {
            Some(o) => keep_read(app, mode, &r, o, &at),
            None => misses.push(r),
        }
    }
    // Not whole until the orders looked up alone have answered (finish_look), unclear ones too.
    let unclear = app
        .store()
        .wpaper_with(bk, "unclear")
        .unwrap_or_default()
        .iter()
        .any(|r| still_read(app, mode, r, now));
    l.whole = problems.is_empty() && misses.is_empty() && !unclear;
    if !problems.is_empty() {
        l.problem = Some(problems.join("; "));
    }
    app.webull
        .looks(mode)
        .lock()
        .expect("wpaper")
        .insert(account_id.to_string(), l);
    Some(Looked {
        at: now,
        account_id: account_id.to_string(),
        seen,
        misses,
    })
}

/// The mode's working, unclear and stuck coin rows read alone in the coin lane (coin_singles),
/// after the view's answer and never in its way: one such read-back at a time, at most every
/// LOOK_EVERY and COIN_READS_WITHIN long. Coins enter no look, and no stock row is read here.
fn spawn_coin_reads<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
) {
    let i = mode_index(mode);
    let Ok(lane) = app.webull.coin_lanes[i].clone().try_lock_owned() else {
        return;
    };
    let now = app.host.now();
    {
        let mut at = app.webull.coins_followed.lock().expect("wpaper");
        if at[i].is_some_and(|t| now >= t && now - t < LOOK_EVERY) {
            return;
        }
        at[i] = Some(now);
    }
    let a = app.clone();
    tokio::spawn(async move {
        let _lane = lane;
        let read = tokio::time::timeout(COIN_READS_WITHIN, coin_reads(&a, mode));
        let problem = read.await.unwrap_or_else(|_| Some(NOT_IN_TIME.to_string()));
        a.webull.coin_problem.lock().expect("wpaper")[i] = problem;
    });
}

async fn coin_reads<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
) -> Option<String> {
    let bk = book(mode);
    let coin = |r: &WebullOrderRow| r.asset == OrderAsset::Crypto;
    let rows: Vec<WebullOrderRow> = app
        .store()
        .wpaper_with(bk, "sent")
        .unwrap_or_default()
        .into_iter()
        .filter(working)
        .filter(coin)
        .collect();
    // Of any age: a coin row holds its coins until it is known.
    let pending = ["unclear", "sending"].iter().any(|st| {
        app.store()
            .wpaper_with(bk, st)
            .unwrap_or_default()
            .iter()
            .any(coin)
    });
    if rows.is_empty() && !pending {
        return None;
    }
    coin_singles(app, mode, rows).await
}

/// LIVE with no stock account looked at: the accounts of its stock rows are looked into and
/// those rows looked up alone. Coin rows are read by spawn_coin_reads.
async fn follow_live<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Option<String> {
    let bk = book(Mode::Live);
    let s = app.store();
    let mut rows: Vec<WebullOrderRow> = s
        .wpaper_with(bk, "sent")
        .unwrap_or_default()
        .into_iter()
        .filter(working)
        .collect();
    for st in ["unclear", "sending"] {
        rows.extend(s.wpaper_with(bk, st).unwrap_or_default());
    }
    let mut accounts: Vec<String> = vec![];
    for r in stock_rows(rows) {
        if !accounts.contains(&r.account_id) {
            accounts.push(r.account_id);
        }
    }
    if accounts.is_empty() {
        return None;
    }
    let c = match app.webull_client_reading(Mode::Live) {
        Ok(c) => Arc::new(c),
        Err(e) => return Some(format!("{NOT_FOLLOWED}: {e}.")),
    };
    let mut seen: Vec<(String, Vec<Order>)> = vec![];
    let mut misses: Vec<WebullOrderRow> = vec![];
    let mut looked: Vec<(String, DateTime<Utc>)> = vec![];
    for a in &accounts {
        if let Some(l) = look_only(app, &c, a).await {
            looked.push((l.account_id.clone(), l.at));
            seen.push((l.account_id, l.seen));
            misses.extend(l.misses);
        }
    }
    if !seen.is_empty() {
        let problem = read_singles(app, Mode::Live, &seen, stock_rows(misses)).await;
        for (a, at) in looked {
            finish_look(app, Mode::Live, &a, at, problem.clone());
        }
    }
    let mut problems: Vec<String> = vec![];
    for a in accounts {
        let p = app
            .webull
            .looks(Mode::Live)
            .lock()
            .expect("wpaper")
            .get(&a)
            .and_then(|l| l.problem.clone());
        if let Some(p) = p.filter(|p| !problems.contains(p)) {
            problems.push(p);
        }
    }
    if problems.is_empty() {
        return None;
    }
    let token = match crate::webull_market::usable_token(app) {
        Ok(_) => String::new(),
        Err(e) => format!(" (Webull access: {e})"),
    };
    Some(format!(
        "{NOT_READ_NOW}: {}{token}. They are read again while the ticket is open.",
        problems.join("; ")
    ))
}

fn add_problem(l: &mut Look, more: String) {
    l.whole = false;
    l.problem = Some(match l.problem.take() {
        Some(p) if p != more => format!("{p}; {more}"),
        _ => more,
    });
}

/// `checking`: as in `row_json`; a sale with some is still asked for.
fn past_reading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    r: &WebullOrderRow,
    mode: Mode,
    now: DateTime<Utc>,
    checking: &str,
) -> bool {
    checking.is_empty()
        && mode == Mode::Live
        && r.asset != OrderAsset::Crypto
        && r.status == "unclear"
        && !still_read(app, mode, r, now)
}

/// `by`: what made it, for a sale a stop or target made (`crate::exits::exit_sale_by`).
/// `checking`: how far the check is of a sale never answered (`crate::exits::checking_in`).
fn row_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    r: &WebullOrderRow,
    mode: Mode,
    by: Option<(&'static str, &'static str)>,
    checking: &str,
) -> Value {
    let state = r
        .state
        .clone()
        .unwrap_or_else(|| GATEWAY_ACCEPTED.to_string());
    let shown = match r.status.as_str() {
        "sent" if r.cancel_asked_at.is_some() && !ended(&state) => "cancel asked".to_string(),
        "sent" => state,
        "unclear" if past_reading(app, r, mode, app.host.now(), checking) => {
            NO_LONGER_READ_STATE.to_string()
        }
        other => other.to_string(),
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
        "account_id": r.account_id,
        "words": words,
        "symbol": r.symbol,
        "side": r.side,
        "qty": r.qty,
        "order_type": r.order_type,
        "limit_price": r.limit_price,
        "status": r.status,
        "state": shown,
        "filled_qty": r.filled_qty,
        "filled_avg_price": r.filled_avg_price,
        "answer": r.answer,
        "working": working(r),
        "session": r.session,
        "created_at": r.created_at,
        "answered_at": r.answered_at,
        "read_at": r.read_at,
        "live": mode == Mode::Live,
        "src": format!("table {}, row {}", orders_table(mode.into()), r.id),
    });
    if let Some((kind, _)) = by {
        out["exit"] = json!(kind);
    }
    out
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ViewQuery {
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    asset: Option<String>,
}

pub async fn view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ViewQuery>,
) -> Answer {
    view_in(app, Mode::Paper, headers, q).await
}

pub async fn live_view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ViewQuery>,
) -> Answer {
    view_in(app, Mode::Live, headers, q).await
}

async fn view_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    mode: Mode,
    headers: HeaderMap,
    q: ViewQuery,
) -> Answer {
    let _busy = app.webull.busy(mode);
    app.require(&headers)?;
    let on = app.webull_on(mode);
    let mut accounts_json: Vec<Value> = vec![];
    let mut chosen: Option<(Account, usize)> = None;
    let mut l = Look::default();
    let mut picker = false;
    let mut looked = false;
    let crypto = q.asset.as_deref() == Some("crypto");
    // The coin form's account: the crypto account Webull lists, named, never looked into here.
    let mut coin_acct = json!({"account": Value::Null, "problem": Value::Null});

    if on {
        match app.webull_client(mode) {
            Ok(c) => {
                // The coin form lists accounts in the coin lane; it looks into no stock account.
                let client = Arc::new(if crypto { c.coin_lane() } else { c });
                let (a, c) = (app.clone(), client.clone());
                match off_task(move || sandbox_accounts(&a, &c)).await {
                    Ok(list) => {
                        if crypto {
                            coin_acct = match choose_crypto_account(mode, &list, None) {
                                Ok(acct) => {
                                    let idx = list
                                        .iter()
                                        .position(|a| a.account_id == acct.account_id)
                                        .unwrap_or(0);
                                    json!({"account": {
                                        "account_id": acct.account_id,
                                        "label": account_label(&acct, idx),
                                        "src": format!("Webull's {} account list (GET /trading/accounts/list), its crypto account", acct_words(mode)),
                                    }, "problem": Value::Null})
                                }
                                Err(e) => json!({"account": Value::Null, "problem": e}),
                            };
                        }
                        // The crypto account is never a stock account to pick.
                        let cash_n = list
                            .iter()
                            .filter(|a| !a.is_crypto())
                            .filter(|a| a.account_type.eq_ignore_ascii_case("CASH"))
                            .count();
                        picker = cash_n > 1;
                        accounts_json = list
                            .iter()
                            .enumerate()
                            .filter(|(_, a)| !a.is_crypto())
                            .map(|(i, a)| {
                                json!({
                                    "account_id": a.account_id,
                                    "account_type": a.account_type,
                                    "account_class": a.account_class,
                                    "number": a.number,
                                    "label": account_label(a, i),
                                })
                            })
                            .collect();
                        match choose_account(mode, &list, q.account_id.as_deref()) {
                            Ok(acct) => {
                                let idx = list
                                    .iter()
                                    .position(|a| a.account_id == acct.account_id)
                                    .unwrap_or(0);
                                // The coin form waits for no stock read: it shows the look
                                // last made.
                                if !crypto {
                                    look(&app, &client, &acct.account_id).await;
                                }
                                looked = true;
                                l = app
                                    .webull
                                    .looks(mode)
                                    .lock()
                                    .expect("wpaper")
                                    .get(&acct.account_id)
                                    .cloned()
                                    .unwrap_or_default();
                                chosen = Some((acct, idx));
                            }
                            Err(e) => l.problem = Some(e),
                        }
                    }
                    Err(e) => l.problem = Some(format!("accounts: {e}")),
                }
            }
            Err(e) => l.problem = Some(e),
        }
    }
    if mode == Mode::Live
        && !looked
        && !crypto
        && let Some(p) = follow_live(&app).await
    {
        add_problem(&mut l, p);
    }
    // Coin rows are read back after this answer, in the coin lane.
    if on || mode == Mode::Live {
        spawn_coin_reads(&app, mode);
    }
    if crypto {
        let p = app.webull.coin_problem.lock().expect("wpaper")[mode_index(mode)].clone();
        if let Some(p) = p {
            add_problem(&mut l, format!("coin orders: {p}"));
        }
    }

    let sym = q
        .symbol
        .as_deref()
        .map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty());
    let read = match (&sym, on) {
        (Some(s), true) if crypto => {
            coin_quote(&app, mode, s, BSide::Buy)
                .await
                .map(|c| QuoteRef {
                    price_text: c.price,
                    bid: c.bid,
                    ask: c.ask,
                    last: c.last,
                    age_s: c.age_s,
                    src: c.src,
                    at_ms: c.at_ms,
                })
        }
        (Some(s), true) => quote_for_symbol(&app, s, Side::Buy, false).await,
        _ => None,
    };
    let quote_age_s = read.as_ref().and_then(|qr| qr.age_s);
    let quote = match (&sym, read) {
        (Some(s), Some(qr)) => Some(json!({
            "symbol": s,
            "price": qr.price_text,
            "bid": qr.bid,
            "ask": qr.ask,
            "last": qr.last,
            "src": qr.src,
        })),
        _ => None,
    };

    // The coin form says when the coin lane's minute is used up, and when it frees.
    let coin_full = match (on && crypto, app.webull_client(mode)) {
        (true, Ok(c)) => c.coin_lane().coin_minute_full(),
        _ => None,
    };
    // The stops are read with the orders, so a sale and its stop's state are of one moment.
    let stops = house(&app);
    let (snap_us, rows) = crate::broker::snapshot(app.host.now(), || {
        let rows = app.webull_shown(book(mode))?;
        let by = |r: &WebullOrderRow| {
            let id = &r.client_order_id;
            let lost = (r.status == "unclear").then_some([id.as_str()]);
            let lost = lost.map(|id| crate::exits::checking_in(&stops, book(mode).into(), &id));
            let by = crate::exits::exit_sale_by(&stops, &r.preview_ref, id);
            (by, lost.unwrap_or_default())
        };
        let by: Vec<_> = rows.iter().map(by).collect();
        let exits = crate::exits::exit_rows_json(&stops, book(mode).into());
        anyhow::Ok((rows, by, exits))
    });
    let (rows, by, exits) = rows?;
    let orders = rows.iter().zip(by);
    let orders: Vec<_> = orders
        .map(|(r, (by, lost))| row_json(&app, r, mode, by, &lost))
        .collect();
    let w = acct_words(mode);
    let account = match (&chosen, &l.balance) {
        (Some((acct, idx)), Some(b)) => json!({
            "account_id": acct.account_id,
            "account_type": acct.account_type,
            "label": account_label(acct, *idx),
            "buying_power": b.buying_power.as_deref().and_then(units).map(|n| n as f64 / 1e9),
            "cash": b.cash.as_deref().and_then(units).map(|n| n as f64 / 1e9),
            "src": match (l.balance_at, l.balance_by) {
                (Some(at), Some(by)) => format!(
                    "Webull's {w} balance (GET /trading/assets/balances/get), as {by} read it at {}: taken under 30 seconds old for this view only; an opening order reads its own",
                    store::stamp(at)
                ),
                _ => format!("Webull's {w} balance (GET /trading/assets/balances/get), read at most every 10 seconds"),
            },
        }),
        (Some((acct, idx)), None) => json!({
            "account_id": acct.account_id,
            "account_type": acct.account_type,
            "label": account_label(acct, *idx),
            "buying_power": Value::Null,
            "cash": Value::Null,
            "src": format!("Webull's {w} account list (GET /trading/accounts/list)"),
        }),
        _ => Value::Null,
    };
    let mut positions = l.shelf.json(&format!("Webull's {w} positions less its working sells (GET /trading/assets/positions/list, /trading/orders/open-orders/list)"));
    // An option is listed under its stock's symbol: the page tells the two apart by this.
    for (row, kind) in positions.iter_mut().zip(&l.kinds) {
        row["asset"] = json!(kind);
    }
    let fresh = l.shelf.fresh(app.host.now());
    let risk_status = match &chosen {
        Some((acct, _)) => {
            let bp = l
                .balance
                .as_ref()
                .and_then(|b| b.buying_power.as_deref())
                .and_then(units)
                .map(|n| n as f64 / 1e9);
            let mut risk = risk_facts(&app, mode, &acct.account_id, bp).map_err(bad)?;
            if let Some(b) = &l.balance {
                let (day, value) = day_of(app.store(), mode, &acct.account_id, b, app.host.now());
                risk.set_day(day, value);
            }
            // As Alpaca's view: a market order's quote age shows, or "stale: unchecked".
            risk.market = true;
            risk.quote_age_s = quote_age_s;
            crate::ticket_guard::status(app.store(), &risk).map_err(bad)?
        }
        None => String::new(),
    };
    let mut out = json!({
        "on": on,
        "crypto_on": app.crypto_trading_on(CryptoTicket::Webull, mode == Mode::Live),
        "crypto_account": coin_acct["account"],
        "crypto_problem": coin_acct["problem"],
        "coin_minute_full_s": coin_full,
        "accounts": accounts_json,
        "picker": picker,
        "account": account,
        "positions": positions,
        "positions_fresh": fresh,
        "quote": quote,
        "risk_status": risk_status,
        "orders": orders,
        "read_at": l.at.map(store::stamp),
        "phase": crate::schwab_market::phase(app.host.now()),
        "whole": l.whole,
        "snap_us": snap_us,
        "boot": crate::broker::boot(),
        "problem": l.problem,
        "live": mode == Mode::Live,
        "cap": match mode {
            Mode::Paper => crate::broker::PAPER_NOTE_DOLLARS,
            Mode::Live => app.webull_live_cap().unwrap_or(store::webull::LIVE_CAP_DEFAULT),
        },
        "access": match mode {
            Mode::Paper => Value::Null,
            Mode::Live => crate::webull_market::access_json(&app),
        },
        "src": match mode {
            Mode::Paper => SRC_ROWS,
            Mode::Live => SRC_LIVE_ROWS,
        },
    });
    match exits {
        Ok(rows) => out["exits"] = json!(rows),
        // Left out, never an empty list: that would say there are none.
        Err(e) => eprintln!("Webull {w} stops did not read: {e:#}"),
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
    cancel_in(app, Mode::Paper, peer, headers, b).await
}

pub async fn live_cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<CancelBody>, JsonRejection>,
) -> Answer {
    cancel_in(app, Mode::Live, peer, headers, b).await
}

async fn cancel_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    mode: Mode,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<CancelBody>, JsonRejection>,
) -> Answer {
    let _busy = app.webull.busy(mode);
    session(&app, &headers)?;
    let b = body(b)?;
    match mode {
        Mode::Paper => app.webull_client(mode),
        Mode::Live => app.webull_client_any(mode, false),
    }
    .map_err(bad)?;
    let bk = book(mode);
    let row = app
        .store()
        .wpaper_row(bk, b.id)?
        .ok_or_else(|| bad("No such Webull order here."))?;
    let unclear = row.status == "unclear";
    if !cancelable(&row, mode) {
        return Err(bad(if unclear {
            UNKNOWN_YET
        } else {
            "It is not working at Webull now: nothing to cancel."
        }));
    }
    let (a, aid, cid, coin) = (
        ticket(&app),
        row.account_id.clone(),
        row.client_order_id.clone(),
        row.asset == OrderAsset::Crypto,
    );
    let answer = tokio::task::spawn_blocking(move || a.cancel_as(mode, Some(&aid), &cid, coin))
        .await
        .unwrap_or_else(|_| CancelOutcome {
            asked: false,
            words: Cancel::Unclear("the cancel did not finish".into()).to_string(),
        });
    if answer.asked {
        app.store()
            .wpaper_cancel_asked(bk, row.id, &stamp_now(&app))?;
    }
    app.webull
        .looks(mode)
        .lock()
        .expect("wpaper")
        .remove(&row.account_id);
    app.webull.worked(mode);
    let words = if unclear && !answer.asked {
        let id = [row.client_order_id.as_str()];
        let checking = crate::exits::checking_in(&house(&app), bk.into(), &id);
        let state = if past_reading(&app, &row, mode, app.host.now(), &checking) {
            NO_LONGER_READ
        } else {
            UNKNOWN_YET
        };
        format!("{}. {state}", answer.words)
    } else {
        answer.words
    };
    let said = format!("{}: {words}", row.client_order_id);
    let path = match mode {
        Mode::Paper => "/api/webull/cancel",
        Mode::Live => "/api/webull/live/cancel",
    };
    app.log(path, peer, &said);
    Ok(Json(json!({"ok": answer.asked, "words": words})))
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    crate::webull_market::sweep_leftovers(&app.root);
    let app = app.clone();
    tokio::spawn(async move {
        // Every sale left sending by the last run is marked first, and mostly read back. A Webull
        // that does not answer never keeps the stops from being watched.
        let _ = tokio::time::timeout(RECOVER_WITHIN, recover_stocks(&app)).await;
        crate::exits::start(&house(&app));
        recover_coins(&app).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_crypto_switch_signature_reads_as_a_stock_switch() {
        use store::crypto::CryptoTicket;
        for mode in [Mode::Paper, Mode::Live] {
            let stock = trading_text(mode, true, "screen", "t");
            for t in [CryptoTicket::Webull, CryptoTicket::Alpaca] {
                for live in [false, true] {
                    assert_ne!(
                        crate::crypto_switch::text(t, live, true, "screen", "t"),
                        stock
                    );
                }
            }
        }
    }

    fn order(cid: &str) -> Order {
        Order {
            client_order_id: cid.into(),
            order_id: None,
            symbol: "SPY".into(),
            side: Side::Buy,
            order_type: "LIMIT".into(),
            time_in_force: None,
            quantity: Some("2".into()),
            limit_price: Some("50".into()),
            filled_quantity: "0".into(),
            filled_price: None,
            status: webull::shapes::Status::Submitted,
            asset: webull::shapes::Asset::Stock,
        }
    }

    fn kept(
        id: i64,
        cid: &str,
        account: &str,
        status: &str,
        state: Option<&str>,
    ) -> WebullOrderRow {
        WebullOrderRow {
            id,
            preview_ref: format!("r{id}"),
            client_order_id: cid.into(),
            account_id: account.into(),
            symbol: "SPY".into(),
            side: "BUY".into(),
            order_type: "LIMIT".into(),
            qty: "2".into(),
            limit_price: Some("50".into()),
            ref_price: None,
            status: status.into(),
            webull_id: None,
            state: state.map(str::to_string),
            filled_qty: None,
            filled_avg_price: None,
            answer: None,
            created_at: String::new(),
            expires_at: String::new(),
            sending_at: None,
            answered_at: None,
            read_at: None,
            cancel_asked_at: None,
            session: "regular".into(),
            asset: OrderAsset::Stock,
        }
    }

    #[test]
    fn every_order_word_goes_to_the_shared_flow_and_back_and_a_new_one_is_left_as_said() {
        assert_eq!(STATES.map(|(said, _)| said), webull::shapes::STATUS_WORDS);
        for (said, _) in STATES {
            assert_eq!(webull_state(&neutral_state(said)), said);
            assert_eq!(webull_state(said), said);
        }
        assert_eq!(neutral_state("PENDING_REVIEW"), "PENDING_REVIEW");
        assert_eq!(webull_state("PENDING_REVIEW"), "PENDING_REVIEW");
    }

    #[test]
    fn only_a_stock_row_that_says_it_is_one_counts_as_shares() {
        use webull::shapes::Asset;
        let at = |symbol: &str, quantity: &str, asset, asset_said| webull::shapes::Position {
            symbol: symbol.into(),
            quantity: quantity.into(),
            cost_price: None,
            last_price: None,
            market_value: None,
            asset,
            asset_said,
        };
        let rows = [
            at("AMD", "10.5", Asset::Stock, true),
            at("OPT", "3", Asset::Other("OPTION".into()), true),
            at("KIND", "7", Asset::Stock, false),
            at("COUNT", "many", Asset::Stock, true),
            at("NONE", "0", Asset::Stock, false),
            at("SHORT", "-4", Asset::Stock, true),
        ];
        let got = shares_of(&rows, &[order("a")]);
        let held: Vec<_> = got
            .positions
            .iter()
            .map(|p| (&*p.symbol, &*p.qty))
            .collect();
        assert_eq!(held, [("AMD", "10.5")]);
        let unsaid: Vec<_> = got.unsaid.iter().map(String::as_str).collect();
        assert_eq!(unsaid, ["COUNT", "KIND"]);
        assert_eq!(got.open.len(), 1);
    }

    #[test]
    fn a_working_order_carries_only_its_own_accounts_cancelable_row_number() {
        let ids = |rows: &[WebullOrderRow], mode| -> Vec<Option<i64>> {
            works(
                &[order("a"), order("b"), order("elsewhere")],
                rows,
                mode,
                "ACC1",
            )
            .into_iter()
            .map(|w| w.id)
            .collect()
        };
        let rows = [
            kept(9, "b", "ACC1", "sent", Some("SUBMITTED")),
            kept(4, "a", "ACC1", "sent", None),
        ];
        assert_eq!(ids(&rows, Mode::Live), [Some(4), Some(9), None]);
        let rows = [
            kept(5, "a", "ACC2", "sent", None),
            kept(6, "b", "ACC1", "sent", Some("CANCELLED")),
        ];
        assert_eq!(ids(&rows, Mode::Live), [None, None, None]);
        let ours: Vec<bool> = works(&[order("a"), order("b")], &rows, Mode::Live, "ACC1")
            .iter()
            .map(|w| w.ours)
            .collect();
        assert_eq!(ours, [false, true], "an ended order is still this app's");
        let rows = [kept(7, "a", "ACC1", "unclear", None)];
        assert_eq!(ids(&rows, Mode::Live), [Some(7), None, None]);
        assert_eq!(ids(&rows, Mode::Paper), [None, None, None]);
    }

    fn acct(id: &str, ty: &str, class: &str) -> Account {
        Account {
            account_id: id.into(),
            account_type: ty.into(),
            account_class: Some(class.into()),
            number: None,
        }
    }

    #[test]
    fn a_stock_order_never_takes_the_crypto_account_and_without_cash_takes_the_first_stock_one() {
        let crypto = acct("A0", "CASH", "CRYPTO");
        let cash = acct("A1", "CASH", "INDIVIDUAL_CASH");
        let margin = acct("A2", "MARGIN", "INDIVIDUAL_MARGIN");
        for mode in [Mode::Paper, Mode::Live] {
            let list = [crypto.clone(), cash.clone(), margin.clone()];
            assert_eq!(choose_account(mode, &list, None).unwrap(), cash);
            assert!(
                choose_account(mode, &list, Some("A0"))
                    .unwrap_err()
                    .contains("crypto account")
            );
            assert_eq!(choose_account(mode, &list, Some("A2")).unwrap(), margin);
            assert!(
                choose_account(mode, std::slice::from_ref(&crypto), None)
                    .unwrap_err()
                    .contains("only the crypto account")
            );
            let no_cash = [crypto.clone(), margin.clone()];
            assert_eq!(choose_account(mode, &no_cash, None).unwrap(), margin);
            assert_eq!(
                choose_account(mode, std::slice::from_ref(&margin), None).unwrap(),
                margin
            );
            assert_eq!(choose_account(mode, &no_cash, Some("A2")).unwrap(), margin);
            assert!(
                choose_account(mode, &no_cash, Some("A0"))
                    .unwrap_err()
                    .contains("crypto account")
            );
            let cash_crypto = [crypto.clone(), cash.clone()];
            assert_eq!(choose_account(mode, &cash_crypto, None).unwrap(), cash);
        }
    }

    #[test]
    fn a_lowering_that_lost_a_race_says_the_limit_is_lower_now() {
        let w = lower_refused(400, 300);
        assert!(
            w.contains("not set to $400") && w.contains("it is $300 now"),
            "{w}"
        );
        assert!(!w.contains("1 or more"), "{w}");
    }

    #[test]
    fn a_schwab_quote_needs_its_own_recent_time_for_an_order_check() {
        let now = Utc::now();
        let ms = now.timestamp_millis();
        assert!(schwab_fresh(&json!({"quote_time": ms - 5_000}), now));
        assert!(!schwab_fresh(&json!({"quote_time": ms - 16_000}), now));
        assert!(!schwab_fresh(&json!({"last": 500.0}), now));
        let v = json!({"bid": 0, "last": 0, "close": 500.0});
        assert_eq!(pick_quote_side(&v, Side::Buy, true), None);
        assert_eq!(
            pick_quote_side(&v, Side::Buy, false),
            Some((500.0, "close"))
        );
    }

    #[test]
    fn an_untimed_ibkr_snapshot_never_passes_an_order_check() {
        let now = Utc::now();
        let ms = now.timestamp_millis();
        let stale_high = json!({"data_type": "live", "ask": 50.0, "bid": 49.0, "last": 49.5});
        let old_low = json!({"data_type": "live", "ask": 1.0, "bid": 0.9, "last": 1.0});
        assert_eq!(order_check_price(Some(&stale_high), Side::Buy, now), None);
        assert_eq!(order_check_price(Some(&old_low), Side::Buy, now), None);
        let old_schwab = json!({"quote_time": ms - 60_000, "ask": 2.0});
        assert_eq!(order_check_price(Some(&old_schwab), Side::Buy, now), None);
        let good = json!({"quote_time": ms - 3_000, "ask": 2.0, "realtime": true});
        assert_eq!(
            order_check_price(Some(&good), Side::Buy, now),
            Some((2.0, "ask"))
        );
        let delayed = json!({"quote_time": ms - 3_000, "ask": 2.0, "realtime": false});
        assert_eq!(order_check_price(Some(&delayed), Side::Buy, now), None);
    }

    #[test]
    fn decimal_text_and_reference_prices_read_without_float_drift() {
        assert_eq!(units("5000"), Some(5_000_000_000_000));
        assert_eq!(units("5000.01"), Some(5_000_010_000_000));
        assert_eq!(units_text(2_500_000_000), "2.5");
        assert_eq!(dollars_words("198001.5"), "$198,001.50");
        assert_eq!(format_ref_price(600.0).unwrap().0, "600");
        assert_eq!(format_ref_price(185.12346).unwrap().0, "185.1235");
        assert!(format_ref_price(0.0).is_none());
        assert!(format_ref_price(-1.0).is_none());
    }
}
