//! Each stock's halt lines, the prices at which trading pauses: the official bands off Alpaca's full
//! feed, else lines worked out from the trades heard, which say so.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use alerts::Messenger;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use engine::luld::{self, Bands, Micros, Reference, Tier};
use engine::{OrderPort, calendar};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Answer, ApiError, App, Inner, vendors};
use crate::scanner::engine::Sym;
use crate::scanner::feed::DayVolumes;
use crate::scanner::{pillars::split_adjusted_metrics, sources::SCHWAB, wide::Ledger};
use crate::schwab_stream::SchwabEvent;

const SYMBOLS_MAX: usize = 60;
/// Both official feeds say each band again every 30 seconds: one not said for this long is not current.
const QUIET: Duration = Duration::seconds(100);
/// A feed is still listened to when it was a moment ago.
const HEARD: i64 = 10;
/// Trades are read back once for a stock not listened to for long enough, and not again for this long.
const FILL_EVERY: Duration = Duration::minutes(5);
/// How long the stream may leave a request for bands unanswered, and how much later a refusal of it can come.
const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const LATE_ANSWER: std::time::Duration = std::time::Duration::from_secs(60);
/// A stock last asked about this long ago is not looked up any more.
const LOOK_UP: Duration = Duration::minutes(1);

const ONLY_STOCKS: &str = "Only US stocks have halt lines.";
const WATCHING: &str = "Watching its trades";
const WARRANT: &str = "Warrants and rights have no halt lines.";
const COUNTER: &str = "Over-the-counter stocks have no halt lines.";
const FUND: &str = "A fund: only the full feed tells its halt lines.";
const NO_CLOSE: &str = "Yesterday's close is not known yet.";

/// Where trades are heard, the fullest feed first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    Sip,
    Schwab,
    Iex,
}

impl Source {
    fn alpaca(feed: &str) -> Self {
        if feed == "sip" { Self::Sip } else { Self::Iex }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Said {
    Bands(Bands),
    Halted,
    Gone,
    Nothing,
}

/// What a band message says. Its letter means one thing on tape C (Nasdaq's feed) and another on A
/// and B; there a zero price takes the band away, and C to J only tell of the quote reaching it.
fn said(up: f64, down: f64, letter: &str, tape: &str) -> Said {
    let bands = luld::micros(up)
        .map(|up| Bands {
            up,
            down: luld::micros(down),
        })
        .filter(|b| b.down.is_none_or(|d| d < b.up))
        .map_or(Said::Gone, Said::Bands);
    match (tape, letter) {
        ("C", "A" | "B" | "C" | "E") => bands,
        ("C", "D") => Said::Halted,
        ("C", "F" | "G" | "H") => Said::Gone,
        ("A" | "B", "A" | "B") => bands,
        _ => Said::Nothing,
    }
}

/// The last official word on one stock.
#[derive(Debug, Clone, Copy, Default)]
struct Official {
    band: Option<(DateTime<Utc>, Bands)>,
    /// The bands were taken away, by a halt where it is true.
    off: Option<(DateTime<Utc>, bool)>,
    /// Still on the connection it came by.
    live: bool,
}

impl Official {
    /// A band of another day, of the night or of a feed fallen silent is never current.
    fn current(&self, now: DateTime<Utc>) -> Option<(DateTime<Utc>, Bands)> {
        self.band
            .filter(|(at, _)| self.live && self.off.is_none() && fresh(*at, now))
    }

    fn halted_at(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.off
            .filter(|(at, halt)| self.live && *halt && *at >= open_at(now) && *at <= now)
            .map(|(at, _)| at)
    }

    fn gone(&self, now: DateTime<Utc>) -> bool {
        self.live && self.off.is_some_and(|(at, _)| fresh(at, now))
    }
}

fn open_at(now: DateTime<Utc>) -> DateTime<Utc> {
    calendar::ny_time(calendar::ny(now).0, 9, 30)
}

fn fresh(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    at >= open_at(now) && at <= now + Duration::seconds(5) && now - at <= QUIET
}

/// Yesterday's close as Alpaca's quotes give it.
#[derive(Debug, Clone, Copy)]
struct Close {
    day: NaiveDate,
    price: Micros,
    /// Off every exchange: the small feed's own last trade can lie on the other side of a step.
    full: bool,
}

#[derive(Default)]
struct Held {
    official: HashMap<String, Official>,
    /// A stock's reference price by each feed, in the order of `Source`. Feeds are never averaged together.
    trades: HashMap<String, [Option<Reference>; 3]>,
    closes: HashMap<String, Close>,
    tiers: HashMap<String, Tier>,
    /// Stocks asked about whose close, kind, tier or splits are not settled, for the scanner to look up.
    look_up: HashMap<String, DateTime<Utc>>,
    filled: HashMap<String, DateTime<Utc>>,
    reads: Ledger,
    made_up: Option<MadeUp>,
}

/// The practice app's lines: a stock's line, or why it has none.
pub type MadeUp = Arc<dyn Fn(&str, DateTime<Utc>) -> Result<Value, String> + Send + Sync>;

/// What the program heard that halt lines are made of.
#[derive(Default)]
pub(crate) struct Lines(Mutex<Held>);

/// A stock's halt as Nasdaq's list has it.
#[derive(Debug, Clone, Copy, Default)]
struct Listed {
    on: bool,
    /// The list is new and whole. An old one goes on saying what it said last.
    sure: bool,
    halted_at: Option<DateTime<Utc>>,
    resume_at: Option<DateTime<Utc>>,
}

impl Listed {
    fn read((h, about): (Option<Value>, Value)) -> Self {
        let Some(h) = h else { return Self::default() };
        let at = |k: &str| h[k].as_str().and_then(time);
        Self {
            on: h["state"] != "resumed",
            sure: about["read"] == true,
            halted_at: at("halted_at"),
            resume_at: at("resume_at"),
        }
    }
}

fn time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|t| t.to_utc())
}

/// What sets how far a stock's lines lie.
#[derive(Debug, Clone, Copy)]
struct Known {
    close: Micros,
    tier: Option<Tier>,
    /// The company's filings were read and tell of no new split, which yesterday's close may not show.
    split_checked: bool,
}

impl Known {
    /// A price so far from yesterday's close, near a step or past it, that a split may have moved it.
    /// On such a day the bands go by the close as the split leaves it.
    fn may_have_split(&self, price: Micros) -> bool {
        let low = luld::STEPS[1];
        let joined = self.close <= low && price >= 3 * self.close;
        let split = self.close > low && price <= 2 * low && price * 100 <= self.close * 55;
        !self.split_checked && (joined || split)
    }
}

/// Or why its lines cannot be worked out.
type Facts = Result<Known, String>;

fn line(b: Bands, src: &str, at: DateTime<Utc>, pct: Option<f64>, halted: bool) -> Value {
    let pct = pct.map(|p| {
        if p.fract() == 0.0 {
            json!(p as i64)
        } else {
            json!(p)
        }
    });
    json!({
        "up": luld::text(b.up),
        "down": b.down.map(luld::text),
        "src": src,
        "at": at.to_rfc3339_opts(SecondsFormat::Secs, true),
        "pct": pct,
        "halted": halted,
    })
}

fn official_line((at, b): (DateTime<Utc>, Bands), halted: bool) -> Value {
    line(b, "official", at, b.percent().map(|p| p as f64), halted)
}

/// `last` is the newest trade, where the stock is trading now: none can lie past a true line.
fn worked_line(
    price: Micros,
    last: Option<Micros>,
    facts: &Facts,
    at: DateTime<Utc>,
    halted: bool,
) -> Result<Value, String> {
    let k = facts.clone()?;
    if k.may_have_split(price) {
        return Err("Moved so much that it may have split: yesterday's close is not sure.".into());
    }
    let w = luld::width(k.close, k.tier, luld::late(at))
        .ok_or("Not known if its lines are 5% or 10% away.")?;
    let b = w.bands(price);
    let slack = price / 100;
    if last.is_some_and(|l| l > b.up + slack || b.down.is_some_and(|d| l < d - slack)) {
        return Err("It trades past the line worked out for it, so that line is not right.".into());
    }
    Ok(line(b, "worked out", at, Some(w.percent(price)), halted))
}

impl Lines {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A band message off the stream.
    pub(crate) fn band(&self, m: &Value) {
        let word = |k: &str| m[k].as_str().unwrap_or("").trim();
        let price = |k: &str| m[k].as_f64().unwrap_or(0.0);
        let Some(at) = time(word("t")) else { return };
        let said = said(price("u"), price("d"), word("i"), word("z"));
        if said == Said::Nothing {
            return;
        }
        let sym = word("S").to_ascii_uppercase();
        let mut h = self.held();
        let o = h.official.entry(sym.clone()).or_default();
        o.live = true;
        match said {
            Said::Bands(b) => {
                (o.band, o.off) = (Some((at, b)), None);
                if !calendar::is_open(at) {
                    return;
                }
                if let Some(mid) = b.middle() {
                    for r in h.trades.get_mut(&sym).into_iter().flatten().flatten() {
                        r.official(at.timestamp(), mid);
                    }
                }
            }
            Said::Halted => o.off = Some((at, true)),
            Said::Gone => o.off = Some((at, false)),
            Said::Nothing => {}
        }
    }

    /// The connection ended, or these stocks were let go: their last bands are kept, and not current.
    pub(crate) fn lost(&self, only: Option<&[String]>) {
        for (s, o) in &mut self.held().official {
            if only.is_none_or(|l| l.contains(s)) {
                o.live = false;
            }
        }
    }

    pub(crate) fn trade(&self, src: Source, sym: &str, at: i64, price: f64) {
        if let Some(p) = luld::micros(price)
            && let Some(feeds) = self.held().trades.get_mut(sym)
            && let Some(r) = &mut feeds[src as usize]
            // Schwab says its last trade again when only the day's volume moved.
            && !(src == Source::Schwab && r.last() == Some((at, p)))
        {
            r.trade(at, p);
        }
    }

    pub(crate) fn alpaca_trade(&self, feed: &str, sym: &str, at: i64, price: f64, m: &Value) {
        let conditions = m["c"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        if luld::counts(conditions, m["z"].as_str().unwrap_or("")) {
            self.trade(Source::alpaca(feed), sym, at, price);
        }
    }

    /// Schwab does not mark an odd lot or a trade that cannot set the last price; the size tells the first.
    fn schwab_tick(&self, sym: &str, t: &Value) {
        let (Some(price), Some(at)) = (t["price"].as_f64(), t["time_ms"].as_i64()) else {
            return;
        };
        let size = t["size"].as_f64().unwrap_or(0.0);
        let odd = size > 0.0 && luld::micros(price).is_some_and(|p| size < luld::round_lot(p));
        if !odd {
            self.trade(Source::Schwab, sym, at.div_euclid(1000), price);
        }
    }

    /// The stocks each feed carries at this second. Nothing is kept past the close.
    fn heard(&self, now: DateTime<Utc>, carried: [(Source, BTreeSet<String>); 2]) {
        let mut h = self.held();
        let (day, t) = calendar::ny(now);
        if !calendar::is_trading_day(day) || t >= calendar::close_time(day) {
            h.trades = HashMap::new();
            h.official = HashMap::new();
            return;
        }
        let (open, now) = (open_at(now).timestamp(), now.timestamp());
        for (src, syms) in carried {
            for sym in syms {
                h.trades.entry(sym).or_default()[src as usize]
                    .get_or_insert_with(|| Reference::new(open, now))
                    .heard(open, now);
            }
        }
        h.trades
            .retain(|_, f| f.iter().flatten().any(|r| now - r.heard_to() < 600));
    }

    /// Yesterday's close off a quotes answer: the last whole day's bar, which is the newest one for a
    /// stock that has not traded today.
    pub(crate) fn closes(&self, raw: &Value, feed: &str, now: DateTime<Utc>) {
        let today = calendar::ny(now).0;
        let day = |b: &Value| b["t"].as_str().and_then(time).map(|t| calendar::ny(t).0);
        let mut h = self.held();
        h.closes.retain(|_, c| c.day == today);
        for (sym, r) in raw.as_object().into_iter().flatten() {
            let bar = match day(&r["dailyBar"]) {
                Some(d) if d == today => &r["prevDailyBar"],
                Some(_) => &r["dailyBar"],
                None => continue,
            };
            if let Some(price) = bar["c"].as_f64().and_then(luld::micros) {
                let full = feed == "sip";
                h.closes.insert(
                    sym.clone(),
                    Close {
                        day: today,
                        price,
                        full,
                    },
                );
            }
        }
    }

    /// Whether this stock's trades may be read back now.
    fn fill_due(&self, sym: &str, now: DateTime<Utc>) -> bool {
        let mut h = self.held();
        h.filled.retain(|_, t| now - *t < FILL_EVERY);
        let due = !h.filled.contains_key(sym) && h.reads.take(now).is_ok();
        if due {
            h.filled.insert(sym.to_string(), now);
        }
        due
    }

    /// Trades read back. The small feed's tell enough only where each minute since the open had one.
    fn fill(&self, sym: &str, read: &Value, from: DateTime<Utc>) {
        let trades: Vec<(i64, Micros)> = read["ticks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let p = t["price"].as_f64().and_then(luld::micros)?;
                let whole = t["volume"]
                    .as_f64()
                    .is_some_and(|v| v >= luld::round_lot(p));
                whole.then_some((t["time_ms"].as_i64()?.div_euclid(1000), p))
            })
            .collect();
        let Some(first) = trades.first().map(|t| t.0) else {
            return;
        };
        let (start, open) = (from.timestamp(), open_at(from).timestamp());
        let minute = |m: i64| start + 60 * m..start + 60 * (m + 1);
        let steady = (0..5)
            .map(minute)
            .filter(|m| m.start >= open)
            .all(|m| trades.iter().any(|t| m.contains(&t.0)));
        if read["feed"] != "sip" && !steady {
            return;
        }
        // A read cut at its most rows does not reach back all the way.
        let cut =
            read["ticks"].as_array().map_or(0, Vec::len) >= super::alpaca_market::TRADES_RECENT_MAX;
        let from = if cut { first } else { start };
        for r in self
            .held()
            .trades
            .get_mut(sym)
            .into_iter()
            .flatten()
            .flatten()
        {
            r.fill(from, trades.iter().copied());
        }
    }

    /// The stocks someone looks at and more must be known of.
    pub(crate) fn to_look_up(&self, now: DateTime<Utc>) -> Vec<String> {
        let mut h = self.held();
        h.look_up.retain(|_, t| now - *t < LOOK_UP);
        h.look_up.keys().cloned().collect()
    }

    fn answer(
        &self,
        sym: &str,
        now: DateTime<Utc>,
        listed: Listed,
        facts: Facts,
    ) -> Result<Value, String> {
        let mut h = self.held();
        let secs = now.timestamp();
        let official = h.official.get(sym).copied().unwrap_or_default();
        let current = official.current(now);
        // Only above $3 is the percent the tier's own: 15 cents of a cheaper stock can look like 5%.
        // The last 25 minutes can make 10% of 5%.
        if let (Some((at, b)), Ok(k)) = (current, &facts)
            && k.close > luld::STEPS[1]
            && !luld::late(at)
        {
            match b.percent() {
                Some(5) => h.tiers.insert(sym.to_string(), Tier::One),
                Some(10) => h.tiers.insert(sym.to_string(), Tier::Two),
                _ => None,
            };
        }
        let tier = h.tiers.get(sym).copied();
        let facts = facts.map(|k| Known {
            tier: tier.or(k.tier),
            ..k
        });
        let settled = match &facts {
            Ok(k) => k.split_checked && (k.tier.is_some() || luld::step(k.close) < 2),
            Err(why) => [WARRANT, COUNTER, FUND].contains(&why.as_str()),
        };
        if !settled {
            h.look_up.insert(sym.to_string(), now);
        }
        let mut unheard = Default::default();
        let feeds = h.trades.get_mut(sym).unwrap_or(&mut unheard);

        // The list is read once a minute: trades since the time it gives, or a new band, tell sooner.
        // Of an old list, trades from well after the halt say that it ended.
        let given = listed.resume_at.is_some();
        let again = listed.resume_at.or(listed
            .halted_at
            .filter(|_| !listed.sure)
            .map(|t| t + Duration::minutes(1)));
        let resumed = again.filter(|t| *t <= now).filter(|t| {
            !listed.on
                || (given && current.is_some_and(|(at, _)| at >= *t))
                || feeds
                    .iter()
                    .flatten()
                    .any(|r| r.traded_since(t.timestamp()))
        });
        let halted_at = official
            .halted_at(now)
            .or((listed.on && resumed.is_none()).then(|| listed.halted_at.unwrap_or(now)));
        if let Some(at) = halted_at {
            let band = official.band.filter(|(t, _)| *t >= open_at(now));
            let worked = feeds[..Source::Iex as usize]
                .iter()
                .flatten()
                .filter(|r| r.heard_to() + 60 >= at.timestamp())
                .find_map(|r| r.at(at.timestamp()));
            return match (band, worked) {
                (Some(b), None) => Ok(official_line(b, true)),
                (Some(b), Some(_)) if at - b.0 <= QUIET => Ok(official_line(b, true)),
                (_, Some(p)) => worked_line(p, None, &facts, at, true),
                (None, None) => Err("Halted. No lines were seen before it.".into()),
            };
        }
        if let Some(t) = resumed {
            for r in feeds.iter_mut().flatten() {
                r.reopened(t.timestamp());
            }
        }
        if let Some(b) = current {
            return Ok(official_line(b, false));
        }
        if official.gone(now) {
            return Err("The feed has taken its halt lines away for now.".into());
        }
        facts.as_ref().map_err(Clone::clone)?;
        let live: Vec<(usize, &Reference)> = feeds
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((i, r.as_ref()?)))
            .filter(|(_, r)| secs - r.heard_to() <= HEARD)
            .collect();
        let enough = |i: usize, r: &Reference| {
            i != Source::Iex as usize || (r.now().is_some() && r.steady(secs))
        };
        if let Some((_, r)) = live.iter().find(|(i, r)| r.whole(secs) && enough(*i, r)) {
            return match r.now() {
                Some(p) => {
                    let at = DateTime::from_timestamp(r.heard_to(), 0).unwrap_or(now);
                    worked_line(p, r.last().map(|l| l.1), &facts, at, false)
                }
                None if secs - r.since() < 300 => Err("No trades since the open.".into()),
                None => Err("No trades in the last 5 minutes.".into()),
            };
        }
        let waits = live.iter().map(|(_, r)| r.wait(secs));
        match waits.filter(|s| *s > 0).min() {
            Some(s) => Err(format!("{WATCHING}: lines in {} min.", (s + 59) / 60)),
            None if live.is_empty() => Err("No live trades for it yet.".into()),
            None => Err("Too few trades on the small feed to work its lines out.".into()),
        }
    }
}

/// The bands' own requests on the stream. One goes out at a time, and only once every request for
/// prices is answered: so a refusal of the bands is known for what it is, and does not send all
/// prices to the smaller feed.
pub(crate) struct BandAsks {
    on: bool,
    have: BTreeSet<String>,
    sent: Option<Instant>,
    /// When the last request was given up on: a refusal can still come.
    given_up: Option<Instant>,
    prices_due: usize,
}

impl BandAsks {
    pub(crate) fn new(feed: &str) -> Self {
        Self {
            on: feed == "sip",
            have: BTreeSet::new(),
            sent: None,
            given_up: None,
            prices_due: 0,
        }
    }

    pub(crate) fn prices_sent(&mut self) {
        self.prices_due += 1;
    }

    /// Whether requests for prices must wait.
    pub(crate) fn waiting(&mut self) -> bool {
        if self.sent.is_some_and(|t| t.elapsed() > ANSWER_WAIT) {
            (self.sent, self.on) = (None, false);
            self.given_up = Some(Instant::now());
        }
        self.sent.is_some()
    }

    /// The next request, and the stocks it lets go.
    pub(crate) fn next(&mut self, want: &BTreeSet<String>) -> Option<(Value, Vec<String>)> {
        if !self.on || self.sent.is_some() || self.prices_due > 0 {
            return None;
        }
        let gone: Vec<String> = self.have.difference(want).cloned().collect();
        let new: Vec<String> = want.difference(&self.have).cloned().collect();
        let msg = if !gone.is_empty() {
            self.have.retain(|s| want.contains(s));
            json!({"action": "unsubscribe", "lulds": gone})
        } else if !new.is_empty() {
            self.have.extend(new.iter().cloned());
            json!({"action": "subscribe", "lulds": new})
        } else {
            return None;
        };
        self.sent = Some(Instant::now());
        Some((msg, gone))
    }

    /// Reads the answers to requests out of a frame. True where it was a refusal of the bands, which
    /// ends them on this connection and must go no further.
    pub(crate) fn refused(&mut self, frame: &str) -> bool {
        let late = self.given_up.is_some_and(|t| t.elapsed() < LATE_ANSWER);
        let due = self.sent.is_some() || self.prices_due > 0 || late;
        if !due || !(frame.contains("\"subscription\"") || frame.contains("\"error\"")) {
            return false;
        }
        let Ok(Value::Array(items)) = serde_json::from_str(frame) else {
            return false;
        };
        for m in items {
            // These codes are about the connection and not about a request.
            let own = !matches!(m["code"].as_u64(), Some(401 | 402 | 404 | 406 | 407));
            match m["T"].as_str() {
                Some("error") if own && (self.sent.is_some() || late) => {
                    (self.sent, self.given_up, self.on) = (None, None, false);
                    return true;
                }
                Some("subscription") if self.sent.is_some() => self.sent = None,
                Some("subscription" | "error") => {
                    self.prices_due = self.prices_due.saturating_sub(1);
                }
                _ => {}
            }
        }
        false
    }
}

/// Warrants and rights, by how the exchanges write them. The Plan leaves them out.
fn warrant_or_right(sym: &str) -> bool {
    match sym.split_once('.') {
        Some((_, end)) => end.starts_with("WS") || matches!(end, "W" | "RT" | "R"),
        None => sym.len() == 5 && (sym.ends_with('W') || sym.ends_with('R')),
    }
}

/// Units, by the fifth letter Nasdaq gives them or how the other exchanges write them.
fn unit(sym: &str) -> bool {
    match sym.split_once('.') {
        Some((_, end)) => end == "U" || end == "UN",
        None => sym.len() == 5 && sym.ends_with('U'),
    }
}

/// One class of a company's shares, which can be few and quiet where the company is large.
fn share_class(sym: &str) -> bool {
    sym.contains('.') || (sym.len() == 5 && sym.ends_with(['A', 'B', 'K']))
}

/// What tells a small company from one in the S&P 500 or the Russell 1000, in dollars.
#[derive(Debug, Clone, Copy, Default)]
struct Size {
    worth: Option<f64>,
    /// At the highest price of the last year.
    worth_at_high: Option<f64>,
    /// What changes hands on the middle one of the last months' days.
    traded: Option<f64>,
    spac: bool,
}

impl Size {
    /// The smallest company left in either index at a half-yearly sorting is worth about $2.5 billion
    /// (FTSE Russell's summaries), and it stays in for months however far it falls. Its shares can be
    /// counted low, where most are of another class or a merger was since, so what changes hands of
    /// it, many millions a day, must not say otherwise.
    fn small(self) -> bool {
        let under = |x: Option<f64>, most: f64| x.is_some_and(|x| x < most);
        let busy = self.traded.is_some_and(|t| t >= 15e6);
        under(self.traded, 1e6)
            || (!busy && under(self.worth, 1e8))
            || (under(self.traded, 15e6)
                && (self.spac || (under(self.worth, 1e9) && under(self.worth_at_high, 2e9))))
    }
}

/// Tier 2, or None where nothing proves it: a line at twice its true distance is worse than none.
fn tier(sym: &str, kind: Option<&str>, size: Size) -> Option<Tier> {
    // Neither index takes depositary receipts, preferred stocks, closed-end funds or units.
    let never = matches!(kind, Some("ADR" | "GDR" | "PRF" | "CEF")) || unit(sym);
    (never || (!share_class(sym) && size.small())).then_some(Tier::Two)
}

/// What the program has of a stock outside the scanner.
#[derive(Default, Clone, Copy)]
struct Quotes<'a> {
    /// Yesterday's close by Schwab.
    schwab: Option<Micros>,
    quote: Option<&'a Value>,
    own: Option<Close>,
}

fn facts(sym: &str, q: Quotes, seen: Option<&Sym>, today: NaiveDate) -> Facts {
    let word = |k: &str| q.quote.and_then(|q| q[k].as_str().map(str::to_string));
    let print = seen.and_then(|s| s.print.as_ref());
    let sic = seen
        .and_then(|s| s.float.as_ref()?.profile.as_ref()?.sic.as_deref())
        .and_then(|s| s.parse::<u16>().ok());
    let kind = word("asset_sub_type").or_else(|| print?.asset_sub_type.clone());
    let exchange = word("exchange").or_else(|| print?.exchange.clone());
    let exchange = exchange.unwrap_or_default().to_ascii_uppercase();
    let kind = kind.map(|k| k.to_ascii_uppercase());
    if warrant_or_right(sym) || matches!(kind.as_deref(), Some("WAR" | "RGT")) {
        return Err(WARRANT.into());
    }
    if exchange.contains("OTC") || exchange.contains("PINK") {
        return Err(COUNTER.into());
    }
    match kind.as_deref() {
        Some("ETF" | "ETN" | "UIT") => {
            return Err(FUND.into());
        }
        Some("COE" | "ADR" | "GDR" | "PRF" | "CEF") => {}
        // Funds, and the banks behind exchange-traded notes, are filed under finance.
        _ if sic.is_some_and(|c| !(6000..6800).contains(&c)) => {}
        _ => {
            return Err("Not known yet if it is a fund, whose lines can lie further away.".into());
        }
    }
    let split = seen.map(|s| {
        split_adjusted_metrics(
            s.print.as_ref(),
            s.day.as_ref(),
            s.float.as_ref(),
            s.news_snap.as_ref(),
            today,
        )
    });
    let scanned = seen.zip(split.as_ref()).and_then(|(s, m)| {
        let of_today = |at| calendar::ny(at).0 == today;
        let price = if m.close_of_candle && s.day.as_ref().is_some_and(|d| of_today(d.read_at)) {
            m.prev_close.filter(|_| m.history_ok)
        } else {
            let print = s.print.as_ref().filter(|p| of_today(p.read_at));
            print.filter(|_| m.history_ok).and_then(|p| p.prev_close)
        };
        price.and_then(luld::micros)
    });
    let split = split.map(|m| m.reverse_split);
    let closes = if split
        .as_ref()
        .is_some_and(|s| s.trading_days_ago == Some(0))
    {
        let adjusted = scanned.ok_or("It split today: yesterday's close does not compare.")?;
        [Some(adjusted), None, None]
    } else {
        // The small feed's own last trade can lie far from the close: only where there is no better.
        let own = q.own.filter(|c| c.day == today);
        let own = own.filter(|c| c.full || q.schwab.or(scanned).is_none());
        [q.schwab, own.map(|c| c.price), scanned]
    };
    let closes = || closes.iter().flatten().copied();
    let close = closes().next().ok_or(NO_CLOSE)?;
    if let Some(step) = closes().find_map(luld::near_step) {
        return Err(format!(
            "It closed too near ${} yesterday to tell how far its lines are.",
            luld::text(step)
        ));
    }
    if closes().any(|c| luld::step(c) != luld::step(close)) {
        return Err("Not sure of yesterday's close: two feeds differ.".into());
    }
    let float = seen.and_then(|s| s.float.as_ref());
    // A company tells its shares each quarter, a foreign one each year.
    let shares = float.and_then(|f| {
        let days = if f.foreign { 500 } else { 200 };
        let counted = f.ceiling.as_ref()?;
        ((today - counted.end).num_days() <= days && counted.value > 0.0).then_some(counted.value)
    });
    let high = q.quote.and_then(|q| q["week52_high"].as_f64());
    let high = high.or_else(|| print?.week52_high);
    let filings = float.and_then(|f| f.corporate_actions.as_ref());
    let size = Size {
        worth: shares.map(|n| n * close as f64 / 1e6),
        worth_at_high: shares.zip(high).map(|(n, h)| n * h),
        traded: seen.and_then(|s| middle_day(s.day.as_ref()?, today)),
        spac: filings.is_some_and(|c| c.spac),
    };
    Ok(Known {
        close,
        tier: tier(sym, kind.as_deref(), size),
        // A foreign company's filings do not say when it splits.
        split_checked: filings.is_some()
            && float.is_some_and(|f| !f.foreign)
            && split.is_some_and(|s| !s.recent_5d),
    })
}

/// In dollars, over the last months. Only by Schwab's candles: a smaller feed has a part of the trades.
fn middle_day(d: &DayVolumes, today: NaiveDate) -> Option<f64> {
    let days = d.candles.iter().filter(|c| c.date < today);
    let mut days: Vec<f64> = days.map(|c| c.close * c.volume).collect();
    days.sort_by(f64::total_cmp);
    (d.source == SCHWAB && days.len() >= 20).then(|| days[days.len() / 2])
}

/// Why there are no halt lines at all now; none in regular hours.
fn closed_words(now: DateTime<Utc>) -> Option<String> {
    if calendar::is_open(now) {
        return None;
    }
    let (day, t) = calendar::ny(now);
    let close = calendar::close_time(day);
    Some(if !calendar::is_trading_day(day) {
        "No halt lines: the market is closed today.".into()
    } else if t < close {
        "No halt lines before 9:30 am.".into()
    } else {
        format!("No halt lines after {} pm.", close.format("%-I:%M"))
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// What the program already knows of a stock that sets how far its lines lie.
    fn halt_facts(&self, sym: &str, now: DateTime<Utc>) -> Facts {
        const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);
        let live = self.schwab.market.stream.live_quote(sym, HOUR);
        let quote = self.cached_quote(sym, HOUR);
        let own = self.alpaca_market.lines().held().closes.get(sym).copied();
        let scanner = self.scanner.state.lock().expect("scanner");
        let quotes = Quotes {
            schwab: [&live, &quote]
                .into_iter()
                .flatten()
                .find_map(|q| q["prev_close"].as_f64().and_then(luld::micros)),
            quote: quote.as_ref(),
            own,
        };
        facts(sym, quotes, scanner.syms.get(sym), calendar::ny(now).0)
    }

    fn halt_line(&self, sym: &str, now: DateTime<Utc>) -> Result<Value, String> {
        let made_up = self.alpaca_market.lines().held().made_up.clone();
        if let Some(f) = made_up {
            return f(sym, now);
        }
        if !stock(sym) {
            return Err(ONLY_STOCKS.into());
        }
        let listed = Listed::read(self.halt_now(sym, now));
        let facts = self.halt_facts(sym, now);
        self.alpaca_market.lines().answer(sym, now, listed, facts)
    }

    /// The practice app shows these lines and hears no feed.
    pub fn use_halt_lines(&self, f: MadeUp) {
        self.alpaca_market.lines().held().made_up = Some(f);
    }

    fn hear_halt_lines(&self) {
        let (feed, alpaca) = self.alpaca_market.carried();
        let schwab = self.schwab.market.stream.carried();
        self.alpaca_market.lines().heard(
            self.host.now(),
            [(Source::Schwab, schwab), (Source::alpaca(feed), alpaca)],
        );
    }

    fn read_trades_back(&self, sym: &str, now: DateTime<Utc>) {
        if !self.alpaca_market.lines().fill_due(sym, now) {
            return;
        }
        let (app, sym) = (self.app(), sym.to_string());
        tokio::spawn(async move {
            let read = app.alpaca_trades_json(&sym, 5).await;
            let from = now - Duration::minutes(5);
            app.alpaca_market.lines().fill(&sym, &read, from);
        });
    }
}

fn stock(sym: &str) -> bool {
    vendors::alpaca_symbol_ok(sym)
        && !sym.contains(|c: char| c.is_ascii_digit())
        && super::crypto_pair_of(sym).is_none()
}

/// Listens every second, so that a stock's lines are ready when it is looked at.
pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    use tokio::sync::broadcast::error::RecvError;
    let app = app.clone();
    tokio::spawn(async move {
        let mut schwab = app.schwab.market.stream.subscribe();
        let mut second = tokio::time::interval(std::time::Duration::from_secs(1));
        second.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = second.tick() => app.hear_halt_lines(),
                got = schwab.recv() => match got {
                    Ok(SchwabEvent::Tick { symbol, tick }) => app.alpaca_market.lines().schwab_tick(&symbol, &tick),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
        }
    });
}

/// Alpaca's stream says this now, and the stocks in it are asked for from here on. With no feed the
/// connection ends.
#[doc(hidden)]
pub fn stream_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    feed: Option<&'static str>,
    frame: &Value,
) {
    app.alpaca_market
        .stream_for_tests(feed, frame, || app.hear_halt_lines());
}

/// What the scanner has of a stock.
#[doc(hidden)]
pub fn scanned_for_tests<P: OrderPort, M: Messenger + Clone>(app: &App<P, M>, sym: &str, s: Sym) {
    let mut scanner = app.scanner.state.lock().expect("scanner");
    scanner.syms.insert(sym.into(), s);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    symbols: String,
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<Asked>,
) -> Answer {
    app.require(&headers)?;
    let symbols: BTreeSet<String> = q
        .symbols
        .split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    if symbols.is_empty() || symbols.len() > SYMBOLS_MAX {
        return Err(ApiError::bad(format!("1 to {SYMBOLS_MAX} symbols")));
    }
    let now = app.host.now();
    let words = closed_words(now);
    let (mut lines, mut none) = (Map::new(), Map::new());
    if words.is_none() {
        let stocks: Vec<String> = symbols.iter().filter(|s| stock(s)).cloned().collect();
        app.alpaca_market.want_bands(&stocks, &app.root);
        for s in symbols {
            match app.halt_line(&s, now) {
                Ok(l) => lines.insert(s, l),
                Err(why) => {
                    if why.starts_with(WATCHING) {
                        app.read_trades_back(&s, now);
                    }
                    none.insert(s, json!(why))
                }
            };
        }
    }
    Ok(Json(json!({
        "open": words.is_none(),
        "words": words,
        "lines": lines,
        "none": none,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_is_read_by_its_own_tape() {
        let b = Said::Bands(Bands {
            up: 3_240_000,
            down: Some(2_650_000),
        });
        let on = |tape: &str, letters: &str| -> Vec<Said> {
            letters
                .split(' ')
                .map(|l| said(3.24, 2.65, l, tape))
                .collect()
        };
        assert_eq!(on("C", "A B C E"), [b; 4]);
        assert_eq!(
            on("C", "D F G H"),
            [Said::Halted, Said::Gone, Said::Gone, Said::Gone]
        );
        for tape in ["A", "B"] {
            assert_eq!(on(tape, "A B"), [b; 2]);
            assert_eq!(
                on(tape, "C D E F G H I J"),
                [Said::Nothing; 8],
                "the quote is at the line"
            );
        }
        assert_eq!(said(0.0, 0.0, "A", "A"), Said::Gone);
        assert_eq!(said(2.0, 3.0, "A", "C"), Said::Gone, "crossed");
        assert_eq!(said(3.24, 2.65, "A", ""), Said::Nothing);
        let low = Bands {
            up: 250_000,
            down: None,
        };
        assert_eq!(said(0.25, 0.0, "A", "A"), Said::Bands(low), "no lower band");
    }

    fn want(s: &[&str]) -> BTreeSet<String> {
        s.iter().map(|s| s.to_string()).collect()
    }
    const ACK: &str = r#"[{"T":"subscription","trades":[],"lulds":[]}]"#;
    const NO: &str = r#"[{"T":"error","code":409,"msg":"insufficient subscription"}]"#;

    #[test]
    fn bands_are_asked_for_one_request_at_a_time_after_the_prices() {
        let mut a = BandAsks::new("sip");
        a.prices_sent();
        a.prices_sent();
        assert!(a.next(&want(&["AAA"])).is_none());
        assert!(!a.refused(ACK));
        assert!(a.next(&want(&["AAA"])).is_none(), "one more is due");
        assert!(!a.refused(ACK));
        let (msg, gone) = a.next(&want(&["AAA", "BBB"])).unwrap();
        assert_eq!(msg, json!({"action": "subscribe", "lulds": ["AAA", "BBB"]}));
        assert!(gone.is_empty() && a.waiting());
        assert!(a.next(&want(&[])).is_none());
        assert!(!a.refused(ACK) && !a.waiting());
        let (msg, gone) = a.next(&want(&["BBB", "CCC"])).unwrap();
        assert_eq!(msg, json!({"action": "unsubscribe", "lulds": ["AAA"]}));
        assert_eq!(gone, ["AAA"]);
        assert!(!a.refused(ACK));
        let (msg, _) = a.next(&want(&["BBB", "CCC"])).unwrap();
        assert_eq!(msg, json!({"action": "subscribe", "lulds": ["CCC"]}));
    }

    #[test]
    fn a_refusal_of_the_bands_ends_only_the_bands() {
        let mut a = BandAsks::new("sip");
        a.prices_sent();
        assert!(!a.refused(NO), "the prices' own refusal goes on");
        a.next(&want(&["AAA"])).unwrap();
        assert!(!a.refused(r#"[{"T":"error","code":406,"msg":"connection limit exceeded"}]"#));
        assert!(a.refused(NO));
        assert!(!a.waiting() && a.next(&want(&["AAA"])).is_none());
        assert!(!a.refused(NO));

        // A refusal that comes after the wait is still the bands'.
        let mut a = BandAsks::new("sip");
        a.next(&want(&["AAA"])).unwrap();
        a.sent = Instant::now().checked_sub(ANSWER_WAIT * 2);
        assert!(!a.waiting(), "prices wait no longer");
        a.prices_sent();
        assert!(!a.refused(ACK) && a.refused(NO) && !a.refused(NO));
        assert!(BandAsks::new("iex").next(&want(&["AAA"])).is_none());
    }

    #[test]
    fn schwabs_odd_lots_are_left_out() {
        let l = Lines::default();
        let at = |s: i64| ny_open() + Duration::seconds(s);
        let carried = || [(Source::Schwab, want(&["AAA"])), (Source::Iex, want(&[]))];
        l.heard(at(-1), carried());
        for (size, price) in [(100.0, 2.0), (99.0, 5.0), (0.0, 2.0)] {
            l.schwab_tick(
                "AAA",
                &json!({"price": price, "size": size, "time_ms": at(0).timestamp_millis()}),
            );
        }
        l.heard(at(0), carried());
        let v = l.answer("AAA", at(0), Listed::default(), closed(2_000_000));
        assert_eq!(v.unwrap()["up"], "2.40");
        // Nothing is kept past the close.
        l.heard(at(390 * 60), carried());
        assert!(l.held().trades.is_empty());
    }

    fn closed(close: Micros) -> Facts {
        Ok(Known {
            close,
            tier: None,
            split_checked: false,
        })
    }

    fn ny_open() -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 23).unwrap(), 9, 30)
    }

    #[test]
    fn the_small_feed_gives_lines_only_with_enough_trades() {
        let l = Lines::default();
        let at = |s: i64| ny_open() + Duration::seconds(s);
        let line = |s: i64| {
            l.answer("AAA", at(s), Listed::default(), closed(2_000_000))
                .map(|v| v["up"].as_str().unwrap().to_string())
        };
        for s in -1..=400 {
            l.heard(
                at(s),
                [(Source::Schwab, want(&[])), (Source::Iex, want(&["AAA"]))],
            );
            if (0..=200).contains(&s) && s % 50 == 0 {
                l.trade(Source::Iex, "AAA", at(s).timestamp(), 2.0);
            }
            if s == 100 {
                assert_eq!(line(s).as_deref(), Ok("2.40"));
            }
        }
        let few = "Too few trades on the small feed to work its lines out.";
        assert_eq!(line(400), Err(few.to_string()));
    }

    #[test]
    fn trades_read_back_off_the_small_feed_must_reach_through_every_minute() {
        let start = ny_open() + Duration::hours(1);
        let now = start + Duration::minutes(5);
        let read = |feed: &str, minutes: i64| {
            let l = Lines::default();
            l.heard(
                now,
                [(Source::Schwab, want(&["AAA"])), (Source::Iex, want(&[]))],
            );
            let ticks: Vec<Value> = (0..minutes)
                .map(|m| (start + Duration::minutes(m)).timestamp_millis())
                .map(|ms| json!({"time_ms": ms, "price": 2.0, "volume": 100.0}))
                .collect();
            l.fill("AAA", &json!({"feed": feed, "ticks": ticks}), start);
            l.heard(
                now,
                [(Source::Schwab, want(&["AAA"])), (Source::Iex, want(&[]))],
            );
            l.answer("AAA", now, Listed::default(), closed(2_000_000))
                .is_ok()
        };
        assert!(read("iex", 5) && read("sip", 2));
        assert!(!read("iex", 4) && !read("sip", 0));
    }

    #[test]
    fn a_line_the_price_is_past_is_not_given() {
        let facts = closed(2_000_000);
        let up = |last| worked_line(2_000_000, last, &facts, ny_open(), false);
        assert!(up(Some(2_410_000)).is_ok() && up(None).is_ok());
        assert!(up(Some(2_430_000)).is_err() && up(Some(1_570_000)).is_err());
    }

    #[test]
    fn a_price_far_above_a_low_close_may_be_a_split() {
        let line = |close, price, split_checked| {
            let k = closed(close).unwrap();
            let facts = Ok(Known { split_checked, ..k });
            worked_line(price, None, &facts, ny_open(), false).is_ok()
        };
        assert!(!line(500_000, 5_000_000, false) && line(500_000, 5_000_000, true));
        assert!(line(500_000, 1_490_000, false));
        // Ten new shares for each old one: $30 yesterday would be $3.
        let sure = |close, price, split_checked| {
            !Known {
                close,
                tier: None,
                split_checked,
            }
            .may_have_split(price)
        };
        assert!(!sure(30_000_000, 3_100_000, false) && sure(30_000_000, 3_100_000, true));
        assert!(sure(30_000_000, 17_000_000, false) && sure(5_000_000, 3_000_000, false));
    }

    const DAY: NaiveDate = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();

    /// A stock as the scanner has it: its kind and last close by Schwab, and its shares and the year's high.
    fn seen(kind: &str, close: f64, shares: f64, high: f64) -> Sym {
        let at = ny_open();
        let mut s = Sym {
            print: Some(crate::scanner::feed::Print {
                symbol: "ABCD".into(),
                last: Some(close),
                bid: None,
                ask: None,
                prev_close: Some(close),
                change_pct: None,
                volume: None,
                high: None,
                low: None,
                open: None,
                week52_high: Some(high),
                week52_low: None,
                regular_last: None,
                print_at: Some(at),
                realtime: Some(true),
                exchange: Some("NASDAQ".into()),
                asset_sub_type: (!kind.is_empty()).then(|| kind.into()),
                source: SCHWAB,
                tape: crate::scanner::feed::Tape::Whole,
                read_at: at,
            }),
            ..Default::default()
        };
        s.float = Some(crate::scanner::feed::FloatRead {
            float: None,
            ceiling: Some(crate::scanner::sec::Fact {
                value: shares,
                end: DAY - Duration::days(45),
                filed: DAY - Duration::days(44),
                form: "10-Q".into(),
                accn: String::new(),
            }),
            stale: None,
            foreign: false,
            profile: None,
            corporate_actions: Some(crate::scanner::sec::corporate_actions(
                &json!({}),
                None,
                DAY,
            )),
            ipo: None,
            source: "SEC",
            short_interest: None,
            read_at: at,
        });
        s
    }

    /// Its last 60 weekdays, each closing at this price with so many shares.
    fn days(s: &mut Sym, close: f64, volume: f64, source: &'static str) {
        let back = (1..90).rev().map(|d| DAY - Duration::days(d));
        s.day = Some(DayVolumes {
            days: vec![],
            candles: back
                .filter(|d| calendar::is_trading_day(*d))
                .map(|date| crate::scanner::feed::DailyBar {
                    date,
                    open: close,
                    high: close,
                    low: close,
                    close,
                    volume,
                })
                .collect(),
            split_adjusted: None,
            source,
            tape: crate::scanner::feed::Tape::Whole,
            read_at: ny_open(),
        });
    }

    fn told(sym: &str, s: &Sym) -> Facts {
        facts(sym, Quotes::default(), Some(s), DAY)
    }

    #[test]
    fn only_what_is_surely_small_is_called_tier_2() {
        let tier = |sym: &str, s: &Sym| told(sym, s).unwrap().tier;
        let two = Some(Tier::Two);
        let small = seen("COE", 5.0, 10e6, 30.0);
        assert_eq!(tier("ABCD", &small), two);
        assert_eq!(
            tier("ABCD", &seen("COE", 30.0, 180e6, 50.0)),
            None,
            "$5 billion"
        );
        // Worth $800 million now and $16 billion within the year: an index can still hold it.
        assert_eq!(tier("ABCD", &seen("COE", 4.0, 200e6, 80.0)), None);
        // One class of a large company's shares can come to this: only quiet trading settles it.
        let mut half = seen("COE", 5.0, 100e6, 10.0);
        assert_eq!(tier("ABCD", &half), None);
        days(&mut half, 5.0, 4e6, SCHWAB);
        assert_eq!(tier("ABCD", &half), None, "$20 million a day");
        days(&mut half, 5.0, 1e6, SCHWAB);
        assert_eq!(tier("ABCD", &half), two);
        // Many joinings of shares make the year's high of a tiny company meaningless.
        assert_eq!(tier("ABCD", &seen("COE", 6.0, 2e6, 9_000.0)), two);
        assert_eq!(tier("ABCDA", &small), None, "one class of its shares");
        assert_eq!(tier("ABC.B", &small), None);
        assert_eq!(
            tier("ABCDU", &seen("COE", 10.0, 300e6, 11.0)),
            two,
            "a unit"
        );
        for kind in ["ADR", "PRF", "CEF"] {
            assert_eq!(tier("ABCD", &seen(kind, 30.0, 900e6, 50.0)), two, "{kind}");
        }

        // By what changes hands, where the shares are not known or not to be believed.
        let mut quiet = seen("COE", 10.0, 0.0, 12.0);
        days(&mut quiet, 10.0, 40_000.0, SCHWAB);
        assert_eq!(tier("ABCD", &quiet), two);
        assert_eq!(tier("ABCDK", &quiet), None);
        days(&mut quiet, 10.0, 40_000.0, "Alpaca");
        assert_eq!(
            tier("ABCD", &quiet),
            None,
            "a small feed's part of the trades"
        );
        let mut busy = seen("COE", 10.0, 9e6, 12.0);
        days(&mut busy, 10.0, 8e6, SCHWAB);
        assert_eq!(tier("ABCD", &busy), None, "$80 million a day");

        let mut old = small.clone();
        let float = old.float.as_mut().unwrap();
        float.ceiling.as_mut().unwrap().end = DAY - Duration::days(201);
        assert_eq!(tier("ABCD", &old), None, "counted too long ago");
        old.float.as_mut().unwrap().foreign = true;
        assert_eq!(
            tier("ABCD", &old),
            two,
            "a foreign company counts once a year"
        );
        let mut spac = seen("COE", 10.5, 0.0, 11.0);
        let float = spac.float.as_mut().unwrap();
        float.corporate_actions.as_mut().unwrap().spac = true;
        assert_eq!(tier("ABCD", &spac), None);
        days(&mut spac, 10.5, 300_000.0, SCHWAB);
        assert_eq!(tier("ABCD", &spac), two);
    }

    #[test]
    fn a_fund_or_what_may_be_one_gets_no_line() {
        for kind in ["ETF", "ETN", "UIT"] {
            assert!(
                told("ABCD", &seen(kind, 2.0, 1e6, 3.0))
                    .unwrap_err()
                    .starts_with("A fund")
            );
        }
        let mut s = seen("", 2.0, 1e6, 3.0);
        let unsure = |s: &Sym| told("ABCD", s).is_err_and(|w| w.starts_with("Not known yet if"));
        assert!(unsure(&s));
        for (sic, sure) in [
            ("7372", true),
            ("6221", false),
            ("6029", false),
            ("", false),
        ] {
            let v = json!({"name": "X", "sic": sic});
            s.float.as_mut().unwrap().profile = crate::scanner::sec::profile(&v);
            assert_eq!(unsure(&s), !sure, "{sic}");
        }
    }

    #[test]
    fn yesterdays_close_must_be_yesterdays_and_the_same_to_all() {
        let mut s = seen("COE", 5.0, 10e6, 8.0);
        let close = |s: &Sym| told("ABCD", s).map(|k| k.close);
        days(&mut s, 4.0, 1e5, SCHWAB);
        assert_eq!(close(&s), Ok(4_000_000), "the last candle");
        s.day.as_mut().unwrap().candles.pop();
        assert_eq!(
            close(&s),
            Ok(5_000_000),
            "that candle is older: the quote's"
        );
        days(&mut s, 4.0, 1e5, SCHWAB);
        s.day.as_mut().unwrap().read_at -= Duration::days(1);
        assert_eq!(
            close(&s),
            Ok(5_000_000),
            "it may have been read before the close"
        );
        s.print.as_mut().unwrap().read_at -= Duration::days(1);
        assert_eq!(close(&s), Err(NO_CLOSE.into()));

        let s = seen("COE", 5.0, 10e6, 8.0);
        let with = |schwab: Option<Micros>, own: Option<(Micros, bool)>| {
            let own = own.map(|(price, full)| Close {
                day: DAY,
                price,
                full,
            });
            let quote = None;
            facts("ABCD", Quotes { schwab, quote, own }, Some(&s), DAY).map(|k| k.close)
        };
        assert_eq!(with(Some(5_100_000), None), Ok(5_100_000));
        assert!(
            with(Some(2_000_000), None)
                .unwrap_err()
                .contains("two feeds differ")
        );
        assert!(with(None, Some((2_000_000, true))).is_err());
        assert_eq!(
            with(None, Some((2_000_000, false))),
            Ok(5_000_000),
            "the small feed's"
        );
        for near in [2_980_000, 3_020_000, 745_000] {
            assert!(
                with(Some(near), None)
                    .unwrap_err()
                    .starts_with("It closed too near $")
            );
        }
    }

    #[test]
    fn on_the_day_of_a_split_only_an_adjusted_close_will_do() {
        let mut s = seen("COE", 0.5, 10e6, 8.0);
        days(&mut s, 0.5, 1e5, SCHWAB);
        let float = s.float.as_mut().unwrap();
        let split = |ago| crate::scanner::sec::ReverseSplitFact {
            date: DAY - Duration::days(ago),
            confirmed: true,
            source: "SEC",
            form: String::new(),
            detail: String::new(),
        };
        float.corporate_actions.as_mut().unwrap().reverse_split = Some(split(0));
        let q = Quotes {
            schwab: Some(500_000),
            ..Default::default()
        };
        let told = |s: &Sym| facts("ABCD", q, Some(s), DAY);
        assert!(told(&s).unwrap_err().starts_with("It split today"));
        s.day.as_mut().unwrap().split_adjusted = Some(true);
        assert_eq!(told(&s).unwrap().close, 500_000);
        // Told of the day before: it may be today that it counts.
        let actions = s
            .float
            .as_mut()
            .unwrap()
            .corporate_actions
            .as_mut()
            .unwrap();
        actions.reverse_split = Some(split(1));
        assert!(!told(&s).unwrap().split_checked);
    }

    #[test]
    fn a_stock_not_all_is_known_of_is_looked_up() {
        let l = Lines::default();
        let ask = |sym: &str, facts: Facts| {
            let _ = l.answer(sym, ny_open(), Listed::default(), facts);
        };
        let known = |close, tier, split_checked| {
            Ok(Known {
                close,
                tier,
                split_checked,
            })
        };
        ask("TIER", known(5_000_000, None, true));
        ask("SPLIT", known(2_000_000, None, false));
        ask("KIND", told("KIND", &seen("", 2.0, 1e6, 3.0)));
        ask("CLOSE", Err(NO_CLOSE.into()));
        ask("FUND", told("FUND", &seen("ETF", 2.0, 1e6, 3.0)));
        ask("RIGHT", told("RIGHT", &seen("RGT", 2.0, 1e6, 3.0)));
        ask("CHEAP", known(2_000_000, None, true));
        ask("SMALL", known(5_000_000, Some(Tier::Two), true));
        let mut waited = l.to_look_up(ny_open());
        waited.sort();
        assert_eq!(waited, ["CLOSE", "KIND", "SPLIT", "TIER"]);
        assert!(l.to_look_up(ny_open() + LOOK_UP).is_empty());
    }

    #[test]
    fn schwabs_last_trade_said_again_counts_once() {
        let l = Lines::default();
        let at = |s: i64| ny_open() + Duration::seconds(s);
        let carried = || [(Source::Schwab, want(&["AAA"])), (Source::Iex, want(&[]))];
        l.heard(at(-1), carried());
        let tick = |s: i64, price: f64| {
            l.schwab_tick(
                "AAA",
                &json!({"price": price, "size": 100.0, "time_ms": at(s).timestamp_millis()}),
            );
        };
        tick(0, 2.0);
        for _ in 0..50 {
            tick(10, 2.0);
        }
        tick(20, 2.6);
        for s in 0..=40 {
            l.heard(at(s), carried());
        }
        let v = l
            .answer("AAA", at(40), Listed::default(), closed(2_000_000))
            .unwrap();
        assert_eq!(v["up"], "2.64", "a third of the way from 2.00 to 2.60");
    }

    #[test]
    fn a_tier_is_learned_only_from_a_stock_above_3_dollars() {
        let learned = |close, u: f64, d: f64, after: i64| {
            let l = Lines::default();
            let at = ny_open() + Duration::minutes(after);
            l.band(&json!({"T": "l", "S": "AAA", "u": u, "d": d, "i": "B", "z": "C", "t": at.to_rfc3339()}));
            let v = l.answer("AAA", at, Listed::default(), closed(close));
            assert_eq!(v.unwrap()["src"], "official");
            l.held().tiers.get("AAA").copied()
        };
        assert_eq!(
            learned(700_000, 3.15, 2.85, 60),
            None,
            "15 cents either way"
        );
        assert_eq!(learned(10_000_000, 10.5, 9.5, 60), Some(Tier::One));
        assert_eq!(learned(10_000_000, 11.0, 9.0, 60), Some(Tier::Two));
        assert_eq!(
            learned(10_000_000, 11.0, 9.0, 370),
            None,
            "it may be doubled"
        );
    }

    #[test]
    fn an_old_halt_list_is_not_believed_over_trades() {
        let at = |s: i64| ny_open() + Duration::seconds(s);
        let halted = |sure: bool, traded: i64| {
            let l = Lines::default();
            let carried = || [(Source::Schwab, want(&["AAA"])), (Source::Iex, want(&[]))];
            for s in -1..=200 {
                l.heard(at(s), carried());
                if s == 0 || s == traded {
                    l.trade(Source::Schwab, "AAA", at(s).timestamp(), 2.0);
                }
            }
            let listed = Listed {
                on: true,
                sure,
                halted_at: Some(at(60)),
                resume_at: None,
            };
            l.answer("AAA", at(200), listed, closed(2_000_000)).unwrap()["halted"] == true
        };
        assert!(halted(false, 100), "a trade told late");
        assert!(!halted(false, 150));
        assert!(halted(true, 150), "a new list is believed");
    }

    #[test]
    fn the_small_feeds_close_is_marked_as_such() {
        let l = Lines::default();
        let raw = json!({"AAA": {"dailyBar": {"t": "2026-12-23T05:00:00Z", "c": 4.0},
            "prevDailyBar": {"t": "2026-12-22T05:00:00Z", "c": 3.01}}});
        l.closes(&raw, "iex", ny_open());
        let c = l.held().closes["AAA"];
        assert_eq!((c.price, c.full), (3_010_000, false));
    }
}
