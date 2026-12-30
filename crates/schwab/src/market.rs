use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::auth;
use crate::keep;
use crate::shapes::shape;
use crate::words::{Scrub, encode};
use crate::{BASE, Client, PRICE_HISTORY_PATH, QUOTES_PATH, Req};

pub const CHAINS_PATH: &str = "/marketdata/v1/chains";
pub const EXPIRATIONS_PATH: &str = "/marketdata/v1/expirationchain";
pub const HOURS_PATH: &str = "/marketdata/v1/markets";

pub const QUOTE_FIELDS: &str = "quote,regular,extended";
pub const SCANNER_QUOTE_FIELDS: &str = "quote,regular,extended,reference,fundamental";
pub const NAMED_FIELDS: &str = "quote,reference";
pub const QUOTES_MAX: usize = 50;
pub const STRIKES_MAX: usize = 40;
pub const REST_PER_MINUTE: usize = 25;
const WORDS_MAX: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Chart,
    Rest,
    Quote,
    Probe,
    Ticket,
    /// Sales of what is held, and cancels: counted, never held back. What they use past the
    /// ticket's own room the pages and the chart go without.
    Exit,
    Scanner,
}

pub const SHARED_PER_MINUTE: usize = 40;
pub const ALL_PER_MINUTE: usize = 110;
pub const KEPT_FOR_TOKEN: usize = 7;
pub const OWN_PER_MINUTE: usize = crate::PACE_PER_MINUTE - KEPT_FOR_TOKEN;
pub const TICKET_PER_MINUTE: usize = 18;
pub const QUOTE_EVERY: Duration = Duration::from_millis(1500);
pub const QUOTE_ROOM: usize = 40;
pub const BARS_PER_MINUTE: usize = 10;
pub const PROBE_PER_MINUTE: usize = 15;
pub const SCANNER_PER_MINUTE: usize = 12;
pub const SCANNER_MARGIN: usize = 15;
pub const COOL_FIRST: Duration = Duration::from_secs(60);
pub const COOL_MAX: Duration = Duration::from_secs(300);
pub const QUOTE_EVERY_COOLING: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Ledger {
    sent: VecDeque<(Instant, Lane)>,
    others: usize,
    probe: bool,
    cool: Option<(Instant, Duration, DateTime<Utc>)>,
}

#[derive(Default)]
pub struct Lanes(Mutex<Ledger>);

fn paced(words: String) -> Problem {
    Problem::Paced(words)
}

impl Lanes {
    fn prune(l: &mut Ledger, now: Instant) {
        while l
            .sent
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) >= Duration::from_secs(60))
        {
            l.sent.pop_front();
        }
    }

    fn count(l: &Ledger, lane: Lane) -> usize {
        l.sent.iter().filter(|(_, x)| *x == lane).count()
    }

    fn ticket_count(l: &Ledger) -> usize {
        Self::count(l, Lane::Ticket) + Self::count(l, Lane::Exit)
    }

    pub fn set_others(&self, n: usize) {
        self.0.lock().expect("lanes").others = n;
    }

    pub fn set_probe(&self, running: bool) {
        self.0.lock().expect("lanes").probe = running;
    }

    pub fn recent(&self, now: Instant) -> usize {
        self.lane_used(Lane::Rest, now)
    }

    pub fn lane_used(&self, lane: Lane, now: Instant) -> usize {
        let mut l = self.0.lock().expect("lanes");
        Self::prune(&mut l, now);
        Self::count(&l, lane)
    }

    pub fn ticket_room(&self, now: Instant) -> usize {
        let mut l = self.0.lock().expect("lanes");
        Self::prune(&mut l, now);
        TICKET_PER_MINUTE.saturating_sub(Self::ticket_count(&l))
    }

    pub fn all(&self, now: Instant) -> usize {
        let mut l = self.0.lock().expect("lanes");
        Self::prune(&mut l, now);
        l.sent.len() + l.others + if l.probe { PROBE_PER_MINUTE } else { 0 }
    }

    fn cooling_words(l: &Ledger, now: Instant) -> Option<String> {
        let (until, _, at) = l.cool?;
        (until > now).then(|| {
            let left = until - now;
            format!(
                "Schwab answered 429 at {} UTC: reads besides the chart's quote wait {} s more",
                at.format("%H:%M:%S"),
                left.as_secs() + 1
            )
        })
    }

    pub fn cooling(&self, now: Instant) -> Option<String> {
        Self::cooling_words(&self.0.lock().expect("lanes"), now)
    }

    pub fn quote_every(&self, now: Instant) -> Duration {
        if self.cooling(now).is_some() {
            QUOTE_EVERY_COOLING
        } else {
            QUOTE_EVERY
        }
    }

    pub fn cool(&self, now: Instant, at: DateTime<Utc>) {
        let mut l = self.0.lock().expect("lanes");
        let len = match l.cool {
            Some((until, len, _)) if now < until + COOL_MAX => (len * 2).min(COOL_MAX),
            _ => COOL_FIRST,
        };
        l.cool = Some((now + len, len, at));
    }

    pub fn helper_room(&self, n: usize, now: Instant) -> Result<(), String> {
        let mut l = self.0.lock().expect("lanes");
        Self::prune(&mut l, now);
        if let Some(w) = Self::cooling_words(&l, now) {
            return Err(w);
        }
        let rest = Self::count(&l, Lane::Rest);
        let beside = l.sent.len()
            - Self::count(&l, Lane::Quote)
            - Self::ticket_count(&l).min(TICKET_PER_MINUTE)
            + l.others
            + if l.probe { PROBE_PER_MINUTE } else { 0 };
        if rest + l.others + n > SHARED_PER_MINUTE
            || beside + n + QUOTE_ROOM > ALL_PER_MINUTE - KEPT_FOR_TOKEN - TICKET_PER_MINUTE
        {
            return Err(format!(
                "at most {SHARED_PER_MINUTE} Schwab requests a minute besides the chart's, and room kept for its quotes"
            ));
        }
        Ok(())
    }

    pub fn take(&self, lane: Lane, now: Instant) -> Result<(), Problem> {
        if lane == Lane::Probe {
            return Ok(());
        }
        let mut l = self.0.lock().expect("lanes");
        Self::prune(&mut l, now);
        let ticket = Self::ticket_count(&l);
        if lane == Lane::Exit {
            l.sent.push_back((now, lane));
            return Ok(());
        }
        if lane == Lane::Ticket {
            if ticket >= TICKET_PER_MINUTE {
                return Err(paced(format!(
                    "{ticket} of the ticket's own {TICKET_PER_MINUTE} Schwab requests in the last minute; nothing more was sent, try again shortly"
                )));
            }
            l.sent.push_back((now, lane));
            return Ok(());
        }
        let past = ticket.saturating_sub(TICKET_PER_MINUTE);
        let ticket = ticket - past;
        let reads = ALL_PER_MINUTE - KEPT_FOR_TOKEN - TICKET_PER_MINUTE;
        if lane == Lane::Scanner {
            let probe = if l.probe { PROBE_PER_MINUTE } else { 0 };
            let own = l.sent.len() - ticket;
            let all = own + l.others + probe;
            let quote_left = QUOTE_ROOM.saturating_sub(Self::count(&l, Lane::Quote));
            let scanner = Self::count(&l, Lane::Scanner);
            if let Some(w) = Self::cooling_words(&l, now) {
                return Err(paced(w));
            }
            if scanner >= SCANNER_PER_MINUTE
                || own + 1 + quote_left + SCANNER_MARGIN > OWN_PER_MINUTE - TICKET_PER_MINUTE
                || all + 1 + quote_left + SCANNER_MARGIN > reads
            {
                return Err(paced(format!(
                    "the scanner gives way: {all} Schwab requests in the last minute, {scanner} of them its own"
                )));
            }
            l.sent.push_back((now, lane));
            return Ok(());
        }
        let probe = if l.probe { PROBE_PER_MINUTE } else { 0 };
        let bars = Self::count(&l, Lane::Chart);
        let rest = Self::count(&l, Lane::Rest);
        let own = l.sent.len() - ticket;
        let all = own + l.others + probe;
        let scanner = Self::count(&l, Lane::Scanner);
        let beside = bars + rest + scanner + past + l.others + probe;
        let held = if lane == Lane::Rest {
            BARS_PER_MINUTE.saturating_sub(bars)
        } else {
            0
        };
        if own >= OWN_PER_MINUTE - TICKET_PER_MINUTE || all >= reads {
            return Err(paced(format!(
                "{all} Schwab requests in the last minute; nothing more was sent, try again shortly"
            )));
        }
        let cooling = Self::cooling_words(&l, now);
        match lane {
            Lane::Quote => {
                if cooling.is_some()
                    && l.sent.iter().rev().any(|(t, x)| {
                        *x == Lane::Quote && now.duration_since(*t) < QUOTE_EVERY_COOLING
                    })
                {
                    return Err(paced(cooling.unwrap_or_default()));
                }
            }
            _ => {
                if let Some(w) = cooling {
                    return Err(paced(w));
                }
                let lane_full = match lane {
                    Lane::Chart => bars >= BARS_PER_MINUTE,
                    _ => rest >= REST_PER_MINUTE || rest + l.others >= SHARED_PER_MINUTE,
                };
                if lane_full
                    || beside + 1 + QUOTE_ROOM > reads
                    || bars + rest + scanner + past + held + 1 + QUOTE_ROOM
                        > OWN_PER_MINUTE - TICKET_PER_MINUTE
                {
                    return Err(paced(format!(
                        "{} Schwab reads besides the chart's quotes in the last minute; nothing more was sent, try again shortly",
                        beside
                    )));
                }
            }
        }
        l.sent.push_back((now, lane));
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    NotSignedIn,
    Ended,
    Renewing(Option<String>),
    Refused { status: u16, words: String },
    Failed(String),
    Paced(String),
}

impl Problem {
    pub fn words(&self) -> String {
        match self {
            Problem::NotSignedIn => "Schwab is signed out: sign in on Setup".into(),
            Problem::Ended => "Schwab's weekly sign-in has ended: sign in again on Setup".into(),
            Problem::Renewing(None) => {
                "Schwab's access token is being renewed: try again in a few seconds".into()
            }
            Problem::Renewing(Some(w)) => {
                format!("Schwab's access token could not be renewed ({w}): press Test on Setup")
            }
            Problem::Refused { status, words } => format!("Schwab answered {status}: {words}"),
            Problem::Failed(w) | Problem::Paced(w) => w.clone(),
        }
    }

    pub fn signed_out(&self) -> bool {
        matches!(
            self,
            Problem::NotSignedIn | Problem::Ended | Problem::Renewing(Some(_))
        )
    }
}

pub(crate) fn bearer(
    root: &Path,
    now: DateTime<Utc>,
    margin: chrono::Duration,
) -> Result<(Zeroizing<String>, Scrub), Problem> {
    let t = keep::tokens(root).ok_or(Problem::NotSignedIn)?;
    if now >= t.refresh_until {
        return Err(Problem::Ended);
    }
    if t.access_until - now < margin {
        return Err(Problem::Renewing(keep::marks(root).renew_failed));
    }
    let mut s = Scrub::new();
    s.add(&t.access_token);
    s.add(&t.refresh_token);
    if let Some(a) = keep::app(root) {
        s.add(&a.id);
        s.add(&a.secret);
    }
    Ok((Zeroizing::new(format!("Bearer {}", t.access_token)), s))
}

pub fn signed_in(root: &Path, now: DateTime<Utc>) -> bool {
    keep::tokens(root).is_some_and(|t| now < t.refresh_until)
}

pub fn symbol_ok(s: &str) -> bool {
    (1..=12).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || ".-/$".contains(c))
}

pub struct Market<'a> {
    pub root: &'a Path,
    pub client: &'a Client,
    pub lanes: &'a Lanes,
}

fn num(v: &Value) -> Option<f64> {
    let x = v.as_f64()?;
    (x.is_finite() && x > -999.0).then_some(x)
}

/// A price: above zero, else none (Schwab sends 0 where there is no trade).
fn price(v: &Value) -> Option<f64> {
    num(v).filter(|x| *x > 0.0)
}

fn ms(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_f64().filter(|x| x.is_finite()).map(|x| x as i64))
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

impl Market<'_> {
    fn get(&self, lane: Lane, path_q: &str, now: DateTime<Utc>) -> Result<Value, Problem> {
        self.get_with(lane, path_q, now, chrono::Duration::seconds(60))
    }

    fn get_with(
        &self,
        lane: Lane,
        path_q: &str,
        now: DateTime<Utc>,
        margin: chrono::Duration,
    ) -> Result<Value, Problem> {
        let (auth, scrub) = bearer(self.root, now, margin)?;
        self.lanes.take(lane, Instant::now())?;
        let r = self
            .client
            .send(Req {
                method: "GET",
                url: format!("{BASE}{path_q}"),
                authorization: auth.to_string(),
                form: None,
                json: None,
                trade: None,
            })
            .map_err(|e| Problem::Failed(scrub.text(&e)))?;
        if r.status == 429 {
            self.lanes.cool(Instant::now(), now);
        }
        if !(200..300).contains(&r.status) {
            let words: String = scrub.text(r.body.trim()).chars().take(WORDS_MAX).collect();
            return Err(Problem::Refused {
                status: r.status,
                words,
            });
        }
        serde_json::from_str(&r.body)
            .map_err(|_| Problem::Failed("Schwab's answer was not JSON".into()))
    }

    pub fn quotes(
        &self,
        symbols: &[String],
        lane: Lane,
        now: DateTime<Utc>,
    ) -> Result<Vec<Quote>, Problem> {
        self.quotes_with(symbols, QUOTE_FIELDS, lane, now)
    }

    pub fn scanner_quotes(
        &self,
        symbols: &[String],
        lane: Lane,
        now: DateTime<Utc>,
    ) -> Result<Vec<Quote>, Problem> {
        self.quotes_with(symbols, SCANNER_QUOTE_FIELDS, lane, now)
    }

    fn quotes_with(
        &self,
        symbols: &[String],
        fields: &str,
        lane: Lane,
        now: DateTime<Utc>,
    ) -> Result<Vec<Quote>, Problem> {
        if symbols.is_empty() || symbols.len() > QUOTES_MAX || !symbols.iter().all(|s| symbol_ok(s))
        {
            return Err(Problem::Failed(format!(
                "1 to {QUOTES_MAX} symbols: letters, digits, . - / or $"
            )));
        }
        let v = self.get(lane, &quotes_query_with(symbols, fields), now)?;
        Ok(parse_quotes(&v))
    }

    pub fn movers(
        &self,
        index: &str,
        sort: &str,
        lane: Lane,
        now: DateTime<Utc>,
    ) -> Result<Vec<Mover>, Problem> {
        let ask = ScannerAsk::Movers {
            index: index.into(),
            sort: sort.into(),
            frequency: 0,
        };
        let q = scanner_query(&ask, now)
            .ok_or_else(|| Problem::Failed("not a movers list the scanner asks".into()))?;
        let v = self.get(lane, &q, now)?;
        Ok(parse_movers(&v))
    }

    pub fn option_quote(
        &self,
        symbol: &str,
        lane: Lane,
        now: DateTime<Utc>,
    ) -> Result<Option<Quote>, Problem> {
        let o = crate::trade::osi(symbol)
            .ok_or_else(|| Problem::Failed("not an option symbol".into()))?;
        let padded = o.symbol();
        let q = format!(
            "{QUOTES_PATH}?symbols={}&fields=quote&indicative=false",
            encode(&padded)
        );
        let want: String = padded.chars().filter(|c| *c != ' ').collect();
        Ok(parse_quotes(&self.get(lane, &q, now)?)
            .into_iter()
            .find(|x| x.symbol.chars().filter(|c| *c != ' ').collect::<String>() == want))
    }

    pub fn named(&self, symbol: &str, lane: Lane, now: DateTime<Utc>) -> Result<Named, Problem> {
        let (asked, underlying) = match crate::trade::osi(symbol) {
            Some(o) if symbol.contains(' ') || !symbol_ok(symbol) => {
                (o.symbol(), Some(o.underlying.clone()))
            }
            _ if symbol_ok(symbol) => (symbol.to_string(), None),
            _ => return Err(Problem::Failed("not a symbol Schwab can be asked".into())),
        };
        let mut list = vec![encode(&asked)];
        if let Some(u) = underlying.as_deref().filter(|u| symbol_ok(u)) {
            list.push(encode(u));
        }
        let q = format!(
            "{QUOTES_PATH}?symbols={}&fields={}&indicative=false",
            list.join("%2C"),
            encode(NAMED_FIELDS)
        );
        let v = self.get(lane, &q, now)?;
        Ok(parse_named(&v, &asked, underlying.as_deref()))
    }

    pub fn named_list(
        &self,
        symbols: &[String],
        lane: Lane,
        now: DateTime<Utc>,
    ) -> Result<Vec<Named>, Problem> {
        if symbols.is_empty() || symbols.len() > QUOTES_MAX || !symbols.iter().all(|s| symbol_ok(s))
        {
            return Err(Problem::Failed(format!(
                "1 to {QUOTES_MAX} symbols: letters, digits, . - / or $"
            )));
        }
        let list: Vec<String> = symbols.iter().map(|s| encode(s)).collect();
        let q = format!(
            "{QUOTES_PATH}?symbols={}&fields={}&indicative=false",
            list.join("%2C"),
            encode(NAMED_FIELDS)
        );
        let v = self.get(lane, &q, now)?;
        Ok(symbols.iter().map(|s| parse_named(&v, s, None)).collect())
    }

    pub fn bars(
        &self,
        symbol: &str,
        pair: Pair,
        ext: bool,
        lane: Lane,
        now: DateTime<Utc>,
    ) -> Result<Vec<Candle>, Problem> {
        if !symbol_ok(symbol) {
            return Err(Problem::Failed("not a symbol".into()));
        }
        let q = history_query(symbol, pair, ext, now).ok_or_else(|| {
            Problem::Failed("not a size and span this program asks Schwab".into())
        })?;
        let v = self.get(lane, &q, now)?;
        Ok(parse_candles(&v))
    }

    pub fn expirations(&self, symbol: &str, now: DateTime<Utc>) -> Result<Vec<Expiry>, Problem> {
        if !symbol_ok(symbol) {
            return Err(Problem::Failed("not a symbol".into()));
        }
        let v = self.get(
            Lane::Rest,
            &format!("{EXPIRATIONS_PATH}?symbol={}", encode(symbol)),
            now,
        )?;
        Ok(parse_expirations(&v))
    }

    pub fn chain(
        &self,
        symbol: &str,
        date: &str,
        keep: usize,
        lane: Lane,
        now: DateTime<Utc>,
    ) -> Result<Chain, Problem> {
        if !symbol_ok(symbol) || !date_ok(date) {
            return Err(Problem::Failed(
                "a symbol and an expiration date (YYYY-MM-DD)".into(),
            ));
        }
        let keep = keep.clamp(1, STRIKES_MAX);
        let v = self.get(lane, &chain_query(symbol, date, keep), now)?;
        Ok(parse_chain(&v, date, keep))
    }

    pub fn hours(&self, date: &str, now: DateTime<Utc>) -> Result<Option<Hours>, Problem> {
        if !date_ok(date) {
            return Err(Problem::Failed("a date, YYYY-MM-DD".into()));
        }
        let v = self.get(Lane::Rest, &hours_query(date), now)?;
        Ok(parse_hours(&v))
    }
}

pub fn date_ok(d: &str) -> bool {
    chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok() && d.len() == 10
}

pub fn quotes_query_with(symbols: &[String], fields: &str) -> String {
    let list: Vec<String> = symbols.iter().map(|s| encode(s)).collect();
    format!(
        "{QUOTES_PATH}?symbols={}&fields={}&indicative=false",
        list.join("%2C"),
        encode(fields)
    )
}

pub fn chain_query(symbol: &str, date: &str, keep: usize) -> String {
    format!(
        "{CHAINS_PATH}?symbol={}&contractType=ALL&strikeCount={}&includeUnderlyingQuote=true&strategy=SINGLE&fromDate={date}&toDate={date}",
        encode(symbol),
        keep.max(1)
    )
}

pub fn hours_query(date: &str) -> String {
    format!("{HOURS_PATH}?markets=equity&date={date}")
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Quote {
    pub symbol: String,
    pub last: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub bid_size: Option<f64>,
    pub ask_size: Option<f64>,
    pub mark: Option<f64>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub week52_high: Option<f64>,
    pub week52_low: Option<f64>,
    pub prev_close: Option<f64>,
    pub volume: Option<f64>,
    pub net_change: Option<f64>,
    pub net_pct: Option<f64>,
    pub quote_time: Option<i64>,
    pub trade_time: Option<i64>,
    pub regular_last: Option<f64>,
    pub regular_time: Option<i64>,
    pub realtime: Option<bool>,
    pub quote_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exchange: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_sub_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fundamental: Option<Fundamental>,
}

pub fn parse_quotes(v: &Value) -> Vec<Quote> {
    let Some(o) = v.as_object() else {
        return Vec::new();
    };
    o.iter().filter_map(|(k, e)| quote_of(k, e)).collect()
}

fn quote_of(k: &str, e: &Value) -> Option<Quote> {
    let q = &e["quote"];
    if !q.is_object() {
        return None;
    }
    let r = &e["regular"];
    let ext = &e["extended"];
    let q_time = ms(&q["tradeTime"]).max(ms(&q["quoteTime"]));
    let ext_time = ms(&ext["tradeTime"]).max(ms(&ext["quoteTime"]));
    let use_ext = ext.is_object()
        && ext_time.is_some()
        && q_time.is_none_or(|qt| ext_time.unwrap() > qt)
        && (price(&ext["lastPrice"]).is_some()
            || price(&ext["bidPrice"]).is_some()
            || price(&ext["askPrice"]).is_some());
    Some(Quote {
        symbol: text(&e["symbol"]).unwrap_or_else(|| k.to_string()),
        last: if use_ext {
            price(&ext["lastPrice"]).or_else(|| price(&q["lastPrice"]))
        } else {
            price(&q["lastPrice"])
        },
        bid: if use_ext {
            price(&ext["bidPrice"]).or_else(|| price(&q["bidPrice"]))
        } else {
            price(&q["bidPrice"])
        },
        ask: if use_ext {
            price(&ext["askPrice"]).or_else(|| price(&q["askPrice"]))
        } else {
            price(&q["askPrice"])
        },
        bid_size: if use_ext {
            num(&ext["bidSize"]).or_else(|| num(&q["bidSize"]))
        } else {
            num(&q["bidSize"])
        },
        ask_size: if use_ext {
            num(&ext["askSize"]).or_else(|| num(&q["askSize"]))
        } else {
            num(&q["askSize"])
        },
        mark: if use_ext {
            price(&ext["mark"]).or_else(|| price(&q["mark"]))
        } else {
            price(&q["mark"])
        },
        open: price(&q["openPrice"]),
        high: price(&q["highPrice"]),
        low: price(&q["lowPrice"]),
        week52_high: price(&q["52WeekHigh"]),
        week52_low: price(&q["52WeekLow"]),
        prev_close: price(&q["closePrice"]),
        volume: num(&q["totalVolume"]),
        net_change: num(&q["netChange"]),
        net_pct: num(&q["netPercentChange"]),
        quote_time: if use_ext {
            ms(&ext["quoteTime"]).or_else(|| ms(&q["quoteTime"]))
        } else {
            ms(&q["quoteTime"])
        },
        trade_time: if use_ext {
            ms(&ext["tradeTime"]).or_else(|| ms(&q["tradeTime"]))
        } else {
            ms(&q["tradeTime"])
        },
        regular_last: price(&r["regularMarketLastPrice"]),
        regular_time: ms(&r["regularMarketTradeTime"]),
        realtime: e["realtime"].as_bool(),
        quote_type: text(&e["quoteType"]),
        exchange: words_of(&e["reference"]["exchangeName"])
            .or_else(|| words_of(&e["reference"]["exchange"])),
        asset_sub_type: words_of(&e["assetSubType"]),
        fundamental: e["fundamental"]
            .is_object()
            .then(|| parse_one_fundamental(Some(k), e))
            .flatten(),
    })
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Named {
    pub symbol: String,
    pub known: bool,
    pub invalid: bool,
    pub quote: Option<Quote>,
    pub name: Option<String>,
    pub exchange: Option<String>,
    pub main_type: Option<String>,
    pub sub_type: Option<String>,
    pub underlying: Option<String>,
    pub underlying_name: Option<String>,
}

fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn entry<'a>(o: &'a serde_json::Map<String, Value>, want: &str) -> Option<(&'a String, &'a Value)> {
    let w = squeeze(want);
    o.iter()
        .find(|(k, e)| squeeze(k) == w || text(&e["symbol"]).is_some_and(|s| squeeze(&s) == w))
}

pub const NAME_MAX: usize = 80;

fn words_of(v: &Value) -> Option<String> {
    let clean = text(v)?
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let cut: String = clean.chars().take(NAME_MAX).collect();
    let said = if cut.len() < clean.len() {
        format!("{}…", cut.trim_end())
    } else {
        cut
    };
    Some(said).filter(|s| !s.is_empty())
}

pub fn parse_named(v: &Value, symbol: &str, underlying: Option<&str>) -> Named {
    let mut n = Named {
        symbol: symbol.to_string(),
        underlying: underlying.map(str::to_string),
        ..Default::default()
    };
    let Some(o) = v.as_object() else {
        return n;
    };
    let want = squeeze(symbol);
    n.invalid = v["errors"]["invalidSymbols"].as_array().is_some_and(|l| {
        l.iter()
            .any(|s| s.as_str().is_some_and(|s| squeeze(s) == want))
    });
    if let Some((k, e)) = entry(o, symbol) {
        let r = &e["reference"];
        n.known = true;
        n.quote = quote_of(k, e);
        n.name = words_of(&r["description"]);
        n.exchange = words_of(&r["exchangeName"]).or_else(|| words_of(&r["exchange"]));
        n.main_type = words_of(&e["assetMainType"]);
        n.sub_type = words_of(&e["assetSubType"]);
    }
    if let Some((_, e)) = underlying.and_then(|u| entry(o, u)) {
        n.underlying_name = words_of(&e["reference"]["description"]);
    }
    n
}

pub fn kind_words(main: Option<&str>, sub: Option<&str>) -> Option<String> {
    let w = match (main?, sub.unwrap_or("")) {
        ("EQUITY", "ETF") => "ETF",
        ("EQUITY", "ETN") => "Exchange-traded note",
        ("EQUITY", "CEF") => "Closed-end fund",
        ("EQUITY", "ADR" | "GDR") => "Stock (depositary receipt)",
        ("EQUITY", "PRF") => "Preferred stock",
        ("EQUITY", "WAR") => "Warrant",
        ("EQUITY", "RGT") => "Right",
        ("EQUITY", "UIT") => "Unit trust",
        ("EQUITY", _) => "Stock",
        ("MUTUAL_FUND", "MMF") => "Money market fund",
        ("MUTUAL_FUND", _) => "Mutual fund",
        ("OPTION", _) => "Option",
        ("INDEX", _) => "Index",
        ("FUTURE", _) => "Future",
        ("FUTURE_OPTION", _) => "Option on a future",
        ("FOREX", _) => "Currency",
        ("BOND", _) => "Bond",
        (other, _) => return Some(other.replace('_', " ").to_lowercase()),
    };
    Some(w.to_string())
}

impl Named {
    pub fn words(&self) -> String {
        let name = if self.main_type.as_deref() == Some("OPTION") || self.underlying.is_some() {
            self.underlying_name
                .as_ref()
                .map(|u| format!("on {u}"))
                .or_else(|| self.name.clone())
        } else {
            self.name.clone()
        };
        [
            name,
            kind_words(self.main_type.as_deref(), self.sub_type.as_deref()),
            self.exchange.clone(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct Pair {
    pub size: &'static str,
    pub span: &'static str,
}

const fn p(size: &'static str, span: &'static str) -> Pair {
    Pair { size, span }
}

pub const PAIRS: &[Pair] = &[
    p("1m", "1 D"),
    p("5m", "1 D"),
    p("10m", "1 D"),
    p("15m", "1 D"),
    p("30m", "1 D"),
    p("1m", "5 D"),
    p("5m", "5 D"),
    p("10m", "5 D"),
    p("15m", "5 D"),
    p("30m", "5 D"),
    p("15m", "1 M"),
    p("30m", "1 M"),
    p("1d", "1 M"),
    p("1d", "3 M"),
    p("1d", "6 M"),
    p("1d", "1 Y"),
    p("1d", "5 Y"),
    p("1d", "10 Y"),
];

pub const SAFE: &[Pair] = &[p("1d", "1 M")];

pub const EXT_PROBE: Pair = p("5m", "1 D");

pub fn pair(size: &str, span: &str) -> Option<Pair> {
    PAIRS
        .iter()
        .find(|x| x.size == size && x.span == span)
        .copied()
}

pub fn intraday(size: &str) -> bool {
    size != "1d"
}

pub fn size_secs(size: &str) -> Option<i64> {
    let m: i64 = size.strip_suffix('m')?.parse().ok()?;
    Some(m * 60)
}

fn span_days(span: &str) -> Option<i64> {
    Some(match span {
        "1 D" => 1,
        "5 D" => 7,
        "1 M" => 31,
        "3 M" => 92,
        "6 M" => 183,
        "1 Y" => 366,
        "5 Y" => 1827,
        "10 Y" => 3653,
        _ => return None,
    })
}

fn min_count(pr: Pair) -> i64 {
    match size_secs(pr.size) {
        Some(s) => match pr.span {
            "1 D" => 1,
            "5 D" => 210 * 60 / s / 2 * 3,
            _ => 210 * 60 / s / 2 * 15,
        },
        None => span_days(pr.span).map_or(1, |d| d * 252 / 365 * 2 / 3),
    }
}

pub fn sane(r: &Value, written: DateTime<Utc>) -> Result<Pair, String> {
    let (Some(size), Some(span)) = (r["size"].as_str(), r["span"].as_str()) else {
        return Err("no size or span".into());
    };
    let pr = pair(size, span).ok_or("not a pair this program asks")?;
    if r["answered"] != true {
        return Err("not answered".into());
    }
    let count = r["count"].as_i64().unwrap_or(0);
    if count < min_count(pr) {
        return Err(format!("{count} bars, under {}", min_count(pr)));
    }
    let at = |k: &str| {
        r[k].as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc))
    };
    let (Some(first), Some(last)) = (at("first"), at("last")) else {
        return Err("no first and last bar times".into());
    };
    let days = span_days(span).unwrap_or(1);
    let behind = if intraday(size) { 5 } else { 10 };
    if first > last
        || last > written + chrono::Duration::days(1)
        || written - last > chrono::Duration::days(behind)
    {
        return Err("the last bar is not near the run".into());
    }
    if last - first < chrono::Duration::days(days / 2)
        || written - first > chrono::Duration::days(days * 8 / 5 + 5)
    {
        return Err("the bars do not cover the span".into());
    }
    if count >= 2 {
        let step = r["min_step_secs"].as_i64().ok_or("no bar step")?;
        let ok = match size_secs(size) {
            Some(s) => step == s,
            None => step >= 20 * 3600,
        };
        if !ok {
            return Err(format!("bars {step} s apart, not the size asked"));
        }
    }
    Ok(pr)
}

/// The price history request for a pair. Bars inside the day are asked up
/// to now (without an end Schwab stops at the last session's close); day
/// bars are asked as the Test asks them, today's bar coming from a quote.
pub fn history_query(symbol: &str, pr: Pair, ext: bool, now: DateTime<Utc>) -> Option<String> {
    pair(pr.size, pr.span)?;
    let head = format!("{PRICE_HISTORY_PATH}?symbol={}&", encode(symbol));
    if !intraday(pr.size) {
        let q = match pr.span {
            "1 M" => crate::reads::HISTORY_QUERY,
            "3 M" => "periodType=month&period=3&frequencyType=daily&frequency=1",
            "6 M" => "periodType=month&period=6&frequencyType=daily&frequency=1",
            "1 Y" => "periodType=year&period=1&frequencyType=daily&frequency=1",
            "5 Y" => "periodType=year&period=5&frequencyType=daily&frequency=1",
            "10 Y" => "periodType=year&period=10&frequencyType=daily&frequency=1",
            _ => return None,
        };
        return Some(format!("{head}{q}"));
    }
    let freq = pr.size.trim_end_matches('m');
    let end = now.timestamp_millis();
    let span = match pr.span {
        "1 D" => "periodType=day&period=1".to_string(),
        "5 D" => "periodType=day&period=5".to_string(),
        "1 M" => format!(
            "periodType=day&startDate={}",
            (now - chrono::Duration::days(31)).timestamp_millis()
        ),
        _ => return None,
    };
    Some(format!(
        "{head}{span}&frequencyType=minute&frequency={freq}&endDate={end}&needExtendedHoursData={ext}"
    ))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Candle {
    pub at_ms: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

pub fn parse_candles(v: &Value) -> Vec<Candle> {
    let mut out: Vec<Candle> = v["candles"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    Some(Candle {
                        at_ms: ms(&c["datetime"])?,
                        open: price(&c["open"])?,
                        high: price(&c["high"])?,
                        low: price(&c["low"])?,
                        close: price(&c["close"])?,
                        volume: num(&c["volume"]).unwrap_or(0.0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|c| c.at_ms);
    out.dedup_by_key(|c| c.at_ms);
    out
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Expiry {
    pub date: String,
    pub days: Option<i64>,
    pub kind: Option<String>,
    pub standard: Option<bool>,
}

pub fn parse_expirations(v: &Value) -> Vec<Expiry> {
    let mut out: Vec<Expiry> = v["expirationList"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let d = text(&e["expirationDate"]).or_else(|| text(&e["expiration"]))?;
                    let d: String = d.chars().take(10).collect();
                    date_ok(&d).then(|| Expiry {
                        date: d,
                        days: ms(&e["daysToExpiration"]),
                        kind: text(&e["expirationType"]),
                        standard: e["standard"].as_bool(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.date.cmp(&b.date));
    out.dedup_by(|a, b| a.date == b.date);
    out
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Contract {
    pub symbol: String,
    pub root: Option<String>,
    pub description: Option<String>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    pub mark: Option<f64>,
    pub bid_size: Option<f64>,
    pub ask_size: Option<f64>,
    pub volume: Option<f64>,
    pub open_interest: Option<f64>,
    pub iv: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    pub theta: Option<f64>,
    pub vega: Option<f64>,
    pub rho: Option<f64>,
    pub in_the_money: Option<bool>,
    pub strike: f64,
    pub expiration: Option<String>,
    pub days: Option<i64>,
    pub multiplier: Option<f64>,
    pub net_change: Option<f64>,
    pub pct_change: Option<f64>,
    pub theo: Option<f64>,
    pub time_value: Option<f64>,
    pub intrinsic: Option<f64>,
    pub quote_time: Option<i64>,
    pub trade_time: Option<i64>,
    pub non_standard: Option<bool>,
    pub expiration_type: Option<String>,
    pub settlement: Option<String>,
}

fn contract(c: &Value, strike: f64) -> Option<Contract> {
    let sym = text(&c["symbol"])?;
    let pick = |a: &str, b: &str| price(&c[a]).or_else(|| price(&c[b]));
    let flag = |a: &str, b: &str| c[a].as_bool().or_else(|| c[b].as_bool());
    let root = sym
        .get(..6.min(sym.len()))
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty());
    Some(Contract {
        symbol: sym,
        root,
        description: text(&c["description"]),
        bid: pick("bid", "bidPrice"),
        ask: pick("ask", "askPrice"),
        last: pick("last", "lastPrice"),
        mark: pick("mark", "markPrice"),
        bid_size: num(&c["bidSize"]),
        ask_size: num(&c["askSize"]),
        volume: num(&c["totalVolume"]),
        open_interest: num(&c["openInterest"]),
        iv: num(&c["volatility"]),
        delta: num(&c["delta"]),
        gamma: num(&c["gamma"]),
        theta: num(&c["theta"]),
        vega: num(&c["vega"]),
        rho: num(&c["rho"]),
        in_the_money: flag("inTheMoney", "isInTheMoney"),
        strike: num(&c["strikePrice"]).unwrap_or(strike),
        expiration: text(&c["expirationDate"]).map(|d| d.chars().take(10).collect()),
        days: ms(&c["daysToExpiration"]),
        multiplier: num(&c["multiplier"]),
        net_change: num(&c["netChange"]),
        pct_change: num(&c["percentChange"]),
        theo: num(&c["theoreticalOptionValue"]),
        time_value: num(&c["timeValue"]),
        intrinsic: num(&c["intrinsicValue"]),
        quote_time: ms(&c["quoteTimeInLong"]),
        trade_time: ms(&c["tradeTimeInLong"]),
        non_standard: flag("nonStandard", "isNonStandard"),
        expiration_type: text(&c["expirationType"]),
        settlement: text(&c["settlementType"]),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ChainRow {
    pub strike: f64,
    pub call: Option<Contract>,
    pub put: Option<Contract>,
    pub call_others: Vec<Contract>,
    pub put_others: Vec<Contract>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Chain {
    pub symbol: String,
    pub expiration: String,
    pub underlying_price: Option<f64>,
    pub underlying_last: Option<f64>,
    pub underlying_bid: Option<f64>,
    pub underlying_ask: Option<f64>,
    pub underlying_time: Option<i64>,
    pub delayed: Option<bool>,
    pub rows: Vec<ChainRow>,
    pub strikes_sent: usize,
}

pub fn parse_chain(v: &Value, date: &str, keep: usize) -> Chain {
    let mut rows: Vec<ChainRow> = Vec::new();
    for (side, map) in [("C", &v["callExpDateMap"]), ("P", &v["putExpDateMap"])] {
        let Some(m) = map.as_object() else { continue };
        for (exp, strikes) in m {
            if !exp.starts_with(date) {
                continue;
            }
            let Some(strikes) = strikes.as_object() else {
                continue;
            };
            for (k, list) in strikes {
                let Ok(strike) = k.parse::<f64>() else {
                    continue;
                };
                let mut all: Vec<Contract> = list
                    .as_array()
                    .map(|a| a.iter().filter_map(|c| contract(c, strike)).collect())
                    .unwrap_or_default();
                let Some(first) = all.first() else { continue };
                let at = first.strike;
                if let Some(s) = all.iter().position(|c| c.non_standard != Some(true))
                    && s > 0
                {
                    let c = all.remove(s);
                    all.insert(0, c);
                }
                let i = match rows.iter().position(|r| (r.strike - at).abs() < 1e-9) {
                    Some(i) => i,
                    None => {
                        rows.push(ChainRow {
                            strike: at,
                            ..Default::default()
                        });
                        rows.len() - 1
                    }
                };
                let lead = all.remove(0);
                if side == "C" {
                    rows[i].call = Some(lead);
                    rows[i].call_others = all;
                } else {
                    rows[i].put = Some(lead);
                    rows[i].put_others = all;
                }
            }
        }
    }
    let u = &v["underlying"];
    let px = price(&v["underlyingPrice"])
        .or_else(|| price(&u["mark"]))
        .or_else(|| price(&u["last"]));
    let sent = rows.len();
    if let Some(px) = px {
        rows.sort_by(|a, b| (a.strike - px).abs().total_cmp(&(b.strike - px).abs()));
    }
    rows.truncate(keep);
    rows.sort_by(|a, b| a.strike.total_cmp(&b.strike));
    Chain {
        symbol: text(&v["symbol"]).unwrap_or_default(),
        expiration: date.to_string(),
        underlying_price: px,
        underlying_last: price(&u["last"]),
        underlying_bid: price(&u["bid"]),
        underlying_ask: price(&u["ask"]),
        underlying_time: ms(&u["quoteTime"]),
        delayed: v["isDelayed"].as_bool().or_else(|| u["delayed"].as_bool()),
        rows,
        strikes_sent: sent,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Hours {
    pub open: Option<bool>,
    pub pre: Option<(String, String)>,
    pub regular: Option<(String, String)>,
    pub post: Option<(String, String)>,
}

pub fn parse_hours(v: &Value) -> Option<Hours> {
    let eq = v["equity"].as_object()?;
    let h = eq.get("EQ").or_else(|| eq.values().next())?;
    let span = |k: &str| {
        let s = h["sessionHours"][k].as_array()?.first()?;
        Some((text(&s["start"])?, text(&s["end"])?))
    };
    Some(Hours {
        open: h["isOpen"].as_bool(),
        pre: span("preMarket"),
        regular: span("regularMarket"),
        post: span("postMarket"),
    })
}

pub const PROBE_PAUSE: Duration = Duration::from_secs(4);
pub const PROBE_HEADSTART: Duration = Duration::from_secs(60);
const PROBE_MARKER_FRESH: Duration = Duration::from_secs(90);
pub const PROBE_MARGIN: chrono::Duration = chrono::Duration::minutes(2);
pub const PROBE_SYMBOLS: [&str; 2] = ["SPY", "QQQ"];
pub const PROBE_QUOTE_SYMBOLS: [&str; 5] = ["SPY", "QQQ", "SCHB", "SWPPX", "$SPX"];
pub const PROBE_QUOTE_FIELDS: &str = "quote,regular,extended,reference";

fn probe_types(v: &Value, symbols: &[&str]) -> (Map<String, Value>, Vec<String>) {
    let mut each = Map::new();
    let mut lines = Vec::new();
    for s in symbols {
        let e = v.as_object().and_then(|o| entry(o, s)).map(|(_, e)| e);
        let Some(e) = e else {
            each.insert(s.to_string(), json!({"entry": false}));
            lines.push(format!("{s}: no entry in Schwab's answer"));
            continue;
        };
        let main = words_of(&e["assetMainType"]);
        let sub = words_of(&e["assetSubType"]);
        let exch = words_of(&e["reference"]["exchangeName"]);
        lines.push(format!(
            "{s}: {} / {} / {}",
            main.as_deref().unwrap_or("(no assetMainType)"),
            sub.as_deref().unwrap_or("(no assetSubType)"),
            exch.as_deref().unwrap_or("(no exchangeName)")
        ));
        each.insert(
            s.to_string(),
            json!({"entry": true, "assetMainType": main, "assetSubType": sub, "exchangeName": exch}),
        );
    }
    (each, lines)
}

fn iso(ms: Option<i64>) -> Value {
    ms.and_then(DateTime::<Utc>::from_timestamp_millis)
        .map_or(Value::Null, |t| json!(t.to_rfc3339()))
}

pub fn probe(
    root: &Path,
    client: &Client,
    ny_date: &str,
    clock: &dyn Fn() -> DateTime<Utc>,
    wait: &dyn Fn(Duration),
    say: &mut dyn FnMut(&str),
    nudge: Option<&dyn Fn() -> bool>,
) -> Value {
    let lanes = Lanes::default();
    let m = Market {
        root,
        client,
        lanes: &lanes,
    };
    let mut rows: Vec<Value> = Vec::new();
    let mut first = true;
    let marker = probe_marker(root);
    let mut ask = |path_q: &str| -> (Result<Value, Problem>, f64) {
        if std::mem::take(&mut first) {
            let _ = std::fs::create_dir_all(probe_dir(root));
            let _ = std::fs::write(&marker, clock().to_rfc3339());
            wait(PROBE_HEADSTART);
        } else if lanes.cooling(Instant::now()).is_some() {
            wait(COOL_FIRST);
        } else {
            wait(PROBE_PAUSE);
        }
        let _ = std::fs::write(&marker, clock().to_rfc3339());
        let at = clock();
        if keep::tokens(root).is_some_and(|t| t.access_until - at < auth::DUE) {
            let f = auth::Fresh {
                nudge,
                wait: auth::HELPER_WAIT,
                helper_refused: false,
                retry: false,
            };
            if let auth::Kept::Ended(_) = auth::keep_fresh(root, client, at, &f) {
                return (Err(Problem::Ended), 0.0);
            }
        }
        let t0 = Instant::now();
        let r = m.get_with(Lane::Probe, path_q, clock(), PROBE_MARGIN);
        (r, t0.elapsed().as_secs_f64())
    };
    let sym = PROBE_SYMBOLS[0];
    let bar_rows: Vec<(Pair, bool)> = PAIRS
        .iter()
        .map(|p| (*p, false))
        .chain(std::iter::once((EXT_PROBE, true)))
        .collect();
    let mut stop: Option<Problem> = None;
    for (pr, ext) in bar_rows {
        let mut row =
            json!({"asked": "bars", "symbol": sym, "size": pr.size, "span": pr.span, "ext": ext});
        if let Some(s) = &stop {
            row["answered"] = json!(false);
            row["not_asked"] = json!(s.words());
            rows.push(row);
            continue;
        }
        let q = history_query(sym, pr, ext, clock()).unwrap_or_default();
        let (r, secs) = ask(&q);
        row["secs"] = json!((secs * 100.0).round() / 100.0);
        match r {
            Ok(v) => {
                let c = parse_candles(&v);
                row["answered"] = json!(!c.is_empty());
                row["count"] = json!(c.len());
                row["first"] = iso(c.first().map(|c| c.at_ms));
                row["last"] = iso(c.last().map(|c| c.at_ms));
                row["min_step_secs"] =
                    json!(c.windows(2).map(|w| (w[1].at_ms - w[0].at_ms) / 1000).min());
                if let (Some(m), Some(b)) = (size_secs(pr.size), c.first()) {
                    row["on_clock"] = json!((b.at_ms / 1000) % m == 0);
                }
                if ext {
                    let pre_or_post = c.iter().any(|c| outside_session_utc(c.at_ms));
                    row["outside_session_bars"] = json!(pre_or_post);
                }
                row["shape"] = shape(&v);
            }
            Err(e) => {
                if matches!(
                    e,
                    Problem::NotSignedIn | Problem::Ended | Problem::Renewing(_)
                ) {
                    stop = Some(e.clone());
                }
                refused(&mut row, &e);
            }
        }
        say(&probe_line(&row));
        rows.push(row);
    }
    let mut row =
        json!({"asked": "quotes", "symbols": PROBE_QUOTE_SYMBOLS, "fields": PROBE_QUOTE_FIELDS});
    let mut type_lines = Vec::new();
    if let Some(s) = &stop {
        row["answered"] = json!(false);
        row["not_asked"] = json!(s.words());
    } else {
        let list: Vec<String> = PROBE_QUOTE_SYMBOLS.iter().map(|s| encode(s)).collect();
        let (r, secs) = ask(&format!(
            "{QUOTES_PATH}?symbols={}&fields={}&indicative=false",
            list.join("%2C"),
            encode(PROBE_QUOTE_FIELDS)
        ));
        row["secs"] = json!((secs * 100.0).round() / 100.0);
        match r {
            Ok(v) => {
                let qs = parse_quotes(&v);
                row["answered"] = json!(!qs.is_empty());
                row["count"] = json!(qs.len());
                let mut rt = Map::new();
                for q in &qs {
                    rt.insert(
                        q.symbol.clone(),
                        json!({"realtime": q.realtime, "quote_time": iso(q.quote_time), "trade_time": iso(q.trade_time), "quote_type_given": q.quote_type.is_some()}),
                    );
                }
                row["each"] = Value::Object(rt);
                let (types, lines) = probe_types(&v, &PROBE_QUOTE_SYMBOLS);
                row["types"] = Value::Object(types);
                type_lines = lines;
                row["shape"] = shape(&v);
            }
            Err(e) => refused(&mut row, &e),
        }
    }
    say(&probe_line(&row));
    for l in &type_lines {
        say(l);
    }
    rows.push(row);

    let mut nearest: Option<String> = None;
    let mut row = json!({"asked": "expirations", "symbol": sym});
    if let Some(s) = &stop {
        row["answered"] = json!(false);
        row["not_asked"] = json!(s.words());
    } else {
        let (r, secs) = ask(&format!("{EXPIRATIONS_PATH}?symbol={sym}"));
        row["secs"] = json!((secs * 100.0).round() / 100.0);
        match r {
            Ok(v) => {
                let list = parse_expirations(&v);
                row["answered"] = json!(!list.is_empty());
                row["count"] = json!(list.len());
                let ahead: Vec<&Expiry> =
                    list.iter().filter(|e| e.date.as_str() >= ny_date).collect();
                row["first"] = json!(ahead.first().map(|e| e.date.clone()));
                row["last"] = json!(list.last().map(|e| e.date.clone()));
                nearest = ahead.first().map(|e| e.date.clone());
                row["shape"] = shape(&v);
            }
            Err(e) => refused(&mut row, &e),
        }
    }
    say(&probe_line(&row));
    rows.push(row);

    let mut row = json!({"asked": "chain", "symbol": sym, "strikes_asked": 4});
    match (&stop, &nearest) {
        (Some(s), _) => {
            row["answered"] = json!(false);
            row["not_asked"] = json!(s.words());
        }
        (None, None) => {
            row["answered"] = json!(false);
            row["not_asked"] = json!("no expiration from the list to ask for");
        }
        (None, Some(d)) => {
            row["expiration"] = json!(d);
            let (r, secs) = ask(&chain_query(sym, d, 4));
            row["secs"] = json!((secs * 100.0).round() / 100.0);
            match r {
                Ok(v) => {
                    let c = parse_chain(&v, d, STRIKES_MAX);
                    let contracts = c
                        .rows
                        .iter()
                        .map(|r| r.call.is_some() as usize + r.put.is_some() as usize)
                        .sum::<usize>();
                    row["answered"] = json!(contracts > 0);
                    row["strikes"] = json!(c.strikes_sent);
                    row["contracts"] = json!(contracts);
                    row["greeks_given"] = json!(
                        c.rows
                            .iter()
                            .any(|r| r.call.as_ref().is_some_and(|x| x.delta.is_some()))
                    );
                    row["quote_time"] = iso(c.underlying_time);
                    row["shape"] = shape(&v);
                }
                Err(e) => refused(&mut row, &e),
            }
        }
    }
    say(&probe_line(&row));
    rows.push(row);

    let mut row = json!({"asked": "hours", "date": ny_date});
    if let Some(s) = &stop {
        row["answered"] = json!(false);
        row["not_asked"] = json!(s.words());
    } else {
        let (r, secs) = ask(&hours_query(ny_date));
        row["secs"] = json!((secs * 100.0).round() / 100.0);
        match r {
            Ok(v) => {
                let h = parse_hours(&v);
                row["answered"] = json!(h.is_some());
                if let Some(h) = &h {
                    row["sessions"] = json!({
                        "pre": h.pre.is_some(), "regular": h.regular.is_some(), "post": h.post.is_some(),
                    });
                    row["regular"] = json!(h.regular);
                    row["pre"] = json!(h.pre);
                    row["post"] = json!(h.post);
                }
                row["shape"] = shape(&v);
            }
            Err(e) => refused(&mut row, &e),
        }
    }
    say(&probe_line(&row));
    rows.push(row);
    let _ = std::fs::remove_file(&marker);

    json!({
        "written": clock().to_rfc3339(),
        "ny_date": ny_date,
        "pause_secs": PROBE_PAUSE.as_secs(),
        "rows": rows,
    })
}

fn outside_session_utc(at_ms: i64) -> bool {
    use chrono::Timelike as _;
    DateTime::<Utc>::from_timestamp_millis(at_ms).is_some_and(|t| {
        let m = t.hour() * 60 + t.minute();
        !(13 * 60 + 30..21 * 60).contains(&m)
    })
}

fn refused(row: &mut Value, e: &Problem) {
    row["answered"] = json!(false);
    if let Problem::Refused { status, .. } = e {
        row["status"] = json!(status);
    }
    row["words"] = json!(e.words());
}

pub fn probe_line(r: &Value) -> String {
    let what = match r["asked"].as_str() {
        Some("bars") => format!(
            "bars {} over {}{}",
            r["size"].as_str().unwrap_or(""),
            r["span"].as_str().unwrap_or(""),
            if r["ext"] == true {
                " (outside hours too)"
            } else {
                ""
            }
        ),
        Some(a) => a.to_string(),
        None => "?".into(),
    };
    if r["answered"] == true {
        let count = r["count"]
            .as_u64()
            .or_else(|| r["contracts"].as_u64())
            .map(|n| format!(" {n}"))
            .unwrap_or_default();
        format!(
            "{what}: answered{count}{}{}",
            r["first"]
                .as_str()
                .map(|f| format!(", first {f}"))
                .unwrap_or_default(),
            r["last"]
                .as_str()
                .map(|f| format!(", last {f}"))
                .unwrap_or_default()
        )
    } else {
        let w = r["words"]
            .as_str()
            .or_else(|| r["not_asked"].as_str())
            .unwrap_or("nothing came back");
        format!("{what}: NOT answered: {w}")
    }
}

pub fn probe_dir(root: &Path) -> PathBuf {
    root.join("logs").join("schwab")
}

pub fn probe_marker(root: &Path) -> PathBuf {
    probe_dir(root).join("probe.running")
}

pub fn probe_running(root: &Path) -> bool {
    std::fs::metadata(probe_marker(root))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < PROBE_MARKER_FRESH)
}

pub fn write_probe(root: &Path, ny_date: &str, v: &Value) -> Result<PathBuf, String> {
    let dir = probe_dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("logs/schwab could not be made: {e}"))?;
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    for n in 1..1000 {
        let name = if n == 1 {
            format!("probe-{ny_date}.json")
        } else {
            format!("probe-{ny_date}-{n}.json")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                use std::io::Write as _;
                f.write_all(text.as_bytes())
                    .map_err(|e| format!("the probe file could not be written: {e}"))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("the probe file could not be written: {e}")),
        }
    }
    Err("a thousand probe files for one day; none more written".into())
}

pub const MOVERS_PATH: &str = "/marketdata/v1/movers/";
pub const INSTRUMENTS_PATH: &str = "/marketdata/v1/instruments";
pub const SCANNER_PROBE_QUOTES_MAX: usize = 500;
pub const SCANNER_PROBE_QUOTE_FIELDS: &str = "quote,regular,extended,fundamental,reference";

#[derive(Debug, Clone, PartialEq)]
pub enum ScannerAsk {
    Movers {
        index: String,
        sort: String,
        frequency: u32,
    },
    Fundamentals(Vec<String>),
    Quotes(Vec<String>),
    MinuteExt(String),
}

pub fn scanner_query(a: &ScannerAsk, now: DateTime<Utc>) -> Option<String> {
    let list_ok = |l: &[String], most: usize| {
        !l.is_empty() && l.len() <= most && l.iter().all(|s| symbol_ok(s))
    };
    match a {
        ScannerAsk::Movers {
            index,
            sort,
            frequency,
        } => {
            let index_ok = symbol_ok(index) || index.chars().all(|c| c.is_ascii_uppercase() || c == '_');
            let sort_ok = ["VOLUME", "TRADES", "PERCENT_CHANGE_UP", "PERCENT_CHANGE_DOWN"]
                .contains(&sort.as_str());
            (index_ok && sort_ok && [0, 1, 5, 10, 30, 60].contains(frequency)).then(|| {
                format!(
                    "{MOVERS_PATH}{}?sort={sort}&frequency={frequency}",
                    encode(index)
                )
            })
        }
        ScannerAsk::Fundamentals(l) => list_ok(l, QUOTES_MAX).then(|| {
            let list: Vec<String> = l.iter().map(|s| encode(s)).collect();
            format!(
                "{INSTRUMENTS_PATH}?symbol={}&projection=fundamental",
                list.join("%2C")
            )
        }),
        ScannerAsk::Quotes(l) => list_ok(l, SCANNER_PROBE_QUOTES_MAX).then(|| {
            let list: Vec<String> = l.iter().map(|s| encode(s)).collect();
            format!(
                "{QUOTES_PATH}?symbols={}&fields={}&indicative=false",
                list.join("%2C"),
                encode(SCANNER_PROBE_QUOTE_FIELDS)
            )
        }),
        ScannerAsk::MinuteExt(s) => symbol_ok(s).then(|| {
            format!(
                "{PRICE_HISTORY_PATH}?symbol={}&periodType=day&period=1&frequencyType=minute&frequency=1&endDate={}&needExtendedHoursData=true",
                encode(s),
                now.timestamp_millis()
            )
        }),
    }
}

/// One row of Schwab's movers list. The percent is worked out from the
/// last price and the net change, never read from `netPercentChange`
/// (whose scale the documents do not say).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mover {
    pub symbol: String,
    pub description: Option<String>,
    pub last: Option<f64>,
    pub net_change: Option<f64>,
    pub change_pct: Option<f64>,
    pub volume: Option<f64>,
}

/// Fundamental snapshot from Schwab `/marketdata/v1/instruments?projection=fundamental`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fundamental {
    pub symbol: String,
    pub shares_outstanding: Option<f64>,
    pub short_interest: Option<f64>,
    pub short_int_to_float: Option<f64>,
    pub avg_10d_vol: Option<f64>,
    pub week52_high: Option<f64>,
    pub week52_low: Option<f64>,
}

fn parse_one_fundamental(sym_hint: Option<&str>, entry: &Value) -> Option<Fundamental> {
    let f = if entry["fundamental"].is_object() {
        &entry["fundamental"]
    } else {
        entry
    };
    let symbol = entry["symbol"]
        .as_str()
        .or_else(|| f["symbol"].as_str())
        .or(sym_hint)?
        .trim()
        .to_ascii_uppercase();
    if !symbol_ok(&symbol) {
        return None;
    }
    let pos = |v: &Value| num(v).filter(|x| x.is_finite() && *x > 0.0);
    Some(Fundamental {
        symbol,
        shares_outstanding: pos(&f["sharesOutstanding"]),
        short_interest: pos(&f["shortInterest"]),
        short_int_to_float: pos(&f["shortIntToFloat"]),
        avg_10d_vol: pos(&f["avg10DaysVolume"]),
        week52_high: pos(&f["high52"]),
        week52_low: pos(&f["low52"]),
    })
}

pub fn parse_fundamentals(v: &Value) -> Vec<Fundamental> {
    if let Some(arr) = v["instruments"].as_array() {
        return arr
            .iter()
            .filter_map(|e| parse_one_fundamental(None, e))
            .collect();
    }
    if let Some(obj) = v.as_object() {
        return obj
            .iter()
            .filter_map(|(k, e)| parse_one_fundamental(Some(k), e))
            .collect();
    }
    vec![]
}

pub fn parse_movers(v: &Value) -> Vec<Mover> {
    v["screeners"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|r| {
                    let symbol = r["symbol"].as_str()?.trim().to_ascii_uppercase();
                    if !symbol_ok(&symbol) || symbol.contains('$') {
                        return None;
                    }
                    let last = price(&r["lastPrice"]);
                    let net_change = num(&r["netChange"]);
                    let change_pct = match (last, net_change) {
                        (Some(l), Some(n)) if l - n > 0.0 => Some(n / (l - n) * 100.0),
                        _ => None,
                    };
                    Some(Mover {
                        symbol,
                        description: text(&r["description"]),
                        last,
                        net_change,
                        change_pct,
                        volume: num(&r["totalVolume"])
                            .or_else(|| num(&r["volume"]))
                            .filter(|x| *x >= 0.0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn probe_key(name: &str) -> Option<(String, u32)> {
    let rest = name.strip_prefix("probe-")?.strip_suffix(".json")?;
    let date = rest.get(..10)?;
    if !date_ok(date) {
        return None;
    }
    let n = match rest.get(10..)? {
        "" => 1,
        r => r.strip_prefix('-')?.parse().ok()?,
    };
    Some((date.to_string(), n))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Offers {
    pub pairs: Vec<Pair>,
    pub ext: bool,
    pub file: Option<String>,
    pub why_safe: Option<String>,
    pub passed_over: Vec<String>,
}

pub fn offers(root: &Path) -> Offers {
    let mut names: Vec<((String, u32), String)> = std::fs::read_dir(probe_dir(root))
        .map(|d| {
            d.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter_map(|n| Some((probe_key(&n)?, n)))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut passed_over = Vec::new();
    while let Some((_, name)) = names.pop() {
        let v: Option<Value> = std::fs::read_to_string(probe_dir(root).join(&name))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
        let written = v
            .as_ref()
            .and_then(|v| v["written"].as_str())
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc));
        let (Some(rows), Some(written)) = (v.as_ref().and_then(|v| v["rows"].as_array()), written)
        else {
            passed_over.push(format!("logs/schwab/{name} (could not be read)"));
            continue;
        };
        let mut pairs = Vec::new();
        let mut ext = false;
        for r in rows.iter().filter(|r| r["asked"] == "bars") {
            let Ok(pr) = sane(r, written) else { continue };
            if r["ext"] == true {
                ext = pr == EXT_PROBE && r["outside_session_bars"] == true;
            } else if !pairs.contains(&pr) {
                pairs.push(pr);
            }
        }
        if pairs.is_empty() {
            passed_over.push(format!("logs/schwab/{name} (no sane answer)"));
            continue;
        }
        return Offers {
            pairs,
            ext,
            file: Some(format!("logs/schwab/{name}")),
            why_safe: None,
            passed_over,
        };
    }
    Offers {
        pairs: SAFE.to_vec(),
        ext: false,
        file: None,
        why_safe: Some(if passed_over.is_empty() {
            "no Schwab probe has run yet".into()
        } else {
            "no probe file shows a sane answer".into()
        }),
        passed_over,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;
    use std::sync::Arc;

    fn signed_in(fake: Arc<Fake>, access_for: chrono::Duration) -> (tempfile::TempDir, Client) {
        let d = tempfile::tempdir().unwrap();
        keep::save_app(d.path(), "CLIENT-ID-0001", "CLIENT-SECRET-0001").unwrap();
        let now = Utc::now();
        keep::save_tokens(
            d.path(),
            &keep::Tokens {
                access_token: "ACCESS-TOKEN-VALUE-0001".into(),
                refresh_token: "REFRESH-TOKEN-VALUE-0001".into(),
                access_until: now + access_for,
                refresh_until: now + chrono::Duration::days(6),
                signed_in_at: now - chrono::Duration::days(1),
            },
        )
        .unwrap();
        (d, Client::with(fake))
    }

    pub const CHAIN: &str = r#"{"symbol":"SPY","status":"SUCCESS","isDelayed":false,"underlyingPrice":601.3,
      "underlying":{"last":601.25,"bid":601.2,"ask":601.3,"quoteTime":1764612345678},
      "callExpDateMap":{"2026-12-18:18":{
         "595.0":[{"putCall":"CALL","symbol":"SPY   261218C00595000","bid":9.1,"ask":9.3,"last":9.2,"totalVolume":120,"openInterest":4000,"volatility":14.2,"delta":0.62,"gamma":0.03,"theta":-0.2,"vega":0.5,"rho":0.1,"inTheMoney":true,"strikePrice":595.0,"multiplier":100.0}],
         "600.0":[{"putCall":"CALL","symbol":"SPY   261218C00600000","bid":6.0,"ask":6.2,"last":6.1,"totalVolume":900,"openInterest":9000,"volatility":"NaN","delta":-999.0,"inTheMoney":true,"strikePrice":600.0}],
         "605.0":[{"putCall":"CALL","symbol":"SPY   261218C00605000","bid":3.5,"ask":3.7,"inTheMoney":false,"strikePrice":605.0}],
         "650.0":[{"putCall":"CALL","symbol":"SPY   261218C00650000","bid":0.1,"ask":0.12,"strikePrice":650.0}]},
       "2026-12-19:19":{"600.0":[{"symbol":"OTHER","strikePrice":600.0}]}},
      "putExpDateMap":{"2026-12-18:18":{
         "600.0":[{"putCall":"PUT","symbol":"SPY   261218P00600000","bidPrice":5.0,"askPrice":5.2,"isInTheMoney":false,"strikePrice":600.0}]}}}"#;

    #[test]
    fn a_chain_keeps_one_expiration_and_the_strikes_nearest_the_money() {
        let v: Value = serde_json::from_str(CHAIN).unwrap();
        let c = parse_chain(&v, "2026-12-18", 3);
        assert_eq!(c.strikes_sent, 4);
        let strikes: Vec<f64> = c.rows.iter().map(|r| r.strike).collect();
        assert_eq!(strikes, vec![595.0, 600.0, 605.0]);
        let r600 = &c.rows[1];
        let call = r600.call.as_ref().unwrap();
        assert_eq!(call.symbol, "SPY   261218C00600000");
        assert_eq!(call.iv, None, "NaN is no value");
        assert_eq!(call.delta, None, "-999 is no value");
        let put = r600.put.as_ref().unwrap();
        assert_eq!(put.bid, Some(5.0), "the spec's older names are read too");
        assert_eq!(put.in_the_money, Some(false));
        assert_eq!(c.rows[0].call.as_ref().unwrap().open_interest, Some(4000.0));
        assert_eq!(c.underlying_price, Some(601.3));
    }

    #[test]
    fn quotes_bars_and_expirations_are_read_from_their_answers() {
        let q: Value = serde_json::from_str(
            r#"{"SPY":{"symbol":"SPY","realtime":true,"quoteType":"NBBO","quote":{"lastPrice":601.25,"bidPrice":601.2,"askPrice":601.3,"quoteTime":1764612345678,"tradeTime":1764612345000,"openPrice":598.0,"highPrice":602.0,"lowPrice":597.5,"closePrice":599.0,"totalVolume":1234567},"regular":{"regularMarketLastPrice":601.0,"regularMarketTradeTime":1764612300000}},
                "errors":{"invalidSymbols":["NOPE"]}}"#,
        )
        .unwrap();
        let qs = parse_quotes(&q);
        assert_eq!(qs.len(), 1);
        assert_eq!(qs[0].realtime, Some(true));
        assert_eq!(qs[0].regular_last, Some(601.0));
        assert_eq!(qs[0].prev_close, Some(599.0));
        let overnight: Value = serde_json::from_str(
            r#"{
                "SPY": {
                    "symbol": "SPY",
                    "realtime": true,
                    "quote": {
                        "lastPrice": 728.41, "bidPrice": 728.4, "askPrice": 728.55,
                        "bidSize": 720, "askSize": 40, "mark": 727.39,
                        "openPrice": 716.97, "highPrice": 728.45, "lowPrice": 714.69,
                        "closePrice": 727.39, "totalVolume": 101760998,
                        "quoteTime": 1797641996549, "tradeTime": 1797641998980
                    },
                    "extended": {
                        "lastPrice": 728.59, "bidPrice": 728.57, "askPrice": 728.6,
                        "bidSize": 400, "askSize": 80, "mark": 728.59, "totalVolume": 0,
                        "quoteTime": 1797828239819, "tradeTime": 1797828231103
                    },
                    "regular": {"regularMarketLastPrice": 727.39, "regularMarketTradeTime": 1797642000004}
                },
                "STALE": {
                    "symbol": "STALE",
                    "realtime": true,
                    "quote": {"lastPrice": 10.5, "bidPrice": 10.4, "askPrice": 10.6, "quoteTime": 2000, "tradeTime": 2000},
                    "extended": {"lastPrice": 9.9, "quoteTime": 1000, "tradeTime": 1000}
                }
            }"#,
        )
        .unwrap();
        let oqs = parse_quotes(&overnight);
        let spy = oqs.iter().find(|x| x.symbol == "SPY").unwrap();
        assert_eq!(spy.last, Some(728.59));
        assert_eq!(spy.bid, Some(728.57));
        assert_eq!(spy.ask, Some(728.6));
        assert_eq!(spy.bid_size, Some(400.0));
        assert_eq!(spy.ask_size, Some(80.0));
        assert_eq!(spy.mark, Some(728.59));
        assert_eq!(spy.quote_time, Some(1797828239819));
        assert_eq!(spy.trade_time, Some(1797828231103));
        assert_eq!(spy.regular_last, Some(727.39));
        assert_eq!(spy.volume, Some(101760998.0));
        let stale = oqs.iter().find(|x| x.symbol == "STALE").unwrap();
        assert_eq!(stale.last, Some(10.5));
        assert_eq!(stale.trade_time, Some(2000));
        let b: Value = serde_json::from_str(
            r#"{"candles":[{"open":2,"high":3,"low":1,"close":2.5,"volume":10,"datetime":2000},{"open":1,"high":2,"low":0.5,"close":1.5,"volume":100,"datetime":1000},{"open":1,"high":2,"low":0.5,"close":"x","datetime":3000}]}"#,
        )
        .unwrap();
        let c = parse_candles(&b);
        assert_eq!(
            c.iter().map(|c| c.at_ms).collect::<Vec<_>>(),
            vec![1000, 2000]
        );
        let e: Value = serde_json::from_str(
            r#"{"expirationList":[{"expirationDate":"2026-12-18","daysToExpiration":18,"expirationType":"S","standard":true},{"expiration":"2026-12-04","daysToExpiration":4},{"expirationDate":"bad"}]}"#,
        )
        .unwrap();
        let l = parse_expirations(&e);
        assert_eq!(
            l.iter().map(|x| x.date.as_str()).collect::<Vec<_>>(),
            vec!["2026-12-04", "2026-12-18"]
        );
    }

    #[test]
    fn a_sale_or_a_cancel_is_counted_and_never_held_and_the_pages_give_way_first() {
        let l = Lanes::default();
        let t = Instant::now();
        for _ in 0..TICKET_PER_MINUTE {
            l.take(Lane::Ticket, t).unwrap();
        }
        assert!(l.take(Lane::Ticket, t).is_err(), "a buy waits");
        for i in 0..50 {
            assert!(l.take(Lane::Exit, t).is_ok(), "exit {i}");
        }
        assert_eq!(l.all(t), TICKET_PER_MINUTE + 50, "each one is counted");
        assert_eq!(l.ticket_room(t), 0);
        assert!(l.helper_room(1, t).is_err(), "the helper gives way");
        for lane in [Lane::Rest, Lane::Chart, Lane::Scanner] {
            assert!(l.take(lane, t).is_err(), "{lane:?} gives way");
        }
        while l.take(Lane::Quote, t).is_ok() {}
        assert!(l.all(t) <= OWN_PER_MINUTE, "{}", l.all(t));
        l.cool(t, Utc::now());
        assert!(l.take(Lane::Exit, t).is_ok(), "nor by a 429's cooling");
        let l = Lanes::default();
        for _ in 0..TICKET_PER_MINUTE {
            l.take(Lane::Exit, t).unwrap();
        }
        assert!(l.take(Lane::Ticket, t).is_err(), "the 18 are shared");
        for _ in 0..REST_PER_MINUTE {
            l.take(Lane::Rest, t)
                .expect("the ticket's own room is not the pages'");
        }
    }

    #[test]
    fn the_reader_s_only_public_calls_are_its_named_reads() {
        let src = include_str!("market.rs");
        let start = src.find("impl Market<'_> {").unwrap();
        let end = start + src[start..].find("\n}\n").unwrap();
        let mut public: Vec<&str> = src[start..end]
            .lines()
            .filter_map(|l| l.trim().strip_prefix("pub fn "))
            .map(|l| l.split('(').next().unwrap())
            .collect();
        public.sort();
        assert_eq!(
            public,
            vec![
                "bars",
                "chain",
                "expirations",
                "hours",
                "movers",
                "named",
                "named_list",
                "option_quote",
                "quotes",
                "scanner_quotes",
            ]
        );
    }

    #[test]
    fn the_ticket_s_read_names_the_symbol_from_schwab_s_reference_part() {
        let v = json!({"SCHB": {"assetMainType": "EQUITY", "assetSubType": "ETF", "symbol": "SCHB", "realtime": true, "quoteType": "NBBO",
            "quote": {"bidPrice": 25.1, "askPrice": 25.11, "lastPrice": 25.1, "quoteTime": 1_764_612_345_678_i64},
            "reference": {"description": "Schwab U.S. Broad Market ETF", "exchange": "P", "exchangeName": "NYSE Arca", "cusip": "x"}}});
        let n = parse_named(&v, "SCHB", None);
        assert!(n.known);
        assert_eq!(n.quote.as_ref().unwrap().ask, Some(25.11));
        assert_eq!(n.words(), "Schwab U.S. Broad Market ETF · ETF · NYSE Arca");
        let n = parse_named(&json!({"errors": {"invalidSymbols": ["ETF"]}}), "ETF", None);
        assert!(!n.known && n.invalid && n.quote.is_none());
        for v in [json!({"SPY": {"symbol": "SPY"}}), json!([]), json!("x")] {
            let n = parse_named(&v, "SCHB", None);
            assert!(!n.known && !n.invalid, "{v}");
            assert_eq!(n.symbol, "SCHB");
        }
        let long = format!("Fund\n\t<b>Ünï</b>  {}", "é".repeat(200));
        let v = json!({"X": {"symbol": "X", "reference": {"description": long, "exchangeName": "\u{7}NYSE\r\nArca"}}});
        let n = parse_named(&v, "X", None);
        let name = n.name.unwrap();
        assert!(name.starts_with("Fund <b>Ünï</b> é"), "{name}");
        assert!(name.ends_with('…'));
        assert_eq!(name.chars().count(), NAME_MAX + 1);
        assert!(!name.chars().any(char::is_control));
        assert_eq!(n.exchange.as_deref(), Some("NYSE Arca"));
        let v = json!({"SWPPX": {"assetMainType": "MUTUAL_FUND", "assetSubType": "OEF", "symbol": "SWPPX",
            "reference": {"description": "Schwab S&P 500 Index Fund", "exchangeName": "Mutual Fund"}}});
        let n = parse_named(&v, "SWPPX", None);
        assert!(n.known && n.quote.is_none());
        assert_eq!(
            n.words(),
            "Schwab S&P 500 Index Fund · Mutual fund · Mutual Fund"
        );
        let v = json!({
            "SPY   261218C00600000": {"assetMainType": "OPTION", "symbol": "SPY   261218C00600000",
                "quote": {"bidPrice": 6.4, "askPrice": 6.5},
                "reference": {"description": "SPY 12/18/2026 600.00 C", "exchangeName": "OPR"}},
            "SPY": {"assetMainType": "EQUITY", "assetSubType": "ETF", "symbol": "SPY",
                "reference": {"description": "SPDR S&P 500 ETF", "exchangeName": "NYSE Arca"}}});
        let n = parse_named(&v, "SPY   261218C00600000", Some("SPY"));
        assert_eq!(n.underlying_name.as_deref(), Some("SPDR S&P 500 ETF"));
        assert_eq!(n.words(), "on SPDR S&P 500 ETF · Option · OPR");
    }

    #[test]
    fn every_contract_at_a_strike_is_kept_the_standard_one_first() {
        let v: Value = serde_json::from_str(
            r#"{"symbol":"SPY","underlyingPrice":600.0,
              "callExpDateMap":{"2026-12-18:18":{"600.0":[
                 {"symbol":"SPY1  261218C00600000","bid":3.0,"nonStandard":true,"multiplier":100.0,"settlementType":"P","strikePrice":600.0},
                 {"symbol":"SPY   261218C00600000","bid":6.0,"nonStandard":false,"multiplier":100.0,"strikePrice":600.0}]}},
              "putExpDateMap":{"2026-12-18:18":{"600.0":[
                 {"symbol":"SPY   261218P00600000","bid":5.0,"strikePrice":600.0},
                 {"symbol":"SPYW  261218P00600000","bid":5.1,"expirationType":"W","settlementType":"P","strikePrice":600.0}]}}}"#,
        )
        .unwrap();
        let c = parse_chain(&v, "2026-12-18", 4);
        assert_eq!(c.rows.len(), 1, "one strike");
        let r = &c.rows[0];
        let call = r.call.as_ref().unwrap();
        assert_eq!(
            call.symbol, "SPY   261218C00600000",
            "the standard one first"
        );
        assert_eq!(call.root.as_deref(), Some("SPY"));
        assert_eq!(r.call_others.len(), 1);
        assert_eq!(r.call_others[0].root.as_deref(), Some("SPY1"));
        assert_eq!(r.call_others[0].non_standard, Some(true));
        assert_eq!(r.put.as_ref().unwrap().bid, Some(5.0));
        assert_eq!(r.put_others[0].root.as_deref(), Some("SPYW"));
        assert_eq!(r.put_others[0].expiration_type.as_deref(), Some("W"));
    }

    #[test]
    fn a_zero_or_missing_price_is_no_price() {
        let q: Value = serde_json::from_str(
            r#"{"XYZ":{"symbol":"XYZ","realtime":true,"quote":{"lastPrice":0,"bidPrice":0.0,"askPrice":12.5,"openPrice":0,"highPrice":0,"lowPrice":0,"closePrice":11.9,"mark":0,"netChange":-0.4,"totalVolume":0},"regular":{"regularMarketLastPrice":0}}}"#,
        )
        .unwrap();
        let x = &parse_quotes(&q)[0];
        for (name, v) in [
            ("last", x.last),
            ("bid", x.bid),
            ("open", x.open),
            ("high", x.high),
            ("low", x.low),
            ("mark", x.mark),
            ("regular_last", x.regular_last),
        ] {
            assert_eq!(v, None, "{name}");
        }
        assert_eq!(x.ask, Some(12.5));
        assert_eq!(x.prev_close, Some(11.9));
        assert_eq!(x.net_change, Some(-0.4), "a change may be below zero");
        assert_eq!(x.volume, Some(0.0), "a volume may be zero");
        let b: Value = serde_json::from_str(
            r#"{"candles":[{"open":2,"high":3,"low":0,"close":2.5,"volume":10,"datetime":1000},{"open":2,"high":3,"low":1,"close":2.5,"volume":0,"datetime":2000}]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_candles(&b)
                .iter()
                .map(|c| c.at_ms)
                .collect::<Vec<_>>(),
            vec![2000],
            "a bar with a zero price is left out"
        );
        let c: Value = serde_json::from_str(
            r#"{"symbol":"XYZ","underlyingPrice":0,"underlying":{"last":0,"mark":12.2},
              "callExpDateMap":{"2026-12-18:18":{"12.0":[{"symbol":"XYZ   261218C00012000","bid":0,"ask":0.35,"last":0,"delta":-0.0,"theta":-0.02,"strikePrice":12.0}]}}}"#,
        )
        .unwrap();
        let ch = parse_chain(&c, "2026-12-18", 4);
        assert_eq!(ch.underlying_price, Some(12.2));
        assert_eq!(ch.underlying_last, None);
        let k = ch.rows[0].call.as_ref().unwrap();
        assert_eq!((k.bid, k.ask, k.last), (None, Some(0.35), None));
        assert_eq!(k.theta, Some(-0.02));
    }

    #[test]
    fn every_pair_has_a_query_and_the_safe_one_is_the_test_s_own() {
        let now = Utc::now();
        for pr in PAIRS {
            let q = history_query("SPY", *pr, false, now).unwrap();
            assert!(
                q.starts_with("/marketdata/v1/pricehistory?symbol=SPY&"),
                "{q}"
            );
            if intraday(pr.size) {
                assert!(
                    q.contains("&endDate=") && q.contains("frequencyType=minute"),
                    "{q}"
                );
            } else {
                assert!(!q.contains("needExtendedHoursData"), "{q}");
            }
        }
        assert_eq!(
            history_query("SPY", SAFE[0], false, now).unwrap(),
            format!(
                "/marketdata/v1/pricehistory?symbol=SPY&{}",
                crate::reads::HISTORY_QUERY
            )
        );
        assert!(history_query("SPY", p("2m", "1 D"), false, now).is_none());
        assert!(history_query("SPY", p("1m", "1 M"), false, now).is_none());
    }

    #[test]
    fn reads_go_through_the_door_as_get_and_nothing_is_sent_without_a_live_token() {
        let fake = Arc::new(Fake::full());
        fake.answer(CHAINS_PATH, 200, CHAIN);
        let (d, c) = signed_in(fake.clone(), chrono::Duration::minutes(20));
        let lanes = Lanes::default();
        let m = Market {
            root: d.path(),
            client: &c,
            lanes: &lanes,
        };
        let now = Utc::now();
        let q = m
            .quotes(&["SPY".into(), "QQQ".into()], Lane::Chart, now)
            .unwrap();
        assert_eq!(q[0].last, Some(601.25));
        let b = m.bars("SPY", SAFE[0], false, Lane::Chart, now).unwrap();
        assert_eq!(b.len(), 2);
        let ch = m.chain("SPY", "2026-12-18", 2, Lane::Rest, now).unwrap();
        assert_eq!(ch.rows.len(), 2);
        let sent = fake.sent.lock().unwrap().clone();
        assert!(
            sent.iter()
                .all(|(m, _, a, _)| m == "GET" && a == "Bearer ACCESS-TOKEN-VALUE-0001")
        );
        assert!(
            sent[0]
                .1
                .contains("symbols=SPY%2CQQQ&fields=quote%2Cregular%2Cextended"),
            "{}",
            sent[0].1
        );
        assert!(sent[2].1.contains("fromDate=2026-12-18&toDate=2026-12-18"));
        let n = fake.count();
        assert!(
            m.bars("SPY", p("2m", "1 D"), false, Lane::Chart, now)
                .is_err()
        );
        assert!(m.quotes(&["SPY;X".into()], Lane::Chart, now).is_err());
        let (d2, c2) = signed_in(fake.clone(), chrono::Duration::seconds(30));
        let m2 = Market {
            root: d2.path(),
            client: &c2,
            lanes: &lanes,
        };
        assert!(matches!(
            m2.quotes(&["SPY".into()], Lane::Chart, now),
            Err(Problem::Renewing(None))
        ));
        let empty = tempfile::tempdir().unwrap();
        let m3 = Market {
            root: empty.path(),
            client: &c2,
            lanes: &lanes,
        };
        let e = m3.quotes(&["SPY".into()], Lane::Chart, now).unwrap_err();
        assert!(e.signed_out());
        assert_eq!(
            fake.count(),
            n,
            "nothing sent for a refused pair, symbol or token"
        );
    }

    #[test]
    fn a_refusal_says_schwabs_words_without_the_token() {
        let fake = Arc::new(Fake::full());
        fake.answer(
            QUOTES_PATH,
            429,
            r#"{"errors":[{"status":"429","title":"Too Many Requests","detail":"slow down ACCESS-TOKEN-VALUE-0001"}]}"#,
        );
        let (d, c) = signed_in(fake, chrono::Duration::minutes(20));
        let lanes = Lanes::default();
        let m = Market {
            root: d.path(),
            client: &c,
            lanes: &lanes,
        };
        let e = m
            .quotes(&["SPY".into()], Lane::Rest, Utc::now())
            .unwrap_err();
        let w = e.words();
        assert!(
            w.starts_with("Schwab answered 429") && w.contains("Too Many Requests"),
            "{w}"
        );
        assert!(!w.contains("ACCESS-TOKEN"), "{w}");
    }

    #[test]
    fn the_rest_lane_is_held_to_its_minute_and_the_chart_s_is_not() {
        let lanes = Lanes::default();
        let t = Instant::now();
        for _ in 0..REST_PER_MINUTE {
            lanes.take(Lane::Rest, t).unwrap();
        }
        assert!(lanes.take(Lane::Rest, t).is_err());
        assert!(lanes.take(Lane::Chart, t).is_ok());
        assert!(lanes.take(Lane::Rest, t + Duration::from_secs(61)).is_ok());
        let lanes = Lanes::default();
        lanes.set_others(SHARED_PER_MINUTE - 3);
        for _ in 0..3 {
            lanes.take(Lane::Rest, t).unwrap();
        }
        assert!(lanes.take(Lane::Rest, t).is_err());
        assert_eq!(lanes.recent(t), 3);
    }

    #[test]
    fn everything_together_stays_under_110_a_minute_and_the_quotes_give_way_last() {
        let lanes_with = |others: usize, probe: bool| {
            let l = Lanes::default();
            l.set_others(others);
            l.set_probe(probe);
            l
        };
        let t = Instant::now();
        for (others, probe) in [(0, false), (40, false), (28, true), (20, true)] {
            let l = lanes_with(others, probe);
            let mut quotes = 0;
            for i in 0..400 {
                let lane = [Lane::Rest, Lane::Chart, Lane::Quote][i % 3];
                if l.take(lane, t).is_ok() && lane == Lane::Quote {
                    quotes += 1;
                }
            }
            for i in 0..TICKET_PER_MINUTE {
                assert!(l.take(Lane::Ticket, t).is_ok(), "ticket {i}");
            }
            assert!(l.take(Lane::Ticket, t).is_err());
            let all = l.all(t);
            assert!(
                all + KEPT_FOR_TOKEN <= ALL_PER_MINUTE,
                "{all} with {others} and the probe {probe}"
            );
            assert!(all - others - if probe { PROBE_PER_MINUTE } else { 0 } <= OWN_PER_MINUTE);
            assert!(
                quotes >= QUOTE_ROOM,
                "{quotes} quotes: the others gave way first"
            );
        }
        assert!(
            Duration::from_secs(60).as_millis() / QUOTE_EVERY.as_millis() <= QUOTE_ROOM as u128
        );
        assert!(lanes_with(30, true).helper_room(1, t).is_err());
        assert!(lanes_with(29, true).helper_room(1, t).is_ok());
        let l = lanes_with(SHARED_PER_MINUTE - 2, false);
        assert!(l.helper_room(3, t).is_err());
        assert!(l.helper_room(2, t).is_ok());
    }

    #[test]
    fn after_a_429_only_the_chart_s_quote_goes_and_slower_longer_if_it_comes_again() {
        let l = Lanes::default();
        let t = Instant::now();
        l.cool(t, Utc::now());
        assert!(l.cooling(t).unwrap().contains("429"));
        assert!(l.take(Lane::Rest, t).is_err());
        assert!(l.take(Lane::Chart, t).is_err());
        assert!(l.helper_room(1, t).is_err());
        assert!(
            l.take(Lane::Ticket, t).is_ok(),
            "the ticket never waits on the cooling"
        );
        assert_eq!(l.quote_every(t), QUOTE_EVERY_COOLING);
        assert!(l.take(Lane::Quote, t).is_ok());
        assert!(l.take(Lane::Quote, t + Duration::from_secs(1)).is_err());
        assert!(l.take(Lane::Quote, t + QUOTE_EVERY_COOLING).is_ok());
        let after = t + COOL_FIRST;
        assert!(l.take(Lane::Rest, after).is_ok());
        assert_eq!(l.quote_every(after), QUOTE_EVERY);
        l.cool(after, Utc::now());
        assert!(
            l.take(Lane::Rest, after + COOL_FIRST).is_err(),
            "twice as long"
        );
        assert!(l.take(Lane::Rest, after + COOL_FIRST * 2).is_ok());
    }

    #[test]
    fn a_429_from_schwab_slows_the_reader_down() {
        let fake = Arc::new(Fake::full());
        fake.answer(
            QUOTES_PATH,
            429,
            r#"{"errors":[{"title":"Too Many Requests"}]}"#,
        );
        let (d, c) = signed_in(fake.clone(), chrono::Duration::minutes(20));
        let lanes = Lanes::default();
        let m = Market {
            root: d.path(),
            client: &c,
            lanes: &lanes,
        };
        assert!(m.quotes(&["SPY".into()], Lane::Rest, Utc::now()).is_err());
        let n = fake.count();
        let e = m.expirations("SPY", Utc::now()).unwrap_err();
        assert!(matches!(e, Problem::Paced(_)), "{e:?}");
        assert_eq!(fake.count(), n, "nothing sent while it cools");
    }

    #[test]
    fn the_probe_writes_times_counts_names_and_types_only_and_offers_follow_it() {
        let fake = Arc::new(Fake::full());
        fake.answer(CHAINS_PATH, 200, CHAIN);
        fake.answer(
            EXPIRATIONS_PATH,
            200,
            r#"{"expirationList":[{"expirationDate":"2026-12-18","daysToExpiration":18}]}"#,
        );
        fake.answer(
            HOURS_PATH,
            200,
            r#"{"equity":{"EQ":{"isOpen":true,"sessionHours":{"preMarket":[{"start":"2026-12-01T07:00:00-05:00","end":"2026-12-01T09:30:00-05:00"}],"regularMarket":[{"start":"2026-12-01T09:30:00-05:00","end":"2026-12-01T16:00:00-05:00"}]}}}}"#,
        );
        fake.answer(
            QUOTES_PATH,
            200,
            r#"{"SPY":{"assetMainType":"EQUITY","assetSubType":"ETF","symbol":"SPY","realtime":true,"quote":{"lastPrice":601.25,"quoteTime":1764612345678,"bidPrice":601.2},"reference":{"description":"SPDR S&P 500 ETF","exchangeName":"NYSE Arca"}},"SCHB":{"assetMainType":"EQUITY","assetSubType":"ETF","symbol":"SCHB","reference":{"exchangeName":"NYSE Arca"}},"SWPPX":{"assetMainType":"MUTUAL_FUND","symbol":"SWPPX","reference":{"exchangeName":"Mutual Fund"}},"$SPX":{"assetMainType":"INDEX","symbol":"$SPX","reference":{"exchangeName":"Index"}}}"#,
        );
        let (d, _) = signed_in(fake.clone(), chrono::Duration::minutes(20));
        let c = Client::with(Arc::new(Hist(fake.clone())));
        assert_eq!(offers(d.path()).pairs, SAFE.to_vec());
        let waits = Mutex::new(0);
        let mut lines = Vec::new();
        let clock = || chrono::SubsecRound::trunc_subsecs(Utc::now(), 0);
        let v = probe(
            d.path(),
            &c,
            "2026-12-01",
            &clock,
            &|_| *waits.lock().unwrap() += 1,
            &mut |l| lines.push(l.to_string()),
            None,
        );
        let asked = PAIRS.len() + 1 + 4;
        assert_eq!(fake.count(), asked);
        assert_eq!(
            *waits.lock().unwrap(),
            asked,
            "a head start for the service, then a pause between each"
        );
        assert!(!probe_running(d.path()), "the marker is gone at the end");
        assert!(fake.sent.lock().unwrap().iter().all(|s| s.0 == "GET"));
        let text = v.to_string();
        for value in [
            "601.25",
            "601.3",
            "595",
            "261218",
            "9.1",
            "4000",
            "NBBO",
            "ACCESS-TOKEN",
            "11112222",
        ] {
            assert!(!text.contains(value), "{value} in the probe file");
        }
        assert!(lines.iter().all(|l| !l.contains("601")));
        for l in [
            "SPY: EQUITY / ETF / NYSE Arca",
            "QQQ: no entry in Schwab's answer",
            "SCHB: EQUITY / ETF / NYSE Arca",
            "SWPPX: MUTUAL_FUND / (no assetSubType) / Mutual Fund",
            "$SPX: INDEX / (no assetSubType) / Index",
        ] {
            assert!(lines.iter().any(|x| x == l), "{l}: {lines:?}");
        }
        let q = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["asked"] == "quotes")
            .unwrap();
        assert_eq!(q["types"]["SCHB"]["assetSubType"], "ETF");
        assert_eq!(q["types"]["QQQ"]["entry"], false);
        assert!(!text.contains("SPDR"), "no name kept");
        let asked_quotes: Vec<String> = fake
            .sent
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.1.clone())
            .filter(|u| u.contains(QUOTES_PATH))
            .collect();
        assert_eq!(asked_quotes.len(), 1, "one quotes request");
        assert!(
            asked_quotes[0].contains("symbols=SPY%2CQQQ%2CSCHB%2CSWPPX%2C%24SPX")
                && asked_quotes[0].contains("fields=quote%2Cregular%2Cextended%2Creference"),
            "{asked_quotes:?}"
        );
        write_probe(d.path(), "2026-12-01", &v).unwrap();
        let o = offers(d.path());
        assert_eq!(o.pairs, PAIRS.to_vec(), "the stand-in answers every pair");
        assert!(o.ext, "the stand-in's bars run round the clock");
        assert_eq!(o.file.as_deref(), Some("logs/schwab/probe-2026-12-01.json"));

        let now = Utc::now();
        keep::save_tokens(
            d.path(),
            &keep::Tokens {
                access_token: "ACCESS-TOKEN-VALUE-0001".into(),
                refresh_token: "REFRESH-TOKEN-VALUE-0001".into(),
                access_until: now + chrono::Duration::seconds(90),
                refresh_until: now + chrono::Duration::days(6),
                signed_in_at: now - chrono::Duration::days(1),
            },
        )
        .unwrap();
        fake.answer(crate::TOKEN_PATH, 503, "Service Unavailable");
        let none = probe(
            d.path(),
            &c,
            "2026-12-01",
            &Utc::now,
            &|_| {},
            &mut |_| {},
            None,
        );
        let p2 = write_probe(d.path(), "2026-12-01", &none).unwrap();
        assert!(p2.ends_with("probe-2026-12-01-2.json"), "{p2:?}");
        std::fs::write(d.path().join("logs/schwab/probe-2026-12-02.json"), "{").unwrap();
        let o = offers(d.path());
        assert_eq!(o.pairs, PAIRS.to_vec());
        assert_eq!(o.file.as_deref(), Some("logs/schwab/probe-2026-12-01.json"));
        assert_eq!(o.passed_over.len(), 2, "{:?}", o.passed_over);

        let row = |step: i64, last: &str| {
            json!({"asked": "bars", "size": "5m", "span": "1 D", "answered": true, "count": 70,
                   "first": "2026-12-01T14:30:00+00:00", "last": last, "min_step_secs": step})
        };
        let at = DateTime::parse_from_rfc3339("2026-12-01T21:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert!(sane(&row(300, "2026-12-01T20:55:00+00:00"), at).is_ok());
        assert!(sane(&row(60, "2026-12-01T20:55:00+00:00"), at).is_err());
        assert!(sane(&row(300, "2025-12-01T20:55:00+00:00"), at).is_err());
        let mut few = row(86400, "2026-12-01T05:00:00+00:00");
        few["size"] = json!("1d");
        few["span"] = json!("10 Y");
        assert!(sane(&few, at).is_err(), "70 day bars are not ten years");
    }

    struct Hist(Arc<Fake>);

    impl crate::Transport for Hist {
        fn call(&self, req: &Req) -> Result<crate::Resp, String> {
            let r = self.0.call(req)?;
            if !req.url.contains(crate::PRICE_HISTORY_PATH) {
                return Ok(r);
            }
            let q = req.url.split('?').nth(1).unwrap_or("").to_string();
            let get = |k: &str| {
                q.split('&')
                    .find_map(|p| p.strip_prefix(&format!("{k}=")).map(str::to_string))
            };
            let num = |k: &str| get(k).and_then(|v| v.parse::<i64>().ok());
            let step = match get("frequencyType").as_deref() {
                Some("minute") => num("frequency").unwrap_or(1) * 60,
                _ => 86_400,
            };
            let days = match (get("periodType").as_deref(), num("period")) {
                (Some("day"), Some(n)) => n,
                (Some("month"), Some(n)) => n * 31,
                (Some("year"), Some(n)) => n * 366,
                _ => {
                    num("startDate").map_or(1, |s| (Utc::now().timestamp_millis() - s) / 86_400_000)
                }
            };
            let end = Utc::now().timestamp() - 60;
            let end = end - end % step;
            let candles: Vec<Value> = (0..days * 86_400 / step)
                .rev()
                .map(|k| json!({"open": 1.0, "high": 2.0, "low": 0.5, "close": 1.5, "volume": 10, "datetime": (end - k * step) * 1000}))
                .collect();
            Ok(crate::Resp {
                status: 200,
                body: json!({"candles": candles}).to_string(),
                location: None,
            })
        }
    }

    #[test]
    fn the_probe_renews_a_token_at_its_end_first_at_any_hour() {
        let fake = Arc::new(Fake::full());
        let (d, c) = signed_in(fake.clone(), chrono::Duration::seconds(-3600));
        let nudged = std::cell::Cell::new(0);
        let nudge = || {
            nudged.set(nudged.get() + 1);
            false
        };
        let v = probe(
            d.path(),
            &c,
            "2026-12-01",
            &Utc::now,
            &|_| {},
            &mut |_| {},
            Some(&nudge),
        );
        let sent = fake.sent.lock().unwrap().clone();
        assert_eq!(sent[0].0, "POST", "renewed first");
        assert_eq!(sent.iter().filter(|s| s.0 == "POST").count(), 1);
        assert!(sent.len() > 1, "then asked");
        assert!(sent[1].2.ends_with("ACCESS-TOKEN-VALUE-0001"));
        assert_eq!(nudged.get(), 1, "the helper was asked first");
        assert!(
            v["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["answered"] == true)
        );
        let fake = Arc::new(Fake::full());
        fake.answer(crate::TOKEN_PATH, 503, "Service Unavailable");
        let (d, c) = signed_in(fake.clone(), chrono::Duration::seconds(90));
        let v = probe(
            d.path(),
            &c,
            "2026-12-01",
            &Utc::now,
            &|_| {},
            &mut |_| {},
            None,
        );
        assert!(fake.sent.lock().unwrap().iter().all(|s| s.0 == "POST"));
        assert!(
            v["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["answered"] == false)
        );
    }

    #[test]
    fn hours_are_read_by_session() {
        let v: Value = serde_json::from_str(
            r#"{"equity":{"EQ":{"isOpen":true,"sessionHours":{"regularMarket":[{"start":"a","end":"b"}]}}}}"#,
        )
        .unwrap();
        let h = parse_hours(&v).unwrap();
        assert_eq!(h.regular, Some(("a".into(), "b".into())));
        assert_eq!(h.pre, None);
        assert!(parse_hours(&json!({"equity": {}})).is_none());
    }

    #[test]
    fn the_scanner_probe_makes_only_its_own_reads() {
        let now = Utc::now();
        let m = ScannerAsk::Movers {
            index: "$COMPX".into(),
            sort: "PERCENT_CHANGE_UP".into(),
            frequency: 0,
        };
        assert_eq!(
            scanner_query(&m, now).unwrap(),
            "/marketdata/v1/movers/%24COMPX?sort=PERCENT_CHANGE_UP&frequency=0"
        );
        let mv = parse_movers(&json!({"screeners": [
            {"symbol": "abcd", "description": "A Co", "lastPrice": 3.0, "netChange": 2.0, "totalVolume": 1_000_000},
            {"symbol": "$COMPX", "lastPrice": 1.0, "netChange": 0.1},
            {"lastPrice": 1.0},
            {"symbol": "WXYZ", "lastPrice": 0, "netChange": 0.5, "volume": 10}
        ]}));
        assert_eq!(mv.len(), 2);
        assert_eq!(mv[0].symbol, "ABCD");
        assert_eq!(mv[0].change_pct, Some(200.0));
        assert_eq!(mv[0].volume, Some(1_000_000.0));
        assert_eq!(mv[1].change_pct, None);
        assert!(parse_movers(&json!({})).is_empty());
        let bad = ScannerAsk::Movers {
            index: "$COMPX".into(),
            sort: "ANYTHING".into(),
            frequency: 0,
        };
        assert!(scanner_query(&bad, now).is_none());
        let f = ScannerAsk::Fundamentals(vec!["ABCD".into(), "WXYZ".into()]);
        assert_eq!(
            scanner_query(&f, now).unwrap(),
            "/marketdata/v1/instruments?symbol=ABCD%2CWXYZ&projection=fundamental"
        );
        let many: Vec<String> = (0..SCANNER_PROBE_QUOTES_MAX + 1)
            .map(|i| format!("Z{i}"))
            .collect();
        assert!(scanner_query(&ScannerAsk::Quotes(many[..500].to_vec()), now).is_some());
        assert!(scanner_query(&ScannerAsk::Quotes(many), now).is_none());
        let h = scanner_query(&ScannerAsk::MinuteExt("ABCD".into()), now).unwrap();
        assert!(h.contains("frequency=1") && h.ends_with("needExtendedHoursData=true"));
    }

    #[test]
    fn the_scanner_takes_only_spare_room_and_gives_way_first() {
        for bars in [0, 5, BARS_PER_MINUTE] {
            for rest in [0, 10, REST_PER_MINUTE] {
                for quotes in [0, 20, QUOTE_ROOM] {
                    let l = Lanes::default();
                    let now = Instant::now();
                    for _ in 0..quotes {
                        l.take(Lane::Quote, now).unwrap();
                    }
                    for _ in 0..bars {
                        l.take(Lane::Chart, now).unwrap();
                    }
                    for _ in 0..rest {
                        let _ = l.take(Lane::Rest, now);
                    }
                    let mut scanner = 0;
                    while l.take(Lane::Scanner, now).is_ok() {
                        scanner += 1;
                    }
                    assert!(scanner <= SCANNER_PER_MINUTE);
                    for i in quotes..QUOTE_ROOM {
                        assert!(
                            l.take(Lane::Quote, now).is_ok(),
                            "quote {i} with bars {bars}, rest {rest}, scanner {scanner}"
                        );
                    }
                    assert_eq!(l.ticket_room(now), TICKET_PER_MINUTE);
                }
            }
        }
        let l = Lanes::default();
        let now = Instant::now();
        let n = (0..30)
            .filter(|_| l.take(Lane::Scanner, now).is_ok())
            .count();
        assert_eq!(n, SCANNER_PER_MINUTE);
        let r = (0..REST_PER_MINUTE)
            .filter(|_| l.take(Lane::Rest, now).is_ok())
            .count();
        assert_eq!(r, REST_PER_MINUTE - SCANNER_PER_MINUTE);
        let l = Lanes::default();
        l.cool(now, Utc::now());
        assert!(l.take(Lane::Scanner, now).is_err());
    }

    #[test]
    fn the_charts_room_holds_with_the_scanner_in_either_sequence() {
        for scanner_first in [true, false] {
            let l = Lanes::default();
            let now = Instant::now();
            let mut bars = 0;
            if !scanner_first {
                for _ in 0..4 {
                    l.take(Lane::Chart, now).unwrap();
                    bars += 1;
                }
            }
            while l.take(Lane::Scanner, now).is_ok() {}
            while l.take(Lane::Rest, now).is_ok() {}
            for i in 0..QUOTE_ROOM {
                assert!(l.take(Lane::Quote, now).is_ok(), "quote {i}");
            }
            while bars < BARS_PER_MINUTE {
                assert!(
                    l.take(Lane::Chart, now).is_ok(),
                    "chart request {} with the scanner first: {scanner_first}",
                    bars + 1
                );
                bars += 1;
            }
            assert_eq!(l.ticket_room(now), TICKET_PER_MINUTE);
        }
    }

    #[test]
    fn scanner_quotes_query_includes_reference_and_parses_exchange() {
        let q = quotes_query_with(&["ABCD".into(), "WXYZ".into()], SCANNER_QUOTE_FIELDS);
        assert!(q.contains("fields=quote%2Cregular%2Cextended%2Creference"));
        let v = json!({
            "ABCD": {
                "symbol": "ABCD",
                "assetSubType": "COE",
                "quote": {"lastPrice": 5.0},
                "reference": {"exchangeName": "NASDAQ"}
            },
            "WXYZ": {
                "symbol": "WXYZ",
                "quote": {"lastPrice": 4.0}
            }
        });
        let parsed = parse_quotes(&v);
        let ab = parsed.iter().find(|x| x.symbol == "ABCD").unwrap();
        assert_eq!(ab.exchange.as_deref(), Some("NASDAQ"));
        assert_eq!(ab.asset_sub_type.as_deref(), Some("COE"));
        let wx = parsed.iter().find(|x| x.symbol == "WXYZ").unwrap();
        assert_eq!(wx.exchange, None);
        assert_eq!(wx.asset_sub_type, None);
    }

    #[test]
    fn lane_used_counts_each_lane_in_the_last_minute() {
        let l = Lanes::default();
        let t0 = Instant::now();
        l.take(Lane::Chart, t0).unwrap();
        l.take(Lane::Chart, t0).unwrap();
        l.take(Lane::Rest, t0).unwrap();
        l.take(Lane::Quote, t0).unwrap();
        l.take(Lane::Scanner, t0).unwrap();
        l.take(Lane::Ticket, t0).unwrap();
        assert_eq!(l.lane_used(Lane::Chart, t0), 2);
        assert_eq!(l.lane_used(Lane::Rest, t0), 1);
        assert_eq!(l.lane_used(Lane::Quote, t0), 1);
        assert_eq!(l.lane_used(Lane::Scanner, t0), 1);
        assert_eq!(l.lane_used(Lane::Ticket, t0), 1);
        let later = t0 + Duration::from_secs(60);
        assert_eq!(l.lane_used(Lane::Chart, later), 0);
        assert_eq!(l.lane_used(Lane::Scanner, later), 0);
    }

    #[test]
    fn parse_fundamentals_reads_instruments_array_and_map() {
        let v = json!({
            "instruments": [
                {
                    "symbol": "BODI",
                    "fundamental": {
                        "sharesOutstanding": 6_450_000.0,
                        "shortIntToFloat": 12.5,
                        "avg10DaysVolume": 450_000.0,
                        "high52": 14.2,
                        "low52": 1.8
                    }
                }
            ]
        });
        let list = parse_fundamentals(&v);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].symbol, "BODI");
        assert_eq!(list[0].shares_outstanding, Some(6_450_000.0));
        assert_eq!(list[0].short_int_to_float, Some(12.5));
        assert_eq!(list[0].avg_10d_vol, Some(450_000.0));
    }
}
