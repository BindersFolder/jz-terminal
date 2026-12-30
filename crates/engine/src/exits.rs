//! The rules of a stop or target the server watches for a stock held long: what a plan may say,
//! its prices, when a price counts, and what a sale is sent as. No reads, no writes, no clock of
//! its own. Prices and sizes are decimals in text and are worked out in billionths.

use chrono::{DateTime, Utc};
use store::exits::{ExitLeg, ExitPlan, ExitPrices, ExitSide, ONE, units, units_text};

use crate::calendar::{Phase, close_time, ny, session_phase};
use crate::sessions::{FRESH_SECS, SPREAD_PCT, Session};

/// How old a price may be in regular hours, by its own time. Outside them: `FRESH_SECS`.
pub const REGULAR_FRESH_MS: i64 = 15_000;
/// A price's time may be this far ahead of the clock.
const AHEAD_MS: i64 = 5_000;
/// The widest spread, in percent of the middle, at which the bid counts alone in regular hours.
/// Outside them: `SPREAD_PCT`.
pub const REGULAR_SPREAD_PCT: f64 = 1.0;
/// The widest spread, in percent of the middle, at which an ask at or under the stop needs no trade.
const ASK_SPREAD_PCT: f64 = 10.0;
/// The least time between the two readings that set a stop off.
pub const REGULAR_GAP_MS: i64 = 3_000;
pub const THIN_GAP_MS: i64 = 10_000;
/// Two looks further apart than this are not in a row.
const LOST_MS: i64 = 60_000;
/// How long before the close a sale goes as an after-hours limit, so none waits for the next open.
pub const CLOSING_SECS: i64 = 30;
/// How far under the bid an at-market sale asks outside regular hours, in percent.
pub const UNDER_BID_PCT: i128 = 1;

const HUNDRED: i128 = 100 * ONE;

/// The step a price moves in: a cent from $1.00, a hundredth of a cent under it.
fn tick(n: i128) -> i128 {
    if n >= ONE { ONE / 100 } else { ONE / 10_000 }
}

fn down(n: i128) -> i128 {
    n - n % tick(n)
}

/// A price as text: 2 decimals from $1.00, up to 4 under it.
fn price_text(n: i128) -> String {
    let t = units_text(n);
    match t.split_once('.') {
        None => format!("{t}.00"),
        Some((_, f)) if f.len() == 1 => format!("{t}0"),
        _ => t,
    }
}

fn price(text: &str) -> Option<i128> {
    units(text).filter(|n| *n > 0)
}

/// A price from a feed; the nearest billionth, so 9.8 is 9.80 and not a hair under.
fn seen(p: Option<f64>) -> Option<i128> {
    let p = p.filter(|p| p.is_finite() && *p > 0.0 && *p < 1e9)?;
    Some((p * ONE as f64).round() as i128).filter(|n| *n > 0)
}

/// A plan as it may be kept: refused in plain words when it cannot work, else with its numbers
/// written one way ("2.0" is "2", "9.8" is "9.80"). `preset`: the usual setup, which takes no
/// price of any kind. Whether a price is on the right side of the stock is `about`'s question.
pub fn check(p: &ExitPlan, preset: bool) -> Result<ExitPlan, String> {
    let on_tick = |what: &str, text: &str| {
        let n = price(text).ok_or(format!("{what} needs a price over 0."))?;
        // More decimals than a price has would be cut off without a word.
        if n % tick(n) != 0 || finer(text) {
            return Err(format!(
                "{what} takes 2 decimals from $1.00, and 4 under it."
            ));
        }
        Ok(price_text(n))
    };
    let leg = |what: &str, l: &ExitLeg, kinds: &[&str], most: i128| -> Result<ExitLeg, String> {
        if !kinds.contains(&l.kind.as_str()) {
            return Err(format!("{what} cannot be set in \"{}\".", l.kind));
        }
        if l.kind == "price" {
            if preset {
                return Err(format!(
                    "{what} in the usual setup is in percent or dollars: one price cannot suit every stock."
                ));
            }
            return Ok(ExitLeg {
                kind: l.kind.clone(),
                value: on_tick(what, &l.value)?,
            });
        }
        let n = price(&l.value)
            .filter(|_| !finer(&l.value))
            .ok_or(format!("{what} needs a number over 0."))?;
        if n > most && !l.kind.ends_with("dollars") {
            return Err(format!("{what} is too many percent."));
        }
        Ok(ExitLeg {
            kind: l.kind.clone(),
            value: units_text(n),
        })
    };
    let stops = ["pct", "dollars", "price", "trail_pct", "trail_dollars"];
    let stop = p.stop.as_ref();
    let stop = stop.map(|l| leg("The stop", l, &stops, HUNDRED - 1));
    let target = p.target.as_ref();
    let target = target.map(|l| leg("The target", l, &stops[..3], 100 * HUNDRED));
    let (stop, target) = (stop.transpose()?, target.transpose()?);
    if stop.is_none() && target.is_none() {
        return Err("Set a stop or a target.".into());
    }
    let no_lower = match (p.sale.as_str(), &p.no_lower) {
        ("market", None) => None,
        ("market", Some(_)) => {
            return Err("A lowest price goes only with \"no lower than\".".into());
        }
        ("no_lower", _) if preset => {
            return Err(
                "The usual setup sells at market: a lowest price is set on the ticket.".into(),
            );
        }
        ("no_lower", Some(_)) if stop.is_none() => {
            return Err("A lowest price goes only with a stop.".into());
        }
        ("no_lower", Some(t)) => Some(on_tick("The lowest price", t)?),
        ("no_lower", None) => return Err("Set the lowest price it may sell at.".into()),
        _ => return Err("A stop sells at market or no lower than a price.".into()),
    };
    if !(1..=50).contains(&p.floor_pct) {
        return Err("The floor after hours is 1 to 50 percent under the stop.".into());
    }
    Ok(ExitPlan {
        stop,
        target,
        sale: p.sale.clone(),
        no_lower,
        floor_pct: p.floor_pct,
    })
}

/// More decimals than are counted here.
fn finer(text: &str) -> bool {
    text.trim()
        .split_once('.')
        .is_some_and(|(_, f)| f.trim_end_matches('0').len() > 9)
}

/// A plan's prices from the average fill; a trailing stop counts from `high`, or from the fill
/// with no high yet. The stop, the target and the floor round down, so a stop sells where it was
/// asked to on the prices the stock trades in; a target that would round onto the fill is one
/// step over it. Err: words on why there is no price, and none is guessed.
pub fn prices(p: &ExitPlan, entry: Option<&str>, high: Option<&str>) -> Result<ExitPrices, String> {
    let entry = entry.and_then(price);
    let paid = || entry.ok_or("What you paid is not known, so the price cannot be worked out.");
    let stop = match &p.stop {
        None => None,
        Some(l) => {
            let v = price(&l.value).ok_or("The stop has no number.")?;
            let from = match l.kind.as_str() {
                "trail_pct" | "trail_dollars" => match high.and_then(price) {
                    Some(h) => h,
                    None => paid()?,
                },
                "price" => v,
                _ => paid()?,
            };
            let at = match l.kind.as_str() {
                "price" => v,
                "pct" | "trail_pct" => from * (HUNDRED - v) / HUNDRED,
                _ => from - v,
            };
            if at <= 0 || down(at) <= 0 {
                return Err(format!(
                    "The stop would be at zero or under: the stock is at {}. Set another.",
                    price_text(down(from))
                ));
            }
            Some(down(at))
        }
    };
    let target = match &p.target {
        None => None,
        Some(l) => {
            let v = price(&l.value).ok_or("The target has no number.")?;
            Some(match l.kind.as_str() {
                "price" => down(v),
                k => {
                    let e = paid()?;
                    let at = if k == "pct" {
                        e * (HUNDRED + v) / HUNDRED
                    } else {
                        e + v
                    };
                    match down(at) {
                        t if t > e => t,
                        _ => down(e) + tick(e),
                    }
                }
            })
        }
    };
    let floor = stop
        .filter(|_| p.sale == "market")
        .map(|s| down(s * (100 - p.floor_pct as i128) / 100).max(ONE / 10_000));
    Ok(ExitPrices {
        stop: stop.map(price_text),
        target: target.map(price_text),
        floor: floor.map(price_text),
    })
}

/// The prices a Preview shows, refused when one would sell at once or never. `entry`: what
/// percent and dollars count from (the fill a buy expects, averaged with the shares it joins
/// through `store::exits::average`; the average cost of shares held). `against`: what the
/// stock is worth when it starts (the fill a buy expects; the bid now for shares held). `high`:
/// where a trailing stop counts from; for a new one the same as `against`.
pub fn about(
    p: &ExitPlan,
    entry: &str,
    against: &str,
    high: Option<&str>,
) -> Result<ExitPrices, String> {
    let at = prices(p, Some(entry), high.or(Some(against)))?;
    let now = price(against).ok_or("There is no price to check the stop against.")?;
    let get = |t: &Option<String>| t.as_deref().and_then(price);
    if let Some(s) = get(&at.stop).filter(|s| *s >= now) {
        return Err(format!(
            "The stop at {} is not under {}, so it would sell at once.",
            price_text(s),
            price_text(down(now))
        ));
    }
    if let Some(t) = get(&at.target).filter(|t| *t <= now) {
        return Err(format!(
            "The target at {} is not over {}, so it would sell at once.",
            price_text(t),
            price_text(down(now))
        ));
    }
    lowest_fits(p, get(&at.stop))?;
    Ok(at)
}

fn lowest_fits(p: &ExitPlan, stop: Option<i128>) -> Result<(), String> {
    match (p.no_lower.as_deref().and_then(price), stop) {
        (Some(x), Some(s)) if x > s => Err(format!(
            "The lowest price {} is over the stop at {}, so it could not sell there.",
            price_text(x),
            price_text(s)
        )),
        _ => Ok(()),
    }
}

/// The plan with one side moved to a price, as a line is dragged to it. The side becomes that
/// plain price; a trailing stop keeps trailing at its new distance under `trail_from`
/// (`ExitRow::trail_from`). Ask `would_sell` before it is kept.
pub fn moved(p: &ExitPlan, side: ExitSide, to: &str, trail_from: &str) -> Result<ExitPlan, String> {
    let at = price(to).map(down).ok_or("That is not a price.")?;
    let mut out = p.clone();
    let leg = match side {
        ExitSide::Stop => &mut out.stop,
        ExitSide::Target => &mut out.target,
    };
    let Some(leg) = leg else {
        return Err(format!("There is no {} on it.", side.word()));
    };
    if leg.kind.starts_with("trail_") {
        let high = price(trail_from).ok_or("There is no price for it to trail from.")?;
        if at >= high {
            return Err(format!(
                "A trailing stop must be under {}, the highest price so far.",
                price_text(down(high))
            ));
        }
        leg.value = units_text(match leg.kind.as_str() {
            "trail_dollars" => high - at,
            _ => distance_pct(high, at),
        });
    } else {
        *leg = ExitLeg {
            kind: "price".into(),
            value: price_text(at),
        };
    }
    if side == ExitSide::Stop {
        lowest_fits(p, Some(at))?;
    }
    Ok(out)
}

/// The percent under `high` that comes back to exactly `at`, in as few decimals as do it.
fn distance_pct(high: i128, at: i128) -> i128 {
    let exact = (high - at) * HUNDRED / high;
    let mut step = ONE;
    while step > 1 {
        let low = exact - exact % step;
        for v in [low, low + step] {
            if v > 0 && v < HUNDRED && down(high * (HUNDRED - v) / HUNDRED) == at {
                return v;
            }
        }
        step /= 10;
    }
    exact
}

/// The plan with one side taken off; None when nothing is left, and the row then ends.
pub fn without(p: &ExitPlan, side: ExitSide) -> Option<ExitPlan> {
    let mut out = p.clone();
    match side {
        ExitSide::Stop => {
            out.stop = None;
            (out.sale, out.no_lower) = ("market".into(), None);
        }
        ExitSide::Target => out.target = None,
    }
    (out.stop.is_some() || out.target.is_some()).then_some(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feed {
    /// The best bid and ask of every exchange.
    All,
    /// One exchange's own bid and ask, which can be far from the market's.
    One,
    /// Alpaca's overnight feed: its bid and ask are of now, its trades run late.
    Night,
}

/// One look at a stock, each price with its own time in ms. A price with no time is old.
#[derive(Debug, Clone, PartialEq)]
pub struct Quote {
    pub feed: Feed,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub quote_ms: Option<i64>,
    pub trade: Option<f64>,
    pub trade_ms: Option<i64>,
}

impl Quote {
    fn trade_price(&self) -> Option<i128> {
        seen(self.trade).filter(|_| self.feed != Feed::Night)
    }
}

/// One trade as one source tells of it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Print {
    ms: i64,
    price: i128,
    src: &'static str,
}

/// Two sources give one trade times of their own: only one later by more than this is another.
const SAME_TRADE_MS: i64 = 2_000;

impl Print {
    /// Whether this is `first` seen again. From one source it has the same time; from another a
    /// time not clearly later, and the same price to the cent.
    fn again(&self, first: &Print) -> bool {
        if self.src == first.src {
            return self.ms == first.ms;
        }
        let near = (self.price - first.price).abs() < tick(first.price);
        near && self.ms - first.ms <= SAME_TRADE_MS
    }
}

/// What a look is worth, from prices of now only.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    bid: Option<i128>,
    /// A stop at or over this is hit.
    hit_from: i128,
    /// A trail may count from this.
    rise_to: i128,
    /// The bid can be trusted: a normal spread, or a trade beside it.
    sure: bool,
    /// The trade it rests on: there is no bid, or none that can be trusted alone.
    print: Option<Print>,
    /// The lowest price anyone sells at, on every exchange, beside a bid not too far under it.
    ask: Option<i128>,
}

impl Reading {
    /// Which source it is from: the same trade can come from two.
    pub fn by(mut self, src: &'static str) -> Self {
        if let Some(p) = &mut self.print {
            p.src = src;
        }
        self
    }

    /// The price of the trade it rests on, if it rests on one.
    pub fn trade(&self) -> Option<String> {
        self.print.map(|p| price_text(p.price))
    }

    /// The bid of now, if there is one.
    pub fn bid(&self) -> Option<String> {
        self.bid.map(price_text)
    }

    /// The lowest price anyone sells at, where a stop may go by it.
    pub fn offer(&self) -> Option<String> {
        self.ask.map(price_text)
    }

    /// Whether it can be trusted alone; if not, another source may do better.
    pub fn sure(&self) -> bool {
        self.sure
    }

    /// What a sale could get about now: the bid, or the last trade without one.
    pub fn about(&self) -> String {
        price_text(self.bid.unwrap_or(self.hit_from))
    }
}

/// How old a price may be, and how wide a spread, in a session.
fn limits(phase: Phase) -> (i64, f64) {
    match phase {
        Phase::Regular => (REGULAR_FRESH_MS, REGULAR_SPREAD_PCT),
        _ => (FRESH_SECS * 1000, SPREAD_PCT),
    }
}

/// A look as a reading; None when nothing in it is fresh, or the market is closed.
/// - a fresh bid with a normal spread stands alone;
/// - one with a wide or crossed spread, no ask, or from one exchange needs a fresh trade; under
///   a stop, an ask at or under it does as well;
/// - with no fresh bid, a fresh trade stands alone.
pub fn read(phase: Phase, q: &Quote, now_ms: i64) -> Option<Reading> {
    if phase == Phase::Closed {
        return None;
    }
    let (old, wide) = limits(phase);
    let fresh = |t: Option<i64>| t.is_some_and(|t| (-AHEAD_MS..=old).contains(&(now_ms - t)));
    let quoted = |p| seen(p).filter(|_| fresh(q.quote_ms));
    let trade = q.trade_price().filter(|_| fresh(q.trade_ms));
    let print = trade
        .zip(q.trade_ms)
        .map(|(price, ms)| Print { ms, price, src: "" });
    let Some(bid) = quoted(q.bid) else {
        return trade.map(|t| Reading {
            bid: None,
            hit_from: t,
            rise_to: t,
            sure: true,
            print,
            ask: None,
        });
    };
    let within = |most: f64| {
        quoted(q.ask).filter(|ask| {
            let spread = (ask - bid) as f64 / ((ask + bid) as f64 / 2.0) * 100.0;
            q.feed != Feed::One && (0.0..=most).contains(&spread)
        })
    };
    let tight = within(wide).is_some();
    let (high, low) = match trade.filter(|_| !tight) {
        Some(t) => (bid.max(t), bid.min(t)),
        None => (bid, bid),
    };
    Some(Reading {
        bid: Some(bid),
        hit_from: high,
        rise_to: low,
        sure: tight || trade.is_some(),
        print: print.filter(|_| !tight),
        ask: within(ASK_SPREAD_PCT),
    })
}

/// True when prices too old to count are at or under the stop: tell the owner, sell nothing.
/// Ask it when `read` gives None.
pub fn old_under(q: &Quote, stop: &str) -> bool {
    let under = |p: Option<i128>| p.zip(price(stop)).is_some_and(|(p, s)| p <= s);
    under(seen(q.bid)) || under(q.trade_price())
}

/// One good reading with the bid at or over the target sets it off.
pub fn target_hit(r: &Reading, target: &str) -> bool {
    r.bid.zip(price(target)).is_some_and(|(b, t)| b >= t)
}

/// Whether a side moved to `to` would sell at once; None when the price now is not known.
pub fn would_sell(side: ExitSide, to: &str, r: Option<&Reading>) -> Option<bool> {
    let (r, to) = r.zip(price(to))?;
    Some(match side {
        ExitSide::Stop => r.hit_from <= to,
        ExitSide::Target => r.bid.unwrap_or(r.hit_from) >= to,
    })
}

#[derive(Debug, Clone, Copy)]
struct Run {
    since: i64,
    /// The highest price in the run for a stop, the lowest for a trail.
    edge: i128,
    /// The trade the first reading rested on, if it did.
    print: Option<Print>,
}

/// Both rest on a trade, and it is one trade.
fn same(now: Option<Print>, first: Option<Print>) -> bool {
    now.zip(first).is_some_and(|(n, f)| n.again(&f))
}

/// The looks in a row at one row, kept in memory by its watcher: a new one after a start, and
/// after a halt.
#[derive(Debug, Clone, Default)]
pub struct Looks {
    phase: Option<Phase>,
    last_ms: i64,
    under: Option<Run>,
    rising: Option<Run>,
}

/// What a look came to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Look {
    /// The price counted. False: say "not checked" once it has lasted.
    pub checked: bool,
    /// The second reading in a row at or under the stop: it is hit.
    pub stop_hit: bool,
    /// Under the stop for long enough, but on one trade only: it waits for another one, or for a
    /// bid that can be trusted. Say so.
    pub one_trade: bool,
    /// The new high of a trailing stop, for the store to raise.
    pub high: Option<String>,
}

impl Looks {
    /// Counts one look. `stop`: the stop's price now, if there is one; `high`: a trailing stop's
    /// high now, None for any other. `r` None: the look failed or nothing in it was fresh, and
    /// the count starts again, as it does in another session. The two readings are at least
    /// `REGULAR_GAP_MS` apart, `THIN_GAP_MS` outside regular hours, and every one between them
    /// is at or under the stop as it is now. The same trade seen again, at whichever source, is one
    /// reading: one bad print sells nothing.
    pub fn look(
        &mut self,
        phase: Phase,
        now_ms: i64,
        r: Option<&Reading>,
        stop: Option<&str>,
        high: Option<&str>,
    ) -> Look {
        if self.phase != Some(phase) || now_ms - self.last_ms > LOST_MS || now_ms < self.last_ms {
            (self.under, self.rising) = (None, None);
        }
        (self.phase, self.last_ms) = (Some(phase), now_ms);
        let gap = match phase {
            Phase::Regular => REGULAR_GAP_MS,
            _ => THIN_GAP_MS,
        };
        let stop = stop.and_then(price);
        let Some(r) = r.filter(|_| phase != Phase::Closed) else {
            (self.under, self.rising) = (None, None);
            return Look::default();
        };
        let mut out = Look {
            checked: true,
            ..Look::default()
        };
        self.under = match stop.filter(|s| r.hit_from <= *s) {
            Some(s) => {
                let offered = r.ask.is_some_and(|a| a <= s);
                let first = self.under.filter(|u| u.edge <= s);
                let edge = first.map_or(r.hit_from, |u| u.edge.max(r.hit_from));
                let print = r.print.filter(|_| !offered);
                if !r.sure && !offered {
                    // A bid that cannot be trusted alone settles nothing, and takes nothing back.
                    out.checked = false;
                    first.map(|u| Run { edge, ..u })
                } else {
                    let run = Run {
                        since: first.map_or(now_ms, |u| u.since),
                        edge,
                        print: first.map_or(print, |u| u.print),
                    };
                    let long = now_ms - run.since >= gap;
                    let again = same(print, run.print);
                    (out.stop_hit, out.one_trade) = (long && !again, long && again);
                    Some(run)
                }
            }
            None => None,
        };
        let fresh_run = Run {
            since: now_ms,
            edge: r.rise_to,
            print: r.print,
        };
        self.rising = match (high.and_then(price), self.rising) {
            (Some(_), _) if !r.sure => None,
            (None, _) => None,
            (Some(_), None) => Some(fresh_run),
            // The same trade seen again is still one print, and one print never lifts a stop.
            (Some(_), Some(u)) if same(r.print, u.print) => Some(Run {
                edge: u.edge.min(r.rise_to),
                ..u
            }),
            (Some(h), Some(u)) => {
                let edge = u.edge.min(r.rise_to);
                if now_ms - u.since >= gap {
                    out.high = (edge > h).then(|| price_text(edge));
                    Some(fresh_run)
                } else {
                    Some(Run { edge, ..u })
                }
            }
        };
        out
    }
}

/// The shares a sale may ask: the smaller of the shares covered (`ExitRow::free`) and the shares
/// held less the other working sells and the unknown sales. 0 when a number cannot be read.
/// `unknown_sells`: every sell of this stock in this account whose order row is sending or
/// unclear, and not only this row's sales: those of a stop that ended are not in `free`.
pub fn size(free: &str, held: &str, other_sells: &str, unknown_sells: &str) -> String {
    let all = [free, held, other_sells, unknown_sells].map(units);
    let [Some(free), Some(held), Some(other), Some(unknown)] = all else {
        return "0".into();
    };
    units_text(free.min(held - other - unknown))
}

/// A sale as it is to be sent: day, for `session`. No limit: at market.
///
/// In the last `CLOSING_SECS` before the close `session` is Extended while the clock still says
/// Regular: `Session::sendable` and `not_now` refuse that, and the sale must go all the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaleOrder {
    pub session: Session,
    pub limit: Option<String>,
    pub qty: String,
    /// The price now, for a broker that asks what a part of a share is worth.
    pub ref_price: Option<String>,
}

/// Why nothing is sent now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    Closed,
    /// No fresh price to set the limit from.
    NoPrice,
    /// The bid is under the floor.
    UnderFloor,
    /// Under one whole share: a part of a share sells only at market, in regular hours. For a
    /// target or "no lower than" it never does.
    PartShare,
    /// No size, or no price on that side.
    Nothing,
}

/// What a sale of `qty` (from `size`) is sent as now. `p` and `at` are `ExitRow::terms`, so the
/// owner's Sell now, asked as a stop, goes at market with no floor. Ask it before the row begins
/// to sell, and again at the send.
/// - A stop at market: MARKET in regular hours, parts of a share too; outside them a limit 1%
///   under the bid, never under the floor.
/// - "No lower than" and a target: a limit at that price, whole shares.
pub fn sale(
    now: DateTime<Utc>,
    side: ExitSide,
    p: &ExitPlan,
    at: &ExitPrices,
    r: Option<&Reading>,
    qty: &str,
) -> Result<SaleOrder, Wait> {
    let qty = price(qty).ok_or(Wait::Nothing)?;
    let session = match session_phase(now) {
        Phase::Closed => return Err(Wait::Closed),
        Phase::Night => Session::Overnight,
        Phase::Regular if !closing(now) => Session::Regular,
        _ => Session::Extended,
    };
    let limit = match side {
        ExitSide::Target => Some(at.target.as_deref().and_then(price).ok_or(Wait::Nothing)?),
        ExitSide::Stop if p.sale == "no_lower" => {
            Some(p.no_lower.as_deref().and_then(price).ok_or(Wait::Nothing)?)
        }
        ExitSide::Stop if session == Session::Regular => None,
        ExitSide::Stop => {
            let r = r.ok_or(Wait::NoPrice)?;
            let bid = r.bid.unwrap_or(r.hit_from);
            let floor = at.floor.as_deref().and_then(price).unwrap_or(0);
            if bid < floor {
                return Err(Wait::UnderFloor);
            }
            let under = down(bid * (100 - UNDER_BID_PCT) / 100);
            Some(under.max(floor).max(ONE / 10_000))
        }
    };
    let qty = match limit {
        None => qty,
        Some(_) => qty - qty % ONE,
    };
    if qty == 0 {
        return Err(Wait::PartShare);
    }
    Ok(SaleOrder {
        session,
        limit: limit.map(price_text),
        qty: units_text(qty),
        ref_price: None,
    })
}

/// The last `CLOSING_SECS` before the close; true after it too.
pub fn closing(now: DateTime<Utc>) -> bool {
    let (d, t) = ny(now);
    (close_time(d) - t).num_milliseconds() <= CLOSING_SECS * 1000
}

/// What a broker's LIVE stops switch is signed over. Its first word (`name`, from
/// `store::exits::Exits::exit_switch_name`) is its own, so no other switch's signature fits it.
pub fn live_switch_text(name: &str, on: bool, by: &str, at: &str) -> String {
    format!("{name}|{on}|{by}|{at}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::ny_time;
    use chrono::{Duration, NaiveDate};

    fn leg(kind: &str, value: &str) -> Option<ExitLeg> {
        Some(ExitLeg {
            kind: kind.into(),
            value: value.into(),
        })
    }

    fn plan(stop: Option<ExitLeg>, target: Option<ExitLeg>) -> ExitPlan {
        ExitPlan {
            stop,
            target,
            sale: "market".into(),
            no_lower: None,
            floor_pct: 10,
        }
    }

    fn lowest(p: ExitPlan, x: &str) -> ExitPlan {
        ExitPlan {
            sale: "no_lower".into(),
            no_lower: Some(x.into()),
            ..p
        }
    }

    fn at(p: &ExitPlan, entry: &str, high: Option<&str>) -> (String, String, String) {
        let x = prices(p, Some(entry), high).unwrap();
        let s = |t: Option<String>| t.unwrap_or_default();
        (s(x.stop), s(x.target), s(x.floor))
    }

    fn three(a: &str, b: &str, c: &str) -> (String, String, String) {
        (a.into(), b.into(), c.into())
    }

    #[test]
    fn a_plan_that_cannot_work_is_refused_and_a_good_one_is_written_one_way() {
        let ok = check(&plan(leg("pct", " 2.0"), leg("price", "10.4")), false).unwrap();
        assert_eq!(ok, plan(leg("pct", "2"), leg("price", "10.40")));
        assert_eq!(check(&ok, false).unwrap(), ok);
        for k in ["pct", "dollars", "trail_pct", "trail_dollars"] {
            assert!(check(&plan(leg(k, "1.5"), None), true).is_ok(), "{k}");
        }
        check(&plan(leg("price", "0.9875"), None), false).unwrap();
        check(&lowest(plan(leg("pct", "2"), None), "9.5"), false).unwrap();
        for (why, p) in [
            ("nothing set", plan(None, None)),
            ("a trailing target", plan(None, leg("trail_pct", "2"))),
            ("an unknown kind", plan(leg("percent", "2"), None)),
            ("zero", plan(leg("pct", "0"), None)),
            ("under zero", plan(leg("pct", "-2"), None)),
            ("not a number", plan(leg("dollars", "1e2"), None)),
            ("all of it", plan(leg("pct", "100"), None)),
            ("too many decimals", plan(leg("pct", "0.0000000001"), None)),
            ("finer than a cent", plan(leg("price", "9.805"), None)),
            (
                "finer than counted",
                plan(leg("price", "9.80000000001"), None),
            ),
            (
                "no lower than, finer than a cent",
                lowest(plan(leg("pct", "2"), None), "9.505"),
            ),
            (
                "no lower than, with no stop",
                lowest(plan(None, leg("pct", "2")), "9.50"),
            ),
            (
                "no lower than, with no price",
                ExitPlan {
                    no_lower: None,
                    ..lowest(plan(leg("pct", "2"), None), "1")
                },
            ),
            (
                "at market, with a lowest price",
                ExitPlan {
                    sale: "market".into(),
                    ..lowest(plan(leg("pct", "2"), None), "1")
                },
            ),
            (
                "an unknown sale",
                ExitPlan {
                    sale: "stop".into(),
                    ..plan(leg("pct", "2"), None)
                },
            ),
            (
                "no floor",
                ExitPlan {
                    floor_pct: 0,
                    ..plan(leg("pct", "2"), None)
                },
            ),
            (
                "a floor too far",
                ExitPlan {
                    floor_pct: 51,
                    ..plan(leg("pct", "2"), None)
                },
            ),
        ] {
            assert!(check(&p, false).is_err(), "{why}");
        }
        for (why, p) in [
            ("a price for the stop", plan(leg("price", "9"), None)),
            ("a price for the target", plan(None, leg("price", "9"))),
            ("a lowest price", lowest(plan(leg("pct", "2"), None), "9")),
        ] {
            assert!(check(&p, false).is_ok(), "{why}");
            assert!(check(&p, true).is_err(), "{why} in the usual setup");
        }
    }

    #[test]
    fn prices_come_from_the_average_fill_or_the_high() {
        for (p, entry, high, want) in [
            (
                plan(leg("pct", "2"), leg("pct", "4")),
                "10.00",
                None,
                three("9.80", "10.40", "8.82"),
            ),
            (
                plan(leg("dollars", "0.25"), leg("dollars", "1")),
                "10.00",
                None,
                three("9.75", "11.00", "8.77"),
            ),
            (
                plan(leg("price", "9.50"), leg("price", "12.00")),
                "10.00",
                None,
                three("9.50", "12.00", "8.55"),
            ),
            (
                plan(leg("trail_pct", "2"), None),
                "10.00",
                None,
                three("9.80", "", "8.82"),
            ),
            (
                plan(leg("trail_pct", "2"), None),
                "10.00",
                Some("11.00"),
                three("10.78", "", "9.70"),
            ),
            (
                plan(leg("trail_dollars", "0.50"), None),
                "10.00",
                Some("11.00"),
                three("10.50", "", "9.45"),
            ),
            (
                plan(None, leg("pct", "4")),
                "10.00",
                None,
                three("", "10.40", ""),
            ),
            (
                lowest(plan(leg("pct", "2"), None), "9.50"),
                "10.00",
                None,
                three("9.80", "", ""),
            ),
            (
                plan(leg("pct", "2"), None),
                "10.003333333",
                None,
                three("9.80", "", "8.82"),
            ),
        ] {
            assert_eq!(at(&p, entry, high), want, "{p:?}");
        }
        for (p, entry) in [
            (plan(leg("dollars", "0.50"), None), Some("0.45")),
            (plan(leg("pct", "2"), None), None),
            (plan(leg("pct", "2"), None), Some("0")),
            (plan(leg("trail_pct", "2"), None), None),
        ] {
            assert!(prices(&p, entry, None).is_err(), "{p:?} {entry:?}");
        }
        // A plain price stands with no fill price known.
        assert!(prices(&plan(leg("price", "9.50"), None), None, None).is_ok());
    }

    #[test]
    fn prices_have_2_decimals_from_a_dollar_and_4_under_it() {
        for (entry, pct, stop) in [
            ("1.02", "2", "0.9996"),
            ("1.03", "2", "1.00"),
            ("1.0204", "2", "0.9999"),
            ("1.0205", "2", "1.00"),
            ("0.5000", "3", "0.485"),
            ("0.0300", "1", "0.0297"),
            ("10.01", "2", "9.80"),
        ] {
            let got = at(&plan(leg("pct", pct), None), entry, None).0;
            assert_eq!(got, stop, "{pct}% under {entry}");
        }
        assert_eq!(at(&plan(None, leg("pct", "2")), "0.99", None).1, "1.00");
        assert_eq!(at(&plan(None, leg("pct", "1")), "0.99", None).1, "0.9999");
    }

    #[test]
    fn a_stop_is_never_a_step_later_than_asked_and_a_target_never_on_the_fill() {
        for cents in 1..4_000i128 {
            let e = cents * ONE / 100 + 3_333_333;
            for v in [1i128, 7, 250, 1_999, 5_000] {
                let pct = v * ONE / 100;
                let p = plan(leg("pct", &units_text(pct)), leg("pct", &units_text(pct)));
                let (stop, target, _) = at(&p, &units_text(e), None);
                let (s, t) = (units(&stop).unwrap(), units(&target).unwrap());
                let asked = e * (HUNDRED - pct) / HUNDRED;
                assert!(s <= asked && asked - s < tick(asked), "{e} {pct}: {stop}");
                assert!(s < e && t > e, "{e} {pct}: {stop} {target}");
                assert_eq!((s % tick(s), t % tick(t)), (0, 0));
            }
        }
    }

    #[test]
    fn a_preview_refuses_a_side_that_would_sell_at_once() {
        let two = plan(leg("price", "9.80"), leg("price", "10.40"));
        about(&two, "10.00", "10.00", None).unwrap();
        for now in ["9.80", "9.79", "10.40", "10.41"] {
            assert!(about(&two, "10.00", now, None).is_err(), "{now}");
        }
        // Held at 10, worth 8: 2% under the cost would sell at once, a trail from now does not.
        assert!(about(&plan(leg("pct", "2"), None), "10.00", "8.00", None).is_err());
        let trail = about(&plan(leg("trail_pct", "2"), None), "10.00", "8.00", None).unwrap();
        assert_eq!(trail.stop.as_deref(), Some("7.84"));
        // Held at 10, worth 12: a stop over the cost keeps a gain, and is no mistake.
        about(&plan(leg("price", "11.00"), None), "10.00", "12.00", None).unwrap();
        assert!(
            about(
                &lowest(plan(leg("pct", "2"), None), "9.81"),
                "10.00",
                "10.00",
                None
            )
            .is_err()
        );
        about(
            &lowest(plan(leg("pct", "2"), None), "9.80"),
            "10.00",
            "10.00",
            None,
        )
        .unwrap();
    }

    #[test]
    fn a_dragged_side_becomes_that_price_and_a_trail_keeps_trailing() {
        let p = plan(leg("pct", "2"), leg("pct", "4"));
        let m = moved(&p, ExitSide::Stop, "9.605", "10.00").unwrap();
        assert_eq!(m, plan(leg("price", "9.60"), leg("pct", "4")));
        let m = moved(&p, ExitSide::Target, "11", "10.00").unwrap();
        assert_eq!(m.target, leg("price", "11.00"));
        assert!(
            moved(
                &plan(leg("pct", "2"), None),
                ExitSide::Target,
                "11",
                "10.00"
            )
            .is_err()
        );
        assert!(moved(&p, ExitSide::Stop, "0", "10.00").is_err());
        assert!(moved(&lowest(p, "9.50"), ExitSide::Stop, "9.40", "10.00").is_err());
        let trail = plan(leg("trail_dollars", "0.50"), None);
        let m = moved(&trail, ExitSide::Stop, "10.20", "11.00").unwrap();
        assert_eq!(m.stop, leg("trail_dollars", "0.8"));
        assert!(moved(&trail, ExitSide::Stop, "11.00", "11.00").is_err());
        let trail = plan(leg("trail_pct", "2"), None);
        let m = moved(&trail, ExitSide::Stop, "9.90", "11.00").unwrap();
        assert_eq!(m.stop, leg("trail_pct", "10"));
        for high in [
            "0.0312", "0.9999", "1.00", "1.01", "11.00", "99.97", "6123.45",
        ] {
            let h = units(high).unwrap();
            for part in 1..200i128 {
                let to = down(h * part / 200);
                if to == 0 {
                    continue;
                }
                let m = moved(&trail, ExitSide::Stop, &price_text(to), high).unwrap();
                let back = prices(&m, Some("1"), Some(high)).unwrap().stop.unwrap();
                assert_eq!(back, price_text(to), "from {high}: {:?}", m.stop);
            }
        }
    }

    #[test]
    fn a_side_taken_off_leaves_the_other_or_nothing() {
        let p = lowest(plan(leg("pct", "2"), leg("pct", "4")), "9.50");
        assert_eq!(
            without(&p, ExitSide::Stop),
            Some(plan(None, leg("pct", "4")))
        );
        let stop = without(&p, ExitSide::Target).unwrap();
        assert_eq!(
            (stop.target.clone(), stop.no_lower.as_deref()),
            (None, Some("9.50"))
        );
        assert_eq!(without(&stop, ExitSide::Stop), None);
    }

    const NOW: i64 = 1_800_000_000_000;

    /// A quote of `bid` and `ask` made `q` seconds ago and a trade made `t` seconds ago.
    fn quote(feed: Feed, bid: f64, ask: f64, q: i64, trade: Option<(f64, i64)>) -> Quote {
        Quote {
            feed,
            bid: Some(bid),
            ask: Some(ask),
            quote_ms: Some(NOW - q * 1000),
            trade: trade.map(|t| t.0),
            trade_ms: trade.map(|t| NOW - t.1 * 1000),
        }
    }

    /// What one look says of a stop at 9.80: hit, not hit, or nothing.
    fn says(phase: Phase, q: &Quote) -> Option<bool> {
        let r = read(phase, q, NOW)?;
        let l = Looks::default().look(phase, NOW, Some(&r), Some("9.80"), None);
        l.checked
            .then(|| would_sell(ExitSide::Stop, "9.80", Some(&r)).unwrap())
    }

    #[test]
    fn what_counts_as_a_reading_in_each_session() {
        use Feed::{All, One};
        use Phase::*;
        for (why, phase, q, want) in [
            (
                "a normal bid at the stop",
                Regular,
                quote(All, 9.8, 9.82, 1, None),
                Some(true),
            ),
            (
                "a normal bid over it",
                Regular,
                quote(All, 9.81, 9.83, 1, None),
                Some(false),
            ),
            (
                "a trade does not overrule a normal bid",
                Regular,
                quote(All, 9.81, 9.83, 1, Some((9.5, 1))),
                Some(false),
            ),
            (
                "15 s old",
                Regular,
                quote(All, 9.8, 9.82, 15, None),
                Some(true),
            ),
            ("16 s old", Regular, quote(All, 9.8, 9.82, 16, None), None),
            (
                "16 s old before the open",
                Pre,
                quote(All, 9.8, 9.82, 16, None),
                Some(true),
            ),
            (
                "60 s old after hours",
                Post,
                quote(All, 9.8, 9.82, 60, None),
                Some(true),
            ),
            (
                "61 s old after hours",
                Post,
                quote(All, 9.8, 9.82, 61, None),
                None,
            ),
            (
                "a time ahead of the clock",
                Regular,
                quote(All, 9.8, 9.82, -6, None),
                None,
            ),
            (
                "wide, with no trade",
                Regular,
                quote(All, 9.7, 9.9, 1, None),
                None,
            ),
            (
                "wide, the trade over",
                Regular,
                quote(All, 9.7, 9.9, 1, Some((9.85, 1))),
                Some(false),
            ),
            (
                "wide, the trade under",
                Regular,
                quote(All, 9.7, 9.9, 1, Some((9.75, 1))),
                Some(true),
            ),
            (
                "wide, an old trade under",
                Regular,
                quote(All, 9.7, 9.9, 1, Some((9.75, 16))),
                None,
            ),
            (
                "wide, but the bid is over",
                Regular,
                quote(All, 9.85, 10.2, 1, None),
                Some(false),
            ),
            (
                "the same spread is normal after hours",
                Post,
                quote(All, 9.75, 9.9, 1, None),
                Some(true),
            ),
            (
                "over 2% after hours",
                Post,
                quote(All, 9.7, 9.95, 1, None),
                None,
            ),
            ("crossed", Regular, quote(All, 9.7, 9.6, 1, None), None),
            (
                "one exchange alone",
                Regular,
                quote(One, 9.8, 9.82, 1, None),
                None,
            ),
            (
                "one exchange, the trade under",
                Regular,
                quote(One, 9.8, 9.82, 1, Some((9.8, 1))),
                Some(true),
            ),
            (
                "one exchange, the trade over",
                Regular,
                quote(One, 9.8, 9.82, 1, Some((9.9, 1))),
                Some(false),
            ),
            (
                "an old bid, a trade under",
                Regular,
                quote(All, 12.0, 12.01, 99, Some((9.7, 1))),
                Some(true),
            ),
            (
                "an old bid under, a trade over",
                Regular,
                quote(All, 9.0, 9.01, 99, Some((9.9, 1))),
                Some(false),
            ),
            (
                "nothing fresh",
                Regular,
                quote(All, 9.0, 9.01, 99, Some((9.0, 99))),
                None,
            ),
            (
                "the night feed's bid",
                Night,
                quote(Feed::Night, 9.8, 9.82, 59, None),
                Some(true),
            ),
            (
                "the night feed's old bid",
                Night,
                quote(Feed::Night, 9.8, 9.82, 61, None),
                None,
            ),
            (
                "the night feed's trade never counts",
                Night,
                quote(Feed::Night, 9.8, 9.82, 61, Some((9.0, 1))),
                None,
            ),
            (
                "nor beside a wide bid",
                Night,
                quote(Feed::Night, 9.6, 9.9, 1, Some((9.0, 1))),
                None,
            ),
            (
                "the market is closed",
                Closed,
                quote(All, 9.0, 9.01, 1, Some((9.0, 1))),
                None,
            ),
        ] {
            assert_eq!(says(phase, &q), want, "{why}");
        }
        let none = Quote {
            quote_ms: None,
            ..quote(All, 9.0, 9.01, 1, None)
        };
        assert_eq!(read(Regular, &none, NOW), None, "a quote with no time");
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                read(Regular, &quote(All, bad, 9.0, 1, None), NOW),
                None,
                "{bad}"
            );
        }
        let no_ask = Quote {
            ask: None,
            ..quote(All, 9.7, 0.0, 1, None)
        };
        assert_eq!(says(Regular, &no_ask), None, "a bid with no ask");
    }

    #[test]
    fn an_old_price_under_the_stop_is_told_apart() {
        let old = quote(Feed::All, 9.7, 9.72, 300, None);
        assert!(read(Phase::Regular, &old, NOW).is_none() && old_under(&old, "9.80"));
        assert!(!old_under(
            &quote(Feed::All, 9.9, 9.92, 300, Some((9.9, 300))),
            "9.80"
        ));
        assert!(!old_under(
            &quote(Feed::Night, 9.9, 9.92, 300, Some((9.0, 300))),
            "9.80"
        ));
    }

    fn good(p: f64) -> Option<Reading> {
        read(Phase::Regular, &quote(Feed::All, p, p + 0.01, 1, None), NOW)
    }

    /// Looks of (seconds, price, stop) in one session: the seconds the stop was hit at.
    fn hits(phase: Phase, looks: &[(i64, Option<f64>, &str)]) -> Vec<i64> {
        let mut seen = Looks::default();
        looks
            .iter()
            .filter(|(s, p, stop)| {
                let r = p.and_then(good);
                seen.look(phase, NOW + s * 1000, r.as_ref(), Some(stop), None)
                    .stop_hit
            })
            .map(|l| l.0)
            .collect()
    }

    #[test]
    fn a_stop_needs_two_readings_in_a_row_far_enough_apart() {
        let (lo, hi) = (Some(9.7), Some(9.9));
        let s = "9.80";
        assert_eq!(hits(Phase::Regular, &[(0, lo, s)]), vec![] as Vec<i64>);
        assert_eq!(hits(Phase::Regular, &[(0, lo, s), (3, lo, s)]), vec![3]);
        assert_eq!(
            hits(
                Phase::Regular,
                &[(0, lo, s), (1, lo, s), (2, lo, s), (3, lo, s)]
            ),
            vec![3]
        );
        assert_eq!(
            hits(
                Phase::Post,
                &[(0, lo, s), (3, lo, s), (9, lo, s), (10, lo, s)]
            ),
            vec![10]
        );
        assert_eq!(
            hits(
                Phase::Regular,
                &[(0, lo, s), (3, hi, s), (6, lo, s), (9, lo, s)]
            ),
            vec![9]
        );
        assert_eq!(
            hits(
                Phase::Regular,
                &[(0, lo, s), (3, None, s), (6, lo, s), (9, lo, s)]
            ),
            vec![9],
            "a failed look"
        );
        assert_eq!(
            hits(Phase::Regular, &[(0, lo, s), (61, lo, s), (64, lo, s)]),
            vec![64],
            "a look missed for a minute"
        );
        assert_eq!(
            hits(
                Phase::Regular,
                &[
                    (0, lo, s),
                    (3, lo, "9.60"),
                    (6, Some(9.5), "9.60"),
                    (9, Some(9.5), "9.60")
                ]
            ),
            vec![9],
            "moved down between the two"
        );
        assert_eq!(
            hits(
                Phase::Regular,
                &[(0, Some(9.7), s), (3, Some(9.55), "9.60")]
            ),
            vec![] as Vec<i64>,
            "the first is over where the stop is now"
        );
        let mut seen = Looks::default();
        let r = good(9.7);
        for (phase, at, hit) in [
            (Phase::Pre, 0, false),
            (Phase::Regular, 12, false),
            (Phase::Regular, 15, true),
        ] {
            let l = seen.look(phase, NOW + at * 1000, r.as_ref(), Some(s), None);
            assert_eq!(l.stop_hit, hit, "a change of session starts again");
        }
    }

    #[test]
    fn one_trade_never_sets_a_stop_off_however_often_it_is_seen() {
        // (seconds, bid, ask, the trade and when): each made at the look, but for the trade.
        type Seen = (i64, Option<(f64, f64)>, Option<(f64, i64)>);
        let run = |feed: Feed, looks: &[Seen]| -> Vec<(i64, &'static str)> {
            let mut seen = Looks::default();
            let mut out = vec![];
            for (at, b, trade) in looks {
                let now = NOW + at * 1000;
                let q = Quote {
                    feed,
                    bid: b.map(|b| b.0),
                    ask: b.map(|b| b.1),
                    quote_ms: b.map(|_| now),
                    trade: trade.map(|t| t.0),
                    trade_ms: trade.map(|t| NOW + t.1 * 1000),
                };
                let r = read(Phase::Regular, &q, now);
                let l = seen.look(Phase::Regular, now, r.as_ref(), Some("9.80"), None);
                match (l.stop_hit, l.one_trade) {
                    (true, false) => out.push((*at, "hit")),
                    (false, true) => out.push((*at, "one trade")),
                    (false, false) => {}
                    both => panic!("{both:?}"),
                }
            }
            out
        };
        let (all, one) = (Feed::All, Feed::One);
        let bad = Some((9.7, 0));
        assert_eq!(
            run(all, &[(0, None, bad), (3, None, bad), (6, None, bad)]),
            vec![(3, "one trade"), (6, "one trade")],
            "no bid"
        );
        let stub = Some((9.0, 12.0));
        assert_eq!(
            run(all, &[(0, stub, bad), (3, stub, bad)]),
            vec![(3, "one trade")],
            "beside a bid far from the market"
        );
        assert_eq!(
            run(
                one,
                &[(0, Some((9.7, 9.71)), bad), (3, Some((9.7, 9.71)), bad)]
            ),
            vec![(3, "one trade")],
            "beside one exchange's bid"
        );
        assert_eq!(
            run(all, &[(0, stub, bad), (3, stub, Some((9.75, 2)))]),
            vec![(3, "hit")],
            "a second trade"
        );
        assert_eq!(
            run(all, &[(0, None, bad), (3, Some((9.7, 9.71)), bad)]),
            vec![(3, "hit")],
            "a bid that can be trusted"
        );
        assert_eq!(
            run(
                all,
                &[(0, stub, bad), (18, stub, bad), (30, stub, Some((9.7, 29)))]
            ),
            vec![(30, "hit")],
            "the first trade grew old while the bid stayed under"
        );
        assert_eq!(
            run(
                all,
                &[
                    (0, stub, bad),
                    (3, stub, Some((9.9, 2))),
                    (6, stub, Some((9.7, 5))),
                    (9, stub, Some((9.7, 5)))
                ]
            ),
            vec![(9, "one trade")],
            "a trade over it starts again"
        );
    }

    /// (seconds, source, price, the trade's time in ms): a lone trade as each look has it.
    type Told = (i64, &'static str, f64, i64);

    fn told(l: &Told) -> Option<Reading> {
        let q = Quote {
            bid: None,
            ask: None,
            quote_ms: None,
            trade: Some(l.2),
            trade_ms: Some(NOW + l.3),
            ..quote(Feed::All, 0.0, 0.0, 0, None)
        };
        let r = read(Phase::Regular, &q, NOW + l.0 * 1000)?;
        Some(r.by(l.1))
    }

    #[test]
    fn one_trade_told_by_two_sources_is_one_trade() {
        let hit = |looks: &[Told]| {
            let mut seen = Looks::default();
            let at = looks.iter().filter(|l| {
                let now = NOW + l.0 * 1000;
                let r = told(l);
                let l = seen.look(Phase::Regular, now, r.as_ref(), Some("9.80"), None);
                assert!(!(l.stop_hit && l.one_trade));
                l.stop_hit
            });
            at.map(|l| l.0).collect::<Vec<_>>()
        };
        let none: Vec<i64> = vec![];
        // To and fro, each with a time of its own.
        let (a, b) = (("A", 9.7, 0), ("B", 9.7, 7));
        let seen = |s: i64, x: (&'static str, f64, i64)| (s, x.0, x.1, x.2);
        assert_eq!(
            hit(&[seen(0, a), seen(3, b), seen(6, a), seen(9, b)]),
            none,
            "to and fro"
        );
        assert_eq!(hit(&[seen(0, b), seen(3, a)]), none, "an earlier time");
        assert_eq!(hit(&[seen(0, a), (3, "B", 9.7, 2_000)]), none, "near");
        assert_eq!(hit(&[seen(0, a), (3, "B", 9.7001, 7)]), none, "rounded");
        // Another trade: clearly later, at another price, or a new one of the same source.
        assert_eq!(hit(&[seen(0, a), (3, "B", 9.7, 2_001)]), vec![3]);
        assert_eq!(hit(&[seen(0, a), (3, "B", 9.69, 7)]), vec![3]);
        assert_eq!(hit(&[seen(0, a), (3, "A", 9.7, 7)]), vec![3]);

        let high = |looks: &[Told]| {
            let looks: Vec<_> = looks.iter().map(|l| (l.0, told(l))).collect();
            highs(&looks)
        };
        let up = |s: i64, src: &'static str, t: i64| (s, src, 15.0, t);
        assert_eq!(
            high(&[up(0, "A", 0), up(3, "B", 7), up(6, "A", 0), up(9, "B", 7)]),
            vec![] as Vec<String>,
            "a stop is not lifted by one trade either"
        );
        assert_eq!(high(&[up(0, "A", 0), up(3, "B", 2_500)]), vec!["15.00"]);
    }

    #[test]
    fn an_offer_under_the_stop_needs_no_trade() {
        let hit = |feed, bid, ask| {
            let mut seen = Looks::default();
            let mut last = Look::default();
            for at in [0, 3] {
                let r = read(Phase::Regular, &quote(feed, bid, ask, 0, None), NOW);
                last = seen.look(
                    Phase::Regular,
                    NOW + at * 1000,
                    r.as_ref(),
                    Some("9.80"),
                    None,
                );
            }
            (last.checked, last.stop_hit)
        };
        assert_eq!(hit(Feed::All, 9.4, 9.8), (true, true));
        assert_eq!(hit(Feed::All, 9.4, 9.81), (false, false), "offered over it");
        assert_eq!(hit(Feed::One, 9.4, 9.8), (false, false), "one exchange");
        assert_eq!(hit(Feed::All, 9.4, 9.3), (false, false), "crossed");
        assert_eq!(hit(Feed::All, 5.0, 9.8), (false, false), "a bid far away");
    }

    #[test]
    fn a_bid_at_the_stop_to_the_cent_is_a_hit() {
        for c in 101..3_000i64 {
            let p = c as f64 / 100.0;
            let r = good(p).unwrap();
            let stop = format!("{}.{:02}", c / 100, c % 100);
            assert_eq!(
                would_sell(ExitSide::Stop, &stop, Some(&r)),
                Some(true),
                "{stop}"
            );
            assert!(target_hit(&r, &stop), "{stop}");
        }
    }

    /// Looks of (seconds, reading) with a high of 10: the highs reported.
    fn highs(looks: &[(i64, Option<Reading>)]) -> Vec<String> {
        let mut seen = Looks::default();
        let mut high = "10.00".to_string();
        let mut out = vec![];
        for (s, r) in looks {
            let l = seen.look(
                Phase::Regular,
                NOW + s * 1000,
                r.as_ref(),
                Some("9.00"),
                Some(&high),
            );
            if let Some(h) = l.high {
                high = h.clone();
                out.push(h);
            }
        }
        out
    }

    #[test]
    fn a_trail_rises_to_the_lower_of_two_readings_and_never_on_one_print() {
        let g = good;
        assert_eq!(highs(&[(0, g(10.5)), (3, g(10.4))]), vec!["10.40"]);
        assert_eq!(
            highs(&[(0, g(10.0)), (3, g(15.0)), (6, g(10.0)), (9, g(10.0))]),
            vec![] as Vec<String>,
            "one bad print"
        );
        assert_eq!(
            highs(&[(0, g(10.5)), (3, g(10.6)), (6, g(10.7)), (9, g(10.2))]),
            vec!["10.50", "10.60"]
        );
        assert_eq!(
            highs(&[(0, g(10.5)), (3, None), (6, g(10.5))]),
            vec![] as Vec<String>,
            "a failed look"
        );
        assert_eq!(
            highs(&[(0, g(10.5)), (1, g(10.2)), (3, g(10.5))]),
            vec!["10.20"],
            "every one between counts"
        );
        let trade = |p: f64, ago: i64| {
            read(
                Phase::Regular,
                &quote(Feed::All, 1.0, 1.01, 99, Some((p, ago))),
                NOW,
            )
        };
        assert_eq!(
            highs(&[
                (0, trade(15.0, 5)),
                (3, trade(15.0, 5)),
                (6, trade(15.0, 5))
            ]),
            vec![] as Vec<String>,
            "one trade seen three times"
        );
        assert_eq!(
            highs(&[(0, trade(10.6, 5)), (3, trade(10.5, 2))]),
            vec!["10.50"]
        );
        let wide = read(Phase::Regular, &quote(Feed::All, 10.5, 12.0, 1, None), NOW);
        assert_eq!(
            highs(&[(0, wide.clone()), (3, wide)]),
            vec![] as Vec<String>,
            "a bid not to be trusted alone"
        );
    }

    #[test]
    fn a_target_takes_one_reading_of_the_bid() {
        assert!(target_hit(&good(10.4).unwrap(), "10.40"));
        assert!(!target_hit(&good(10.39).unwrap(), "10.40"));
        let trade = read(
            Phase::Regular,
            &quote(Feed::All, 1.0, 1.01, 99, Some((11.0, 1))),
            NOW,
        )
        .unwrap();
        assert!(!target_hit(&trade, "10.40"), "a trade is not a bid");
    }

    #[test]
    fn a_move_that_would_sell_at_once_is_known_before_it_is_kept() {
        let r = good(9.55);
        let ask = |side, to, r: &Option<Reading>| would_sell(side, to, r.as_ref());
        assert_eq!(ask(ExitSide::Stop, "9.60", &r), Some(true));
        assert_eq!(ask(ExitSide::Stop, "9.54", &r), Some(false));
        assert_eq!(ask(ExitSide::Target, "9.55", &r), Some(true));
        assert_eq!(ask(ExitSide::Target, "9.56", &r), Some(false));
        assert_eq!(ask(ExitSide::Stop, "9.60", &None), None);
    }

    #[test]
    fn a_sale_is_never_more_than_is_covered_or_free() {
        for (covered, held, other, unknown, want) in [
            ("100", "150", "0", "0", "100"),
            ("100", "80", "0", "0", "80"),
            ("100", "100", "30", "0", "70"),
            ("100", "100", "30", "50", "20"),
            ("100", "100", "60", "50", "0"),
            ("0.5", "0.5", "0", "0", "0.5"),
            ("100", "-100", "0", "0", "0"),
            ("100", "junk", "0", "0", "0"),
        ] {
            assert_eq!(
                size(covered, held, other, unknown),
                want,
                "{covered} {held} {other} {unknown}"
            );
        }
    }

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    /// session, limit and size of a sale of the plan at 9.80 with the bid given.
    fn sent(
        now: DateTime<Utc>,
        side: ExitSide,
        p: &ExitPlan,
        bid: Option<f64>,
        qty: &str,
    ) -> Result<(&'static str, String, String), Wait> {
        let x = prices(p, Some("10.00"), None).unwrap();
        let r = bid.and_then(good);
        sale(now, side, p, &x, r.as_ref(), qty)
            .map(|o| (o.session.word(), o.limit.unwrap_or("market".into()), o.qty))
    }

    fn goes(
        session: &'static str,
        limit: &str,
        qty: &str,
    ) -> Result<(&'static str, String, String), Wait> {
        Ok((session, limit.into(), qty.into()))
    }

    #[test]
    fn what_a_sale_is_sent_as_in_each_session() {
        let p = plan(leg("pct", "2"), leg("pct", "4"));
        let low = lowest(p.clone(), "9.50");
        let (noon, pre, post, night) = (
            ny_time(day(23), 12, 0),
            ny_time(day(23), 8, 0),
            ny_time(day(23), 17, 0),
            ny_time(day(23), 2, 0),
        );
        let stop = ExitSide::Stop;
        assert_eq!(
            sent(noon, stop, &p, None, "100.5"),
            goes("regular", "market", "100.5")
        );
        assert_eq!(
            sent(noon, stop, &p, Some(5.0), "1"),
            goes("regular", "market", "1"),
            "no floor in regular hours"
        );
        assert_eq!(
            sent(noon, stop, &low, None, "100.5"),
            goes("regular", "9.50", "100")
        );
        for (at, w) in [(pre, "extended"), (post, "extended"), (night, "overnight")] {
            assert_eq!(
                sent(at, stop, &p, Some(9.75), "100.5"),
                goes(w, "9.65", "100")
            );
            assert_eq!(
                sent(at, stop, &p, Some(8.85), "100"),
                goes(w, "8.82", "100"),
                "never under the floor"
            );
            assert_eq!(
                sent(at, stop, &p, Some(8.82), "100"),
                goes(w, "8.82", "100")
            );
            assert_eq!(sent(at, stop, &p, Some(8.81), "100"), Err(Wait::UnderFloor));
            assert_eq!(sent(at, stop, &p, None, "100"), Err(Wait::NoPrice));
            assert_eq!(sent(at, stop, &p, Some(9.75), "0.5"), Err(Wait::PartShare));
            assert_eq!(sent(at, stop, &low, None, "100"), goes(w, "9.50", "100"));
            assert_eq!(
                sent(at, ExitSide::Target, &p, None, "100"),
                goes(w, "10.40", "100")
            );
        }
        assert_eq!(
            sent(noon, ExitSide::Target, &p, None, "100"),
            goes("regular", "10.40", "100")
        );
        assert_eq!(
            sent(noon, ExitSide::Target, &p, None, "0.5"),
            Err(Wait::PartShare)
        );
        assert_eq!(
            sent(
                noon,
                ExitSide::Target,
                &plan(leg("pct", "2"), None),
                None,
                "1"
            ),
            Err(Wait::Nothing)
        );
        assert_eq!(sent(noon, stop, &p, None, "0"), Err(Wait::Nothing));
        assert_eq!(
            sent(ny_time(day(26), 12, 0), stop, &p, Some(9.7), "1"),
            Err(Wait::Closed),
            "a Saturday"
        );
        // The owner's own Sell now has no floor, and may be of a row with only a target.
        let only = plan(None, leg("pct", "4"));
        assert_eq!(
            sent(noon, stop, &only, None, "1.5"),
            goes("regular", "market", "1.5")
        );
        assert_eq!(
            sent(post, stop, &only, Some(9.75), "1.5"),
            goes("extended", "9.65", "1")
        );
        let x = ExitPrices {
            floor: None,
            ..prices(&p, Some("10.00"), None).unwrap()
        };
        let o = sale(post, stop, &p, &x, good(5.0).as_ref(), "1").unwrap();
        assert_eq!(o.limit.as_deref(), Some("4.95"));
        // A penny stock's limit never rounds away to nothing.
        let x = ExitPrices::default();
        let r = read(Phase::Post, &quote(Feed::All, 0.0001, 0.0001, 1, None), NOW).unwrap();
        assert_eq!(
            sale(post, stop, &p, &x, Some(&r), "1")
                .unwrap()
                .limit
                .as_deref(),
            Some("0.0001")
        );
    }

    #[test]
    fn the_last_30_seconds_before_the_close_go_as_an_after_hours_limit() {
        let p = plan(leg("pct", "2"), leg("pct", "4"));
        for (d, h) in [(23, 16), (24, 13)] {
            let close = ny_time(day(d), h, 0);
            let at = |ms: i64| {
                sent(
                    close - Duration::milliseconds(ms),
                    ExitSide::Stop,
                    &p,
                    Some(9.75),
                    "100.5",
                )
            };
            assert_eq!(at(30_001), goes("regular", "market", "100.5"), "{d}");
            assert_eq!(at(30_000), goes("extended", "9.65", "100"), "{d}");
            assert_eq!(at(1), goes("extended", "9.65", "100"), "{d}");
            assert_eq!(at(0), goes("extended", "9.65", "100"), "{d}");
            let target = sent(
                close - Duration::seconds(5),
                ExitSide::Target,
                &p,
                None,
                "100",
            );
            assert_eq!(target, goes("extended", "10.40", "100"));
        }
        let end = ny_time(day(24), 17, 0);
        assert_eq!(
            sent(end, ExitSide::Stop, &p, Some(9.75), "1"),
            Err(Wait::Closed),
            "an early day ends at 5 pm"
        );
    }

    #[test]
    fn the_live_switch_is_on_only_under_its_own_signature() {
        use crate::seal::{key, row_signed, sign_row};
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        key(dir.path()).unwrap();
        let (by, at) = ("me", "2026-12-23T15:00:00.000Z");
        let text = |on: bool| live_switch_text("alpaca_exit_live", on, by, at);
        assert_eq!(text(true), format!("alpaca_exit_live|true|{by}|{at}"));
        let genuine = |on: bool, sig: &str| row_signed(dir.path(), &text(on), sig);
        let sig = sign_row(dir.path(), &text(true)).unwrap();
        assert!(genuine(true, &sig));
        assert!(!genuine(false, &sig), "another state");
        assert!(!genuine(true, ""), "unsigned");
        let other = sign_row(dir.path(), &format!("another_switch|true|{by}|{at}")).unwrap();
        assert!(!genuine(true, &other), "copied from another switch");
    }
}
