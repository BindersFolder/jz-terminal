use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use store::{KalshiStop, Store};

use super::door::{Door, new_coid};
use super::limits::{self, Side, StopSale};
use super::{Seen, Site, cents_word, dollars};

pub const TELL_AFTER_SECS: i64 = 60;
pub const READ_AGAIN_SECS: i64 = 10;
/// How often a hit stop is tried, one of them at a time: a try takes about five of Kalshi's twenty
/// reads a second and one of its ten orders, so half of both is left for the page and a Send.
/// https://docs.kalshi.com/getting_started/rate_limits
const TRY_EVERY: Duration = Duration::from_millis(500);
/// Stops hit in one look sell this far apart, which leaves two of Kalshi's ten orders a second.
const ORDERS_APART: Duration = Duration::from_millis(125);
/// How often one is looked at that has nothing to send now: its market is paused, or nobody bids.
const WAIT_EVERY: Duration = Duration::from_secs(1);
/// The longest wait after "too many requests" when Kalshi does not say how long.
const MOST_BACK_SECS: u64 = 8;
/// This many noes in a row about the key or the order itself, and it goes on at the regular look.
const SAME_NO: u32 = 5;
const STUCK: &str = "hit, NOT sold";
pub const NOTHING_HELD: &str = "nothing held now";

/// The head of a hit stop's line while its sale has not gone through: how many orders it sent.
/// What follows says why the last one did not do.
const TRYING: &str = "trying to sell";
const UNCLEAR_HEAD: &str = "answer not clear";
/// A stop that tried this lately goes on by itself, after a restart too; after longer (nothing ran,
/// or Kalshi could not be read) its price is an old one, and it sells only on two new readings.
pub const FIRING_FOR_SECS: i64 = 120;
const AGAIN: &str = "it is watched again, and sells what is left only on two new readings";
const PAUSED: &str = "Kalshi has trading paused";

fn trying_head(tries: u32) -> String {
    match tries {
        0 => format!("{TRYING} (nothing sent yet): "),
        1 => format!("{TRYING} (1 try): "),
        n => format!("{TRYING} ({n} tries): "),
    }
}

fn unclear_head(tries: u32) -> String {
    format!("{UNCLEAR_HEAD} (try {tries}); ")
}

/// The orders a hit stop has sent, by its line; none for a stop that is not trying to sell.
fn tries_so_far(detail: &str) -> Option<u32> {
    let head = detail
        .strip_prefix(TRYING)
        .or_else(|| detail.strip_prefix(UNCLEAR_HEAD))?;
    let said = head.strip_prefix(" (")?.split_once(')')?.0;
    let n = said.trim_start_matches("try ").split([' ', ',']).next()?;
    Some(n.parse().unwrap_or(0))
}

/// Hit, and trying to sell until all it covers is sold.
pub fn trying(s: &KalshiStop) -> bool {
    matches!(s.status.as_str(), "armed" | "firing") && tries_so_far(&s.detail).is_some()
}

fn secs_since(t: &str, now: DateTime<Utc>) -> Option<i64> {
    let t = DateTime::parse_from_rfc3339(t).ok()?;
    Some((now - t.with_timezone(&Utc)).num_seconds())
}

fn tries_mark(id: i64) -> String {
    format!("kalshi_stop_tries.{id}")
}

fn tries_of(st: &Store, s: &KalshiStop) -> super::Result<Vec<String>> {
    if let Some(v) = super::kept(TRIES, st.mark(&tries_mark(s.id)))?
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
    {
        return Ok(v);
    }
    let mut v = sales_kept(st, s.id).0;
    if let Some(c) = s.order_coid.as_deref()
        && !v.iter().any(|x| x == c)
    {
        v.push(c.to_string());
    }
    Ok(v)
}

const TRIES: &str = "a stop's sales";
const ROWS: &str = "the rows of a stop's sales";
const NEEDS: &str = "a stop's mark";

fn tries_rows(st: &Store, s: &KalshiStop) -> super::Result<Vec<store::KalshiOrderRow>> {
    let mut out = vec![];
    for c in tries_of(st, s)? {
        if let Some(r) = super::kept(ROWS, st.kalshi_order(&c))? {
            out.push(r);
        }
    }
    Ok(out)
}

fn readable(st: &Store, s: &KalshiStop) -> super::Result<()> {
    tries_rows(st, s)?;
    super::kept(NEEDS, st.mark(&needs_mark(s.id)))?;
    Ok(())
}

fn add_try(st: &Store, s: &KalshiStop, coid: &str) -> bool {
    let Ok(mut v) = tries_of(st, s) else {
        return false;
    };
    v.push(coid.to_string());
    serde_json::to_string(&v)
        .ok()
        .is_some_and(|t| st.set_mark(&tries_mark(s.id), Some(&t)).is_ok())
}

/// Takes a try that surely sold nothing off the list, which is read at each try.
fn drop_try(st: &Store, s: &KalshiStop, coid: &str) {
    if let Ok(mut v) = tries_of(st, s) {
        v.retain(|c| c != coid);
        if let Ok(t) = serde_json::to_string(&v) {
            let _ = st.set_mark(&tries_mark(s.id), Some(&t));
        }
    }
}

pub const NEEDS_YOU: &str = "NEEDS YOU";

const UNDER_ONE: &str = "under one contract left for it to sell";

const READ_BACK: &str = "read back";

fn needs_mark(id: i64) -> String {
    format!("kalshi_stop_needs.{id}")
}

pub fn needs_you(st: &Store, id: i64) -> bool {
    super::kept(NEEDS, st.mark(&needs_mark(id))).map_or(true, |m| m.is_some_and(|m| !m.is_empty()))
}

/// Whether a sale of this stop's is not known yet, or sold and is not noted yet.
fn has_unread(st: &Store, s: &KalshiStop) -> bool {
    let kept = sales_kept(st, s.id).0;
    tries_rows(st, s).map_or(true, |rows| {
        rows.iter().any(|r| {
            unclear(r) || no_count(r) || (r.filled > 0.0 && !kept.contains(&r.client_order_id))
        })
    })
}

fn tries_sold(st: &Store, s: &KalshiStop) -> (f64, f64) {
    let Ok(rows) = tries_rows(st, s) else {
        return (0.0, s.count);
    };
    let (mut sold, mut maybe) = (0.0, 0.0);
    for r in rows {
        if unclear(&r) || no_count(&r) {
            maybe += (r.count - r.filled).max(0.0);
        }
        sold += r.filled;
    }
    (sold, maybe)
}

fn read_back_tries(
    door: &Door<'_>,
    st: &Store,
    s: &KalshiStop,
) -> super::Result<(Vec<store::KalshiOrderRow>, bool)> {
    let mut unknown = vec![];
    let mut newly = false;
    let kept = sales_kept(st, s.id).0;
    for coid in tries_of(st, s)? {
        let Some(mut r) = super::kept(ROWS, st.kalshi_order(&coid))? else {
            continue;
        };
        if unclear(&r) {
            let _ = door.settle(&coid);
            r = st.kalshi_order(&coid).ok().flatten().unwrap_or(r);
        }
        r = read_by_id(door, st, r);
        if unclear(&r) || no_count(&r) {
            unknown.push(r);
            continue;
        }
        if r.filled > 0.0 && !kept.contains(&coid) {
            keep_sold(st, s, &coid);
            newly = true;
        }
    }
    Ok((unknown, newly))
}

/// Reads an order whose answer or fill is not known by Kalshi's order id, when its row has one.
fn read_by_id(door: &Door<'_>, st: &Store, r: store::KalshiOrderRow) -> store::KalshiOrderRow {
    if (unclear(&r) || no_count(&r) || count_open(&r))
        && let Some(id) = r.kalshi_order_id.as_deref()
        && let Ok(o) = door.client().order(id)
        && let Some(status) = super::state::status_of(&o)
        && !o["fill_count_fp"].is_null()
    {
        let filled = super::door::filled_read(&o, r.filled);
        let coid = &r.client_order_id;
        let _ = st.kalshi_answer(coid, status, Some(id), filled, &format!("read back: {o}"));
        return st.kalshi_order(coid).ok().flatten().unwrap_or(r);
    }
    r
}

/// What a buy Kalshi no longer lists filled, by Kalshi's list of fills. One can be listed late: they
/// only raise its count, and settle it when they show all that was known two minutes after it was
/// given up. None listed says nothing.
fn read_its_fills(door: &Door<'_>, st: &Store, r: &store::KalshiOrderRow, now: DateTime<Utc>) {
    let Some(id) = r.kalshi_order_id.as_deref() else {
        return;
    };
    let Ok((filled, whole)) = door.client().filled_by(&r.ticker, id) else {
        return;
    };
    let filled = filled.min(r.count);
    let late = r
        .answered_at
        .as_deref()
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .is_some_and(|t| (now - t.with_timezone(&Utc)).num_seconds() >= super::door::READ_LAG_SECS);
    let settled = whole && late && filled > 0.0 && filled >= r.filled;
    let answer = if settled {
        format!(
            "{}; its fills there say it bought {filled}",
            super::door::NOT_AT_KALSHI
        )
    } else if filled > r.filled {
        super::door::NOT_AT_KALSHI.to_string()
    } else {
        return;
    };
    let _ = st.kalshi_answer(&r.client_order_id, &r.status, None, Some(filled), &answer);
}

/// Whether a stop's buy may still turn out to have bought more: it rests, its answer is not
/// known, or Kalshi did not say what filled.
pub(crate) fn buy_open(r: &store::KalshiOrderRow) -> bool {
    r.status == "resting" || unclear(r) || no_count(r) || count_open(r)
}

/// A buy that is over with its count not sure: a take-now one whose answer still showed some left
/// and was not read back, or one Kalshi no longer lists, whatever it said filled before.
pub(crate) fn count_open(r: &store::KalshiOrderRow) -> bool {
    r.answer.as_deref().is_some_and(|a| {
        a.starts_with(super::door::LEFT_OPEN)
            || left_in_answer(r, a)
            || a == super::door::NOT_AT_KALSHI
    })
}

/// A buy kept with Kalshi's own answer, as older versions kept every one, that did not say none
/// was left: whether it was read back then is not known.
fn left_in_answer(r: &store::KalshiOrderRow, answer: &str) -> bool {
    if r.action != "buy" || r.filled >= r.count {
        return false;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(answer) else {
        return false;
    };
    let o = if v["order"].is_object() {
        &v["order"]
    } else {
        &v
    };
    let left = [&o["remaining_count"], &o["remaining_count_fp"]];
    o["order_id"].is_string()
        && (left.iter().all(|n| n.is_null()) || left.iter().any(|n| super::count(n) > 0.0))
}

pub(crate) fn bought_nothing(r: &store::KalshiOrderRow) -> bool {
    !buy_open(r) && r.filled <= 0.0
}

const BUY: &str = "a stop's buy";

/// The row of the buy a stop was set with; none for a stop that names no buy in the store, which
/// stands for its own count.
fn own_buy(st: &Store, s: &KalshiStop) -> super::Result<Option<store::KalshiOrderRow>> {
    if s.from_order.is_empty() {
        return Ok(None);
    }
    super::kept(BUY, st.kalshi_order(&s.from_order))
}

/// The buys made there after a stop's own, of the same side. What is sold by hand is what was
/// bought first, so what is still held is the newest: a stop leaves these alone.
#[derive(Debug, Default)]
struct Later {
    /// Still held of them.
    left: f64,
    /// Of the ones whose fill is not known, or may not be in Kalshi's positions yet.
    unsure: f64,
    /// Sold there since the stop's buy, but not by a stop.
    by_hand: f64,
}

impl Later {
    /// How many of a stop's own `own` contracts are left with `held` held, and whether that is sure.
    fn own_left(&self, own: f64, held: f64) -> (f64, bool) {
        let room = held - self.left;
        if self.unsure <= 0.0 {
            return (own.min(room).max(0.0), true);
        }
        // Enough held for all it can have left says it is there, whatever the unsure ones did.
        let most = own - self.by_hand;
        let left = if room >= most {
            most
        } else {
            room - self.unsure
        };
        (left.max(0.0), left >= own)
    }
}

/// `read`: the ones still open are read back first.
fn later_buys(
    door: &Door<'_>,
    st: &Store,
    s: &KalshiStop,
    buy: Option<&store::KalshiOrderRow>,
    read: bool,
    now: DateTime<Utc>,
) -> super::Result<Later> {
    let mut out = Later::default();
    let Some(buy) = buy else {
        return Ok(out);
    };
    let rows = super::kept("this program's own orders", st.kalshi_orders_after(buy))?;
    if rows.is_empty() {
        return Ok(out);
    }
    let stops = super::kept("the stops", st.kalshi_stops(&[]))?;
    for mut r in rows {
        let adds = r.action == "buy" && r.side == s.side;
        if read && adds && buy_open(&r) {
            if unclear(&r) {
                let _ = door.settle(&r.client_order_id);
                r = super::kept(ROWS, st.kalshi_order(&r.client_order_id))?.unwrap_or(r);
            }
            r = read_by_id(door, st, r);
        }
        let not_known = unclear(&r) || no_count(&r);
        let took = if not_known { r.count } else { r.filled };
        if !adds {
            if r.via != "stop" && (r.action == "sell") == (r.side == s.side) {
                out.by_hand += took;
            }
            continue;
        }
        let its = stops.iter().find(|x| x.from_order == r.client_order_id);
        if its.is_some_and(|x| {
            x.status == "fired" || (x.status == "cancelled" && x.detail.starts_with(NOTHING_HELD))
        }) {
            continue;
        }
        let left = (took - its.map_or(0.0, |x| tries_sold(st, x).0)).max(0.0);
        let shown = !not_known
            && r.answered_at
                .as_deref()
                .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                .is_some_and(|t| {
                    (now - t.with_timezone(&Utc)).num_seconds() >= super::door::READ_LAG_SECS
                });
        if shown {
            out.left += left;
        } else {
            out.unsure += left;
        }
    }
    Ok(out)
}

fn buys_read_for() -> std::time::Duration {
    if cfg!(any(test, feature = "fake")) {
        std::time::Duration::from_millis(400)
    } else {
        std::time::Duration::from_secs(4)
    }
}

/// Reads again the buys of these stops that are still open, all of them inside one short bound,
/// and names them: a stop covers what its own buy filled, and one read late only makes it cover
/// less.
fn read_buys(
    door: &Door<'_>,
    st: &Store,
    stops: &[&KalshiStop],
    now: DateTime<Utc>,
    out: &mut Looked,
) -> Vec<String> {
    let open: Vec<store::KalshiOrderRow> = stops
        .iter()
        .filter_map(|s| own_buy(st, s).ok()?)
        .filter(buy_open)
        .collect();
    let named: Vec<String> = open.iter().map(|r| r.client_order_id.clone()).collect();
    if open.is_empty() {
        return named;
    }
    let end = std::time::Instant::now() + buys_read_for();
    door.client().within(end, || {
        if open.iter().any(|r| r.status == "resting") {
            let _ = door.resting_noted(now);
        }
        if open.iter().any(unclear) {
            out.tell.extend(door.settle_all_at(now).1);
        }
        for r in open {
            if let Ok(Some(r)) = st.kalshi_order(&r.client_order_id) {
                let r = read_by_id(door, st, r);
                if r.answer.as_deref() == Some(super::door::NOT_AT_KALSHI) {
                    read_its_fills(door, st, &r, now);
                }
            }
        }
    });
    named
}

#[derive(Default)]
pub struct Readings {
    first: HashMap<i64, DateTime<Utc>>,
    hit: HashSet<i64>,
    /// The trying stops that sent nothing at their last look: they wait for a bid or a pause's end.
    waits: HashSet<i64>,
    /// The trying stops that had more to ask or send than the one read all share, and when: the one
    /// that did longest ago is next.
    asked: HashMap<i64, DateTime<Utc>>,
    /// Noes in a row about the key or the order itself, by stop.
    same_no: HashMap<i64, u32>,
    /// Looks in a row that Kalshi answered with "too many requests", and until when it asked for
    /// quiet, by site.
    too_many: HashMap<Site, (u32, DateTime<Utc>)>,
}

impl Readings {
    pub fn forget(&mut self) {
        self.first.clear();
        self.hit.clear();
    }

    fn forget_these(&mut self, stops: &[KalshiStop]) {
        for s in stops {
            self.forget_one(s.id);
        }
    }

    fn forget_one(&mut self, id: i64) {
        self.first.remove(&id);
        self.hit.remove(&id);
    }

    pub fn between(&self, st: &Store) -> bool {
        self.first.keys().any(|id| !self.hit.contains(id))
            && st.kalshi_stops(&["armed"]).map_or(true, |a| {
                a.iter()
                    .any(|s| self.first.contains_key(&s.id) && !self.hit.contains(&s.id))
            })
    }

    fn goes_on(&self, s: &KalshiStop) -> bool {
        trying(s) && self.same_no.get(&s.id).is_none_or(|n| *n < SAME_NO)
    }
}

#[derive(Default, Debug)]
pub struct Looked {
    pub said: Vec<String>,
    pub tell: Vec<String>,
    pub trouble: Vec<String>,
    pub failed: bool,
    /// How long after this look began the stops that try to sell go again, when any does.
    pub again: Option<Duration>,
    /// Whether one of them has something to send then.
    pub selling: bool,
}

#[derive(Default)]
pub struct Watch {
    trouble: HashMap<Site, Trouble>,
    hits: HashMap<Site, Vec<String>>,
    others: HashMap<Site, Trouble>,
}

const NOT_WATCHED: &str = "NOT watched";

#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub since: DateTime<Utc>,
    pub why: String,
    told: bool,
}

#[derive(Default)]
pub struct Restarts {
    told: Option<DateTime<Utc>>,
    since: u32,
}

impl Restarts {
    pub fn note(&mut self, now: DateTime<Utc>) -> Option<String> {
        self.since += 1;
        match self.told {
            Some(t) if (now - t).num_seconds() < 3600 => None,
            first => {
                let n = std::mem::take(&mut self.since);
                self.told = Some(now);
                Some(if first.is_none() {
                    "Kalshi: the stop watcher stopped and was started again; stops were not checked for a moment.".into()
                } else {
                    format!(
                        "Kalshi: the stop watcher stopped and was started again {n} times since the last such line; stops were not checked each time for a moment."
                    )
                })
            }
        }
    }
}

fn hm(t: DateTime<Utc>) -> String {
    t.format("%H:%M:%S UTC").to_string()
}

impl Watch {
    pub fn note(&mut self, site: Site, trouble: &[String], now: DateTime<Utc>) -> Vec<String> {
        self.noted(site, trouble, true, now)
    }

    pub fn note_failed(
        &mut self,
        site: Site,
        trouble: &[String],
        now: DateTime<Utc>,
    ) -> Vec<String> {
        self.noted(site, trouble, false, now)
    }

    fn noted(
        &mut self,
        site: Site,
        trouble: &[String],
        read: bool,
        now: DateTime<Utc>,
    ) -> Vec<String> {
        let hit_now: Vec<String> = trouble
            .iter()
            .filter(|x| x.contains("NOT sold"))
            .map(|x| x.split(": ").next().unwrap_or(x).to_string())
            .collect();
        let told = self.hits.entry(site).or_default();
        let mut out: Vec<String> = trouble
            .iter()
            .filter(|x| x.contains("NOT sold"))
            .filter(|x| !told.iter().any(|t| x.starts_with(&format!("{t}: "))))
            .map(|x| format!("Kalshi {}: {x}", site.word()))
            .collect();
        if read {
            *told = hit_now;
        } else {
            told.extend(hit_now);
        }
        let (others, own): (Vec<String>, Vec<String>) = trouble
            .iter()
            .cloned()
            .partition(|x| x.contains(NOT_WATCHED));
        let why = others.join("; ");
        match self.others.get_mut(&site) {
            Some(_) if why.is_empty() && !read => {}
            Some(t) if why.is_empty() => {
                out.push(format!(
                    "Kalshi {}: the stops kept for another Kalshi account are watched again, or gone (not watched from {} to {}).",
                    site.word(),
                    hm(t.since),
                    hm(now)
                ));
                self.others.remove(&site);
            }
            Some(t) if t.why != why => {
                t.why = why.clone();
                out.push(format!("Kalshi {}: {why}", site.word()));
            }
            None if !why.is_empty() => {
                out.push(format!("Kalshi {}: {why}", site.word()));
                self.others.insert(
                    site,
                    Trouble {
                        since: now,
                        why,
                        told: true,
                    },
                );
            }
            _ => {}
        }
        out.extend(self.note_unchecked(site, &own, now));
        out
    }

    fn note_unchecked(
        &mut self,
        site: Site,
        trouble: &[String],
        now: DateTime<Utc>,
    ) -> Vec<String> {
        if trouble.is_empty() {
            return match self.trouble.remove(&site) {
                Some(t) if t.told => vec![format!(
                    "Kalshi {}: stops are checked again; they were not checked from {} to {}.",
                    site.word(),
                    hm(t.since),
                    hm(now)
                )],
                _ => vec![],
            };
        }
        let why = trouble.join("; ");
        let t = self.trouble.entry(site).or_insert(Trouble {
            since: now,
            why: why.clone(),
            told: false,
        });
        t.why = why;
        if !t.told && (now - t.since).num_seconds() >= TELL_AFTER_SECS {
            t.told = true;
            return vec![format!(
                "Kalshi {}: stops NOT checked since {}: {}",
                site.word(),
                hm(t.since),
                t.why
            )];
        }
        vec![]
    }

    /// Of a look's troubles, the ones the look before it did not have.
    pub fn unsaid<'a>(&self, site: Site, trouble: &'a [String]) -> Vec<&'a String> {
        let before = self.trouble(site).map_or_else(String::new, |t| t.why);
        trouble
            .iter()
            .filter(|t| !before.contains(t.as_str()))
            .collect()
    }

    pub fn trouble(&self, site: Site) -> Option<Trouble> {
        match (self.trouble.get(&site), self.others.get(&site)) {
            (Some(a), Some(b)) => Some(Trouble {
                since: a.since.min(b.since),
                why: format!("{}; {}", a.why, b.why),
                told: a.told,
            }),
            (a, b) => a.or(b).cloned(),
        }
    }
}

/// The Live stops still armed for a Kalshi account whose Live trading is
/// off, each with its market: a stop protects, so it still sells if hit.
pub fn live_armed_off(st: &Store) -> Vec<String> {
    st.kalshi_stops(&["armed", "firing"])
        .unwrap_or_default()
        .iter()
        .filter(|s| s.site == Site::Live.dir())
        .filter(|s| !st.kalshi_live_on(&s.account).unwrap_or(false))
        .map(|s| {
            format!(
                "{} {} {} at {}{}",
                s.ticker,
                side_of(s).word(),
                s.count,
                named(s),
                if needs_you(st, s.id) {
                    " (needs you)"
                } else {
                    ""
                }
            )
        })
        .collect()
}

fn stop_words(s: &KalshiStop) -> String {
    format!(
        "{} {} {} at {}",
        s.ticker,
        side_of(s).word(),
        s.count,
        named(s)
    )
}

pub fn live_to_disarm(st: &Store) -> super::Result<Vec<(i64, String)>> {
    Ok(
        super::kept("the stops", st.kalshi_stops(&["armed", "firing"]))?
            .iter()
            .filter(|s| s.site == Site::Live.dir())
            .map(|s| (s.id, stop_words(s)))
            .collect(),
    )
}

#[derive(Debug, Default, PartialEq)]
pub struct Disarmed {
    pub taken: Vec<String>,
    pub left: Vec<String>,
}

pub fn disarm_live(st: &Store, ids: &[i64], by: &str) -> super::Result<Disarmed> {
    let mut out = Disarmed::default();
    for s in super::kept("the stops", st.kalshi_stops(&["armed", "firing"]))?
        .iter()
        .filter(|s| s.site == Site::Live.dir() && ids.contains(&s.id))
    {
        let words = stop_words(s);
        let taken = s.status == "armed"
            && st
                .kalshi_stop_move(
                    s.id,
                    "armed",
                    "cancelled",
                    None,
                    "taken away on the screen (Disarm all)",
                )
                .unwrap_or(false);
        let after = if taken {
            out.taken.push(words.clone());
            "taken away (Disarm all)".to_string()
        } else {
            let why = if s.status == "firing" {
                "at its sale this moment"
            } else {
                "it could not be taken away now"
            };
            out.left.push(format!("{words} ({why})"));
            format!("left by Disarm all: {why}")
        };
        let _ = st.insert_change("Kalshi stop (Live)", &words, &after, by);
    }
    Ok(out)
}

pub fn gap_after_restart(st: &Store, now: DateTime<Utc>) -> Vec<String> {
    let armed = st.kalshi_stops(&["armed", "firing"]).unwrap_or_default();
    let mut out = vec![];
    for site in [Site::Demo, Site::Live] {
        let n = armed.iter().filter(|s| s.site == site.dir()).count();
        if n == 0 {
            continue;
        }
        let last = st
            .mark(&looked_mark(site))
            .ok()
            .flatten()
            .and_then(|t| DateTime::parse_from_rfc3339(&t).ok())
            .map(|t| t.with_timezone(&Utc));
        match last {
            Some(t) if (now - t).num_seconds() < TELL_AFTER_SECS => {}
            Some(t) => out.push(format!(
                "Kalshi {}: {n} stop(s) were not watched from {} to {} (this program was not running).",
                site.word(),
                t.format("%b %-d %H:%M UTC"),
                now.format("%b %-d %H:%M UTC")
            )),
            None => out.push(format!(
                "Kalshi {}: {n} stop(s) were not watched while this program was not running.",
                site.word()
            )),
        }
    }
    out
}

fn looked_mark(site: Site) -> String {
    format!("kalshi_stops_looked.{}", site.dir())
}

pub fn keep_looked(st: &Store, site: Site, now: DateTime<Utc>) {
    let old = st
        .mark(&looked_mark(site))
        .ok()
        .flatten()
        .and_then(|t| DateTime::parse_from_rfc3339(&t).ok());
    if old.is_none_or(|t| (now - t.with_timezone(&Utc)).num_seconds() >= TELL_AFTER_SECS) {
        let _ = st.set_mark(&looked_mark(site), Some(&now.to_rfc3339()));
    }
}

fn side_of(s: &KalshiStop) -> Side {
    if s.side == "no" { Side::No } else { Side::Yes }
}

pub fn sale_of(s: &KalshiStop) -> StopSale {
    StopSale::of_kept(s.slippage_cents)
}

pub fn named(s: &KalshiStop) -> String {
    format!("{}, {}", cents_word(s.stop_cents), sale_of(s).words())
}

pub(crate) fn sale_order(
    pos: &super::state::Position,
    count: f64,
    sale: StopSale,
) -> Result<limits::Checked, String> {
    limits::closing_at(pos, count, sale.worst_cents())
}

pub const NOT_READ: &str = "not read yet";

fn sales_mark(id: i64) -> String {
    format!("kalshi_stop_sales.{id}")
}

fn sales_kept(st: &Store, id: i64) -> (Vec<String>, String) {
    let v: serde_json::Value = st
        .mark(&sales_mark(id))
        .ok()
        .flatten()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let coids = v["coids"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    (coids, v["said"].as_str().unwrap_or("").to_string())
}

pub fn sold_kept(st: &Store, id: i64) -> Option<String> {
    Some(sales_kept(st, id).1).filter(|s| !s.is_empty())
}

const SALES_KEPT_SECS: i64 = 30 * 86_400;

pub fn forget_old_sales(st: &Store, now: DateTime<Utc>) {
    let kept = st
        .query_json(
            "SELECT key FROM screen_marks WHERE key LIKE 'kalshi_stop_sales.%' OR key LIKE 'kalshi_stop_cancels.%' OR key LIKE 'kalshi_stop_unknown.%' OR key LIKE 'kalshi_stop_tries.%' OR key LIKE 'kalshi_stop_needs.%'",
            &[],
        )
        .unwrap_or_default();
    if kept.is_empty() {
        return;
    }
    for s in st.kalshi_stops(&[]).unwrap_or_default() {
        if matches!(s.status.as_str(), "armed" | "firing") {
            continue;
        }
        let old = DateTime::parse_from_rfc3339(&s.updated_at)
            .is_ok_and(|t| (now - t.with_timezone(&Utc)).num_seconds() > SALES_KEPT_SECS);
        for key in [
            sales_mark(s.id),
            cancels_mark(s.id),
            unknown_mark(s.id),
            tries_mark(s.id),
            needs_mark(s.id),
        ] {
            if old && kept.iter().any(|k| k["key"] == key.as_str()) {
                let _ = st.set_mark(&key, None);
            }
        }
    }
}

fn keep_sales(st: &Store, site: Site, s: &KalshiStop, coids: &[String], said: &str) {
    let _ = st.set_mark(
        &sales_mark(s.id),
        Some(&serde_json::json!({"coids": coids, "said": said}).to_string()),
    );
    let _ = st.insert_change(
        &format!("Kalshi stop sold ({})", site.word()),
        &format!(
            "{} {} {} at {}",
            s.ticker,
            side_of(s).word(),
            s.count,
            named(s)
        ),
        said,
        "the stop",
    );
}

fn sold_said(c: &super::Client, st: &Store, s: &KalshiStop, coids: &[String]) -> String {
    let rows: Vec<store::KalshiOrderRow> = coids
        .iter()
        .filter_map(|x| st.kalshi_order(x).ok().flatten())
        .collect();
    let sold: f64 = rows.iter().map(|r| r.filled).sum();
    let not_read = format!("sold {sold}; price {NOT_READ}");
    let Ok(fills) = c.fills_of(std::slice::from_ref(&s.ticker)) else {
        return not_read;
    };
    let yes = side_of(s).yes();
    let of = |id: Option<&str>| -> Vec<(f64, Option<f64>)> {
        fills
            .iter()
            .filter(|f| id.is_some_and(|id| f.order_id == id))
            .map(|f| {
                let p = f.yes_price_cents;
                let read = p > 0.0 && p < 100.0;
                (
                    f.yes_count.abs(),
                    read.then_some(if yes { p } else { 100.0 - p }),
                )
            })
            .collect()
    };
    let mut sales: Vec<(f64, f64)> = vec![];
    for r in &rows {
        for (n, p) in of(r.kalshi_order_id.as_deref()) {
            let Some(p) = p else {
                return not_read;
            };
            match sales.iter_mut().find(|x| x.1 == p) {
                Some(x) => x.0 += n,
                None => sales.push((n, p)),
            }
        }
    }
    let listed: f64 = sales.iter().map(|x| x.0).sum();
    if sold <= 0.0 || listed + 1e-9 < sold {
        return not_read;
    }
    sales.sort_by(|a, b| b.1.total_cmp(&a.1));
    let at = match sales.as_slice() {
        [one] => format!("sold {} at {}", one.0, cents_word(one.1)),
        many => format!(
            "sold {listed}: {}",
            many.iter()
                .map(|x| format!("{} at {}", x.0, cents_word(x.1)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let buy = st.kalshi_order(&s.from_order).ok().flatten();
    let bought = of(buy.as_ref().and_then(|r| r.kalshi_order_id.as_deref()));
    let n: f64 = bought.iter().map(|x| x.0).sum();
    let cost: f64 = bought.iter().filter_map(|x| x.1.map(|p| x.0 * p)).sum();
    if n <= 0.0 || bought.iter().any(|x| x.1.is_none()) {
        return format!("{at}; what it made or lost against its buy is {NOT_READ}");
    }
    let got: f64 = sales.iter().map(|x| x.0 * x.1).sum();
    let result = (got - listed * cost / n).round() as i64;
    format!(
        "{at}: {} {} against its buy at {}, before fees",
        if result < 0 { "lost" } else { "made" },
        dollars(result.abs()),
        cents_word(cost / n)
    )
}

fn keep_sold(st: &Store, s: &KalshiStop, coid: &str) {
    let mut coids = sales_kept(st, s.id).0;
    coids.push(coid.to_string());
    let sold: f64 = coids
        .iter()
        .filter_map(|x| st.kalshi_order(x).ok().flatten())
        .map(|r| r.filled)
        .sum();
    let _ = st.set_mark(
        &sales_mark(s.id),
        Some(
            &serde_json::json!({"coids": coids, "said": format!("sold {sold}; price {NOT_READ}")})
                .to_string(),
        ),
    );
}

fn sold_by(st: &Store, coids: &[String]) -> f64 {
    coids
        .iter()
        .filter_map(|x| st.kalshi_order(x).ok().flatten())
        .map(|r| r.filled)
        .sum::<f64>()
        + 0.0
}

fn sold_in_full(door: &Door<'_>, st: &Store, s: &KalshiStop, coids: &[String]) -> bool {
    let sold = sold_by(st, coids);
    sold > 0.0
        && (sold >= s.count
            || door.client().open_positions().is_ok_and(|p| {
                p.iter()
                    .find(|p| p.ticker == s.ticker)
                    .is_none_or(|p| p.held(side_of(s).yes()) <= 0.0)
            }))
}

pub const SOLD_READ_FOR: std::time::Duration = std::time::Duration::from_secs(8);

fn sold_read_for() -> std::time::Duration {
    if cfg!(any(test, feature = "fake")) {
        std::time::Duration::from_millis(400)
    } else {
        SOLD_READ_FOR
    }
}

struct Sold<'a> {
    stop: &'a KalshiStop,
    head: String,
    words: String,
}

fn tell_sold(door: &Door<'_>, st: &Store, sold: Vec<Sold<'_>>, out: &mut Looked) {
    if sold.is_empty() {
        return;
    }
    let c = door.client();
    let best = std::cell::RefCell::new(
        sold.iter()
            .map(|x| sales_kept(st, x.stop.id).1)
            .collect::<Vec<String>>(),
    );
    c.within(std::time::Instant::now() + sold_read_for(), || {
        c.confirm(
            || {
                let mut b = best.borrow_mut();
                for (x, kept) in sold.iter().zip(b.iter_mut()) {
                    let now = sold_said(c, st, x.stop, &sales_kept(st, x.stop.id).0);
                    if read_so_far(&now) >= read_so_far(kept) {
                        *kept = now;
                    }
                }
                Ok(b.clone())
            },
            |w: &Vec<String>| !w.iter().any(|l| l.contains(NOT_READ)),
        )
    });
    let said = best.into_inner();
    for (x, said) in sold.iter().zip(said) {
        keep_sales(st, door.site(), x.stop, &sales_kept(st, x.stop.id).0, &said);
        out.tell.push(format!("{}: {}; {said}", x.head, x.words));
    }
}

fn cancels_mark(id: i64) -> String {
    format!("kalshi_stop_cancels.{id}")
}

pub fn cancels_kept(st: &Store, id: i64) -> Option<String> {
    st.mark(&cancels_mark(id))
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
}

struct Tidied<'a> {
    stop: &'a KalshiStop,
    head: String,
    cancels: Vec<(super::state::Resting, super::door::Sent)>,
}

/// A stop left at its sale by a program, or a look, that ended there. The row of that sale says
/// what it did. One hit a moment ago goes on trying, one hit long ago sells only on two new
/// readings, and a sale whose answer is not known is read back like any other, with nothing more
/// sold until it is.
fn take_up<'a>(
    st: &Store,
    s: &'a KalshiStop,
    filling: bool,
    now: DateTime<Utc>,
    sales: &mut Vec<Sold<'a>>,
    out: &mut Looked,
) -> super::Result<()> {
    let tries = tries_so_far(&s.detail)
        .filter(|_| secs_since(&s.updated_at, now).is_some_and(|n| n < FIRING_FOR_SECS));
    let on = |tries: Option<u32>, was: String| match tries {
        Some(n) => format!("{}{was}", trying_head(n)),
        None => format!("{was}; {AGAIN}"),
    };
    let coid = s.order_coid.as_deref().unwrap_or("");
    let row = super::kept("a stop's sale", st.kalshi_order(coid))?;
    if row.is_some() && !tries_of(st, s)?.iter().any(|c| c == coid) && !add_try(st, s, coid) {
        return Err("its sale could not be kept in the stop's list".into());
    }
    let mut sold_now = false;
    let known = !row.as_ref().is_some_and(|r| unclear(r) || no_count(r));
    let (to, w) = match &row {
        None if !coid.is_empty() => (
            "armed",
            on(
                tries.map(|n| n.saturating_sub(1)),
                "the program stopped before its sale went, so nothing was sent".into(),
            ),
        ),
        Some(r) if unclear(r) || no_count(r) => {
            let was = format!(
                "the program stopped at its sale, and whether that sold is not known ({RESTARTED}); it is read back at each look and nothing more is sold until it is known"
            );
            (
                "armed",
                match tries {
                    Some(n) => format!("{}{was}", unclear_head(n)),
                    None => format!("{was}; {AGAIN}"),
                },
            )
        }
        Some(r)
            if matches!(
                r.status.as_str(),
                "executed" | "canceled" | "rejected" | "not_placed"
            ) =>
        {
            if r.filled > 0.0 && !sales_kept(st, s.id).0.iter().any(|c| c == coid) {
                keep_sold(st, s, coid);
            }
            sold_now = r.filled > 0.0;
            let was = format!(
                "its sale was {}, {} sold ({RESTARTED})",
                r.status.replace('_', " "),
                r.filled
            );
            if !filling && tries_sold(st, s).0 >= s.count {
                ("fired", format!("fired; {was}"))
            } else {
                ("armed", on(tries, was))
            }
        }
        other => (
            "failed",
            format!(
                "its order was {} ({RESTARTED}); NO STOP is watching it",
                other.as_ref().map_or("not kept", |r| r.status.as_str())
            ),
        ),
    };
    let head = format!(
        "Kalshi stop on {} {} at {}",
        s.ticker,
        side_of(s).word(),
        named(s)
    );
    match st.kalshi_stop_move_at(s.id, "firing", to, None, &w, now) {
        // Told when it was hit; it is told again when it is sold.
        Ok(true) if to == "armed" && known && tries.is_some_and(|n| n > 1) => {
            out.said.push(format!("{head}: {w}"));
        }
        Ok(true) if sold_now && (to == "fired" || tries.is_none()) => sales.push(Sold {
            stop: s,
            head,
            words: w,
        }),
        Ok(true) => out.tell.push(format!("{head}: {w}")),
        Ok(false) => {}
        Err(e) => return Err(format!("this program's store cannot write ({e:#})")),
    }
    Ok(())
}

fn tidy_read_for() -> std::time::Duration {
    if cfg!(any(test, feature = "fake")) {
        std::time::Duration::from_millis(400)
    } else {
        std::time::Duration::from_secs(4)
    }
}

pub const CANCELS_FOR: std::time::Duration = std::time::Duration::from_secs(5);

pub const RESTING_READ_FOR: std::time::Duration = std::time::Duration::from_secs(10);

fn resting_read_for() -> std::time::Duration {
    if cfg!(any(test, feature = "fake")) {
        std::time::Duration::from_millis(600)
    } else {
        RESTING_READ_FOR
    }
}

fn cancels_for() -> std::time::Duration {
    if cfg!(any(test, feature = "fake")) {
        std::time::Duration::from_millis(300)
    } else {
        CANCELS_FOR
    }
}

fn left_resting(o: &super::state::Resting, bound: std::time::Duration) -> super::door::Sent {
    super::door::Sent {
        status: "not_placed".into(),
        order_id: Some(o.order_id.clone()),
        ticker: o.ticker.clone(),
        words: format!(
            "{} {}: not cancelled, the {} seconds for the stop's cancels were up; it was left resting",
            o.ticker,
            o.words(),
            bound.as_secs_f64()
        ),
        ..Default::default()
    }
}

fn tell_tidied(door: &Door<'_>, st: &Store, tidied: Vec<Tidied<'_>>, out: &mut Looked) {
    if tidied.is_empty() {
        return;
    }
    let c = door.client();
    let ids: Vec<String> = tidied
        .iter()
        .flat_map(|t| t.cancels.iter().map(|x| x.0.order_id.clone()))
        .collect();
    let gone = |o: &Option<serde_json::Value>| {
        o.as_ref()
            .is_some_and(|o| matches!(super::state::status_of(o), Some("executed" | "canceled")))
    };
    let read = c.within(std::time::Instant::now() + tidy_read_for(), || {
        c.confirm(
            || Ok(ids.iter().map(|id| c.order(id).ok()).collect::<Vec<_>>()),
            |v: &Vec<Option<serde_json::Value>>| v.iter().all(gone),
        )
    });
    let seen = match read {
        Seen::Yes(v) | Seen::NotYet(Ok(v)) => v,
        Seen::NotYet(Err(_)) => vec![None; ids.len()],
    };
    let mut seen = seen.into_iter();
    for t in tidied {
        let mut went_anyway = false;
        let said: Vec<String> = t
            .cancels
            .iter()
            .map(|(o, x)| {
                let back = seen.next().flatten();
                if !x.ok {
                    went_anyway = true;
                }
                if x.status == "unknown" && gone(&back) {
                    let _ = door.settle(&x.client_order_id);
                }
                let read = match back.as_ref().map(|b| (super::state::status_of(b), b)) {
                    Some((Some("canceled"), b)) if super::count(&b["fill_count_fp"]) > 0.0 => {
                        format!(
                            "read back: cancelled, after it bought {}",
                            super::count(&b["fill_count_fp"])
                        )
                    }
                    Some((Some("canceled"), _)) => "read back: cancelled".to_string(),
                    Some((Some("executed"), _)) => {
                        "read back: it filled before the cancel".to_string()
                    }
                    Some((Some("resting"), _)) => {
                        "read back: STILL RESTING, it may fill, with no stop".to_string()
                    }
                    _ => format!("read back: {}", super::NOT_SEEN),
                };
                format!(
                    "{}; {read}",
                    x.words.trim_start_matches(&format!("{} ", o.ticker))
                )
            })
            .collect();
        let line = format!(
            "before its sale, the cancel of your resting {} there that the sale would meet: {}{}",
            if said.len() == 1 { "buy" } else { "buys" },
            said.join(" · "),
            if went_anyway {
                "; the sale went anyway"
            } else {
                ""
            }
        );
        let _ = st.set_mark(&cancels_mark(t.stop.id), Some(&line));
        let _ = st.insert_change(
            &format!("Kalshi stop's cancel of your buy ({})", door.site().word()),
            &format!(
                "{} {} {} at {}",
                t.stop.ticker,
                side_of(t.stop).word(),
                t.stop.count,
                named(t.stop)
            ),
            &line,
            "the stop",
        );
        out.tell.push(format!("{}: {line}", t.head));
    }
}

fn read_so_far(said: &str) -> u8 {
    if said.is_empty() || said.contains(&format!("price {NOT_READ}")) {
        0
    } else if said.contains(NOT_READ) {
        1
    } else {
        2
    }
}

const NO_FILL_COUNT: &str = "did not say what filled";

const RESTARTED: &str = "looked at again after a restart";

fn unclear(r: &store::KalshiOrderRow) -> bool {
    matches!(r.status.as_str(), "unknown" | "sending")
}

pub(crate) fn no_count(r: &store::KalshiOrderRow) -> bool {
    !unclear(r)
        && r.filled <= 0.0
        && r.answer
            .as_deref()
            .and_then(|a| a.strip_prefix("read back: "))
            .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
            .is_some_and(|o| o["fill_count_fp"].is_null())
}

fn unknown_mark(id: i64) -> String {
    format!("kalshi_stop_unknown.{id}")
}

fn unknown_told(st: &Store, id: i64, coid: &str) -> bool {
    st.mark(&unknown_mark(id))
        .ok()
        .flatten()
        .is_some_and(|m| m.split(',').any(|c| c == coid))
}

fn tell_unknown(st: &Store, id: i64, coid: &str) {
    let mut told: Vec<String> = st
        .mark(&unknown_mark(id))
        .ok()
        .flatten()
        .map(|m| m.split(',').map(str::to_string).collect())
        .unwrap_or_default();
    told.retain(|c| !c.is_empty() && c != coid);
    told.push(coid.to_string());
    let _ = st.set_mark(&unknown_mark(id), Some(&told.join(",")));
}

fn sales_not_kept(st: &Store, s: &KalshiStop) -> Vec<store::KalshiOrderRow> {
    if s.status != "failed" {
        return vec![];
    }
    let kept = sales_kept(st, s.id).0;
    tries_of(st, s)
        .unwrap_or_default()
        .iter()
        .filter(|c| !kept.contains(c))
        .filter_map(|c| st.kalshi_order(c).ok().flatten())
        .collect()
}

pub fn prices_waiting(st: &Store, now: DateTime<Utc>, secs: i64) -> Vec<KalshiStop> {
    st.kalshi_stops(&[])
        .unwrap_or_default()
        .into_iter()
        .filter(|s| {
            DateTime::parse_from_rfc3339(&s.updated_at)
                .is_ok_and(|t| (now - t.with_timezone(&Utc)).num_seconds() < secs)
        })
        // One still trying says all its prices in its last line.
        .filter(|s| !trying(s))
        .filter(|s| {
            sales_kept(st, s.id).1.contains(NOT_READ)
                || sales_not_kept(st, s).iter().any(|r| {
                    unclear(r)
                        || r.filled > 0.0
                        || (no_count(r) && !unknown_told(st, s.id, &r.client_order_id))
                })
        })
        .collect()
}

pub fn prices_later(door: &Door<'_>, st: &Store, now: DateTime<Utc>, secs: i64) -> Vec<String> {
    let mut tell = vec![];
    for s in prices_waiting(st, now, secs)
        .iter()
        .filter(|s| s.site == door.site().dir() && s.account == door.account())
    {
        let (mut coids, was) = sales_kept(st, s.id);
        let not_kept = sales_not_kept(st, s);
        let last = s.order_coid.as_deref();
        let how_of = |coid: &str| {
            if s.detail.contains(RESTARTED) && Some(coid) == last {
                "its sale was not read when it was sent (the program stopped)"
            } else {
                "its sale's answer was not clear when it was sent"
            }
        };
        let mut found = vec![];
        let mut unknowns = vec![];
        for r in &not_kept {
            if unclear(r) {
                let _ = door.settle(&r.client_order_id);
            }
            let Some(now_r) = st.kalshi_order(&r.client_order_id).ok().flatten() else {
                continue;
            };
            if !unclear(&now_r) && now_r.filled > 0.0 {
                found.push(now_r);
            } else if no_count(&now_r) && !unknown_told(st, s.id, &now_r.client_order_id) {
                unknowns.push(now_r);
            }
        }
        for row in &unknowns {
            tell_unknown(st, s.id, &row.client_order_id);
            tell.push(format!(
                "Kalshi stop on {} {} at {}: {}; read back, Kalshi says it is {} but not what filled, so whether it sold is not known: Kalshi's positions on the page show what is held",
                s.ticker,
                side_of(s).word(),
                named(s),
                how_of(&row.client_order_id),
                row.status
            ));
        }
        if !found.is_empty() {
            let how = how_of(&found[found.len() - 1].client_order_id);
            coids.extend(found.iter().map(|r| r.client_order_id.clone()));
            let said = sold_said(door.client(), st, s, &coids);
            keep_sales(st, door.site(), s, &coids, &said);
            let fired = sold_in_full(door, st, s, &coids)
                && st
                    .kalshi_stop_move_at(
                        s.id,
                        "failed",
                        "fired",
                        None,
                        &format!("fired; {how}; read back later, it sold in full"),
                        now,
                    )
                    .unwrap_or(false);
            tell.push(format!(
                "Kalshi stop on {} {} at {}: {how}; it did sell: {said}{}",
                s.ticker,
                side_of(s).word(),
                named(s),
                if fired {
                    "; all it covered is sold, so the stop is fired"
                } else {
                    ""
                }
            ));
            continue;
        }
        if !unknowns.is_empty() {
            continue;
        }
        if coids.is_empty() && was.is_empty() {
            continue;
        }
        let said = sold_said(door.client(), st, s, &coids);
        if read_so_far(&said) > read_so_far(&was) {
            keep_sales(st, door.site(), s, &coids, &said);
            tell.push(format!(
                "Kalshi stop on {} {} at {}: {said}",
                s.ticker,
                side_of(s).word(),
                named(s)
            ));
        }
    }
    tell
}

/// Why no sale can go through at the best bid, when none can.
fn no_taker(bid: Option<f64>, floor: Option<f64>) -> Option<String> {
    match (bid, floor) {
        (None, _) => Some("no one is bidding".into()),
        (Some(b), _) if b < 1.0 => Some(format!(
            "the best bid is {}, under 1¢, which a sale in whole cents does not take",
            cents_word(b)
        )),
        (Some(b), Some(f)) if b < f => Some(format!(
            "the best bid is {}, under the {} it sells no lower than",
            cents_word(b),
            cents_word(f)
        )),
        _ => None,
    }
}

/// Why a sale did not take all, and whether it is the user's own resting buy in the way.
fn why_not_sold(
    c: &super::Client,
    ticker: &str,
    side: Side,
    other_buys: &[f64],
    floor: Option<f64>,
) -> (String, bool) {
    let bid = match c.market(ticker) {
        Err(e) => {
            return (
                format!("why is not known (the market could not be read after it: {e})"),
                false,
            );
        }
        Ok(m) => m.bid(side.yes()),
    };
    if let Some(w) = no_taker(bid, None) {
        return (w, false);
    }
    let b = bid.unwrap_or_default();
    let own_from = floor.unwrap_or(b);
    if other_buys.iter().any(|p| *p >= own_from) {
        let (at, more) = match floor {
            Some(f) => (
                format!(
                    "{} or more in the way, at or above the price this stop sells at",
                    cents_word(f)
                ),
                "; an at-my-price stop cancels only its own things",
            ),
            None => (format!("{} in the way", cents_word(b)), ""),
        };
        return (
            format!(
                "likely your own resting buy there at {at} (Kalshi does not trade you against yourself; its answer does not say why{more})"
            ),
            true,
        );
    }
    (
        no_taker(bid, floor)
            .unwrap_or_else(|| format!("why is not known (the best bid is now {})", cents_word(b))),
        false,
    )
}

fn nothing_held(c: &super::Client, st: &Store, s: &KalshiStop, now: DateTime<Utc>) -> bool {
    let fresh = |t: &str| {
        DateTime::parse_from_rfc3339(t)
            .is_ok_and(|t| (now - t.with_timezone(&Utc)).num_seconds() < super::door::READ_LAG_SECS)
    };
    if fresh(&s.created_at) {
        return false;
    }
    let Ok(row) = super::kept(BUY, st.kalshi_order(&s.from_order)) else {
        return false;
    };
    let Some(row) = row else {
        return true;
    };
    if matches!(row.status.as_str(), "unknown" | "sending")
        || row.answered_at.as_deref().is_some_and(fresh)
    {
        return false;
    }
    let Some(id) = row
        .kalshi_order_id
        .as_deref()
        .filter(|_| row.status == "resting")
    else {
        return true;
    };
    match c
        .order(id)
        .ok()
        .as_ref()
        .map(|o| (o, super::state::status_of(o)))
    {
        Some((o, Some(now))) if now != "resting" => {
            let filled = super::door::filled_read(o, row.filled);
            let _ = st.kalshi_answer(
                &row.client_order_id,
                now,
                None,
                filled,
                &format!("read back: {o}"),
            );
            filled.is_some_and(|f| f <= row.filled)
        }
        _ => false,
    }
}

pub fn look(
    root: &Path,
    st: &Store,
    site: Site,
    readings: &mut Readings,
    now: DateTime<Utc>,
) -> Looked {
    look_at(root, st, site, readings, now, false)
}

/// Only the stops that try to sell, between two looks at all of them.
pub fn try_again(
    root: &Path,
    st: &Store,
    site: Site,
    readings: &mut Readings,
    now: DateTime<Utc>,
) -> Looked {
    look_at(root, st, site, readings, now, true)
}

fn look_at(
    root: &Path,
    st: &Store,
    site: Site,
    readings: &mut Readings,
    now: DateTime<Utc>,
    tries_only: bool,
) -> Looked {
    let mut out = Looked::default();
    let failed = |readings: &mut Readings, stops: &[KalshiStop], why: String| {
        readings.forget_these(stops);
        Looked {
            trouble: vec![why],
            failed: true,
            ..Default::default()
        }
    };
    let stops: Vec<KalshiStop> =
        match super::kept("the stops", st.kalshi_stops(&["armed", "firing"])) {
            Ok(all) => all
                .into_iter()
                .filter(|s| s.site == site.dir() && (!tries_only || readings.goes_on(s)))
                .collect(),
            Err(e) => {
                readings.forget();
                return failed(readings, &[], e);
            }
        };
    if stops.is_empty() {
        return out;
    }
    if let Some((_, until)) = readings.too_many.get(&site)
        && now < *until
    {
        let (left, why) = (
            *until - now,
            format!(
                "Kalshi says too many requests, and asked for none until {}",
                hm(*until)
            ),
        );
        out = failed(readings, &stops, why);
        out.again = left.to_std().ok();
        return out;
    }
    let door = match Door::open(root, st, site) {
        Ok(d) => d,
        Err(e) => return failed(readings, &stops, e),
    };
    look_with(&door, st, &stops, readings, now, &mut out);
    out
}

pub(crate) fn look_with(
    door: &Door<'_>,
    st: &Store,
    stops: &[KalshiStop],
    readings: &mut Readings,
    now: DateTime<Utc>,
    out: &mut Looked,
) {
    let began = std::time::Instant::now();
    look_each(door, st, stops, readings, now, out);
    how_soon(door, st, readings, now, began.elapsed(), out);
}

/// When the next of the stops that try to sell goes: they take turns, and wait what Kalshi asks for.
fn how_soon(
    door: &Door<'_>,
    st: &Store,
    readings: &mut Readings,
    now: DateTime<Utc>,
    took: Duration,
    out: &mut Looked,
) {
    let site = door.site();
    let quiet = door.client().too_many().map(|said| {
        let times = readings.too_many.get(&site).map_or(0, |x| x.0) + 1;
        let until = now + chrono::Duration::from_std(took + said).unwrap_or_default();
        readings.too_many.insert(site, (times, until));
        if said.is_zero() {
            Duration::from_secs(MOST_BACK_SECS.min(1 << (times - 1).min(10)))
        } else {
            said
        }
    });
    if quiet.is_none() {
        readings.too_many.remove(&site);
    }
    let on: Vec<i64> = st
        .kalshi_stops(&["armed", "firing"])
        .unwrap_or_default()
        .iter()
        .filter(|s| s.site == site.dir() && s.account == door.account() && readings.goes_on(s))
        .map(|s| s.id)
        .collect();
    if on.is_empty() {
        return;
    }
    out.selling = on.iter().any(|id| !readings.waits.contains(id)) && !out.failed;
    let turns = on.iter().filter(|id| readings.asked.contains_key(id));
    out.again = Some(match quiet {
        Some(q) => took + q,
        None if out.selling || turns.count() > 1 => TRY_EVERY,
        None => WAIT_EVERY,
    });
}

/// Keeps on a hit stop's line why it has nothing to send now; told when the stop was just hit.
fn wait(
    st: &Store,
    s: &KalshiStop,
    tries: Option<u32>,
    why: &str,
    now: DateTime<Utc>,
    out: &mut Looked,
) {
    let w = format!("{}{why}", trying_head(tries.unwrap_or(0)));
    if tries.is_some() && w == s.detail {
        return;
    }
    match st.kalshi_stop_move_at(s.id, "armed", "armed", None, &w, now) {
        Ok(true) if tries.is_none() => out.tell.push(format!(
            "Kalshi stop on {} {} at {}: {w}",
            s.ticker,
            side_of(s).word(),
            named(s)
        )),
        Ok(_) => {}
        Err(e) => out.trouble.push(format!(
            "stop on {} at {}: {STUCK}: {why}; and this program's store cannot write ({e:#})",
            s.ticker,
            named(s)
        )),
    }
}

fn look_each(
    door: &Door<'_>,
    st: &Store,
    stops: &[KalshiStop],
    readings: &mut Readings,
    now: DateTime<Utc>,
    out: &mut Looked,
) {
    let began = std::time::Instant::now();
    let ended = || now + chrono::Duration::seconds(began.elapsed().as_secs() as i64);
    let mine: Vec<&KalshiStop> = stops
        .iter()
        .filter(|s| s.account == door.account())
        .collect();
    let mut others: Vec<&str> = stops
        .iter()
        .filter(|s| s.account != door.account())
        .map(|s| s.ticker.as_str())
        .collect();
    if !others.is_empty() {
        others.sort();
        others.dedup();
        out.trouble.push(format!(
            "stops on {} belong to another Kalshi account than the key in use reads: NOT watched",
            others.join(", ")
        ));
    }
    if mine.is_empty() {
        return;
    }
    let c = door.client();
    let were_open = read_buys(door, st, &mine, now, out);
    // From here a stop's count is what its own buy has filled, never the number asked.
    let mut mine: Vec<(KalshiStop, super::Result<Option<store::KalshiOrderRow>>)> = mine
        .into_iter()
        .map(|s| {
            let mut s = s.clone();
            let buy = own_buy(st, &s);
            if let Ok(Some(b)) = &buy {
                if !buy_open(b) {
                    let _ = st.kalshi_stop_covers(&s.from_order, b.filled);
                }
                s.count = s.count.min(b.filled);
            }
            (s, buy)
        })
        .collect();
    mine.sort_by_key(|(s, _)| readings.asked.get(&s.id).copied());
    let (positions, markets) = {
        let mut tickers: Vec<String> = mine.iter().map(|(s, _)| s.ticker.clone()).collect();
        tickers.sort();
        tickers.dedup();
        match (c.open_positions(), c.markets(&tickers)) {
            (Ok(p), Ok(m)) => (p, m),
            (Err(e), _) | (_, Err(e)) => {
                readings.forget_these(stops);
                out.trouble.push(e);
                out.failed = true;
                return;
            }
        }
    };
    let mut sales: Vec<Sold<'_>> = vec![];
    let mut tidied: Vec<Tidied<'_>> = vec![];
    let mut turn_taken = false;
    let mut exchange_open = None;
    let mut last_order: Option<std::time::Instant> = None;
    for (s, buy) in &mine {
        let side = side_of(s);
        let tag = format!("stop on {} at {}", s.ticker, named(s));
        if let Err(e) = readable(st, s) {
            readings.forget_one(s.id);
            out.trouble
                .push(format!("{tag}: {e}; nothing is sold until it can be read"));
            continue;
        }
        let buy = match buy {
            Ok(b) => b.as_ref(),
            Err(e) => {
                readings.forget_one(s.id);
                out.trouble
                    .push(format!("{tag}: {e}; nothing is sold until it can be read"));
                continue;
            }
        };
        let filling = buy.is_some_and(buy_open);
        let later = match later_buys(door, st, s, buy, false, now) {
            Ok(l) => l,
            Err(e) => {
                readings.forget_one(s.id);
                out.trouble
                    .push(format!("{tag}: {e}; nothing is sold until it can be read"));
                continue;
            }
        };
        // Until it sends something this look.
        readings.waits.insert(s.id);
        if s.status == "firing" {
            readings.forget_one(s.id);
            if let Err(e) = take_up(st, s, filling, now, &mut sales, out) {
                out.trouble.push(format!(
                    "{tag}: its last sale is not settled: {e}; nothing is sold until it is"
                ));
            }
            continue;
        }
        let mut shown = positions.iter().find(|p| p.ticker == s.ticker).cloned();
        let mut held = shown.as_ref().map_or(0.0, |p| p.held(side.yes()));
        let mut tries = tries_so_far(&s.detail);
        let since = secs_since(&s.updated_at, now).unwrap_or(0);
        if tries.is_some() && since >= FIRING_FOR_SECS {
            tries = None;
            readings.forget_one(s.id);
            let w = format!("it was trying to sell {since} seconds ago; {AGAIN}");
            if st
                .kalshi_stop_move_at(s.id, "armed", "armed", None, &w, now)
                .unwrap_or(false)
            {
                out.tell.push(format!("Kalshi {tag}: {w}"));
            }
        } else if tries.is_some() && since >= FIRING_FOR_SECS / 4 {
            // Still at it: a program that starts again goes by this.
            let _ = st.kalshi_stop_move_at(s.id, "armed", "armed", None, &s.detail, now);
        }
        // One at a time, or an order of the owner's would wait for them all. One just hit goes at
        // once, and so does one that had nothing to send.
        if tries.is_some() && readings.goes_on(s) && readings.asked.contains_key(&s.id) {
            if turn_taken {
                readings.waits.remove(&s.id);
                continue;
            }
            turn_taken = true;
        }
        readings.asked.remove(&s.id);
        let needs = needs_you(st, s.id);
        let unread = has_unread(st, s);
        let mut not_known = needs;
        if needs || unread {
            readings.asked.insert(s.id, now);
            let (unknown, newly) = match read_back_tries(door, st, s) {
                Ok(x) => x,
                Err(e) => {
                    readings.forget_one(s.id);
                    out.trouble
                        .push(format!("{tag}: {e}; nothing is sold until it can be read"));
                    continue;
                }
            };
            match c.open_positions() {
                Ok(p) => {
                    shown = p.into_iter().find(|p| p.ticker == s.ticker);
                    held = shown.as_ref().map_or(0.0, |p| p.held(side.yes()));
                }
                Err(e) => {
                    readings.forget_one(s.id);
                    out.trouble.push(format!("{tag}: {e}"));
                    continue;
                }
            }
            let sold = sold_by(st, &sales_kept(st, s.id).0);
            let head = format!(
                "Kalshi stop on {} {} at {}",
                s.ticker,
                side.word(),
                named(s)
            );
            let gone = later.own_left(s.count - sold, held) == (0.0, true);
            if sold > 0.0 && !filling && (gone || held <= 0.0) {
                let w = format!(
                    "fired; its sale's answer was not clear when it was sent; read back, {sold} sold: all it covered"
                );
                if st
                    .kalshi_stop_move_at(s.id, "armed", "fired", None, &w, now)
                    .unwrap_or(false)
                {
                    if newly {
                        sales.push(Sold {
                            stop: s,
                            head,
                            words: w,
                        });
                    } else {
                        out.tell.push(format!("{head}: {w}"));
                    }
                }
                readings.forget_one(s.id);
                continue;
            }
            not_known |= !unknown.is_empty();
            if newly && unknown.is_empty() && !needs {
                out.said.push(format!(
                    "{head}: its last sale's answer was not clear when it was sent; read back, it sold {sold} in all; what is left is tried again"
                ));
            }
            if let Some(first) = unknown.iter().map(|r| r.created_at.as_str()).min() {
                let old = DateTime::parse_from_rfc3339(first).is_ok_and(|t| {
                    (now - t.with_timezone(&Utc)).num_seconds() >= super::door::READ_LAG_SECS
                });
                if !old {
                    if held > 0.0 {
                        out.said.push(format!(
                            "{tag}: its last sale's answer is not read back yet; nothing more is sold until it is (two minutes on, if it is still not known, the stop needs you)"
                        ));
                    }
                    continue;
                }
                if held > 0.0 {
                    if !needs {
                        let coids: Vec<&str> =
                            unknown.iter().map(|r| r.client_order_id.as_str()).collect();
                        let w = format!(
                            "{NEEDS_YOU}: its sale's answer was not clear, and two minutes on Kalshi's reads neither confirm nor rule out that it sold; this stop sells nothing more by itself. {held} {} shown held now: Close on Positions sells it, or Cancel takes this stop away",
                            side.word()
                        );
                        match st.set_mark(&needs_mark(s.id), Some(&coids.join(","))) {
                            Ok(()) => {
                                let wrote = st
                                    .kalshi_stop_move_at(s.id, "armed", "armed", None, &w, now)
                                    .unwrap_or(false);
                                out.tell.push(format!(
                                    "{head}: {w}{}",
                                    if wrote {
                                        ""
                                    } else {
                                        " (its line on the page could not be written)"
                                    }
                                ));
                            }
                            Err(e) => out.trouble.push(format!(
                                "{tag}: its sale is not known two minutes on and the store could not mark it as needing you ({e}); nothing more is sold"
                            )),
                        }
                    }
                    continue;
                }
            } else if needs && held > 0.0 {
                readings.forget_one(s.id);
                if st.mark(&needs_mark(s.id)).ok().flatten().as_deref() != Some(READ_BACK) {
                    let w = format!(
                        "{NEEDS_YOU}: its sale is now read back ({sold} sold in all); it does not watch again by itself. {held} {} shown held now: Close on Positions sells it, or Cancel takes this stop away",
                        side.word()
                    );
                    if st.set_mark(&needs_mark(s.id), Some(READ_BACK)).is_ok() {
                        let _ = st.kalshi_stop_move_at(s.id, "armed", "armed", None, &w, now);
                        out.tell.push(format!("{head}: {w}"));
                    }
                }
                continue;
            }
        }
        if buy.is_some() && !filling && !needs && !unread {
            let sold = sold_by(st, &sales_kept(st, s.id).0);
            let gone = held > 0.0 && later.own_left(s.count - sold, held) == (0.0, true);
            if sold > 0.0 && (sold >= s.count || gone) {
                let w = if sold >= s.count {
                    format!("fired; its own buy is over, and the {sold} it filled are sold")
                } else {
                    format!(
                        "fired; {sold} of the {} its own buy filled are sold, and the rest went elsewhere",
                        s.count
                    )
                };
                if st
                    .kalshi_stop_move_at(s.id, "armed", "fired", None, &w, now)
                    .unwrap_or(false)
                {
                    out.tell.push(format!("Kalshi {tag}: {w}"));
                }
                readings.forget_one(s.id);
                continue;
            }
        }
        let (left, sure) = later.own_left(s.count, held);
        if held > 0.0 && s.count > 0.0 && left <= 0.0 && !sure {
            // Its own were sold by hand, or the later buy is not in Kalshi's positions yet: known
            // two minutes after that buy.
            continue;
        }
        if held <= 0.0 || (buy.is_some() && left <= 0.0) {
            // Nothing shown held is not nothing held: Kalshi's positions lag
            // a fill by a moment. The stop ends only when its buy's row is
            // settled, nothing of it rests, and no fill of it is fresh: never
            // in the look that found its buy over.
            // What else is held there was not bought with it and is not its to sell.
            let others = held > 0.0;
            if !nothing_held(c, st, s, now)
                || (were_open.contains(&s.from_order) && !filling)
                || (others && filling)
            {
                if let Some(b) = buy.filter(|_| others && filling) {
                    let bid = markets.iter().find(|m| m.ticker == s.ticker);
                    if bid
                        .and_then(|m| m.bid(side.yes()))
                        .is_none_or(|bid| bid > s.stop_cents)
                    {
                        readings.forget_one(s.id);
                        continue;
                    }
                    let first = *readings.first.entry(s.id).or_insert(now);
                    if (now - first).num_seconds() >= READ_AGAIN_SECS {
                        readings.hit.insert(s.id);
                        out.trouble.push(format!(
                            "{tag}: hit, NOT sold: {}, and it sells only what that buy bought; {held} {} are held there",
                            if unclear(b) {
                                "its buy's answer is not clear yet"
                            } else if b.status == "resting" && s.count > 0.0 {
                                "its buy still rests, and what of it filled is sold"
                            } else if b.status == "resting" {
                                "its buy still rests, with nothing of it filled as far as Kalshi has said"
                            } else {
                                "Kalshi does not say what its buy filled"
                            },
                            side.word()
                        ));
                    }
                }
                continue;
            }
            let (detail, why) = if not_known {
                let w = format!(
                    "{NOTHING_HELD}; its last sale's answer was not clear when it was sent, and what it sold is not known"
                );
                (w.clone(), w)
            } else if others {
                let (w, how) = if s.count > 0.0 {
                    (format!("{NOTHING_HELD} of its own buy"), "bought later")
                } else {
                    (
                        format!("{NOTHING_HELD} of its own buy, which filled nothing"),
                        "not bought with it",
                    )
                };
                let why = format!("{w}; the {held} {} held there were {how}", side.word());
                (w, why)
            } else {
                (
                    NOTHING_HELD.to_string(),
                    format!("{NOTHING_HELD} (sold elsewhere, or its buy did not fill)"),
                )
            };
            if st
                .kalshi_stop_move_at(s.id, "armed", "cancelled", None, &detail, now)
                .unwrap_or(false)
            {
                out.tell.push(format!(
                    "Kalshi stop on {} {} at {}: ended, {why}; nothing watches that market",
                    s.ticker,
                    side.word(),
                    named(s)
                ));
            }
            continue;
        }
        let Some(m) = markets.iter().find(|m| m.ticker == s.ticker) else {
            readings.forget_one(s.id);
            out.trouble
                .push(format!("{tag}: its market could not be read"));
            continue;
        };
        let bid = m.bid(side.yes());
        if tries.is_none() {
            let Some(bid) = bid else {
                readings.forget_one(s.id);
                out.trouble.push(format!(
                    "{tag}: no one is bidding, so it can neither be checked nor sold; {held} {} still held",
                    side.word()
                ));
                continue;
            };
            if bid > s.stop_cents {
                readings.forget_one(s.id);
                continue;
            }
            match readings.first.get(&s.id) {
                Some(first) if (now - *first).num_seconds() >= READ_AGAIN_SECS => {}
                Some(_) => continue,
                None => {
                    readings.first.insert(s.id, now);
                    out.said.push(format!(
                        "{tag}: the bid is {}, at or under it; it fires if the next reading is too",
                        cents_word(bid)
                    ));
                    continue;
                }
            }
        }
        // Hit: from here it tries until all it covers is sold, whatever the bid does.
        readings.hit.insert(s.id);
        let (sold, maybe) = tries_sold(st, s);
        let quiet = c.too_many().is_some();
        let later = match later_buys(door, st, s, buy, !quiet, now) {
            Ok(l) => l,
            Err(e) => {
                out.trouble.push(format!(
                    "{tag}: {STUCK} yet: {e}; nothing is sold until it can be read"
                ));
                continue;
            }
        };
        let own = later.own_left(s.count - sold - maybe, held).0;
        if own < 1.0 {
            if maybe > 0.0 {
                out.said.push(format!(
                    "{tag}: its last sale's answer is not read back yet and it may have sold all the stop covers; nothing more is sold until it is read back"
                ));
            } else if !filling && s.count - sold < 1.0 {
                let w = format!(
                    "{UNDER_ONE} ({} of its {} not sold yet), which a sale in whole contracts cannot sell; it sells nothing more: Close on Positions sells what is held",
                    s.count - sold,
                    s.count
                );
                if !s.detail.starts_with(UNDER_ONE)
                    && st
                        .kalshi_stop_move_at(s.id, "armed", "armed", None, &w, now)
                        .unwrap_or(false)
                {
                    out.tell.push(format!("Kalshi {tag}: {w}"));
                }
            }
            continue;
        }
        let head = format!(
            "Kalshi stop on {} {} at {}{}",
            s.ticker,
            side.word(),
            named(s),
            bid.map_or(String::new(), |b| format!(" (bid {})", cents_word(b)))
        );
        let sale = sale_of(s);
        let floor = match sale {
            StopSale::NoLower(f) => Some(f as f64),
            StopSale::Market => None,
        };
        if m.closed() {
            let w = format!(
                "over: the market is closed, with {own} {} still held; Kalshi pays them out when it settles",
                side.word()
            );
            if st
                .kalshi_stop_move_at(s.id, "armed", "failed", None, &w, now)
                .unwrap_or(false)
            {
                out.tell.push(format!("{head}: {w}"));
            }
            continue;
        }
        let nothing_to_send = if quiet {
            Some("Kalshi says too many requests; it goes on as soon as Kalshi takes them".into())
        } else if m.paused() {
            Some("the market is paused; it sells the moment trading is back".to_string())
        } else if s.detail.contains(PAUSED)
            && !*exchange_open.get_or_insert_with(|| !matches!(c.trading_on(), Ok(false)))
        {
            Some(format!("{PAUSED}; it sells the moment trading is back"))
        } else {
            no_taker(bid, floor)
        };
        if let Some(why) = nothing_to_send {
            wait(st, s, tries, &why, now, out);
            continue;
        }
        let pos = match shown.as_ref().map(|p| door.sale_room(p, now)) {
            None => continue,
            Some(Err(e)) => {
                wait(st, s, tries, &e, now, out);
                continue;
            }
            Some(Ok(p)) => p,
        };
        let ask = later
            .own_left(s.count - sold - maybe, pos.held(side.yes()))
            .0;
        if ask < 1.0 {
            wait(st, s, tries, super::door::BEHIND, now, out);
            continue;
        }
        match st.kalshi_stops(&["armed"]) {
            Ok(armed) if armed.iter().any(|x| x.id == s.id) => {}
            Ok(_) => continue,
            Err(e) => {
                out.trouble.push(format!(
                    "{tag}: {STUCK}: this program's store cannot be read ({e:#}); it is tried again at each look"
                ));
                continue;
            }
        }
        let just_hit = tries.is_none();
        let before = tries.unwrap_or(0);
        let coid = new_coid(door.site());
        readings.asked.insert(s.id, now);
        // The line carries the count, for a program that ends in the middle of this try.
        let sending = format!("{}sending", trying_head(before + 1));
        match st.kalshi_stop_move_at(s.id, "armed", "firing", Some(&coid), &sending, now) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                out.trouble.push(format!(
                    "{tag}: {STUCK}: this program's store cannot write ({e:#}), and a sale it cannot note is not sent; it is tried again at each look"
                ));
                continue;
            }
        }
        // Back to trying, with nothing sent this time.
        let not_sent = |out: &mut Looked, why: &str| {
            let w = format!("{}{why}", trying_head(before));
            let _ = st.kalshi_stop_move_at(s.id, "firing", "armed", None, &w, ended());
            if just_hit {
                out.tell.push(format!("{head}: {w}"));
            } else {
                out.said.push(format!("{tag}: {w}"));
            }
        };
        let checked = match sale_order(&pos, ask, sale) {
            Ok(c) => c,
            Err(e) => {
                not_sent(out, &e);
                continue;
            }
        };
        let mut other_buys: Vec<f64> = vec![];
        let mut crossing: Vec<super::state::Resting> = vec![];
        let mut own_rested = false;
        let worst = sale.worst_cents() as f64;
        let read_end = std::time::Instant::now() + resting_read_for();
        let read = c.within(read_end, || door.resting_known());
        let mut end = std::time::Instant::now() + cancels_for();
        let mut bad = None;
        match read {
            Err(e) => bad = Some(format!("the resting orders could not be read ({e})")),
            Ok(resting) => {
                for o in resting.iter().filter(|o| o.ticker == s.ticker) {
                    let offer = o.is_bid() != side.yes();
                    let its_buy = !s.from_order.is_empty() && o.client_order_id == s.from_order;
                    if its_buy && !offer {
                        own_rested = true;
                        let x = if std::time::Instant::now() >= end {
                            left_resting(o, cancels_for())
                        } else {
                            c.within(end, || door.cancel_unread(o, "stop"))
                        };
                        out.said.push(format!("{tag}: {}", x.words));
                        if !x.ok && just_hit {
                            out.tell.push(format!(
                                "{head}: the rest of its own buy was not cancelled before the sale ({}); it may still fill, with no stop",
                                x.words
                            ));
                        }
                        continue;
                    }
                    if !offer {
                        let at = if side.yes() {
                            o.yes_price_cents
                        } else {
                            100.0 - o.yes_price_cents
                        };
                        if at >= worst && sale == StopSale::Market {
                            crossing.push(o.clone());
                        } else if o.seen {
                            other_buys.push(at);
                        }
                        continue;
                    }
                    let began = std::time::Instant::now();
                    let x = door.cancel(o, "stop");
                    end += began.elapsed();
                    out.said.push(format!("{tag}: {}", x.words));
                    if x.blocks {
                        bad = Some(format!(
                            "an offer to sell there could not be cancelled first ({})",
                            x.words
                        ));
                    }
                }
            }
        }
        if let Some(why) = bad {
            not_sent(out, &why);
            continue;
        }
        readings.forget_one(s.id);
        if !add_try(st, s, &coid) {
            let why = "the store could not keep the sale in the stop's list";
            not_sent(out, why);
            continue;
        }
        let mut cancels = vec![];
        for o in crossing {
            let x = if std::time::Instant::now() >= end {
                left_resting(&o, cancels_for())
            } else {
                c.within(end, || door.cancel_unread(&o, "stop"))
            };
            if !x.ok && o.seen {
                other_buys.push(if side.yes() {
                    o.yes_price_cents
                } else {
                    100.0 - o.yes_price_cents
                });
            }
            cancels.push((o, x));
        }
        if !cancels.is_empty() && (just_hit || cancels.iter().any(|(_, x)| x.ok)) {
            tidied.push(Tidied {
                stop: s,
                head: head.clone(),
                cancels,
            });
        }
        if let Some(t) = last_order {
            std::thread::sleep(ORDERS_APART.saturating_sub(t.elapsed()));
        }
        last_order = Some(std::time::Instant::now());
        let sent = door.place(&checked, &coid, "stop");
        readings.waits.remove(&s.id);
        let n = before + 1;
        let (covers, sure) = later.own_left(s.count - sold, held);
        let covers = covers.floor();
        let all = sent.filled > 0.0 && sent.filled >= sent.asked && sent.asked >= covers;
        // What its buy filled while the rest of it was cancelled is still to be sold.
        let more = if all && (own_rested || filling) {
            read_buys(door, st, &[s], now, out);
            match own_buy(st, s) {
                Ok(Some(b)) if b.filled > s.count => Some(format!(
                    "{} more filled while the rest of it was cancelled",
                    b.filled - s.count
                )),
                Ok(Some(b)) if !buy_open(&b) => None,
                _ => Some("the rest of it is not known to be over".to_string()),
            }
        } else if all && !sure {
            Some("a later buy there is not in Kalshi's positions for sure yet".to_string())
        } else {
            None
        };
        let so_far = if sold + sent.filled > 0.0 {
            format!("{} of {} sold so far; ", sold + sent.filled, s.count)
        } else {
            String::new()
        };
        let mut same_no = false;
        let (to, w) = if let Some(more) = &more {
            (
                "armed",
                format!(
                    "{}fired for what its own buy had filled: {}; {more}, so it still watches that",
                    trying_head(n),
                    sent.words
                ),
            )
        } else if all && sent.ok {
            let after = if n > 1 {
                format!(" after {n} tries")
            } else {
                String::new()
            };
            ("fired", format!("fired{after}: {}", sent.words))
        } else if all {
            (
                "fired",
                format!(
                    "fired; its answer was not clear when it was sent; read back, {} of {} sold: {}",
                    sent.filled, sent.asked, sent.words
                ),
            )
        } else if matches!(sent.status.as_str(), "not_placed" | "rejected") {
            let why = match sent.refused.as_ref().map(|(n, code)| (*n, code.as_str())) {
                Some((_, "trading_is_paused" | "exchange_is_paused")) => {
                    readings.waits.insert(s.id);
                    readings.asked.remove(&s.id);
                    format!("{PAUSED}; it sells the moment trading is back")
                }
                Some((_, "market_inactive")) | None => {
                    readings.waits.insert(s.id);
                    sent.words.clone()
                }
                Some((400 | 401 | 403 | 404 | 410, _))
                | Some((_, "TRADING_BLOCKED" | "DECREASE_POSITION_ONLY")) => {
                    same_no = true;
                    sent.words.clone()
                }
                Some(_) => sent.words.clone(),
            };
            ("armed", format!("{}{so_far}{why}", trying_head(n)))
        } else if sent.ok {
            let (why, own) = why_not_sold(c, &s.ticker, side, &other_buys, floor);
            same_no = own;
            (
                "armed",
                format!(
                    "{}{so_far}{}; {why}; {} {} still held by this program's count",
                    trying_head(n),
                    sent.words,
                    (held - sent.filled).max(0.0),
                    side.word()
                ),
            )
        } else {
            let read = if sent.filled > 0.0 {
                format!("read back, {} of {} sold", sent.filled, sent.asked)
            } else if matches!(sent.status.as_str(), "unknown" | "sending") {
                "whether it sold is not known yet".to_string()
            } else if sent.words.contains(NO_FILL_COUNT) {
                "read back, Kalshi did not say what filled, so whether it sold is not known"
                    .to_string()
            } else {
                "read back, it did not sell".to_string()
            };
            (
                "armed",
                format!(
                    "{}hit; its sale's answer was not clear when it was sent ({read}): {}; while that is not known nothing more is sold, and if it is still not known two minutes on, the stop needs you; what is left is tried again as soon as it is known, {}, never for more than is held",
                    unclear_head(n),
                    sent.words,
                    sale.words()
                ),
            )
        };
        if same_no {
            *readings.same_no.entry(s.id).or_default() += 1;
        } else {
            readings.same_no.remove(&s.id);
        }
        let _ = st.kalshi_stop_move_at(s.id, "firing", to, None, &w, ended());
        // One line when it is hit and does not sell at once, and one when it is sold.
        let last = to == "fired" || more.is_some();
        if just_hit || last {
            out.tell.extend(
                sent.tell
                    .iter()
                    .map(|l| format!("{l}; its stop: {}", named(s))),
            );
        }
        if sent.filled > 0.0 {
            keep_sold(st, s, &coid);
        } else if st
            .kalshi_order(&coid)
            .is_ok_and(|r| r.is_some_and(|r| !unclear(&r) && !no_count(&r) && r.filled <= 0.0))
        {
            drop_try(st, s, &coid);
        }
        if last {
            sales.push(Sold {
                stop: s,
                head,
                words: w,
            });
        } else if just_hit {
            out.tell.push(format!("{head}: {w}"));
        } else {
            out.said.push(format!("{tag}: {w}"));
        }
    }
    tell_tidied(door, st, tidied, out);
    tell_sold(door, st, sales, out);
}
