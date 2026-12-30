//! Stops and targets the server watches: their rows and every state move, the same for each broker
//! over tables of its own (`Tables`). What only one broker has is in its own file.
//! Each move is one transaction and names the status and version it was decided on, so of two
//! that race one wins. The prices come from the rules in the engine (`engine::exits::prices`),
//! handed in as a closure, so they are worked out from what the transaction itself reads.

use anyhow::{Context, Result, bail};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::{Store, insert_change_in};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Book {
    Paper,
    Live,
}

/// One broker's stops: its own tables, shaped as migration 61 made them, and how its order rows
/// say that an order is over.
#[derive(Debug)]
pub struct Tables {
    pub(crate) exits: &'static str,
    pub(crate) buys: &'static str,
    pub(crate) sales: &'static str,
    pub(crate) others: &'static str,
    pub(crate) plans: &'static str,
    /// Its LIVE switch; also what the change log and the switch's signature call it.
    pub(crate) live: &'static str,
    /// Its order rows: client_order_id, status, state, qty, filled_qty and filled_avg_price.
    pub(crate) orders: fn(Book) -> &'static str,
    /// Every state in which the broker is done with an order, as its rows keep it.
    pub(crate) done: &'static [&'static str],
    /// The one of them that says another order took its place.
    pub(crate) replaced: Option<&'static str>,
    /// The broker does not always take a part of a share, so one left of a stop that sold the
    /// rest may end it.
    pub(crate) parts_stay: bool,
}

/// One broker's stops in the store, from that broker's own file.
#[derive(Clone, Copy)]
pub struct Exits<'a> {
    store: &'a Store,
    t: &'static Tables,
}

impl<'a> Exits<'a> {
    pub(crate) fn of(store: &'a Store, t: &'static Tables) -> Exits<'a> {
        Exits { store, t }
    }
}

/// One whole share or dollar: amounts are counted in billionths, never in floats.
pub const ONE: i128 = 1_000_000_000;

/// A decimal as billionths. None for anything but plain digits and one point, or a billion and
/// over; digits past the ninth decimal are dropped.
pub fn units(text: &str) -> Option<i128> {
    let t = text.trim();
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() && frac.is_empty() || !digits(whole) || !digits(frac) || whole.len() > 9 {
        return None;
    }
    let w: i128 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let f: String = frac.chars().chain("000000000".chars()).take(9).collect();
    Some(w * ONE + f.parse::<i128>().ok()?)
}

/// Billionths as the shortest decimal: "100", "0.5". Under zero reads as "0".
pub fn units_text(n: i128) -> String {
    let n = n.max(0);
    let (w, f) = (n / ONE, format!("{:09}", n % ONE));
    match f.trim_end_matches('0') {
        "" => w.to_string(),
        f => format!("{w}.{f}"),
    }
}

/// The average price of `qty` shares at `price` and `more` shares at `at`: what a second buy makes
/// of the fill that percent and dollars count from. None when a number cannot be read or there
/// are no shares.
pub fn average(qty: &str, price: &str, more: &str, at: &str) -> Option<String> {
    let (q, p, m, a) = (units(qty)?, units(price)?, units(more)?, units(at)?);
    (q + m > 0).then(|| units_text((q * p + m * a) / (q + m)))
}

/// One side of a plan: `kind` is pct, dollars or price, and for a stop also trail_pct or
/// trail_dollars.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExitLeg {
    pub kind: String,
    pub value: String,
}

/// What a ticket asks for, in the shape the screen sends. Pass it through `engine::exits::check`
/// first: that refuses what cannot work and writes the numbers one way, and plans are compared
/// here as they are written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExitPlan {
    #[serde(default)]
    pub stop: Option<ExitLeg>,
    #[serde(default)]
    pub target: Option<ExitLeg>,
    /// market or no_lower.
    #[serde(default = "at_market")]
    pub sale: String,
    #[serde(default)]
    pub no_lower: Option<String>,
    #[serde(default = "floor_default")]
    pub floor_pct: i64,
}

fn at_market() -> String {
    "market".into()
}

/// The default floor outside regular hours, in percent under the stop.
pub const FLOOR_PCT_DEFAULT: i64 = 10;

fn floor_default() -> i64 {
    FLOOR_PCT_DEFAULT
}

impl ExitPlan {
    pub fn trails(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|s| s.kind.starts_with("trail_"))
    }
}

/// A plan's prices in dollars. `floor`: the least an at-market stop takes outside regular hours.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExitPrices {
    pub stop: Option<String>,
    pub target: Option<String>,
    pub floor: Option<String>,
}

/// Works out a plan's prices from the average fill and the trailing high, or says why it cannot.
/// Always `&engine::exits::prices`.
pub type ExitPricer<'a> =
    &'a dyn Fn(&ExitPlan, Option<&str>, Option<&str>) -> std::result::Result<ExitPrices, String>;

/// The LIVE switch as kept: on, by, at, signature. The caller says whether it is genuine and on:
/// `is_some_and(|(on, by, at, sig)| on && row_signed(root, &engine::exits::live_switch_text(name, on, &by, &at), &sig))`,
/// with `name` from `Exits::exit_switch_name`.
pub type ExitSwitch = Option<(bool, String, String, String)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitSide {
    Stop,
    Target,
}

impl ExitSide {
    pub fn word(self) -> &'static str {
        match self {
            ExitSide::Stop => "stop",
            ExitSide::Target => "target",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStatus {
    /// The buy has not filled.
    Waiting,
    /// Watched.
    On,
    /// Selling, one sale at a time.
    Selling,
    /// The program could not settle something: it does not sell until the owner answers.
    NeedsYou,
    Sold,
    Ended,
}

impl ExitStatus {
    pub fn word(self) -> &'static str {
        match self {
            ExitStatus::Waiting => "waiting",
            ExitStatus::On => "on",
            ExitStatus::Selling => "selling",
            ExitStatus::NeedsYou => "needs_you",
            ExitStatus::Sold => "sold",
            ExitStatus::Ended => "ended",
        }
    }

    pub fn open(self) -> bool {
        !matches!(self, ExitStatus::Sold | ExitStatus::Ended)
    }
}

/// How far an order of a row is known. Unknown: sent or about to be, with no answer that settles
/// it. Working: resting at the broker. Settled: finished, and what filled is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitOrderState {
    Unknown,
    Working,
    Settled,
}

impl ExitOrderState {
    pub fn word(self) -> &'static str {
        match self {
            ExitOrderState::Unknown => "unknown",
            ExitOrderState::Working => "working",
            ExitOrderState::Settled => "settled",
        }
    }
}

fn one_of<T: Copy>(v: ValueRef<'_>, all: &[(T, &str)]) -> FromSqlResult<T> {
    let w = v.as_str()?;
    all.iter()
        .find(|(_, x)| *x == w)
        .map(|(t, _)| *t)
        .ok_or(FromSqlError::InvalidType)
}

impl FromSql for ExitSide {
    fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
        one_of(
            v,
            &[ExitSide::Stop, ExitSide::Target].map(|s| (s, s.word())),
        )
    }
}

impl FromSql for ExitStatus {
    fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
        let all = [
            ExitStatus::Waiting,
            ExitStatus::On,
            ExitStatus::Selling,
            ExitStatus::NeedsYou,
            ExitStatus::Sold,
            ExitStatus::Ended,
        ];
        one_of(v, &all.map(|s| (s, s.word())))
    }
}

impl FromSql for ExitOrderState {
    fn column_result(v: ValueRef<'_>) -> FromSqlResult<Self> {
        let all = [
            ExitOrderState::Unknown,
            ExitOrderState::Working,
            ExitOrderState::Settled,
        ];
        one_of(v, &all.map(|s| (s, s.word())))
    }
}

/// A buy a row covers, as last followed.
#[derive(Debug, Clone, PartialEq)]
pub struct ExitBuy {
    pub client_order_id: String,
    pub filled: String,
    pub avg_price: Option<String>,
    pub state: ExitOrderState,
    /// What this buy changes the row's plan to at its first fill.
    pub plan: Option<ExitPlan>,
}

/// A sale a row made, as last followed. `version`: the row's version while it sold.
#[derive(Debug, Clone, PartialEq)]
pub struct ExitSale {
    pub client_order_id: String,
    pub version: i64,
    pub side: ExitSide,
    pub asked: String,
    pub limit_price: Option<String>,
    pub filled: String,
    pub state: ExitOrderState,
}

/// A SELL its owner sent by hand while the row was open, as last followed.
#[derive(Debug, Clone, PartialEq)]
pub struct ExitOther {
    pub client_order_id: String,
    /// None: a dollar order.
    pub asked: Option<String>,
    /// How many of its fills are of shares the row does not cover: those go first.
    pub spare: String,
    pub filled: String,
    /// What its fills took off the row.
    pub cut: String,
    /// The shares the account held when it was sent.
    pub held: String,
    pub state: ExitOrderState,
    /// When a fill of it was last read.
    pub seen_at: Option<String>,
}

/// An open order on a stock as the broker lists it, for `Exits::exit_other`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExitListed {
    pub client_order_id: String,
    pub sell: bool,
    /// None: a dollar order, or a size that does not read.
    pub asked: Option<String>,
    pub filled: String,
}

/// A SELL its owner is about to send by hand, and what the account read of its Send said.
#[derive(Debug, Clone)]
pub struct ExitOtherAsk<'a> {
    pub book: Book,
    pub account_key: &'a str,
    pub symbol: &'a str,
    pub client_order_id: &'a str,
    /// None: a dollar order.
    pub asked: Option<&'a str>,
    pub held: &'a str,
    pub open: &'a [ExitListed],
    /// A fill read after this may not be in `held` yet.
    pub fresh: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExitRow {
    pub id: i64,
    pub book: Book,
    pub account_key: String,
    pub symbol: String,
    pub status: ExitStatus,
    pub version: i64,
    /// Shares covered now: base + buys filled - sales filled - cut, an unknown sale counted as
    /// sold in full.
    pub qty: String,
    /// The most a new sale may ask: as `qty`, with a sale still working counted in full too.
    pub free: String,
    /// The average fill; None until the first one.
    pub entry: Option<String>,
    /// The price the Preview worked from; the prices of a waiting row are from it.
    pub about: String,
    pub plan: ExitPlan,
    pub prices: ExitPrices,
    /// The highest price a trailing stop counts from.
    pub high: Option<String>,
    /// The side it sells for, while selling and after.
    pub firing: Option<ExitSide>,
    /// It sells because the owner said to sell now: see `terms`.
    pub sell_now: bool,
    /// Words on the state, for the owner.
    pub detail: String,
    pub checked_at: Option<String>,
    pub bid: Option<String>,
    pub src: Option<String>,
    pub created_at: String,
    /// When it took its status.
    pub since: String,
    pub buys: Vec<ExitBuy>,
    pub sales: Vec<ExitSale>,
    pub others: Vec<ExitOther>,
}

impl ExitRow {
    /// The shares its owner's own sells took off it.
    pub fn sold_by_hand(&self) -> i128 {
        self.others.iter().map(|o| num(&o.cut)).sum()
    }

    /// The price a trailing stop is counted from now, for `engine::exits::moved`.
    pub fn trail_from(&self) -> &str {
        self.high
            .as_deref()
            .or(self.entry.as_deref())
            .unwrap_or(&self.about)
    }

    /// The plan and prices a sale goes at, for `engine::exits::sale`: the row's own, or after
    /// Sell now at market with no floor. Pass `row.sell_now`; or true, to ask what Sell now
    /// would send before it is done.
    pub fn terms(&self, sell_now: bool) -> (ExitPlan, ExitPrices) {
        let (mut plan, mut prices) = (self.plan.clone(), self.prices.clone());
        if sell_now {
            (plan.sale, plan.no_lower) = (at_market(), None);
            prices.floor = None;
        }
        (plan, prices)
    }
}

/// A plan as a Preview shows it, to be kept until its Send or Start.
#[derive(Debug, Clone)]
pub struct ExitAsk<'a> {
    pub preview_ref: &'a str,
    pub book: Book,
    /// The plain key of the account, as on a Preview that opens (not "exit:").
    pub account_key: &'a str,
    pub symbol: &'a str,
    pub plan: &'a ExitPlan,
    /// What the shown prices were worked out from: the fill a buy expects, or the average cost of
    /// the shares held.
    pub about: &'a str,
    /// The shares held already that a Start covers; None for a buy.
    pub protect_qty: Option<&'a str>,
    /// The open row the Preview said this joins.
    pub joins: Option<&'a ExitRow>,
    pub created_at: &'a str,
    pub expires_at: &'a str,
}

/// A plan kept for shares already held, as its Start reads it before it starts.
#[derive(Debug, Clone, PartialEq)]
pub struct ExitKept {
    pub book: Book,
    pub account_key: String,
    pub symbol: String,
    pub plan: ExitPlan,
    /// The average cost it was shown with.
    pub about: String,
    pub qty: String,
}

/// Why a kept plan did not start, at a Send or a Start. Nothing was changed.
#[derive(Debug, Clone, PartialEq)]
pub enum ExitNo {
    /// A Start: no plan for shares already held was kept with that Preview.
    Unknown,
    /// A Start: its Preview is too old.
    Expired,
    /// A Start: it started already.
    Spent,
    /// "Stops for real money were turned off after this Preview. Preview again."
    LiveOff,
    /// The stop in force is not the one the Preview showed: Preview again.
    Changed,
    /// The row on this stock is selling or needs its owner: buy without a stop, or sort that out.
    Busy(Box<ExitRow>),
}

/// A buy its Send has just taken, for `Exits::exit_take_in`.
pub(crate) struct ExitTaken<'a> {
    pub preview_ref: &'a str,
    pub client_order_id: &'a str,
    pub symbol: &'a str,
    pub account_key: Option<&'a str>,
    /// Whether it buys a stock: nothing else can carry a stop.
    pub buys_stock: bool,
}

/// A sale about to be made for a row, for `Exits::exit_sale`.
pub(crate) struct ExitSelling<'a> {
    pub client_order_id: &'a str,
    pub symbol: &'a str,
    /// None: not a sale of a number of shares.
    pub qty: Option<&'a str>,
    pub limit_price: Option<&'a str>,
}

/// What a change to a row came to.
#[derive(Debug, Clone, PartialEq)]
pub enum ExitMoved {
    Done(Box<ExitRow>),
    /// Nothing changed: the row is at another version or in a state that does not allow this.
    /// Here as it is now.
    Lost(Box<ExitRow>),
    /// Nothing changed, and why, in words for the owner.
    Refused(String),
    /// No such row.
    Unknown,
}

const COLS: &str = "id, mode, account_key, symbol, status, version, base_qty, cut_qty, entry, about, stop_kind, stop_value, stop_price, high, target_kind, target_value, target_price, sale, no_lower, floor_pct, floor_price, firing, detail, checked_at, bid, src, created_at, since, sell_now";

const OPEN: &str = "status IN ('waiting', 'on', 'selling', 'needs_you')";

fn mode(b: Book) -> &'static str {
    match b {
        Book::Paper => "paper",
        Book::Live => "live",
    }
}

fn num(text: &str) -> i128 {
    units(text).unwrap_or(0)
}

fn leg(kind: Option<String>, value: Option<String>) -> Option<ExitLeg> {
    kind.zip(value).map(|(kind, value)| ExitLeg { kind, value })
}

fn plan_of(text: Option<String>) -> Result<Option<ExitPlan>> {
    text.map(|t| serde_json::from_str(&t).context("a kept stop plan cannot be read"))
        .transpose()
}

/// The row with the shares it covers, worked out.
fn load(c: &Connection, t: &Tables, id: i64) -> Result<Option<ExitRow>> {
    let found = c
        .query_row(
            &format!("SELECT {COLS} FROM {} WHERE id = ?1", t.exits),
            [id],
            |r| {
                let row = ExitRow {
                    id: r.get(0)?,
                    book: match r.get::<_, String>(1)?.as_str() {
                        "live" => Book::Live,
                        _ => Book::Paper,
                    },
                    account_key: r.get(2)?,
                    symbol: r.get(3)?,
                    status: r.get(4)?,
                    version: r.get(5)?,
                    qty: String::new(),
                    free: String::new(),
                    entry: r.get(8)?,
                    about: r.get(9)?,
                    plan: ExitPlan {
                        stop: leg(r.get(10)?, r.get(11)?),
                        target: leg(r.get(14)?, r.get(15)?),
                        sale: r.get(17)?,
                        no_lower: r.get(18)?,
                        floor_pct: r.get(19)?,
                    },
                    prices: ExitPrices {
                        stop: r.get(12)?,
                        target: r.get(16)?,
                        floor: r.get(20)?,
                    },
                    high: r.get(13)?,
                    firing: r.get(21)?,
                    sell_now: r.get(28)?,
                    detail: r.get(22)?,
                    checked_at: r.get(23)?,
                    bid: r.get(24)?,
                    src: r.get(25)?,
                    created_at: r.get(26)?,
                    since: r.get(27)?,
                    buys: vec![],
                    sales: vec![],
                    others: vec![],
                };
                Ok((row, r.get::<_, String>(6)?, r.get::<_, String>(7)?))
            },
        )
        .optional()?;
    let Some((mut row, base, cut)) = found else {
        return Ok(None);
    };
    let mut st = c.prepare(
        &format!("SELECT client_order_id, filled, avg_price, state, plan FROM {} WHERE exit_id = ?1 ORDER BY rowid", t.buys),
    )?;
    let buys = st
        .query_map([id], |r| {
            Ok((
                ExitBuy {
                    client_order_id: r.get(0)?,
                    filled: r.get(1)?,
                    avg_price: r.get(2)?,
                    state: r.get(3)?,
                    plan: None,
                },
                r.get::<_, Option<String>>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (mut b, plan) in buys {
        b.plan = plan_of(plan)?;
        row.buys.push(b);
    }
    let mut st = c.prepare(
        &format!("SELECT client_order_id, version, kind, asked, limit_price, filled, state FROM {} WHERE exit_id = ?1 ORDER BY rowid", t.sales),
    )?;
    row.sales = st
        .query_map([id], |r| {
            Ok(ExitSale {
                client_order_id: r.get(0)?,
                version: r.get(1)?,
                side: r.get(2)?,
                asked: r.get(3)?,
                limit_price: r.get(4)?,
                filled: r.get(5)?,
                state: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut st = c.prepare(
        &format!("SELECT client_order_id, asked, spare, filled, cut, held, state, seen_at FROM {} WHERE exit_id = ?1 ORDER BY rowid", t.others),
    )?;
    row.others = st
        .query_map([id], |r| {
            Ok(ExitOther {
                client_order_id: r.get(0)?,
                asked: r.get(1)?,
                spare: r.get(2)?,
                filled: r.get(3)?,
                cut: r.get(4)?,
                held: r.get(5)?,
                state: r.get(6)?,
                seen_at: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let had = num(&base) - num(&cut) + row.buys.iter().map(|b| num(&b.filled)).sum::<i128>();
    let gone = |whole: &[ExitOrderState]| -> i128 {
        row.sales
            .iter()
            .map(|s| match whole.contains(&s.state) {
                true => num(&s.asked).max(num(&s.filled)),
                false => num(&s.filled),
            })
            .sum()
    };
    let qty = had - gone(&[ExitOrderState::Unknown]);
    let free = had - gone(&[ExitOrderState::Unknown, ExitOrderState::Working]);
    (row.qty, row.free) = (units_text(qty), units_text(free));
    Ok(Some(row))
}

fn found(c: &Connection, t: &Tables, id: i64) -> Result<ExitRow> {
    load(c, t, id)?.context("a stop's row is gone")
}

fn open_on(
    c: &Connection,
    t: &Tables,
    book: Book,
    account_key: &str,
    symbol: &str,
) -> Result<Option<ExitRow>> {
    let id: Option<i64> = c
        .query_row(
            &format!(
                "SELECT id FROM {} WHERE mode = ?1 AND account_key = ?2 AND symbol = ?3 AND {OPEN}",
                t.exits
            ),
            params![mode(book), account_key, symbol],
            |r| r.get(0),
        )
        .optional()?;
    id.map(|id| found(c, t, id)).transpose()
}

fn listed(
    c: &Connection,
    t: &Tables,
    book: Book,
    closed_since: Option<&str>,
) -> Result<Vec<ExitRow>> {
    let mut st = c.prepare(&format!(
        "SELECT id FROM {} WHERE mode = ?1 AND ({OPEN} OR since >= ?2) ORDER BY id",
        t.exits
    ))?;
    let ids: Vec<i64> = st
        .query_map(params![mode(book), closed_since], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    ids.into_iter().map(|id| found(c, t, id)).collect()
}

fn switch_in(c: &Connection, t: &Tables) -> Result<ExitSwitch> {
    Ok(c.query_row(
        &format!(
            "SELECT is_on, set_by, set_at, sig FROM {} WHERE id = 1",
            t.live
        ),
        [],
        |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()?)
}

/// An order's status, and the state, size and price filled last read; None for no such row.
type OrderNow = (String, Option<String>, Option<String>, Option<String>);

fn order_now(
    c: &Connection,
    t: &Tables,
    book: Book,
    client_order_id: &str,
) -> Result<Option<OrderNow>> {
    Ok(c.query_row(
        &format!(
            "SELECT status, state, filled_qty, filled_avg_price FROM {} WHERE client_order_id = ?1",
            (t.orders)(book)
        ),
        [client_order_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()?)
}

/// The shares an order asked for; None for a dollar order and for no such row.
fn order_qty(
    c: &Connection,
    t: &Tables,
    book: Book,
    client_order_id: &str,
) -> Result<Option<i128>> {
    let sql = format!(
        "SELECT qty FROM {} WHERE client_order_id = ?1",
        (t.orders)(book)
    );
    let qty: Option<Option<String>> = c
        .query_row(&sql, [client_order_id], |r| r.get(0))
        .optional()?;
    Ok(qty.flatten().as_deref().and_then(units))
}

/// The usual setup's one row, and what the change log calls it. The name is from when only one
/// broker had stops.
const PRESET: &str = "alpaca_exit_preset";

/// The words on a buy that was changed at the broker: this app only cancels, and does not know the
/// order that took its place.
pub const CHANGED: &str =
    "You changed this buy outside JZ Terminal, so the stop does not cover its new order.";

/// How far an order is known from its row, what filled, at what price, and whether another order
/// took its place at the broker.
fn seen(
    c: &Connection,
    t: &Tables,
    book: Book,
    client_order_id: &str,
) -> Result<(ExitOrderState, i128, Option<i128>, bool)> {
    let Some((status, state, filled, avg)) = order_now(c, t, book, client_order_id)? else {
        return Ok((ExitOrderState::Unknown, 0, None, false));
    };
    let replaced = state.is_some() && state.as_deref() == t.replaced;
    let read = match filled.as_deref() {
        None if status != "sent" => Some(0),
        None => None,
        Some(t) => units(t),
    };
    let over = state.is_some_and(|s| t.done.contains(&s.as_str()));
    let how = match status.as_str() {
        "refused" | "not_sent" if read.is_some() => ExitOrderState::Settled,
        "sent" if !over => ExitOrderState::Working,
        // Finished, but not how much of it filled: not settled.
        "sent" if read.is_some() => ExitOrderState::Settled,
        _ => ExitOrderState::Unknown,
    };
    let avg = avg.as_deref().and_then(units).filter(|p| *p > 0);
    Ok((how, read.unwrap_or(0), avg, replaced))
}

/// Shares coming under a row, and the plan and trailing start that come with them.
struct More<'a> {
    qty: i128,
    /// What they cost together (billionths of billionths); None when it is not known.
    cost: Option<i128>,
    trail_from: Option<String>,
    plan: Option<&'a ExitPlan>,
}

/// Puts more shares, or a new plan, on a row: its entry, prices and status from there. Call it
/// before the shares themselves are written. A price that cannot be worked out never drops the
/// shares: the row then needs its owner.
fn cover(
    tx: &Transaction<'_>,
    t: &Tables,
    id: i64,
    m: More,
    pricer: ExitPricer,
    now: &str,
) -> Result<()> {
    let row = found(tx, t, id)?;
    let had = num(&row.qty);
    // With every share before these gone, nothing of theirs counts for the new ones.
    let afresh =
        had == 0 && m.qty > 0 && row.sales.iter().all(|s| s.state == ExitOrderState::Settled);
    let entry = if m.qty == 0 {
        row.entry.clone()
    } else if had == 0 {
        m.cost.map(|c| units_text(c / m.qty))
    } else {
        row.entry
            .as_deref()
            .and_then(units)
            .zip(m.cost)
            .map(|(e, c)| units_text((had * e + c) / (had + m.qty)))
    };
    let plan = m.plan.unwrap_or(&row.plan);
    let high = match (plan.trails(), row.high.as_ref().filter(|_| !afresh)) {
        (false, _) => None,
        (true, Some(h)) => Some(h.clone()),
        (true, None) => m.trail_from.or_else(|| entry.clone()),
    };
    let (prices, fault) = match pricer(plan, entry.as_deref(), high.as_deref()) {
        Ok(p) => (p, None),
        Err(w) => (row.prices.clone(), Some(w)),
    };
    let status = match (row.status, &fault) {
        (ExitStatus::Waiting | ExitStatus::On, Some(_)) => ExitStatus::NeedsYou,
        (ExitStatus::Waiting, None) => ExitStatus::On,
        (s, _) => s,
    };
    let moved = status != row.status;
    let detail = match fault {
        Some(w) if moved => w,
        _ if moved => String::new(),
        _ => row.detail.clone(),
    };
    tx.execute(
        &format!("UPDATE {} SET status = ?2, version = version + ?3, entry = ?4, high = ?5, detail = ?6, since = ?7 WHERE id = ?1", t.exits),
        params![
            id,
            status.word(),
            (moved || *plan != row.plan) as i64,
            entry,
            high,
            detail,
            if moved { now } else { &row.since }
        ],
    )?;
    write_plan(tx, t, id, plan, &prices)
}

fn write_plan(c: &Connection, t: &Tables, id: i64, p: &ExitPlan, at: &ExitPrices) -> Result<()> {
    let (stop, target) = (p.stop.as_ref(), p.target.as_ref());
    c.execute(
        &format!("UPDATE {} SET stop_kind = ?2, stop_value = ?3, stop_price = ?4, target_kind = ?5, target_value = ?6, target_price = ?7, \
         sale = ?8, no_lower = ?9, floor_pct = ?10, floor_price = ?11 WHERE id = ?1", t.exits),
        params![
            id,
            stop.map(|l| &l.kind),
            stop.map(|l| &l.value),
            stop.and(at.stop.as_ref()),
            target.map(|l| &l.kind),
            target.map(|l| &l.value),
            target.and(at.target.as_ref()),
            p.sale,
            p.no_lower,
            p.floor_pct,
            at.floor
        ],
    )?;
    Ok(())
}

fn set_status(
    c: &Connection,
    t: &Tables,
    row: &ExitRow,
    to: ExitStatus,
    words: &str,
    now: &str,
) -> Result<()> {
    let n = c.execute(
        &format!(
            "UPDATE {} SET status = ?3, version = version + 1, detail = ?4, since = ?5, \
         firing = CASE WHEN ?3 = 'on' THEN NULL ELSE firing END, \
         sell_now = CASE WHEN ?3 = 'on' THEN 0 ELSE sell_now END WHERE id = ?1 AND version = ?2",
            t.exits
        ),
        params![row.id, row.version, to.word(), words, now],
    )?;
    if n != 1 {
        bail!("a stop's row changed under its own transaction");
    }
    Ok(())
}

fn cut_by(tx: &Connection, t: &Tables, id: i64, more: i128) -> Result<()> {
    let cut: String = tx.query_row(
        &format!("SELECT cut_qty FROM {} WHERE id = ?1", t.exits),
        [id],
        |r| r.get(0),
    )?;
    tx.execute(
        &format!("UPDATE {} SET cut_qty = ?2 WHERE id = ?1", t.exits),
        params![id, units_text(num(&cut) + more)],
    )?;
    Ok(())
}

fn set_spare(tx: &Connection, t: &Tables, id: i64, o: &ExitOther, spare: i128) -> Result<()> {
    tx.execute(
        &format!(
            "UPDATE {} SET spare = ?3 WHERE exit_id = ?1 AND client_order_id = ?2",
            t.others
        ),
        params![id, o.client_order_id, units_text(spare)],
    )?;
    Ok(())
}

/// Takes what the owner's own sells have filled off a row, the shares it does not cover first.
/// What is over the cover now stays owed: the buy whose shares they sold may not be read yet.
fn follow_others(tx: &Connection, t: &Tables, row: &ExitRow, now: &str) -> Result<()> {
    if row.others.is_empty() {
        return Ok(());
    }
    let mut left = num(&found(tx, t, row.id)?.qty);
    let mut taken = 0;
    for o in &found(tx, t, row.id)?.others {
        let (had, cut) = (num(&o.filled), num(&o.cut));
        let (state, filled) = if o.state == ExitOrderState::Settled {
            (o.state, had)
        } else {
            let (state, filled, _, _) = seen(tx, t, row.book, &o.client_order_id)?;
            (state, filled.max(had))
        };
        let more = (filled - num(&o.spare) - cut).clamp(0, left);
        if (state, filled, more) == (o.state, had, 0) {
            continue;
        }
        (left, taken) = (left - more, taken + more);
        tx.execute(
            &format!("UPDATE {} SET state = ?3, filled = ?4, cut = ?5, \
             seen_at = CASE WHEN ?6 THEN ?7 ELSE seen_at END WHERE exit_id = ?1 AND client_order_id = ?2", t.others),
            params![
                row.id,
                o.client_order_id,
                state.word(),
                units_text(filled),
                units_text(cut + more),
                filled > had,
                now
            ],
        )?;
    }
    if taken > 0 {
        cut_by(tx, t, row.id, taken)?;
    }
    Ok(())
}

/// How many shares of a sell by hand come from those the row does not cover. Where something is
/// not known it is the smaller number: that ends a stop's hold on shares too early and says so,
/// where the larger one would let an old stop sell shares bought later.
fn spare_of(tx: &Connection, t: &Tables, row: &ExitRow, a: &ExitOtherAsk) -> Result<i128> {
    let Some(held) = units(a.held) else {
        return Ok(0);
    };
    let listed = |cid: &str| a.open.iter().find(|o| o.client_order_id == cid);
    let open = |s: ExitOrderState| s != ExitOrderState::Settled;
    let mut spare = held - num(&row.qty);
    for s in &row.sales {
        // Counted as sold, and perhaps held still.
        if s.state == ExitOrderState::Unknown {
            spare -= (num(&s.asked) - num(&s.filled)).max(0);
        }
    }
    let lately: Vec<String> = tx
        .prepare(&format!(
            "SELECT filled FROM {} WHERE exit_id = ?1 AND created_at > ?2",
            t.sales
        ))?
        .query_map(params![row.id, a.fresh], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    spare -= lately.iter().map(|f| num(f)).sum::<i128>();
    // Bought under the row, and not counted there yet.
    for b in row.buys.iter().filter(|b| open(b.state)) {
        let filled = match listed(&b.client_order_id) {
            Some(o) => units(&o.filled),
            None => order_qty(tx, t, row.book, &b.client_order_id)?,
        };
        let Some(filled) = filled else { return Ok(0) };
        spare -= (filled - num(&b.filled)).max(0);
    }
    // On sale already.
    for o in a.open.iter().filter(|o| o.sell) {
        if row
            .sales
            .iter()
            .any(|s| s.client_order_id == o.client_order_id)
        {
            continue;
        }
        let filled = units(&o.filled).unwrap_or(0);
        let mine = row.others.iter();
        spare -= match mine
            .into_iter()
            .find(|m| m.client_order_id == o.client_order_id)
        {
            Some(m) => (num(&m.spare) - filled).max(0),
            None => match o.asked.as_deref().and_then(units) {
                Some(n) => (n - filled).max(0),
                None => return Ok(0),
            },
        };
    }
    // Sold by hand a moment ago, and perhaps in `held` still.
    let new = |o: &ExitOther| {
        open(o.state) && listed(&o.client_order_id).is_none()
            || o.seen_at.as_deref().is_some_and(|t| t > a.fresh)
    };
    if let Some(first) = row.others.iter().position(new) {
        let mut sold = 0;
        for o in &row.others[first..] {
            sold += match &o.asked {
                Some(n) if open(o.state) && listed(&o.client_order_id).is_none() => num(n),
                None if open(o.state) => return Ok(0),
                _ => num(&o.filled),
            };
        }
        let gone = (num(&row.others[first].held) - held).max(0);
        spare -= (sold - gone).max(0);
    }
    Ok(spare.max(0))
}

/// A kept plan, read back at its Send or Start.
struct Asked {
    book: String,
    account_key: String,
    symbol: String,
    plan: ExitPlan,
    about: String,
    protect_qty: Option<String>,
    joins: Option<i64>,
    joins_plan: Option<ExitPlan>,
    expires_at: String,
    spent: bool,
}

fn asked(c: &Connection, t: &Tables, preview_ref: &str) -> Result<Option<Asked>> {
    let r = c
        .query_row(
            &format!("SELECT mode, account_key, symbol, plan, about, protect_qty, joins, joins_plan, expires_at, spent_at FROM {} WHERE preview_ref = ?1", t.plans),
            [preview_ref],
            |r| {
                Ok((
                    (r.get(0)?, r.get(1)?, r.get(2)?),
                    r.get::<_, String>(3)?,
                    (r.get(4)?, r.get(5)?, r.get(6)?),
                    r.get::<_, Option<String>>(7)?,
                    r.get(8)?,
                    r.get::<_, Option<String>>(9)?,
                ))
            },
        )
        .optional()?;
    let Some(((book, account_key, symbol), plan, (about, protect_qty, joins), jp, expires_at, s)) =
        r
    else {
        return Ok(None);
    };
    Ok(Some(Asked {
        book,
        account_key,
        symbol,
        plan: plan_of(Some(plan))?.context("a kept stop plan is empty")?,
        about,
        protect_qty,
        joins,
        joins_plan: plan_of(jp)?,
        expires_at,
        spent: s.is_some(),
    }))
}

/// The row the asked plan goes on, made when there is none, and whether it changes that row's
/// plan. Err: what the Send or Start answers instead.
fn row_for(
    tx: &Transaction<'_>,
    t: &Tables,
    book: Book,
    a: &Asked,
    pricer: ExitPricer,
    now: &str,
) -> Result<std::result::Result<(i64, bool), ExitNo>> {
    let open = open_on(tx, t, book, &a.account_key, &a.symbol)?;
    if let Some(row) = open {
        if matches!(row.status, ExitStatus::Selling | ExitStatus::NeedsYou) {
            return Ok(Err(ExitNo::Busy(Box::new(row))));
        }
        // Compared by the plan and not the version: a first fill raises the version too, and
        // changes nothing the Preview showed.
        if a.joins != Some(row.id) || a.joins_plan.as_ref() != Some(&row.plan) {
            return Ok(Err(ExitNo::Changed));
        }
        // An earlier buy may still bring its own plan, and this one is the owner's later word.
        let later = row.buys.iter().any(|b| b.plan.is_some());
        return Ok(Ok((row.id, later || a.plan != row.plan)));
    }
    if a.joins.is_some() {
        return Ok(Err(ExitNo::Changed));
    }
    let Ok(prices) = pricer(&a.plan, Some(&a.about), None) else {
        return Ok(Err(ExitNo::Changed));
    };
    // The plan is written right after; the row must have a side to be written at all.
    tx.execute(
        &format!("INSERT INTO {} (mode, account_key, symbol, status, about, stop_kind, stop_value, sale, floor_pct, created_at, since) \
         VALUES (?1, ?2, ?3, 'waiting', ?4, 'pct', '0', 'market', ?5, ?6, ?6)", t.exits),
        params![
            mode(book),
            a.account_key,
            a.symbol,
            a.about,
            a.plan.floor_pct,
            now
        ],
    )?;
    let id = tx.last_insert_rowid();
    write_plan(tx, t, id, &a.plan, &prices)?;
    Ok(Ok((id, false)))
}

/// Ends the rows of `ids` that are not selling. The ids ended.
fn end_named(
    tx: &Transaction<'_>,
    t: &Tables,
    book: Book,
    ids: &[i64],
    words: &str,
    now: &str,
) -> Result<Vec<i64>> {
    let mut ended = vec![];
    for id in ids {
        let Some(row) = load(tx, t, *id)? else {
            continue;
        };
        if row.book == book && row.status.open() && row.status != ExitStatus::Selling {
            set_status(tx, t, &row, ExitStatus::Ended, words, now)?;
            ended.push(*id);
        }
    }
    Ok(ended)
}

/// A waiting buy's plan after its owner changed the row's: the later word wins, side by side.
fn carried(kept: &ExitPlan, old: &ExitPlan, new: &ExitPlan) -> Option<ExitPlan> {
    let mut p = kept.clone();
    if old.stop != new.stop {
        p.stop = new.stop.clone();
    }
    if old.target != new.target {
        p.target = new.target.clone();
    }
    if (&old.sale, &old.no_lower) != (&new.sale, &new.no_lower) {
        (p.sale, p.no_lower) = (new.sale.clone(), new.no_lower.clone());
    }
    if p.stop.is_none() {
        (p.sale, p.no_lower) = (at_market(), None);
    }
    (p.stop.is_some() || p.target.is_some()).then_some(p)
}

/// Rows, plans and moves. Times are `store::stamp`s. The watcher and the routes own the words.
impl Exits<'_> {
    /// Keeps a plan as its Preview shows it. Keep it before the Preview's own hold, so no Preview
    /// can be sent without the plan it showed. Only for a plan that will start something: with
    /// the LIVE switch off keep nothing, and the Send then goes as an ordinary one.
    pub fn exit_keep(self, a: &ExitAsk) -> Result<()> {
        let t = self.t;
        let bad = |t: &str| units(t).is_none_or(|n| n <= 0);
        if bad(a.about) || a.protect_qty.is_some_and(bad) || a.account_key.is_empty() {
            bail!("a stop plan needs an account, a price and a size");
        }
        let text = serde_json::to_string::<ExitPlan>;
        self.store.conn().execute(
            &format!("INSERT INTO {} (preview_ref, mode, account_key, symbol, plan, about, protect_qty, joins, joins_plan, created_at, expires_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)", t.plans),
            params![
                a.preview_ref,
                mode(a.book),
                a.account_key,
                a.symbol,
                text(a.plan)?,
                a.about,
                a.protect_qty,
                a.joins.map(|r| r.id),
                a.joins.map(|r| text(&r.plan)).transpose()?,
                a.created_at,
                a.expires_at
            ],
        )?;
        Ok(())
    }

    /// The part of a buy's Send that is the same for every broker, in the transaction of its take:
    /// the row of the plan kept with this Preview, started as waiting or joined. None: no plan was
    /// kept, and the take stands alone. Err: the plan can no longer go as shown, and the caller
    /// must not commit, so that nothing at all is taken.
    /// `exits_on` reads the LIVE switch and is asked only for LIVE.
    pub(crate) fn exit_take_in(
        self,
        tx: &Transaction<'_>,
        book: Book,
        buy: &ExitTaken,
        now: &str,
        exits_on: impl FnOnce(ExitSwitch) -> bool,
        pricer: ExitPricer,
    ) -> Result<Option<std::result::Result<Box<ExitRow>, ExitNo>>> {
        let t = self.t;
        let Some(a) = asked(tx, t, buy.preview_ref)? else {
            return Ok(None);
        };
        if book == Book::Live && !exits_on(switch_in(tx, t)?) {
            return Ok(Some(Err(ExitNo::LiveOff)));
        }
        if a.book != mode(book)
            || a.protect_qty.is_some()
            || !buy.buys_stock
            || buy.symbol != a.symbol
            || buy.account_key != Some(a.account_key.as_str())
        {
            return Ok(Some(Err(ExitNo::Changed)));
        }
        let (id, changes) = match row_for(tx, t, book, &a, pricer, now)? {
            Ok(on) => on,
            Err(no) => return Ok(Some(Err(no))),
        };
        // A sell that is over sold none of the shares this buy will bring.
        let row = found(tx, t, id)?;
        for o in &row.others {
            if o.state == ExitOrderState::Settled {
                set_spare(tx, t, id, o, num(&o.filled) - num(&o.cut))?;
            }
        }
        tx.execute(
            &format!("INSERT INTO {} (client_order_id, exit_id, state, plan, created_at) VALUES (?1, ?2, 'unknown', ?3, ?4)", t.buys),
            params![
                buy.client_order_id,
                id,
                changes
                    .then(|| serde_json::to_string(&a.plan))
                    .transpose()?,
                now
            ],
        )?;
        Ok(Some(Ok(Box::new(found(tx, t, id)?))))
    }

    /// Starts a kept plan on shares already held (`protect_qty`), or adds them to the open row it
    /// was shown to join. `price_now`: a fresh bid, where a new trailing stop counts from. The
    /// caller has read that the shares are held, are not under that row already, and that
    /// nothing would sell at once.
    pub fn exit_protect(
        self,
        book: Book,
        preview_ref: &str,
        price_now: &str,
        now: &str,
        exits_on: impl FnOnce(ExitSwitch) -> bool,
        pricer: ExitPricer,
    ) -> Result<std::result::Result<Box<ExitRow>, ExitNo>> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let kept = asked(&tx, t, preview_ref)?.filter(|a| a.book == mode(book));
        let Some((a, qty)) = kept.and_then(|a| a.protect_qty.clone().map(|q| (a, q))) else {
            return Ok(Err(ExitNo::Unknown));
        };
        if a.spent {
            return Ok(Err(ExitNo::Spent));
        }
        if a.expires_at.as_str() <= now {
            return Ok(Err(ExitNo::Expired));
        }
        if book == Book::Live && !exits_on(switch_in(&tx, t)?) {
            return Ok(Err(ExitNo::LiveOff));
        }
        let (id, changes) = match row_for(&tx, t, book, &a, pricer, now)? {
            Ok(on) => on,
            Err(no) => return Ok(Err(no)),
        };
        let row = found(&tx, t, id)?;
        let version = row.version;
        // Every share held is covered from here on, so what they still sell is of the row's.
        for o in &row.others {
            set_spare(&tx, t, id, o, num(&o.filled) - num(&o.cut))?;
        }
        let more = More {
            qty: num(&qty),
            cost: Some(num(&qty) * num(&a.about)),
            trail_from: Some(price_now.into()),
            plan: changes.then_some(&a.plan),
        };
        cover(&tx, t, id, more, pricer, now)?;
        let base: String = tx.query_row(
            &format!("SELECT base_qty FROM {} WHERE id = ?1", t.exits),
            [id],
            |r| r.get(0),
        )?;
        tx.execute(
            &format!("UPDATE {} SET plan = NULL WHERE exit_id = ?1", t.buys),
            [id],
        )?;
        // The owner's own change, so it raises the version even with the plan as it was.
        tx.execute(
            &format!(
                "UPDATE {} SET base_qty = ?2, version = MAX(version, ?3 + 1) WHERE id = ?1",
                t.exits
            ),
            params![id, units_text(num(&base) + num(&qty)), version],
        )?;
        tx.execute(
            &format!(
                "UPDATE {} SET spent_at = ?2 WHERE preview_ref = ?1",
                t.plans
            ),
            params![preview_ref, now],
        )?;
        let row = found(&tx, t, id)?;
        if row.status != ExitStatus::On {
            return Ok(Err(ExitNo::Changed));
        }
        tx.commit()?;
        Ok(Ok(Box::new(row)))
    }

    /// Brings a row up to its order rows: call it after any answer or read of an order that is
    /// one of its buys or sales, and on every look. Doing it twice changes nothing.
    /// - what a sell by hand has filled comes off the cover (`exit_other`);
    /// - a buy's fill comes under cover at the running average, and the first one turns waiting to on;
    /// - a buy that carried a changed plan puts it on at its first fill, or once a sale in hand is over;
    /// - a waiting row whose buys all finished with nothing filled ends;
    /// - a buy changed at the broker itself is said in `detail`, and a row left waiting for nothing
    ///   else needs its owner: the caller tells them;
    /// - fills whose price cannot be worked out turn the row to needs_you, with the shares covered.
    ///
    /// It never moves a selling row: see `exit_to`. None: no such row.
    pub fn exit_follow(self, id: i64, pricer: ExitPricer, now: &str) -> Result<Option<ExitRow>> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(row) = load(&tx, t, id)? else {
            return Ok(None);
        };
        if !row.status.open() {
            return Ok(Some(row));
        }
        for s in row
            .sales
            .iter()
            .filter(|s| s.state != ExitOrderState::Settled)
        {
            let (state, filled, _, _) = seen(&tx, t, row.book, &s.client_order_id)?;
            tx.execute(
                &format!(
                    "UPDATE {} SET state = ?2, filled = ?3 WHERE client_order_id = ?1",
                    t.sales
                ),
                params![
                    s.client_order_id,
                    state.word(),
                    units_text(filled.max(num(&s.filled)))
                ],
            )?;
        }
        // Before the buys: shares sold first are no part of the average with the next ones.
        follow_others(&tx, t, &row, now)?;
        let mut changed = false;
        for b in &row.buys {
            if b.state == ExitOrderState::Settled && b.plan.is_none() {
                continue;
            }
            let (state, filled, avg, replaced) = seen(&tx, t, row.book, &b.client_order_id)?;
            let had = num(&b.filled);
            let more = (filled - had).max(0);
            if more > 0 && avg.is_none() && state != ExitOrderState::Settled {
                // Its price comes with a later read.
                continue;
            }
            let was = b.avg_price.as_deref().and_then(units);
            let ripe = b
                .plan
                .as_ref()
                .filter(|_| filled > 0 && !matches!(row.status, ExitStatus::Selling));
            if more > 0 || ripe.is_some() {
                let cost = avg.zip(if had == 0 { Some(0) } else { was }).map(|(a, w)| {
                    // An average is rounded, so the newest shares' own cost can come out under zero.
                    match filled * a - had * w {
                        c if c > 0 => c,
                        _ => more * a,
                    }
                });
                let m = More {
                    qty: more,
                    cost,
                    trail_from: avg.map(units_text),
                    plan: ripe,
                };
                cover(&tx, t, id, m, pricer, now)?;
            }
            if ripe.is_some() {
                // The plans of the buys sent before this one are older words.
                tx.execute(
                    &format!(
                        "UPDATE {buys} SET plan = NULL WHERE exit_id = ?1 AND rowid < \
                     (SELECT rowid FROM {buys} WHERE client_order_id = ?2)",
                        buys = t.buys
                    ),
                    params![id, b.client_order_id],
                )?;
            }
            let done = ripe.is_some() || (state == ExitOrderState::Settled && filled == 0);
            changed |= replaced && b.state != ExitOrderState::Settled;
            tx.execute(
                &format!(
                    "UPDATE {} SET state = ?2, filled = ?3, avg_price = COALESCE(?4, avg_price), \
                 plan = CASE WHEN ?5 THEN NULL ELSE plan END WHERE client_order_id = ?1",
                    t.buys
                ),
                params![
                    b.client_order_id,
                    state.word(),
                    units_text(had + more),
                    avg.map(units_text),
                    done
                ],
            )?;
        }
        // Shares bought and sold again before either was read.
        follow_others(&tx, t, &row, now)?;
        let row = found(&tx, t, id)?;
        if row.status == ExitStatus::Waiting
            && row.buys.iter().all(|b| b.state == ExitOrderState::Settled)
        {
            // Its new order may still fill, so the row stays until its owner takes it off.
            let (to, words) = if changed {
                let words = format!("{CHANGED} Take this off, and press Protect once it fills.");
                (ExitStatus::NeedsYou, words)
            } else {
                let words = "The buy did not fill, so there is nothing to watch.";
                (ExitStatus::Ended, words.to_string())
            };
            set_status(&tx, t, &row, to, &words, now)?;
        } else if changed {
            tx.execute(
                &format!("UPDATE {} SET detail = ?2 WHERE id = ?1", t.exits),
                params![id, CHANGED],
            )?;
        }
        let row = found(&tx, t, id)?;
        tx.commit()?;
        Ok(Some(row))
    }

    /// Puts a changed plan on a row (from `engine::exits::moved` or `without`), decided on
    /// `version`. Lost while it sells. A later buy still waiting to fill takes the change too, so
    /// the owner's last word stands. A row that needs its owner takes it and still needs them.
    pub fn exit_edit(
        self,
        id: i64,
        version: i64,
        plan: &ExitPlan,
        pricer: ExitPricer,
        words: &str,
    ) -> Result<ExitMoved> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(row) = load(&tx, t, id)? else {
            return Ok(ExitMoved::Unknown);
        };
        if row.version != version || !row.status.open() || row.status == ExitStatus::Selling {
            return Ok(ExitMoved::Lost(Box::new(row)));
        }
        if plan.trails() && !row.plan.trails() {
            return Ok(ExitMoved::Refused(
                "This stop does not trail. Take it off and put a trailing one on.".into(),
            ));
        }
        let entry = row.entry.as_deref().unwrap_or(&row.about);
        let high = row.high.as_deref().filter(|_| plan.trails());
        let prices = match pricer(plan, Some(entry), high) {
            Ok(p) => p,
            Err(w) => return Ok(ExitMoved::Refused(w)),
        };
        tx.execute(
            &format!(
                "UPDATE {} SET version = version + 1, high = ?2, \
             detail = CASE WHEN status = 'needs_you' THEN detail ELSE ?3 END WHERE id = ?1",
                t.exits
            ),
            params![id, high, words],
        )?;
        write_plan(&tx, t, id, plan, &prices)?;
        for b in &row.buys {
            let Some(kept) = &b.plan else { continue };
            let p = carried(kept, &row.plan, plan)
                .map(|p| serde_json::to_string(&p))
                .transpose()?;
            tx.execute(
                &format!("UPDATE {} SET plan = ?2 WHERE client_order_id = ?1", t.buys),
                params![b.client_order_id, p],
            )?;
        }
        let row = found(&tx, t, id)?;
        tx.commit()?;
        Ok(ExitMoved::Done(Box::new(row)))
    }

    /// Raises a trailing stop's high, and its stop with it. Bookkeeping: the version stays. None:
    /// nothing changed (not on, not trailing, or not higher).
    pub fn exit_high(self, id: i64, high: &str, pricer: ExitPricer) -> Result<Option<ExitRow>> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(row) = load(&tx, t, id)? else {
            return Ok(None);
        };
        let up = units(high).is_some_and(|h| h > num(row.trail_from()));
        if row.status != ExitStatus::On || !row.plan.trails() || !up {
            return Ok(None);
        }
        let Ok(prices) = pricer(&row.plan, row.entry.as_deref(), Some(high)) else {
            return Ok(None);
        };
        tx.execute(
            &format!("UPDATE {} SET high = ?2 WHERE id = ?1", t.exits),
            params![id, high],
        )?;
        write_plan(&tx, t, id, &row.plan, &prices)?;
        let row = found(&tx, t, id)?;
        tx.commit()?;
        Ok(Some(row))
    }

    /// Keeps the time of a good look, with the bid and where it came from. Bookkeeping.
    pub fn exit_checked(self, id: i64, at: &str, bid: Option<&str>, src: &str) -> Result<()> {
        let t = self.t;
        self.store.conn().execute(
            &format!(
                "UPDATE {} SET checked_at = ?2, bid = ?3, src = ?4 WHERE id = ?1 AND {OPEN}",
                t.exits
            ),
            params![id, at, bid, src],
        )?;
        Ok(())
    }

    /// The account holds only `held` of the stock, in two reads that agree: the cover comes down
    /// to that and stays down. `covered`: the row's `qty` before the first of those reads; when a
    /// fill has changed it since, the reads are older than the fill and nothing is done. None:
    /// nothing changed. It waits (None) while a sale of the row is not settled, or the shares
    /// that sale sold would be taken off twice. Bookkeeping: a row left with no shares stays on,
    /// and the caller ends it and says so, but not while a buy of it is unsettled.
    pub fn exit_held(self, id: i64, covered: &str, held: &str) -> Result<Option<ExitRow>> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some((row, held)) = load(&tx, t, id)?.zip(units(held)) else {
            return Ok(None);
        };
        let over = num(&row.qty) - held;
        let open = row.status.open() && row.status != ExitStatus::Waiting;
        if !open
            || over <= 0
            || row.qty != covered
            || row.sales.iter().any(|s| s.state != ExitOrderState::Settled)
        {
            return Ok(None);
        }
        cut_by(&tx, t, id, over)?;
        // A sell by hand not read to its end may be what sold them: its fills do not count twice.
        // After those, one that never got there: see `exit_turned_up`.
        let mut known = over;
        let open = |o: &&ExitOther| o.state != ExitOrderState::Settled;
        let none = |o: &&ExitOther| !open(o) && num(&o.filled) == 0;
        let others = row.others.iter();
        for o in others.clone().filter(open).chain(others.filter(none)) {
            let left = |a: &String| (num(a) - num(&o.spare) - num(&o.cut)).max(0);
            let n = known.min(o.asked.as_ref().map_or(known, left));
            known -= n;
            set_spare(&tx, t, id, o, num(&o.spare) + n)?;
        }
        let row = found(&tx, t, id)?;
        tx.commit()?;
        Ok(Some(row))
    }

    /// The broker has a SELL after all that was let go as never sent. Its order row is unanswered
    /// again, and so is its part of an open row, until it is read back. False: it was not let go.
    pub fn exit_turned_up(self, book: Book, client_order_id: &str) -> Result<bool> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sql = format!(
            "UPDATE {} SET status = 'unclear' WHERE client_order_id = ?1 AND status = 'not_sent' AND side = 'sell'",
            (t.orders)(book)
        );
        if tx.execute(&sql, [client_order_id])? == 0 {
            return Ok(false);
        }
        for list in [t.others, t.sales] {
            let sql = format!(
                "UPDATE {list} SET state = 'unknown' WHERE client_order_id = ?1 \
                 AND exit_id IN (SELECT id FROM {} WHERE {OPEN})",
                t.exits
            );
            tx.execute(&sql, [client_order_id])?;
        }
        let sql = format!(
            "SELECT exit_id FROM {} WHERE client_order_id = ?1 AND state = 'unknown'",
            t.sales
        );
        let own: Option<i64> = tx
            .query_row(&sql, [client_order_id], |r| r.get(0))
            .optional()?;
        // The shares it sold may have been missed in the account before: they come off once.
        if let Some(id) = own {
            let qty = num(&found(&tx, t, id)?.qty);
            cut_by(&tx, t, id, qty.min(0))?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Writes down a SELL its owner is about to send by hand, on the open row of that stock, if
    /// there is one: what it fills is then taken off the row by `exit_follow`. The row, as
    /// it is now; None when no row is open.
    pub fn exit_other(self, a: &ExitOtherAsk, now: &str) -> Result<Option<ExitRow>> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(row) = open_on(&tx, t, a.book, a.account_key, a.symbol)? else {
            return Ok(None);
        };
        let asked = a.asked.and_then(units);
        let spare = spare_of(&tx, t, &row, a)?;
        let spare = asked.map_or(spare, |n| spare.min(n));
        tx.execute(
            &format!("INSERT OR IGNORE INTO {} (exit_id, client_order_id, asked, spare, held, state, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, 'unknown', ?6)", t.others),
            params![
                row.id,
                a.client_order_id,
                asked.map(units_text),
                units_text(spare),
                a.held,
                now
            ],
        )?;
        let row = found(&tx, t, row.id)?;
        tx.commit()?;
        Ok(Some(row))
    }

    /// The same for the sells at the broker from before a row that covers every share held, each with
    /// what it had filled then: what it fills from there on is of the row's shares.
    pub fn exit_adopt(self, id: i64, sells: &[ExitListed], held: &str, now: &str) -> Result<()> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let book = found(&tx, t, id)?.book;
        for o in sells.iter().filter(|o| o.sell) {
            let Some(filled) = units(&o.filled) else {
                continue;
            };
            // One made outside this program has no row here to be followed by.
            if order_now(&tx, t, book, &o.client_order_id)?.is_none() {
                continue;
            }
            tx.execute(
                &format!("INSERT OR IGNORE INTO {} (exit_id, client_order_id, asked, spare, filled, held, state, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?4, ?5, 'working', ?6)", t.others),
                params![id, o.client_order_id, o.asked, units_text(filled), held, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// on to selling, for one side, decided on `version`: the one door to a sale, so a stop, a
    /// target and a drag that race have one winner. Ask `engine::exits::sale` first, and leave
    /// the row on when nothing can be sent now. `exits_on` reads the LIVE switch and is asked
    /// only for LIVE.
    pub fn exit_fire(
        self,
        id: i64,
        version: i64,
        side: ExitSide,
        words: &str,
        now: &str,
        exits_on: impl FnOnce(ExitSwitch) -> bool,
    ) -> Result<ExitMoved> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(row) = load(&tx, t, id)? else {
            return Ok(ExitMoved::Unknown);
        };
        if row.version != version || row.status != ExitStatus::On {
            return Ok(ExitMoved::Lost(Box::new(row)));
        }
        let leg = match side {
            ExitSide::Stop => &row.plan.stop,
            ExitSide::Target => &row.plan.target,
        };
        if leg.is_none() {
            return Ok(ExitMoved::Refused(format!(
                "There is no {} on it.",
                side.word()
            )));
        }
        if num(&row.free) == 0 {
            return Ok(ExitMoved::Refused("No shares are free to sell.".into()));
        }
        if row.book == Book::Live && !exits_on(switch_in(&tx, t)?) {
            return Ok(ExitMoved::Refused("Stops for real money are off.".into()));
        }
        tx.execute(
            &format!("UPDATE {} SET firing = ?2 WHERE id = ?1", t.exits),
            params![id, side.word()],
        )?;
        set_status(&tx, t, &row, ExitStatus::Selling, words, now)?;
        let row = found(&tx, t, id)?;
        tx.commit()?;
        Ok(ExitMoved::Done(Box::new(row)))
    }

    /// The owner's Sell now, decided on `version`: an on row begins to sell, and one already
    /// selling goes on as Sell now (its version stays, and a sale still open must end first, as
    /// ever). It sells as a stop does, at market and with no floor, until sold or stopped, with a
    /// stop on the row or without. The LIVE switch is not asked: this is the owner's own order.
    pub fn exit_sell_now(self, id: i64, version: i64, words: &str, now: &str) -> Result<ExitMoved> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(row) = load(&tx, t, id)? else {
            return Ok(ExitMoved::Unknown);
        };
        let selling = row.status == ExitStatus::Selling;
        if row.version != version || !(selling || row.status == ExitStatus::On) {
            return Ok(ExitMoved::Lost(Box::new(row)));
        }
        if !selling && num(&row.free) == 0 {
            return Ok(ExitMoved::Refused("No shares are free to sell.".into()));
        }
        tx.execute(
            &format!(
                "UPDATE {} SET firing = 'stop', sell_now = 1, detail = ?2 WHERE id = ?1",
                t.exits
            ),
            params![id, words],
        )?;
        if !selling {
            set_status(&tx, t, &row, ExitStatus::Selling, words, now)?;
        }
        let row = found(&tx, t, id)?;
        tx.commit()?;
        Ok(ExitMoved::Done(Box::new(row)))
    }

    /// Every other move, decided on `version`:
    /// - on or selling to needs_you;
    /// - selling to on: a target whose sale is over, or either side when nothing was sent;
    /// - selling to sold: every sale and every buy is settled, and no share is left, or only the
    ///   part of a share that no sale of this plan can take (a target or "no lower than" sells
    ///   whole shares), or that the broker does not take (`Tables::parts_stay`). That part is
    ///   covered no more: the words must say so;
    /// - selling to ended: no share is left, no sale of it sold any, and every sale and buy is
    ///   settled. Its shares went another way;
    /// - needs_you to on, by the owner: its prices are worked out again. The LIVE switch is not
    ///   asked, and with it off the row could never sell: the caller checks it first;
    /// - waiting, on or needs_you to ended.
    ///
    /// Any other pair is Lost.
    pub fn exit_to(
        self,
        id: i64,
        version: i64,
        to: ExitStatus,
        words: &str,
        pricer: ExitPricer,
        now: &str,
    ) -> Result<ExitMoved> {
        let t = self.t;
        use ExitStatus::*;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(row) = load(&tx, t, id)? else {
            return Ok(ExitMoved::Unknown);
        };
        let allowed = matches!(
            (row.status, to),
            (On | Selling, NeedsYou)
                | (Selling | NeedsYou, On)
                | (Selling, Sold)
                | (Waiting | On | Selling | NeedsYou, Ended)
        );
        if row.version != version || !allowed {
            return Ok(ExitMoved::Lost(Box::new(row)));
        }
        let refused = |w: &str| Ok(ExitMoved::Refused(w.into()));
        let mut mine = row.sales.iter().filter(|s| s.version == version);
        let unsettled = |s: &ExitSale| s.state != ExitOrderState::Settled;
        match (row.status, to) {
            (Selling, On) => {
                if mine.clone().any(unsettled) {
                    return refused("Its sale is not settled yet.");
                }
                if row.firing == Some(ExitSide::Stop) && mine.next().is_some() {
                    return refused("The stop was hit: it sells until it is sold or stopped.");
                }
            }
            (Selling, Sold | Ended) => {
                if row.sales.iter().any(unsettled) {
                    return refused("Its sale is not settled yet.");
                }
                // A closed row is not followed, so what such a buy still fills would go unwatched.
                if row.buys.iter().any(|b| b.state != ExitOrderState::Settled) {
                    return refused("A buy of it is not settled yet.");
                }
                if to == Ended && row.sales.iter().any(|s| num(&s.filled) > 0) {
                    return refused("It has sold some.");
                }
                let whole_only = (t.parts_stay
                    || !row.sell_now && (row.plan.stop.is_none() || row.plan.sale == "no_lower"))
                    && row.sales.iter().any(|s| num(&s.filled) > 0);
                let left = num(&row.qty);
                if left >= ONE || left > 0 && (to == Ended || !whole_only) {
                    return refused("There are shares left.");
                }
            }
            (NeedsYou, On) => {
                if num(&row.qty) == 0 {
                    return refused("No shares are covered.");
                }
                match pricer(&row.plan, row.entry.as_deref(), row.high.as_deref()) {
                    Ok(p) => write_plan(&tx, t, id, &row.plan, &p)?,
                    Err(w) => return Ok(ExitMoved::Refused(w)),
                }
            }
            _ => {}
        }
        set_status(&tx, t, &row, to, words, now)?;
        let row = found(&tx, t, id)?;
        tx.commit()?;
        Ok(ExitMoved::Done(Box::new(row)))
    }

    /// Writes a sale before it is sent: its order row, as sending, and its place under the exit,
    /// together. It must go through this to be sent. Err: words on why nothing was written; the
    /// order must then not go. Refused unless the row is selling at `version`, no other sale of
    /// this try is open, and the size is within `free`. `exits_on` reads the LIVE switch and is
    /// asked only for LIVE, and not after Sell now, which is the owner's own order: turned off
    /// while a row sells, no new sale goes, and the caller turns the row to needs_you once its
    /// open sale is over. A start of the program turns the order to unclear like any left sending.
    /// `order`: writes the broker's own order row, in the account of the exit's row.
    pub(crate) fn exit_sale<R>(
        self,
        id: i64,
        version: i64,
        o: &ExitSelling,
        now: &str,
        exits_on: impl FnOnce(ExitSwitch) -> bool,
        order: impl FnOnce(&Transaction<'_>, &ExitRow) -> Result<R>,
    ) -> Result<std::result::Result<R, String>> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let no = |w: &str| Ok(Err(w.to_string()));
        let Some(row) = load(&tx, t, id)? else {
            return no("There is no such stop.");
        };
        let Some(side) = row
            .firing
            .filter(|_| row.status == ExitStatus::Selling && row.version == version)
        else {
            return no("The stop changed, so its sale was not sent.");
        };
        if row.book == Book::Live && !row.sell_now && !exits_on(switch_in(&tx, t)?) {
            return no("Stops for real money are off.");
        }
        let mut mine = row.sales.iter().filter(|s| s.version == version);
        if mine.any(|s| s.state != ExitOrderState::Settled) {
            return no("Its last sale is not settled yet.");
        }
        let asked = o.qty.and_then(units).unwrap_or(0);
        if o.symbol != row.symbol || asked <= 0 {
            return no("Only a sale of its own shares can go for a stop.");
        }
        if asked > num(&row.free) {
            return no("That is more than the stop covers.");
        }
        tx.execute(
            &format!("INSERT INTO {} (client_order_id, exit_id, version, kind, asked, limit_price, state, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'unknown', ?7)", t.sales),
            params![
                o.client_order_id,
                id,
                version,
                side.word(),
                units_text(asked),
                o.limit_price,
                now
            ],
        )?;
        let order = order(&tx, &row)?;
        tx.commit()?;
        Ok(Ok(order))
    }

    /// Ends exactly the rows of `ids`, whatever their version, but none that is selling. The ids
    /// ended, and every open row left.
    pub fn exits_off(
        self,
        book: Book,
        ids: &[i64],
        words: &str,
        now: &str,
    ) -> Result<(Vec<i64>, Vec<ExitRow>)> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ended = end_named(&tx, t, book, ids, words, now)?;
        let left = listed(&tx, t, book, None)?;
        tx.commit()?;
        Ok((ended, left))
    }

    /// One row; None for no such id.
    pub fn exit_row(self, id: i64) -> Result<Option<ExitRow>> {
        load(&self.store.conn(), self.t, id)
    }

    /// The open row on a stock, which a buy or a Start would join.
    pub fn exit_open(self, book: Book, account_key: &str, symbol: &str) -> Result<Option<ExitRow>> {
        open_on(&self.store.conn(), self.t, book, account_key, symbol)
    }

    /// The plan a Preview kept for shares already held; None for no such Preview, and for one of a
    /// buy. `exit_protect` still says whether it may start.
    pub fn exit_kept(self, preview_ref: &str) -> Result<Option<ExitKept>> {
        let Some(a) = asked(&self.store.conn(), self.t, preview_ref)? else {
            return Ok(None);
        };
        let live = mode(Book::Live);
        Ok(a.protect_qty.map(|qty| ExitKept {
            book: if a.book == live {
                Book::Live
            } else {
                Book::Paper
            },
            account_key: a.account_key,
            symbol: a.symbol,
            plan: a.plan,
            about: a.about,
            qty,
        }))
    }

    /// Whether a plan was kept with this Preview.
    pub fn exit_planned(self, preview_ref: &str) -> Result<bool> {
        Ok(asked(&self.store.conn(), self.t, preview_ref)?.is_some())
    }

    /// The side a sale was made for, and whether its owner had said to sell now; None for an
    /// order no stop or target made.
    pub fn exit_sale_of(self, client_order_id: &str) -> Result<Option<(ExitSide, bool)>> {
        let t = self.t;
        let r = self
            .store
            .conn()
            .query_row(
                &format!("SELECT s.kind, e.sell_now FROM {} s JOIN {} e ON e.id = s.exit_id WHERE s.client_order_id = ?1", t.sales, t.exits),
                [client_order_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(r)
    }

    /// The open rows, oldest first, whatever the account; with `closed_since`, those that
    /// finished at or after it too. An error is not "no stops".
    pub fn exit_rows(self, book: Book, closed_since: Option<&str>) -> Result<Vec<ExitRow>> {
        listed(&self.store.conn(), self.t, book, closed_since)
    }

    /// The first word of what this broker's LIVE switch is signed over.
    pub fn exit_switch_name(self) -> &'static str {
        self.t.live
    }

    /// The LIVE switch as kept. Off unless the caller finds it on and genuine.
    pub fn exit_switch(self) -> Result<ExitSwitch> {
        switch_in(&self.store.conn(), self.t)
    }

    /// Sets the LIVE switch, signed over `engine::exits::live_switch_text`. Turned off, it ends
    /// exactly the LIVE rows of `ids` in the same transaction; a row not named, or selling, is
    /// left, and one left on cannot begin a sale while the switch is off. The ids ended, and
    /// every open LIVE row left. Turned on, `ids` is not read.
    pub fn set_exit_switch(
        self,
        on: bool,
        (by, at, sig): (&str, &str, &str),
        ids: &[i64],
        words: &str,
    ) -> Result<(Vec<i64>, Vec<ExitRow>)> {
        let t = self.t;
        let mut c = self.store.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = switch_in(&tx, t)?.is_some_and(|s| s.0);
        tx.execute(
            &format!(
                "INSERT INTO {} (id, is_on, set_by, set_at, sig) VALUES (1, ?1, ?2, ?3, ?4) \
             ON CONFLICT (id) DO UPDATE SET is_on = ?1, set_by = ?2, set_at = ?3, sig = ?4",
                t.live
            ),
            params![on as i64, by, at, sig],
        )?;
        let say = |b: bool| format!("Stops for real money {}", if b { "on" } else { "off" });
        insert_change_in(&tx, (t.live, &say(before), &say(on), by))?;
        let ended = if on {
            vec![]
        } else {
            end_named(&tx, t, Book::Live, ids, words, at)?
        };
        let left = listed(&tx, t, Book::Live, None)?;
        tx.commit()?;
        Ok((ended, left))
    }
}

/// The usual stop and target, one for every broker.
impl Store {
    /// The usual setup and when it was saved; no plan when it was cleared, None when never set.
    pub fn exit_preset(&self) -> Result<Option<(Option<ExitPlan>, String)>> {
        let kept: Option<(Option<String>, String)> = self
            .conn()
            .query_row(
                &format!("SELECT plan, set_at FROM {PRESET} WHERE id = 1"),
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        kept.map(|(p, at)| Ok((plan_of(p)?, at))).transpose()
    }

    /// Saves the usual setup (checked with `engine::exits::check(_, true)`), or clears it.
    pub fn set_exit_preset(&self, plan: Option<&ExitPlan>, by: &str, at: &str) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before: Option<String> = tx
            .query_row(
                &format!("SELECT plan FROM {PRESET} WHERE id = 1"),
                [],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let text = plan.map(serde_json::to_string).transpose()?;
        tx.execute(
            &format!(
                "INSERT INTO {PRESET} (id, plan, set_by, set_at) VALUES (1, ?1, ?2, ?3) \
             ON CONFLICT (id) DO UPDATE SET plan = ?1, set_by = ?2, set_at = ?3"
            ),
            params![text, by, at],
        )?;
        let none = "none".to_string();
        insert_change_in(
            &tx,
            (
                PRESET,
                before.as_ref().unwrap_or(&none),
                text.as_ref().unwrap_or(&none),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(())
    }
}
