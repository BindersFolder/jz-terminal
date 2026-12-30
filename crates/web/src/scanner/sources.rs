use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use engine::calendar;
use schwab::market::{Lane, Lanes, Market};

use crate::no_news::is_story;

use super::feed::{
    BarVolumes, CandleBar, DailyBar, DayVolumes, Feed, FloatRead, Found, LatestHeadline, MinuteBar,
    MinuteBars, News, NewsSnapshot, Print, Tape,
};
use super::sec;

pub const SCHWAB: &str = "Schwab";
pub const SWEEP: &str = "Schwab sweep";
pub const WEBULL_SCANNER: &str = "Webull";
pub const ALPACA_SCANNER: &str = "Alpaca";
pub const SEC: &str = "SEC";
pub const STORED_NEWS: &str = "the terminal's news";

const WEBULL_PRINT_CHUNK: usize = 50;
const WEBULL_SWEEP_RESERVE: usize = 40;
const WEBULL_PRINT_RESERVE: usize = 15;
const ALPACA_PRINT_CHUNK: usize = 50;

pub fn since_close(now: DateTime<Utc>) -> DateTime<Utc> {
    let mut d = calendar::scanner_day(now) - Duration::days(1);
    for _ in 0..10 {
        if calendar::is_trading_day(d) {
            break;
        }
        d -= Duration::days(1);
    }
    let t = calendar::close_time(d);
    calendar::ny_time(d, t.hour(), t.minute())
}

/// From when a headline counts as news: the hours that are set, or the last close if that is earlier.
pub fn news_since(now: DateTime<Utc>, hours: u32) -> DateTime<Utc> {
    since_close(now).min(now - Duration::hours(i64::from(hours)))
}

fn print_of(q: &schwab::market::Quote, now: DateTime<Utc>) -> Print {
    Print {
        symbol: q.symbol.to_ascii_uppercase(),
        last: q.last,
        bid: q.bid,
        ask: q.ask,
        prev_close: q.prev_close,
        change_pct: q.net_pct,
        volume: q.volume,
        high: q.high,
        low: q.low,
        open: q.open,
        week52_high: q.week52_high,
        week52_low: q.week52_low,
        regular_last: q.regular_last,
        print_at: q.trade_time.and_then(DateTime::from_timestamp_millis),
        realtime: q.realtime,
        exchange: q.exchange.clone(),
        asset_sub_type: q.asset_sub_type.clone(),
        source: SCHWAB,
        tape: Tape::Whole,
        read_at: now,
    }
}

/// The names a sweep goes through, a batch at a time.
struct Universe {
    batch: usize,
    names: Mutex<Vec<String>>,
    cursor: Mutex<usize>,
}

impl Universe {
    fn by(batch: usize) -> Self {
        Self {
            batch,
            names: Mutex::new(vec![]),
            cursor: Mutex::new(0),
        }
    }

    fn set(&self, symbols: &[String]) {
        *self.names.lock().expect("universe") = symbols.to_vec();
        *self.cursor.lock().expect("cursor") = 0;
    }

    fn next_batch(&self) -> Vec<String> {
        let u = self.names.lock().expect("universe");
        if u.is_empty() {
            return vec![];
        }
        let mut c = self.cursor.lock().expect("cursor");
        if *c >= u.len() {
            *c = 0;
        }
        let end = (*c + self.batch).min(u.len());
        let out = u[*c..end].to_vec();
        *c = end;
        out
    }

    /// The next batch as `prints` reads it.
    fn discover(
        &self,
        feed: &'static str,
        now: DateTime<Utc>,
        prints: impl Fn(&[String]) -> Result<Vec<Print>, String>,
    ) -> Result<Vec<Found>, String> {
        let batch = self.next_batch();
        if batch.is_empty() {
            return Ok(vec![]);
        }
        Ok(prints(&batch)?
            .into_iter()
            .map(|p| Found {
                symbol: p.symbol.clone(),
                feed,
                rank: None,
                at: now,
                print: Some(p),
            })
            .collect())
    }
}

/// Each day's volume, and the candles whose prices can be.
fn days_of(all: Vec<DailyBar>) -> (Vec<(NaiveDate, f64)>, Vec<DailyBar>) {
    let days = all.iter().map(|b| (b.date, b.volume)).collect();
    let sound = |b: &DailyBar| {
        [b.open, b.high, b.low, b.close, b.volume]
            .iter()
            .all(|v| v.is_finite())
            && b.low > 0.0
            && b.high >= b.low
            && b.close > 0.0
            && b.volume >= 0.0
    };
    (days, all.into_iter().filter(sound).collect())
}

pub struct SchwabFeed {
    pub root: PathBuf,
    pub client: schwab::Client,
    pub lanes: Arc<Lanes>,
    pub others: Box<dyn Fn() -> usize + Send + Sync>,
    universe: Universe,
    fundamentals: Mutex<HashMap<String, schwab::market::Fundamental>>,
}

impl SchwabFeed {
    pub fn new(
        root: PathBuf,
        client: schwab::Client,
        lanes: Arc<Lanes>,
        others: Box<dyn Fn() -> usize + Send + Sync>,
    ) -> Self {
        Self {
            root,
            client,
            lanes,
            others,
            universe: Universe::by(schwab::market::QUOTES_MAX),
            fundamentals: Mutex::new(HashMap::new()),
        }
    }

    fn market(&self) -> Market<'_> {
        self.lanes.set_others((self.others)());
        self.lanes
            .set_probe(schwab::market::probe_running(&self.root));
        Market {
            root: &self.root,
            client: &self.client,
            lanes: &self.lanes,
        }
    }
}

impl SchwabFeed {
    pub fn movers(
        &self,
        index: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<schwab::market::Mover>, String> {
        self.market()
            .movers(index, "PERCENT_CHANGE_UP", Lane::Scanner, now)
            .map_err(|e| e.words())
    }

    pub fn fundamental(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<schwab::market::Fundamental>, String> {
        let sym = symbol.trim().to_ascii_uppercase();
        if let Some(hit) = self
            .fundamentals
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&sym)
            .cloned()
        {
            return Ok(Some(hit));
        }
        let qs = self
            .market()
            .scanner_quotes(std::slice::from_ref(&sym), Lane::Scanner, now)
            .map_err(|e| e.words())?;
        let mut cache = self.fundamentals.lock().unwrap_or_else(|p| p.into_inner());
        for q in &qs {
            if let Some(f) = &q.fundamental {
                cache.insert(q.symbol.to_ascii_uppercase(), f.clone());
            }
        }
        Ok(cache.get(&sym).cloned())
    }
}

impl Feed for SchwabFeed {
    fn name(&self) -> &'static str {
        SWEEP
    }

    fn set_universe(&self, symbols: &[String]) {
        self.universe.set(symbols);
    }

    fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        self.universe.discover(SWEEP, now, |b| self.prints(b, now))
    }

    fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
        let m = self.market();
        let mut out = vec![];
        for chunk in symbols.chunks(schwab::market::QUOTES_MAX) {
            let q = m
                .scanner_quotes(chunk, Lane::Scanner, now)
                .map_err(|e| e.words())?;
            if q.iter().any(|x| x.fundamental.is_some()) {
                let mut cache = self.fundamentals.lock().unwrap_or_else(|p| p.into_inner());
                for x in &q {
                    if let Some(f) = &x.fundamental {
                        cache.insert(x.symbol.to_ascii_uppercase(), f.clone());
                    }
                }
            }
            out.extend(q.iter().map(|q| print_of(q, now)));
        }
        Ok(out)
    }

    fn day_volumes(&self, symbol: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
        let pair = schwab::market::pair("1d", "3 M").ok_or("no such pair")?;
        let c = self
            .market()
            .bars(symbol, pair, false, Lane::Scanner, now)
            .map_err(|e| e.words())?;
        let daily = |b: schwab::market::Candle| {
            let t = DateTime::from_timestamp_millis(b.at_ms + 12 * 3_600_000)?;
            Some(DailyBar {
                date: calendar::ny(t).0,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: b.volume,
            })
        };
        let (days, candles) = days_of(c.into_iter().filter_map(daily).collect());
        Ok(DayVolumes {
            days,
            candles,
            split_adjusted: None,
            source: SCHWAB,
            tape: Tape::Whole,
            read_at: now,
        })
    }

    fn bar_volumes(&self, symbol: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
        let pair = schwab::market::pair("5m", "5 D").ok_or("no such pair")?;
        let c = self
            .market()
            .bars(symbol, pair, true, Lane::Scanner, now)
            .map_err(|e| e.words())?;
        let mut bars = Vec::with_capacity(c.len());
        let mut candles = Vec::with_capacity(c.len());
        for b in c {
            let Some(t) = DateTime::from_timestamp_millis(b.at_ms) else {
                continue;
            };
            bars.push((t, b.volume));
            candles.push(CandleBar {
                at: t,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: b.volume,
            });
        }
        Ok(BarVolumes {
            bars,
            candles,
            minutes: 5,
            source: SCHWAB,
            tape: Tape::Whole,
            read_at: now,
        })
    }

    fn minute_bars(&self, symbol: &str, now: DateTime<Utc>) -> Result<MinuteBars, String> {
        let pair = schwab::market::pair("1m", "1 D").ok_or("no such pair")?;
        let day_start = calendar::scanner_day_start(now);
        let c = self
            .market()
            .bars(symbol, pair, true, Lane::Scanner, now)
            .map_err(|e| e.words())?;
        Ok(MinuteBars {
            bars: c
                .into_iter()
                .filter_map(|b| {
                    let at = DateTime::from_timestamp_millis(b.at_ms)?;
                    (at >= day_start).then_some(MinuteBar {
                        at,
                        open: b.open,
                        high: b.high,
                        low: b.low,
                        close: b.close,
                        volume: b.volume,
                    })
                })
                .collect(),
            source: SCHWAB,
            tape: Tape::Whole,
            read_at: now,
        })
    }
}

pub type MapGet = Box<dyn Fn(DateTime<Utc>) -> Option<HashMap<String, u64>> + Send + Sync>;
pub type MapKeep = Box<dyn Fn(DateTime<Utc>, HashMap<String, u64>) + Send + Sync>;

pub type SubmissionsNote = Box<dyn Fn(&str, u64, &serde_json::Value, DateTime<Utc>) + Send + Sync>;
pub type FinnhubProfileFn =
    Box<dyn Fn(&str) -> Result<Option<serde_json::Value>, String> + Send + Sync>;

pub const FINNHUB_FLOAT: &str = "Finnhub";
pub const SCHWAB_FLOAT: &str = "Schwab";

pub trait SecOps: Send + Sync {
    fn tickers(&self) -> Result<serde_json::Value, String>;
    fn tickers_exchange(&self) -> Result<serde_json::Value, String>;
    fn concept(&self, cik: u64, tag: &str) -> Result<serde_json::Value, String>;
    fn taxonomy_concept(
        &self,
        cik: u64,
        taxonomy: &str,
        tag: &str,
    ) -> Result<serde_json::Value, String>;
    fn submissions(&self, cik: u64) -> Result<serde_json::Value, String>;
    fn document(
        &self,
        cik: u64,
        acc: &str,
        name: &str,
        most: u64,
    ) -> Result<(String, bool), String>;
}

impl SecOps for crate::vendors::Sec {
    fn tickers(&self) -> Result<serde_json::Value, String> {
        crate::vendors::Sec::tickers(self)
    }
    fn tickers_exchange(&self) -> Result<serde_json::Value, String> {
        crate::vendors::Sec::tickers_exchange(self)
    }
    fn concept(&self, cik: u64, tag: &str) -> Result<serde_json::Value, String> {
        crate::vendors::Sec::concept(self, cik, tag)
    }
    fn taxonomy_concept(
        &self,
        cik: u64,
        taxonomy: &str,
        tag: &str,
    ) -> Result<serde_json::Value, String> {
        crate::vendors::Sec::taxonomy_concept(self, cik, taxonomy, tag)
    }
    fn submissions(&self, cik: u64) -> Result<serde_json::Value, String> {
        crate::vendors::Sec::submissions(self, cik)
    }
    fn document(
        &self,
        cik: u64,
        acc: &str,
        name: &str,
        most: u64,
    ) -> Result<(String, bool), String> {
        crate::vendors::Sec::document(self, cik, acc, name, most)
    }
}

pub type SecDoorFn = Box<dyn Fn() -> Result<Box<dyn SecOps>, String> + Send + Sync>;

pub type SchwabFundamentalFn = Box<
    dyn Fn(&str, DateTime<Utc>) -> Result<Option<schwab::market::Fundamental>, String>
        + Send
        + Sync,
>;

pub struct SecFloatFeed {
    pub door: SecDoorFn,
    pub map: MapGet,
    pub keep: MapKeep,
    pub on_submissions: Option<SubmissionsNote>,
    pub finnhub_profile: Option<FinnhubProfileFn>,
    pub schwab_fundamental: Option<SchwabFundamentalFn>,
    pub exchange_merged_day: std::sync::Mutex<Option<NaiveDate>>,
}

impl SecFloatFeed {
    fn finnhub_ceiling(&self, symbol: &str, today: NaiveDate) -> Option<sec::Fact> {
        let ask = self.finnhub_profile.as_ref()?;
        let v = ask(symbol).ok().flatten()?;
        sec::finnhub_shares_ceiling(&v, today)
    }

    fn schwab_fund(&self, symbol: &str, now: DateTime<Utc>) -> Option<schwab::market::Fundamental> {
        let ask = self.schwab_fundamental.as_ref()?;
        ask(symbol, now).ok().flatten()
    }
}

fn schwab_fact(f: &schwab::market::Fundamental, today: NaiveDate) -> Option<sec::Fact> {
    let shares = f
        .shares_outstanding
        .filter(|s| (sec::MIN_SANE_SHARES..=1.0e12).contains(s))?;
    Some(sec::Fact {
        value: shares.round(),
        end: today,
        filed: today,
        form: "Schwab fundamental".into(),
        accn: String::new(),
    })
}

fn schwab_short_interest(f: &schwab::market::Fundamental, shares_hint: Option<f64>) -> Option<f64> {
    if let Some(si) = f.short_interest.filter(|v| v.is_finite() && *v > 0.0) {
        return Some(si.round());
    }
    let pct = f
        .short_int_to_float
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= 100.0)?;
    let base = shares_hint
        .or(f.shares_outstanding)
        .filter(|v| v.is_finite() && *v >= sec::MIN_SANE_SHARES)?;
    Some((base * pct / 100.0).round())
}

pub fn build_ipo_details<F>(
    cik: u64,
    submissions: &serde_json::Value,
    ca: &sec::CorporateActions,
    today: NaiveDate,
    fetch_doc: F,
) -> Option<sec::IpoDetails>
where
    F: FnOnce(u64, &str, &str) -> Result<(String, bool), String>,
{
    let recent = ca.recent_ipo.as_ref()?;
    let mut details = sec::IpoDetails {
        ipo_date: recent.filed,
        form: recent.form.clone(),
        days_ago: recent.days_ago,
        offer_price: None,
        offer_shares: None,
        underwriter: None,
        filing_url: None,
        source: "SEC submissions",
    };
    if let Some(pref) = sec::ipo_prospectus_for(submissions, recent, today) {
        details.form = pref.form.clone();
        details.filing_url = news::edgar::doc_link(cik, &pref.accession, &pref.primary_document);
        if let Ok((text, _)) = fetch_doc(cik, &pref.accession, &pref.primary_document) {
            let (offer_price, offer_shares, underwriter) = sec::parse_ipo_cover(&text);
            if offer_price.is_some() || offer_shares.is_some() || underwriter.is_some() {
                details.source = "SEC prospectus";
            }
            details.offer_price = offer_price;
            details.offer_shares = offer_shares;
            details.underwriter = underwriter;
        }
    }
    Some(details)
}

impl Feed for SecFloatFeed {
    fn name(&self) -> &'static str {
        SEC
    }

    fn float(&self, symbol: &str, now: DateTime<Utc>) -> Result<FloatRead, String> {
        let today = calendar::ny(now).0;
        let sym_upper = symbol.trim().to_ascii_uppercase();
        let door = match (self.door)() {
            Ok(d) => d,
            Err(sec_err) => {
                let fh_ceiling = self.finnhub_ceiling(&sym_upper, today);
                let sf = self.schwab_fund(&sym_upper, now);
                let (ceiling, source) =
                    match (fh_ceiling, sf.as_ref().and_then(|f| schwab_fact(f, today))) {
                        (Some(c), _) => (Some(c), FINNHUB_FLOAT),
                        (None, Some(c)) => (Some(c), SCHWAB_FLOAT),
                        (None, None) => (None, FINNHUB_FLOAT),
                    };
                let short_interest = sf
                    .as_ref()
                    .and_then(|f| schwab_short_interest(f, ceiling.as_ref().map(|c| c.value)));
                if ceiling.is_some() || short_interest.is_some() {
                    return Ok(FloatRead {
                        float: None,
                        ceiling,
                        stale: None,
                        foreign: false,
                        profile: None,
                        corporate_actions: None,
                        ipo: None,
                        short_interest,
                        source,
                        read_at: now,
                    });
                }
                return Err(sec_err);
            }
        };
        let mut map = match (self.map)(now) {
            Some(m) => m,
            None => {
                let mut m = sec::ciks(&door.tickers()?);
                if let Ok(ex) = door.tickers_exchange() {
                    for (k, v) in sec::ciks_exchange(&ex) {
                        m.entry(k).or_insert(v);
                    }
                    *self
                        .exchange_merged_day
                        .lock()
                        .unwrap_or_else(|p| p.into_inner()) = Some(today);
                }
                if m.is_empty() {
                    return Err("the SEC's ticker map held no tickers".into());
                }
                (self.keep)(now, m.clone());
                m
            }
        };
        let mut cik = sec::lookup_cik(&map, &sym_upper);
        if cik.is_none() {
            let mut merged = self
                .exchange_merged_day
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if *merged != Some(today) {
                *merged = Some(today);
                drop(merged);
                if let Ok(ex) = door.tickers_exchange() {
                    let mut added = false;
                    for (k, v) in sec::ciks_exchange(&ex) {
                        if let std::collections::hash_map::Entry::Vacant(e) = map.entry(k) {
                            e.insert(v);
                            added = true;
                        }
                    }
                    if added {
                        (self.keep)(now, map.clone());
                    }
                    cik = sec::lookup_cik(&map, &sym_upper);
                }
            }
        }
        let read =
            |ceiling, stale, foreign, profile, corporate_actions, ipo, short_interest, source| {
                FloatRead {
                    float: None,
                    ceiling,
                    stale,
                    foreign,
                    profile,
                    corporate_actions,
                    ipo,
                    short_interest,
                    source,
                    read_at: now,
                }
            };
        let Some(cik) = cik else {
            let mut ceiling = self.finnhub_ceiling(&sym_upper, today);
            let mut source = if ceiling.is_some() {
                FINNHUB_FLOAT
            } else {
                SEC
            };
            let sf = self.schwab_fund(&sym_upper, now);
            if ceiling.is_none()
                && let Some(c) = sf.as_ref().and_then(|f| schwab_fact(f, today))
            {
                ceiling = Some(c);
                source = SCHWAB_FLOAT;
            }
            let short_interest = sf
                .as_ref()
                .and_then(|f| schwab_short_interest(f, ceiling.as_ref().map(|c| c.value)));
            return Ok(read(
                ceiling,
                None,
                false,
                None,
                None,
                None,
                short_interest,
                source,
            ));
        };
        let dei_json = match door.concept(cik, sec::SHARES_TAG) {
            Ok(v) => Some(v),
            Err(e) if e.contains("404") => None,
            Err(e) => return Err(e),
        };
        let dei_fact = dei_json
            .as_ref()
            .and_then(|v| sec::latest(v, "shares"))
            .filter(|f| f.value > 0.0);
        let need_gaap = dei_fact
            .as_ref()
            .is_none_or(|f| today.signed_duration_since(f.filed).num_days() > 120);
        let gaap_json = if need_gaap {
            match door.taxonomy_concept(cik, "us-gaap", sec::US_GAAP_SHARES_TAG) {
                Ok(v) => Some(v),
                Err(e) if e.contains("404") => None,
                Err(_) if dei_fact.is_some() => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let mut ceiling = sec::best_shares_ceiling(dei_json.as_ref(), gaap_json.as_ref());
        let submissions = door.submissions(cik)?;
        if let Some(note) = &self.on_submissions {
            note(&sym_upper, cik, &submissions, now);
        }
        let filings = sec::recent_filings(&submissions);
        let year_ago: NaiveDate = today - Duration::days(365);
        let ca = sec::corporate_actions(
            &submissions,
            dei_json.as_ref().or(gaap_json.as_ref()),
            today,
        );
        let ipo = build_ipo_details(cik, &submissions, &ca, today, |c, acc, doc| {
            door.document(c, acc, doc, 65_536)
        });
        let foreign = sec::foreign_filer(&filings);
        let mut source = SEC;
        if foreign {
            ceiling = None;
        }
        if ceiling.is_none()
            && let Some(fh) = self.finnhub_ceiling(&sym_upper, today)
        {
            ceiling = Some(fh);
            source = FINNHUB_FLOAT;
        }
        let sf = self.schwab_fund(&sym_upper, now);
        if ceiling.is_none()
            && let Some(c) = sf.as_ref().and_then(|f| schwab_fact(f, today))
        {
            ceiling = Some(c);
            source = SCHWAB_FLOAT;
        }
        let short_interest = sf
            .as_ref()
            .and_then(|f| schwab_short_interest(f, ceiling.as_ref().map(|c| c.value)));
        Ok(read(
            ceiling,
            sec::stale_since(&filings, year_ago),
            foreign,
            sec::profile(&submissions),
            Some(ca),
            ipo,
            short_interest,
            source,
        ))
    }
}

pub type NewsRead = Box<dyn Fn(&str) -> Result<Vec<store::NewsRow>, String> + Send + Sync>;

pub struct StoredNews {
    pub read: NewsRead,
}

pub fn news_of(rows: &[store::NewsRow], since: DateTime<Utc>) -> News {
    let newest = rows
        .iter()
        .filter(|r| is_story(r))
        .filter_map(|r| {
            DateTime::parse_from_rfc3339(&r.published_at)
                .ok()
                .map(|t| (t.with_timezone(&Utc), r))
        })
        .filter(|(t, _)| *t >= since)
        .max_by_key(|(t, _)| *t);
    match newest {
        Some((at, r)) => News::Found {
            headline: news::clean_text(&r.headline),
            screen_only: store::is_screen_only_source(&r.source),
            source: r.source.clone(),
            at,
            id: r.id.to_string(),
        },
        None => News::NotChecked {
            why: "no stored story since the last close; no source asks for this symbol".into(),
        },
    }
}

pub fn news_snapshot_of(rows: &[store::NewsRow], now: DateTime<Utc>) -> NewsSnapshot {
    let mut latest: Option<LatestHeadline> = None;
    let mut reverse_split_headline: Option<LatestHeadline> = None;
    let split_since = now - Duration::days(90);
    for r in rows {
        if r.headline.starts_with("HALT ") {
            continue;
        }
        let Ok(t) = DateTime::parse_from_rfc3339(&r.published_at) else {
            continue;
        };
        let at = t.with_timezone(&Utc);
        let headline = news::clean_text(&r.headline);
        let item = LatestHeadline {
            link: r.link.clone(),
            headline: headline.clone(),
            screen_only: store::is_screen_only_source(&r.source),
            source: r.source.clone(),
            at,
            id: r.id.to_string(),
        };
        if is_story(r) && latest.as_ref().is_none_or(|cur| at > cur.at) {
            latest = Some(item.clone());
        }
        let lower = headline.to_ascii_lowercase();
        let mentions_rev_split = lower.contains("reverse stock split")
            || lower.contains("reverse split")
            || lower.contains("share consolidation");
        if mentions_rev_split
            && at >= split_since
            && at <= now + Duration::minutes(5)
            && reverse_split_headline
                .as_ref()
                .is_none_or(|cur| at > cur.at)
        {
            reverse_split_headline = Some(item);
        }
    }
    NewsSnapshot {
        latest,
        reverse_split_headline,
    }
}

impl Feed for StoredNews {
    fn name(&self) -> &'static str {
        STORED_NEWS
    }

    fn news(
        &self,
        symbol: &str,
        since: DateTime<Utc>,
        _now: DateTime<Utc>,
    ) -> Result<News, String> {
        Ok(news_of(&(self.read)(symbol)?, since))
    }

    fn news_snapshot(&self, symbol: &str, now: DateTime<Utc>) -> Result<NewsSnapshot, String> {
        Ok(news_snapshot_of(&(self.read)(symbol)?, now))
    }
}

pub type NewsReadEach = Box<
    dyn Fn(&[String]) -> Result<std::collections::BTreeMap<String, Vec<store::NewsRow>>, String>
        + Send
        + Sync,
>;

type NewsRev = Box<dyn Fn() -> u64 + Send + Sync>;
type NewsAhead = Option<(
    DateTime<Utc>,
    Option<(u64, Vec<String>)>,
    std::collections::BTreeMap<String, Vec<store::NewsRow>>,
)>;

/// StoredNews whose tick reads every symbol once, up front.
pub struct StoredNewsEach {
    one: StoredNews,
    each: NewsReadEach,
    rev: Option<NewsRev>,
    ahead: Mutex<NewsAhead>,
}

impl StoredNewsEach {
    pub fn new(read: NewsRead, each: NewsReadEach) -> Self {
        StoredNewsEach {
            one: StoredNews { read },
            each,
            rev: None,
            ahead: Mutex::new(None),
        }
    }

    pub fn with_rev(read: NewsRead, each: NewsReadEach, rev: NewsRev) -> Self {
        StoredNewsEach {
            one: StoredNews { read },
            each,
            rev: Some(rev),
            ahead: Mutex::new(None),
        }
    }

    fn rows(&self, symbol: &str, now: DateTime<Utc>) -> Result<Vec<store::NewsRow>, String> {
        if let Some((at, _, m)) = self.ahead.lock().expect("news ahead").as_ref()
            && *at == now
            && let Some(rows) = m.get(symbol)
        {
            return Ok(rows.clone());
        }
        (self.one.read)(symbol)
    }
}

fn sorted_dedup_syms(symbols: &[String]) -> Vec<String> {
    let mut out = symbols.to_vec();
    out.sort();
    out.dedup();
    out
}

impl Feed for StoredNewsEach {
    fn name(&self) -> &'static str {
        STORED_NEWS
    }

    fn news_ahead(&self, symbols: &[String], now: DateTime<Utc>) {
        if let Some(rev_fn) = &self.rev {
            let cur_rev = rev_fn();
            let sorted = sorted_dedup_syms(symbols);
            {
                let mut g = self.ahead.lock().expect("news ahead");
                if let Some((at, Some((prev_rev, prev_syms)), _)) = g.as_mut()
                    && *prev_rev == cur_rev
                    && *prev_syms == sorted
                {
                    *at = now;
                    return;
                }
            }
            let read = (self.each)(symbols)
                .ok()
                .map(|m| (now, Some((cur_rev, sorted)), m));
            *self.ahead.lock().expect("news ahead") = read;
            return;
        }
        let read = (self.each)(symbols).ok().map(|m| (now, None, m));
        *self.ahead.lock().expect("news ahead") = read;
    }

    fn news(&self, symbol: &str, since: DateTime<Utc>, now: DateTime<Utc>) -> Result<News, String> {
        Ok(news_of(&self.rows(symbol, now)?, since))
    }

    fn news_snapshot(&self, symbol: &str, now: DateTime<Utc>) -> Result<NewsSnapshot, String> {
        Ok(news_snapshot_of(&self.rows(symbol, now)?, now))
    }
}

pub struct FallbackFeed {
    primary: Arc<dyn Feed>,
    fallbacks: Vec<Arc<dyn Feed>>,
}

impl FallbackFeed {
    pub fn new(primary: Arc<dyn Feed>, fallbacks: Vec<Arc<dyn Feed>>) -> Self {
        Self { primary, fallbacks }
    }

    /// The first source's answer. If it fails, the first other one that is not empty, then an empty
    /// one, then the first source's own error.
    fn first_answer<T>(
        &self,
        ask: impl Fn(&dyn Feed) -> Result<T, String>,
        is_empty: impl Fn(&T) -> bool,
    ) -> Result<T, String> {
        let primary_err = match ask(&*self.primary) {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        let mut empty_ok = None;
        for fb in &self.fallbacks {
            if let Ok(v) = ask(&**fb) {
                if !is_empty(&v) {
                    return Ok(v);
                }
                empty_ok.get_or_insert(v);
            }
        }
        empty_ok.ok_or(primary_err)
    }
}

impl Feed for FallbackFeed {
    fn name(&self) -> &'static str {
        self.primary.name()
    }

    fn set_universe(&self, symbols: &[String]) {
        self.primary.set_universe(symbols);
        for fb in &self.fallbacks {
            fb.set_universe(symbols);
        }
    }

    fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        self.first_answer(|f| f.discover(now), |v| v.is_empty())
    }

    fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
        self.prints_and(symbols, &[], now)
    }

    fn prints_and(
        &self,
        symbols: &[String],
        also: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<Print>, String> {
        if symbols.is_empty() {
            return Ok(vec![]);
        }
        let mut out: Vec<Print> = Vec::new();
        let primary_err = match self.primary.prints_and(symbols, also, now) {
            Ok(v) if v.iter().any(|p| symbols.contains(&p.symbol)) => return Ok(v),
            Ok(v) => {
                out = v;
                None
            }
            Err(e) => Some(e),
        };
        let mut remaining: Vec<String> = symbols.to_vec();
        let mut also: Vec<String> = also.to_vec();
        for fb in &self.fallbacks {
            if remaining.is_empty() {
                break;
            }
            if let Ok(got) = fb.prints_and(&remaining, &also, now)
                && !got.is_empty()
            {
                let got_syms: HashSet<String> =
                    got.iter().map(|p| p.symbol.to_ascii_uppercase()).collect();
                out.extend(got);
                let missing = |s: &String| !got_syms.contains(&s.to_ascii_uppercase());
                remaining.retain(missing);
                also.retain(missing);
            }
        }
        if !out.is_empty() {
            Ok(out)
        } else if let Some(e) = primary_err {
            Err(e)
        } else {
            Ok(vec![])
        }
    }

    fn day_volumes(&self, symbol: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
        self.first_answer(|f| f.day_volumes(symbol, now), |v| v.days.is_empty())
    }

    fn day_volumes_to(
        &self,
        symbol: &str,
        day: NaiveDate,
        now: DateTime<Utc>,
    ) -> Result<DayVolumes, String> {
        let (mut short, mut err) = (None, None);
        for f in std::iter::once(&self.primary).chain(&self.fallbacks) {
            match f.day_volumes(symbol, now) {
                Ok(v) if v.candles.last().is_some_and(|c| c.date >= day) => return Ok(v),
                Ok(v) if v.candles.is_empty() => {}
                Ok(v) => {
                    short.get_or_insert(v);
                }
                Err(e) => {
                    err.get_or_insert(e);
                }
            }
        }
        short.ok_or_else(|| err.unwrap_or_else(|| "no daily candles".into()))
    }

    fn bar_volumes(&self, symbol: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
        self.first_answer(|f| f.bar_volumes(symbol, now), |v| v.bars.is_empty())
    }

    fn minute_bars(&self, symbol: &str, now: DateTime<Utc>) -> Result<MinuteBars, String> {
        self.first_answer(|f| f.minute_bars(symbol, now), |v| v.bars.is_empty())
    }
}

pub(crate) fn alpaca_snapshots_to_prints(
    raw: &serde_json::Value,
    symbols: &[String],
    now: DateTime<Utc>,
    tape: Tape,
) -> Vec<Print> {
    let pos = |v: &serde_json::Value| v.as_f64().filter(|x| x.is_finite() && *x > 0.0);
    let nonneg = |v: &serde_json::Value| v.as_f64().filter(|x| x.is_finite() && *x >= 0.0);
    let today = calendar::scanner_day(now);
    let mut out = Vec::new();
    for sym in symbols {
        let up = sym.to_ascii_uppercase();
        let Some(r) = raw.get(&up) else {
            continue;
        };
        let last = pos(&r["latestTrade"]["p"])
            .or_else(|| pos(&r["minuteBar"]["c"]))
            .or_else(|| pos(&r["dailyBar"]["c"]));
        let bid = pos(&r["latestQuote"]["bp"]);
        let ask = pos(&r["latestQuote"]["ap"]);
        if last.is_none() && bid.is_none() && ask.is_none() {
            continue;
        }
        // Before today's first trades the daily bar is still the last session's.
        let bar_day = r["dailyBar"]["t"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| calendar::ny(t.with_timezone(&Utc)).0);
        let old = calendar::is_trading_day(today) && bar_day.is_some_and(|d| d < today);
        let of_day = |v: &serde_json::Value| pos(v).filter(|_| !old);
        let prev_close = pos(&r[if old { "dailyBar" } else { "prevDailyBar" }]["c"]);
        let change_pct = last.zip(prev_close).map(|(l, c)| (l - c) / c * 100.0);
        let print_at = r["latestTrade"]["t"]
            .as_str()
            .or_else(|| r["latestQuote"]["t"].as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.with_timezone(&Utc));
        out.push(Print {
            symbol: up,
            last,
            bid,
            ask,
            prev_close,
            change_pct,
            volume: nonneg(&r["dailyBar"]["v"]).filter(|_| !old),
            high: of_day(&r["dailyBar"]["h"]),
            low: of_day(&r["dailyBar"]["l"]),
            open: of_day(&r["dailyBar"]["o"]),
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at,
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            source: ALPACA_SCANNER,
            tape,
            read_at: now,
        });
    }
    out
}

pub type ScannerPrintsFn =
    Arc<dyn Fn(&[String], DateTime<Utc>, usize) -> Result<Vec<Print>, String> + Send + Sync>;
pub type ScannerDayVolsFn =
    Arc<dyn Fn(&str, DateTime<Utc>, usize) -> Result<DayVolumes, String> + Send + Sync>;
pub type ScannerBarVolsFn =
    Arc<dyn Fn(&str, DateTime<Utc>, usize) -> Result<BarVolumes, String> + Send + Sync>;
pub type ScannerMinuteBarsFn =
    Arc<dyn Fn(&str, DateTime<Utc>, usize) -> Result<MinuteBars, String> + Send + Sync>;

pub struct WebullScannerFeed {
    prints_fn: ScannerPrintsFn,
    day_vols_fn: ScannerDayVolsFn,
    bar_vols_fn: ScannerBarVolsFn,
    minute_bars_fn: ScannerMinuteBarsFn,
    universe: Universe,
}

impl WebullScannerFeed {
    pub fn new(
        prints_fn: ScannerPrintsFn,
        day_vols_fn: ScannerDayVolsFn,
        bar_vols_fn: ScannerBarVolsFn,
        minute_bars_fn: ScannerMinuteBarsFn,
    ) -> Self {
        Self {
            prints_fn,
            day_vols_fn,
            bar_vols_fn,
            minute_bars_fn,
            universe: Universe::by(WEBULL_PRINT_CHUNK),
        }
    }
}

impl Feed for WebullScannerFeed {
    fn name(&self) -> &'static str {
        WEBULL_SCANNER
    }

    fn set_universe(&self, symbols: &[String]) {
        self.universe.set(symbols);
    }

    fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        self.universe.discover(WEBULL_SCANNER, now, |b| {
            (self.prints_fn)(b, now, WEBULL_SWEEP_RESERVE)
        })
    }

    fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
        (self.prints_fn)(symbols, now, WEBULL_PRINT_RESERVE)
    }

    fn day_volumes(&self, symbol: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
        (self.day_vols_fn)(symbol, now, WEBULL_PRINT_RESERVE)
    }

    fn bar_volumes(&self, symbol: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
        (self.bar_vols_fn)(symbol, now, WEBULL_PRINT_RESERVE)
    }

    fn minute_bars(&self, symbol: &str, now: DateTime<Utc>) -> Result<MinuteBars, String> {
        (self.minute_bars_fn)(symbol, now, WEBULL_PRINT_RESERVE)
    }
}

pub struct AlpacaScannerFeed {
    root: PathBuf,
    try_sip: Arc<dyn Fn() -> bool + Send + Sync>,
    note_sip_denied: Arc<dyn Fn() + Send + Sync>,
    universe: Universe,
}

impl AlpacaScannerFeed {
    pub fn new(
        root: PathBuf,
        try_sip: Arc<dyn Fn() -> bool + Send + Sync>,
        note_sip_denied: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            root,
            try_sip,
            note_sip_denied,
            universe: Universe::by(ALPACA_PRINT_CHUNK),
        }
    }

    fn client(&self) -> Result<crate::vendors::Alpaca, String> {
        let env = station_core::Env::load(&self.root).map_err(|e| e.to_string())?;
        crate::vendors::Alpaca::market_from_env(&env)
            .ok_or_else(|| "no Alpaca market-data key is set; nothing asked".to_string())
    }

    /// The answer, and the kind of tape of the feed that gave it.
    fn with_feed<T>(
        &self,
        f: impl Fn(&'static str) -> Result<T, String>,
    ) -> Result<(T, Tape), String> {
        if (self.try_sip)() {
            match f("sip") {
                Err(e) if crate::vendors::alpaca_sip_denied(&e) => (self.note_sip_denied)(),
                whole => return Ok((whole?, Tape::Whole)),
            }
        }
        Ok((f("iex")?, Tape::OneExchange))
    }

    fn parse_bars(bytes: &[u8]) -> Result<Vec<CandleBar>, String> {
        let parsed: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|_| "Alpaca's bars answer was not JSON".to_string())?;
        let arr = parsed["bars"].as_array().cloned().unwrap_or_default();
        let mut out = Vec::with_capacity(arr.len());
        for b in arr {
            let Some(at) = b["t"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.with_timezone(&Utc))
            else {
                continue;
            };
            let (Some(open), Some(high), Some(low), Some(close)) = (
                b["o"].as_f64(),
                b["h"].as_f64(),
                b["l"].as_f64(),
                b["c"].as_f64(),
            ) else {
                continue;
            };
            let volume = b["v"].as_f64().unwrap_or(0.0);
            out.push(CandleBar {
                at,
                open,
                high,
                low,
                close,
                volume,
            });
        }
        Ok(out)
    }
}

impl Feed for AlpacaScannerFeed {
    fn name(&self) -> &'static str {
        ALPACA_SCANNER
    }

    fn set_universe(&self, symbols: &[String]) {
        self.universe.set(symbols);
    }

    fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        self.universe
            .discover(ALPACA_SCANNER, now, |b| self.prints(b, now))
    }

    fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
        let client = self.client()?;
        let valid: Vec<String> = symbols
            .iter()
            .filter(|s| crate::vendors::alpaca_symbol_ok(s))
            .map(|s| s.to_ascii_uppercase())
            .collect();
        let mut out = Vec::new();
        for chunk in valid.chunks(ALPACA_PRINT_CHUNK) {
            let (bytes, tape) = self.with_feed(|feed| client.snapshots_with_feed(chunk, feed))?;
            let parsed: serde_json::Value = serde_json::from_slice(&bytes)
                .map_err(|_| "Alpaca's snapshots answer was not JSON".to_string())?;
            out.extend(alpaca_snapshots_to_prints(&parsed, chunk, now, tape));
        }
        Ok(out)
    }

    fn day_volumes(&self, symbol: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
        let client = self.client()?;
        let ((bytes, _), tape) = self.with_feed(|feed| {
            client.bars_with_feed(
                symbol,
                "1Day",
                now - Duration::days(100),
                now,
                100,
                feed,
                "asc",
                None,
            )
        })?;
        let parsed = Self::parse_bars(&bytes)?;
        let daily = |b: CandleBar| DailyBar {
            date: calendar::ny(b.at + Duration::hours(12)).0,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
        };
        let (days, candles) = days_of(parsed.into_iter().map(daily).collect());
        Ok(DayVolumes {
            days,
            candles,
            split_adjusted: None,
            source: ALPACA_SCANNER,
            tape,
            read_at: now,
        })
    }

    fn bar_volumes(&self, symbol: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
        let client = self.client()?;
        let ((bytes, _), tape) = self.with_feed(|feed| {
            client.bars_with_feed(
                symbol,
                "5Min",
                now - Duration::days(7),
                now,
                1000,
                feed,
                "asc",
                None,
            )
        })?;
        let parsed = Self::parse_bars(&bytes)?;
        let bars = parsed.iter().map(|b| (b.at, b.volume)).collect();
        Ok(BarVolumes {
            bars,
            candles: parsed,
            minutes: 5,
            source: ALPACA_SCANNER,
            tape,
            read_at: now,
        })
    }

    fn minute_bars(&self, symbol: &str, now: DateTime<Utc>) -> Result<MinuteBars, String> {
        let client = self.client()?;
        let day_start = calendar::scanner_day_start(now);
        let ((bytes, _), tape) = self.with_feed(|feed| {
            client.bars_with_feed(symbol, "1Min", day_start, now, 1000, feed, "asc", None)
        })?;
        let parsed = Self::parse_bars(&bytes)?;
        let bars = parsed
            .into_iter()
            .filter_map(|b| {
                (b.at >= day_start).then_some(MinuteBar {
                    at: b.at,
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                    volume: b.volume,
                })
            })
            .collect();
        Ok(MinuteBars {
            bars,
            source: ALPACA_SCANNER,
            tape,
            read_at: now,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekend_news_counts_on_monday_and_not_on_tuesday() {
        let at = |day: u32, h, m| {
            calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, day).unwrap(), h, m)
        };
        assert_eq!(news_since(at(14, 9, 35), 24), at(11, 16, 0));
        assert_eq!(news_since(at(15, 9, 35), 24), at(14, 9, 35));
        assert_eq!(news_since(at(15, 9, 35), 6), at(14, 16, 0));
        // Christmas and its weekend; the day before closed at one.
        assert_eq!(news_since(at(28, 7, 0), 24), at(24, 13, 0));
        let story = [row("2026-12-12T14:00:00Z", "ABCD wins a contract")];
        let found = |now| matches!(news_of(&story, news_since(now, 24)), News::Found { .. });
        assert!(found(at(14, 9, 35)) && !found(at(15, 9, 35)));
    }

    #[test]
    fn the_newest_story_counts_behind_newer_headlines_that_are_none() {
        let since = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 14).unwrap(), 4, 0);
        let from = |source: &str, at: &str, h: &str, others: usize| {
            let mut r = row(&format!("2026-12-14T{at}:00Z"), h);
            r.source = source.into();
            r.symbols.extend((0..others).map(|i| format!("QQ{i}")));
            r
        };
        let mut rows = vec![
            from("SEC", "15:00", "ABCD filed a Form 4 (insider trade)", 0),
            from(
                "SEC",
                "14:59",
                "ABCD insider: Pat Doe (director) bought 100 shares",
                0,
            ),
            from(
                "SEC",
                "14:58",
                "ABCD: Doe Fund filed a Schedule 13G: 5.1% of the class",
                0,
            ),
            from(
                "FINNHUB",
                "14:57",
                "Pat Doe files Form 144 to sell ABCD shares",
                0,
            ),
            from("NASDAQ-HALTS", "14:56", "HALT ABCD: LUDP", 0),
            from(
                "ALPACA",
                "14:55",
                "12 Industrials Stocks Moving In Monday's Session",
                0,
            ),
            from("ALPACA", "14:54", "Stocks with unusual volume today", 2),
            from("ALPACA", "14:53", "Drugmakers rise after a ruling", 5),
        ];
        assert!(matches!(news_of(&rows, since), News::NotChecked { .. }));
        assert!(news_snapshot_of(&rows, since).latest.is_none());
        rows.push(from(
            "SEC",
            "13:00",
            "ABCD 8-K: Item 1.01, a major agreement was signed",
            0,
        ));
        assert!(matches!(
            news_of(&rows, since),
            News::Found { headline, .. } if headline.contains("major agreement")
        ));
        let latest = news_snapshot_of(&rows, since).latest.unwrap();
        assert!(latest.headline.contains("major agreement"));
        let story = from(
            "PRNEWSWIRE",
            "13:01",
            "ABCD and Doe Labs form 4 new ventures",
            0,
        );
        assert!(is_story(&story));
    }

    #[test]
    fn since_close_is_the_last_close_before_the_four_am_start() {
        let d = |m: u32, day: u32| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        let fri_close = calendar::ny_time(d(12, 4), 16, 0);
        let mon_close = calendar::ny_time(d(12, 7), 16, 0);
        assert_eq!(since_close(calendar::ny_time(d(12, 6), 21, 0)), fri_close);
        assert_eq!(since_close(calendar::ny_time(d(12, 7), 1, 0)), fri_close);
        assert_eq!(since_close(calendar::ny_time(d(12, 7), 23, 0)), fri_close);
        assert_eq!(since_close(calendar::ny_time(d(12, 8), 1, 0)), fri_close);
        assert_eq!(since_close(calendar::ny_time(d(12, 8), 4, 0)), mon_close);
    }

    fn row(at: &str, h: &str) -> store::NewsRow {
        store::NewsRow {
            id: 1,
            published_at: at.into(),
            source: "SEC".into(),
            headline: h.into(),
            link: None,
            symbols: vec!["ABCD".into()],
            topics: vec![],
        }
    }

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn the_tick_reads_news_once_ahead_and_a_later_read_asks_again() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let (one, each) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (o, e) = (one.clone(), each.clone());
        let f = StoredNewsEach::new(
            Box::new(move |_| {
                o.fetch_add(1, SeqCst);
                Ok(vec![row("2026-12-07T14:00:00Z", "One by one")])
            }),
            Box::new(move |syms| {
                e.fetch_add(1, SeqCst);
                Ok(syms
                    .iter()
                    .map(|s| (s.clone(), vec![row("2026-12-07T14:30:00Z", "Ahead")]))
                    .collect())
            }),
        );
        let now = t("2026-12-07T15:00:00Z");
        let since = t("2026-12-07T09:00:00Z");
        let syms = vec!["ABCD".to_string(), "EFGH".to_string()];
        f.news_ahead(&syms, now);
        for s in &syms {
            assert!(matches!(
                f.news(s, since, now).unwrap(),
                News::Found { ref headline, .. } if headline == "Ahead"
            ));
            assert_eq!(
                f.news_snapshot(s, now).unwrap().latest.unwrap().headline,
                "Ahead"
            );
        }
        assert_eq!((one.load(SeqCst), each.load(SeqCst)), (0, 1));
        assert!(matches!(
            f.news("WXYZ", since, now).unwrap(),
            News::Found { ref headline, .. } if headline == "One by one"
        ));
        let later = now + Duration::seconds(5);
        assert!(matches!(
            f.news("ABCD", since, later).unwrap(),
            News::Found { ref headline, .. } if headline == "One by one"
        ));
        assert_eq!((one.load(SeqCst), each.load(SeqCst)), (2, 1));
    }

    #[test]
    fn news_ahead_with_rev_skips_unchanged_reads_until_rev_or_symbols_change() {
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
        let rev = Arc::new(AtomicU64::new(1));
        let each = Arc::new(AtomicUsize::new(0));
        let (r, e) = (rev.clone(), each.clone());
        let f = StoredNewsEach::with_rev(
            Box::new(|_| Ok(vec![])),
            Box::new(move |syms| {
                e.fetch_add(1, SeqCst);
                Ok(syms
                    .iter()
                    .map(|s| (s.clone(), vec![row("2026-12-07T14:30:00Z", "Cached")]))
                    .collect())
            }),
            Box::new(move || r.load(SeqCst)),
        );
        let t0 = t("2026-12-07T15:00:00Z");
        let t1 = t0 + Duration::seconds(5);
        let t2 = t1 + Duration::seconds(5);
        let t3 = t2 + Duration::seconds(5);
        let since = t("2026-12-07T09:00:00Z");
        let syms = vec!["EFGH".to_string(), "ABCD".to_string()];
        f.news_ahead(&syms, t0);
        assert_eq!(each.load(SeqCst), 1);
        f.news_ahead(&["ABCD".to_string(), "EFGH".to_string()], t1);
        assert_eq!(each.load(SeqCst), 1);
        assert!(matches!(
            f.news("ABCD", since, t1).unwrap(),
            News::Found { .. }
        ));
        rev.store(2, SeqCst);
        f.news_ahead(&syms, t2);
        assert_eq!(each.load(SeqCst), 2);
        f.news_ahead(&["ABCD".to_string(), "WXYZ".to_string()], t3);
        assert_eq!(each.load(SeqCst), 3);
    }

    #[test]
    fn news_is_found_since_the_close_or_not_checked_never_none() {
        let since = t("2026-12-03T21:00:00Z");
        let rows = vec![
            row("2026-12-03T20:00:00Z", "old"),
            row("2026-12-04T12:00:00Z", "new"),
            row("2026-12-04T11:00:00Z", "earlier"),
        ];
        match news_of(&rows, since) {
            News::Found { headline, .. } => assert_eq!(headline, "new"),
            n => panic!("{n:?}"),
        }
        assert!(matches!(
            news_of(&rows[..1], since),
            News::NotChecked { .. }
        ));
    }

    #[test]
    fn the_close_counted_from_steps_over_a_weekend() {
        let now = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 7, 0);
        let c = since_close(now);
        assert_eq!(
            calendar::ny(c),
            (
                NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(),
                chrono::NaiveTime::from_hms_opt(16, 0, 0).unwrap()
            )
        );
    }

    #[test]
    fn the_sweep_goes_through_its_universe_a_batch_at_a_time() {
        let f = SchwabFeed::new(
            PathBuf::from("/nonexistent"),
            schwab::Client::new(),
            Arc::new(Lanes::default()),
            Box::new(|| 0),
        );
        assert!(f.universe.next_batch().is_empty());
        f.set_universe(&(0..120).map(|i| format!("S{i}")).collect::<Vec<_>>());
        assert_eq!(f.universe.next_batch().len(), 50);
        assert_eq!(f.universe.next_batch().len(), 50);
        let last = f.universe.next_batch();
        assert_eq!((last.len(), last[0].as_str()), (20, "S100"));
        assert_eq!(f.universe.next_batch()[0], "S0");
    }

    #[test]
    fn news_snapshot_skips_halts_keeps_older_and_catches_recent_reverse_splits() {
        let now = t("2026-12-07T14:00:00Z");
        let rows = vec![
            row("2026-12-07T13:30:00Z", "HALT ABCD · reason code LUDP"),
            row(
                "2026-11-20T12:00:00Z",
                "ABCD announces 1-for-10 reverse stock split",
            ),
            row("2026-08-01T12:00:00Z", "ABCD earlier reverse split"),
        ];
        let snap = news_snapshot_of(&rows, now);
        assert_eq!(
            snap.latest.as_ref().map(|h| h.headline.as_str()),
            Some("ABCD announces 1-for-10 reverse stock split")
        );
        assert_eq!(
            snap.reverse_split_headline
                .as_ref()
                .map(|h| h.headline.as_str()),
            Some("ABCD announces 1-for-10 reverse stock split")
        );
        let old_only = news_snapshot_of(&rows[2..], now);
        assert!(old_only.latest.is_some());
        assert!(old_only.reverse_split_headline.is_none());
    }

    #[test]
    fn build_ipo_details_ignores_unassociated_follow_on_424b4_and_keeps_unknowns() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let submissions = serde_json::json!({
            "filings": {
                "recent": {
                    "form": ["424B4", "S-1", "8-A12B"],
                    "filingDate": ["2026-11-25", "2026-11-12", "2026-10-04"],
                    "accessionNumber": [
                        "0001493152-26-000099",
                        "0001493152-26-000088",
                        "0001213900-26-000002"
                    ],
                    "fileNumber": ["333-290500", "333-290500", "001-42100"],
                    "primaryDocument": ["followon424b4.htm", "followons1.htm", "form8a.htm"],
                },
                "files": []
            }
        });
        let ca = sec::corporate_actions(&submissions, None, today);
        let mut doc_fetches = 0usize;
        let ipo = build_ipo_details(100_001, &submissions, &ca, today, |_, _, _| {
            doc_fetches += 1;
            Ok((
                "PROSPECTUS. Public offering price is $1.50 per share. Sole Underwriter: FollowOn Co.".into(),
                false,
            ))
        })
        .unwrap();
        assert_eq!(doc_fetches, 0, "unassociated follow-on must not be fetched");
        assert_eq!(ipo.ipo_date, NaiveDate::from_ymd_opt(2026, 10, 4).unwrap());
        assert_eq!(ipo.offer_price, None);
        assert_eq!(ipo.offer_shares, None);
        assert_eq!(ipo.underwriter, None);
        assert_eq!(ipo.filing_url, None);
    }

    #[test]
    fn sec_float_feed_uses_exchange_map_us_gaap_and_finnhub_ceiling_without_faking_float() {
        struct StubSec;
        impl SecOps for StubSec {
            fn tickers(&self) -> Result<serde_json::Value, String> {
                Ok(serde_json::json!({
                    "0": {"cik_str": 1001, "ticker": "BRK-B"},
                    "1": {"cik_str": 1002, "ticker": "GAAP"},
                    "2": {"cik_str": 1003, "ticker": "NOXB"},
                    "3": {"cik_str": 1004, "ticker": "FORG"}
                }))
            }
            fn tickers_exchange(&self) -> Result<serde_json::Value, String> {
                Ok(serde_json::json!({
                    "fields": ["cik", "name", "ticker", "exchange"],
                    "data": [[1005, "Exchange Only Inc", "EXON", "Nasdaq"]]
                }))
            }
            fn concept(&self, cik: u64, _tag: &str) -> Result<serde_json::Value, String> {
                match cik {
                    1001 | 1005 => Ok(serde_json::json!({
                        "units": {"shares": [{"val": 9_500_000.0, "end": "2026-09-30", "filed": "2026-11-01", "form": "10-Q", "accn": "a1"}]}
                    })),
                    _ => Err("HTTP 404".into()),
                }
            }
            fn taxonomy_concept(
                &self,
                cik: u64,
                taxonomy: &str,
                tag: &str,
            ) -> Result<serde_json::Value, String> {
                if cik == 1002 && taxonomy == "us-gaap" && tag == sec::US_GAAP_SHARES_TAG {
                    Ok(serde_json::json!({
                        "units": {"shares": [{"val": 7_200_000.0, "end": "2026-09-30", "filed": "2026-11-10", "form": "10-Q", "accn": "a2"}]}
                    }))
                } else {
                    Err("HTTP 404".into())
                }
            }
            fn submissions(&self, cik: u64) -> Result<serde_json::Value, String> {
                let forms = if cik == 1004 {
                    serde_json::json!(["20-F", "6-K"])
                } else {
                    serde_json::json!(["10-Q"])
                };
                Ok(serde_json::json!({
                    "name": "Sample Corp",
                    "filings": {"recent": {"form": forms, "filingDate": ["2026-11-10", "2026-11-01"], "items": ["", ""]}}
                }))
            }
            fn document(&self, _: u64, _: &str, _: &str, _: u64) -> Result<(String, bool), String> {
                Err("HTTP 404".into())
            }
        }

        let cache: Arc<std::sync::Mutex<Option<HashMap<String, u64>>>> = Arc::default();
        let c_get = cache.clone();
        let c_keep = cache.clone();
        let feed = SecFloatFeed {
            door: Box::new(|| Ok(Box::new(StubSec))),
            map: Box::new(move |_| c_get.lock().unwrap().clone()),
            keep: Box::new(move |_, m| *c_keep.lock().unwrap() = Some(m)),
            on_submissions: None,
            finnhub_profile: Some(Box::new(|sym| match sym {
                "NOXB" | "UNMP" | "FORG" => Ok(Some(serde_json::json!({
                    "country": "US",
                    "currency": "USD",
                    "shareOutstanding": 11.4,
                    "ticker": sym
                }))),
                _ => Ok(None),
            })),
            schwab_fundamental: None,
            exchange_merged_day: std::sync::Mutex::new(None),
        };
        let now = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 9, 30);

        let r_class = feed.float("BRK.B", now).unwrap();
        assert!(r_class.float.is_none());
        assert_eq!(r_class.ceiling.as_ref().unwrap().value, 9_500_000.0);

        let r_ex = feed.float("EXON", now).unwrap();
        assert_eq!(r_ex.ceiling.as_ref().unwrap().value, 9_500_000.0);

        let r_gaap = feed.float("GAAP", now).unwrap();
        assert!(r_gaap.float.is_none());
        assert_eq!(r_gaap.ceiling.as_ref().unwrap().value, 7_200_000.0);
        assert_eq!(r_gaap.source, SEC);

        for sym in ["NOXB", "UNMP"] {
            let r_fh = feed.float(sym, now).unwrap();
            assert!(
                r_fh.float.is_none(),
                "{sym} must never present ceiling as float"
            );
            assert_eq!(r_fh.ceiling.as_ref().unwrap().value, 11_400_000.0);
            assert_eq!(r_fh.source, FINNHUB_FLOAT);
            let st = super::super::feed::float_state(None, Some(&r_fh));
            assert!(matches!(st, super::super::feed::FloatState::Ceiling { .. }));
        }

        let r_forg = feed.float("FORG", now).unwrap();
        assert!(r_forg.foreign);
        assert_eq!(r_forg.ceiling.as_ref().unwrap().value, 11_400_000.0);
        assert_eq!(r_forg.source, FINNHUB_FLOAT);
        let st_forg = super::super::feed::float_state(None, Some(&r_forg));
        assert!(matches!(
            st_forg,
            super::super::feed::FloatState::Ceiling { .. }
        ));
    }

    #[test]
    fn sec_float_feed_read_rates_bound_exchange_map_us_gaap_and_zero_extra_reads_for_news_harvesting()
     {
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Default)]
        struct Counts {
            tickers: AtomicUsize,
            tickers_exchange: AtomicUsize,
            dei_concept: AtomicUsize,
            us_gaap_concept: AtomicUsize,
            submissions: AtomicUsize,
            document: AtomicUsize,
        }

        impl Counts {
            fn snapshot(&self) -> (usize, usize, usize, usize, usize, usize) {
                (
                    self.tickers.load(Ordering::SeqCst),
                    self.tickers_exchange.load(Ordering::SeqCst),
                    self.dei_concept.load(Ordering::SeqCst),
                    self.us_gaap_concept.load(Ordering::SeqCst),
                    self.submissions.load(Ordering::SeqCst),
                    self.document.load(Ordering::SeqCst),
                )
            }
        }

        struct CountingSec(Arc<Counts>);
        impl SecOps for CountingSec {
            fn tickers(&self) -> Result<serde_json::Value, String> {
                self.0.tickers.fetch_add(1, Ordering::SeqCst);
                Ok(serde_json::json!({
                    "0": {"cik_str": 2001, "ticker": "FRSH", "title": "Fresh Dei Corp"},
                    "1": {"cik_str": 2002, "ticker": "STDE", "title": "Stale Dei Corp"}
                }))
            }
            fn tickers_exchange(&self) -> Result<serde_json::Value, String> {
                self.0.tickers_exchange.fetch_add(1, Ordering::SeqCst);
                Ok(serde_json::json!({
                    "fields": ["cik", "name", "ticker", "exchange"],
                    "data": [[2003, "Exchange Listed Corp", "EXCH", "Nasdaq"]]
                }))
            }
            fn concept(&self, cik: u64, _tag: &str) -> Result<serde_json::Value, String> {
                self.0.dei_concept.fetch_add(1, Ordering::SeqCst);
                match cik {
                    2001 | 2003 => Ok(serde_json::json!({
                        "units": {"shares": [{"val": 5_000_000.0, "end": "2026-10-31", "filed": "2026-11-17", "form": "10-Q", "accn": "d1"}]}
                    })),
                    2002 => Ok(serde_json::json!({
                        "units": {"shares": [{"val": 4_000_000.0, "end": "2026-03-31", "filed": "2026-05-01", "form": "10-Q", "accn": "d2"}]}
                    })),
                    _ => Err("HTTP 404".into()),
                }
            }
            fn taxonomy_concept(
                &self,
                cik: u64,
                taxonomy: &str,
                tag: &str,
            ) -> Result<serde_json::Value, String> {
                self.0.us_gaap_concept.fetch_add(1, Ordering::SeqCst);
                if cik == 2002 && taxonomy == "us-gaap" && tag == sec::US_GAAP_SHARES_TAG {
                    Ok(serde_json::json!({
                        "units": {"shares": [{"val": 4_500_000.0, "end": "2026-09-30", "filed": "2026-11-12", "form": "10-Q", "accn": "g2"}]}
                    }))
                } else {
                    Err("HTTP 404".into())
                }
            }
            fn submissions(&self, _cik: u64) -> Result<serde_json::Value, String> {
                self.0.submissions.fetch_add(1, Ordering::SeqCst);
                Ok(serde_json::json!({
                    "name": "Sample Corp",
                    "filings": {"recent": {"form": ["8-K"], "filingDate": ["2026-12-07"], "items": ["2.02"]}}
                }))
            }
            fn document(&self, _: u64, _: &str, _: &str, _: u64) -> Result<(String, bool), String> {
                self.0.document.fetch_add(1, Ordering::SeqCst);
                Err("HTTP 404".into())
            }
        }

        let now = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), 10, 0);
        let run_sequence =
            |with_news_harvest: bool| -> ((usize, usize, usize, usize, usize, usize), usize) {
                let counts = Arc::new(Counts::default());
                let harvested = Arc::new(AtomicUsize::new(0));
                let mut initial_map = HashMap::new();
                initial_map.insert("FRSH".to_string(), 2001u64);
                initial_map.insert("STDE".to_string(), 2002u64);
                let cache = Arc::new(std::sync::Mutex::new(Some(initial_map)));
                let c_get = cache.clone();
                let c_keep = cache.clone();
                let c_sec = counts.clone();
                let h_note = harvested.clone();
                let feed = SecFloatFeed {
                    door: Box::new(move || Ok(Box::new(CountingSec(c_sec.clone())))),
                    map: Box::new(move |_| c_get.lock().unwrap().clone()),
                    keep: Box::new(move |_, m| *c_keep.lock().unwrap() = Some(m)),
                    on_submissions: with_news_harvest.then(|| -> SubmissionsNote {
                        Box::new(move |_sym, _cik, _sub, _now| {
                            h_note.fetch_add(1, Ordering::SeqCst);
                        })
                    }),
                    finnhub_profile: None,
                    schwab_fundamental: None,
                    exchange_merged_day: std::sync::Mutex::new(None),
                };
                assert_eq!(
                    feed.float("FRSH", now).unwrap().ceiling.unwrap().value,
                    5_000_000.0
                );
                assert_eq!(
                    feed.float("STDE", now).unwrap().ceiling.unwrap().value,
                    4_500_000.0
                );
                assert_eq!(
                    feed.float("EXCH", now).unwrap().ceiling.unwrap().value,
                    5_000_000.0
                );
                assert!(feed.float("MISS1", now).unwrap().ceiling.is_none());
                assert!(feed.float("MISS2", now).unwrap().ceiling.is_none());
                (counts.snapshot(), harvested.load(Ordering::SeqCst))
            };

        let (without_news, h0) = run_sequence(false);
        let (with_news, h1) = run_sequence(true);
        assert_eq!(h0, 0);
        assert_eq!(h1, 3, "submissions callback harvested all 3 mapped filers");
        assert_eq!(with_news, without_news);
        assert_eq!(with_news, (0, 1, 3, 1, 3, 0));
    }

    #[test]
    fn fallback_feed_skips_fallbacks_when_primary_succeeds_and_cascades_on_error_or_gaps() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct StubFeed {
            label: &'static str,
            calls: AtomicUsize,
            err: Option<&'static str>,
            prints_syms: Vec<&'static str>,
            has_bars: bool,
        }
        impl StubFeed {
            fn make_print(&self, sym: &str, now: DateTime<Utc>) -> Print {
                Print {
                    symbol: sym.to_string(),
                    last: Some(10.0),
                    bid: Some(9.99),
                    ask: Some(10.01),
                    prev_close: Some(8.0),
                    change_pct: Some(25.0),
                    volume: Some(1000.0),
                    high: None,
                    low: None,
                    open: None,
                    week52_high: None,
                    week52_low: None,
                    regular_last: None,
                    print_at: Some(now),
                    realtime: Some(true),
                    exchange: None,
                    asset_sub_type: None,
                    source: self.label,
                    tape: Tape::Whole,
                    read_at: now,
                }
            }
        }
        impl Feed for StubFeed {
            fn name(&self) -> &'static str {
                self.label
            }
            fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if let Some(e) = self.err {
                    return Err(e.into());
                }
                Ok(self
                    .prints_syms
                    .iter()
                    .map(|s| Found {
                        symbol: (*s).into(),
                        feed: self.label,
                        rank: None,
                        at: now,
                        print: Some(self.make_print(s, now)),
                    })
                    .collect())
            }
            fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if let Some(e) = self.err {
                    return Err(e.into());
                }
                Ok(symbols
                    .iter()
                    .filter(|s| self.prints_syms.contains(&s.as_str()))
                    .map(|s| self.make_print(s, now))
                    .collect())
            }
            fn day_volumes(&self, _sym: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if let Some(e) = self.err {
                    return Err(e.into());
                }
                let day = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
                Ok(DayVolumes {
                    days: if self.has_bars {
                        vec![(day, 5000.0)]
                    } else {
                        vec![]
                    },
                    candles: vec![],
                    split_adjusted: None,
                    source: self.label,
                    tape: Tape::Whole,
                    read_at: now,
                })
            }
            fn bar_volumes(&self, _sym: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if let Some(e) = self.err {
                    return Err(e.into());
                }
                Ok(BarVolumes {
                    bars: if self.has_bars {
                        vec![(now, 100.0)]
                    } else {
                        vec![]
                    },
                    candles: vec![],
                    minutes: 5,
                    source: self.label,
                    tape: Tape::Whole,
                    read_at: now,
                })
            }
            fn minute_bars(&self, _sym: &str, now: DateTime<Utc>) -> Result<MinuteBars, String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if let Some(e) = self.err {
                    return Err(e.into());
                }
                Ok(MinuteBars {
                    bars: if self.has_bars {
                        vec![MinuteBar {
                            at: now,
                            open: 1.0,
                            high: 1.1,
                            low: 0.9,
                            close: 1.05,
                            volume: 50.0,
                        }]
                    } else {
                        vec![]
                    },
                    source: self.label,
                    tape: Tape::Whole,
                    read_at: now,
                })
            }
        }

        let now = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 22).unwrap(), 8, 15);
        let syms = vec!["AAA".to_string(), "BBB".to_string()];

        // Primary succeeds: fallbacks untouched.
        let p_ok = Arc::new(StubFeed {
            label: "Primary",
            calls: AtomicUsize::new(0),
            err: None,
            prints_syms: vec!["AAA"],
            has_bars: true,
        });
        let fb_unused = Arc::new(StubFeed {
            label: "Fallback",
            calls: AtomicUsize::new(0),
            err: None,
            prints_syms: vec!["AAA", "BBB"],
            has_bars: true,
        });
        let ff_ok = FallbackFeed::new(p_ok.clone(), vec![fb_unused.clone()]);
        assert_eq!(ff_ok.prints(&syms, now).unwrap()[0].source, "Primary");
        assert_eq!(ff_ok.discover(now).unwrap()[0].feed, "Primary");
        assert_eq!(ff_ok.day_volumes("AAA", now).unwrap().source, "Primary");
        assert_eq!(ff_ok.bar_volumes("AAA", now).unwrap().source, "Primary");
        assert_eq!(ff_ok.minute_bars("AAA", now).unwrap().source, "Primary");
        assert_eq!(fb_unused.calls.load(Ordering::SeqCst), 0);

        // Primary fails: fb1 serves AAA, fb2 fills missing BBB; bars prefer non-empty fallback.
        let p_err = Arc::new(StubFeed {
            label: "Primary",
            calls: AtomicUsize::new(0),
            err: Some("schwab expired"),
            prints_syms: vec![],
            has_bars: false,
        });
        let fb1 = Arc::new(StubFeed {
            label: "Webull",
            calls: AtomicUsize::new(0),
            err: None,
            prints_syms: vec!["AAA"],
            has_bars: false,
        });
        let fb2 = Arc::new(StubFeed {
            label: "Alpaca",
            calls: AtomicUsize::new(0),
            err: None,
            prints_syms: vec!["BBB"],
            has_bars: true,
        });
        let ff = FallbackFeed::new(p_err, vec![fb1, fb2]);
        let got = ff.prints(&syms, now).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].symbol.as_str(), got[0].source), ("AAA", "Webull"));
        assert_eq!((got[1].symbol.as_str(), got[1].source), ("BBB", "Alpaca"));
        assert_eq!(ff.discover(now).unwrap()[0].feed, "Webull");
        assert_eq!(ff.day_volumes("AAA", now).unwrap().source, "Alpaca");
        assert_eq!(ff.bar_volumes("AAA", now).unwrap().source, "Alpaca");
        assert_eq!(ff.minute_bars("AAA", now).unwrap().source, "Alpaca");

        // All fail: returns primary error.
        let all_fail = FallbackFeed::new(
            Arc::new(StubFeed {
                label: "Primary",
                calls: AtomicUsize::new(0),
                err: Some("primary boom"),
                prints_syms: vec![],
                has_bars: false,
            }),
            vec![Arc::new(StubFeed {
                label: "FB",
                calls: AtomicUsize::new(0),
                err: Some("fb boom"),
                prints_syms: vec![],
                has_bars: false,
            })],
        );
        assert_eq!(all_fail.prints(&syms, now).unwrap_err(), "primary boom");
        assert_eq!(all_fail.discover(now).unwrap_err(), "primary boom");

        // A name that only fills a request is not looked for at the next source.
        let source = |label, err, prints_syms| {
            Arc::new(StubFeed {
                label,
                calls: AtomicUsize::new(0),
                err,
                prints_syms,
                has_bars: false,
            })
        };
        let (aaa, bbb) = (["AAA".to_string()], ["BBB".to_string()]);
        let read = |webull: Vec<&'static str>| {
            let last = source("Alpaca", None, vec!["AAA", "BBB"]);
            let ff = FallbackFeed::new(
                source("Schwab", Some("gives way"), vec![]),
                vec![source("Webull", None, webull), last.clone()],
            );
            let got = ff.prints_and(&aaa, &bbb, now).unwrap();
            let got: Vec<String> = got.into_iter().map(|p| p.symbol).collect();
            (got, last.calls.load(Ordering::SeqCst))
        };
        assert_eq!(read(vec!["AAA"]), (vec!["AAA".to_string()], 0));
        let both = vec!["BBB".to_string(), "AAA".to_string()];
        assert_eq!(read(vec!["BBB"]), (both, 1));
    }

    #[test]
    fn day_candles_come_from_the_first_source_that_has_the_day() {
        struct Days(&'static str, Option<u32>);
        impl Feed for Days {
            fn name(&self) -> &'static str {
                self.0
            }
            fn day_volumes(&self, _: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
                let last = self.1.ok_or_else(|| format!("{} is off", self.0))?;
                Ok(DayVolumes {
                    days: vec![],
                    candles: vec![DailyBar {
                        date: NaiveDate::from_ymd_opt(2026, 12, last).unwrap(),
                        open: 1.0,
                        high: 1.0,
                        low: 1.0,
                        close: 1.0,
                        volume: 1.0,
                    }],
                    split_adjusted: None,
                    source: self.0,
                    tape: Tape::Whole,
                    read_at: now,
                })
            }
        }
        let now = Utc::now();
        let day = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let read = |all: [Option<u32>; 3]| {
            let feed = |n: usize| Arc::new(Days(["one", "two", "three"][n], all[n]));
            FallbackFeed::new(feed(0), vec![feed(1), feed(2)])
                .day_volumes_to("AAA", day, now)
                .map(|d| d.source)
        };
        assert_eq!(read([Some(2), Some(2), None]), Ok("one"));
        assert_eq!(read([Some(1), None, Some(2)]), Ok("three"));
        assert_eq!(
            read([None, Some(1), Some(1)]),
            Ok("two"),
            "none has the day"
        );
        assert_eq!(read([None, None, None]), Err("one is off".to_string()));
    }

    #[test]
    fn alpaca_snapshots_to_prints_parses_fields() {
        let now = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 22).unwrap(), 8, 15);
        let raw = serde_json::json!({
            "ATPC": {
                "latestTrade": { "p": 6.5, "t": "2026-12-22T13:14:00Z" },
                "latestQuote": { "bp": 6.45, "ap": 6.55, "t": "2026-12-22T13:14:01Z" },
                "prevDailyBar": { "c": 5.0 },
                "dailyBar": { "o": 5.2, "h": 6.8, "l": 5.1, "c": 6.4, "v": 250000 }
            }
        });
        let prints =
            alpaca_snapshots_to_prints(&raw, &["atpc".into(), "MISS".into()], now, Tape::Whole);
        assert_eq!(prints.len(), 1);
        let p = &prints[0];
        assert_eq!(p.symbol, "ATPC");
        assert_eq!(p.last, Some(6.5));
        assert_eq!((p.bid, p.ask), (Some(6.45), Some(6.55)));
        assert_eq!(p.prev_close, Some(5.0));
        assert_eq!(p.change_pct, Some(30.0));
        assert_eq!(p.volume, Some(250_000.0));
        assert_eq!(p.source, ALPACA_SCANNER);
    }

    #[test]
    fn alpaca_numbers_of_the_last_session_are_not_taken_for_todays() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let raw = |date: &str| {
            serde_json::json!({"ATPC": {
                "latestTrade": { "p": 6.3, "t": "2026-12-22T13:14:00Z" },
                "prevDailyBar": { "c": 5.0 },
                "dailyBar": { "t": format!("{date}T05:00:00Z"),
                    "o": 5.2, "h": 6.8, "l": 5.1, "c": 6.0, "v": 250000 }
            }})
        };
        let read = |date, now| {
            let mut p =
                alpaca_snapshots_to_prints(&raw(date), &["ATPC".into()], now, Tape::OneExchange);
            p.remove(0)
        };
        let before = read("2026-12-21", calendar::ny_time(day, 8, 15));
        assert_eq!((before.prev_close, before.volume), (Some(6.0), None));
        assert!((before.change_pct.unwrap() - 5.0).abs() < 1e-9);
        assert_eq!((before.open, before.high, before.low), (None, None, None));
        let during = read("2026-12-22", calendar::ny_time(day, 10, 15));
        assert_eq!(
            (during.prev_close, during.volume),
            (Some(5.0), Some(250_000.0))
        );
        assert_eq!(during.tape, Tape::OneExchange);
        let saturday = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 19).unwrap(), 11, 0);
        assert_eq!(read("2026-12-18", saturday).prev_close, Some(5.0));
    }
}
