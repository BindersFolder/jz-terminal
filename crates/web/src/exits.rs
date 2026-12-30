//! The stops and targets this server watches: where their prices come from, the looks at them, what
//! follows a hit, and their routes, the same for each broker. What only one broker knows comes from
//! its `House`. An order leaves only through `broker::sell_for_exit`.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use alerts::Messenger;
use anyhow::Context as _;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use engine::calendar::{
    Phase, close_time, is_trading_day, next_trading_day, ny, ny_time, session_phase,
};
use engine::exits::{Feed, Looks, Quote, Reading, SaleOrder, Wait};
use engine::{OrderPort, exits};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use store::exits::{
    Book, ExitAsk as KeepAsk, ExitLeg, ExitListed, ExitMoved, ExitNo, ExitOrderState, ExitOtherAsk,
    ExitPlan, ExitPrices, ExitRow, ExitSale, ExitSide, ExitStatus, ExitSwitch, Exits, units,
    units_text,
};
use tokio::task::JoinHandle;

use crate::broker::{
    Answer as Kept, Asset, Broker, ExitAsk, ExitDid, ExitNow, ExitPlanned, ExitPrice, ExitSold,
    Flow, FlowState, Held, HoldStore, Mode, Order, OrderRow, Position, RemoteOrder, Side, bad,
    before_key, unanswered, unfilled,
};
use crate::{Answer, ApiError, App, BY, Inner};

/// One look at the prices, while a row is open and a session is on.
const EVERY: Duration = Duration::from_secs(3);
/// How long one price source is waited for, and the account before the prices are looked at.
const WITHIN: Duration = Duration::from_millis(2500);
/// Seconds between reads of the account: its orders and positions; while a buy or sale works;
/// and of an order whose answer was not clear.
const ACCOUNT_EVERY: i64 = 60;
const ORDERS_EVERY: i64 = 5;
const UNCLEAR_EVERY: i64 = 10;
/// An answer still unclear after this many seconds needs its owner.
const UNCLEAR_FOR: i64 = 120;
/// How long a sale is left to fill, then how long once it has not sold for `SLOW_AFTER`.
const FILL_FOR: i64 = 10;
const SLOW_AFTER: i64 = 120;
const SLOW_EVERY: i64 = 30;
/// Two refusals of a target further apart than this are not two in a row.
const REFUSED_WITHIN: i64 = 120;
/// How long a try waits after one that a cancel not yet over, or an unread account, held up.
const HELD_UP_FOR: i64 = 5;
/// Trouble that lasts this long is told.
const TELL_AFTER: i64 = 60;
/// A target's sale is told again only after this long (a builder default).
const TARGET_TOLD_EVERY: i64 = 600;
/// Told that a part of a share is left which a target cannot sell.
const TARGET_PART: &str = "target part";
/// A fill this new may not be in the positions yet.
const NEW_FILL: i64 = 30;
/// Two reads that show fewer shares than are covered are this far apart.
const FEWER_AFTER: i64 = 3;
/// A SELL of the owner's still unanswered after this many seconds is read with the whole account
/// only: it can stay so all day.
const UNCLEAR_LONG: i64 = 600;
/// How long the broker says that it has no such order before one is let go, on its own day and
/// after it, and how often it is asked.
const GONE_FOR: i64 = 300;
const GONE_AGAIN: i64 = 60;
const GONE_RETRY: i64 = 30;
/// An account read older than this is read again before a stop sells.
const ACCOUNT_FRESH: i64 = 10;

/// The marks a run leaves for the next: when it last looked, and for a row, the version last told
/// as needing its owner, and the shares and average cost its account held at the last read.
fn looked_key<H: House>(app: &H) -> String {
    format!("{}_exits_looked", app.flow().id)
}
fn told_key<H: House>(app: &H, id: i64) -> String {
    format!("{}_exits_told.{id}", app.flow().id)
}
fn held_key<H: House>(app: &H, id: i64) -> String {
    format!("{}_exits_held.{id}", app.flow().id)
}

/// The row's words after Stop selling, while a sale of it may still be at the broker.
fn stopped_words<H: House>(app: &H) -> String {
    format!(
        "You stopped the sale. A sale already at {} is being cancelled.",
        app.flow().name
    )
}

const SOLD_BY_HAND: &str = "You sold the shares it covered, so its stop is off.";
const SOLD_ELSEWHERE: &str = "Your account holds none of it now, so its stop is off.";
const WATCHES: &str = "Your server watches this. If the server is off, nothing sells.";

const PEER: std::net::SocketAddr =
    std::net::SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0);

/// What one broker gives the shared stops. It is a type of its own, never the app itself, so that
/// one broker's rows cannot be asked for by another's code.
pub trait House:
    Deref<Target = Inner<<Self as House>::P, <Self as House>::M>> + Clone + Send + Sync + 'static
{
    type P: OrderPort + 'static;
    type M: Messenger + Clone + 'static;

    /// Its names. The `id` also starts its marks, its log lines and its routes.
    fn flow(&self) -> &'static Flow;
    /// The turns its own Sends take.
    fn turns(&self) -> Arc<FlowState>;
    fn broker(&self) -> Arc<dyn Broker>;
    fn holds(&self) -> Arc<dyn HoldStore>;
    /// What this run knows of its rows: two brokers' rows can have the same id.
    fn exits(&self) -> &ExitState;
    /// Its rows in the store.
    fn stops(&self) -> Exits<'_>;
    /// An order row of its ticket by its client ref, and all of a mode in one status.
    fn order_row(&self, book: Book, client_ref: &str) -> anyhow::Result<Option<SentRow>>;
    fn order_rows(&self, book: Book, status: &str) -> anyhow::Result<Vec<SentRow>>;
    /// Keeps an unclear order as one that never got there. False: it is not unclear any more.
    fn never_sent(&self, book: Book, id: i64, words: &str, at: &str) -> anyhow::Result<bool>;
    /// The account a row's key stands for, where one set of keys reaches several. None: the keys
    /// alone say which it is.
    fn account(&self, book: Book, key: &str) -> Option<String>;
    /// That account by name, for what its owner is told.
    fn account_name(&self, _at: &Place) -> Option<String> {
        None
    }
    /// Reads an account. Err: why it cannot be asked now.
    fn reader(&self, at: &Place, purpose: Purpose) -> Result<Box<dyn Reader>, String>;
    /// What a proof for turning its stops for real money on is asked for. Err: why they cannot be.
    fn live_proof(&self) -> Result<&'static str, String>;
    /// What a plan cannot do here for the part of a share in `size` (billionths; None: not known).
    fn part_words(&self, plan: &ExitPlan, _at: &ExitPrices, size: Option<i128>) -> Vec<String> {
        part_words(plan, size)
    }
    /// The least a part of a share must be worth to be sold, in billionths of a dollar, where the
    /// broker takes one only alone and in the regular session. None: it goes with the rest.
    fn part_from(&self) -> Option<i128> {
        None
    }
    /// Whether a working order is followed by reading it alone, not with the open orders, where a
    /// broker's reads are few a minute.
    fn follows_alone(&self) -> bool {
        false
    }
    /// Why nothing can be asked of the broker now, where that is known without asking it.
    fn shut(&self, _book: Book) -> Option<String> {
        None
    }
    /// The access to it that ends within a day: a name for that end, and words for the owner.
    fn ends_soon(&self, _book: Book) -> Option<(String, String)> {
        None
    }
    /// Whether a refusal says that the broker takes no overnight order for the stock at all.
    fn not_overnight(&self, _said: &str) -> bool {
        false
    }
    /// Whether a look waits for the reads of all its accounts together no longer than for one,
    /// where one login reaches several. A read not done in time goes on by itself.
    fn waits_once(&self) -> bool {
        false
    }
}

/// The account a row's shares are in, as it is read.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    pub book: Book,
    pub account: Option<String>,
}

fn place_of<H: House>(app: &H, book: Book, key: &str) -> Place {
    Place {
        book,
        account: app.account(book, key),
    }
}

/// What an account is read for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// The watcher's looks, in the room that Sends and their checks leave.
    Look,
    /// A sale waits for it: in the room kept for Sends.
    Sale,
    /// A stop its owner puts on: only with the ticket's trading switch on.
    Start,
}

/// One account, read when asked. Every call waits for its answer, so none is made on the looks'
/// own task. Not read is an Err, never an empty list.
pub trait Reader: Send {
    /// The key of the account that answers, as the rows keep it.
    fn key(&self) -> Result<String, NoKey>;
    fn open(&self) -> Result<Vec<RemoteOrder>, String>;
    /// The positions that are shares of a stock, and no other.
    fn shares(&self) -> Result<Vec<Position>, String>;
    /// One order by its client ref. None: the broker says it has none.
    fn order(&self, client_ref: &str) -> Result<Option<RemoteOrder>, String>;
}

/// Why it is not known which account answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoKey {
    Unread(String),
    /// The answer named none.
    NoAccount,
    /// This server's own salt for the key did not read.
    NoSalt,
}

/// An order row of the ticket, with what only its stop asks of it.
#[derive(Debug, Clone)]
pub struct SentRow {
    pub row: OrderRow,
    /// When its Send took it.
    pub sending_at: Option<String>,
    /// The key of the account it was made in, where one was kept.
    pub account_key: Option<String>,
}

impl Deref for SentRow {
    type Target = OrderRow;
    fn deref(&self) -> &OrderRow {
        &self.row
    }
}

/// Where a price is read, each asked on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// Alpaca, every exchange.
    Sip,
    /// Alpaca's overnight feed: its quotes only, since its trades are 15 minutes late.
    Overnight,
    Schwab,
    Webull,
    /// Alpaca, one exchange.
    Iex,
}

const DAY: [Source; 4] = [Source::Sip, Source::Schwab, Source::Webull, Source::Iex];
const NIGHT: [Source; 4] = [
    Source::Sip,
    Source::Overnight,
    Source::Webull,
    Source::Schwab,
];

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Sip => "Alpaca (all exchanges)",
            Source::Overnight => "Alpaca (overnight)",
            Source::Schwab => "Schwab",
            Source::Webull => "Webull",
            Source::Iex => "Alpaca (one exchange)",
        }
    }

    /// Whether it can be asked about a name. Alpaca refuses a whole read for one it does not take.
    fn takes(self, sym: &str) -> bool {
        matches!(self, Source::Schwab | Source::Webull) || crate::vendors::alpaca_symbol_ok(sym)
    }

    /// One symbol's row as this source sends it. Each price goes with its own time or is left
    /// out: the later of two times would make an old bid look new.
    fn quote(self, phase: Phase, v: &Value) -> Quote {
        let n = |k: &str| v[k].as_f64();
        let t = |k: &str| v[k].as_i64();
        match self {
            Source::Sip | Source::Overnight | Source::Iex => {
                let (q, l) = (&v["latestQuote"], &v["latestTrade"]);
                Quote {
                    feed: match self {
                        Source::Iex => Feed::One,
                        Source::Overnight => Feed::Night,
                        _ => Feed::All,
                    },
                    bid: q["bp"].as_f64(),
                    ask: q["ap"].as_f64(),
                    quote_ms: ms(&q["t"]),
                    trade: l["p"].as_f64(),
                    trade_ms: ms(&l["t"]),
                }
            }
            Source::Schwab => {
                let live = v["realtime"] == json!(true);
                Quote {
                    feed: Feed::All,
                    bid: n("bid"),
                    ask: n("ask"),
                    quote_ms: t("quote_time").filter(|_| live),
                    trade: n("last"),
                    trade_ms: t("trade_time").filter(|_| live),
                }
            }
            Source::Webull => {
                let (trade, at) = match phase {
                    Phase::Regular => ("last", "last_trade_ms"),
                    Phase::Pre | Phase::Post => ("ext_last", "ext_trade_ms"),
                    _ => ("overnight_last", "overnight_trade_ms"),
                };
                // Its overnight bid has no time of its own, and its other bid is the day's.
                let day = matches!(phase, Phase::Pre | Phase::Regular | Phase::Post);
                Quote {
                    feed: Feed::All,
                    bid: n("bid").filter(|_| day),
                    ask: n("ask").filter(|_| day),
                    quote_ms: t("quote_time_ms").filter(|_| day),
                    trade: n(trade),
                    trade_ms: t(at),
                }
            }
        }
    }

    /// Its newest price of any age: a bid with an ask not far from it, or a trade. After hours a
    /// lone bid can be far from where the stock trades.
    fn last(self, v: &Value) -> Option<(f64, i64, &'static str)> {
        let phases: &[Phase] = match self {
            Source::Webull => &[Phase::Regular, Phase::Pre, Phase::Night],
            _ => &[Phase::Regular],
        };
        let good = |p: Option<f64>| p.filter(|p| p.is_finite() && *p > 0.0);
        let mut all = vec![];
        for p in phases {
            let q = self.quote(*p, v);
            let bid = good(q.bid)
                .zip(good(q.ask))
                .filter(|(b, a)| a >= b && (a - b) / a <= 0.1)
                .map(|(b, _)| b);
            all.extend(bid.zip(q.quote_ms).map(|(b, t)| (b, t, "the last bid")));
            if q.feed != Feed::Night {
                let trade = good(q.trade).zip(q.trade_ms);
                all.extend(trade.map(|(b, t)| (b, t, "the last trade")));
            }
        }
        all.into_iter().max_by_key(|(_, t, _)| *t)
    }
}

fn ms(v: &Value) -> Option<i64> {
    let t = DateTime::parse_from_rfc3339(v.as_str()?).ok()?;
    Some(t.timestamp_millis())
}

/// What a source answers for these symbols, by symbol, as it sent it.
pub type ExitQuotes =
    Arc<dyn Fn(Source, &[String]) -> Result<HashMap<String, Value>, String> + Send + Sync>;

/// One stock's price for its stop.
#[derive(Debug, Clone, Default)]
pub(crate) struct Priced {
    pub reading: Option<Reading>,
    pub src: &'static str,
    /// The quote the reading is from.
    now: Option<Quote>,
    /// With no reading: the newest quote found, too old or too thin to count.
    old: Option<Quote>,
}

/// The last price known, of any age, for a line moved while the market is closed.
#[derive(Debug, Clone, PartialEq)]
pub struct LastPrice {
    pub price: String,
    pub at: DateTime<Utc>,
    pub src: &'static str,
    /// "the last bid" or "the last trade".
    pub kind: &'static str,
}

impl LastPrice {
    /// "the last trade, 9.70 at Dec 23 7:59 pm".
    pub fn words(&self) -> String {
        format!("{}, {} at {}", self.kind, self.price, day_time(self.at))
    }
}

fn price_text(p: f64) -> String {
    let t = units_text((p * 1e9).round() as i128);
    match t.split_once('.') {
        None => format!("{t}.00"),
        Some((_, f)) if f.len() == 1 => format!("{t}0"),
        _ => t,
    }
}

pub(crate) fn day_time(t: DateTime<Utc>) -> String {
    let (d, h) = ny(t);
    format!("{} {}", d.format("%b %-d"), h.format("%-I:%M %P"))
}

fn clock(t: DateTime<Utc>) -> String {
    ny(t).1.format("%-I:%M %P").to_string()
}

/// When trading opens again, from a time it is closed: "Sun 8:00 pm", or "4:00 am" the same day.
pub fn opens_words(now: DateTime<Utc>) -> String {
    next_words(now, |p| p != Phase::Closed).unwrap_or_else(|| "when trading opens".into())
}

/// When a session that will do begins next.
fn next_words(now: DateTime<Utc>, will_do: impl Fn(Phase) -> bool) -> Option<String> {
    // Every session starts on a half hour; the longest closed time is a few days.
    let half = 30 * 60;
    let mut t = now.timestamp() - now.timestamp().rem_euclid(half);
    for _ in 0..(10 * 48) {
        t += half;
        let at = DateTime::<Utc>::from_timestamp(t, 0)?;
        if will_do(session_phase(at)) {
            let (d, h) = ny(at);
            let day = if d == ny(now).0 { "" } else { "%a " };
            return Some(format!("{}{}", d.format(day), h.format("%-I:%M %P")));
        }
    }
    None
}

fn mode_of(book: Book) -> Mode {
    match book {
        Book::Paper => Mode::Paper,
        Book::Live => Mode::Live,
    }
}

const BOOKS: [Book; 2] = [Book::Paper, Book::Live];

fn book_name<H: House>(app: &H, book: Book) -> &'static str {
    app.flow().mode_name(mode_of(book))
}

/// The same, with which of its accounts, where one login reaches several.
fn place_name<H: House>(app: &H, at: &Place) -> String {
    let book = book_name(app, at.book);
    app.account_name(at)
        .map_or_else(|| book.into(), |a| format!("{book} {a}"))
}

fn stamp(t: DateTime<Utc>) -> String {
    store::stamp(t)
}

fn time(t: &str) -> Option<DateTime<Utc>> {
    let t = DateTime::parse_from_rfc3339(t).ok()?;
    Some(t.with_timezone(&Utc))
}

fn num(t: &str) -> i128 {
    units(t).unwrap_or(0)
}

pub(crate) fn shares(t: &str) -> String {
    let s = if num(t) == store::exits::ONE {
        "share"
    } else {
        "shares"
    };
    format!("{t} {s}")
}

/// The open paper stops by name, each with what its account is called, for the question before
/// the paper keys are taken away: from then on none of them can sell.
pub(crate) fn left_without_keys(
    rows: anyhow::Result<Vec<ExitRow>>,
    account: impl Fn(&ExitRow) -> Option<String>,
) -> Option<String> {
    let Ok(rows) = rows else {
        return Some("Its stops could not be read: look at the ticket first.".into());
    };
    let name = |r: &ExitRow| {
        let covers = match units(&r.qty) {
            Some(0) => "its buy not filled yet".into(),
            _ => shares(&r.qty),
        };
        let account = account(r).map_or(String::new(), |a| format!(", {a}"));
        format!("{}, {covers}{account}", r.symbol)
    };
    let names: Vec<String> = rows.iter().map(name).collect();
    let (these, stay) = match names.len() {
        0 => return None,
        1 => ("This stop".to_string(), "It stays, and goes on by itself"),
        n => (
            format!("These {n} stops"),
            "They stay, and go on by themselves",
        ),
    };
    Some(format!(
        "{these} cannot sell from then on: {}. {stay} once the keys are set again.",
        names.join("; ")
    ))
}

fn unsettled(row: &ExitRow) -> Option<&ExitSale> {
    row.sales
        .iter()
        .find(|s| s.state != ExitOrderState::Settled)
}

fn buying(row: &ExitRow) -> bool {
    row.buys.iter().any(|b| b.state != ExitOrderState::Settled)
}

/// Whether a sell of its owner's own may still take shares off it.
fn selling_by_hand(row: &ExitRow) -> bool {
    let mut others = row.others.iter();
    others.any(|o| o.state != ExitOrderState::Settled)
}

/// Every share it covered is gone, and no order of its own can change that.
fn emptied(row: &ExitRow) -> bool {
    num(&row.qty) == 0 && !buying(row) && unsettled(row).is_none()
}

fn sells_stock(o: &SentRow) -> bool {
    o.order.side == Side::Sell && o.order.asset != Asset::Crypto
}

/// The key of the account an order was made in; empty when none was kept.
fn key_of(o: &SentRow) -> &str {
    let k = o.account_key.as_deref().unwrap_or_default();
    k.strip_prefix(crate::broker::EXIT_KEY).unwrap_or(k)
}

/// These unanswered SELLs by name, and "holds" or "hold".
fn lost_names(lost: &[SentRow]) -> Option<(String, &'static str)> {
    let one = |o: &SentRow| (size_words(o), o.created_at.clone());
    unanswered(&lost.iter().map(one).collect::<Vec<_>>())
}

/// Its shares, or its dollars.
fn size_words(o: &SentRow) -> String {
    let dollars = o.order.notional.as_deref();
    let dollars = dollars.map(crate::broker::dollars_words);
    o.order.qty.clone().or(dollars).unwrap_or_default()
}

/// What SELLs that were never answered leave of the `covers` shares a stop would sell, of `held`:
/// whether that is nothing, and words. None: they leave them all.
fn lost_words(lost: &[SentRow], covers: i128, held: i128) -> Option<(bool, String)> {
    let (names, hold) = lost_names(lost)?;
    let size = |o: &SentRow| o.order.qty.as_deref().map_or(held, num);
    let can = held - lost.iter().map(size).sum::<i128>();
    let names = capital(&names);
    match can.max(0) {
        0 => Some((
            true,
            format!("{names} {hold} these shares: this stop cannot sell them."),
        )),
        n if n < covers => Some((
            false,
            format!(
                "{names} {hold} some of these shares: this stop can sell only {}.",
                units_text(n)
            ),
        )),
        _ => None,
    }
}

/// `lost_words` for a stop as it is now, with how far the check of those SELLs is.
fn lost_now<H: House>(
    app: &H,
    book: Book,
    lost: &[SentRow],
    covers: i128,
    held: i128,
) -> Option<(bool, String)> {
    let (none, w) = lost_words(lost, covers, held)?;
    let checking = checking(app, book, lost, "this stop can sell them all");
    Some((none, w + &checking))
}

const NO_ANSWER: &str = "The last check got no answer, so it is asked again.";
const OTHER_KEYS: &str = "The keys in use now are for another account, so it cannot be checked.";

/// How far the check is of whether these unanswered SELLs got to the broker, and from when on
/// `then` if they did not. Empty for one that kept no account to ask in.
fn checking<H: House>(app: &H, book: Book, lost: &[SentRow], then: &str) -> String {
    if lost.is_empty() || lost.iter().any(|o| key_of(o).is_empty()) {
        return String::new();
    }
    let sizes: Vec<String> = lost.iter().map(size_words).collect();
    let (sales, they) = match sizes.as_slice() {
        [one] => (format!("your sale of {one}"), "it"),
        all => (format!("your sales of {}", all.join(" and ")), "they"),
    };
    if let Some(w) = app.shut(book) {
        return format!(" It cannot be checked now whether {sales} arrived. {w}.");
    }
    let now = app.host.now();
    let k = app.exits().known();
    let gone = lost.iter().map(|o| (o, k.gone.get(&(book, o.id))));
    let said = gone.clone().find_map(|(_, g)| g?.but.clone());
    let free = |(o, g): (&SentRow, Option<&Gone>)| {
        let over = |t| sent_at(o).is_some_and(|s| day_over(s, t));
        let since = g?.since.filter(|t| over(*t) == over(now))?;
        Some(since + gone_for(over(now)))
    };
    // The latest of them; none while one of them is not known.
    let free: Option<Vec<_>> = gone.map(free).collect();
    let when = free.and_then(|all| all.into_iter().max()).map(|t| {
        // To the full minute after it.
        let t = t + chrono::Duration::seconds((-t.timestamp()).rem_euclid(60));
        let at = format!("at {}", clock(t));
        let at = if now < t { at.as_str() } else { "in a moment" };
        format!("If {they} did not, {then} {at}.")
    });
    let more = said.or(when).map_or(String::new(), |w| format!(" {w}"));
    format!(
        " Checking with {} whether {sales} arrived.{more}",
        app.flow().name
    )
}

/// `broker::HoldStore::checking`.
pub(crate) fn checking_in<H: House>(app: &H, book: Book, client_refs: &[&str]) -> String {
    let rows = client_refs
        .iter()
        .filter_map(|r| app.order_row(book, r).ok()?);
    let rows: Vec<_> = rows
        .filter(|o| o.status == "unclear" && sells_stock(o))
        .collect();
    checking(app, book, &rows, "you can sell again")
}

/// Whether an order for the day sent then can no longer work: its day is over, after hours and
/// all. One sent near or after the close may have been for the next day.
fn day_over(sent: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let near = chrono::Duration::minutes(5);
    let day = ny(sent).0;
    let mut day = Some(day).filter(|d| {
        let close = d.and_time(close_time(*d));
        let at = ny_time(*d, 0, 0) + (close - d.and_time(chrono::NaiveTime::MIN));
        is_trading_day(*d) && sent + near < at
    });
    day = day.or_else(|| next_trading_day(ny(sent).0));
    day.is_some_and(|d| now >= ny_time(d, 20, 0) + near)
}

/// How a row is watched now, as the screen says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Seen {
    Yes,
    Closed,
    #[default]
    NotChecked,
    Halted,
}

impl Seen {
    fn word(self) -> &'static str {
        match self {
            Seen::Yes => "yes",
            Seen::Closed => "closed",
            Seen::NotChecked => "not_checked",
            Seen::Halted => "halted",
        }
    }
}

/// What this run knows of one row past what the store keeps.
#[derive(Debug, Clone, Default)]
struct Live {
    seen: Seen,
    watch_words: String,
    checked_at: Option<DateTime<Utc>>,
    kept_at: Option<DateTime<Utc>>,
    bid: Option<String>,
    src: Option<&'static str>,
    /// Words of now, over the store's.
    words: Option<String>,
    /// The price has not counted since then.
    dark: Option<DateTime<Utc>>,
    /// Which of its prices was hit, when, and with which words.
    hit: Option<(DateTime<Utc>, ExitSide, String)>,
    /// This run has begun to sell the row at this version.
    began: Option<i64>,
    next_try: Option<DateTime<Utc>>,
    /// Nothing may go by the row's own floor or size, which was told as such.
    held_back: bool,
    /// What its owner was told in this episode.
    told: HashSet<&'static str>,
    /// The start of the halt last told: a list can show one as halted again after it traded.
    halt_told: String,
    /// When a target's sale was last told: one that keeps touching its price tries often.
    target_told: Option<DateTime<Utc>>,
    /// Its sales up to its owner's Resume: their refusals no longer count.
    forgiven: usize,
    /// What its owner was told their own sells took off it, and when.
    by_hand: Option<(i128, DateTime<Utc>)>,
    /// The shares its account held at the last read.
    held: Option<i128>,
    /// Put back on by its owner, and no read of its account has looked for a split since: none
    /// does while a row is off.
    unseen: bool,
}

/// One account as last read.
#[derive(Debug, Clone, Default)]
struct Account {
    key: Option<String>,
    at: Option<DateTime<Utc>>,
    tried: Option<DateTime<Utc>>,
    /// Read again no later than this, before its minute is up.
    soon: Option<DateTime<Utc>>,
    orders_at: Option<DateTime<Utc>>,
    unclear_at: Option<DateTime<Utc>>,
    /// Since when it has not answered.
    out: Option<(DateTime<Utc>, String)>,
    told: bool,
    /// Orders read alone so far: where more are due than one read has time for, the next goes on
    /// from here.
    alone: usize,
}

/// Fewer shares than a row covers, seen once: the cover before that read, the shares held.
type Fewer = (String, i128, DateTime<Utc>);

/// What the halt list says of a stock.
enum Halt {
    No,
    /// Halted, in words, and since when.
    Now(String, String),
    /// Halted by a list too old to say anything of now, and when that list was made.
    OldList(Option<DateTime<Utc>>),
}

#[derive(Default)]
struct Known {
    rows: HashMap<i64, Live>,
    accounts: HashMap<Place, Account>,
    fewer: HashMap<i64, Fewer>,
    /// The shares a row covered, and since when that many.
    covered: HashMap<i64, (String, DateTime<Utc>)>,
    /// The rows with a sale or a cancel under way.
    busy: HashSet<i64>,
    /// The accounts with a read under way.
    reading: HashSet<Place>,
    /// Since when nothing can be asked of the broker.
    shut: HashMap<Book, DateTime<Utc>>,
    /// The store has not read since then, and whether that was told.
    unread: Option<(DateTime<Utc>, bool)>,
    /// Lines for the owner from a Preview or a Send, which wait for no message: told by the next
    /// look.
    say: Vec<String>,
    /// The unanswered SELLs, by book and row.
    gone: HashMap<(Book, i64), Gone>,
    /// Those let go whose day is not over: one can still turn up. None: not read from the store.
    freed: Option<Vec<(Book, SentRow)>>,
}

/// A SELL that is asked for: when next, and since when the broker says it has none.
struct Gone {
    next: DateTime<Utc>,
    since: Option<DateTime<Utc>>,
    /// Why its last check settled nothing, for its owner.
    but: Option<String>,
}

impl Known {
    fn account(&mut self, at: &Place) -> &mut Account {
        self.accounts.entry(at.clone()).or_default()
    }

    /// Since when a row has covered as many shares as it does. `old`: as it was before its orders
    /// were followed. A fill that raised it may not be in the positions yet.
    fn covered_since(&mut self, old: &ExitRow, row: &ExitRow, now: DateTime<Utc>) -> DateTime<Utc> {
        let since = match self.covered.get(&row.id) {
            Some((q, t)) if num(&row.qty) <= num(q) => *t,
            // Not seen before in this run: only a buy that has just filled is new.
            None if !buying(old) => now - chrono::Duration::seconds(NEW_FILL),
            _ => now,
        };
        self.covered.insert(row.id, (row.qty.clone(), since));
        since
    }
}

/// What this run knows of prices, whichever broker's stop asks for them.
#[derive(Default)]
pub(crate) struct Feeds {
    quotes: Mutex<Option<ExitQuotes>>,
    /// The time of the newest trade seen of each stock.
    traded: Mutex<HashMap<String, i64>>,
    /// The sources that only stops ask until then.
    rest_until: Mutex<HashMap<Source, DateTime<Utc>>>,
}

/// What this run knows of one broker's stops.
#[derive(Default)]
pub struct ExitState {
    known: Mutex<Known>,
    /// One Start of a stop on shares held at a time.
    starting: tokio::sync::Mutex<()>,
}

impl Feeds {
    /// Alpaca said no: the looks that are no stop's leave it alone for a while, and the stops ask
    /// it as before.
    fn refused(&self, src: Source, why: &str, now: DateTime<Utc>) {
        let alpaca = [Source::Sip, Source::Overnight, Source::Iex];
        let (rest, minutes) = if !alpaca.contains(&src) {
            return;
        } else if why.contains("HTTP 429") {
            (alpaca.to_vec(), 1)
        } else if crate::vendors::alpaca_sip_denied(why) {
            (vec![src], 10)
        } else {
            return;
        };
        let until = now + chrono::Duration::minutes(minutes);
        let mut all = self.rest_until.lock().expect("exits");
        all.extend(rest.into_iter().map(|s| (s, until)));
    }

    fn rests(&self, src: Source, now: DateTime<Utc>) -> bool {
        let all = self.rest_until.lock().expect("exits");
        all.get(&src).is_some_and(|t| now < *t)
    }

    /// A panic in a look must not stop every look after it.
    fn traded(&self) -> MutexGuard<'_, HashMap<String, i64>> {
        self.traded.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl ExitState {
    /// A panic in a look must not stop every look after it.
    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn row<T>(&self, id: i64, f: impl FnOnce(&mut Live) -> T) -> T {
        f(self.known().rows.entry(id).or_default())
    }
}

/// Holds a row while its sale or cancel is under way.
struct Busy<H: House>(H, i64);

impl<H: House> Busy<H> {
    fn take(app: &H, id: i64) -> Option<Self> {
        let free = app.exits().known().busy.insert(id);
        free.then(|| Busy(app.clone(), id))
    }
}

impl<H: House> Drop for Busy<H> {
    fn drop(&mut self) {
        self.0.exits().known().busy.remove(&self.1);
    }
}

fn wait_words(
    row: &ExitRow,
    side: ExitSide,
    w: Wait,
    price: Option<&str>,
    now: DateTime<Utc>,
) -> String {
    let s = &row.symbol;
    match w {
        Wait::Closed => format!(
            "The market is closed. Selling goes on {}.",
            opens_words(now)
        ),
        Wait::NoPrice => format!("No fresh price for {s}, so nothing was sent."),
        Wait::UnderFloor => format!(
            "{s} is {}, under your floor of {}. Not sold. Sell now sells it at any price.",
            price.unwrap_or("lower"),
            row.prices.floor.as_deref().unwrap_or("")
        ),
        Wait::PartShare if side == ExitSide::Target => {
            "Only part of a share is free to sell, and a target sells whole shares only.".into()
        }
        Wait::PartShare if row.plan.sale == "no_lower" => {
            "Only part of a share is left, and it cannot go at a limit price.".into()
        }
        Wait::PartShare => {
            "Part of a share sells only in regular hours: it goes at 9:30 am.".into()
        }
        Wait::Nothing => "Nothing is free to sell.".into(),
    }
}

/// What a broker that takes a part of a share only alone takes one for.
fn part_rule<H: House>(app: &H, least: i128) -> String {
    let least = crate::broker::dollars_words(&units_text(least));
    format!(
        "{} sells a part of a share only in the regular session, from {}.",
        app.flow().name,
        least.trim_end_matches(".00")
    )
}

/// A part of a share that a target cannot sell, and whether the stop can.
fn part_left<H: House>(app: &H, row: &ExitRow, part: &str) -> String {
    let sold = row.sold_by_hand() > 0 || row.sales.iter().any(|s| num(&s.filled) > 0);
    let is = if sold { "is left" } else { "is not sold" };
    let w = format!("{part} of a share {is}: a target sells whole shares only.");
    if row.plan.stop.is_none() || row.plan.sale == "no_lower" {
        return format!("{w} Nothing here sells it.");
    }
    let stop = row.prices.stop.as_deref().and_then(units);
    let worth = stop.map(|p| num(part) * p / store::exits::ONE);
    match app.part_from().zip(worth).filter(|(least, n)| n < least) {
        Some((least, n)) => format!(
            "{w} At your stop it is about {}, so it is not sold there either. {}",
            crate::broker::dollars_words(&units_text(n)),
            part_rule(app, least)
        ),
        None => format!("{w} Your stop still covers it."),
    }
}

/// A sale as one order the broker takes: where a part of a share goes only alone, the whole shares
/// first, then the part with the price now. Err: why that part cannot go, and whether that is
/// more than a price still to come.
fn one_order<H: House>(
    app: &H,
    o: SaleOrder,
    price: Option<&str>,
) -> Result<SaleOrder, (String, bool)> {
    let one = store::exits::ONE;
    let n = num(&o.qty);
    let Some(least) = app.part_from().filter(|_| n % one != 0) else {
        return Ok(o);
    };
    if n > one {
        return Ok(SaleOrder {
            qty: units_text(n - n % one),
            ..o
        });
    }
    let Some(p) = price.and_then(units) else {
        let w = "No fresh price for the part of a share left, so nothing was sent.";
        return Err((w.into(), false));
    };
    // A feed's trade can be finer than an order may say.
    let p = p - p % (one / 10_000);
    let worth = n * p / one;
    if worth < least {
        let w = format!(
            "{} of a share is about {}. {} Not sold.",
            o.qty,
            crate::broker::dollars_words(&units_text(worth)),
            part_rule(app, least)
        );
        return Err((w, true));
    }
    Ok(SaleOrder {
        ref_price: Some(units_text(p)),
        ..o
    })
}

/// Whether the part of a share left of a stop that sold the rest stays: the broker does not take
/// it now.
fn part_stays<H: House>(app: &H, left: i128, r: Option<&Reading>) -> bool {
    let Some(least) = app.part_from() else {
        return false;
    };
    let now = app.host.now();
    if session_phase(now) != Phase::Regular || exits::closing(now) {
        return true;
    }
    let price = r.map(Reading::about).as_deref().and_then(units);
    price.is_some_and(|p| left * p / store::exits::ONE < least)
}

/// Whether stops for real money are on: the switch, signed on this server.
pub(crate) fn exits_on_row<H: House>(app: &H, s: ExitSwitch) -> bool {
    s.is_some_and(|(on, by, at, sig)| {
        let text = exits::live_switch_text(app.stops().exit_switch_name(), on, &by, &at);
        on && engine::seal::row_signed(&app.root, &text, &sig)
    })
}

pub fn exits_live_on<H: House>(app: &H) -> bool {
    let s = app.stops().exit_switch();
    s.is_ok_and(|s| exits_on_row(app, s))
}

/// `broker::HoldStore::exit_now`: an open row, its orders followed.
pub(crate) fn exit_now_in<H: House>(
    app: &H,
    book: Book,
    id: i64,
    at: &str,
) -> anyhow::Result<Option<ExitNow>> {
    let row = app.stops().exit_follow(id, &exits::prices, at)?;
    let row = row.filter(|r| r.book == book && r.status.open());
    Ok(row.map(|r| exit_now(&r)))
}

/// `broker::HoldStore::exit_fire`. A target whose sale is over goes back to on first: the
/// stop is hit, and its shares are the stop's now.
pub(crate) fn exit_fire_in<H: House>(
    app: &H,
    book: Book,
    ask: &ExitAsk,
    at: &str,
) -> anyhow::Result<Result<ExitNow, String>> {
    let st = app.stops();
    let gone = || Ok(Err("This stop is over.".to_string()));
    let Some(row) = st.exit_row(ask.id)?.filter(|r| r.book == book) else {
        return gone();
    };
    let mut version = ask.version;
    let resting = row.status == ExitStatus::Selling && row.firing == Some(ExitSide::Target);
    if resting && !ask.target {
        let sold = target_sold(app, &row).map(|w| format!("{w} {} left.", row.qty));
        let words = sold.as_deref().unwrap_or("The target's sale did not fill.");
        let to = ExitStatus::On;
        match st.exit_to(row.id, version, to, words, &exits::prices, at)? {
            ExitMoved::Done(r) => {
                version = r.version;
                let lines = sold.map(|w| line(app, &row, &w));
                app.exits().known().say.extend(lines);
            }
            other => return Ok(Err(not_moved(other))),
        }
    }
    let side = if ask.target {
        ExitSide::Target
    } else {
        ExitSide::Stop
    };
    let on = |s| exits_on_row(app, s);
    Ok(
        match st.exit_fire(row.id, version, side, &ask.words, at, on)? {
            ExitMoved::Done(r) => {
                app.exits().row(r.id, |l| l.began = Some(r.version));
                Ok(exit_now(&r))
            }
            other => Err(not_moved(other)),
        },
    )
}

/// Why an open row cannot be watched now, if so.
fn exit_unwatched<H: House>(app: &H, row: &ExitRow) -> Option<String> {
    let at = place_of(app, row.book, &row.account_key);
    let key = {
        let k = app.exits().known();
        k.accounts.get(&at).and_then(|a| a.key.clone())
    };
    if key.is_some_and(|k| k != row.account_key) {
        return Some(format!(
            "The {} keys are for another account now, so this stop is NOT watched. It starts again if the old keys come back.",
            book_name(app, row.book)
        ));
    }
    (row.book == Book::Live && row.status == ExitStatus::On && !exits_live_on(app))
        .then(|| "Stops for real money are off, so this stop is NOT watched.".to_string())
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// Where the watchers of stops read their prices, in place of the real sources.
    pub fn use_exit_quotes(&self, q: ExitQuotes) {
        *self.exit_feeds.quotes.lock().expect("exits") = Some(q);
    }

    /// One source asked for a stop. Its answer tells the whole program when the all-exchange
    /// feed is not on the plan.
    async fn exit_source(
        &self,
        src: Source,
        syms: &[String],
    ) -> Result<HashMap<String, Value>, String> {
        let got = self.ask_source(src, syms, true).await;
        if let Err(e) = &got {
            // The looks that are no stop's leave a busy source to the stops.
            self.exit_feeds.refused(src, e, self.host.now());
            if src == Source::Sip && crate::vendors::alpaca_sip_denied(e) {
                self.alpaca_market.note_sip_denied();
            }
        }
        got
    }

    async fn ask_source(
        &self,
        src: Source,
        syms: &[String],
        for_a_stop: bool,
    ) -> Result<HashMap<String, Value>, String> {
        let made = self.exit_feeds.quotes.lock().expect("exits").clone();
        if let Some(q) = made {
            return q(src, syms);
        }
        let by_symbol = |rows: Vec<Value>| {
            rows.into_iter()
                .filter_map(|v| Some((v["symbol"].as_str()?.to_string(), v)))
                .collect()
        };
        match src {
            Source::Sip | Source::Overnight | Source::Iex => {
                let feed = match src {
                    Source::Sip if !self.alpaca_market.try_sip() => {
                        return Err("Alpaca's all-exchange feed is not on this plan".into());
                    }
                    Source::Sip => "sip",
                    Source::Overnight => "overnight",
                    _ => "iex",
                };
                match self.alpaca_snapshots(syms, feed).await? {
                    Value::Object(m) => Ok(m.into_iter().collect()),
                    _ => Err("Alpaca's prices were not a list by symbol".into()),
                }
            }
            Source::Schwab => {
                if !schwab::market::signed_in(&self.root, Utc::now()) {
                    return Err("Schwab is not signed in".into());
                }
                self.stop_quotes(syms)
                    .await
                    .map_err(|_| "Schwab's quotes did not read".to_string())
            }
            Source::Webull if for_a_stop => {
                self.webull_stock_quotes_json(syms).await.map(by_symbol)
            }
            Source::Webull => self.webull_stock_quotes_apart(syms).await.map(by_symbol),
        }
    }

    /// The stocks' prices now, each from the first source with one that can be trusted alone,
    /// by that quote's own time; else the first that says anything. No reading: nothing fresh.
    pub(crate) async fn exit_prices(&self, syms: &[String]) -> HashMap<String, Priced> {
        self.exit_prices_but(syms, None).await
    }

    /// The same without one source.
    async fn exit_prices_but(
        &self,
        syms: &[String],
        skip: Option<Source>,
    ) -> HashMap<String, Priced> {
        let mut out: HashMap<String, Priced> = HashMap::new();
        let phase = session_phase(self.host.now());
        let order: &[Source] = match phase {
            Phase::Closed => &[],
            Phase::Night => &NIGHT,
            _ => &DAY,
        };
        let mut need: Vec<String> = syms.to_vec();
        for src in order.iter().filter(|s| Some(**s) != skip) {
            if need.is_empty() {
                break;
            }
            let got = tokio::time::timeout(WITHIN, self.exit_source(*src, &need)).await;
            let Ok(Ok(got)) = got else { continue };
            // Judged by the clock after the read: it can take seconds.
            let now = self.host.now();
            if session_phase(now) != phase {
                return HashMap::new();
            }
            need.retain(|sym| {
                let Some(v) = got.get(sym) else { return true };
                let q = src.quote(phase, v);
                self.note_trade(sym, &q, now);
                let p = out.entry(sym.clone()).or_default();
                match exits::read(phase, &q, now.timestamp_millis()) {
                    Some(r) if r.sure() || p.reading.is_none() => {
                        let sure = r.sure();
                        (p.reading, p.src, p.now) = (Some(r.by(src.name())), src.name(), Some(q));
                        !sure
                    }
                    Some(_) => true,
                    None => {
                        let at = |q: &Quote| q.quote_ms.max(q.trade_ms);
                        if p.old.as_ref().is_none_or(|o| at(&q) > at(o)) {
                            p.old = Some(q);
                        }
                        true
                    }
                }
            });
        }
        out
    }

    /// Keeps the time of a stock's newest trade: `exit_halt` asks for it.
    fn note_trade(&self, sym: &str, q: &Quote, now: DateTime<Utc>) {
        let ahead = (now + chrono::Duration::seconds(5)).timestamp_millis();
        let good = q.trade.is_some_and(|p| p.is_finite() && p > 0.0);
        let Some(t) = q.trade_ms.filter(|t| good && *t <= ahead) else {
            return;
        };
        let mut k = self.exit_feeds.traded();
        let last = k.entry(sym.into()).or_insert(t);
        *last = t.max(*last);
    }

    /// A stock's price of now with its source, for a move, a Start or a ticket's Track price.
    pub(crate) async fn exit_price_now(&self, sym: &str) -> Option<(Reading, &'static str)> {
        let mut all = self.exit_prices(&[sym.to_string()]).await;
        let p = all.remove(sym)?;
        Some((p.reading?, p.src))
    }

    /// The last price known of a stock, of any age, whichever source has the newest: for a line
    /// moved or a stop started while the market is closed. Never a price to sell by.
    pub async fn exit_last_price(&self, sym: &str) -> Option<LastPrice> {
        let all = [
            Source::Sip,
            Source::Overnight,
            Source::Schwab,
            Source::Webull,
            Source::Iex,
        ];
        let syms = [sym.to_string()];
        let [a, b, c, d, e] = all.map(|src| {
            let one = self.exit_source(src, &syms);
            async move {
                let got = tokio::time::timeout(WITHIN, one).await.ok()?.ok()?;
                let (p, t, kind) = src.last(got.get(sym)?)?;
                Some(LastPrice {
                    price: price_text(p),
                    at: DateTime::from_timestamp_millis(t)?,
                    src: src.name(),
                    kind,
                })
            }
        });
        let read = tokio::join!(a, b, c, d, e);
        let now = self.host.now() + chrono::Duration::seconds(5);
        <[Option<LastPrice>; 5]>::from(read)
            .into_iter()
            .flatten()
            .filter(|p| p.at <= now)
            .max_by_key(|p| p.at)
    }

    /// Whether a stock can trade now by the halt list.
    fn exit_halt(&self, sym: &str) -> Halt {
        let now = self.host.now();
        let (h, about) = self.halt_now(sym, now);
        let Some(h) = h.filter(|h| h["state"] != "resumed") else {
            return Halt::No;
        };
        if self.halts.lock().expect("halts").stale(now) {
            return Halt::OldList(about["as_of"].as_str().and_then(time));
        }
        // Only a trade shows that it trades, by the trade's own time: quotes come back first. It
        // is one made since the resume time where that has come and the list is from before it.
        // Nasdaq fills in a pause's end late, so with no resume time it is one made since the
        // halt began and since the list was made.
        let at = |v: &Value| v.as_str().and_then(time);
        let since = match h["state"].as_str() {
            Some("due") => at(&h["resume_at"]),
            Some("halted") => at(&h["halted_at"])
                .zip(at(&about["as_of"]))
                .map(|(halt, list)| halt.max(list)),
            _ => None,
        };
        if let Some(t) = since {
            let last = self.exit_feeds.traded().get(sym).copied();
            if last.is_some_and(|l| l > t.timestamp_millis()) {
                return Halt::No;
            }
        }
        let why = h["reason"].as_str().unwrap_or("no reason given");
        let w = format!("{sym} is halted ({why}). Nothing sells until it trades again.");
        Halt::Now(w, h["halted_at"].to_string())
    }

    /// Words when a stock cannot trade now by the halt list. An old list says nothing of now: the
    /// stop then goes by the prices, as with no list.
    fn exit_halted(&self, sym: &str) -> Option<String> {
        match self.exit_halt(sym) {
            Halt::Now(w, _) => Some(w),
            Halt::No | Halt::OldList(_) => None,
        }
    }

    /// Words when the halt list cannot vouch for a stock.
    fn exit_halts_unread(&self, sym: &str) -> Option<&'static str> {
        let now = self.host.now();
        let (_, about) = self.halt_now(sym, now);
        let old = !about["as_of"].is_null() && self.halts.lock().expect("halts").stale(now);
        (about["read"] != json!(true)).then_some(if old {
            "The halt list is old."
        } else {
            "The halt list could not be read."
        })
    }

    /// What a sale of `qty` of the row goes as now, by a price read now where it needs one.
    async fn exit_terms(
        &self,
        row: &ExitRow,
        side: ExitSide,
        qty: &str,
    ) -> Result<SaleOrder, String> {
        if let Some(w) = self.exit_halted(&row.symbol) {
            return Err(w);
        }
        let (plan, prices) = row.terms(row.sell_now);
        let now = self.host.now();
        match exits::sale(now, side, &plan, &prices, None, qty) {
            Ok(o) => return Ok(o),
            Err(Wait::NoPrice) => {}
            Err(w) => return Err(wait_words(row, side, w, None, now)),
        }
        let read = self.exit_price_now(&row.symbol).await.map(|(r, _)| r);
        let now = self.host.now();
        let about = read.as_ref().map(Reading::about);
        exits::sale(now, side, &plan, &prices, read.as_ref(), qty)
            .map_err(|w| wait_words(row, side, w, about.as_deref(), now))
    }
}

/// The rows of a book as the screen reads them: open ones, and those over in the last ten
/// minutes.
pub fn exit_rows_json<H: House>(app: &H, book: Book) -> anyhow::Result<Vec<Value>> {
    let since = stamp(app.host.now() - chrono::Duration::minutes(10));
    let rows = app.stops().exit_rows(book, Some(&since))?;
    Ok(rows.iter().map(|r| exit_json(app, r)).collect())
}

/// An open stop and target, for a page that only shows them.
pub(crate) struct OpenStop {
    pub(crate) symbol: String,
    pub(crate) account_key: String,
    pub(crate) stop: Option<f64>,
    pub(crate) target: Option<f64>,
    /// "Stop $9.70: Starts when your buy fills.", where it would not sell now.
    pub(crate) why: Option<String>,
}

pub(crate) fn open_stops<H: House>(app: &H, book: Book) -> anyhow::Result<Vec<OpenStop>> {
    let rows = app.stops().exit_rows(book, None)?;
    let of = |row: &ExitRow| {
        let v = exit_json(app, row);
        let idle = ["Not watched", "Cannot sell"]
            .iter()
            .any(|w| v["watch_words"] == *w);
        let (stop, target) = (row.prices.stop.as_ref(), row.prices.target.as_ref());
        let num = |t: Option<&String>| t.and_then(|t| t.parse().ok());
        let name = [("Stop", stop), ("Target", target)];
        let name = name
            .iter()
            .find_map(|(n, p)| p.map(|p| format!("{n} ${p}")));
        let words = exit_unwatched(app, row).or(v["words"].as_str().map(String::from));
        let why = words.filter(|_| idle || row.status == ExitStatus::Waiting);
        OpenStop {
            symbol: row.symbol.clone(),
            account_key: row.account_key.clone(),
            stop: num(stop),
            target: num(target),
            why: why.map(|w| format!("{}: {w}", name.unwrap_or_else(|| "Stop".into()))),
        }
    };
    Ok(rows.iter().map(of).collect())
}

/// One row as the screen reads it.
pub fn exit_json<H: House>(app: &H, row: &ExitRow) -> Value {
    let live = app.exits().known().rows.get(&row.id).cloned();
    let live = live.unwrap_or_default();
    let now = app.host.now();
    let leg = |l: &Option<ExitLeg>, price: &Option<String>| {
        l.as_ref()
            .map(|l| json!({"kind": l.kind, "value": l.value, "price": price}))
    };
    let closed = session_phase(now) == Phase::Closed;
    let watchable = match row.status {
        ExitStatus::Waiting | ExitStatus::On | ExitStatus::Selling => {
            exit_unwatched(app, row).is_none()
        }
        _ => false,
    };
    let (seen, words) = if !watchable {
        (Seen::NotChecked, "Not watched".to_string())
    } else if closed {
        let w = format!("Market closed. Watched again {}", opens_words(now));
        (Seen::Closed, w)
    } else if live.watch_words.is_empty() {
        (Seen::NotChecked, "Not checked yet".to_string())
    } else {
        (live.seen, live.watch_words.clone())
    };
    let sale = unsettled(row).or(row.sales.iter().rfind(|s| s.version == row.version));
    let selling = (row.status == ExitStatus::Selling).then(|| {
        json!({
            "kind": row.firing.map_or("stop", ExitSide::word),
            "qty": sale.map_or(&row.qty, |s| &s.asked),
            "price": sale.and_then(|s| s.limit_price.as_ref()),
        })
    });
    let mut said = live.words.filter(|_| row.status.open());
    let covers = num(&row.qty);
    let lost = Some(()).filter(|()| watchable && covers > 0 && row.status == ExitStatus::On);
    let lost = lost.and_then(|()| {
        let held = live.held.unwrap_or(0).max(covers);
        lost_now(app, row.book, &exit_lost(app, row.book, row), covers, held)
    });
    let (mut seen, mut words) = (seen, words);
    if let Some((none, w)) = lost {
        if none && !matches!(seen, Seen::Closed | Seen::Halted) {
            (seen, words) = (Seen::NotChecked, "Cannot sell".into());
            said = Some(w);
        } else {
            said = said.or(Some(w));
        }
    }
    if let Some(w) = Some(())
        .filter(|()| watchable)
        .and_then(|()| app.shut(row.book))
    {
        if !matches!(seen, Seen::Closed | Seen::Halted) {
            (seen, words) = (Seen::NotChecked, "Cannot sell".into());
        }
        said = Some(match (row.status, unsettled(row)) {
            (ExitStatus::Selling, Some(_)) => format!("The sale cannot be followed now. {w}."),
            _ => match &live.hit {
                Some((_, _, hit)) => format!("{hit} It cannot sell now. {w}."),
                None => format!("This stop cannot sell now. {w}."),
            },
        });
    }
    // What a line moved while closed was checked against is old once trading opens.
    let old = !closed && row.detail.starts_with(CHECKED);
    let detail = Some(row.detail.clone()).filter(|d| !d.is_empty() && !old);
    let usual = match row.status {
        ExitStatus::Waiting => "Starts when your buy fills.",
        ExitStatus::On => "Your server watches this and sells for you.",
        ExitStatus::Selling => "Selling now.",
        ExitStatus::NeedsYou => "This needs you.",
        ExitStatus::Sold => "Sold.",
        ExitStatus::Ended => "Off.",
    };
    let mut out = json!({
        "id": row.id,
        "mode": mode_of(row.book).word(),
        "symbol": row.symbol,
        "status": row.status.word(),
        "version": row.version,
        "qty": row.qty,
        "entry": row.entry,
        "stop": leg(&row.plan.stop, &row.prices.stop),
        "target": leg(&row.plan.target, &row.prices.target),
        "sale": row.plan.sale,
        "no_lower": row.plan.no_lower,
        "floor": row.prices.floor,
        "floor_pct": row.plan.floor_pct,
        "watch": seen.word(),
        "watch_words": words,
        "checked_at": live.checked_at.map(stamp).or(row.checked_at.clone()),
        "bid": live.bid.or(row.bid.clone()),
        "src": live.src.map(str::to_string).or(row.src.clone()),
        "selling": selling,
        "words": said.or(detail).unwrap_or_else(|| usual.into()),
        "since": row.since,
    });
    if let Some(a) = app.account(row.book, &row.account_key) {
        out["account"] = json!(a);
    }
    out
}

/// A stock's SELLs in an account whose answer never came: each may still hold its shares.
fn exit_lost_in<H: House>(app: &H, book: Book, key: &str, sym: &str) -> Vec<SentRow> {
    let all = app.order_rows(book, "unclear");
    let broker = app.broker();
    let pins = broker.pins();
    let mut all = all.unwrap_or_default();
    all.retain(|o| {
        let here = match key_of(o) {
            "" => pins.is_some_and(|p| p.sent_here(mode_of(book), &o.preview_ref)),
            k => k == key,
        };
        sells_stock(o) && o.order.symbol == sym && here
    });
    all
}

/// The same for a row, its own sales left out: those count as sold.
fn exit_lost<H: House>(app: &H, book: Book, row: &ExitRow) -> Vec<SentRow> {
    let mut lost = exit_lost_in(app, book, &row.account_key, &row.symbol);
    lost.retain(|o| {
        let mut own = row.sales.iter();
        !own.any(|s| s.client_order_id == o.order.client_ref)
    });
    lost
}

/// `broker::HoldStore::exit_kept`.
pub(crate) fn exit_kept_in<H: House>(app: &H, preview_ref: &str) -> anyhow::Result<bool> {
    app.stops().exit_planned(preview_ref)
}

/// `broker::HoldStore::exit_by_hand`.
pub(crate) fn exit_by_hand_in<H: House>(
    app: &H,
    book: Book,
    key: &str,
    o: &crate::broker::OrderRow,
    checked: &Held,
    at: &str,
) -> anyhow::Result<()> {
    let st = app.stops();
    let sym = &o.order.symbol;
    let Some(row) = st.exit_open(book, key, sym)? else {
        return Ok(());
    };
    // By the row as it is now: a buy or a sale of it may have filled since the last look.
    st.exit_follow(row.id, &exits::prices, at)?;
    let open: Vec<ExitListed> = checked.open_of(sym).into_iter().map(listed).collect();
    let fresh = app.host.now() - chrono::Duration::seconds(NEW_FILL);
    st.exit_other(
        &ExitOtherAsk {
            book,
            account_key: key,
            symbol: sym,
            client_order_id: &o.order.client_ref,
            asked: o.order.qty.as_deref(),
            // Not known: all it sells counts as the stop's, so the stop never sells them again.
            held: &checked.long_shares(sym).map(units_text).unwrap_or_default(),
            open: &open,
            fresh: &stamp(fresh),
        },
        at,
    )?;
    Ok(())
}

/// `broker::Broker::exit_settle`.
pub(crate) async fn exit_settle_in<H: House>(
    app: &H,
    book: Book,
    o: &Order,
    held: &Held,
) -> Result<(), String> {
    let Some(key) = held.bound().filter(|k| !k.is_empty()) else {
        return Ok(());
    };
    let long = held.long_shares(&o.symbol);
    // A store that does not read is the take's to refuse.
    match exit_row_now(app, book, &key, &o.symbol, long).await {
        Ok((_, true)) => Err(closing_words(&o.symbol)),
        _ => Ok(()),
    }
}

/// The open row of a stock, brought down to what was sold of its shares: by its owner's own
/// sells, each read now if it is not over, and by `held`, the shares its account shows now
/// (None: it did not say), once two reads agree. A row left with nothing ends here: shares
/// bought next are not its.
/// True: fewer are held than it covers, and it is not settled yet why.
async fn exit_row_now<H: House>(
    app: &H,
    book: Book,
    key: &str,
    sym: &str,
    held: Option<i128>,
) -> anyhow::Result<(Option<ExitRow>, bool)> {
    let st = app.stops();
    let Some(old) = st.exit_open(book, key, sym)? else {
        return Ok((None, false));
    };
    let follow = || -> anyhow::Result<Option<ExitRow>> {
        let at = stamp(app.host.now());
        let r = st.exit_follow(old.id, &exits::prices, &at)?;
        Ok(r.filter(|r| r.status.open()))
    };
    let Some(mut row) = follow()? else {
        return Ok((None, false));
    };
    if selling_by_hand(&row) {
        exit_read_others(app, book, &row).await;
        row = match follow()? {
            Some(r) => r,
            None => return Ok((None, false)),
        };
    }
    let now = app.host.now();
    let mut closing = false;
    if let Some(held) = held
        && row.status == ExitStatus::On
        && unsettled(&row).is_none()
    {
        let lines = fewer(app, &old, &row, held, now);
        app.exits().known().say.extend(lines);
        row = match follow()? {
            Some(r) => r,
            None => return Ok((None, false)),
        };
        let k = app.exits().known();
        let since = k.covered.get(&row.id).map(|(_, t)| *t);
        let new = since.is_some_and(|t| (now - t).num_seconds() < NEW_FILL);
        closing = held < num(&row.qty) && !new;
    }
    if emptied(&row)
        && let Some(w) = empty_words(app, &row)
        && to(app, &row, ExitStatus::Ended, &w).is_some()
    {
        app.exits().known().say.push(line(app, &row, &w));
        return Ok((None, false));
    }
    Ok((Some(row), closing))
}

/// Reads the owner's own sells of a row's stock that are not over, each alone.
async fn exit_read_others<H: House>(app: &H, book: Book, row: &ExitRow) {
    let open = |s: ExitOrderState| s != ExitOrderState::Settled;
    let mut refs: Vec<String> = vec![];
    for o in row.others.iter().filter(|o| open(o.state)) {
        // One still sending is its own Send's to settle.
        if let Ok(Some(r)) = app.order_row(book, &o.client_order_id)
            && r.status != "sending"
        {
            refs.push(o.client_order_id.clone());
        }
    }
    let at = place_of(app, book, &row.account_key);
    let Ok(account) = app.reader(&at, Purpose::Sale) else {
        return;
    };
    let read = tokio::task::spawn_blocking(move || {
        let key = account.key().ok()?;
        let mut out = vec![];
        for cid in &refs {
            out.extend(account.order(cid).ok().flatten());
        }
        Some((key, out))
    });
    // A buy waits behind it: one that takes long goes on without, and the row says less.
    let Ok(Ok(Some((key, orders)))) = tokio::time::timeout(WITHIN, read).await else {
        return;
    };
    if key != row.account_key {
        return;
    }
    let at = stamp(app.host.now());
    for o in &orders {
        keep_order(app, book, o, &at);
    }
}

fn listed(o: crate::broker::RemoteOrder) -> ExitListed {
    ExitListed {
        client_order_id: o.client_ref,
        sell: o.side == Some(crate::broker::Side::Sell),
        asked: o.qty,
        filled: o.filled_qty,
    }
}

fn closing_words(sym: &str) -> String {
    format!("Your old stop on {sym} is still being closed: preview again in a few seconds.")
}

/// The last words of a row whose shares are all gone. None: it is not closed by them. One whose
/// own sale filled is closed by the next look, with what set it off.
fn empty_words<H: House>(app: &H, row: &ExitRow) -> Option<String> {
    let sold = row.sales.iter().any(|s| num(&s.filled) > 0);
    match row.status {
        ExitStatus::Waiting => None,
        ExitStatus::Selling if sold => None,
        ExitStatus::NeedsYou if sold => Some(sold_words(app, row)),
        _ if row.sold_by_hand() > 0 => Some(SOLD_BY_HAND.into()),
        ExitStatus::NeedsYou if row.sales.is_empty() => None,
        ExitStatus::NeedsYou => Some(sold_words(app, row)),
        _ => Some(SOLD_ELSEWHERE.into()),
    }
}

fn exit_now(r: &ExitRow) -> ExitNow {
    let open = |s: ExitOrderState| s != ExitOrderState::Settled;
    ExitNow {
        id: r.id,
        version: r.version,
        symbol: r.symbol.clone(),
        account: r.account_key.clone(),
        selling: r.status == ExitStatus::Selling,
        target: r.status == ExitStatus::Selling && r.firing == Some(ExitSide::Target),
        covers: r.free.clone(),
        buys: r
            .buys
            .iter()
            .filter(|b| open(b.state))
            .map(|b| b.client_order_id.clone())
            .collect(),
        sales: r
            .sales
            .iter()
            .filter(|s| open(s.state))
            .map(|s| s.client_order_id.clone())
            .collect(),
    }
}

fn not_moved(m: ExitMoved) -> String {
    match m {
        ExitMoved::Refused(w) => w,
        ExitMoved::Unknown => "There is no such stop.".into(),
        ExitMoved::Lost(_) | ExitMoved::Done(_) => "This changed a moment ago: look again.".into(),
    }
}

fn tell<H: House>(app: &H, lines: Vec<String>) -> Option<JoinHandle<()>> {
    if lines.is_empty() {
        return None;
    }
    let a = app.clone();
    Some(tokio::task::spawn_blocking(move || {
        for l in lines {
            a.host.notify(&l);
        }
    }))
}

fn line<H: House>(app: &H, row: &ExitRow, words: &str) -> String {
    let at = place_of(app, row.book, &row.account_key);
    format!("{}, {}: {words}", place_name(app, &at), row.symbol)
}

/// Told to the row's owner once in an episode.
fn tell_once<H: House>(
    app: &H,
    row: &ExitRow,
    key: &'static str,
    words: &str,
) -> Option<JoinHandle<()>> {
    let new = app.exits().row(row.id, |l| l.told.insert(key));
    if new {
        tell(app, vec![line(app, row, words)])
    } else {
        None
    }
}

fn untold<H: House>(app: &H, id: i64, keys: &[&'static str]) {
    app.exits()
        .row(id, |l| l.told.retain(|k| !keys.contains(k)));
}

/// Tells that nothing can be asked of a broker with open stops, once whatever restarts, and when
/// it can again; and once that the access to it is about to end.
fn tell_shut<H: House>(app: &H, rows: &[ExitRow]) -> Option<JoinHandle<()>> {
    let mut lines = vec![];
    let now = app.host.now();
    let mark = |key: &str| app.store().mark(key).ok().flatten();
    for book in BOOKS {
        let watched = |r: &ExitRow| r.book == book && r.status != ExitStatus::NeedsYou;
        let open = rows.iter().any(watched);
        let (id, mode, name) = (app.flow().id, mode_of(book).word(), book_name(app, book));
        let key = format!("{id}_exits_shut.{mode}");
        if let Some(w) = open.then(|| app.shut(book)).flatten() {
            let since = *app.exits().known().shut.entry(book).or_insert(now);
            if (now - since).num_seconds() >= TELL_AFTER && mark(&key).is_none() {
                let _ = app.store().set_mark(&key, Some(&stamp(now)));
                lines.push(format!(
                    "{name}: a stop cannot sell now. {w}. Your stops stay, and go on by themselves once that is done."
                ));
            }
            continue;
        }
        let told = mark(&key).is_some();
        if app.exits().known().shut.remove(&book).is_some() || told {
            let mut k = app.exits().known();
            let accounts = k.accounts.iter_mut().filter(|(at, _)| at.book == book);
            accounts.for_each(|(_, a)| a.soon = Some(now));
        }
        if told {
            let _ = app.store().set_mark(&key, None);
            if open {
                lines.push(format!("{name}: stops can sell again."));
            }
        }
        if let Some((end, w)) = app.ends_soon(book).filter(|_| open) {
            let key = format!("{id}_exits_ends.{mode}");
            if mark(&key).as_ref() != Some(&end) {
                let _ = app.store().set_mark(&key, Some(&end));
                lines.push(format!("{name}: {w}"));
            }
        }
    }
    tell(app, lines)
}

/// Starts the watcher. Only after the ticket has read back what the last run left sending: before
/// that, such a sale could be taken for one that never went.
pub fn start<H: House>(app: &H) {
    let app = app.clone();
    tokio::spawn(async move {
        tell(&app, gap_after_restart(&app));
        let mut told: Option<DateTime<Utc>> = None;
        loop {
            // The looks run on a task of their own: a panic in one ends that task, not this one.
            let _ = tokio::spawn(watch(app.clone())).await;
            let now = app.host.now();
            let name = app.flow().name;
            eprintln!("{name} stops: the watcher stopped and was started again.");
            if told.is_none_or(|t| (now - t).num_seconds() >= 3600) {
                told = Some(now);
                tell(
                    &app,
                    vec![format!(
                        "{name}: the stop watcher stopped and was started again; stops were not checked for a moment."
                    )],
                );
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

async fn watch<H: House>(app: H) {
    let mut w = Watcher::default();
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        // What it began goes on by itself: a slow sale never holds back the next look.
        drop(w.look(&app).await);
    }
}

/// The open stops that nobody watched while this program was down, if a session was open then.
pub fn gap_after_restart<H: House>(app: &H) -> Vec<String> {
    let now = app.host.now();
    let last = app.store().mark(&looked_key(app)).ok().flatten();
    let last = last.as_deref().and_then(time);
    let mut t = last.map_or(now, |t| t + chrono::Duration::seconds(TELL_AFTER));
    let mut open = last.is_none();
    while t < now && !open {
        open = session_phase(t) != Phase::Closed;
        t += chrono::Duration::minutes(5);
    }
    if !open || last.is_some_and(|t| (now - t).num_seconds() < TELL_AFTER) {
        return vec![];
    }
    let mut out = vec![];
    for book in BOOKS {
        let rows = app.stops().exit_rows(book, None).unwrap_or_default();
        let on = rows
            .iter()
            .filter(|r| matches!(r.status, ExitStatus::On | ExitStatus::Selling));
        let since: Vec<_> = on.map(|r| time(&r.since).unwrap_or(now)).collect();
        let n = since.len();
        // The last look may be from before any of these was on.
        let Some(first) = since.into_iter().min() else {
            continue;
        };
        let from = last.map_or(first, |t| t.max(first));
        if (now - from).num_seconds() < TELL_AFTER {
            continue;
        }
        let from = format!(" from {} to {}", day_time(from), day_time(now));
        out.push(format!(
            "{}: {n} stop{} not watched{from}, because this program was not running. Watching again.",
            book_name(app, book),
            if n == 1 { " was" } else { "s were" }
        ));
    }
    out
}

/// The looks of one run of the watcher. What a panic loses here only makes a stop wait for two
/// new readings.
#[derive(Default)]
pub struct Watcher {
    looks: HashMap<i64, Looks>,
}

type Work = Vec<JoinHandle<()>>;

/// The accounts these rows are in, paper first, each with its rows.
fn by_place<H: House>(app: &H, rows: &[ExitRow]) -> BTreeMap<Place, Vec<ExitRow>> {
    let mut out: BTreeMap<Place, Vec<ExitRow>> = BTreeMap::new();
    for r in rows {
        let at = place_of(app, r.book, &r.account_key);
        out.entry(at).or_default().push(r.clone());
    }
    out
}

#[doc(hidden)]
pub async fn look_for_tests<H: House>(app: &H, w: &mut Watcher) {
    for h in w.look(app).await {
        h.await.unwrap();
    }
}

impl Watcher {
    /// One look at every open row. What it began and did not wait for: sales, cancels, reads and
    /// lines to the owner.
    async fn look<H: House>(&mut self, app: &H) -> Work {
        let mut work = vec![];
        let say = std::mem::take(&mut app.exits().known().say);
        work.extend(tell(app, say));
        let Some(rows) = open_rows(app, &mut work) else {
            return work;
        };
        let ids: HashSet<i64> = rows.iter().map(|r| r.id).collect();
        self.looks.retain(|id, _| ids.contains(id));
        {
            let mut k = app.exits().known();
            let over: Vec<i64> = k
                .rows
                .keys()
                .copied()
                .filter(|i| !ids.contains(i))
                .collect();
            k.rows.retain(|id, _| ids.contains(id));
            k.fewer.retain(|id, _| ids.contains(id));
            k.covered.retain(|id, _| ids.contains(id));
            drop(k);
            for id in over {
                for key in [told_key(app, id), held_key(app, id)] {
                    let _ = app.store().set_mark(&key, None);
                }
            }
        }
        work.extend(tell_shut(app, &rows));
        if rows.is_empty() {
            work.extend(let_go(app));
            return work;
        }
        let until = tokio::time::Instant::now() + WITHIN;
        for (at, mine) in by_place(app, &rows) {
            let within = match app.waits_once() {
                true => until.saturating_duration_since(tokio::time::Instant::now()),
                false => WITHIN,
            };
            work.extend(read_if_due(app, at, mine, within).await);
        }
        work.extend(let_go(app));
        // The reads may have moved rows on.
        let Some(rows) = open_rows(app, &mut work) else {
            return work;
        };
        let phase = session_phase(app.host.now());
        let mut syms: Vec<String> = rows
            .iter()
            .filter(|r| matches!(r.status, ExitStatus::On | ExitStatus::Selling))
            .map(|r| r.symbol.clone())
            .collect();
        syms.sort();
        syms.dedup();
        let prices = if phase == Phase::Closed || syms.is_empty() {
            HashMap::new()
        } else {
            app.exit_prices(&syms).await
        };
        for row in &rows {
            let p = prices.get(&row.symbol).cloned().unwrap_or_default();
            work.extend(self.one(app, row, &p));
        }
        let now = app.host.now();
        if phase != Phase::Closed {
            let last = app.store().mark(&looked_key(app)).ok().flatten();
            let last = last.as_deref().and_then(time);
            if last.is_none_or(|t| (now - t).num_seconds() >= TELL_AFTER - 10 || t > now) {
                let _ = app.store().set_mark(&looked_key(app), Some(&stamp(now)));
            }
        }
        work
    }

    fn one<H: House>(&mut self, app: &H, row: &ExitRow, p: &Priced) -> Work {
        let mut work = vec![];
        let ex = app.exits();
        let now = app.host.now();
        let phase = session_phase(now);
        let changed = row.detail.starts_with(store::exits::CHANGED);
        if changed && row.status != ExitStatus::NeedsYou {
            work.extend(tell_once(app, row, "changed", &row.detail));
        }
        match row.status {
            ExitStatus::Waiting => {
                ex.row(row.id, |l| {
                    (l.seen, l.watch_words) = (Seen::Yes, "Starts when your buy fills".into());
                });
                return work;
            }
            ExitStatus::NeedsYou => {
                ex.row(row.id, |l| {
                    (l.seen, l.watch_words) = (Seen::NotChecked, "Not watched".into());
                });
                self.looks.remove(&row.id);
                if row.detail == stopped_words(app) {
                    work.extend(stopping(app, row));
                } else {
                    work.extend(needs_you(app, row));
                }
                return work;
            }
            ExitStatus::On | ExitStatus::Selling => {}
            ExitStatus::Sold | ExitStatus::Ended => return work,
        }
        if let Some(w) = exit_unwatched(app, row) {
            ex.row(row.id, |l| {
                (l.seen, l.watch_words) = (Seen::NotChecked, "Not watched".into());
                l.words = Some(w.clone());
            });
            self.looks.remove(&row.id);
            work.extend(tell_once(app, row, "unwatched", &w));
            return work;
        }
        if ex.row(row.id, |l| l.told.remove("unwatched")) {
            ex.row(row.id, |l| l.words = None);
            work.extend(tell(app, vec![line(app, row, "watched again.")]));
        }
        if num(&row.qty) == 0 && !buying(row) && row.status == ExitStatus::On {
            work.extend(sold_elsewhere(app, row));
            return work;
        }
        work.extend(sold_by_hand(app, row));
        work.extend(tell_lost(app, row));
        if phase == Phase::Closed {
            ex.row(row.id, |l| {
                (l.seen, l.dark) = (Seen::Closed, None);
                l.words = None;
            });
            self.looks.remove(&row.id);
            if row.status == ExitStatus::Selling {
                work.extend(self.selling(app, row, None));
            }
            return work;
        }
        let halt = app.exit_halt(&row.symbol);
        if let Halt::Now(w, since) = halt {
            let new = ex.row(row.id, |l| {
                (l.seen, l.watch_words, l.dark) = (Seen::Halted, "Halted".into(), None);
                l.words = Some(w.clone());
                let new = l.halt_told != since;
                l.halt_told = since;
                new
            });
            // Two new readings once it trades again.
            self.looks.remove(&row.id);
            if new {
                work.extend(tell(app, vec![line(app, row, &w)]));
            }
            if row.status == ExitStatus::Selling {
                work.extend(self.selling(app, row, None));
            }
            return work;
        }
        if let Halt::OldList(made) = halt {
            let made = made.map_or(String::new(), |t| format!(" (made {})", clock(t)));
            let w = format!(
                "the halt list is old{made} and still has {} as halted. This stop goes by the prices of now, and sells if it is hit.",
                row.symbol
            );
            work.extend(tell_once(app, row, "old halts", &w));
        } else {
            untold(app, row.id, &["old halts"]);
        }
        let stop = row.prices.stop.clone();
        let high = row.high.as_deref().filter(|_| row.plan.trails());
        let look = self.looks.entry(row.id).or_default().look(
            phase,
            now.timestamp_millis(),
            p.reading.as_ref(),
            stop.as_deref(),
            high,
        );
        work.extend(watched(app, row, p, look.checked, now));
        let mut row = row.clone();
        if let Some(h) = &look.high
            && let Ok(Some(r)) = app.stops().exit_high(row.id, h, &exits::prices)
        {
            row = r;
        }
        let about = p.reading.as_ref().map(Reading::about).unwrap_or_default();
        if look.one_trade {
            let r = p.reading.as_ref();
            let at = match (r.and_then(Reading::trade), r.and_then(Reading::bid)) {
                (Some(t), Some(b)) => format!("{t} (bid {b})"),
                (t, _) => t.unwrap_or_else(|| about.clone()),
            };
            let w = format!("Only one trade at {at}, under your stop. Waiting for a second.");
            ex.row(row.id, |l| l.words = Some(w.clone()));
            work.extend(tell_once(app, &row, "one trade", &w));
        } else if look.checked && !look.stop_hit {
            untold(app, row.id, &["one trade"]);
        }
        let target = row.prices.target.clone();
        let hit = p
            .reading
            .as_ref()
            .zip(target.as_deref())
            .is_some_and(|(r, t)| exits::target_hit(r, t));
        let own_stop = row.status == ExitStatus::Selling && row.firing == Some(ExitSide::Stop);
        // A target that sold it all is only to be closed.
        if look.stop_hit && !own_stop && num(&row.qty) > 0 {
            let w = format!(
                "Stop {} hit: {about} at {}.",
                stop.unwrap_or_default(),
                clock(now)
            );
            work.extend(self.sell(app, &row, ExitSide::Stop, p.reading.as_ref(), &w));
        } else if row.status == ExitStatus::Selling {
            work.extend(self.selling(app, &row, p.reading.as_ref()));
        } else if hit {
            let w = format!(
                "Target {} hit: {about} at {}.",
                target.unwrap_or_default(),
                clock(now)
            );
            work.extend(self.sell(app, &row, ExitSide::Target, p.reading.as_ref(), &w));
        } else if look.checked && !look.one_trade {
            // Away from both prices: what a hit that did not sell left is over.
            ex.row(row.id, |l| {
                (l.hit, l.next_try, l.words, l.held_back) = (None, None, None, false);
                l.told
                    .retain(|k| !["miss", "slow", "floor", "part", "none free"].contains(k));
            });
        }
        work.extend(late(app, &row));
        work
    }

    /// Begins a sale, or says why none can go now. The row stays as it is until the sale's own
    /// turn has read the account.
    fn sell<H: House>(
        &self,
        app: &H,
        row: &ExitRow,
        side: ExitSide,
        r: Option<&Reading>,
        words: &str,
    ) -> Work {
        let ex = app.exits();
        let now = app.host.now();
        ex.row(row.id, |l| {
            // A stop hit while the target's sale rests is a new hit, and waits for nothing.
            if l.hit.as_ref().is_some_and(|(_, was, _)| *was != side) {
                (l.hit, l.next_try) = (None, None);
            }
            l.hit.get_or_insert_with(|| (now, side, words.to_string()));
        });
        if let Some(w) = not_tonight(app, row, now) {
            let lines = hold_until_day(app, row, words, &w).into_iter().collect();
            return tell(app, lines).into_iter().collect();
        }
        untold(app, row.id, &["overnight"]);
        if ex.row(row.id, |l| l.next_try.is_some_and(|t| t > now)) {
            return vec![];
        }
        let held = unsettled(row).map_or(0, |s| num(&s.asked) - num(&s.filled));
        let qty = units_text(num(&row.free) + held.max(0));
        let (plan, prices) = row.terms(row.sell_now);
        let about = r.map(Reading::about);
        let held_up = match exits::sale(now, side, &plan, &prices, r, &qty) {
            Ok(o) => one_order(app, o, about.as_deref())
                .err()
                .map(|(w, stays)| (stays.then_some("part"), w)),
            // Told once, not anew each time the price comes back over the target.
            Err(Wait::PartShare) if side == ExitSide::Target => {
                Some((Some(TARGET_PART), part_left(app, row, &qty)))
            }
            Err(w) => {
                // The rest pass by themselves; `late` tells of one that does not.
                let key = match w {
                    Wait::UnderFloor => Some("floor"),
                    Wait::PartShare => Some("part"),
                    Wait::Closed | Wait::NoPrice | Wait::Nothing => None,
                };
                Some((key, wait_words(row, side, w, about.as_deref(), now)))
            }
        };
        if let Some((key, w)) = held_up {
            ex.row(row.id, |l| {
                (l.words, l.held_back) = (Some(w.clone()), key.is_some());
            });
            return key
                .and_then(|k| tell_once(app, row, k, &format!("{words} {w}")))
                .into_iter()
                .collect();
        }
        ex.row(row.id, |l| l.held_back = false);
        sell_row(app, row, side, words).into_iter().collect()
    }

    /// A row that sells: its sale followed, re-priced, or closed. `r`: the price now, if any.
    fn selling<H: House>(&self, app: &H, row: &ExitRow, r: Option<&Reading>) -> Work {
        let ex = app.exits();
        let now = app.host.now();
        if ex.known().busy.contains(&row.id) {
            return vec![];
        }
        let one = |h: Option<JoinHandle<()>>| h.into_iter().collect::<Work>();
        let name = app.flow().name;
        let target = row.firing == Some(ExitSide::Target);
        let off = row.book == Book::Live && !row.sell_now && !exits_live_on(app);
        let words = ex
            .row(row.id, |l| l.hit.clone())
            .map_or_else(|| row.detail.clone(), |(_, _, w)| w);
        if let Some(s) = unsettled(row) {
            let o = app.order_row(row.book, &s.client_order_id).ok().flatten();
            let Some(o) = o else { return vec![] };
            let sent = o.sending_at.as_deref().and_then(time).unwrap_or(now);
            let age = (now - sent).num_seconds();
            if o.status != "sent" {
                ex.row(row.id, |l| {
                    l.words = Some(format!(
                        "{name} has not said whether the sale of {} went through. It counts as sold until it does.",
                        s.asked
                    ));
                });
                if age >= UNCLEAR_FOR {
                    let w = format!(
                        "{name} has not said for 2 minutes whether the sale of {} went through. Nothing more is sold by itself: look at the order at {name}. It is still being read here.",
                        shares(&s.asked)
                    );
                    return one(needs(app, row, &w));
                }
                return vec![];
            }
            if off || app.exit_halted(&row.symbol).is_some() {
                return vec![];
            }
            let slow = ex.row(row.id, |l| {
                l.hit
                    .as_ref()
                    .is_some_and(|(t, _, _)| (now - *t).num_seconds() >= SLOW_AFTER)
            });
            let wait = if slow && !target {
                SLOW_EVERY
            } else {
                FILL_FOR
            };
            if age < wait || session_phase(now) == Phase::Closed {
                return vec![];
            }
            if target {
                if ex.row(row.id, |l| l.next_try.is_some_and(|t| t > now)) {
                    return vec![];
                }
                return one(take_down(app, row));
            }
            if same_again(app, row, &o, r) {
                return vec![];
            }
            return self.sell(app, row, ExitSide::Stop, r, &words);
        }
        // Every sale is over.
        let sold: i128 = row.sales.iter().map(|s| num(&s.filled)).sum();
        let whole_only = !row.sell_now && (row.plan.stop.is_none() || row.plan.sale == "no_lower");
        let left = num(&row.qty);
        let part = left < store::exits::ONE && sold > 0;
        if left == 0 || (part && (whole_only || part_stays(app, left, r))) {
            if buying(row) {
                return vec![];
            }
            if sold == 0 {
                return one(sold_elsewhere(app, row));
            }
            return one(finish(app, row));
        }
        let mine: Vec<&ExitSale> = row
            .sales
            .iter()
            .filter(|s| s.version == row.version)
            .collect();
        let began = ex.row(row.id, |l| l.began == Some(row.version));
        if mine.is_empty() && !began {
            // The program stopped before anything was sent: what set it off is old by now.
            let w = if row.sell_now {
                "The program restarted before your Sell now went, so nothing was sent. Watching again: press Sell now again if you still want to sell."
            } else {
                "The program restarted before the sale went, so nothing was sent. Watching again."
            };
            return one(back_on(app, row, w, row.sell_now));
        }
        if !mine.is_empty()
            && let Some(w) = refused_twice(app, row)
        {
            let w = format!("{name} refused the sale twice. {w}");
            return one(needs(app, row, &w));
        }
        if target && !mine.is_empty() {
            let Some(sold) = target_sold(app, row) else {
                let w = "The target's sale did not fill. Watching again.";
                return one(back_on(app, row, w, false));
            };
            let rest = if off {
                format!("{} left.", row.qty)
            } else if part {
                ex.row(row.id, |l| l.told.insert(TARGET_PART));
                part_left(app, row, &row.qty)
            } else {
                format!("{} left, still watched.", row.qty)
            };
            return one(back_on(app, row, &format!("{sold} {rest}"), true));
        }
        if off {
            return one(needs(
                app,
                row,
                &format!(
                    "Stops for real money were turned off while this was selling. {} left, and nothing sells by itself.",
                    shares(&row.qty)
                ),
            ));
        }
        if session_phase(now) == Phase::Closed || app.exit_halted(&row.symbol).is_some() {
            return vec![];
        }
        // One that the broker ended by itself at once would be sent again with every look.
        let last = mine.last().and_then(|s| {
            let o = app.order_row(row.book, &s.client_order_id);
            time(o.ok()??.sending_at.as_deref()?)
        });
        if last.is_some_and(|t| now >= t && (now - t).num_seconds() < FILL_FOR) {
            return vec![];
        }
        let side = if target {
            ExitSide::Target
        } else {
            ExitSide::Stop
        };
        self.sell(app, row, side, r, &words)
    }
}

/// The open rows of both books, brought up to their orders. None: they could not be read, which
/// is never "no stops", and is told.
fn open_rows<H: House>(app: &H, work: &mut Work) -> Option<Vec<ExitRow>> {
    let now = app.host.now();
    let at = stamp(now);
    let read = || -> anyhow::Result<Vec<ExitRow>> {
        let mut out = vec![];
        for book in BOOKS {
            for old in app.stops().exit_rows(book, None)? {
                let mut r = old.clone();
                if !open_refs(&r).is_empty() {
                    let new = app.stops().exit_follow(r.id, &exits::prices, &at)?;
                    let Some(new) = new.filter(|r| r.status.open()) else {
                        continue;
                    };
                    r = new;
                }
                app.exits().known().covered_since(&old, &r, now);
                out.push(r);
            }
        }
        Ok(out)
    };
    let fault = format!("{}_exits", app.flow().id);
    let got = app.fault(&fault).and_then(|()| read());
    let name = app.flow().name;
    let mut k = app.exits().known();
    match got {
        Ok(rows) => {
            if let Some((t, true)) = k.unread.take() {
                let w = format!(
                    "{name}: the stops could be read again after {} seconds. Watching again.",
                    (now - t).num_seconds()
                );
                drop(k);
                work.extend(tell(app, vec![w]));
            }
            Some(rows)
        }
        Err(_) => {
            let first = k.unread.is_none();
            k.unread.get_or_insert((now, true));
            drop(k);
            if first {
                let w = format!(
                    "{name}: the stops could not be read on this server, so NONE is watched now. Look at your positions."
                );
                work.extend(tell(app, vec![w]));
            }
            None
        }
    }
}

/// Says how a row is watched after a look, and tells its owner when no price has counted for a
/// minute, and when one does again.
fn watched<H: House>(
    app: &H,
    row: &ExitRow,
    p: &Priced,
    checked: bool,
    now: DateTime<Utc>,
) -> Work {
    let mut work = vec![];
    let ex = app.exits();
    let stop = row.prices.stop.as_deref();
    // The account has not answered: a price alone could not sell anything.
    let at = place_of(app, row.book, &row.account_key);
    let out = ex.known().accounts.get(&at).and_then(|a| a.out.clone());
    let out = out.filter(|(t, _)| (now - *t).num_seconds() >= TELL_AFTER);
    if checked {
        let bid = p.reading.as_ref().and_then(Reading::bid);
        let (back, keep) = ex.row(row.id, |l| {
            let back = l.dark.take().filter(|_| l.told.remove("dark"));
            l.told.remove("old");
            (l.checked_at, l.src) = (Some(now), Some(p.src));
            l.bid = bid.clone();
            (l.seen, l.watch_words) = match (&out, app.exit_halts_unread(&row.symbol)) {
                (Some((t, _)), _) => (
                    Seen::NotChecked,
                    format!(
                        "{} has not answered since {}: it could not sell",
                        app.flow().name,
                        clock(*t)
                    ),
                ),
                (None, Some(w)) => (Seen::Yes, format!("Watched by your server. {w}")),
                (None, None) => (Seen::Yes, "Watched by your server".into()),
            };
            let keep = l
                .kept_at
                .is_none_or(|t| (now - t).num_seconds() >= 30 || t > now);
            if keep {
                l.kept_at = Some(now);
            }
            (back, keep)
        });
        if keep {
            let at = stamp(now);
            let _ = app.stops().exit_checked(row.id, &at, bid.as_deref(), p.src);
        }
        if let Some(t) = back {
            let w = format!("prices are back after {}. Watching again.", clock(t));
            work.extend(tell(app, vec![line(app, row, &w)]));
        }
        return work;
    }
    let since = ex.row(row.id, |l| *l.dark.get_or_insert(now));
    let dark = (now - since).num_seconds() >= TELL_AFTER;
    ex.row(row.id, |l| {
        if dark || l.watch_words.is_empty() {
            l.seen = Seen::NotChecked;
            l.watch_words = format!("Not checked since {}: no fresh price", clock(since));
        }
    });
    let old = p.old.as_ref().zip(stop);
    if let Some((q, s)) = old.filter(|(q, s)| exits::old_under(q, s)) {
        let w = format!(
            "the last price, {} at {}, is under your stop of {s}, but it is too old to sell by. Nothing was sold. Look at it, and use Sell now if you want out.",
            price_text(q.bid.or(q.trade).unwrap_or(0.0)),
            q.quote_ms
                .max(q.trade_ms)
                .and_then(DateTime::from_timestamp_millis)
                .map_or("an unknown time".into(), day_time),
        );
        ex.row(row.id, |l| l.words = Some(capital(&w)));
        work.extend(tell_once(app, row, "old", &w));
    }
    if dark {
        let w = format!(
            "NOT checked since {}: no source has a fresh price. Your server cannot sell it by itself until one does.",
            clock(since)
        );
        work.extend(tell_once(app, row, "dark", &w));
    }
    work
}

pub(crate) fn capital(w: &str) -> String {
    let mut c = w.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// A stop hit and not sold: told once after ten seconds, and once after two minutes.
fn late<H: House>(app: &H, row: &ExitRow) -> Work {
    let mut work = vec![];
    let now = app.host.now();
    let live = app.exits().known().rows.get(&row.id).cloned();
    let Some((live, (at, side, words))) = live.and_then(|l| l.hit.clone().map(|h| (l, h))) else {
        return work;
    };
    // A target that does not fill goes back to being watched, and one with none left is sold:
    // nothing is wrong.
    if side == ExitSide::Target || live.held_back || num(&row.qty) == 0 {
        return work;
    }
    let sold: i128 = row
        .sales
        .iter()
        .filter(|s| s.version == row.version)
        .map(|s| num(&s.filled))
        .sum();
    let why = live
        .words
        .unwrap_or_else(|| "It is still being sold.".into());
    let age = (now - at).num_seconds();
    let so_far = format!("{} sold, {} left.", units_text(sold), row.qty);
    if age >= SLOW_AFTER {
        let w = format!(
            "{words} Not all sold after 2 minutes: {so_far} {why} Trying again every 30 seconds."
        );
        work.extend(tell_once(app, row, "slow", &w));
    } else if age >= FILL_FOR {
        let w = format!("{words} Not all sold yet: {so_far} {why}");
        work.extend(tell_once(app, row, "miss", &w));
    }
    work
}

/// The broker answered a sale of this night that it does not take the stock overnight: the same
/// sale would only be refused again before the day. Read from the orders, so a restart keeps it.
fn not_tonight<H: House>(app: &H, row: &ExitRow, now: DateTime<Utc>) -> Option<String> {
    if session_phase(now) != Phase::Night {
        return None;
    }
    let from = app.exits().row(row.id, |l| l.forgiven);
    let mut last = row.sales.iter().skip(from).rev().filter_map(|s| {
        let o = app.order_row(row.book, &s.client_order_id);
        o.ok().flatten().filter(|o| o.status != "not_sent")
    });
    let o = last.next().filter(|o| no_overnight(app, o))?;
    let sent = time(o.sending_at.as_deref()?)?;
    let tonight = session_phase(sent) == Phase::Night && (now - sent).num_hours() < 12;
    let day = next_words(now, |p| !matches!(p, Phase::Night | Phase::Closed));
    tonight.then(|| {
        format!(
            "{} does not take {} overnight, so it was NOT sold. It is tried again from {}.",
            app.flow().name,
            row.symbol,
            day.unwrap_or_else(|| "the next day session".into())
        )
    })
}

fn no_overnight<H: House>(app: &H, o: &SentRow) -> bool {
    o.status == "refused" && o.answer.as_deref().is_some_and(|w| app.not_overnight(w))
}

/// The line for its owner, the first time.
fn hold_until_day<H: House>(app: &H, row: &ExitRow, hit: &str, words: &str) -> Option<String> {
    let new = app.exits().row(row.id, |l| {
        (l.words, l.held_back) = (Some(words.to_string()), true);
        l.told.insert("overnight")
    });
    new.then(|| line(app, row, &format!("{hit} {words}")))
}

/// The order there now is what would be sent again: cancelling it would only lose its place.
fn same_again<H: House>(app: &H, row: &ExitRow, o: &SentRow, r: Option<&Reading>) -> bool {
    let left =
        num(o.order.qty.as_deref().unwrap_or("0")) - num(o.filled_qty.as_deref().unwrap_or("0"));
    let (plan, prices) = row.terms(row.sell_now);
    let qty = units_text(left.max(0));
    let next = exits::sale(app.host.now(), ExitSide::Stop, &plan, &prices, r, &qty);
    // At the market there is a price to be had: one not filled is cancelled and sent again.
    next.is_ok_and(|n| {
        n.limit.is_some()
            && n.limit.as_deref().and_then(units) == o.order.limit_price.as_deref().and_then(units)
            && n.session == o.order.session
    })
}

/// The broker's words when its last two answers were both a refusal, one given late included. A stop
/// counts its own since it was hit. A target is hit anew with each try, so it counts those close
/// together: one of long ago says nothing of this one.
fn refused_twice<H: House>(app: &H, row: &ExitRow) -> Option<String> {
    let from = app.exits().row(row.id, |l| l.forgiven);
    let side = row.firing?;
    let mine =
        |s: &&ExitSale| s.side == side && (side == ExitSide::Target || s.version == row.version);
    // An order that never went is no answer of the broker's, and one it does not take overnight
    // is no word on the day's.
    let mut last = row
        .sales
        .iter()
        .skip(from)
        .filter(mine)
        .rev()
        .filter_map(|s| {
            let o = app.order_row(row.book, &s.client_order_id);
            let o = o.ok().flatten()?;
            (o.status != "not_sent" && !no_overnight(app, &o)).then_some(o)
        });
    let no = |o: &SentRow| {
        o.status == "refused" || o.status == "sent" && o.state.as_deref() == Some("rejected")
    };
    let sent = |o: &SentRow| o.sending_at.as_deref().and_then(time);
    let (a, b) = (last.next()?, last.next()?);
    let near = sent(&a)
        .zip(sent(&b))
        .is_none_or(|(a, b)| (a - b).num_seconds() <= REFUSED_WITHIN);
    (no(&a) && no(&b) && (near || side == ExitSide::Stop)).then(|| match a.status.as_str() {
        "refused" => a.answer.clone().unwrap_or_default(),
        _ => "It gave no reason.".into(),
    })
}

/// A move of a row by this program; None when it changed meanwhile, which the next look sees, or
/// when the store refused it, which is logged.
fn to<H: House>(app: &H, row: &ExitRow, status: ExitStatus, words: &str) -> Option<ExitRow> {
    let at = stamp(app.host.now());
    let moved = app
        .stops()
        .exit_to(row.id, row.version, status, words, &exits::prices, &at);
    match moved {
        Ok(ExitMoved::Done(r)) => {
            log(app, &format!("{}: {words}", row.symbol));
            Some(*r)
        }
        Ok(ExitMoved::Refused(no)) => {
            log(app, &not_moved_words(row, status, &no));
            None
        }
        Err(e) => {
            let no = e.to_string();
            log(app, &not_moved_words(row, status, &no));
            None
        }
        Ok(ExitMoved::Lost(_) | ExitMoved::Unknown) => None,
    }
}

fn log<H: House>(app: &H, words: &str) {
    app.log(&format!("{} stop", app.flow().id), PEER, words);
}

fn not_moved_words(row: &ExitRow, to: ExitStatus, why: &str) -> String {
    let (from, to) = (row.status.word(), to.word());
    format!("{}: NOT moved from {from} to {to}. {why}", row.symbol)
}

fn needs<H: House>(app: &H, row: &ExitRow, words: &str) -> Option<JoinHandle<()>> {
    let r = to(app, row, ExitStatus::NeedsYou, words)?;
    app.exits().row(row.id, |l| {
        (l.hit, l.words, l.next_try) = (None, None, None);
    });
    needs_you(app, &r)
}

/// Tells of a row that needs its owner, once whatever restarts: the version told is kept.
fn needs_you<H: House>(app: &H, row: &ExitRow) -> Option<JoinHandle<()>> {
    let key = told_key(app, row.id);
    // Its unclear sale was read back since, or its owner sold: there is nothing left to do.
    if emptied(row)
        && let Some(w) = empty_words(app, row)
    {
        to(app, row, ExitStatus::Ended, &w)?;
        let _ = app.store().set_mark(&key, None);
        return tell(app, vec![line(app, row, &w)]);
    }
    let said = format!("{}", row.version);
    if app.store().mark(&key).ok().flatten().as_deref() == Some(said.as_str())
        || row.detail.is_empty()
    {
        return None;
    }
    let _ = app.store().set_mark(&key, Some(&said));
    tell(
        app,
        vec![line(app, row, &format!("NEEDS YOU. {}", row.detail))],
    )
}

fn back_on<H: House>(app: &H, row: &ExitRow, words: &str, say: bool) -> Option<JoinHandle<()>> {
    to(app, row, ExitStatus::On, words)?;
    // A refusal's wait stays.
    app.exits().row(row.id, |l| (l.hit, l.words) = (None, None));
    say.then(|| tell(app, vec![line(app, row, words)]))
        .flatten()
}

/// Tells its owner what their own sells took off a row: when each is over, and once a minute while
/// one still fills.
fn sold_by_hand<H: House>(app: &H, row: &ExitRow) -> Option<JoinHandle<()>> {
    let now = app.host.now();
    let cut = row.sold_by_hand();
    let minute = chrono::Duration::seconds(TELL_AFTER);
    let more = app.exits().row(row.id, |l| {
        // First seen in this run: what was sold long before it was told by the last one.
        let (told, at) = l.by_hand.unwrap_or_else(|| {
            let old =
                |t: &Option<String>| t.as_deref().and_then(time).is_none_or(|t| t < now - minute);
            let long = row.others.iter().filter(|o| old(&o.seen_at));
            (long.map(|o| num(&o.cut)).sum(), now - minute)
        });
        let due = cut > told && (!selling_by_hand(row) || now - at >= minute);
        l.by_hand = Some(if due { (cut, now) } else { (told, at) });
        due.then_some(cut - told)
    })?;
    let w = format!(
        "you sold {} of its shares, so this covers {} now.",
        units_text(more),
        shares(&row.qty)
    );
    tell(app, vec![line(app, row, &w)])
}

/// Tells its owner once that SELLs never answered hold shares this stop could not sell.
fn tell_lost<H: House>(app: &H, row: &ExitRow) -> Option<JoinHandle<()>> {
    let lost = exit_lost(app, row.book, row);
    if row.status != ExitStatus::On || lost.is_empty() {
        untold(app, row.id, &["lost"]);
        return None;
    }
    let covers = num(&row.qty);
    // Told only by a read of what is held.
    let held = app.exits().row(row.id, |l| l.held)?;
    let (_, w) = lost_words(&lost, covers, held.max(covers)).filter(|_| covers > 0)?;
    tell_once(app, row, "lost", &w)
}

fn sold_elsewhere<H: House>(app: &H, row: &ExitRow) -> Option<JoinHandle<()>> {
    let w = empty_words(app, row)?;
    to(app, row, ExitStatus::Ended, &w)?;
    tell(app, vec![line(app, row, &w)])
}

/// What some of a row's sales filled: the shares, and what they brought where every price is known.
fn filled_by<'a, H: House>(
    app: &H,
    row: &ExitRow,
    sales: impl Iterator<Item = &'a ExitSale>,
) -> (i128, Option<i128>) {
    let (mut qty, mut got) = (0i128, Some(0i128));
    for s in sales {
        let n = num(&s.filled);
        if n == 0 {
            continue;
        }
        let o = app.order_row(row.book, &s.client_order_id);
        let avg = o.ok().flatten().and_then(|o| o.row.filled_avg_price);
        let p = avg.as_deref().and_then(units);
        got = got.zip(p).map(|(g, p)| g + n * p / store::exits::ONE);
        qty += n;
    }
    (qty, got)
}

/// The average price of `qty` that brought `got`: to the cent, or to four decimals under a dollar.
fn average(qty: i128, got: i128) -> String {
    let one = store::exits::ONE;
    let p = got * one / qty.max(1);
    let step = if p < one { one / 10_000 } else { one / 100 };
    price_text(((p + step / 2) / step * step) as f64 / 1e9)
}

/// " at 9.55", or nothing where a price is not known.
fn at_average(qty: i128, got: Option<i128>) -> String {
    let got = got.filter(|_| qty > 0);
    got.map_or(String::new(), |g| format!(" at {}", average(qty, g)))
}

/// What the target's sale filled before it was over. None: nothing.
fn target_sold<H: House>(app: &H, row: &ExitRow) -> Option<String> {
    let mine = row.sales.iter().filter(|s| s.version == row.version);
    let (qty, got) = filled_by(app, row, mine);
    let of = shares(&units_text(qty + num(&row.qty)));
    (qty > 0).then(|| {
        let at = at_average(qty, got);
        format!("The target sold {} of {of}{at}.", units_text(qty))
    })
}

/// "Sold 100 shares at 9.55 for $955.00, $45.00 less than you paid."
fn sold_words<H: House>(app: &H, row: &ExitRow) -> String {
    let (qty, got) = filled_by(app, row, row.sales.iter());
    let mut w = format!("Sold {}{}", shares(&units_text(qty)), at_average(qty, got));
    let money = |n: i128| crate::broker::dollars_words(&units_text(n));
    if let Some(got) = got.filter(|_| qty > 0) {
        w += &format!(" for {}", money(got));
        if let Some(e) = row.entry.as_deref().and_then(units) {
            let paid = qty * e / store::exits::ONE;
            w += &match got - paid {
                0 => ", what you paid".to_string(),
                n if n > 0 => format!(", {} more than you paid", money(n)),
                n => format!(", {} less than you paid", money(-n)),
            };
        }
    }
    w += ".";
    if num(&row.qty) > 0 {
        w += &format!(
            " {} of a share is left and is not watched any more.",
            row.qty
        );
        if let Some(least) = app.part_from() {
            w += &format!(" {}", part_rule(app, least));
        }
    }
    w
}

fn finish<H: House>(app: &H, row: &ExitRow) -> Option<JoinHandle<()>> {
    let hit = app.exits().row(row.id, |l| l.hit.clone());
    let why = hit.map_or(String::new(), |(_, _, w)| format!("{w} "));
    let w = format!("{why}{}", sold_words(app, row));
    to(app, row, ExitStatus::Sold, &w)?;
    tell(app, vec![line(app, row, &w)])
}

/// Starts one try to sell a row on a task of its own; None while one is under way.
fn sell_row<H: House>(
    app: &H,
    row: &ExitRow,
    side: ExitSide,
    words: &str,
) -> Option<JoinHandle<()>> {
    let busy = Busy::take(app, row.id)?;
    let (app, row, words) = (app.clone(), row.clone(), words.to_string());
    Some(tokio::spawn(async move {
        let _busy = busy;
        let Some(row) = before_sale(&app, row).await else {
            return;
        };
        let price: ExitPrice = {
            let (app, row) = (app.clone(), row.clone());
            Arc::new(move |qty| {
                let (app, row) = (app.clone(), row.clone());
                Box::pin(async move {
                    let o = app.exit_terms(&row, side, &qty).await?;
                    let part = app.part_from().is_some() && num(&o.qty) < store::exits::ONE;
                    let read = if part {
                        app.exit_price_now(&row.symbol).await
                    } else {
                        None
                    };
                    let price = read.map(|(r, _)| r.about());
                    one_order(&app, o, price.as_deref()).map_err(|(w, _)| w)
                })
            })
        };
        let ask = ExitAsk {
            id: row.id,
            version: row.version,
            target: side == ExitSide::Target,
            words: words.clone(),
            account: app.account(row.book, &row.account_key),
        };
        let sold = crate::broker::sell_for_exit(
            &app.app(),
            app.flow(),
            app.turns(),
            app.broker(),
            app.holds(),
            mode_of(row.book),
            ask,
            price,
        )
        .await;
        if let Some(h) = after_sale(&app, &row, side, &words, sold) {
            let _ = h.await;
        }
    }))
}

/// The account read at the first hit, unless it was read a moment ago: a split, or shares sold
/// elsewhere, must show before a stop sells by a price they changed, and the sale's own turn does
/// not look for a split. None: the row changed, or the account did not read or is still being
/// read, and a later look tries again. Its owner's Sell now goes by no price of the row's, so
/// waits for neither.
async fn before_sale<H: House>(app: &H, row: ExitRow) -> Option<ExitRow> {
    let place = place_of(app, row.book, &row.account_key);
    // One under way is waited for: it may be the one that shows a split.
    for _ in 0..25 {
        if !app.exits().known().reading.contains(&place) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let now = app.host.now();
    let last = || app.exits().known().account(&place).at;
    let at = last();
    let unseen = app.exits().row(row.id, |l| l.unseen);
    if !unseen && at.is_some_and(|t| now >= t && (now - t).num_seconds() <= ACCOUNT_FRESH) {
        return Some(row);
    }
    if row.sell_now {
        return Some(row);
    }
    if let Some(h) = read_book(app, &place, Ask::BeforeSale).await {
        let _ = h.await;
    }
    let read = last();
    if read.is_none_or(|t| t < now) {
        let later = Some(app.host.now() + chrono::Duration::seconds(HELD_UP_FOR));
        // One that still runs has not failed: the next look goes on waiting for it.
        let runs = app.exits().known().reading.contains(&place);
        let (next, w) = match app.shut(row.book) {
            Some(w) => (later, format!("It cannot sell now. {w}.")),
            None if runs => {
                let w = "The account is still being read, so nothing was sent yet.";
                (None, w.into())
            }
            None => {
                let w = "The account could not be read, so nothing was sent. Trying again.";
                (later, w.into())
            }
        };
        let ex = app.exits();
        ex.row(row.id, |l| (l.next_try, l.words) = (next, Some(w)));
        return None;
    }
    let new = app.stops().exit_row(row.id).ok().flatten()?;
    (new.version == row.version && new.status == row.status).then_some(new)
}

fn after_sale<H: House>(
    app: &H,
    row: &ExitRow,
    side: ExitSide,
    words: &str,
    sold: ExitSold,
) -> Option<JoinHandle<()>> {
    let now = app.host.now();
    let ex = app.exits();
    let said = format!("{}: {:?}: {}", row.symbol, sold.did, sold.words);
    log(app, &said);
    let wait = |s: i64| Some(now + chrono::Duration::seconds(s));
    let (next, said) = match sold.did {
        ExitDid::Sent => (None, None),
        ExitDid::Refused => (wait(FILL_FOR), Some(sold.words.clone())),
        ExitDid::NoneFree => (wait(SLOW_EVERY), Some(sold.words.clone())),
        // Two reads settle it, and the row then ends and says so.
        ExitDid::NoneHeld => {
            let at = place_of(app, row.book, &row.account_key);
            ex.known().account(&at).soon = Some(now);
            (wait(FILL_FOR), Some(sold.words.clone()))
        }
        ExitDid::Unread | ExitDid::OtherAccount => (wait(FILL_FOR), Some(sold.words.clone())),
        ExitDid::NotSent => (wait(FILL_FOR), Some(sold.words.clone())),
        ExitDid::Settling => (wait(HELD_UP_FOR), Some(sold.words.clone())),
        ExitDid::Unclear | ExitDid::Wait | ExitDid::Changed => (None, Some(sold.words.clone())),
    };
    ex.row(row.id, |l| (l.next_try, l.words) = (next, said));
    // What a target sold before this stop took over comes first.
    let mut lines = std::mem::take(&mut ex.known().say);
    if sold.did == ExitDid::Refused
        && let Some(new) = app.stops().exit_row(row.id).ok().flatten()
        && let Some(w) = not_tonight(app, &new, now)
    {
        lines.extend(hold_until_day(app, &new, words, &w));
    }
    if !sold.cancelled.is_empty() {
        lines.push(line(
            app,
            row,
            &format!(
                "cancelled {} so this sale could go.",
                sold.cancelled.join(" and ")
            ),
        ));
    }
    if sold.did == ExitDid::Sent {
        let target = side == ExitSide::Target;
        let first = ex.row(row.id, |l| {
            if !target {
                return l.told.insert("sent");
            }
            let again = chrono::Duration::seconds(TARGET_TOLD_EVERY);
            let due = l.target_told.is_none_or(|t| now - t >= again);
            if due {
                l.target_told = Some(now);
            }
            due
        });
        let qty = sold.qty.as_deref().unwrap_or(&row.free);
        if first {
            lines.push(line(app, row, &format!("{words} Selling {}.", shares(qty))));
        }
        if let Some(left) = &sold.left
            && ex.row(row.id, |l| {
                l.told
                    .insert(if target { "left at target" } else { "left" })
            })
        {
            let (by, hold) = match &left.by {
                Some((names, hold)) => (names.as_str(), *hold),
                None => ("an order made outside JZ Terminal", "holds"),
            };
            let w = format!("{} not sold: {by} {hold} them.", shares(&left.qty));
            lines.push(line(app, row, &w));
        }
    }
    if sold.did == ExitDid::NoneFree && ex.row(row.id, |l| l.told.insert("none free")) {
        lines.push(line(app, row, &format!("{words} NOT sold. {}", sold.words)));
    }
    tell(app, lines)
}

/// Stop selling, carried on until the sale at the broker is over.
fn stopping<H: House>(app: &H, row: &ExitRow) -> Option<JoinHandle<()>> {
    let now = app.host.now();
    if app.exits().known().busy.contains(&row.id) {
        return None;
    }
    if unsettled(row).is_none() && !buying(row) {
        let r = stopped(app, row)?;
        return tell(app, vec![line(app, &r, &r.detail)]);
    }
    let due = app.exits().row(row.id, |l| {
        let due = l
            .next_try
            .is_none_or(|t| t <= now || t > now + chrono::Duration::hours(1));
        if due {
            l.next_try = Some(now + chrono::Duration::seconds(FILL_FOR));
        }
        due
    });
    due.then(|| take_down(app, row)).flatten()
}

/// Cancels a row's own sale and waits until it is over, what it filled counted. The next look
/// goes on from there: a target's row is watched again, or closed.
fn take_down<H: House>(app: &H, row: &ExitRow) -> Option<JoinHandle<()>> {
    let busy = Busy::take(app, row.id)?;
    let (app, row) = (app.clone(), row.clone());
    Some(tokio::spawn(async move {
        let _busy = busy;
        if let Err(o) = end_sales(&app, &row).await {
            let next = app.host.now() + chrono::Duration::seconds(HELD_UP_FOR);
            app.exits().row(row.id, |l| {
                (l.words, l.next_try) = (Some(o.words), Some(next));
            });
        }
    }))
}

async fn end_sales<H: House>(app: &H, row: &ExitRow) -> Result<ExitNow, ExitSold> {
    crate::broker::end_exit_sales(
        &app.app(),
        app.flow(),
        app.turns(),
        app.broker(),
        app.holds(),
        mode_of(row.book),
        row.id,
        app.account(row.book, &row.account_key),
    )
    .await
}

/// The owner's Sell now on an on row, or on one already selling: decided on `version`, begun at
/// once. Err: why nothing was begun.
pub fn sell_now<H: House>(app: &H, id: i64, version: i64) -> Result<ExitRow, String> {
    let now = app.host.now();
    if session_phase(now) == Phase::Closed {
        return Err(format!(
            "The market is closed: nothing can be sold until trading opens {}.",
            opens_words(now)
        ));
    }
    let words = format!("You pressed Sell now at {}.", clock(now));
    let moved = app
        .stops()
        .exit_sell_now(id, version, &words, &stamp(now))
        .map_err(|e| format!("The stop could not be read: {e}."))?;
    let ExitMoved::Done(row) = moved else {
        return Err(not_moved(moved));
    };
    app.exits().row(id, |l| {
        l.hit = Some((now, ExitSide::Stop, words.clone()));
        (l.began, l.next_try, l.words) = (Some(row.version), None, None);
        l.told.clear();
    });
    // With a try under way the next look begins it.
    let _ = sell_row(app, &row, ExitSide::Stop, &words);
    Ok(*row)
}

/// The owner's Stop selling: nothing more is sent from here on, the sale at the broker is cancelled
/// and confirmed over, and the row ends. Left as needs_you, with words, while one may still sell.
pub async fn stop_selling<H: House>(app: &H, id: i64, version: i64) -> Result<ExitRow, String> {
    let (row, _) = stop_sale(app, id, version).await?;
    Ok(row)
}

/// The same, and whether it closed the row itself: a look that did has told of it.
async fn stop_sale<H: House>(app: &H, id: i64, version: i64) -> Result<(ExitRow, bool), String> {
    let row = app
        .stops()
        .exit_row(id)
        .map_err(|e| format!("The stop could not be read: {e}."))?
        .ok_or("There is no such stop.")?;
    if row.status != ExitStatus::Selling || row.version != version {
        return Err(not_moved(ExitMoved::Lost(Box::new(row))));
    }
    let at = |app: &H| stamp(app.host.now());
    let move_to = |row: &ExitRow, to, words: &str| {
        app.stops()
            .exit_to(row.id, row.version, to, words, &exits::prices, &at(app))
            .map_err(|e| format!("The stop could not be kept: {e}."))
    };
    let row = match move_to(&row, ExitStatus::NeedsYou, &stopped_words(app))? {
        ExitMoved::Done(r) => *r,
        other => return Err(not_moved(other)),
    };
    let key = told_key(app, id);
    let _ = app.store().set_mark(&key, Some(&row.version.to_string()));
    app.exits()
        .row(id, |l| (l.hit, l.words, l.next_try) = (None, None, None));
    if let Err(o) = end_sales(app, &row).await {
        let w = format!(
            "You stopped the sale, but one may still go through. {}",
            o.words
        );
        app.exits().row(id, |l| l.words = Some(w));
        return Ok((row, false));
    }
    let row = app.stops().exit_row(id).ok().flatten().unwrap_or(row);
    // The next look may have ended it first.
    Ok(match stopped(app, &row) {
        Some(r) => (r, true),
        None => (row, false),
    })
}

/// What became of the rows `end_named` was given.
pub(crate) struct Over {
    /// Those that are over now, whatever ended them.
    pub ended: Vec<i64>,
    /// Those of them whose sale under way sold something, as the screen reads them.
    pub sold: Vec<Value>,
}

/// Ends the rows of `ids` before their broker stops being asked for anything: none of them could
/// sell from then on. A sale of one is cancelled first, while that can still be asked, and how it
/// ended is told. One that may still sell is not ended, and says so.
pub(crate) async fn end_named<H: House>(app: &H, book: Book, ids: &[i64], words: &str) -> Over {
    let read = |id: i64| {
        let row = app.stops().exit_row(id).ok().flatten();
        row.filter(|r| r.book == book)
    };
    let ids: BTreeSet<i64> = ids.iter().copied().collect();
    let before: Vec<ExitRow> = ids.iter().filter_map(|id| read(*id)).collect();
    let mut lines = vec![];
    // One can be hit meanwhile: its new sale is ended too.
    for _ in 0..3 {
        let rows = || {
            let mut rows = app.stops().exit_rows(book, None).unwrap_or_default();
            rows.retain(|r| ids.contains(&r.id));
            rows
        };
        for r in rows().iter().filter(|r| r.status == ExitStatus::Selling) {
            if let Ok((r, true)) = stop_sale(app, r.id, r.version).await {
                lines.push(line(app, &r, &r.detail));
            }
        }
        let mut rest = rows();
        rest.retain(|r| unsettled(r).is_none());
        if rest.is_empty() {
            break;
        }
        // Where its shares went says more than the switch.
        for r in rest.iter().filter(|r| emptied(r)) {
            if let Some(w) = empty_words(app, r)
                && to(app, r, ExitStatus::Ended, &w).is_some()
            {
                lines.push(line(app, r, &w));
            }
        }
        let rest: Vec<i64> = rest.iter().map(|r| r.id).collect();
        let at = stamp(app.host.now());
        let _ = app.stops().exits_off(book, &rest, words, &at);
    }
    // Not waited for: the switch goes off at once.
    drop(tell(app, lines));
    let now = before.iter().filter_map(|b| Some((b, read(b.id)?)));
    let over: Vec<_> = now.filter(|(_, r)| !r.status.open()).collect();
    Over {
        ended: over.iter().map(|(_, r)| r.id).collect(),
        sold: over
            .iter()
            .filter_map(|(b, r)| sold_json(app, b, r))
            .collect(),
    }
}

/// What the last sale of a row that is over sold, if it was still under way at `before`, or had
/// just ended.
fn sold_json<H: House>(app: &H, before: &ExitRow, row: &ExitRow) -> Option<Value> {
    let filled = |r: &ExitRow| -> i128 { r.sales.iter().map(|s| num(&s.filled)).sum() };
    let mut going = before.sales.iter().filter(|s| s.version == before.version);
    let going = before.status == ExitStatus::Selling && going.any(|s| num(&s.filled) > 0);
    if !going && before.status != ExitStatus::Sold && filled(row) <= filled(before) {
        return None;
    }
    let last = row.sales.iter().map(|s| s.version).max()?;
    let sales = row.sales.iter().filter(|s| s.version == last);
    let (qty, got) = filled_by(app, row, sales);
    (qty > 0).then(|| {
        json!({
            "id": row.id,
            "symbol": row.symbol,
            "account": app.account(row.book, &row.account_key),
            "qty": units_text(qty),
            "price": got.map(|g| average(qty, g)),
            "left": row.qty,
            "words": row.detail,
        })
    })
}

fn stopped<H: House>(app: &H, row: &ExitRow) -> Option<ExitRow> {
    let words = if num(&row.qty) == 0 {
        empty_words(app, row).unwrap_or_else(|| sold_words(app, row))
    } else {
        // Stopping it made the row's next version.
        let sales = row.sales.iter().filter(|s| s.version + 1 == row.version);
        let (qty, got) = filled_by(app, row, sales);
        let sold = match qty {
            0 => String::new(),
            n => format!(" Sold {}{}.", shares(&units_text(n)), at_average(n, got)),
        };
        format!(
            "You stopped the sale.{sold} {} left, with no stop.",
            shares(&row.qty)
        )
    };
    to(app, row, ExitStatus::Ended, &words)
}

/// A row that needs its owner put back on by them, with new readings.
pub fn resume<H: House>(app: &H, id: i64, version: i64) -> Result<ExitRow, String> {
    let read = app.stops().exit_row(id);
    let row = read
        .map_err(|e| format!("The stop could not be read: {e}."))?
        .ok_or("There is no such stop.")?;
    if row.status != ExitStatus::NeedsYou {
        return Err(not_moved(ExitMoved::Lost(Box::new(row))));
    }
    if row.book == Book::Live && !exits_live_on(app) {
        return Err(
            "Stops for real money are off, so this could not sell. Turn them on in Setup first."
                .into(),
        );
    }
    if let Some(s) = unsettled(&row) {
        let o = app.order_row(row.book, &s.client_order_id);
        let lost = o.ok().flatten().filter(|o| o.status == "unclear");
        let name = app.flow().name;
        let lost = lost.as_slice();
        return Err(match lost_names(lost) {
            Some((names, _)) => format!(
                "{name} has not said how its last sale ended: {names}.{}",
                checking(app, row.book, lost, "you can press Resume")
            ),
            None => format!("{name} has not said how its last sale ended yet."),
        });
    }
    let at = stamp(app.host.now());
    let moved = app
        .stops()
        .exit_to(id, version, ExitStatus::On, "", &exits::prices, &at)
        .map_err(|e| format!("The stop could not be kept: {e}."))?;
    match moved {
        ExitMoved::Done(r) => {
            let live = Live {
                forgiven: r.sales.len(),
                unseen: true,
                ..Default::default()
            };
            app.exits().known().rows.insert(id, live);
            Ok(*r)
        }
        other => Err(not_moved(other)),
    }
}

/// When its Send took an order.
fn sent_at(o: &SentRow) -> Option<DateTime<Utc>> {
    time(o.sending_at.as_ref().unwrap_or(&o.created_at))
}

/// An unanswered SELL to ask for now.
struct Due {
    o: SentRow,
    /// Its day is over, so it cannot work any more.
    over: bool,
    /// One more "no such order" lets it go.
    frees: bool,
    /// It was let go: asked for only in case it turns up.
    freed: bool,
    /// The shares that left the account, for its owner, when it is let go.
    left: Option<String>,
}

/// Asks for the unanswered SELLs of stocks, with a stop on the stock or none. One that the broker
/// has said for five minutes it does not have, or twice once its day is over, never got there: it
/// holds no shares from then on, and is asked for until its day is over in case it turns up.
/// Anything else it says, and no answer, leaves the order as it is; so does a row that kept no
/// account to ask in.
fn let_go<H: House>(app: &H) -> Work {
    let now = app.host.now();
    let mut lost: BTreeMap<Place, Vec<Due>> = BTreeMap::new();
    let rows = |book| app.order_rows(book, "unclear").unwrap_or_default();
    let unclear = BOOKS
        .into_iter()
        .flat_map(|b| rows(b).into_iter().map(move |o| (b, o)));
    for (book, o) in unclear.chain(freed(app, now)) {
        if !sells_stock(&o) || key_of(&o).is_empty() {
            continue;
        }
        let over = |t| sent_at(&o).is_some_and(|s| day_over(s, t));
        let freed = o.status == "not_sent";
        let mut k = app.exits().known();
        let new = Gone {
            next: now,
            since: None,
            but: None,
        };
        let g = k.gone.entry((book, o.id)).or_insert(new);
        // Twice after its day is over means both of them after it.
        g.since = g.since.filter(|t| over(*t) == over(now));
        if now < g.next {
            continue;
        }
        let again = if freed { GONE_AGAIN } else { GONE_RETRY };
        g.next = now + chrono::Duration::seconds(again);
        let due = Due {
            over: over(now),
            frees: !freed && g.since.is_some_and(|t| now >= t + gone_for(over(now))),
            freed,
            left: None,
            o,
        };
        drop(k);
        let at = place_of(app, book, key_of(&due.o));
        lost.entry(at).or_default().push(due);
    }
    let ask = |(at, due)| tokio::spawn(ask_gone(app.clone(), at, due));
    lost.into_iter().map(ask).collect()
}

/// The SELLs let go whose day is not over.
fn freed<H: House>(app: &H, now: DateTime<Utc>) -> Vec<(Book, SentRow)> {
    let asked = |o: &SentRow| sent_at(o).is_some_and(|s| !day_over(s, now));
    if app.exits().known().freed.is_none() {
        let mut all = vec![];
        for book in BOOKS {
            let Ok(rows) = app.order_rows(book, "not_sent") else {
                return vec![];
            };
            let ours = |o: &SentRow| {
                o.answer
                    .as_deref()
                    .is_some_and(|a| a.starts_with(&no_such(app)))
            };
            all.extend(rows.into_iter().filter(ours).map(|o| (book, o)));
        }
        app.exits().known().freed = Some(all);
    }
    let mut k = app.exits().known();
    let all = k.freed.get_or_insert_default();
    all.retain(|(_, o)| asked(o));
    all.clone()
}

fn gone_for(over: bool) -> chrono::Duration {
    chrono::Duration::seconds(if over { GONE_AGAIN } else { GONE_FOR })
}

/// Looks for a SELL that the broker says it does not have where else it would show: among the open
/// orders, and in the shares held. Err: that did not read, or as many shares are gone; for its
/// owner.
fn elsewhere<H: House>(
    app: &H,
    book: Book,
    account: &dyn Reader,
    due: &mut Due,
) -> Result<Option<RemoteOrder>, String> {
    let of = &due.o.order;
    let unread = |_| NO_ANSWER.to_string();
    let open = account.open().map_err(unread)?;
    if let Some(x) = open.into_iter().find(|x| x.client_ref == of.client_ref) {
        return Ok(Some(x));
    }
    match left(app, book, account, &due.o)? {
        Some((true, w)) => Err(format!(
            "{w}, so it may have sold: it holds its shares until its day is over."
        )),
        part => {
            due.left = part.map(|(_, w)| w);
            Ok(None)
        }
    }
}

const NOT_COMPARED: &str = "it is not known whether its shares left the account";

/// "40 shares of SPY left the account since", past what the ticket's other orders sold, and whether
/// that is as many as this SELL is for. None: all are there. Err: that did not read.
fn left<H: House>(
    app: &H,
    book: Book,
    account: &dyn Reader,
    o: &SentRow,
) -> Result<Option<(bool, String)>, String> {
    let of = &o.order;
    let unread = |_| NO_ANSWER.to_string();
    let (st, mode) = (app.holds(), mode_of(book));
    let before = app.store().mark(&before_key(app.flow(), &of.client_ref));
    let Some(before) = before.ok().flatten().and_then(|b| b.parse::<i128>().ok()) else {
        return Ok(Some((false, NOT_COMPARED.into())));
    };
    let sent = || st.with(mode, "sent").map_err(|_| NO_ANSWER.to_string());
    // No ticket may be open to read what they filled.
    for r in sent()?.iter().filter(|r| r.unresolved()) {
        if r.order.symbol == of.symbol
            && r.order.account == of.account
            && let Some(x) = account.order(&r.order.client_ref).map_err(unread)?
        {
            keep_order(app, book, &x, &stamp(app.host.now()));
        }
    }
    let shares_now = account.shares().map_err(unread)?;
    let p = shares_now.iter().find(|p| p.symbol == of.symbol && p.long);
    let held = p.map_or(Some(0), |p| units(&p.qty)).ok_or(NO_ANSWER)?;
    let fewer = before - unfilled(held, &sent()?, &o.row);
    let all = fewer >= of.qty.as_deref().map_or(1, num);
    let n = shares(&units_text(fewer));
    let w = || format!("{n} of {} left the account since", of.symbol);
    Ok((fewer > 0).then(|| (all, w())))
}

/// Lets a SELL go that never got to the broker, and gives the line for its owner.
fn set_free<H: House>(app: &H, book: Book, due: &Due, at: &str) -> Option<String> {
    let o = &due.o;
    let (asked, after) = match due.over {
        true => ("asked twice", " after its day was over"),
        false => ("asked for 5 minutes", ""),
    };
    let none = no_such(app);
    let yet = |w| format!(" Yet {w}: look at {}.", app.flow().name);
    let yet = due.left.as_ref().map(yet);
    let sold = yet.as_deref().unwrap_or(" Nothing was sold.");
    let kept = format!("{none}, {asked}{after}: it never got there.{sold}");
    if !matches!(app.never_sent(book, o.id, &kept, at), Ok(true)) {
        return None;
    }
    if let Some(all) = &mut app.exits().known().freed {
        let mut o = o.clone();
        o.row.status = "not_sent".into();
        all.push((book, o));
    }
    let the = the_sell(o);
    let yet = yet.unwrap_or_default();
    let w = format!("{none}, {asked}: {the} never reached it. It holds no shares now.{yet}");
    for r in own_stops(app, book, o) {
        if r.status == ExitStatus::NeedsYou {
            let w = format!("{w} Press Resume to have your stop watched again.");
            app.exits().row(r.id, |l| l.words = Some(w));
        }
    }
    Some(sell_line(app, book, o, &w))
}

/// Puts a SELL that was let go back as what the broker says it is, and gives the line for its owner.
fn turned_up<H: House>(
    app: &H,
    book: Book,
    o: &SentRow,
    x: &RemoteOrder,
    at: &str,
) -> Option<String> {
    let back = app.stops().exit_turned_up(book, &o.order.client_ref).ok()?;
    if let Some(all) = &mut app.exits().known().freed {
        all.retain(|(b, f)| (*b, f.id) != (book, o.id));
    }
    if !back {
        return None;
    }
    keep_order(app, book, x, at);
    let sold = num(&x.filled_qty);
    let price = x.filled_avg_price.as_deref().and_then(units);
    let price = price.map_or(String::new(), |p| {
        format!(" at {}", price_text(p as f64 / 1e9))
    });
    let sold_words = format!("it sold {}{price}", shares(&x.filled_qty));
    let is = match (sold > 0, order_over(&x.state)) {
        (true, true) => sold_words,
        (true, false) => format!("{sold_words} so far and is still working"),
        (false, true) => format!("it ended as {} and sold nothing", x.state),
        (false, false) => "it is working now and holds its shares again".into(),
    };
    let mut w = format!("{} has {} after all: {is}.", app.flow().name, the_sell(o));
    let sym = &o.order.symbol;
    let since = |r: &SentRow| {
        sells_stock(r)
            && r.order.symbol == *sym
            && r.id != o.id
            && key_of(r) == key_of(o)
            && sent_at(r) > sent_at(o)
    };
    let mut went = ["sending", "sent", "unclear"].into_iter();
    if went.any(|s| {
        app.order_rows(book, s)
            .unwrap_or_default()
            .iter()
            .any(since)
    }) {
        w += &format!(" Another SELL of {sym} went out since: look at both.");
    }
    for r in own_stops(app, book, o) {
        app.exits().row(r.id, |l| l.words = Some(w.clone()));
    }
    Some(sell_line(app, book, o, &w))
}

/// How a kept answer of a SELL let go begins.
fn no_such<H: House>(app: &H) -> String {
    format!("{} has no such order", app.flow().name)
}

/// "the SELL of 40 from Dec 4"
fn the_sell(o: &SentRow) -> String {
    let names = lost_names(std::slice::from_ref(o)).unwrap_or_default().0;
    names.replacen("an unanswered", "the", 1)
}

/// The open stops whose own sale it was.
fn own_stops<H: House>(app: &H, book: Book, o: &SentRow) -> Vec<ExitRow> {
    let mut rows = app.stops().exit_rows(book, None).unwrap_or_default();
    rows.retain(|r| {
        let mut own = r.sales.iter();
        own.any(|s| s.client_order_id == o.order.client_ref)
    });
    rows
}

/// Logs what is said of a SELL and gives it as a line for its owner.
fn sell_line<H: House>(app: &H, book: Book, o: &SentRow, w: &str) -> String {
    let sym = &o.order.symbol;
    log(app, &format!("{sym}: {w}"));
    let at = place_of(app, book, key_of(o));
    format!("{}, {sym}: {w}", place_name(app, &at))
}

async fn ask_gone<H: House>(app: H, at: Place, due: Vec<Due>) {
    let (a, book) = (app.clone(), at.book);
    let read = tokio::task::spawn_blocking(move || {
        let none = |_| NO_ANSWER.to_string();
        let account = a.reader(&at, Purpose::Look).map_err(none);
        let account = account.and_then(|x| match x.key() {
            Ok(key) => Ok((x, key)),
            Err(_) => Err(NO_ANSWER.to_string()),
        });
        let ask = |d: &mut Due| {
            let (account, key) = account.as_ref().map_err(String::clone)?;
            // Another account's "no such order" says nothing of this one's.
            if key_of(&d.o) != key {
                return Err(OTHER_KEYS.to_string());
            }
            match account.order(&d.o.order.client_ref).map_err(none)? {
                None if d.frees && !d.over => elsewhere(&a, book, &**account, d),
                // It cannot sell any more, so that changes only what is said.
                None if d.frees => {
                    let gone = left(&a, book, &**account, &d.o);
                    let gone = gone.unwrap_or(Some((false, NOT_COMPARED.into())));
                    d.left = gone.map(|(_, w)| w);
                    Ok(None)
                }
                said => Ok(said),
            }
        };
        let said = |mut d| (ask(&mut d), d);
        due.into_iter().map(said).collect::<Vec<_>>()
    });
    let now = app.host.now();
    let mut lines = vec![];
    for (said, d) in read.await.unwrap_or_default() {
        let at = stamp(now);
        let (o, over) = (&d.o, d.over);
        let it = (book, o.id);
        match said {
            Err(w) => {
                if let Some(g) = app.exits().known().gone.get_mut(&it) {
                    g.but = Some(w);
                }
            }
            Ok(Some(x)) if d.freed => lines.extend(turned_up(&app, book, o, &x, &at)),
            Ok(Some(x)) => {
                app.exits().known().gone.remove(&it);
                keep_order(&app, book, &x, &at);
            }
            Ok(None) if d.freed => {}
            Ok(None) if !d.frees => {
                let mut k = app.exits().known();
                if let Some(g) = k.gone.get_mut(&it) {
                    let free = *g.since.get_or_insert(now) + gone_for(over);
                    g.next = if over { free } else { g.next.min(free) };
                    g.but = None;
                }
            }
            Ok(None) => {
                if let Some(l) = set_free(&app, book, &d, &at) {
                    app.exits().known().gone.remove(&it);
                    lines.push(l);
                }
            }
        }
    }
    if let Some(h) = tell(&app, lines) {
        let _ = h.await;
    }
}

/// What one read of an account said.
struct AccountRead {
    key: String,
    open: Vec<RemoteOrder>,
    /// None: only the orders were asked for.
    positions: Option<Vec<Position>>,
    /// Orders read alone, since the open list did not have them.
    alone: Vec<RemoteOrder>,
    /// The orders it got to.
    asked: usize,
}

/// Reads the account when it is time: whole once a minute, the open orders every few seconds
/// while a buy or sale works. The look goes on without one that takes longer than `within`.
async fn read_if_due<H: House>(app: &H, at: Place, rows: Vec<ExitRow>, within: Duration) -> Work {
    let now = app.host.now();
    let closed = session_phase(now) == Phase::Closed;
    let past = |t: Option<DateTime<Utc>>, s: i64| {
        t.is_none_or(|t| now < t || (now - t).num_seconds() >= s)
    };
    let mut working = false;
    let mut unclear = false;
    for r in &rows {
        for cid in open_refs(r) {
            match app.order_row(at.book, &cid) {
                Ok(Some(o)) if o.status == "unclear" => {
                    let theirs = r.others.iter().any(|x| x.client_order_id == cid);
                    let sent = o.sending_at.as_deref().and_then(time);
                    unclear |= !theirs || !past(sent, UNCLEAR_LONG);
                }
                Ok(Some(o)) if o.status == "sent" => working = true,
                _ => {}
            }
        }
    }
    let (whole, orders) = {
        let mut k = app.exits().known();
        let a = k.account(&at);
        let whole = past(a.tried, ACCOUNT_EVERY) && (!closed || working || unclear)
            || a.key.is_none() && past(a.tried, UNCLEAR_EVERY)
            || a.soon.is_some_and(|t| now >= t);
        let orders = working && !closed && past(a.orders_at, ORDERS_EVERY)
            || unclear && past(a.unclear_at, UNCLEAR_EVERY);
        (whole, orders)
    };
    if !whole && !orders {
        return vec![];
    }
    let a = app.clone();
    let mut h = tokio::spawn(async move {
        let ask = if whole { Ask::Whole } else { Ask::Orders };
        if let Some(h) = read_book(&a, &at, ask).await {
            let _ = h.await;
        }
    });
    match tokio::time::timeout(within, &mut h).await {
        Ok(_) => vec![],
        Err(_) => vec![h],
    }
}

/// The client ids of a row's buys and sales, and of its owner's own sells, that may still move.
fn open_refs(r: &ExitRow) -> Vec<String> {
    let open = |s: ExitOrderState| s != ExitOrderState::Settled;
    let buys = r.buys.iter().filter(|b| open(b.state));
    let sales = r.sales.iter().filter(|s| open(s.state));
    let others = r.others.iter().filter(|o| open(o.state));
    buys.map(|b| b.client_order_id.clone())
        .chain(sales.map(|s| s.client_order_id.clone()))
        .chain(others.map(|o| o.client_order_id.clone()))
        .collect()
}

/// One read of an account at a time.
struct Reading1<H: House>(H, Place);

impl<H: House> Drop for Reading1<H> {
    fn drop(&mut self) {
        self.0.exits().known().reading.remove(&self.1);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Orders,
    /// The positions too.
    Whole,
    /// The same, with the room kept for Sends: a stop that is hit waits for it.
    BeforeSale,
}

async fn read_book<H: House>(app: &H, at: &Place, ask: Ask) -> Option<JoinHandle<()>> {
    let whole = ask != Ask::Orders;
    let book = at.book;
    if !app.exits().known().reading.insert(at.clone()) {
        return None;
    }
    let _one = Reading1(app.clone(), at.clone());
    let mut before = app.stops().exit_rows(book, None).ok()?;
    before.retain(|r| place_of(app, book, &r.account_key) == *at);
    let mut refs = vec![];
    for cid in before.iter().flat_map(open_refs) {
        // One still sending is its own Send's to settle.
        if let Ok(Some(o)) = app.order_row(book, &cid)
            && o.status != "sending"
        {
            refs.push(cid);
        }
    }
    let paced = app.follows_alone();
    if paced && !refs.is_empty() {
        let from = app.exits().known().account(at).alone % refs.len();
        refs.rotate_left(from);
    }
    let (a, place) = (app.clone(), at.clone());
    let got = tokio::task::spawn_blocking(move || -> Result<AccountRead, String> {
        // Room is left for Sends and their checks.
        let purpose = match ask {
            Ask::BeforeSale => Purpose::Sale,
            _ => Purpose::Look,
        };
        let account = a.reader(&place, purpose)?;
        let key = account.key().map_err(|no| match no {
            NoKey::Unread(e) => e,
            NoKey::NoAccount => "the answer named no account".into(),
            NoKey::NoSalt => "this server's own salt did not read".into(),
        })?;
        // Orders first, so a fill between the two shows in the positions.
        let open = match whole || !paced {
            true => account.open()?,
            false => vec![],
        };
        let positions = whole.then(|| account.shares()).transpose()?;
        let mut alone = vec![];
        let (mut asked, mut answered, mut no) = (0, false, None);
        let began = std::time::Instant::now();
        for cid in &refs {
            if paced && asked > 0 && began.elapsed() >= WITHIN {
                break;
            }
            asked += 1;
            if open.iter().any(|o| o.client_ref == *cid) {
                continue;
            }
            // One that does not read is asked for again: it must not hide the positions.
            match account.order(cid) {
                Ok(o) => {
                    answered = true;
                    alone.extend(o);
                }
                Err(e) => no = no.or(Some(e)),
            }
        }
        // Nothing but orders was asked for, and none was answered: the account does not answer.
        if paced
            && !whole
            && !answered
            && let Some(e) = no
        {
            return Err(e);
        }
        Ok(AccountRead {
            key,
            open,
            positions,
            alone,
            asked,
        })
    })
    .await
    .unwrap_or_else(|_| Err("the read did not finish".into()));
    let now = app.host.now();
    let mut lines = vec![];
    // Told as such, and once.
    let shut = got.is_err() && app.shut(book).is_some();
    {
        let mut k = app.exits().known();
        let a = k.account(at);
        (a.orders_at, a.unclear_at) = (Some(now), Some(now));
        if whole {
            (a.tried, a.soon) = (Some(now), None);
        }
        match &got {
            Ok(r) => {
                a.key = Some(r.key.clone());
                a.alone = a.alone.wrapping_add(r.asked);
                if whole {
                    a.at = Some(now);
                }
                if a.told {
                    lines.push(format!(
                        "{} answers again. Stops can sell again.",
                        place_name(app, at)
                    ));
                }
                (a.out, a.told) = (None, false);
            }
            Err(e) => {
                let since = a.out.get_or_insert((now, e.clone())).0;
                if (now - since).num_seconds() >= TELL_AFTER && !a.told && !shut {
                    a.told = true;
                    lines.push(format!(
                        "{} has not answered since {}, so a stop that is hit could NOT sell. {e}.",
                        place_name(app, at),
                        clock(since)
                    ));
                }
            }
        }
    }
    if let Ok(r) = got {
        lines.extend(apply(app, book, &before, &r));
    }
    tell(app, lines)
}

/// Takes in what a read of the account said, for the rows of that account as they were before it.
fn apply<H: House>(app: &H, book: Book, before: &[ExitRow], r: &AccountRead) -> Vec<String> {
    let st = app.stops();
    let now = app.host.now();
    let at = stamp(now);
    let mut lines = vec![];
    for old in before.iter().filter(|b| b.account_key == r.key) {
        for cid in open_refs(old) {
            let seen = r.open.iter().chain(&r.alone);
            if let Some(o) = seen.into_iter().find(|o| o.client_ref == cid) {
                keep_order(app, book, o, &at);
            }
        }
        let Ok(Some(row)) = st.exit_follow(old.id, &exits::prices, &at) else {
            continue;
        };
        let Some(positions) = &r.positions else {
            continue;
        };
        let p = positions.iter().find(|p| p.symbol == row.symbol);
        let held = p.map_or(Some(0), |p| {
            let q = units(&p.qty)?;
            Some(if p.long { q.max(0) } else { 0 })
        });
        let Some(held) = held else { continue };
        app.exits().row(row.id, |l| l.held = Some(held));
        let live = matches!(row.status, ExitStatus::On | ExitStatus::Selling);
        if !live || unsettled(&row).is_some() {
            continue;
        }
        app.exits().row(row.id, |l| l.unseen = false);
        let avg = p.and_then(|p| p.avg_price.as_deref()).and_then(units);
        lines.extend(split(app, &row, held, avg));
        let still = st.exit_row(row.id).ok().flatten();
        if still.is_none_or(|s| s.version != row.version) {
            continue;
        }
        lines.extend(fewer(app, old, &row, held, now));
    }
    lines
}

fn order_over(state: &str) -> bool {
    matches!(
        state,
        "filled" | "canceled" | "expired" | "replaced" | "rejected"
    )
}

fn keep_order<H: House>(app: &H, book: Book, o: &RemoteOrder, at: &str) {
    let Ok(Some(row)) = app.order_row(book, &o.client_ref) else {
        return;
    };
    let (st, mode) = (app.holds(), mode_of(book));
    match row.status.as_str() {
        // A sale's own turn may have read it later than this: an order over stays over.
        "sent" if row.filled_qty.is_none() || !row.state.as_deref().is_some_and(order_over) => {
            let _ = st.read(
                mode,
                row.id,
                &o.state,
                &o.filled_qty,
                o.filled_avg_price.as_deref(),
                at,
            );
        }
        "unclear" => {
            let a = Kept {
                status: "sent".into(),
                broker_ref: Some(o.broker_ref.clone()),
                state: Some(o.state.clone()),
                filled_qty: Some(o.filled_qty.clone()),
                filled_avg_price: o.filled_avg_price.clone(),
                words: format!(
                    "Read back by its client_order_id: at {}, {}.",
                    app.flow().name,
                    o.state
                ),
            };
            let _ = st.keep(mode, row.id, &a, at);
        }
        _ => {}
    }
}

/// A split moves the shares and their average cost against each other and leaves what was paid as
/// it was; no buy or sale does. A stop at the old price would sell by it, so its owner decides.
fn split<H: House>(app: &H, row: &ExitRow, held: i128, avg: Option<i128>) -> Vec<String> {
    let key = held_key(app, row.id);
    let was = app.store().mark(&key).ok().flatten();
    let was = was.and_then(|w| {
        let (q, a) = w.split_once(' ')?;
        units(q).zip(units(a))
    });
    let Some(avg) = avg.filter(|a| *a > 0 && held > 0) else {
        return vec![];
    };
    let keep = || {
        let now = format!("{} {}", units_text(held), units_text(avg));
        let _ = app.store().set_mark(&key, Some(&now));
    };
    let Some((q, a)) = was.filter(|(q, a)| *q > 0 && *a > 0) else {
        keep();
        return vec![];
    };
    if (q, a) == (held, avg) {
        return vec![];
    }
    let (before, now) = (q as f64 * a as f64, held as f64 * avg as f64);
    let moved = |x: i128, y: i128| (x as f64 / y as f64 - 1.0).abs() > 0.02;
    let same = moved(held, q) && moved(avg, a) && (now / before - 1.0).abs() < 0.005;
    if !(same || fewer_for_one((q, a), (held, avg))) {
        keep();
        return vec![];
    }
    let w = format!(
        "It looks split: {} at about {} became {} at about {}. This stop is at the old price, so it does not sell. Take it off and put on a new one.",
        shares(&units_text(q)),
        price_text(a as f64 / 1e9),
        shares(&units_text(held)),
        price_text(avg as f64 / 1e9)
    );
    if let Some(r) = to(app, row, ExitStatus::NeedsYou, &w) {
        let told = told_key(app, row.id);
        let _ = app.store().set_mark(&told, Some(&r.version.to_string()));
        keep();
        return vec![line(app, row, &format!("NEEDS YOU. {w}"))];
    }
    vec![]
}

/// Whether shares and their average cost, before and now, are those of a split of several shares
/// into one whose part of a share was paid in cash or rounded up: what was paid is then not quite
/// the same. The average is a whole number of times what it was, and the shares are what that
/// leaves of them, to one share. More shares than before are never one: averaging down is not.
fn fewer_for_one((q, a): (i128, i128), (held, avg): (i128, i128)) -> bool {
    let times = (avg + a / 2) / a;
    times >= 2
        && held <= q
        && (avg - a * times).abs() * 100 <= a * times
        && (held * times - q).abs() <= store::exits::ONE * times
}

/// Fewer shares held than covered: two reads that agree bring the cover down. A fill of the last
/// half minute may not be in the positions yet.
fn fewer<H: House>(
    app: &H,
    old: &ExitRow,
    row: &ExitRow,
    held: i128,
    now: DateTime<Utc>,
) -> Vec<String> {
    let ex = app.exits();
    let covered = num(&row.qty);
    let place = place_of(app, row.book, &row.account_key);
    {
        let mut k = ex.known();
        let since = k.covered_since(old, row, now);
        if held >= covered || old.qty != row.qty || (now - since).num_seconds() < NEW_FILL {
            k.fewer.remove(&row.id);
            if held < covered {
                k.account(&place).soon = Some(now + chrono::Duration::seconds(NEW_FILL));
            }
            return vec![];
        }
        let first = k.fewer.get(&row.id).cloned();
        let first = first.filter(|(q, h, t)| *q == row.qty && *h == held && *t <= now);
        let apart = chrono::Duration::seconds(FEWER_AFTER);
        let at = first.map_or(now, |(_, _, t)| t);
        if now - at < apart {
            k.fewer.insert(row.id, (row.qty.clone(), held, at));
            k.account(&place).soon = Some(at + apart);
            return vec![];
        }
        k.fewer.remove(&row.id);
    }
    let cut = app.stops().exit_held(row.id, &row.qty, &units_text(held));
    let Ok(Some(new)) = cut else { return vec![] };
    if num(&new.qty) > 0 {
        let w = format!(
            "your account holds {} now, so this covers {} and not {}.",
            shares(&units_text(held)),
            new.qty,
            row.qty
        );
        ex.row(row.id, |l| l.words = Some(capital(&w)));
        return vec![line(app, row, &w)];
    }
    // The next look ends it, and says so.
    vec![]
}

/// A stock's bid, ask and last trade of now: each only if it is fresh by its own time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NowQuote {
    bid: Option<f64>,
    ask: Option<f64>,
    last: Option<f64>,
    /// The time of its bid and ask, or of its trade where it has neither.
    at_ms: i64,
    src: &'static str,
}

impl NowQuote {
    fn of(phase: Phase, q: &Quote, src: &'static str, now_ms: i64) -> Option<Self> {
        let old = match phase {
            Phase::Regular => exits::REGULAR_FRESH_MS,
            _ => engine::sessions::FRESH_SECS * 1000,
        };
        let fresh = |t: Option<i64>| t.filter(|t| (-5_000..=old).contains(&(now_ms - t)));
        let good = |p: Option<f64>| p.filter(|p| p.is_finite() && *p > 0.0);
        // One exchange's bid and ask can be far from the market's, and a night trade comes late.
        let quoted = fresh(q.quote_ms).filter(|_| q.feed != Feed::One);
        let traded = fresh(q.trade_ms).filter(|_| q.feed != Feed::Night);
        let (bid, ask) = match quoted {
            Some(_) => (good(q.bid), good(q.ask)),
            None => (None, None),
        };
        let last = good(q.trade).filter(|_| traded.is_some());
        let quoted = quoted.filter(|_| bid.or(ask).is_some());
        let traded = traded.filter(|_| last.is_some());
        let at_ms = quoted.or(traded)?;
        Some(Self {
            bid,
            ask,
            last,
            at_ms,
            src,
        })
    }

    /// What a buy could pay now.
    fn to_buy(&self) -> Option<String> {
        self.ask.or(self.last).map(price_text)
    }
}

/// What Webull must have left of its minute before a look that is no stop's may ask it: two
/// brokers' stops ask it 20 times each.
const LEFT_FOR_STOPS: usize = 60;

/// Whether a look that is no stop's may ask a source now. Schwab's few requests are the stops'.
fn may_spare(src: Source, webull: impl Fn(usize) -> bool) -> bool {
    match src {
        Source::Schwab => false,
        Source::Webull => webull(LEFT_FOR_STOPS),
        Source::Sip | Source::Overnight | Source::Iex => true,
    }
}

impl Source {
    /// The close of the trading day before `day`, where this source is known to give it.
    fn close_before(self, phase: Phase, v: &Value, day: chrono::NaiveDate) -> Option<f64> {
        match self {
            Source::Sip | Source::Iex => {
                let of = v["dailyBar"]["t"]
                    .as_str()
                    .and_then(time)
                    .map(|t| ny(t).0)?;
                // Before the day's first trade its newest bar is the day before's.
                let bar = if of < day { "dailyBar" } else { "prevDailyBar" };
                v[bar]["c"].as_f64()
            }
            Source::Webull if phase != Phase::Night => v["close"].as_f64(),
            _ => None,
        }
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// One look at each stock, for whoever only watches: from the stops' own sources, and never
    /// from a request a stop may need. Empty while the market is closed.
    pub async fn stock_looks(
        &self,
        syms: &[String],
    ) -> HashMap<String, crate::stock_look::StockLook> {
        let began = self.host.now();
        let phase = session_phase(began);
        let order: &[Source] = match phase {
            Phase::Closed => return HashMap::new(),
            Phase::Night => &NIGHT,
            _ => &DAY,
        };
        let day = engine::calendar::limit_day(began);
        let mut out: HashMap<_, _> = syms
            .iter()
            .map(|s| (s.clone(), crate::stock_look::StockLook::default()))
            .collect();
        let mut need: Vec<String> = out.keys().cloned().collect();
        need.sort();
        for src in order {
            if need.is_empty() {
                break;
            }
            if !may_spare(*src, Self::webull_can_spare) || self.exit_feeds.rests(*src, began) {
                continue;
            }
            let ask: Vec<String> = need.iter().filter(|s| src.takes(s)).cloned().collect();
            if ask.is_empty() {
                continue;
            }
            let got = tokio::time::timeout(WITHIN, self.ask_source(*src, &ask, false)).await;
            let now = self.host.now();
            if let Ok(Err(e)) = &got {
                self.exit_feeds.refused(*src, e, now);
            }
            let Ok(Ok(got)) = got else { continue };
            if session_phase(now) != phase {
                break;
            }
            let now_ms = now.timestamp_millis();
            need.retain(|sym| {
                let Some(l) = out.get_mut(sym).filter(|_| ask.contains(sym)) else {
                    return true;
                };
                l.answered = true;
                let Some(v) = got.get(sym) else {
                    return true;
                };
                let q = src.quote(phase, v);
                self.note_trade(sym, &q, now);
                if l.prev_close.is_none() {
                    let close = day.and_then(|d| src.close_before(phase, v, d));
                    l.prev_close = close.filter(|c| *c > 0.0).map(price_text);
                }
                let read = exits::read(phase, &q, now_ms);
                let sure = read.as_ref().is_some_and(|r| r.sure());
                if !sure && l.at_ms != 0 {
                    return true;
                }
                let Some(n) = NowQuote::of(phase, &q, src.name(), now_ms) else {
                    return true;
                };
                l.last_ms = q.trade_ms.filter(|_| n.last.is_some());
                (l.ask, l.bid, l.last) = (
                    n.ask.map(price_text),
                    n.bid.map(price_text),
                    n.last.map(price_text),
                );
                (l.at_ms, l.src, l.sure) = (n.at_ms, n.src, sure);
                l.wide = read.as_ref().is_some_and(|r| r.trade().is_some());
                l.offer = read.and_then(|r| r.offer());
                !sure
            });
        }
        for (sym, l) in &mut out {
            l.halts_unread = self.exit_halts_unread(sym).map(String::from);
            if let Halt::Now(words, since) = self.exit_halt(sym) {
                l.halted = Some(words);
                l.halted_ms = time(since.trim_matches('"')).map(|t| t.timestamp_millis());
            }
        }
        out
    }
}

/// A buy's stop and target as its Preview shows them, for `HoldStore::exit_keep`.
struct BuyPlan {
    plan: ExitPlan,
    /// The fill the buy expects.
    about: String,
    joins: Option<ExitRow>,
    account_key: String,
    symbol: String,
}

const PLANNED_ONLY: &str = "Planned only: nothing will sell for you.";
const LIVE_WENT_OFF: &str =
    "Stops for real money were turned off after this Preview. Preview again.";
const PREVIEW_AGAIN: &str = "The stop on this stock changed after this Preview. Preview again.";
const CHANGED_NOW: &str = "This stop changed a moment ago. It was read again.";

/// Why a row cannot take more shares now.
fn busy_words(row: &ExitRow) -> String {
    let is = match row.status {
        ExitStatus::Selling => "is selling now",
        _ => "needs you",
    };
    format!(
        "Your stop on {} {is}: sort that out first, or buy without a stop.",
        row.symbol
    )
}

/// Why a plan did not start.
pub(crate) fn exit_not_started(no: &ExitNo) -> String {
    match no {
        ExitNo::LiveOff => LIVE_WENT_OFF.into(),
        ExitNo::Busy(row) => busy_words(row),
        ExitNo::Expired => "This Preview ran out. Preview again.".into(),
        ExitNo::Spent => "This Preview was used already.".into(),
        ExitNo::Unknown => "This Preview is not known here. Preview again.".into(),
        ExitNo::Changed => PREVIEW_AGAIN.into(),
    }
}

/// A decimal as money: "0.2" is "0.20".
fn cents(t: &str) -> String {
    price_text(num(t) as f64 / 1e9)
}

/// One side in words: its price, and what it counts from.
fn leg_words(side: ExitSide, l: &ExitLeg, at: &str, from: &str) -> String {
    let (what, way) = match side {
        ExitSide::Stop => ("Stop", "under"),
        ExitSide::Target => ("Target", "over"),
    };
    let v = &l.value;
    match l.kind.as_str() {
        "price" => format!("{what} {at}."),
        "pct" => format!("{what} about {at}, {v}% {way} {from}."),
        "dollars" => format!("{what} about {at}, ${} {way} {from}.", cents(v)),
        "trail_pct" => {
            format!("Trailing stop about {at} now: {v}% under the highest price from here on.")
        }
        _ => format!(
            "Trailing stop about {at} now: ${} under the highest price from here on.",
            cents(v)
        ),
    }
}

/// The two sides of a plan at its prices.
fn sides_words(plan: &ExitPlan, at: &ExitPrices, from: &str) -> String {
    let stop = plan.stop.as_ref().zip(at.stop.as_ref());
    let target = plan.target.as_ref().zip(at.target.as_ref());
    let stop = stop.map(|(l, p)| leg_words(ExitSide::Stop, l, p, from));
    let target = target.map(|(l, p)| leg_words(ExitSide::Target, l, p, from));
    let both: Vec<String> = stop.into_iter().chain(target).collect();
    both.join(" ")
}

/// How a plan sells, and what it cannot do for `size` shares (billionths; None: a dollar buy,
/// whose shares are not known to the last part).
fn sale_words<H: House>(
    app: &H,
    sym: &str,
    plan: &ExitPlan,
    at: &ExitPrices,
    size: Option<i128>,
) -> Vec<String> {
    let mut out = vec![];
    let one = store::exits::ONE;
    match (&plan.no_lower, &at.floor) {
        (Some(x), _) => out.push(format!(
            "The stop sells no lower than {x} at any hour. Under that it does not sell."
        )),
        (None, Some(f)) if size.is_some_and(|n| n < one) => out.push(format!(
            "Under one share: the stop is watched in regular hours only, and sells at the market price then. Its floor of {f} is for after hours."
        )),
        (None, Some(f)) => out.push(format!(
            "After hours the stop sells no lower than {f}. In regular hours it sells at the market price, whatever that is."
        )),
        (None, None) => {}
    }
    out.extend(app.part_words(plan, at, size));
    out.push(format!(
        "To sell, it may cancel your other open {sym} sells made in this app."
    ));
    out.push(WATCHES.into());
    out
}

const PART_WAITS: &str = "After hours only whole shares sell. A part of a share waits for 9:30 am.";

pub(crate) const PART_LOOSE: &str =
    "The target sells whole shares only. A part of a share left over is not covered then.";

pub(crate) fn part_words(plan: &ExitPlan, size: Option<i128>) -> Vec<String> {
    let one = store::exits::ONE;
    let mut out = vec![];
    if size.is_some_and(|n| n % one == 0) {
        return out;
    }
    if plan.stop.is_some() && plan.no_lower.is_none() && size.is_none_or(|n| n > one) {
        out.push(PART_WAITS.into());
    }
    if plan.no_lower.is_some() {
        out.push("A part of a share is not covered: it cannot sell at a limit price.".into());
    } else if plan.target.is_some() {
        let w = if plan.stop.is_none() {
            PART_LOOSE
        } else if size.is_some_and(|n| n < one) {
            "The target sells whole shares only, so it does not sell this. Your stop still covers it."
        } else {
            "The target sells whole shares only. Your stop still covers a part of a share left over."
        };
        out.push(w.into());
    }
    out
}

/// Puts what unanswered SELLs hold after a plan's own prices, in place of the promise to sell where
/// they hold it all.
fn say_lost(words: &mut Vec<String>, lost: Option<(bool, String)>) {
    if let Some((none, w)) = lost {
        if none {
            words.retain(|x| x != WATCHES);
        }
        words.insert(1.min(words.len()), w);
    }
}

/// Why a plan could never sell a size, if so: a limit takes whole shares only.
fn never_sells(plan: &ExitPlan, size: i128) -> Option<&'static str> {
    let limit_only = plan.stop.is_none() || plan.no_lower.is_some();
    (limit_only && size < store::exits::ONE).then_some(
        "Under one share only a stop that sells at market can sell. Set one, or buy without a stop.",
    )
}

/// An open row's own prices, as a second buy is told of them.
fn in_force(row: &ExitRow) -> String {
    let p = &row.prices;
    match (&p.stop, &p.target) {
        (Some(s), Some(t)) => format!("stop {s}, target {t}"),
        (Some(s), None) => format!("stop {s}"),
        (None, t) => format!("target {}", t.as_deref().unwrap_or("")),
    }
}

/// Detail words that hold only until trading opens.
const CHECKED: &str = "Checked against ";

/// The words a row keeps through a change of its plan.
fn kept_words(row: &ExitRow) -> &str {
    if row.detail.starts_with(CHECKED) {
        ""
    } else {
        &row.detail
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    async fn exit_quote_now(&self, sym: &str, skip: Option<Source>) -> Option<NowQuote> {
        let phase = session_phase(self.host.now());
        let mut all = self.exit_prices_but(&[sym.to_string()], skip).await;
        let p = all.remove(sym)?;
        let now = self.host.now().timestamp_millis();
        NowQuote::of(phase, p.now.as_ref()?, p.src, now)
    }

    /// The price of now for a ticket's Track price, in the shape of Schwab's quote. None:
    /// no source has a fresh one. Schwab was asked just before: a second read would only use up
    /// the requests a stop is watched with.
    pub(crate) async fn track_price_now(&self, sym: &str) -> Option<Value> {
        let q = self.exit_quote_now(sym, Some(Source::Schwab)).await?;
        Some(json!({
            "symbol": sym,
            "bid": q.bid,
            "ask": q.ask,
            "last": q.last,
            "quote_time": q.at_ms,
            "realtime": true,
            "src": q.src,
        }))
    }

    /// The fill a buy expects, and words when it is not the ticket's own limit. None: no price.
    async fn exit_fill(&self, o: &Order, plan: &ExitPlan) -> Option<(String, Option<String>)> {
        if let Some(limit) = o.limit_price.as_deref().filter(|_| o.limit) {
            let limit = units_text(num(limit));
            let fixed = [&plan.stop, &plan.target].into_iter().flatten();
            // A limit over the market fills at the market, where a line at a plain price can
            // stand on the other side of it.
            if fixed.into_iter().any(|l| l.kind == "price")
                && let Some(ask) = self
                    .exit_quote_now(&o.symbol, None)
                    .await
                    .and_then(|q| q.to_buy())
                && num(&ask) < num(&limit)
            {
                let w = format!("{} is {ask} now, so it can fill there.", o.symbol);
                return Some((ask, Some(w)));
            }
            return Some((limit, None));
        }
        if session_phase(self.host.now()) == Phase::Closed {
            let last = self.exit_last_price(&o.symbol).await?;
            let w = format!(
                "Worked out from {}. It settles at your real fill.",
                last.words()
            );
            return Some((last.price, Some(w)));
        }
        let ask = self.exit_quote_now(&o.symbol, None).await?.to_buy()?;
        let w = format!("Worked out from {ask} now. It settles at your real fill.");
        Some((ask, Some(w)))
    }
}

/// `broker::Broker::exit_plan`: the stop and target of a buy, as its Preview shows them.
pub(crate) async fn exit_for_buy<H: House>(
    app: &H,
    book: Book,
    o: &Order,
    asked: &Value,
    held: &Held,
) -> Result<ExitPlanned, String> {
    let plan: ExitPlan = serde_json::from_value(asked.clone())
        .map_err(|_| "The stop and target could not be read: reload this page.")?;
    let plan = exits::check(&plan, false)?;
    // Read once, so what is shown and what is kept are of one moment.
    let on = book == Book::Paper || exits_live_on(app);
    let sym = &o.symbol;
    let fill = app.exit_fill(o, &plan).await;
    if !on {
        return planned_only(&plan, fill);
    }
    let (fill, note) = fill.ok_or(format!(
        "No fresh price for {sym}, so its stop cannot be worked out. Use a limit, or buy without a stop."
    ))?;
    let key = held.bound().filter(|k| !k.is_empty());
    let key = key.ok_or_else(|| no_account_words(app))?;
    let gone = |e: anyhow::Error| format!("The stops could not be read: {e}.");
    let long = held.long_shares(sym);
    let (row, closing) = exit_row_now(app, book, &key, sym, long)
        .await
        .map_err(gone)?;
    if let Some(r) = &row
        && matches!(r.status, ExitStatus::Selling | ExitStatus::NeedsYou)
    {
        return Err(busy_words(r));
    }
    if closing {
        return Err(closing_words(sym));
    }
    let qty = match (&o.qty, &o.notional) {
        (Some(q), _) => num(q),
        (None, Some(d)) => num(d) * store::exits::ONE / num(&fill).max(1),
        _ => 0,
    };
    let covered = row.as_ref().map_or(0, |r| num(&r.qty));
    if let Some(w) = never_sells(&plan, covered + qty) {
        return Err(w.into());
    }
    // As the store counts it when this buy fills.
    let joined = row.as_ref().filter(|_| covered > 0);
    let entry = match joined.and_then(|r| r.entry.as_deref().map(|e| (r, e))) {
        Some((r, e)) => {
            store::exits::average(&r.qty, e, &units_text(qty), &fill).unwrap_or_default()
        }
        None => fill.clone(),
    };
    let high = joined.and_then(|r| r.high.as_deref());
    let high = high.filter(|_| plan.trails());
    let at = exits::about(&plan, &entry, &fill, high)?;
    let from = if joined.is_some() {
        "your average fill"
    } else {
        "your fill"
    };
    let mut words = vec![sides_words(&plan, &at, from)];
    words.extend(note);
    words.extend(sale_words(
        app,
        sym,
        &plan,
        &at,
        o.qty.as_ref().map(|_| covered + qty),
    ));
    // Not said: no words of shares held besides, since there may be none.
    let long = long.unwrap_or(covered);
    words.extend(cover_words(&plan, row.as_ref(), o, long));
    let lost = exit_lost_in(app, book, &key, sym);
    let lost = lost_now(app, book, &lost, covered + qty, long + qty);
    say_lost(&mut words, lost);
    let json = exit_answer(true, &at, row.as_ref(), &words);
    Ok(ExitPlanned {
        stop: at.stop,
        json,
        words,
        keep: Some(Box::new(BuyPlan {
            plan,
            about: fill,
            joins: row,
            account_key: key,
            symbol: sym.clone(),
        })),
    })
}

/// `broker::HoldStore::exit_keep`.
pub(crate) fn exit_keep_in<H: House>(
    app: &H,
    book: Book,
    preview_ref: &str,
    keep: &(dyn Any + Send + Sync),
    at: &str,
    expires_at: &str,
) -> anyhow::Result<()> {
    let k: &BuyPlan = keep.downcast_ref().context("not a stop's plan")?;
    app.stops().exit_keep(&KeepAsk {
        preview_ref,
        book,
        account_key: &k.account_key,
        symbol: &k.symbol,
        plan: &k.plan,
        about: &k.about,
        protect_qty: None,
        joins: k.joins.as_ref(),
        created_at: at,
        expires_at,
    })
}

/// What made a sale of the order list, for the page and as words; None for an order that no
/// stop or target made.
pub(crate) fn exit_sale_by<H: House>(
    app: &H,
    preview_ref: &str,
    client_ref: &str,
) -> Option<(&'static str, &'static str)> {
    if !preview_ref.starts_with("exit-") {
        return None;
    }
    let by = app.stops().exit_sale_of(client_ref);
    Some(match by.ok().flatten() {
        Some((ExitSide::Target, _)) => ("target", "by your target"),
        Some((ExitSide::Stop, true)) => ("sell_now", "by your Sell now"),
        _ => ("stop", "by your stop"),
    })
}

/// The open rows of a book as the screen reads them.
pub(crate) fn exits_open_json<H: House>(app: &H, book: Book) -> anyhow::Result<Vec<Value>> {
    let rows = app.stops().exit_rows(book, None)?;
    Ok(rows.iter().map(|r| exit_json(app, r)).collect())
}

/// The part of a Preview's answer that is about its stop.
fn exit_answer(on: bool, at: &ExitPrices, joins: Option<&ExitRow>, words: &[String]) -> Value {
    json!({
        "on": on,
        "stop_about": at.stop,
        "target_about": at.target,
        "floor": at.floor,
        "joins": joins.map(|r| r.id),
        "words": words,
    })
}

/// A LIVE ticket's plan with the stops for real money off: shown, and its stop is the one the
/// ticket guards check. Nothing is kept, so the Send is an ordinary one.
fn planned_only(
    plan: &ExitPlan,
    fill: Option<(String, Option<String>)>,
) -> Result<ExitPlanned, String> {
    let mut words = vec![PLANNED_ONLY.to_string()];
    let mut at = ExitPrices::default();
    match fill {
        Some((fill, note)) => {
            at = exits::about(plan, &fill, &fill, None)?;
            words.push(sides_words(plan, &at, "your fill"));
            words.extend(note);
        }
        // A stop at a price of its own needs no fill to count from.
        None => match exits::prices(plan, None, None) {
            Ok(p) => {
                at = p;
                words.push(sides_words(plan, &at, "your fill"));
            }
            Err(_) => words
                .push("The prices of the stop and target are not known: no fresh price.".into()),
        },
    }
    // It is the floor of a sale, and there will be none.
    at.floor = None;
    Ok(ExitPlanned {
        stop: at.stop.clone(),
        json: exit_answer(false, &at, None, &words),
        words,
        keep: None,
    })
}

/// Which shares a buy's stop covers, where there are others.
fn cover_words(plan: &ExitPlan, row: Option<&ExitRow>, o: &Order, held: i128) -> Vec<String> {
    let mut out = vec![];
    let covered = row.map_or(0, |r| num(&r.qty));
    if let Some(r) = row {
        let same = *plan == r.plan && r.buys.iter().all(|b| b.plan.is_none());
        let old = in_force(r);
        out.push(match (covered > 0, same) {
            (true, true) => format!("One stop for these and the {} it already covers.", r.qty),
            (true, false) => format!(
                "Your {} covered already keep their {old} until this buy first fills. Then this covers all of them.",
                r.qty
            ),
            (false, true) => {
                format!("You have another buy of {} open. One stop covers both.", o.symbol)
            }
            (false, false) => format!(
                "You have another buy of {} open, with {old}. Once this buy first fills, this covers both.",
                o.symbol
            ),
        });
    }
    let others = held - covered;
    if others > 0 {
        let these = match &o.qty {
            Some(q) => format!("these {}", units_text(num(q))),
            None => "what this buy fills".into(),
        };
        out.push(format!(
            "Covers {these}, not the {} you already held.",
            units_text(others)
        ));
    }
    out
}

fn session<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    app.require(headers)?;
    let token = app.token(headers);
    token
        .map(|_| ())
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

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum BookWord {
    Paper,
    Live,
}

impl From<BookWord> for Book {
    fn from(b: BookWord) -> Self {
        match b {
            BookWord::Paper => Book::Paper,
            BookWord::Live => Book::Live,
        }
    }
}

/// A plan that has to be named, null or not: a body without it must not clear the one kept.
fn named_plan<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ExitPlan>, D::Error> {
    Option::deserialize(d)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetBody {
    #[serde(deserialize_with = "named_plan")]
    plan: Option<ExitPlan>,
}

fn preset_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Answer {
    let (plan, at) = app.store().exit_preset()?.unzip();
    Ok(Json(json!({"plan": plan.flatten(), "saved_at": at})))
}

pub async fn exit_preset<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    preset_json(&app)
}

pub async fn set_exit_preset<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<PresetBody>, JsonRejection>,
) -> Answer {
    session(&app, &headers)?;
    let plan = body(b)?.plan;
    let plan = plan.map(|p| exits::check(&p, true)).transpose();
    let plan = plan.map_err(bad)?;
    app.store()
        .set_exit_preset(plan.as_ref(), BY, &stamp(Utc::now()))?;
    let said = if plan.is_some() { "saved" } else { "cleared" };
    app.log(
        "/api/setup/exit-preset",
        peer,
        &format!("usual stop {said}"),
    );
    preset_json(&app)
}

/// A stock as its account holds it now.
struct HeldNow {
    key: String,
    long: i128,
    avg: Option<String>,
}

fn no_account_words<H: House>(app: &H) -> String {
    format!("{} did not say which account this is.", app.flow().name)
}

async fn held_now<H: House>(app: &H, at: &Place, sym: &str) -> Result<HeldNow, String> {
    let (a, at, sym) = (app.clone(), at.clone(), sym.to_string());
    tokio::task::spawn_blocking(move || {
        let account = a.reader(&at, Purpose::Start)?;
        let key = account.key().map_err(|no| match no {
            NoKey::Unread(e) => e,
            NoKey::NoAccount => no_account_words(&a),
            NoKey::NoSalt => "This server's own salt did not read.".into(),
        })?;
        let all = account.shares()?;
        let p = all.into_iter().find(|p| p.symbol == sym && p.long);
        let long = match &p {
            Some(p) => units(&p.qty)
                .ok_or_else(|| format!("{}'s share count could not be read.", a.flow().name))?,
            None => 0,
        };
        Ok(HeldNow {
            key,
            long: long.max(0),
            avg: p.and_then(|p| p.avg_price),
        })
    })
    .await
    .unwrap_or_else(|_| Err("The account did not read.".into()))
}

/// The owner's sells of a stock made in this app that work at the broker now, with what each
/// has filled. Nothing is asked where this app knows of none.
async fn sells_at_work<H: House>(
    app: &H,
    at: &Place,
    sym: &str,
) -> Result<Vec<ExitListed>, String> {
    let mut sent = vec![];
    // An answer that was lost may be of an order that works all the same.
    for status in ["sent", "unclear"] {
        let rows = app.order_rows(at.book, status);
        sent.extend(rows.map_err(|e| format!("The orders could not be read: {e}."))?);
    }
    sent.retain(|o| {
        let over = o.state.as_deref().is_some_and(order_over);
        sells_stock(o) && o.order.symbol == sym && !over
    });
    if sent.is_empty() {
        return Ok(vec![]);
    }
    let (a, at) = (app.clone(), at.clone());
    let open = tokio::task::spawn_blocking(move || a.reader(&at, Purpose::Start)?.open());
    let open = open
        .await
        .unwrap_or_else(|_| Err("the read did not finish".into()))
        .map_err(|e| format!("The open orders could not be read: {e}."))?;
    let mine = |o: &RemoteOrder| {
        let mut sent = sent.iter();
        sent.any(|r| r.order.client_ref == o.client_ref)
    };
    Ok(open.into_iter().filter(mine).map(listed).collect())
}

/// Shares held that no stop covers yet, and the open row they would join.
struct Bare {
    account_key: String,
    qty: i128,
    /// Their average cost.
    cost: String,
    row: Option<ExitRow>,
}

async fn bare_shares<H: House>(app: &H, at: &Place, sym: &str) -> Result<Bare, String> {
    let (h, book) = (held_now(app, at, sym).await?, at.book);
    let gone = |e: anyhow::Error| format!("The stops could not be read: {e}.");
    let (row, closing) = exit_row_now(app, book, &h.key, sym, Some(h.long))
        .await
        .map_err(gone)?;
    if let Some(r) = &row {
        if matches!(r.status, ExitStatus::Selling | ExitStatus::NeedsYou) {
            return Err(format!(
                "Your stop on {sym} {}: sort that out first.",
                if r.status == ExitStatus::Selling {
                    "is selling now"
                } else {
                    "needs you"
                }
            ));
        }
        // What it still fills comes under that stop by itself, and must not be counted twice.
        if buying(r) {
            return Err(format!(
                "A buy of {sym} under your stop is still open. Wait until it is over, or cancel it."
            ));
        }
        if unsettled(r).is_some() {
            return Err(format!(
                "{} has not said yet how the last sale of {sym} by your stop ended. Try again in a moment.",
                app.flow().name
            ));
        }
    }
    let covered = row.as_ref().map_or(0, |r| num(&r.qty));
    if h.long == 0 {
        return Err(format!("You hold no {sym} in {}.", book_name(app, book)));
    }
    if closing {
        return Err(closing_words(sym));
    }
    if h.long <= covered {
        return Err(format!(
            "Your stop already covers all the {sym} you hold: {}.",
            shares(&units_text(h.long))
        ));
    }
    let cost = h.avg.filter(|a| num(a) > 0);
    let no_cost = || format!("{} did not say what you paid for {sym}.", app.flow().name);
    Ok(Bare {
        account_key: h.key,
        qty: h.long - covered,
        cost: cost.ok_or_else(no_cost)?,
        row,
    })
}

/// The price a stop on shares held is checked against now, and words when it is not of now.
async fn against_now<H: House>(
    app: &H,
    sym: &str,
    trails: bool,
) -> Result<(String, Option<String>), String> {
    let now = app.host.now();
    if session_phase(now) == Phase::Closed {
        let last = app.exit_last_price(sym).await;
        let last = last.ok_or(format!("No price is known for {sym}, so nothing was done."))?;
        let w = format!(
            "The market is closed. This is checked against {}, and again when trading opens {}.",
            last.words(),
            opens_words(now)
        );
        return Ok((last.price, Some(w)));
    }
    let r = app.exit_price_now(sym).await.map(|(r, _)| r);
    // A trail counts from this price, so it must be one that can be trusted.
    let r = r.filter(|r| r.sure() || !trails);
    let r = r.ok_or(format!(
        "No fresh price for {sym} now, so nothing was done. Try again in a moment."
    ))?;
    Ok((r.about(), None))
}

/// A plan's prices on shares held, those of the row they join counted in.
fn bare_prices(plan: &ExitPlan, b: &Bare, against: &str) -> Result<ExitPrices, String> {
    let qty = units_text(b.qty);
    let joined = b
        .row
        .as_ref()
        .and_then(|r| store::exits::average(&r.qty, r.entry.as_deref()?, &qty, &b.cost));
    let high = b.row.as_ref().filter(|r| num(&r.qty) > 0);
    let high = high.and_then(|r| r.high.as_deref());
    let high = high.filter(|_| plan.trails());
    exits::about(plan, joined.as_ref().unwrap_or(&b.cost), against, high)
}

/// The address of one of its routes, as the log has it.
fn path<H: House>(app: &H, what: &str) -> String {
    format!("/api/{}/exits/{what}", app.flow().id)
}

/// How long a Preview of a stop on shares held can be started.
const PROTECT_FOR: chrono::Duration = chrono::Duration::minutes(10);

/// `asked` reads the broker's own body: which account is meant, the stock and the plan.
pub(crate) async fn exits_preview<H: House, B>(
    app: &H,
    headers: HeaderMap,
    b: Result<Json<B>, JsonRejection>,
    asked: impl FnOnce(B) -> Result<(Place, String, ExitPlan), String>,
) -> Answer {
    session(app, &headers)?;
    let (place, symbol, plan) = asked(body(b)?).map_err(bad)?;
    let book = place.book;
    let sym = symbol.trim().to_ascii_uppercase();
    if !crate::symbol_ok(&sym) {
        return Err(bad("That is not a stock symbol."));
    }
    let plan = exits::check(&plan, false).map_err(bad)?;
    let on = book == Book::Paper || exits_live_on(app);
    let held = bare_shares(app, &place, &sym).await.map_err(bad)?;
    if let Some(w) = never_sells(
        &plan,
        held.qty + held.row.as_ref().map_or(0, |r| num(&r.qty)),
    ) {
        return Err(bad(w));
    }
    let (against, note) = against_now(app, &sym, plan.trails()).await.map_err(bad)?;
    let mut at = bare_prices(&plan, &held, &against).map_err(bad)?;
    let qty = units_text(held.qty);
    let mut words = vec![];
    if !on {
        words.push(PLANNED_ONLY.to_string());
        words.push("Stops for real money are off. Turn them on in Setup first.".into());
    }
    words.push(sides_words(&plan, &at, "your average cost"));
    words.extend(note);
    let preview_ref = crate::broker::random_hex(16);
    if on {
        let covered = held.row.as_ref().filter(|r| num(&r.qty) > 0);
        words.push(match covered {
            Some(r) if r.plan == plan => format!(
                "Covers {} more, with the {} your stop already covers.",
                shares(&qty),
                r.qty
            ),
            Some(r) => format!(
                "Covers {} more, and takes the place of {} on the {} covered now.",
                shares(&qty),
                in_force(r),
                r.qty
            ),
            None => format!("Covers the {} you hold.", shares(&qty)),
        });
        let size = held.qty + covered.map_or(0, |r| num(&r.qty));
        words.extend(sale_words(app, &sym, &plan, &at, Some(size)));
        let lost = exit_lost_in(app, book, &held.account_key, &sym);
        say_lost(&mut words, lost_now(app, book, &lost, size, size));
        let now = app.host.now();
        app.stops().exit_keep(&KeepAsk {
            preview_ref: &preview_ref,
            book,
            account_key: &held.account_key,
            symbol: &sym,
            plan: &plan,
            about: &held.cost,
            protect_qty: Some(&qty),
            joins: held.row.as_ref(),
            created_at: &stamp(now),
            expires_at: &stamp(now + PROTECT_FOR),
        })?;
    } else {
        at.floor = None;
    }
    let row = held.row.as_ref().filter(|_| on);
    Ok(Json(json!({
        "ref": preview_ref,
        "exit": exit_answer(on, &at, row, &words),
        "qty": qty,
        "words": words,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartBody {
    #[serde(rename = "ref")]
    preview_ref: String,
}

pub(crate) async fn exits_start<H: House>(
    app: &H,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<StartBody>, JsonRejection>,
) -> Answer {
    session(app, &headers)?;
    let b = body(b)?;
    // Two at once could each find the same shares uncovered.
    let _one = app.exits().starting.lock().await;
    let kept = app.stops().exit_kept(&b.preview_ref)?;
    let kept = kept.ok_or_else(|| bad("This Preview is not known here. Preview again."))?;
    let sym = &kept.symbol;
    // A sell by hand on its way now would be under no stop, and sell shares this one counts.
    let turn = app.turns().stock_turn(mode_of(kept.book)).await;
    let _turn = turn.ok_or_else(|| {
        bad("Another order is still being sent. Nothing was done: try again in a moment.")
    })?;
    let place = place_of(app, kept.book, &kept.account_key);
    let sells = sells_at_work(app, &place, sym).await.map_err(bad)?;
    let held = bare_shares(app, &place, sym).await.map_err(bad)?;
    if held.account_key != kept.account_key {
        return Err(bad(format!(
            "The {} keys are for another account now. Preview again.",
            book_name(app, kept.book)
        )));
    }
    // Read around the shares: what one of them filled in between is in neither count for sure.
    let still = sells.is_empty() || sells_at_work(app, &place, sym).await.map_err(bad)? == sells;
    if !still || held.qty != num(&kept.qty) || num(&held.cost) != num(&kept.about) {
        return Err(bad(format!(
            "Your {sym} shares changed after this Preview. Preview again."
        )));
    }
    let trails = kept.plan.trails();
    let (against, _) = against_now(app, sym, trails).await.map_err(bad)?;
    bare_prices(&kept.plan, &held, &against).map_err(bad)?;
    let started = app.stops().exit_protect(
        kept.book,
        &b.preview_ref,
        &against,
        &stamp(app.host.now()),
        |s| exits_on_row(app, s),
        &exits::prices,
    )?;
    let row = started.map_err(|no| bad(exit_not_started(&no)))?;
    let all = held.qty + held.row.as_ref().map_or(0, |r| num(&r.qty));
    app.exits().row(row.id, |l| l.held = Some(all));
    if !sells.is_empty() {
        let at = stamp(app.host.now());
        let kept = app
            .stops()
            .exit_adopt(row.id, &sells, &units_text(all), &at);
        if let Err(e) = kept {
            // The stop is on all the same: the positions show what they sell.
            let w = format!("{sym}: the sells already working were not kept: {e}");
            app.log(&path(app, "start"), peer, &w);
        }
    }
    let said = format!("{sym}: watched, {}", in_force(&row));
    app.log(&path(app, "start"), peer, &said);
    Ok(Json(json!({"exit": exit_json(app, &row)})))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SideWord {
    Stop,
    Target,
    Both,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveBody {
    id: i64,
    version: i64,
    which: SideWord,
    price: String,
}

fn row_of<H: House>(app: &H, id: i64) -> Result<ExitRow, ApiError> {
    let row = app.stops().exit_row(id)?;
    row.ok_or_else(|| bad("There is no such stop."))
}

/// Why a row at `version` cannot be changed now, if so: the contract's word, and the owner's.
fn not_now(row: &ExitRow, version: i64) -> Option<(&'static str, String)> {
    let w = |k, w: &str| Some((k, w.to_string()));
    match row.status {
        s if !s.open() => w("ended", "This stop is over."),
        ExitStatus::Selling => w("selling", "It is selling now, so its prices stay."),
        _ if row.version != version => w("version", CHANGED_NOW),
        _ => None,
    }
}

/// The plan with a side at the price it was dragged to. A trailing stop has no place at or over its
/// high, so there the plan only tells whether that price would sell now, and the words why it is
/// never kept come with it.
fn moved_to(
    row: &ExitRow,
    side: ExitSide,
    price: &str,
) -> Result<(ExitPlan, Option<String>), String> {
    let from = row.trail_from();
    let no = match exits::moved(&row.plan, side, price, from) {
        Ok(plan) => return Ok((plan, None)),
        Err(w) => w,
    };
    if side != ExitSide::Stop || !row.plan.trails() || num(price) < num(from) {
        return Err(no);
    }
    let mut plain = row.plan.clone();
    plain.stop = Some(ExitLeg {
        kind: "price".into(),
        value: price.trim().into(),
    });
    Ok((exits::moved(&plain, side, price, from)?, Some(no)))
}

pub(crate) async fn exits_move<H: House>(
    app: &H,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<MoveBody>, JsonRejection>,
) -> Answer {
    session(app, &headers)?;
    let b = body(b)?;
    let side = match b.which {
        SideWord::Stop => ExitSide::Stop,
        SideWord::Target => ExitSide::Target,
        SideWord::Both => return Err(bad("Move the stop or the target, one at a time.")),
    };
    let row = row_of(app, b.id)?;
    let stays = |why: &str, words: String, row: &ExitRow| {
        Ok(Json(json!({
            "moved": false,
            "why": why,
            "words": words,
            "exit": exit_json(app, row),
        })))
    };
    if let Some((why, words)) = not_now(&row, b.version) {
        return stays(why, words, &row);
    }
    let (plan, over) = moved_to(&row, side, &b.price).map_err(bad)?;
    let sym = &row.symbol;
    let entry = row.entry.as_deref().unwrap_or(&row.about);
    let at = exits::prices(&plan, Some(entry), row.high.as_deref()).map_err(bad)?;
    let to = match side {
        ExitSide::Stop => at.stop,
        ExitSide::Target => at.target,
    };
    let to = to.ok_or_else(|| bad("That is not a price."))?;
    let mut words = kept_words(&row).to_string();
    let now = app.host.now();
    if row.status == ExitStatus::Waiting {
        // Nothing is held yet: it only has to stand on the right side of the buy.
        exits::about(&plan, &row.about, &row.about, None).map_err(bad)?;
    } else if session_phase(now) == Phase::Closed {
        let Some(last) = app.exit_last_price(sym).await else {
            let w = format!("No price is known for {sym}, so nothing was moved.");
            return stays("no_price", w, &row);
        };
        let past = match side {
            ExitSide::Stop => num(&last.price) <= num(&to),
            ExitSide::Target => num(&last.price) >= num(&to),
        };
        let opens = opens_words(now);
        if past {
            let is = match side {
                ExitSide::Stop => "not over",
                ExitSide::Target => "not under",
            };
            let w = format!(
                "The market is closed, and {} is {is} {to}. Nothing can be sold until trading opens {opens}, so the {} was not moved.",
                last.words(),
                side.word()
            );
            return stays("would_sell", w, &row);
        }
        if words.is_empty() {
            words = format!(
                "{CHECKED}{}. It is checked again when trading opens {opens}.",
                last.words()
            );
        }
    } else {
        let r = app.exit_price_now(sym).await.map(|(r, _)| r);
        let would = exits::would_sell(side, &to, r.as_ref());
        let sells = match (&r, would) {
            (Some(r), Some(true)) if r.sure() => Some(r.about()),
            (Some(_), Some(false)) => None,
            _ => {
                let w = format!(
                    "No fresh price for {sym} that can be trusted, so nothing was moved. Try again in a moment."
                );
                return stays("no_price", w, &row);
            }
        };
        if let Some(about) = sells {
            let what = side.word();
            if row.status == ExitStatus::NeedsYou {
                return Err(bad(format!(
                    "{sym} is {about}. A {what} at {to} would sell as soon as you press Resume. Nothing was moved."
                )));
            }
            let w = format!(
                "{sym} is {about}. A {what} at {to} sells {} now at about {about}. Sell now?",
                row.qty
            );
            return stays("would_sell", w, &row);
        }
    }
    if let Some(w) = over {
        return Err(bad(w));
    }
    let moved = app
        .stops()
        .exit_edit(row.id, b.version, &plan, &exits::prices, &words)?;
    match moved {
        ExitMoved::Done(row) => {
            app.exits().row(row.id, |l| l.words = None);
            let said = format!("{sym}: {} moved to {to}", side.word());
            app.log(&path(app, "move"), peer, &said);
            Ok(Json(json!({"moved": true, "exit": exit_json(app, &row)})))
        }
        ExitMoved::Lost(row) => {
            let (why, words) =
                not_now(&row, b.version).unwrap_or(("version", CHANGED_NOW.to_string()));
            stays(why, words, &row)
        }
        other => Err(bad(not_moved(other))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowBody {
    id: i64,
    version: i64,
}

pub(crate) async fn exits_sell_now<H: House>(
    app: &H,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<RowBody>, JsonRejection>,
) -> Answer {
    session(app, &headers)?;
    let b = body(b)?;
    let row = sell_now(app, b.id, b.version).map_err(bad)?;
    let said = format!("{}: Sell now, {}", row.symbol, shares(&row.qty));
    app.log(&path(app, "sell-now"), peer, &said);
    Ok(Json(json!({"exit": exit_json(app, &row)})))
}

pub(crate) async fn exits_resume<H: House>(
    app: &H,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<RowBody>, JsonRejection>,
) -> Answer {
    session(app, &headers)?;
    let b = body(b)?;
    let row = resume(app, b.id, b.version).map_err(bad)?;
    let said = format!("{}: watched again", row.symbol);
    app.log(&path(app, "resume"), peer, &said);
    Ok(Json(json!({"exit": exit_json(app, &row)})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveBody {
    id: i64,
    version: i64,
    which: SideWord,
}

/// What its owner reads once a row is taken off.
fn taken_off<H: House>(app: &H, row: &ExitRow) -> String {
    let mut w = "You took it off.".to_string();
    if buying(row) {
        w.push_str(" Its buy goes on without a stop.");
    }
    if unsettled(row).is_some() {
        w.push_str(&format!(
            " A sale of it may still be open at {}: look at the order list.",
            app.flow().name
        ));
    }
    w
}

pub(crate) async fn exits_remove<H: House>(
    app: &H,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<RemoveBody>, JsonRejection>,
) -> Answer {
    session(app, &headers)?;
    let b = body(b)?;
    let path = path(app, "remove");
    let row = row_of(app, b.id)?;
    let done = |row: &ExitRow, said: &str| {
        app.log(&path, peer, &format!("{}: {said}", row.symbol));
        Ok(Json(json!({"exit": exit_json(app, row)})))
    };
    if row.status == ExitStatus::Selling {
        if b.which != SideWord::Both {
            return Err(bad(
                "It is selling now. Stop selling ends the sale and this stop.",
            ));
        }
        let row = stop_selling(app, b.id, b.version).await.map_err(bad)?;
        return done(&row, "Stop selling");
    }
    if let Some((_, w)) = not_now(&row, b.version) {
        return Err(bad(w));
    }
    let side = match b.which {
        SideWord::Stop => Some(ExitSide::Stop),
        SideWord::Target => Some(ExitSide::Target),
        SideWord::Both => None,
    };
    let there = match side {
        Some(ExitSide::Stop) => row.plan.stop.is_some(),
        Some(ExitSide::Target) => row.plan.target.is_some(),
        None => true,
    };
    if !there {
        return Err(bad("That side is not on it any more."));
    }
    let left = side.and_then(|s| exits::without(&row.plan, s));
    let st = app.stops();
    let moved = match &left {
        Some(p) => {
            // What is left has to be able to sell what is covered.
            if let Some(w) = never_sells(p, num(&row.qty)).filter(|_| num(&row.qty) > 0) {
                return Err(bad(w));
            }
            st.exit_edit(row.id, b.version, p, &exits::prices, kept_words(&row))?
        }
        None => {
            let (to, w, at) = (
                ExitStatus::Ended,
                taken_off(app, &row),
                stamp(app.host.now()),
            );
            st.exit_to(row.id, b.version, to, &w, &exits::prices, &at)?
        }
    };
    match moved {
        ExitMoved::Done(row) => {
            let said = match side.filter(|_| left.is_some()) {
                Some(s) => format!("{} taken off", s.word()),
                None => "taken off".into(),
            };
            done(&row, &said)
        }
        other => Err(bad(not_moved(other))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OffBody {
    mode: BookWord,
    ids: Vec<i64>,
}

pub(crate) async fn exits_off_all<H: House>(
    app: &H,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<OffBody>, JsonRejection>,
) -> Answer {
    session(app, &headers)?;
    let b = body(b)?;
    if b.ids.is_empty() {
        return Err(bad("Name the stops to turn off: nothing was changed."));
    }
    let book = Book::from(b.mode);
    let at = stamp(app.host.now());
    let words = "You turned it off.";
    let (ended, left) = app.stops().exits_off(book, &b.ids, words, &at)?;
    let said = format!("{}: {} stops turned off", book_name(app, book), ended.len());
    app.log(&path(app, "off-all"), peer, &said);
    let left: Vec<Value> = left.iter().map(|r| exit_json(app, r)).collect();
    Ok(Json(json!({"ended": ended, "left": left})))
}

fn live_exits_json<H: House>(app: &H) -> Answer {
    let open = exits_open_json(app, Book::Live)?;
    Ok(Json(json!({"on": exits_live_on(app), "open": open})))
}

pub(crate) async fn live_exits<H: House>(app: &H, headers: HeaderMap) -> Answer {
    app.require(&headers)?;
    live_exits_json(app)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveExitsBody {
    on: bool,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
    /// Turning off: the stops that end with it. Any other is left, and said.
    #[serde(default)]
    ids: Option<Vec<i64>>,
}

pub(crate) async fn set_live_exits<H: House>(
    app: &H,
    peer: SocketAddr,
    headers: HeaderMap,
    b: Result<Json<LiveExitsBody>, JsonRejection>,
) -> Answer {
    session(app, &headers)?;
    let b = body(b)?;
    let path = format!("/api/{}/live/exits", app.flow().id);
    let ids = if b.on {
        if !b.confirm || b.ids.is_some() {
            return Err(bad(
                "Turning stops for real money on needs its confirm: nothing was changed.",
            ));
        }
        let action = app.live_proof().map_err(bad)?;
        crate::proof::prove(
            &app.app(),
            peer,
            &headers,
            action,
            crate::proof::Proof::new(b.password, b.key),
            &path,
        )
        .await?;
        vec![]
    } else {
        b.ids.ok_or_else(|| {
            bad("Turning stops for real money off names the stops it ends: nothing was changed.")
        })?
    };
    let at = stamp(Utc::now());
    let text = exits::live_switch_text(app.stops().exit_switch_name(), b.on, BY, &at);
    // Off is off without a signature, so a lost key never keeps it on.
    let sig = if b.on {
        let key = engine::seal::key(&app.root)
            .map_err(|e| bad(format!("the seal key could not be read: {e:#}")))?
            .0;
        engine::seal::hmac_hex(&key, text.as_bytes())
    } else {
        engine::seal::sign_row(&app.root, &text).unwrap_or_default()
    };
    let words = "You turned stops for real money off.";
    let (ended, _) = app
        .stops()
        .set_exit_switch(b.on, (BY, &at, &sig), &ids, words)?;
    let said = if b.on {
        "stops for real money on".to_string()
    } else {
        format!("stops for real money off, {} ended", ended.len())
    };
    app.log(&path, peer, &said);
    live_exits_json(app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use engine::calendar::ny_time;

    fn day(d: u32, h: u32, m: u32) -> DateTime<Utc> {
        ny_time(NaiveDate::from_ymd_opt(2026, 12, d).unwrap(), h, m)
    }

    #[test]
    fn a_look_that_is_no_stops_leaves_the_stops_their_requests() {
        let left = |n| move |keep| keep < n;
        assert!(!may_spare(Source::Schwab, left(150)));
        assert!(may_spare(Source::Webull, left(61)));
        assert!(!may_spare(Source::Webull, left(60)));
        assert!(may_spare(Source::Sip, left(0)));
    }

    #[test]
    fn the_close_before_is_the_newest_bar_until_the_first_trade_of_the_day() {
        let bars =
            |t: &str| json!({"dailyBar": {"t": t, "c": 5.5}, "prevDailyBar": {"t": "x", "c": 4.0}});
        let d = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let close = |t: &str| Source::Sip.close_before(Phase::Regular, &bars(t), d);
        assert_eq!(close("2026-12-04T05:00:00Z"), Some(4.0));
        assert_eq!(close("2026-12-03T05:00:00Z"), Some(5.5));
        assert_eq!(close("no time"), None);
        let w = json!({"close": 3.2});
        let webull = |p| Source::Webull.close_before(p, &w, d);
        assert_eq!(
            (webull(Phase::Pre), webull(Phase::Night)),
            (Some(3.2), None)
        );
    }

    #[test]
    fn a_closed_market_says_when_it_is_watched_again() {
        // Friday evening, the night before a holiday, and a night with a session later on it.
        assert_eq!(opens_words(day(4, 20, 30)), "Sun 8:00 pm");
        assert_eq!(opens_words(day(24, 17, 5)), "Sun 8:00 pm");
        assert_eq!(opens_words(day(27, 12, 0)), "8:00 pm");
    }

    #[test]
    fn a_ticket_price_has_the_time_of_its_bid_and_ask() {
        let at = |bid: Option<f64>, quote_s: i64, trade_s: i64| {
            let q = Quote {
                feed: Feed::All,
                bid,
                ask: bid.map(|b| b + 0.01),
                quote_ms: Some(100_000 - quote_s * 1000),
                trade: Some(9.0),
                trade_ms: Some(100_000 - trade_s * 1000),
            };
            NowQuote::of(Phase::Regular, &q, "x", 100_000).map(|n| 100 - n.at_ms / 1000)
        };
        // A thin stock's last trade is older than its bid and ask.
        assert_eq!(at(Some(9.0), 1, 12), Some(1));
        assert_eq!(at(Some(9.0), 12, 1), Some(12));
        assert_eq!(at(Some(9.0), 40, 12), Some(12));
        assert_eq!(at(None, 1, 12), Some(12));
        assert_eq!(at(None, 1, 40), None);
    }

    #[test]
    fn each_price_goes_by_its_own_time_only() {
        let t = |d: DateTime<Utc>| d.to_rfc3339();
        let now = day(23, 21, 30);
        let old = now - chrono::Duration::minutes(15);
        let v = json!({
            "latestQuote": {"bp": 9.9, "ap": 9.95, "t": t(old)},
            "latestTrade": {"p": 9.0, "t": t(now)},
        });
        let q = Source::Overnight.quote(Phase::Night, &v);
        let at = now.timestamp_millis();
        assert!(exits::read(Phase::Night, &q, at).is_none());
        // Webull's day bid is never the night's, whatever its time says.
        let w = json!({"bid": 9.0, "ask": 9.1, "quote_time_ms": at, "last": 9.0,
            "last_trade_ms": at, "overnight_bid": 9.8, "overnight_ask": 9.9,
            "overnight_last": 9.85, "overnight_trade_ms": at});
        let q = Source::Webull.quote(Phase::Night, &w);
        let r = exits::read(Phase::Night, &q, at).unwrap();
        assert_eq!((r.bid(), r.about()), (None, "9.85".to_string()));
        // Schwab counts only where it says real time.
        let s = json!({"bid": 9.0, "ask": 9.01, "quote_time": at, "last": 9.0,
            "trade_time": at, "realtime": false});
        let q = Source::Schwab.quote(Phase::Regular, &s);
        assert!(exits::read(Phase::Regular, &q, at).is_none());
    }

    #[test]
    fn the_last_known_price_is_the_newest_and_never_a_night_trade() {
        let t = |m: i64| (day(23, 20, 0) - chrono::Duration::minutes(m)).to_rfc3339();
        let v = json!({
            "latestQuote": {"bp": 5.0, "ap": 9.95, "t": t(1)},
            "latestTrade": {"p": 9.7, "t": t(2)},
        });
        // A lone low bid after hours is not where it trades.
        let got = Source::Sip.last(&v).unwrap();
        assert_eq!((got.0, got.2), (9.7, "the last trade"));
        assert!(Source::Overnight.last(&v).is_none());
    }

    #[test]
    fn an_average_is_said_to_the_cent_and_finer_under_a_dollar() {
        let one = store::exits::ONE;
        for (qty, got, said) in [
            (3, "312.47", "104.16"),
            (100, "1063.5", "10.64"),
            (10, "489", "48.90"),
            (3, "0.37", "0.1233"),
            (2, "1.99999", "1.00"),
        ] {
            assert_eq!(average(qty * one, units(got).unwrap()), said);
        }
    }

    #[test]
    fn a_price_is_said_with_its_cents() {
        assert_eq!(price_text(9.5), "9.50");
        assert_eq!(price_text(10.0), "10.00");
        assert_eq!(price_text(0.1234), "0.1234");
    }
}
