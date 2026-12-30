use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, Utc};
use engine::calendar;
use serde_json::Value;

use super::feed::{Feed, Found, LastRow, LastSession, Print, Tape};

pub const ALPACA_MOVERS: &str = "Alpaca movers";
pub const ALPACA_ACTIVE: &str = "Alpaca most active";
pub const ALPACA_OVERNIGHT: &str = "Alpaca overnight (15 min delayed)";
pub const SCHWAB_MOVERS: &str = "Schwab movers";
pub const WEBULL_GAINERS: &str = "Webull gainers";
pub const ALPACA_LOSERS: &str = "Alpaca losers";
pub const WEBULL_LOSERS: &str = "Webull losers";

pub const ALPACA_PER_MINUTE: usize = 6;
pub const ALPACA_LISTS_EVERY: Duration = Duration::seconds(60);
pub const SCHWAB_MOVERS_EVERY: Duration = Duration::seconds(120);
pub const SCHWAB_MOVERS_INDEXES: [&str; 2] = ["NASDAQ", "NYSE"];
pub const OVERNIGHT_EVERY: Duration = Duration::seconds(60);
pub const WEBULL_EVERY: Duration = Duration::seconds(60);
pub const WEBULL_PER_MINUTE: usize = 2;
pub const BACKOFF_MINS: [i64; 4] = [1, 2, 5, 10];
pub const LAST_SESSION_ROWS: usize = 20;

#[derive(Default)]
pub struct Ledger(Mutex<VecDeque<DateTime<Utc>>>);

impl Ledger {
    fn prune(q: &mut VecDeque<DateTime<Utc>>, now: DateTime<Utc>) {
        while q.front().is_some_and(|t| now - *t >= Duration::seconds(60)) {
            q.pop_front();
        }
    }

    pub fn take(&self, now: DateTime<Utc>) -> Result<(), String> {
        let mut q = self.0.lock().expect("alpaca ledger");
        Self::prune(&mut q, now);
        if q.len() >= ALPACA_PER_MINUTE {
            return Err(format!(
                "not asked: {ALPACA_PER_MINUTE} Alpaca reads this minute already"
            ));
        }
        q.push_back(now);
        Ok(())
    }

    pub fn note(&self, now: DateTime<Utc>) {
        let mut q = self.0.lock().expect("ledger");
        Self::prune(&mut q, now);
        q.push_back(now);
    }

    pub fn used(&self, now: DateTime<Utc>) -> usize {
        let mut q = self.0.lock().expect("alpaca ledger");
        Self::prune(&mut q, now);
        q.len()
    }
}

#[derive(Default)]
struct Pace {
    next: Option<DateTime<Utc>>,
    failures: usize,
}

impl Pace {
    fn wait(&self, now: DateTime<Utc>, every: Duration) -> Option<String> {
        let t = self.next.filter(|t| now < *t)?;
        Some(format!(
            "asked every {} min; next in {}s",
            every.num_minutes().max(1),
            (t - now).num_seconds().max(1)
        ))
    }

    fn done(&mut self, now: DateTime<Utc>, every: Duration, ok: bool) {
        if ok {
            self.failures = 0;
            self.next = Some(now + every);
        } else {
            let i = self.failures.min(BACKOFF_MINS.len() - 1);
            self.failures = self.failures.saturating_add(1);
            self.next = Some(now + Duration::minutes(BACKOFF_MINS[i]));
        }
    }
}

pub fn is_overnight(now: DateTime<Utc>) -> bool {
    let (_, t) = calendar::ny(now);
    t >= NaiveTime::from_hms_opt(20, 0, 0).expect("time")
        || t < NaiveTime::from_hms_opt(4, 0, 0).expect("time")
}

fn opened_today(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let day = calendar::scanner_day(now);
    let open = calendar::ny_time(day, 9, 30);
    (calendar::is_trading_day(day) && now >= open).then_some(open)
}

fn at_of(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn fnum(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

fn symbol_of(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim().to_ascii_uppercase();
    crate::vendors::alpaca_symbol_ok(&s).then_some(s)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mover {
    pub symbol: String,
    pub change_pct: f64,
    pub change: Option<f64>,
    pub price: f64,
}

pub fn parse_alpaca_movers(v: &Value) -> (Option<DateTime<Utc>>, Vec<Mover>) {
    (at_of(&v["last_updated"]), movers_in(&v["gainers"]))
}

pub fn parse_alpaca_losers(v: &Value) -> Vec<Mover> {
    movers_in(&v["losers"])
}

fn movers_in(v: &Value) -> Vec<Mover> {
    v.as_array()
        .map(|l| {
            l.iter()
                .filter_map(|r| {
                    Some(Mover {
                        symbol: symbol_of(&r["symbol"])?,
                        change_pct: fnum(&r["percent_change"])?,
                        change: fnum(&r["change"]),
                        price: fnum(&r["price"]).filter(|p| *p > 0.0)?,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_alpaca_actives(v: &Value) -> (Option<DateTime<Utc>>, Vec<(String, f64)>) {
    let rows = v["most_actives"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|r| Some((symbol_of(&r["symbol"])?, fnum(&r["volume"])?)))
                .collect()
        })
        .unwrap_or_default();
    (at_of(&v["last_updated"]), rows)
}

pub fn parse_alpaca_overnight(v: &Value, now: DateTime<Utc>) -> Vec<Print> {
    let Some(o) = v.as_object() else {
        return vec![];
    };
    o.iter()
        .filter_map(|(k, e)| {
            let symbol = symbol_of(&Value::String(k.clone()))?;
            let last = fnum(&e["latestTrade"]["p"]).filter(|p| *p > 0.0)?;
            let prev_close = fnum(&e["prevDailyBar"]["c"]).filter(|p| *p > 0.0);
            Some(Print {
                symbol,
                last: Some(last),
                bid: fnum(&e["latestQuote"]["bp"]).filter(|p| *p > 0.0),
                ask: fnum(&e["latestQuote"]["ap"]).filter(|p| *p > 0.0),
                prev_close,
                change_pct: prev_close.map(|c| (last / c - 1.0) * 100.0),
                volume: None,
                high: None,
                low: None,
                open: None,
                week52_high: None,
                week52_low: None,
                regular_last: None,
                print_at: at_of(&e["latestTrade"]["t"]),
                realtime: Some(false),
                exchange: None,
                asset_sub_type: None,
                source: ALPACA_OVERNIGHT,
                tape: Tape::Whole,
                read_at: now,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum AlpacaAsk {
    Movers,
    Actives,
    Overnight(Vec<String>),
}

pub type AlpacaRead = Arc<dyn Fn(&AlpacaAsk) -> Result<Vec<u8>, String> + Send + Sync>;

fn json_of(r: Result<Vec<u8>, String>) -> Result<Value, String> {
    serde_json::from_slice(&r?).map_err(|_| "Alpaca's answer was not JSON".to_string())
}

pub struct AlpacaLists {
    pub read: AlpacaRead,
    pub ledger: Arc<Ledger>,
    movers_pace: Mutex<Pace>,
    actives_pace: Mutex<Pace>,
    last: Mutex<Option<LastSession>>,
}

impl AlpacaLists {
    pub fn new(read: AlpacaRead, ledger: Arc<Ledger>) -> Self {
        Self {
            read,
            ledger,
            movers_pace: Mutex::new(Pace::default()),
            actives_pace: Mutex::new(Pace::default()),
            last: Mutex::new(None),
        }
    }

    fn ask(&self, a: &AlpacaAsk, now: DateTime<Utc>) -> Result<Value, String> {
        self.ledger.take(now)?;
        json_of((self.read)(a))
    }
}

impl Feed for AlpacaLists {
    fn name(&self) -> &'static str {
        ALPACA_MOVERS
    }

    fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        let due = |p: &Mutex<Pace>| p.lock().expect("pace").wait(now, ALPACA_LISTS_EVERY);
        let (movers_wait, actives_wait) = (due(&self.movers_pace), due(&self.actives_pace));
        if let (Some(a), Some(_)) = (&movers_wait, &actives_wait) {
            return Err(a.clone());
        }
        let ask = |wait: Option<String>, pace: &Mutex<Pace>, a: AlpacaAsk| match wait {
            Some(w) => Err(w),
            None => {
                let r = self.ask(&a, now);
                pace.lock()
                    .expect("pace")
                    .done(now, ALPACA_LISTS_EVERY, r.is_ok());
                r
            }
        };
        let movers = ask(movers_wait.clone(), &self.movers_pace, AlpacaAsk::Movers);
        let actives = ask(actives_wait.clone(), &self.actives_pace, AlpacaAsk::Actives);
        let resting = |w: &Option<String>| w.is_some();
        if let (Err(a), Err(b)) = (&movers, &actives) {
            return Err(if resting(&movers_wait) {
                b.clone()
            } else if resting(&actives_wait) || a == b {
                a.clone()
            } else {
                format!("movers: {a}; most active: {b}")
            });
        }
        let open = opened_today(now);
        let today = |t: Option<DateTime<Utc>>| open.is_some_and(|o| t.is_some_and(|t| t >= o));
        let mut out = vec![];
        if let Ok(v) = movers {
            let (at, rows) = parse_alpaca_movers(&v);
            if today(at) {
                let losers = parse_alpaca_losers(&v);
                let listed = rows
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (m, ALPACA_MOVERS, u32::try_from(i + 1).ok()))
                    .chain(losers.iter().map(|m| (m, ALPACA_LOSERS, None)));
                for (m, feed, rank) in listed {
                    out.push(Found {
                        symbol: m.symbol.clone(),
                        feed,
                        rank,
                        at: at.unwrap_or(now),
                        print: Some(Print {
                            symbol: m.symbol.clone(),
                            last: Some(m.price),
                            bid: None,
                            ask: None,
                            prev_close: m.change.map(|c| m.price - c).filter(|p| *p > 0.0),
                            change_pct: Some(m.change_pct),
                            volume: None,
                            high: None,
                            low: None,
                            open: None,
                            week52_high: None,
                            week52_low: None,
                            regular_last: None,
                            print_at: None,
                            realtime: None,
                            exchange: None,
                            asset_sub_type: None,
                            source: feed,
                            tape: Tape::Whole,
                            read_at: now,
                        }),
                    });
                }
            } else if !rows.is_empty() {
                let Some(at) = at else {
                    return Ok(out);
                };
                *self.last.lock().expect("last") = Some(LastSession {
                    at,
                    source: ALPACA_MOVERS.into(),
                    rows: rows
                        .iter()
                        .take(LAST_SESSION_ROWS)
                        .map(|m| LastRow {
                            symbol: m.symbol.clone(),
                            change_pct: Some(m.change_pct),
                            price: Some(m.price),
                            volume: None,
                            sources: vec![ALPACA_MOVERS.into()],
                        })
                        .collect(),
                });
            }
        }
        if let Ok(v) = actives {
            let (at, rows) = parse_alpaca_actives(&v);
            if today(at) {
                out.extend(rows.into_iter().map(|(symbol, _)| Found {
                    symbol,
                    feed: ALPACA_ACTIVE,
                    rank: None,
                    at: now,
                    print: None,
                }));
            }
        }
        Ok(out)
    }

    fn last_session(&self) -> Option<LastSession> {
        self.last.lock().expect("last").clone()
    }
}

pub struct AlpacaOvernight {
    pub read: AlpacaRead,
    pub ledger: Arc<Ledger>,
    pace: Mutex<Pace>,
    off: Mutex<Option<(NaiveDate, String)>>,
}

impl AlpacaOvernight {
    pub fn new(read: AlpacaRead, ledger: Arc<Ledger>) -> Self {
        Self {
            read,
            ledger,
            pace: Mutex::new(Pace::default()),
            off: Mutex::new(None),
        }
    }
}

fn not_in_plan(e: &str) -> bool {
    let e = e.to_ascii_lowercase();
    e.contains("subscription") || e.contains("not entitled")
}

impl Feed for AlpacaOvernight {
    fn name(&self) -> &'static str {
        ALPACA_OVERNIGHT
    }

    fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
        if !is_overnight(now) {
            return Err("asked only 8 pm to 4 am New York".into());
        }
        let day = calendar::scanner_day(now);
        if let Some((d, why)) = self.off.lock().expect("off").as_ref()
            && *d == day
        {
            return Err(why.clone());
        }
        if let Some(w) = self.pace.lock().expect("pace").wait(now, OVERNIGHT_EVERY) {
            return Err(w);
        }
        let list: Vec<String> = symbols
            .iter()
            .filter(|s| crate::vendors::alpaca_symbol_ok(s))
            .take(crate::vendors::ALPACA_SNAPSHOT_MAX)
            .cloned()
            .collect();
        if list.is_empty() {
            return Ok(vec![]);
        }
        self.ledger.take(now)?;
        let r = json_of((self.read)(&AlpacaAsk::Overnight(list)));
        self.pace
            .lock()
            .expect("pace")
            .done(now, OVERNIGHT_EVERY, r.is_ok());
        match r {
            Ok(v) => Ok(parse_alpaca_overnight(&v, now)),
            Err(e) if not_in_plan(&e) => {
                let why = format!(
                    "the Alpaca key's plan does not give the overnight feed ({e}); not asked again today"
                );
                *self.off.lock().expect("off") = Some((day, why.clone()));
                Err(why)
            }
            Err(e) => Err(e),
        }
    }
}

pub type SchwabMoversRead =
    Box<dyn Fn(&str, DateTime<Utc>) -> Result<Vec<schwab::market::Mover>, String> + Send + Sync>;

pub struct SchwabMovers {
    pub read: SchwabMoversRead,
    pace: Mutex<Pace>,
    turn: Mutex<usize>,
    last: Mutex<Option<LastSession>>,
}

fn prior_close(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (today, t) = calendar::ny(now);
    let mut d = if calendar::is_trading_day(today) && t >= calendar::open_time() {
        today.pred_opt()?
    } else {
        today
    };
    for _ in 0..10 {
        if calendar::is_trading_day(d) && calendar::ny_time(d, 16, 0) <= now {
            return Some(calendar::ny_time(d, 16, 0));
        }
        d = d.pred_opt()?;
    }
    None
}

impl SchwabMovers {
    pub fn new(read: SchwabMoversRead) -> Self {
        Self {
            read,
            pace: Mutex::new(Pace::default()),
            turn: Mutex::new(0),
            last: Mutex::new(None),
        }
    }
}

impl Feed for SchwabMovers {
    fn name(&self) -> &'static str {
        SCHWAB_MOVERS
    }

    fn needs_current_print(&self) -> bool {
        true
    }

    fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        if let Some(w) = self
            .pace
            .lock()
            .expect("pace")
            .wait(now, SCHWAB_MOVERS_EVERY)
        {
            return Err(w);
        }
        let index = {
            let mut t = self.turn.lock().expect("turn");
            let i = *t % SCHWAB_MOVERS_INDEXES.len();
            *t = t.wrapping_add(1);
            SCHWAB_MOVERS_INDEXES[i]
        };
        let r = (self.read)(index, now);
        self.pace
            .lock()
            .expect("pace")
            .done(now, SCHWAB_MOVERS_EVERY, r.is_ok());
        let movers = r?;
        if opened_today(now).is_none() {
            let rows: Vec<LastRow> = movers
                .iter()
                .filter_map(|m| {
                    Some(LastRow {
                        symbol: m.symbol.clone(),
                        change_pct: Some(m.change_pct?),
                        price: m.last,
                        volume: m.volume,
                        sources: vec![SCHWAB_MOVERS.into()],
                    })
                })
                .take(LAST_SESSION_ROWS)
                .collect();
            if let (false, Some(at)) = (rows.is_empty(), prior_close(now)) {
                let mut last = self.last.lock().expect("last");
                let mut all = last
                    .take()
                    .filter(|l| l.at == at)
                    .map(|l| l.rows)
                    .unwrap_or_default();
                for r in rows {
                    if !all.iter().any(|x| x.symbol == r.symbol) {
                        all.push(r);
                    }
                }
                all.sort_by(|a, b| {
                    b.change_pct
                        .unwrap_or(f64::MIN)
                        .total_cmp(&a.change_pct.unwrap_or(f64::MIN))
                });
                all.truncate(LAST_SESSION_ROWS);
                *last = Some(LastSession {
                    at,
                    source: SCHWAB_MOVERS.into(),
                    rows: all,
                });
            }
            return Ok(vec![]);
        }
        Ok(movers
            .into_iter()
            .enumerate()
            .map(|(i, m)| Found {
                symbol: m.symbol,
                feed: SCHWAB_MOVERS,
                rank: u32::try_from(i + 1).ok(),
                at: now,
                print: None,
            })
            .collect())
    }

    fn last_session(&self) -> Option<LastSession> {
        self.last.lock().expect("last").clone()
    }
}

/// Webull's ranking period for the session now, or none outside 4 am to 8 pm
/// on a trading day.
pub fn webull_rank_type(now: DateTime<Utc>) -> Option<&'static str> {
    let (day, t) = calendar::ny(now);
    if !calendar::is_trading_day(day) {
        return None;
    }
    let at = |h, m| NaiveTime::from_hms_opt(h, m, 0).expect("time");
    if t < at(4, 0) || t >= at(20, 0) {
        None
    } else if t < calendar::open_time() {
        Some("PRE_MARKET")
    } else if t < at(16, 0) {
        Some("DAY_1")
    } else {
        Some("AFTER_MARKET")
    }
}

/// Reads Webull's ranking for a rank type: gainers, or losers when the flag is set.
pub type WebullRead = Box<dyn Fn(&'static str, bool) -> Result<Vec<String>, String> + Send + Sync>;

fn quote_symbol_ok(s: &str) -> bool {
    schwab::market::symbol_ok(s) && !s.contains('$') && !s.contains('/')
}

pub struct WebullGainers {
    pub read: WebullRead,
    pub ledger: Arc<Ledger>,
    pace: Mutex<Pace>,
    losers_pace: Mutex<Pace>,
    losers_said: Mutex<Option<Result<usize, String>>>,
    losers_failed: Mutex<Option<String>>,
}

impl WebullGainers {
    pub fn new(read: WebullRead, ledger: Arc<Ledger>) -> Self {
        Self {
            read,
            ledger,
            pace: Mutex::new(Pace::default()),
            losers_pace: Mutex::new(Pace::default()),
            losers_said: Mutex::new(None),
            losers_failed: Mutex::new(None),
        }
    }

    fn losers(&self, rank_type: &'static str, now: DateTime<Utc>) -> Vec<String> {
        let mut pace = self.losers_pace.lock().expect("pace");
        let mut failed = self.losers_failed.lock().expect("pace");
        let said = if let Some(w) = pace.wait(now, WEBULL_EVERY) {
            Err(match failed.as_deref() {
                Some(e) => format!("{e}; {w}"),
                None => w,
            })
        } else {
            self.ledger.note(now);
            let r = (self.read)(rank_type, true);
            pace.done(now, WEBULL_EVERY, r.is_ok());
            *failed = r.as_ref().err().cloned();
            match r {
                Ok(v) => {
                    *self.losers_said.lock().expect("pace") = Some(Ok(v.len()));
                    return v;
                }
                Err(e) => Err(e),
            }
        };
        *self.losers_said.lock().expect("pace") = Some(said);
        vec![]
    }
}

impl Feed for WebullGainers {
    fn name(&self) -> &'static str {
        WEBULL_GAINERS
    }

    fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        let Some(rank_type) = webull_rank_type(now) else {
            return Err("asked only 4 am to 8 pm New York on a trading day".into());
        };
        if let Some(w) = self.pace.lock().expect("pace").wait(now, WEBULL_EVERY) {
            return Err(w);
        }
        self.ledger.note(now);
        let r = (self.read)(rank_type, false);
        let losers = if r.is_ok() {
            self.losers(rank_type, now)
        } else {
            vec![]
        };
        self.pace
            .lock()
            .expect("pace")
            .done(now, WEBULL_EVERY, r.is_ok());
        let found = |list: Vec<String>, feed: &'static str, ranked: bool| {
            list.into_iter()
                .map(|s| s.to_ascii_uppercase())
                .filter(|s| quote_symbol_ok(s))
                .enumerate()
                .map(move |(i, symbol)| Found {
                    symbol,
                    feed,
                    rank: ranked.then(|| u32::try_from(i + 1).ok()).flatten(),
                    at: now,
                    print: None,
                })
                .collect::<Vec<_>>()
        };
        let mut out = found(r?, WEBULL_GAINERS, true);
        out.extend(found(losers, WEBULL_LOSERS, false));
        Ok(out)
    }

    fn side_lines(&self) -> Vec<(&'static str, Result<usize, String>)> {
        self.losers_said
            .lock()
            .expect("pace")
            .take()
            .map(|r| vec![(WEBULL_LOSERS, r)])
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub(super) fn ny(d: (i32, u32, u32), h: u32, m: u32) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(d.0, d.1, d.2).unwrap(), h, m)
    }

    pub(super) fn reader(
        movers: Value,
        actives: Value,
    ) -> (AlpacaRead, Arc<Mutex<Vec<AlpacaAsk>>>) {
        let asked = Arc::new(Mutex::new(vec![]));
        let a = asked.clone();
        let read: AlpacaRead = Arc::new(move |ask: &AlpacaAsk| {
            a.lock().unwrap().push(ask.clone());
            Ok(match ask {
                AlpacaAsk::Movers => movers.to_string().into_bytes(),
                AlpacaAsk::Actives => actives.to_string().into_bytes(),
                AlpacaAsk::Overnight(_) => b"{}".to_vec(),
            })
        });
        (read, asked)
    }

    #[test]
    fn before_the_open_the_movers_list_is_the_last_session_only() {
        let movers = json!({"gainers": [{"symbol": "FDVS", "percent_change": 169.0, "change": 3.0, "price": 4.78}],
            "losers": [], "market_type": "stocks", "last_updated": "2026-12-04T21:00:00Z"});
        let actives = json!({"most_actives": [{"symbol": "FDVS", "volume": 1e8, "trade_count": 1}], "last_updated": "2026-12-04T21:00:00Z"});
        let (read, asked) = reader(movers, actives);
        let f = AlpacaLists::new(read, Arc::new(Ledger::default()));
        let sun = ny((2026, 12, 6), 19, 25);
        assert!(f.discover(sun).unwrap().is_empty());
        let last = f.last_session().unwrap();
        assert_eq!(last.rows[0].symbol, "FDVS");
        assert_eq!(asked.lock().unwrap().len(), 2);
        assert!(f.discover(sun + Duration::seconds(30)).is_err());
        assert_eq!(asked.lock().unwrap().len(), 2);
    }

    #[test]
    fn after_the_open_the_lists_are_today_s_finds_with_a_print() {
        let movers = json!({"gainers": [{"symbol": "ABCD", "percent_change": 40.0, "change": 2.0, "price": 7.0}], "last_updated": "2026-12-07T15:00:00Z"});
        let actives = json!({"most_actives": [{"symbol": "WXYZ", "volume": 5e6, "trade_count": 9}], "last_updated": "2026-12-07T15:00:00Z"});
        let (read, _) = reader(movers, actives);
        let f = AlpacaLists::new(read, Arc::new(Ledger::default()));
        let found = f.discover(ny((2026, 12, 7), 10, 5)).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].feed, ALPACA_MOVERS);
        let p = found[0].print.as_ref().unwrap();
        assert_eq!((p.change_pct, p.prev_close), (Some(40.0), Some(5.0)));
        assert_eq!(found[1].feed, ALPACA_ACTIVE);
        assert!(found[1].print.is_none());
    }

    #[test]
    fn the_ledger_holds_the_minute_and_failures_back_off() {
        let l = Ledger::default();
        let t = ny((2026, 12, 7), 10, 0);
        for _ in 0..ALPACA_PER_MINUTE {
            l.take(t).unwrap();
        }
        assert!(l.take(t).is_err());
        assert_eq!(l.used(t + Duration::seconds(61)), 0);
        let mut p = Pace::default();
        p.done(t, ALPACA_LISTS_EVERY, false);
        p.done(t, ALPACA_LISTS_EVERY, false);
        assert!(
            p.wait(t + Duration::seconds(90), ALPACA_LISTS_EVERY)
                .is_some()
        );
        assert!(
            p.wait(t + Duration::seconds(121), ALPACA_LISTS_EVERY)
                .is_none()
        );
    }

    #[test]
    fn overnight_prices_only_at_night_and_a_plan_without_them_is_not_asked_again() {
        let n = Arc::new(Mutex::new(0));
        let c = n.clone();
        let read: AlpacaRead = Arc::new(move |_| {
            *c.lock().unwrap() += 1;
            Err("HTTP 403 subscription does not permit".into())
        });
        let f = AlpacaOvernight::new(read, Arc::new(Ledger::default()));
        let syms = vec!["FDVS".to_string()];
        assert!(f.prints(&syms, ny((2026, 12, 7), 12, 0)).is_err());
        assert_eq!(*n.lock().unwrap(), 0);
        let night = ny((2026, 12, 7), 21, 0);
        assert!(f.prints(&syms, night).unwrap_err().contains("plan"));
        assert!(f.prints(&syms, night + Duration::minutes(15)).is_err());
        assert_eq!(*n.lock().unwrap(), 1);
        let v = json!({"FDVS": {"latestTrade": {"p": 5.0, "t": "2026-12-08T02:00:00Z"}, "prevDailyBar": {"c": 4.0}}});
        let p = parse_alpaca_overnight(&v, night);
        assert_eq!(p[0].change_pct, Some(25.0));
        assert_eq!(p[0].volume, None);
        assert_eq!(p[0].source, ALPACA_OVERNIGHT);
    }

    #[test]
    fn schwab_movers_take_one_index_a_turn_on_their_own_pace() {
        let asked = Arc::new(Mutex::new(vec![]));
        let a = asked.clone();
        let f = SchwabMovers::new(Box::new(move |i, _| {
            a.lock().unwrap().push(i.to_string());
            Ok(vec![schwab::market::Mover {
                symbol: "EVRL".into(),
                description: None,
                last: Some(2.37),
                net_change: Some(1.37),
                change_pct: Some(137.0),
                volume: Some(9e7),
            }])
        }));
        let t = ny((2026, 12, 7), 10, 0);
        let found = f.discover(t).unwrap();
        assert_eq!(found[0].feed, SCHWAB_MOVERS);
        assert!(f.discover(t + Duration::seconds(60)).is_err());
        f.discover(t + Duration::seconds(121)).unwrap();
        assert_eq!(*asked.lock().unwrap(), vec!["NASDAQ", "NYSE"]);
    }

    #[test]
    fn webull_gainers_ask_the_session_s_ranking_once_a_minute_and_back_off() {
        let asked = Arc::new(Mutex::new(vec![]));
        let fail = Arc::new(Mutex::new(false));
        let (a, f) = (asked.clone(), fail.clone());
        let ledger = Arc::new(Ledger::default());
        let feed = WebullGainers::new(
            Box::new(move |rank, losers| {
                if losers {
                    return Ok(vec![]);
                }
                a.lock().unwrap().push(rank);
                if *f.lock().unwrap() {
                    Err("Webull answered 500".into())
                } else {
                    Ok(vec!["abcd".to_string(), "WXYZ".to_string()])
                }
            }),
            ledger.clone(),
        );
        let day = (2026, 12, 7);
        assert!(feed.discover(ny(day, 3, 59)).is_err());
        assert!(feed.discover(ny((2026, 12, 6), 10, 0)).is_err(), "Sunday");
        let found = feed.discover(ny(day, 7, 0)).unwrap();
        assert_eq!(found[0].symbol, "ABCD");
        assert_eq!(found[0].feed, WEBULL_GAINERS);
        assert_eq!(found[0].rank, Some(1));
        assert!(
            found.iter().all(|f| f.print.is_none()),
            "counted once quoted"
        );
        assert!(
            feed.discover(ny(day, 7, 0) + Duration::seconds(30))
                .is_err()
        );
        assert_eq!(ledger.used(ny(day, 7, 0) + Duration::seconds(30)), 2);
        feed.discover(ny(day, 10, 0)).unwrap();
        feed.discover(ny(day, 16, 30)).unwrap();
        assert!(feed.discover(ny(day, 20, 0)).is_err());
        assert_eq!(
            *asked.lock().unwrap(),
            vec!["PRE_MARKET", "DAY_1", "AFTER_MARKET"]
        );
        *fail.lock().unwrap() = true;
        let t = ny((2026, 12, 8), 10, 0);
        assert!(feed.discover(t).is_err());
        assert!(feed.discover(t + Duration::seconds(30)).is_err());
        assert_eq!(
            asked.lock().unwrap().len(),
            4,
            "a failure waits its back-off"
        );
        assert!(feed.discover(t + Duration::seconds(61)).is_err());
        assert_eq!(asked.lock().unwrap().len(), 5);
        assert!(feed.discover(t + Duration::seconds(121)).is_err());
        assert_eq!(
            asked.lock().unwrap().len(),
            5,
            "the second wait is two minutes"
        );
    }

    #[test]
    fn webull_symbols_outside_schwab_s_quote_rule_never_reach_the_list_and_losers_come_with_them() {
        let asked = Arc::new(Mutex::new(vec![]));
        let a = asked.clone();
        let feed = WebullGainers::new(
            Box::new(move |_, losers| {
                a.lock().unwrap().push(losers);
                Ok(if losers {
                    vec!["DOWN".to_string(), "BAD_ONE".to_string()]
                } else {
                    vec![
                        "ABCD".to_string(),
                        "A_B".to_string(),
                        "THIRTEENCHARS".to_string(),
                        "BRK.B".to_string(),
                    ]
                })
            }),
            Arc::new(Ledger::default()),
        );
        let found = feed.discover(ny((2026, 12, 7), 10, 0)).unwrap();
        let got: Vec<(&str, &str, Option<u32>)> = found
            .iter()
            .map(|f| (f.symbol.as_str(), f.feed, f.rank))
            .collect();
        assert_eq!(
            got,
            vec![
                ("ABCD", WEBULL_GAINERS, Some(1)),
                ("BRK.B", WEBULL_GAINERS, Some(2)),
                ("DOWN", WEBULL_LOSERS, None),
            ]
        );
        assert_eq!(*asked.lock().unwrap(), vec![false, true]);
    }

    #[test]
    fn a_failed_losers_read_is_said_and_waits_its_own_back_off() {
        let asked = Arc::new(Mutex::new(vec![]));
        let a = asked.clone();
        let feed = WebullGainers::new(
            Box::new(move |_, losers| {
                a.lock().unwrap().push(losers);
                if losers {
                    Err("Webull answered 417: no ranking".into())
                } else {
                    Ok(vec!["ABCD".to_string()])
                }
            }),
            Arc::new(Ledger::default()),
        );
        let t = ny((2026, 12, 7), 10, 0);
        assert_eq!(feed.discover(t).unwrap().len(), 1);
        let said = feed.side_lines();
        assert_eq!(said[0].0, WEBULL_LOSERS);
        assert_eq!(said[0].1, Err("Webull answered 417: no ranking".into()));
        assert!(feed.side_lines().is_empty(), "said once");
        feed.discover(t + Duration::seconds(60)).unwrap();
        assert_eq!(
            *asked.lock().unwrap(),
            vec![false, true, false, true],
            "the first wait is one minute"
        );
        feed.discover(t + Duration::seconds(120)).unwrap();
        assert_eq!(
            asked.lock().unwrap().len(),
            5,
            "the second wait is two minutes"
        );
        let w = feed.side_lines()[0].1.clone().unwrap_err();
        assert!(w.starts_with("Webull answered 417: no ranking; "), "{w}");
    }

    #[test]
    fn alpaca_s_movers_answer_gives_its_losers_too_at_no_extra_read() {
        let movers = json!({"gainers": [{"symbol": "UPPP", "percent_change": 40.0, "change": 2.0, "price": 7.0}],
            "losers": [{"symbol": "DOWN", "percent_change": -35.0, "change": -3.5, "price": 6.5}],
            "market_type": "stocks", "last_updated": "2026-12-07T15:00:00Z"});
        let actives = json!({"most_actives": [], "last_updated": "2026-12-07T15:00:00Z"});
        let (read, asked) = reader(movers, actives);
        let f = AlpacaLists::new(read, Arc::new(Ledger::default()));
        let found = f.discover(ny((2026, 12, 7), 10, 5)).unwrap();
        let down = found.iter().find(|x| x.symbol == "DOWN").unwrap();
        assert_eq!(down.feed, ALPACA_LOSERS);
        assert_eq!(down.rank, None);
        assert_eq!(down.print.as_ref().unwrap().change_pct, Some(-35.0));
        assert_eq!(
            asked.lock().unwrap().len(),
            2,
            "movers and most active only"
        );
    }
}

#[cfg(test)]
mod dec4 {
    use super::tests::{ny, reader};
    use super::*;
    use crate::scanner::engine::{self, Given, Settings, State};
    use crate::scanner::feed::Sources;
    use serde_json::json;

    const MOVERS: &str = include_str!("fixtures/dec4_alpaca_movers.json");
    const ACTIVES: &str = include_str!("fixtures/dec4_alpaca_actives.json");
    const SCHWAB: &str = include_str!("fixtures/dec4_schwab_movers.json");

    struct Off;
    impl Feed for Off {
        fn name(&self) -> &'static str {
            "IBKR scan"
        }
        fn discover(&self, _now: DateTime<Utc>) -> Result<Vec<Found>, String> {
            Err("not asked: the Gateway is offline".into())
        }
        fn prints(&self, _s: &[String], _now: DateTime<Utc>) -> Result<Vec<Print>, String> {
            Err("Schwab is signed out".into())
        }
    }

    struct Quiet;
    impl Feed for Quiet {
        fn name(&self) -> &'static str {
            "stand-in"
        }
    }

    struct Quote(DateTime<Utc>);
    impl Feed for Quote {
        fn name(&self) -> &'static str {
            "Schwab quotes"
        }
        fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
            Ok(symbols
                .iter()
                .map(|s| Print {
                    symbol: s.clone(),
                    last: Some(2.0),
                    bid: None,
                    ask: None,
                    prev_close: Some(1.0),
                    change_pct: Some(if s == "FDVS" { 169.0 } else { 100.0 }),
                    volume: Some(500_000.0),
                    high: None,
                    low: None,
                    open: None,
                    week52_high: None,
                    week52_low: None,
                    regular_last: None,
                    print_at: Some(self.0),
                    realtime: None,
                    exchange: None,
                    asset_sub_type: None,
                    source: "Schwab quotes",
                    tape: Tape::Whole,
                    read_at: now,
                })
                .collect())
        }
    }

    fn sources(updated: Option<&str>) -> Sources {
        let mut movers: Value = serde_json::from_str(MOVERS).unwrap();
        let mut actives: Value = serde_json::from_str(ACTIVES).unwrap();
        if let Some(u) = updated {
            movers["last_updated"] = Value::String(u.into());
            actives["last_updated"] = Value::String(u.into());
        }
        let read: AlpacaRead = Arc::new(move |a: &AlpacaAsk| {
            Ok(match a {
                AlpacaAsk::Movers => movers.to_string().into_bytes(),
                AlpacaAsk::Actives => actives.to_string().into_bytes(),
                AlpacaAsk::Overnight(_) => b"{}".to_vec(),
            })
        });
        let schwab = schwab::market::parse_movers(&serde_json::from_str(SCHWAB).unwrap());
        let off: Arc<dyn Feed> = Arc::new(Off);
        let ledger = Arc::new(Ledger::default());
        Sources {
            market_wide: vec![
                off.clone(),
                Arc::new(AlpacaLists::new(read.clone(), ledger.clone())),
                Arc::new(SchwabMovers::new(Box::new(move |_, _| Ok(schwab.clone())))),
            ],
            sweep: None,
            prints: off.clone(),
            history: Arc::new(Quiet),
            float: Arc::new(Quiet),
            news: Arc::new(Quiet),
            instrument: None,
            overnight: Some(Arc::new(AlpacaOvernight::new(read, ledger))),
        }
    }

    fn run(src: &Sources, now: DateTime<Utc>) -> Value {
        let set = Settings {
            on: true,
            ..Settings::default()
        };
        let g = Given {
            now,
            settings: &set,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let mut st = State::default();
        engine::tick(src, &mut st, &g);
        engine::table(&st, &g, false)
    }

    fn syms(rows: &Value) -> Vec<String> {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| r["symbol"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn sunday_evening_shows_the_dec_4_runners_as_the_last_session() {
        let sun = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap(), 19, 25);
        let t = run(&sources(None), sun);
        let last = &t["last_session"];
        assert_eq!(last["label"], "last session (Fri 8:00 pm)");
        let got = syms(&last["rows"]);
        for s in ["FDVS", "EVRL", "EHGO"] {
            assert!(got.contains(&s.to_string()), "{s} missing: {got:?}");
        }
        assert_eq!(got[0], "FDVS");
        assert!(!got.contains(&"LOSR".to_string()));
        assert!(t["rows"].as_array().unwrap().is_empty(), "{}", t["rows"]);
        let ehgo = last["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["symbol"] == "EHGO")
            .unwrap();
        assert!(
            ehgo["sources"]
                .as_array()
                .unwrap()
                .contains(&"Schwab movers".into())
        );
        assert_eq!(
            t["feeds"]["IBKR scan"]["words"],
            "not asked: the Gateway is offline"
        );
    }

    #[test]
    fn friday_after_the_open_the_dec_4_runners_are_rows_with_their_source() {
        let fri = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 15, 0);
        let mut src = sources(Some("2026-12-04T19:59:00Z"));
        src.prints = Arc::new(Quote(fri - Duration::seconds(30)));
        let t = run(&src, fri);
        let rows = &t["rows"];
        let got = syms(rows);
        for s in ["FDVS", "EVRL", "EHGO"] {
            assert!(got.contains(&s.to_string()), "{s} missing: {got:?}");
        }
        let fdvs = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["symbol"] == "FDVS")
            .unwrap();
        assert_eq!(fdvs["change_pct"], 169.0);
        let by = fdvs["found_by"].as_array().unwrap();
        assert!(by.contains(&"Alpaca movers".into()) && by.contains(&"Schwab movers".into()));
        assert!(t["last_session"].is_null());
    }

    #[test]
    fn schwab_gives_no_live_rows_before_the_session_has_prints() {
        let schwab = schwab::market::parse_movers(&serde_json::from_str(SCHWAB).unwrap());
        for when in [
            calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap(), 19, 25),
            calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 7, 0),
            calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 29),
        ] {
            let s = schwab.clone();
            let f = SchwabMovers::new(Box::new(move |_, _| Ok(s.clone())));
            assert!(f.discover(when).unwrap().is_empty());
            let last = f.last_session().unwrap();
            assert_eq!(
                last.at,
                calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 16, 0)
            );
            assert!(!last.rows.is_empty());
        }
        let s = schwab.clone();
        let f = SchwabMovers::new(Box::new(move |_, _| Ok(s.clone())));
        let open = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 31);
        let found = f.discover(open).unwrap();
        assert!(!found.is_empty() && f.needs_current_print());
        assert!(found.iter().all(|x| x.print.is_none()));
    }

    #[test]
    fn at_931_a_schwab_mover_is_live_only_after_a_current_print() {
        let open = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 31);
        let schwab_live = |t: &Value| {
            t["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| {
                    r["found_by"]
                        .as_array()
                        .unwrap()
                        .contains(&"Schwab movers".into())
                })
                .count()
        };
        let set = Settings {
            on: true,
            ..Settings::default()
        };
        let g = |now| Given {
            now,
            settings: &set,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let mut src = sources(None);
        src.prints = Arc::new(Quote(calendar::ny_time(
            NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(),
            15,
            59,
        )));
        let mut st = State::default();
        engine::tick(&src, &mut st, &g(open));
        engine::tick(&src, &mut st, &g(open + Duration::seconds(12)));
        let t = engine::table(&st, &g(open + Duration::seconds(12)), false);
        assert_eq!(schwab_live(&t), 0, "{}", t["rows"]);
        assert!(!st.pending.is_empty());
        let last = &t["last_session"];
        assert!(last.is_null() || !last["rows"].as_array().unwrap().is_empty());
        src.prints = Arc::new(Quote(open + Duration::seconds(125)));
        engine::tick(&src, &mut st, &g(open + Duration::seconds(130)));
        let t = engine::table(&st, &g(open + Duration::seconds(130)), false);
        assert!(schwab_live(&t) > 0, "{}", t["rows"]);
    }

    struct Names(Mutex<Vec<String>>);
    impl Feed for Names {
        fn name(&self) -> &'static str {
            "Schwab movers"
        }
        fn needs_current_print(&self) -> bool {
            true
        }
        fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, s)| Found {
                    symbol: s.clone(),
                    feed: "Schwab movers",
                    rank: Some(i as u32),
                    at: now,
                    print: None,
                })
                .collect())
        }
    }

    fn names_sources(names: &Arc<Names>, prints: Arc<dyn Feed>) -> Sources {
        let mut src = sources(None);
        src.market_wide = vec![names.clone()];
        src.prints = prints;
        src
    }

    fn given(set: &Settings, now: DateTime<Utc>) -> Given<'_> {
        Given {
            now,
            settings: set,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        }
    }

    struct Asked(Mutex<Vec<String>>, Mutex<DateTime<Utc>>);
    impl Feed for Asked {
        fn name(&self) -> &'static str {
            "Schwab quotes"
        }
        fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
            self.0.lock().unwrap().extend(symbols.iter().cloned());
            Quote(*self.1.lock().unwrap()).prints(symbols, now)
        }
    }

    #[test]
    fn a_pending_symbol_another_feed_made_is_still_asked_and_turns_live() {
        let open = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 31);
        let set = Settings {
            on: true,
            ..Settings::default()
        };
        let names = Arc::new(Names(Mutex::new(vec!["ZZZZ".into()])));
        let stale = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 15, 59);
        let asked = Arc::new(Asked(Mutex::new(vec![]), Mutex::new(stale)));
        let src = names_sources(&names, asked.clone());
        let mut st = State::default();
        st.syms
            .entry("ZZZZ".into())
            .or_default()
            .found_by
            .insert("IBKR scan");
        engine::tick(&src, &mut st, &given(&set, open));
        assert!(st.pending.contains_key("ZZZZ"));
        let later = open + Duration::seconds(125);
        *asked.1.lock().unwrap() = later;
        engine::tick(&src, &mut st, &given(&set, later));
        assert!(asked.0.lock().unwrap().contains(&"ZZZZ".to_string()));
        assert!(st.pending.is_empty());
        assert!(st.syms["ZZZZ"].found_by.contains("Schwab movers"));
    }

    #[test]
    fn a_new_name_is_quoted_on_the_next_short_read_with_a_full_list() {
        let open = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 31);
        let set = Settings {
            on: true,
            ..Settings::default()
        };
        let names = Arc::new(Names(Mutex::new(vec![])));
        let asked = Arc::new(Asked(Mutex::new(vec![]), Mutex::new(open)));
        let src = names_sources(&names, asked.clone());
        let mut st = State {
            day: Some(calendar::scanner_day(open)),
            ..Default::default()
        };
        let held: Vec<String> = (0..engine::SHORT_LIST_MAX + 5)
            .map(|i| format!("H{i:02}"))
            .collect();
        for p in Quote(open).prints(&held, open).unwrap() {
            let sym = p.symbol.clone();
            st.syms.entry(sym).or_default().print = Some(p);
        }
        engine::tick(&src, &mut st, &given(&set, open));
        asked.0.lock().unwrap().clear();
        *names.0.lock().unwrap() = vec!["NEWX".into()];
        let next = open + Duration::seconds(61);
        engine::tick(&src, &mut st, &given(&set, next));
        let got = asked.0.lock().unwrap().clone();
        assert!(got.contains(&"NEWX".to_string()), "{got:?}");
        assert!(got.len() <= engine::READ_MAX);
        assert!(st.syms["NEWX"].found_by.contains("Schwab movers"));
        assert!(st.fresh.is_empty());
    }

    #[test]
    fn a_symbol_that_starts_trading_after_forty_minutes_is_asked_and_turns_live() {
        let open = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 31);
        let set = Settings {
            on: true,
            ..Settings::default()
        };
        let names = Arc::new(Names(Mutex::new(vec!["LATE".into()])));
        let stale = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 15, 59);
        let asked = Arc::new(Asked(Mutex::new(vec![]), Mutex::new(stale)));
        let src = names_sources(&names, asked.clone());
        let mut st = State::default();
        engine::tick(&src, &mut st, &given(&set, open));
        let later = open + Duration::minutes(40);
        *asked.1.lock().unwrap() = later;
        engine::tick(&src, &mut st, &given(&set, later));
        assert!(st.pending.is_empty());
        assert!(st.syms["LATE"].found_by.contains("Schwab movers"));
    }

    #[test]
    fn no_pending_symbol_is_asked_twice_within_two_minutes_and_a_day_roll_clears() {
        let open = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 31);
        let set = Settings {
            on: true,
            ..Settings::default()
        };
        let names = Arc::new(Names(Mutex::new(vec!["AAA".into()])));
        let stale = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 15, 59);
        let asked = Arc::new(Asked(Mutex::new(vec![]), Mutex::new(stale)));
        let src = names_sources(&names, asked.clone());
        let mut st = State::default();
        let count = |a: &Arc<Asked>| a.0.lock().unwrap().iter().filter(|s| *s == "AAA").count();
        for i in 0..10 {
            engine::tick(
                &src,
                &mut st,
                &given(&set, open + Duration::seconds(12 * i)),
            );
        }
        assert_eq!(count(&asked), 1);
        engine::tick(&src, &mut st, &given(&set, open + Duration::seconds(121)));
        assert_eq!(count(&asked), 2);
        let next = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(), 9, 31);
        *names.0.lock().unwrap() = vec![];
        engine::tick(&src, &mut st, &given(&set, next));
        assert!(st.pending.is_empty());
    }

    #[test]
    fn a_full_queue_drops_the_most_asked_never_printed_symbol() {
        let open = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 31);
        let set = Settings {
            on: true,
            ..Settings::default()
        };
        let all: Vec<String> = (0..engine::PENDING_MAX)
            .map(|i| format!("S{i:02}"))
            .collect();
        let names = Arc::new(Names(Mutex::new(all)));
        let stale = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 15, 59);
        let src = names_sources(&names, Arc::new(Quote(stale)));
        let mut st = State::default();
        engine::tick(&src, &mut st, &given(&set, open));
        assert_eq!(st.pending.len(), engine::PENDING_MAX);
        st.pending.get_mut("S07").unwrap().asks = 5;
        st.pending.get_mut("S09").unwrap().asks = 5;
        *names.0.lock().unwrap() = vec!["FRESH".into()];
        engine::tick(&src, &mut st, &given(&set, open + Duration::seconds(61)));
        assert_eq!(st.pending.len(), engine::PENDING_MAX);
        assert!(st.pending.contains_key("FRESH"));
        assert!(!st.pending.contains_key("S07"));
        assert!(st.pending.contains_key("S09"));
        *names.0.lock().unwrap() = vec!["S07".into()];
        engine::tick(&src, &mut st, &given(&set, open + Duration::seconds(122)));
        assert!(st.pending.contains_key("S07"));
        assert!(st.pending["S07"].asks <= 1);
        assert!(!st.pending.contains_key("S09"));
    }

    #[test]
    fn the_pending_lane_makes_no_reads_beyond_the_short_list_turn() {
        let open = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 31);
        let set = Settings {
            on: true,
            ..Settings::default()
        };
        let all: Vec<String> = (0..engine::PENDING_MAX)
            .map(|i| format!("S{i:02}"))
            .collect();
        let names = Arc::new(Names(Mutex::new(all)));
        let stale = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(), 15, 59);
        let asked = Arc::new(Asked(Mutex::new(vec![]), Mutex::new(stale)));
        let src = names_sources(&names, asked.clone());
        let mut st = State::default();
        engine::tick(&src, &mut st, &given(&set, open));
        let got = asked.0.lock().unwrap().clone();
        assert!(got.len() <= engine::READ_MAX);
        let mut u = got.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), got.len());
        engine::tick(&src, &mut st, &given(&set, open + Duration::seconds(5)));
        assert_eq!(asked.0.lock().unwrap().len(), got.len());
    }

    #[test]
    fn a_refused_movers_endpoint_backs_off_on_its_own() {
        let n = Arc::new(Mutex::new((0, 0)));
        let c = n.clone();
        let read: AlpacaRead = Arc::new(move |a: &AlpacaAsk| match a {
            AlpacaAsk::Movers => {
                c.lock().unwrap().0 += 1;
                Err("HTTP 403".into())
            }
            _ => {
                c.lock().unwrap().1 += 1;
                Ok(br#"{"most_actives": [], "last_updated": "2026-12-07T15:00:00Z"}"#.to_vec())
            }
        });
        let f = AlpacaLists::new(read, Arc::new(Ledger::default()));
        let t = ny((2026, 12, 7), 10, 0);
        f.discover(t).unwrap();
        f.discover(t + Duration::seconds(61)).unwrap();
        assert_eq!(*n.lock().unwrap(), (2, 2));
        let _ = f.discover(t + Duration::seconds(122));
        assert_eq!(n.lock().unwrap().0, 2);
        assert_eq!(n.lock().unwrap().1, 3);
    }

    #[test]
    fn a_list_without_its_own_time_is_not_a_last_session() {
        let movers = json!({"gainers": [{"symbol": "FDVS", "percent_change": 9.0, "price": 4.0}]});
        let (read, _) = reader(movers, json!({"most_actives": []}));
        let f = AlpacaLists::new(read, Arc::new(Ledger::default()));
        f.discover(calendar::ny_time(
            NaiveDate::from_ymd_opt(2026, 12, 6).unwrap(),
            19,
            0,
        ))
        .unwrap();
        assert!(f.last_session().is_none());
    }

    #[test]
    fn only_a_plan_answer_stops_the_overnight_reads_for_the_day() {
        assert!(!not_in_plan("HTTP 401"));
        assert!(!not_in_plan("HTTP 422"));
        assert!(not_in_plan(
            "HTTP 403 subscription does not permit querying"
        ));
        let n = Arc::new(Mutex::new(0));
        let c = n.clone();
        let read: AlpacaRead = Arc::new(move |_| {
            *c.lock().unwrap() += 1;
            Err("HTTP 401".into())
        });
        let f = AlpacaOvernight::new(read, Arc::new(Ledger::default()));
        let syms = vec!["FDVS".to_string()];
        let night = ny((2026, 12, 7), 21, 0);
        assert_eq!(f.prints(&syms, night).unwrap_err(), "HTTP 401");
        assert!(f.prints(&syms, night + Duration::seconds(30)).is_err());
        f.prints(&syms, night + Duration::minutes(2)).unwrap_err();
        assert_eq!(*n.lock().unwrap(), 2);
    }
}
