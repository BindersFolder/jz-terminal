use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration as StdDuration, Instant};

use alerts::Messenger;
use chrono::{DateTime, Duration, Timelike, Utc};
use engine::{OrderPort, calendar};
use schwab::market::{Lane, Market};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use station_core::Mode;

use crate::scanner::alerts::{Kind, PATTERN_STALE, completed_minute_bars};
use crate::scanner::feed::MinuteBar;
use crate::scanner::sec::{ANY_424B, OFFERING_FORMS};
use crate::{App, Inner, symbol_ok};

pub const EXIT_CUES_EVERY: StdDuration = StdDuration::from_secs(60);
/// Stocks looked at in one round, the longest waiting first.
pub const EXIT_POSITIONS_MAX: usize = 15;
/// How long a broker's last read still says what is held there.
const HELD_KNOWN_FOR: Duration = Duration::hours(12);
/// For news a last read says it longer, over a night, a weekend and a restart.
const HELD_FOR_NEWS: Duration = Duration::days(7);
const HELD_MARK: &str = "held_at_brokers";
const SCANNER_BARS_FRESH: Duration = Duration::seconds(55);

pub const OFFERING_FAST_EVERY: StdDuration = StdDuration::from_secs(120);
pub const OFFERING_NORMAL_EVERY: StdDuration = StdDuration::from_secs(300);
pub const OFFERING_SCHEDULE_WORDS: &str =
    "every 5 min (every 2 min 7:00-9:30 am and 4:00-8:00 pm ET)";
const OFFERING_MAX_AGE: Duration = Duration::hours(24);
const OFFERING_SEEN_MARK: &str = "offering_seen_accessions";
const OFFERING_WATERMARK_MARK: &str = "offering_watermark";
pub const OFFERING_PAGES_MAX: u32 = 3;
/// A poll pages back to this long before its last watermark, so a filing
/// the feed lists late is still seen.
const OFFERING_OVERLAP: Duration = Duration::minutes(5);
const OFFERING_SEEN_MAX: usize = 300;
const OFFERING_DOCS_MAX: usize = 6;
const OFFERING_DOC_CHARS: usize = 250_000;
pub const OFFERING_REQUESTS_MAX: u32 = 30;
const OFFERING_TRIES_MAX: u32 = 3;
const OFFERING_RETRY_STEP: Duration = Duration::minutes(5);
const OFFERING_RETRY_MARK: &str = "offering_retry";
const OFFERING_BACKOFF_FIRST: StdDuration = StdDuration::from_secs(300);
const OFFERING_BACKOFF_LONGEST: StdDuration = StdDuration::from_secs(30 * 60);
const OFFERING_BACKOFF_MARK: &str = "offering_backoff";
const OFFERING_CURSOR_MARK: &str = "offering_cursor";
const OFFERING_WAITING_WORDS: &str = "waiting after an SEC error";
const OFFERING_BUDGET_WORDS: &str = "this poll's SEC request budget is spent";
pub const OFFERING_DOC_CUT: &str = "\n[cut: the SEC answer was larger than the limit]";
const OFFERING_OFF_WORDS: &str = "off: asks nothing until your SEC contact email is set on Setup";

pub fn offering_next_backoff(prev: Option<StdDuration>) -> StdDuration {
    prev.map_or(OFFERING_BACKOFF_FIRST, |p| {
        (p * 2).min(OFFERING_BACKOFF_LONGEST)
    })
}

fn offering_error_backs_off(e: &str) -> bool {
    use crate::vendors::{SEC_BAD_PATH, SEC_NOT_ASKED, SEC_PACE_FULL, SEC_RATE_PAGE};
    ![
        OFFERING_OFF_WORDS,
        OFFERING_BUDGET_WORDS,
        SEC_NOT_ASKED,
        SEC_PACE_FULL,
        SEC_RATE_PAGE,
        SEC_BAD_PATH,
    ]
    .contains(&e)
        && !e.starts_with("HTTP 403")
        && !e.starts_with("HTTP 429")
        && !e.starts_with("the SEC contact email")
        && !e.starts_with(OFFERING_WAITING_WORDS)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OfferingCursor {
    start: u32,
    floor: DateTime<Utc>,
}

struct OfferingFeed {
    listed: Vec<news::edgar::Listed>,
    clean: bool,
    failure: Option<String>,
    cursor: Option<OfferingCursor>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OfferingRetry {
    attempts: u32,
    next_try: DateTime<Utc>,
    updated: DateTime<Utc>,
    #[serde(default)]
    expired: bool,
}

pub const OVERNIGHT_BAND_KEY: &str = "overnight_band";
pub const OVERNIGHT_BAND_NOTE: &str = "unverified: check the exchange rule";
const OVERNIGHT_QUOTE_FRESH: Duration = Duration::minutes(30);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OvernightBandSettings {
    pub band_pct: f64,
    pub pivot_usd: f64,
    pub min_band_usd: f64,
    pub warn_within_pct: f64,
}

impl Default for OvernightBandSettings {
    fn default() -> Self {
        Self {
            band_pct: 20.0,
            pivot_usd: 15.0,
            min_band_usd: 3.0,
            warn_within_pct: 20.0,
        }
    }
}

impl OvernightBandSettings {
    pub fn to_json(self) -> Value {
        json!({
            "band_pct": self.band_pct,
            "pivot_usd": self.pivot_usd,
            "min_band_usd": self.min_band_usd,
            "warn_within_pct": self.warn_within_pct,
            "note": OVERNIGHT_BAND_NOTE,
        })
    }
}

pub fn overnight_band_ok(s: &OvernightBandSettings) -> Result<(), &'static str> {
    if !s.band_pct.is_finite() || !(1.0..=100.0).contains(&s.band_pct) {
        return Err("overnight band_pct: 1 to 100");
    }
    if !s.pivot_usd.is_finite() || !(0.0..=1_000.0).contains(&s.pivot_usd) {
        return Err("overnight pivot_usd: 0 to 1000");
    }
    if !s.min_band_usd.is_finite() || !(0.10..=500.0).contains(&s.min_band_usd) {
        return Err("overnight min_band_usd: 0.10 to 500");
    }
    if !s.warn_within_pct.is_finite() || !(1.0..=50.0).contains(&s.warn_within_pct) {
        return Err("overnight warn_within_pct: 1 to 50");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct OvernightBand {
    pub ref_price: f64,
    pub width: f64,
    pub upper: f64,
    pub lower_raw: f64,
    pub lower: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OvernightBandWarning {
    pub price: f64,
    pub band: OvernightBand,
    pub side: &'static str,
    pub stage: &'static str,
    pub dedupe: String,
    pub detail: String,
}

pub type OvernightQuoteMap = BTreeMap<String, (f64, f64)>;

pub type OvernightQuoteReader<'a> =
    dyn Fn(&[String], DateTime<Utc>) -> Result<OvernightQuoteMap, String> + 'a;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OvernightBandFired {
    pub symbol: String,
    pub scope: String,
    pub price: f64,
    pub ref_price: f64,
    pub upper: f64,
    pub lower: Option<f64>,
    pub detail: String,
}

pub const HIGH_VOL_RED_MULT: f64 = 1.5;
pub const HIGH_VOL_RED_MIN_BODY_PCT: f64 = 0.5;
pub const HIGH_VOL_LOOKBACK: usize = 10;
pub const TOPPING_TAIL_MIN_WICK_RATIO: f64 = 0.5;
pub const TOPPING_TAIL_MIN_RANGE_PCT: f64 = 0.8;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeldPosition {
    pub symbol: String,
    pub shares: f64,
    pub books: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SymbolScope {
    pub symbol: String,
    pub held_books: Vec<String>,
    pub held_shares: f64,
    pub watchlists: Vec<String>,
}

impl SymbolScope {
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if !self.held_books.is_empty() {
            parts.push(format!("Held: {}", self.held_books.join(", ")));
        }
        if !self.watchlists.is_empty() {
            parts.push(format!("Watched: {}", self.watchlists.join(", ")));
        }
        parts.join(" · ")
    }

    /// Where an idea on it comes from.
    fn source(&self) -> &'static str {
        if self.held_books.is_empty() {
            "watch"
        } else {
            "scan"
        }
    }
}

fn scope_of(out: &mut BTreeMap<String, SymbolScope>, sym: String) -> &mut SymbolScope {
    out.entry(sym.clone()).or_insert_with(|| SymbolScope {
        symbol: sym,
        ..Default::default()
    })
}

/// One alert of this file, which only notifies.
struct Notice<'a> {
    source: &'static str,
    symbol: &'a str,
    kind: Kind,
    price: Option<f64>,
    detail: &'a str,
    dedupe: String,
    snapshot: Value,
    title: String,
    why: String,
    evidence: Value,
    /// None leaves the phone quiet.
    phone: Option<String>,
}

fn hide_email(words: &str, email: &str) -> String {
    crate::vendors::hide(words, email, crate::vendors::EMAIL_MARK)
}

pub type BarReader<'a> = dyn Fn(&str, DateTime<Utc>) -> Result<Vec<MinuteBar>, String> + 'a;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfferingSecAsk {
    Tickers,
    Latest(u32),
    Headers(u64, String),
    Doc(u64, String, String),
}

pub type OfferingSecReader<'a> = dyn Fn(OfferingSecAsk) -> Result<String, String> + 'a;

enum EightK {
    Match(Vec<String>, Vec<&'static str>),
    Clear,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OfferingAlertFired {
    pub symbol: String,
    pub scope: String,
    pub form: String,
    pub accession: String,
    pub link: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExitCue {
    pub kind: Kind,
    pub price: f64,
    pub detail: String,
    pub dedupe: String,
    pub bar_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExitCueFired {
    pub symbol: String,
    pub books: String,
    pub kind: Kind,
    pub price: f64,
    pub detail: String,
}

fn shares_compact(v: f64) -> String {
    if v >= 1_000_000.0 {
        format!("{:.2}M", v / 1_000_000.0)
    } else if v >= 1_000.0 {
        format!("{:.0}K", v / 1_000.0)
    } else {
        format!("{v:.0}")
    }
}

fn detect_high_vol_red(done: &[&MinuteBar]) -> Option<ExitCue> {
    let n = done.len();
    if n < 3 {
        return None;
    }
    let last = done[n - 1];
    let prev = done[n - 2];
    if last.close >= last.open || last.open <= 0.0 || last.volume <= 0.0 {
        return None;
    }
    let drop_pct = (last.open - last.close) / last.open * 100.0;
    if drop_pct + 1e-9 < HIGH_VOL_RED_MIN_BODY_PCT {
        return None;
    }
    let from = n.saturating_sub(1 + HIGH_VOL_LOOKBACK);
    let prior_vols: Vec<f64> = done[from..(n - 1)]
        .iter()
        .map(|b| b.volume)
        .filter(|v| *v > 0.0)
        .collect();
    if prior_vols.len() < 2 {
        return None;
    }
    let avg_vol = prior_vols.iter().sum::<f64>() / prior_vols.len() as f64;
    if avg_vol <= 0.0
        || last.volume + 1e-9 < HIGH_VOL_RED_MULT * avg_vol
        || last.volume + 1e-9 < prev.volume
    {
        return None;
    }
    let mult = last.volume / avg_vol;
    Some(ExitCue {
        kind: Kind::ExitHighVolRed,
        price: last.close,
        detail: format!(
            "Exit cue (notify only): high-volume 1m red candle (${:.2} -> ${:.2}, -{drop_pct:.1}%) on {} vol ({mult:.1}x recent 1m avg {})",
            last.open,
            last.close,
            shares_compact(last.volume),
            shares_compact(avg_vol),
        ),
        dedupe: format!("ehvr:{}", last.at.timestamp()),
        bar_at: last.at,
    })
}

fn detect_topping_tail(done: &[&MinuteBar]) -> Option<ExitCue> {
    let n = done.len();
    if n < 2 {
        return None;
    }
    let last = done[n - 1];
    let prior_high = done[..(n - 1)]
        .iter()
        .map(|b| b.high)
        .fold(f64::NEG_INFINITY, f64::max);
    if !prior_high.is_finite() || last.high + 1e-9 < prior_high {
        return None;
    }
    let range = last.high - last.low;
    if range <= 0.0
        || last.low <= 0.0
        || range / last.low * 100.0 + 1e-9 < TOPPING_TAIL_MIN_RANGE_PCT
    {
        return None;
    }
    let body_top = last.open.max(last.close);
    let body = (last.close - last.open).abs();
    let upper_wick = last.high - body_top;
    let mid = last.low + 0.5 * range;
    if upper_wick + 1e-9 < TOPPING_TAIL_MIN_WICK_RATIO * range
        || upper_wick <= body + 1e-9
        || last.close > mid + 1e-9
    {
        return None;
    }
    let wick_pct = upper_wick / range * 100.0;
    Some(ExitCue {
        kind: Kind::ExitToppingTail,
        price: last.close,
        detail: format!(
            "Exit cue (notify only): topping tail at new session high ${:.2} (close ${:.2}, upper wick ${upper_wick:.2} = {wick_pct:.0}% of ${range:.2} range)",
            last.high, last.close,
        ),
        dedupe: format!("ett:{}", last.at.timestamp()),
        bar_at: last.at,
    })
}

fn detect_vwap_loss(done: &[&MinuteBar]) -> Option<ExitCue> {
    let n = done.len();
    if n < 2 {
        return None;
    }
    let last = done[n - 1];
    let prev = done[n - 2];
    if last.close >= last.open || last.volume <= 0.0 {
        return None;
    }
    let vwaps = strategies::candles::vwaps(done);
    let (prev_vw, last_vw) = (vwaps[n - 2]?, vwaps[n - 1]?);
    if prev.close + 1e-9 < prev_vw || last.close >= last_vw - 1e-9 {
        return None;
    }
    Some(ExitCue {
        kind: Kind::ExitVwapLoss,
        price: last.close,
        detail: format!(
            "Exit cue (notify only): 1m close lost session VWAP (${:.2} < VWAP ${last_vw:.2} after ${:.2} >= ${prev_vw:.2})",
            last.close, prev.close,
        ),
        dedupe: format!("evl:{}", last.at.timestamp()),
        bar_at: last.at,
    })
}

pub fn detect_exit_cues(bars: &[MinuteBar], now: DateTime<Utc>) -> Vec<ExitCue> {
    exit_cues_since(&completed_minute_bars(bars, now), None, now)
}

/// The cues of each finished candle after `after`. With none known only the newest is judged, so
/// a start tells no old ones.
fn exit_cues_since(
    done: &[&MinuteBar],
    after: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Vec<ExitCue> {
    let from = match after {
        Some(t) => done.partition_point(|b| b.at <= t),
        None => done.len().saturating_sub(1),
    };
    let mut out = Vec::new();
    for i in from..done.len() {
        if now - done[i].at > PATTERN_STALE {
            continue;
        }
        let upto = &done[..=i];
        out.extend(detect_high_vol_red(upto));
        out.extend(detect_topping_tail(upto));
        out.extend(detect_vwap_loss(upto));
    }
    out
}

fn clock_words(t: DateTime<Utc>) -> String {
    calendar::ny(t).1.format("%-I:%M %P").to_string()
}

fn trading_hours(now: DateTime<Utc>) -> bool {
    use calendar::Phase;
    matches!(
        calendar::session_phase(now),
        Phase::Pre | Phase::Regular | Phase::Post
    )
}

pub fn offering_poll_every(now: DateTime<Utc>) -> StdDuration {
    let (day, time) = calendar::ny(now);
    if !calendar::is_trading_day(day) {
        return OFFERING_NORMAL_EVERY;
    }
    let mins = time.hour() * 60 + time.minute();
    if (7 * 60..9 * 60 + 30).contains(&mins) || (16 * 60..20 * 60).contains(&mins) {
        OFFERING_FAST_EVERY
    } else {
        OFFERING_NORMAL_EVERY
    }
}

/// The words of a form that is an offering by itself. Any 424B is, also one the list does not name.
pub fn direct_offering_form(form: &str) -> Option<&'static str> {
    OFFERING_FORMS
        .iter()
        .find(|(f, _)| *f == form)
        .map(|(_, words)| *words)
        .or_else(|| form.starts_with("424B").then_some(ANY_424B))
}

const OFFERING_PHRASES: &[(&str, &str)] = &[
    ("registered direct", "registered direct"),
    ("public offering", "public offering"),
    ("direct offering", "direct offering"),
    ("underwritten", "underwritten offering"),
    ("underwriting agreement", "underwriting agreement"),
    ("at-the-market", "at-the-market"),
    ("at the market", "at-the-market"),
    ("atm offering", "ATM offering"),
    ("equity offering", "equity offering"),
    ("equity distribution", "equity distribution"),
    ("equity line", "equity line"),
    ("standby equity", "standby equity"),
    ("prospectus supplement", "prospectus supplement"),
    ("placement agent", "placement agent"),
    ("private placement", "private placement"),
    (
        "securities purchase agreement",
        "securities purchase agreement",
    ),
    ("pre-funded", "pre-funded warrants"),
    ("prefunded", "pre-funded warrants"),
    ("convertible note", "convertible notes"),
    ("convertible debenture", "convertible debentures"),
];

const OFFERING_CONTEXT: &[&str] = &[
    "common stock",
    "ordinary shares",
    "shares of",
    "units consisting of",
    "each unit",
    "pre-funded",
    "prefunded",
    "warrants to purchase",
    "registered direct",
    "private placement",
    "pipe financing",
    "pipe transaction",
    "pipe offering",
    "pipe investors",
    "at-the-market",
    "at the market offering",
    "underwritten",
    "purchase price per share",
    "offering price",
    "exercise price per share",
];

const WARRANT_SECURITY: &[&str] = &[
    "warrants to purchase",
    "warrant to purchase",
    "warrant shares",
    "warrants exercisable",
    "warrant exercisable",
    "warrant agreement",
    "common warrants",
    "ordinary warrants",
    "placement agent warrant",
    "penny warrant",
    "series a warrant",
    "series b warrant",
    "series c warrant",
    "series d warrant",
    "exercise of the warrants",
    "exercise of warrants",
    "issuance of warrants",
    "issuance of the warrants",
];

const WARRANT_BOILERPLATE: &[&str] = &[
    "represents and warrants",
    "represent and warrant",
    "warrants and represents",
    "warrant and represent",
    "without warrant",
    "hereby warrants",
    "party warrants",
    "parties warrant",
    "each warrants",
    "seller warrants",
    "buyer warrants",
    "licensor warrants",
    "licensee warrants",
    "company warrants that",
    "warrants that",
    "warrants to the other",
    "warrants to customer",
    "warrants to the customer",
];

pub fn offering_keywords_in(raw: &str) -> Vec<&'static str> {
    offering_keywords_of(raw).0
}

fn offering_keywords_of(raw: &str) -> (Vec<&'static str>, bool) {
    let (raw, cut) = match raw.strip_suffix(OFFERING_DOC_CUT) {
        Some(r) => (r, true),
        None => (raw, false),
    };
    let plain = news::plain_text(raw, OFFERING_DOC_CHARS + 1);
    let over = plain.ends_with('…') && plain.chars().count() == OFFERING_DOC_CHARS + 1;
    let mut text = plain
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for boiler in WARRANT_BOILERPLATE {
        text = text.replace(boiler, " ");
    }
    let mut out: Vec<&'static str> = Vec::new();
    for &(needle, label) in OFFERING_PHRASES {
        if text.contains(needle) && !out.contains(&label) {
            out.push(label);
        }
    }
    let context = OFFERING_CONTEXT.iter().any(|c| text.contains(c));
    if context && text.contains("subscription agreement") {
        out.push("subscription agreement");
    }
    let security = WARRANT_SECURITY.iter().any(|w| text.contains(w));
    if security && !out.contains(&"pre-funded warrants") {
        out.push("warrants");
    }
    out.truncate(4);
    (out, cut || over)
}

pub fn overnight_quote_fresh(stamp_ms: Option<i64>, now: DateTime<Utc>) -> bool {
    stamp_ms
        .and_then(DateTime::from_timestamp_millis)
        .is_some_and(|t| now - t <= OVERNIGHT_QUOTE_FRESH && t - now <= Duration::minutes(2))
}

/// The scanner's fresh price of a stock, and the close of the day just ended, if it has it.
fn cached_overnight_pair(
    s: &crate::scanner::engine::Sym,
    now: DateTime<Utc>,
) -> Option<(f64, Option<f64>)> {
    let p = s.print.as_ref()?;
    let px = p.last.filter(|v| *v > 0.0)?;
    let fresh = now - p.read_at <= SCANNER_BARS_FRESH
        && overnight_quote_fresh(p.print_at.map(|t| t.timestamp_millis()), now);
    let close = || crate::scanner::engine::close_of_the_day(s, now).filter(|c| *c > 0.0);
    fresh.then(|| (px, close()))
}

pub fn compute_overnight_band(ref_price: f64, s: &OvernightBandSettings) -> Option<OvernightBand> {
    if !ref_price.is_finite() || ref_price <= 0.0 || overnight_band_ok(s).is_err() {
        return None;
    }
    let width = if ref_price > s.pivot_usd {
        (ref_price * (s.band_pct / 100.0)).max(s.min_band_usd)
    } else {
        s.min_band_usd
    };
    let upper = ref_price + width;
    let lower_raw = ref_price - width;
    let lower = (lower_raw > 0.0).then_some(lower_raw);
    Some(OvernightBand {
        ref_price,
        width,
        upper,
        lower_raw,
        lower,
    })
}

pub fn evaluate_overnight_band(
    price: f64,
    ref_price: f64,
    s: &OvernightBandSettings,
) -> Option<OvernightBandWarning> {
    if !price.is_finite() || price <= 0.0 {
        return None;
    }
    let band = compute_overnight_band(ref_price, s)?;
    let margin = band.width * (s.warn_within_pct / 100.0);
    let rule = format!(
        "rule {:.0}% above ${:.2}, ${:.2} min width",
        s.band_pct, s.pivot_usd, s.min_band_usd
    );
    let (side, stage, seen) = if price + 1e-9 >= band.upper {
        let seen = format!("at/above ${:.2} upper band", band.upper);
        ("upper", "hit", seen)
    } else if price + 1e-9 >= band.upper - margin {
        let dist = (band.upper - price).max(0.0);
        let seen = format!("${dist:.2} from ${:.2} upper band", band.upper);
        ("upper", "near", seen)
    } else {
        let lo = band.lower?;
        if price <= lo + 1e-9 {
            ("lower", "hit", format!("at/below ${lo:.2} lower band"))
        } else if price <= lo + margin + 1e-9 {
            let dist = (price - lo).max(0.0);
            let seen = format!("${dist:.2} above ${lo:.2} lower band");
            ("lower", "near", seen)
        } else {
            return None;
        }
    };
    let other_side = match band.lower {
        _ if side == "lower" => format!("upper ${:.2}", band.upper),
        Some(lo) => format!("lower ${lo:.2}"),
        None => "lower <= $0".into(),
    };
    Some(OvernightBandWarning {
        price,
        band,
        side,
        stage,
        dedupe: format!("ovb:{side}:{stage}"),
        detail: format!(
            "Overnight band warning ({OVERNIGHT_BAND_NOTE}): price ${price:.2} is {seen} (ref ${ref_price:.2}, +/-${:.2} band, {other_side}; {rule})",
            band.width,
        ),
    })
}

/// Stock held: the symbol, the shares and where.
type Longs = Vec<(String, f64, String)>;

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// Long stock at Alpaca, Webull and Schwab as each account was last read. Then each account in
    /// use whose holdings are not known, and what reads them.
    fn longs_at_brokers(&self) -> (Longs, BTreeMap<String, &'static str>) {
        let now = self.host.now();
        let (mut longs, mut unknown) = (vec![], BTreeMap::new());
        for a in self.stock_accounts() {
            let place = format!("{} ({})", a.broker, a.mode);
            let off = a.blocked.is_some();
            let read = a
                .positions_at
                .or(a.read_at)
                .filter(|t| a.positions_read && now - *t <= HELD_KNOWN_FOR);
            let Some(read) = read else {
                // Webull's holdings are read by the ticket alone, one account at a time. One worth
                // nothing holds nothing.
                match a.broker {
                    _ if off => {}
                    "Webull" if a.figure("equity") == Some(0.0) => {}
                    "Webull" => {
                        let name = format!("{} ({})", a.label, a.mode);
                        unknown.insert(name, "the Webull ticket on this account");
                    }
                    _ => {
                        unknown.insert(place, "the Accounts page");
                    }
                }
                continue;
            };
            if off && a.mode == "paper" {
                continue;
            }
            let when = if now - read > crate::held::LIVE_CURRENT_FOR {
                format!(" as read {}", clock_words(read))
            } else {
                String::new()
            };
            for l in a.positions {
                let sym = l.symbol.trim().to_ascii_uppercase();
                // A line with no price or cost a share is an option or the like.
                let stock = l.price.is_some() || l.cost.is_some();
                if l.qty <= 1e-9 || !stock || !symbol_ok(&sym) {
                    continue;
                }
                let shares = crate::broker::units_text((l.qty * 1e9).round() as i128);
                longs.push((sym, l.qty, format!("{place}: {shares} sh{when}")));
            }
        }
        (longs, unknown)
    }

    /// Every stock held in any account as last read, and the stock under each option in this app's
    /// own books. A short counts where it is known: Alpaca's and Webull's are not kept. Asks no
    /// broker. For the marking of news alone: a stock sold since costs one line too many.
    pub fn held_anywhere(&self) -> HashSet<String> {
        let now = self.host.now();
        let mut out: HashSet<String> = self.held_symbols().into_iter().collect();
        // By account, for the program forgets its reads when it starts again.
        type Read = BTreeMap<String, (DateTime<Utc>, BTreeSet<String>)>;
        let kept: Read = self.json_mark(HELD_MARK).unwrap_or_default();
        let mut read = kept.clone();
        for a in self.stock_accounts() {
            if a.blocked.is_some() && a.mode == "paper" {
                read.remove(&a.key);
            } else if let Some(at) = a.positions_at.or(a.read_at).filter(|_| a.positions_read) {
                // A line with no price or cost a share is an option or the like.
                let stock = |l: &&crate::accounts::Line| l.price.is_some() || l.cost.is_some();
                let held = a.positions.iter().filter(|l| l.qty.abs() > 1e-9);
                let symbols = held
                    .filter(stock)
                    .map(|l| l.symbol.trim().to_ascii_uppercase());
                read.insert(a.key, (at, symbols.collect()));
            }
        }
        read.retain(|_, (at, _)| now - *at <= HELD_FOR_NEWS);
        if read != kept {
            self.set_json_mark(HELD_MARK, Some(&read));
        }
        out.extend(read.into_values().flat_map(|(_, symbols)| symbols));
        out.extend(self.option_underlyings());
        out
    }

    /// Every book's positions, then the long stock at the brokers.
    fn positions_everywhere(&self) -> Longs {
        let mut out = vec![];
        for mode in [Mode::Paper, Mode::Live] {
            for (strategy, sym, shares) in self.store().all_positions(mode).unwrap_or_default() {
                let sym = sym.trim().to_ascii_uppercase();
                if symbol_ok(&sym) {
                    let book = format!("{strategy} ({}): {shares:.0} sh", mode.as_str());
                    out.push((sym, shares, book));
                }
            }
        }
        out.extend(self.longs_at_brokers().0);
        out
    }

    pub fn open_long_positions(&self) -> Vec<HeldPosition> {
        let lists = self.store().watchlists().unwrap_or_default();
        let non_equity = |sym: &str| {
            lists
                .iter()
                .flat_map(|l| l.items.iter())
                .any(|i| i.symbol == sym && matches!(i.kind.as_str(), "option" | "future"))
        };
        let mut by_sym: BTreeMap<String, (f64, Vec<String>)> = BTreeMap::new();
        for (sym, shares, book) in self.positions_everywhere() {
            if shares <= 1e-9 || non_equity(&sym) {
                continue;
            }
            let entry = by_sym.entry(sym).or_default();
            entry.0 += shares;
            entry.1.push(book);
        }
        by_sym
            .into_iter()
            .map(|(symbol, (shares, books))| HeldPosition {
                symbol,
                shares,
                books,
            })
            .collect()
    }

    pub fn held_and_watched_stocks(&self) -> BTreeMap<String, SymbolScope> {
        let lists = self.store().watchlists().unwrap_or_default();
        let skip_kind = |sym: &str| {
            lists
                .iter()
                .flat_map(|l| l.items.iter())
                .any(|i| i.symbol == sym && matches!(i.kind.as_str(), "option" | "future" | "fund"))
        };
        let mut out: BTreeMap<String, SymbolScope> = BTreeMap::new();
        for (sym, shares, book) in self.positions_everywhere() {
            if shares.abs() <= 1e-9 || skip_kind(&sym) {
                continue;
            }
            let e = scope_of(&mut out, sym);
            e.held_shares += shares;
            e.held_books.push(book);
        }
        if let Ok(rows) = self.store().query_json(
            "SELECT DISTINCT underlying FROM option_positions WHERE contracts > 0 ORDER BY underlying",
            &[],
        ) {
            for sym in rows
                .iter()
                .filter_map(|r| r["underlying"].as_str())
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| symbol_ok(s) && !skip_kind(s))
            {
                let e = scope_of(&mut out, sym);
                if !e.held_books.iter().any(|b| b == "option underlying") {
                    e.held_books.push("option underlying".into());
                }
            }
        }
        for list in &lists {
            for item in &list.items {
                let sym = item.symbol.trim().to_ascii_uppercase();
                if !symbol_ok(&sym) || matches!(item.kind.as_str(), "option" | "future" | "fund") {
                    continue;
                }
                let e = scope_of(&mut out, sym);
                if !e.watchlists.contains(&list.name) {
                    e.watchlists.push(list.name.clone());
                }
            }
        }
        for w in self.store().watches().unwrap_or_default() {
            let sym = w.symbol.trim().to_ascii_uppercase();
            if w.past || w.muted || !symbol_ok(&sym) || skip_kind(&sym) {
                continue;
            }
            let e = scope_of(&mut out, sym);
            let tag = "watch".to_string();
            if !e.watchlists.contains(&tag) {
                e.watchlists.push(tag);
            }
        }
        out
    }

    fn alerts_scanner_on(&self) -> bool {
        self.scanner_settings().on
    }

    pub(crate) fn offering_status_json(&self) -> Value {
        let scanner_on = self.alerts_scanner_on();
        let contact_ok = self
            .sec_email()
            .is_some_and(|e| crate::vendors::email_ok(&e));
        let kind_on = !self
            .store()
            .scanner_alerts_off()
            .contains(&Kind::Offering.key().to_string());
        let active = contact_ok && kind_on && scanner_on;
        let why = if !contact_ok {
            OFFERING_OFF_WORDS
        } else if !scanner_on {
            "off: the Scanner is switched Off"
        } else if !kind_on {
            "off: OFFERING chip is switched off on Scanner alerts"
        } else {
            "on for held and watched stocks"
        };
        json!({
            "active": active,
            "contact_set": contact_ok,
            "schedule": OFFERING_SCHEDULE_WORDS,
            "why": why,
        })
    }

    /// A mark kept as JSON. One that cannot be read counts as none.
    fn json_mark<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        serde_json::from_str(&self.store().mark(key).ok()??).ok()
    }

    fn set_json_mark<T: Serialize>(&self, key: &str, v: Option<T>) {
        let words = v.map(|v| json!(v).to_string());
        let _ = self.store().set_mark(key, words.as_deref());
    }

    fn offering_watermark(&self) -> Option<DateTime<Utc>> {
        self.store()
            .mark(OFFERING_WATERMARK_MARK)
            .ok()
            .flatten()
            .and_then(|v| DateTime::parse_from_rfc3339(&v).ok())
            .map(|t| t.with_timezone(&Utc))
    }

    fn read_offering_feed(
        &self,
        now: DateTime<Utc>,
        read_sec: &OfferingSecReader<'_>,
        email: &str,
    ) -> Result<OfferingFeed, String> {
        let waiting: Option<OfferingCursor> = self.json_mark(OFFERING_CURSOR_MARK);
        let age_floor = now - OFFERING_MAX_AGE;
        let top_cutoff = self.offering_watermark().map_or(age_floor, |w| {
            if waiting.is_some() {
                w
            } else {
                w - OFFERING_OVERLAP
            }
        });
        let read_page = |offset: u32| {
            read_sec(OfferingSecAsk::Latest(offset))
                .map_err(|e| hide_email(&e, email))
                .and_then(|xml| news::edgar::parse_latest(&xml).map_err(|e| hide_email(&e, email)))
        };
        let mut feed = OfferingFeed {
            listed: Vec::new(),
            clean: true,
            failure: None,
            cursor: waiting.clone(),
        };
        let mut pages = 0u32;
        let mut reached = false;
        while pages < OFFERING_PAGES_MAX {
            let (rows, bad) = match read_page(pages * news::edgar::LATEST_COUNT) {
                Ok(v) => v,
                Err(e) if pages == 0 => return Err(e),
                Err(e) => {
                    feed.clean = false;
                    feed.failure = Some(e);
                    return Ok(feed);
                }
            };
            pages += 1;
            let full = rows.len() + bad >= news::edgar::LATEST_COUNT as usize;
            let oldest = rows.iter().map(|r| r.updated).min();
            feed.listed.extend(rows);
            if !full || oldest.is_none_or(|t| t <= top_cutoff) {
                reached = true;
                break;
            }
        }
        if !reached {
            let floor = waiting.map_or(top_cutoff, |c| c.floor.min(top_cutoff));
            feed.cursor = Some(OfferingCursor {
                start: pages * news::edgar::LATEST_COUNT,
                floor,
            });
            return Ok(feed);
        }
        let Some(mut cur) = waiting else {
            return Ok(feed);
        };
        let stop_at = cur.floor.max(age_floor);
        while pages < OFFERING_PAGES_MAX {
            let (rows, bad) = match read_page(cur.start) {
                Ok(v) => v,
                Err(e) => {
                    feed.failure = Some(e);
                    break;
                }
            };
            pages += 1;
            cur.start += news::edgar::LATEST_COUNT;
            let full = rows.len() + bad >= news::edgar::LATEST_COUNT as usize;
            let oldest = rows.iter().map(|r| r.updated).min();
            feed.listed.extend(rows);
            if !full || oldest.is_none_or(|t| t <= stop_at) {
                feed.cursor = None;
                return Ok(feed);
            }
            feed.cursor = Some(cur.clone());
        }
        Ok(feed)
    }

    fn save_offering_watermark(&self, at: DateTime<Utc>) {
        let _ = self
            .store()
            .set_mark(OFFERING_WATERMARK_MARK, Some(&at.to_rfc3339()));
    }

    fn classify_8k_offering(
        entry: &news::edgar::Listed,
        read_sec: &OfferingSecReader<'_>,
        email: &str,
    ) -> Result<EightK, String> {
        if !entry.items.is_empty() && !entry.items.iter().any(|i| i == "3.02" || i == "1.01") {
            return Ok(EightK::Clear);
        }
        let hdr_raw = read_sec(OfferingSecAsk::Headers(entry.cik, entry.accession.clone()))
            .map_err(|e| hide_email(&e, email))?;
        let headers = news::edgar::parse_headers(&hdr_raw);
        let mut items: Vec<String> = entry.items.clone();
        for it in &headers.items {
            if !items.contains(it) {
                items.push(it.clone());
            }
        }
        let relevant: Vec<String> = items
            .into_iter()
            .filter(|i| i == "3.02" || i == "1.01")
            .collect();
        if relevant.is_empty() {
            return Ok(if headers.unclosed {
                EightK::Incomplete
            } else {
                EightK::Clear
            });
        }
        let mut complete = !headers.unclosed;
        let mut pick: Vec<&news::edgar::Doc> = Vec::new();
        let candidates = headers.docs.iter().filter(|d| {
            let k = d.kind.to_ascii_uppercase();
            k.starts_with("8-K") || d.is_ex99() || k.starts_with("EX-10") || k.starts_with("EX-4")
        });
        for d in candidates {
            if !d.readable() {
                complete = false;
                continue;
            }
            if pick.len() >= OFFERING_DOCS_MAX {
                complete = false;
                continue;
            }
            pick.push(d);
        }
        let hit = |kws: Vec<&'static str>| {
            (!kws.is_empty()).then(|| EightK::Match(relevant.clone(), kws))
        };
        let described = headers
            .docs
            .iter()
            .map(|d| d.description.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(m) = hit(offering_keywords_in(&described)) {
            return Ok(m);
        }
        for doc in pick {
            let body = read_sec(OfferingSecAsk::Doc(
                entry.cik,
                entry.accession.clone(),
                doc.name.clone(),
            ))
            .map_err(|e| hide_email(&e, email))?;
            let (kws, whole_not) = offering_keywords_of(&body);
            if let Some(m) = hit(kws) {
                return Ok(m);
            }
            complete &= !whole_not;
        }
        Ok(if complete {
            EightK::Clear
        } else {
            EightK::Incomplete
        })
    }

    pub fn check_offering_filings_with(
        &self,
        now: DateTime<Utc>,
        read_sec: &OfferingSecReader<'_>,
    ) -> Result<Vec<OfferingAlertFired>, String> {
        match self.offering_poll(now, read_sec) {
            Ok((fired, None)) => Ok(fired),
            Ok((fired, Some(failed))) => {
                self.offering_failed(now, &failed);
                Ok(fired)
            }
            Err(e) => {
                self.offering_failed(now, &e);
                Err(e)
            }
        }
    }

    fn record_non_screen_alert(&self, alert: store::NewAlert) -> bool {
        let Some(clean) = crate::scanner::wall::filter_non_screen_only(vec![alert])
            .into_iter()
            .next()
        else {
            return false;
        };
        let added = self.store().scanner_alert_add(&clean).unwrap_or(false);
        if added {
            self.scanner_kept();
        }
        added
    }

    /// Keeps the alert and its idea, then sends the phone message. False if it was told before.
    fn tell(&self, now: DateTime<Utc>, n: Notice<'_>) -> bool {
        let added = self.record_non_screen_alert(store::NewAlert {
            day: calendar::scanner_day(now).to_string(),
            at: now,
            symbol: n.symbol.into(),
            kind: n.kind.key().into(),
            price: n.price,
            detail: n.detail.into(),
            dedupe: n.dedupe,
            snapshot: n.snapshot,
            screen_only: false,
        });
        if added {
            let _ = self.store().add_idea(
                n.source,
                "finding",
                n.symbol,
                &n.title,
                &n.why,
                &n.evidence.to_string(),
                None,
            );
            if let Some(words) = n.phone {
                self.host.notify(&words);
            }
        }
        added
    }

    fn offering_backoff(&self) -> Option<(DateTime<Utc>, StdDuration)> {
        let v: Value = self.json_mark(OFFERING_BACKOFF_MARK)?;
        let until = DateTime::parse_from_rfc3339(v["until"].as_str()?).ok()?;
        Some((
            until.with_timezone(&Utc),
            StdDuration::from_secs(v["secs"].as_u64()?),
        ))
    }

    fn offering_failed(&self, now: DateTime<Utc>, e: &str) {
        if !offering_error_backs_off(e) {
            return;
        }
        let wait = offering_next_backoff(self.offering_backoff().map(|(_, w)| w));
        let until = now + Duration::seconds(wait.as_secs() as i64);
        self.set_json_mark(
            OFFERING_BACKOFF_MARK,
            Some(json!({"until": until.to_rfc3339(), "secs": wait.as_secs()})),
        );
        eprintln!(
            "offering alerts: SEC read failed ({e}); next poll no sooner than {} min",
            wait.as_secs() / 60
        );
    }

    fn offering_poll(
        &self,
        now: DateTime<Utc>,
        read_sec: &OfferingSecReader<'_>,
    ) -> Result<(Vec<OfferingAlertFired>, Option<String>), String> {
        if !self.alerts_scanner_on() {
            return Ok((vec![], None));
        }
        let Some(email) = self.sec_email() else {
            return Err(OFFERING_OFF_WORDS.into());
        };
        if !crate::vendors::email_ok(&email) {
            return Err("the SEC contact email on Setup is not valid; nothing asked".into());
        }
        let off = self.store().scanner_alerts_off();
        if off.contains(&Kind::Offering.key().to_string()) {
            return Ok((vec![], None));
        }
        if self.sec_blocked_left().is_some() {
            return Err(crate::vendors::SEC_NOT_ASKED.into());
        }
        let scopes = self.held_and_watched_stocks();
        if scopes.is_empty() {
            return Ok((vec![], None));
        }
        if let Some((until, _)) = self.offering_backoff()
            && until > now
        {
            return Err(format!(
                "{OFFERING_WAITING_WORDS}, no sooner than {}",
                until.format("%H:%M UTC")
            ));
        }
        let used = std::cell::Cell::new(0u32);
        let budgeted: &OfferingSecReader<'_> = &|ask| {
            if used.get() >= OFFERING_REQUESTS_MAX {
                return Err(OFFERING_BUDGET_WORDS.to_string());
            }
            used.set(used.get() + 1);
            read_sec(ask)
        };
        let map = match self.sec_map(now) {
            Some(m) => m,
            None => {
                let raw = budgeted(OfferingSecAsk::Tickers).map_err(|e| hide_email(&e, &email))?;
                let val: Value = serde_json::from_str(&raw)
                    .map_err(|_| "SEC ticker list was not JSON".to_string())?;
                let m = news::sec::ciks(&val);
                if m.is_empty() {
                    return Err("SEC ticker list was empty".into());
                }
                self.sec_map_keep(now, m.clone());
                m
            }
        };
        let mut by_cik: BTreeMap<u64, Vec<SymbolScope>> = BTreeMap::new();
        for scope in scopes.into_values() {
            if let Some(&cik) = map.get(&scope.symbol) {
                by_cik.entry(cik).or_default().push(scope);
            }
        }
        if by_cik.is_empty() {
            return Ok((vec![], None));
        }
        let OfferingFeed {
            listed,
            mut clean,
            mut failure,
            cursor,
        } = self.read_offering_feed(now, budgeted, &email)?;
        if failure.is_some() {
            return Ok((vec![], failure));
        }

        let mut seen: Vec<String> = self.json_mark(OFFERING_SEEN_MARK).unwrap_or_default();
        let mut seen_set: BTreeSet<String> = seen.iter().cloned().collect();
        let mut seen_dirty = false;
        let mut retry: BTreeMap<String, OfferingRetry> =
            self.json_mark(OFFERING_RETRY_MARK).unwrap_or_default();
        let before = retry.len();
        retry.retain(|_, r| now - r.updated <= OFFERING_MAX_AGE);
        let mut retry_dirty = retry.len() != before;
        let mut polled: BTreeSet<String> = BTreeSet::new();
        let mut oldest_unresolved: Option<DateTime<Utc>> = None;
        let mut fired = Vec::new();

        for entry in &listed {
            if entry.role == "Reporting" || entry.role == "Filed by" {
                continue;
            }
            let Some(targets) = by_cik.get(&entry.cik) else {
                continue;
            };
            if now - entry.updated > OFFERING_MAX_AGE
                || entry.updated > now + Duration::minutes(10)
                || seen_set.contains(&entry.accession)
                || !polled.insert(entry.accession.clone())
            {
                continue;
            }
            if let Some(r) = retry.get(&entry.accession) {
                if r.expired {
                    continue;
                }
                if r.next_try > now {
                    oldest_unresolved =
                        Some(oldest_unresolved.map_or(entry.updated, |o| o.min(entry.updated)));
                    continue;
                }
            }
            let summary = if let Some(desc) = direct_offering_form(&entry.form) {
                Some(format!("SEC {} ({desc})", entry.form))
            } else if entry.form == "8-K" || entry.form == "8-K/A" {
                match Self::classify_8k_offering(entry, budgeted, &email) {
                    Ok(EightK::Match(items, kws)) => Some(format!(
                        "SEC {} (Item {}) offering/warrant filing [{}]",
                        entry.form,
                        items.join(", "),
                        kws.join(", ")
                    )),
                    Ok(EightK::Clear) => {
                        seen_set.insert(entry.accession.clone());
                        seen.push(entry.accession.clone());
                        seen_dirty = true;
                        continue;
                    }
                    Err(e) if e != OFFERING_BUDGET_WORDS => {
                        failure = Some(e);
                        clean = false;
                        break;
                    }
                    other => {
                        let spent = other.is_err();
                        if spent {
                            oldest_unresolved = Some(
                                oldest_unresolved.map_or(entry.updated, |o| o.min(entry.updated)),
                            );
                            continue;
                        }
                        let first = OfferingRetry {
                            attempts: 0,
                            next_try: now,
                            updated: entry.updated,
                            expired: false,
                        };
                        let r = retry.entry(entry.accession.clone()).or_insert(first);
                        r.attempts += 1;
                        retry_dirty = true;
                        if r.attempts >= OFFERING_TRIES_MAX {
                            r.expired = true;
                            eprintln!(
                                "offering alerts: {} {} could not be fully examined in {} tries; given up, not marked examined",
                                entry.form, entry.accession, r.attempts
                            );
                        } else {
                            r.next_try = now + OFFERING_RETRY_STEP * r.attempts as i32;
                            oldest_unresolved = Some(
                                oldest_unresolved.map_or(entry.updated, |o| o.min(entry.updated)),
                            );
                        }
                        continue;
                    }
                }
            } else {
                continue;
            };
            let Some(summary) = summary else { continue };
            let Some(link) = news::sec::filing_link(entry.cik, &entry.accession) else {
                continue;
            };
            seen_set.insert(entry.accession.clone());
            seen.push(entry.accession.clone());
            seen_dirty = true;

            for scope in targets {
                let scope_label = scope.label();
                let detail = hide_email(&format!("{summary} · {link}"), &email);
                let phone = format!(
                    "OFFERING ALERT on {} ({scope_label}) — {summary}: {link}",
                    scope.symbol
                );
                let told = self.tell(
                    now,
                    Notice {
                        source: scope.source(),
                        symbol: &scope.symbol,
                        kind: Kind::Offering,
                        price: None,
                        detail: &detail,
                        dedupe: format!("off:{}", entry.accession),
                        snapshot: json!({
                            "strategy": scope_label,
                            "held_shares": scope.held_shares,
                            "form": entry.form,
                            "accession": entry.accession,
                            "link": link,
                            "notify_only": true,
                        }),
                        title: format!("{}: SEC {} ({scope_label})", scope.symbol, entry.form),
                        why: format!("{detail}. Notify only: no order is sent."),
                        evidence: json!({
                            "symbol": scope.symbol,
                            "scope": scope_label,
                            "form": entry.form,
                            "accession": entry.accession,
                            "link": link,
                            "seen": detail,
                            "notify_only": true,
                        }),
                        phone: Some(hide_email(&phone, &email)),
                    },
                );
                if !told {
                    continue;
                }
                fired.push(OfferingAlertFired {
                    symbol: scope.symbol.clone(),
                    scope: scope_label,
                    form: entry.form.clone(),
                    accession: entry.accession.clone(),
                    link: link.clone(),
                    detail,
                });
            }
        }
        if seen_dirty {
            let newest = &seen[seen.len().saturating_sub(OFFERING_SEEN_MAX)..];
            self.set_json_mark(OFFERING_SEEN_MARK, Some(newest));
        }
        let kept = retry.len();
        retry.retain(|a, _| !seen_set.contains(a));
        if retry_dirty || retry.len() != kept {
            self.set_json_mark(OFFERING_RETRY_MARK, Some(&retry));
        }
        let newest = listed
            .iter()
            .map(|e| e.updated)
            .filter(|t| *t <= now + Duration::minutes(10))
            .max();
        if clean {
            match (oldest_unresolved, newest) {
                (Some(u), _) => self.save_offering_watermark(u),
                (None, Some(n)) if self.offering_watermark().is_none_or(|w| n > w) => {
                    self.save_offering_watermark(n);
                }
                _ => {}
            }
        }
        if failure.is_none() {
            self.set_json_mark(OFFERING_CURSOR_MARK, cursor);
            let _ = self.store().set_mark(OFFERING_BACKOFF_MARK, None);
        }
        Ok((fired, failure))
    }

    pub fn check_offering_filings(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<OfferingAlertFired>, String> {
        if !self.alerts_scanner_on() {
            return Ok(vec![]);
        }
        let Some(email) = self.sec_email() else {
            return Err(OFFERING_OFF_WORDS.into());
        };
        if let Some(left) = self.sec_blocked_left() {
            crate::vendors::SEC_GATE.block(Instant::now(), left);
            return Err(crate::vendors::SEC_NOT_ASKED.into());
        }
        let sec = crate::vendors::Sec::new(&email)
            .ok_or_else(|| "the SEC contact email on Setup is not valid".to_string())?;
        self.check_offering_filings_with(now, &|ask| match ask {
            OfferingSecAsk::Tickers => sec.tickers().map(|v| v.to_string()),
            OfferingSecAsk::Latest(start) => sec.latest(start),
            OfferingSecAsk::Headers(cik, acc) => sec.filing_headers(cik, &acc),
            OfferingSecAsk::Doc(cik, acc, name) => sec
                .document(cik, &acc, &name, crate::vendors::SEC_EXHIBIT_MAX)
                .map(|(mut t, cut)| {
                    if cut {
                        t.push_str(OFFERING_DOC_CUT);
                    }
                    t
                }),
        })
    }

    fn exit_cues_on(&self, off: &[String]) -> bool {
        let all_kinds_off = [
            Kind::ExitHighVolRed,
            Kind::ExitToppingTail,
            Kind::ExitVwapLoss,
        ]
        .iter()
        .all(|k| off.contains(&k.key().to_string()));
        self.alerts_scanner_on() && !all_kinds_off
    }

    pub fn check_exit_cues_with(
        &self,
        now: DateTime<Utc>,
        read_bars: &BarReader<'_>,
    ) -> Vec<ExitCueFired> {
        let off = self.store().scanner_alerts_off();
        if !self.exit_cues_on(&off) {
            return vec![];
        }
        let mut held = self.open_long_positions();
        let looks = &self.scanner.exit_looks;
        {
            let mut looks = looks.lock().expect("scanner");
            looks.retain(|s, _| held.iter().any(|p| p.symbol == *s));
            held.sort_by_key(|p| looks.get(&p.symbol).and_then(|l| l.tried));
        }
        let mut fired = Vec::new();
        for pos in held.into_iter().take(EXIT_POSITIONS_MAX) {
            let read = read_bars(&pos.symbol, now);
            let cues = {
                let mut looks = looks.lock().expect("scanner");
                let look = looks.entry(pos.symbol.clone()).or_default();
                look.tried = Some(now);
                let bars = match read {
                    Ok(b) => b,
                    Err(why) => {
                        let since = look.failing.take().map(|(t, _)| t);
                        let since = since.or(look.looked).unwrap_or(now);
                        look.failing = Some((since, why));
                        continue;
                    }
                };
                look.looked = Some(now);
                look.failing = None;
                let done = completed_minute_bars(&bars, now);
                let after = look.candle;
                look.candle = done.last().map(|b| b.at).max(after);
                exit_cues_since(&done, after, now)
            };
            let books = pos.books.join(", ");
            for cue in cues {
                let words = cue.kind.words();
                let phone = format!(
                    "{words} on {} ({books}) at ${:.2}: {} — notify only, no order sent.",
                    pos.symbol, cue.price, cue.detail
                );
                let told = self.tell(
                    now,
                    Notice {
                        source: "scan",
                        symbol: &pos.symbol,
                        kind: cue.kind,
                        price: Some(cue.price),
                        detail: &cue.detail,
                        dedupe: cue.dedupe,
                        snapshot: json!({
                            "strategy": books,
                            "held_shares": pos.shares,
                            "notify_only": true,
                        }),
                        title: format!("{}: {words} ({books})", pos.symbol),
                        why: format!(
                            "{}. Notify only: no order is sent, sized or cancelled.",
                            cue.detail
                        ),
                        evidence: json!({
                            "symbol": pos.symbol,
                            "books": pos.books,
                            "shares": pos.shares,
                            "kind": cue.kind.key(),
                            "price": cue.price,
                            "bar_at": cue.bar_at.to_rfc3339(),
                            "seen": cue.detail,
                            "notify_only": true,
                        }),
                        phone: (!off.contains(&cue.kind.key().to_string())).then_some(phone),
                    },
                );
                if !told {
                    continue;
                }
                fired.push(ExitCueFired {
                    symbol: pos.symbol.clone(),
                    books: books.clone(),
                    kind: cue.kind,
                    price: cue.price,
                    detail: cue.detail,
                });
            }
        }
        fired
    }

    fn minute_bars_for_position(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
    ) -> Result<Vec<MinuteBar>, String> {
        if let Some(cached) = self
            .scanner
            .state
            .lock()
            .expect("scanner")
            .syms
            .get(symbol)
            .and_then(|s| s.minute_bars.as_ref())
            .filter(|m| now - m.read_at <= SCANNER_BARS_FRESH)
            .map(|m| m.whole(now))
        {
            return Ok(cached);
        }
        let read = self.app().market_reader().minute_bars(symbol, now)?;
        Ok(read.whole(now))
    }

    pub fn check_exit_cues(&self, now: DateTime<Utc>) -> Vec<ExitCueFired> {
        if !trading_hours(now) {
            return vec![];
        }
        self.check_exit_cues_with(now, &|sym, t| self.minute_bars_for_position(sym, t))
    }

    pub(crate) fn overnight_band_settings(&self) -> OvernightBandSettings {
        self.store()
            .scanner_setting(OVERNIGHT_BAND_KEY)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str::<OvernightBandSettings>(&v).ok())
            .filter(|s| overnight_band_ok(s).is_ok())
            .unwrap_or_default()
    }

    pub(crate) fn overnight_band_quote_json(
        &self,
        price: f64,
        ref_price: f64,
        now: DateTime<Utc>,
    ) -> Option<Value> {
        let s = self.overnight_band_settings();
        let b = compute_overnight_band(ref_price, &s)?;
        let w = evaluate_overnight_band(price, ref_price, &s);
        Some(json!({
            "active_session": calendar::session_phase(now) == calendar::Phase::Night,
            "ref_price": b.ref_price,
            "width": b.width,
            "upper": b.upper,
            "lower": b.lower,
            "warning": w.map(|x| x.detail),
            "note": OVERNIGHT_BAND_NOTE,
        }))
    }

    pub fn check_overnight_bands_with(
        &self,
        now: DateTime<Utc>,
        read_quotes: &OvernightQuoteReader<'_>,
    ) -> Vec<OvernightBandFired> {
        if !self.alerts_scanner_on() || calendar::session_phase(now) != calendar::Phase::Night {
            return vec![];
        }
        let off = self.store().scanner_alerts_off();
        if off.contains(&Kind::OvernightBand.key().to_string()) {
            return vec![];
        }
        let scopes = self.held_and_watched_stocks();
        if scopes.is_empty() {
            return vec![];
        }
        let syms: Vec<String> = scopes
            .keys()
            .take(schwab::market::QUOTES_MAX)
            .cloned()
            .collect();
        let Ok(quotes) = read_quotes(&syms, now) else {
            return vec![];
        };
        let settings = self.overnight_band_settings();
        let mut fired = Vec::new();

        for sym in syms {
            let Some(&(price, ref_price)) = quotes.get(&sym) else {
                continue;
            };
            let Some(scope) = scopes.get(&sym) else {
                continue;
            };
            let Some(warn) = evaluate_overnight_band(price, ref_price, &settings) else {
                continue;
            };
            let scope_label = scope.label();
            let words = Kind::OvernightBand.words();
            let told = self.tell(
                now,
                Notice {
                    source: scope.source(),
                    symbol: &sym,
                    kind: Kind::OvernightBand,
                    price: Some(warn.price),
                    detail: &warn.detail,
                    dedupe: warn.dedupe,
                    snapshot: json!({
                        "strategy": scope_label,
                        "held_shares": scope.held_shares,
                        "ref_price": warn.band.ref_price,
                        "upper_band": warn.band.upper,
                        "lower_band": warn.band.lower,
                        "disclaimer": OVERNIGHT_BAND_NOTE,
                        "notify_only": true,
                    }),
                    title: format!("{sym}: {words} ({scope_label})"),
                    why: format!("{}. Notify only: no order is sent.", warn.detail),
                    evidence: json!({
                        "symbol": sym,
                        "scope": scope_label,
                        "price": warn.price,
                        "ref_price": warn.band.ref_price,
                        "upper_band": warn.band.upper,
                        "lower_band": warn.band.lower,
                        "disclaimer": OVERNIGHT_BAND_NOTE,
                        "seen": warn.detail,
                        "notify_only": true,
                    }),
                    phone: Some(format!(
                        "{words} on {sym} ({scope_label}) at ${:.2}: {} — notify only, no order sent.",
                        warn.price, warn.detail,
                    )),
                },
            );
            if !told {
                continue;
            }
            fired.push(OvernightBandFired {
                symbol: sym,
                scope: scope_label,
                price: warn.price,
                ref_price: warn.band.ref_price,
                upper: warn.band.upper,
                lower: warn.band.lower,
                detail: warn.detail,
            });
        }
        fired
    }

    fn overnight_quotes_for_symbols(
        &self,
        symbols: &[String],
        now: DateTime<Utc>,
    ) -> Result<OvernightQuoteMap, String> {
        let mut out = OvernightQuoteMap::new();
        let mut need = Vec::new();
        let mut no_close = Vec::new();
        {
            let st = self.scanner.state.lock().expect("scanner");
            for sym in symbols {
                let cached = st.syms.get(sym).and_then(|s| cached_overnight_pair(s, now));
                match cached {
                    Some((px, Some(close))) => {
                        out.insert(sym.clone(), (px, close));
                    }
                    Some((_, None)) => no_close.push(sym.clone()),
                    None => need.push(sym.clone()),
                }
            }
        }
        if need.is_empty()
            || !schwab::market::signed_in(&self.root, Utc::now())
            || calendar::gateway_quiet(now)
        {
            return Ok(out);
        }
        // Those without a known close go along; for them alone nothing is asked.
        need.extend(no_close);
        let client = self.schwab.client();
        let lanes = self.schwab.market.lanes();
        lanes.set_others(self.schwab.helper.recent());
        lanes.set_probe(schwab::market::probe_running(&self.root));
        let market = Market {
            root: &self.root,
            client: &client,
            lanes: &lanes,
        };
        if let Ok(quotes) = market.quotes(&need, Lane::Scanner, now) {
            for q in quotes {
                if !overnight_quote_fresh(q.trade_time.or(q.quote_time), now) {
                    continue;
                }
                let price = q.last.or(q.mark).unwrap_or(0.0);
                let ref_px = q.regular_last.unwrap_or(0.0);
                if price > 0.0 && ref_px > 0.0 {
                    out.insert(q.symbol.trim().to_ascii_uppercase(), (price, ref_px));
                }
            }
        }
        Ok(out)
    }

    pub fn check_overnight_bands(&self, now: DateTime<Utc>) -> Vec<OvernightBandFired> {
        self.check_overnight_bands_with(now, &|syms, t| self.overnight_quotes_for_symbols(syms, t))
    }

    /// What the exit cues do not see now: an account whose holdings are not known, and a stock
    /// held whose candles do not come.
    fn exit_cues_unseen(&self, now: DateTime<Utc>, off: &[String]) -> Vec<Value> {
        if !self.exit_cues_on(off) || !trading_hours(now) {
            return vec![];
        }
        let row = |symbol: &str, at: DateTime<Utc>, detail: String, src: &str| {
            json!({
                "at": store::stamp(at),
                "symbol": symbol,
                "kind": "not_checked",
                "words": "exit cues not checked",
                "detail": detail,
                "notify_only": true,
                "src": src,
            })
        };
        let accounts = self.longs_at_brokers().1.into_iter().map(|(place, open)| {
            row(
                &place,
                now,
                format!("what it holds was not read in the last 12 hours: open {open} once"),
                "the accounts as this program last read them",
            )
        });
        let looks = self.scanner.exit_looks.lock().expect("scanner").clone();
        let stocks = looks.iter().filter_map(|(sym, l)| {
            let (since, why) = l.failing.as_ref()?;
            let detail = format!("not checked since {}: {why}", clock_words(*since));
            Some(row(sym, *since, detail, "the exit cues' last look"))
        });
        accounts.chain(stocks).collect()
    }

    pub(crate) fn position_alerts_json(&self) -> Vec<Value> {
        let now = self.host.now();
        let day = calendar::scanner_day(now).to_string();
        let off = self.store().scanner_alerts_off();
        let mut rows = self.exit_cues_unseen(now, &off);
        let held: BTreeMap<String, HeldPosition> = self
            .open_long_positions()
            .into_iter()
            .map(|p| (p.symbol.clone(), p))
            .collect();
        let watched = self.held_and_watched_stocks();
        let told = crate::scanner::wall::filter_non_screen_only(
            self.store()
                .scanner_alerts(&day, &off, 80)
                .unwrap_or_default(),
        )
        .into_iter()
        .filter(|a| match Kind::parse(&a.kind) {
            Some(k) if k.is_exit_cue() => held.contains_key(&a.symbol),
            Some(Kind::Offering | Kind::OvernightBand) => watched.contains_key(&a.symbol),
            _ => false,
        })
        .take(20)
        .map(|mut a| {
            a.snapshot =
                crate::scanner::wall::sanitize_alert_snapshot_for_non_screen(&a.snapshot, || {
                    crate::scanner::feed::News::NotChecked {
                        why: "not asked".into(),
                    }
                });
            let words = Kind::parse(&a.kind).map(Kind::words).unwrap_or(&a.kind);
            let books = a.snapshot["strategy"]
                .as_str()
                .map(str::to_string)
                .or_else(|| held.get(&a.symbol).map(|h| h.books.join(", ")))
                .or_else(|| watched.get(&a.symbol).map(SymbolScope::label))
                .unwrap_or_default();
            json!({
                "id": a.id,
                "at": a.at,
                "symbol": a.symbol,
                "kind": a.kind,
                "words": words,
                "price": a.price,
                "books": books,
                "form": a.snapshot.get("form").and_then(Value::as_str),
                "link": a.snapshot.get("link").and_then(Value::as_str),
                "detail": a.detail,
                "notify_only": true,
                "src": format!(
                    "table scanner_alerts, row id={} (read only)",
                    a.id
                ),
            })
        });
        rows.extend(told);
        rows
    }
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    if app.alert_pack_running.swap(true, SeqCst) {
        return;
    }
    let exit_app = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EXIT_CUES_EVERY).await;
            let a = exit_app.clone();
            let now = a.host.now();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = a.check_exit_cues(now);
                let _ = a.check_overnight_bands(now);
            })
            .await;
        }
    });
    let offering_app = app.clone();
    tokio::spawn(async move {
        loop {
            let wait = offering_poll_every(offering_app.host.now());
            tokio::time::sleep(wait).await;
            let a = offering_app.clone();
            let now = a.host.now();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = a.check_offering_filings(now);
            })
            .await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(h: u32, m: u32, s: u32) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), h, m)
            + Duration::seconds(i64::from(s))
    }

    fn bar(m: i64, o: f64, h: f64, l: f64, c: f64, v: f64) -> MinuteBar {
        MinuteBar {
            at: at(9, 30, 0) + Duration::minutes(m),
            open: o,
            high: h,
            low: l,
            close: c,
            volume: v,
        }
    }

    #[test]
    fn high_volume_red_candle_fires_only_on_heavy_red_bars() {
        let bars = vec![
            bar(0, 5.00, 5.30, 5.00, 5.25, 40_000.0),
            bar(1, 5.25, 5.60, 5.22, 5.55, 50_000.0),
            bar(2, 5.55, 5.90, 5.52, 5.85, 60_000.0),
            bar(3, 5.85, 5.88, 5.55, 5.60, 120_000.0),
        ];
        assert!(detect_exit_cues(&bars, at(9, 33, 30)).is_empty());
        let cues = detect_exit_cues(&bars, at(9, 34, 5));
        let hvr = cues
            .iter()
            .find(|c| c.kind == Kind::ExitHighVolRed)
            .expect("high-vol red cue");
        assert!((hvr.price - 5.60).abs() < 1e-9);
        assert!(hvr.detail.contains("high-volume 1m red candle"));
        assert!(hvr.detail.contains("notify only"));

        let mut light = bars.clone();
        light[3] = bar(3, 5.85, 5.88, 5.70, 5.74, 25_000.0);
        assert!(
            !detect_exit_cues(&light, at(9, 34, 5))
                .iter()
                .any(|c| c.kind == Kind::ExitHighVolRed)
        );
    }

    #[test]
    fn topping_tail_fires_at_new_session_high_and_skips_midrange_wicks() {
        let bars = vec![
            bar(0, 6.00, 6.30, 5.98, 6.26, 45_000.0),
            bar(1, 6.26, 6.50, 6.24, 6.45, 55_000.0),
            bar(2, 6.45, 7.00, 6.40, 6.48, 70_000.0),
        ];
        let cues = detect_exit_cues(&bars, at(9, 33, 5));
        let tt = cues
            .iter()
            .find(|c| c.kind == Kind::ExitToppingTail)
            .expect("topping tail cue");
        assert!((tt.price - 6.48).abs() < 1e-9);
        assert!(tt.detail.contains("topping tail at new session high $7.00"));

        let below_high = vec![
            bar(0, 6.00, 6.80, 5.98, 6.60, 45_000.0),
            bar(1, 6.10, 6.55, 6.05, 6.12, 50_000.0),
        ];
        assert!(
            !detect_exit_cues(&below_high, at(9, 32, 5))
                .iter()
                .any(|c| c.kind == Kind::ExitToppingTail)
        );
    }

    #[test]
    fn loss_of_vwap_fires_when_bar_closes_red_below_session_vwap() {
        let bars = vec![
            bar(0, 5.00, 5.40, 5.00, 5.35, 60_000.0),
            bar(1, 5.35, 5.45, 5.30, 5.38, 50_000.0),
            bar(2, 5.38, 5.39, 5.02, 5.06, 45_000.0),
        ];
        let cues = detect_exit_cues(&bars, at(9, 33, 5));
        let vl = cues
            .iter()
            .find(|c| c.kind == Kind::ExitVwapLoss)
            .expect("vwap loss cue");
        assert!((vl.price - 5.06).abs() < 1e-9);
        assert!(vl.detail.contains("lost session VWAP"));

        let mut stay_below = bars;
        stay_below.push(bar(3, 5.06, 5.10, 4.95, 4.98, 40_000.0));
        assert!(
            !detect_exit_cues(&stay_below, at(9, 34, 5))
                .iter()
                .any(|c| c.kind == Kind::ExitVwapLoss)
        );
    }

    #[test]
    fn offering_poll_schedule_uses_2_min_in_peak_windows_and_5_min_elsewhere() {
        assert_eq!(offering_poll_every(at(6, 59, 0)), OFFERING_NORMAL_EVERY);
        assert_eq!(offering_poll_every(at(7, 0, 0)), OFFERING_FAST_EVERY);
        assert_eq!(offering_poll_every(at(9, 29, 59)), OFFERING_FAST_EVERY);
        assert_eq!(offering_poll_every(at(9, 30, 0)), OFFERING_NORMAL_EVERY);
        assert_eq!(offering_poll_every(at(15, 59, 0)), OFFERING_NORMAL_EVERY);
        assert_eq!(offering_poll_every(at(16, 0, 0)), OFFERING_FAST_EVERY);
        assert_eq!(offering_poll_every(at(19, 59, 0)), OFFERING_FAST_EVERY);
        assert_eq!(offering_poll_every(at(20, 0, 0)), OFFERING_NORMAL_EVERY);
        let sat = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(), 7, 30);
        assert_eq!(offering_poll_every(sat), OFFERING_NORMAL_EVERY);
    }

    #[test]
    fn offering_forms_and_8k_keywords_match_dilution_and_ignore_boilerplate() {
        for f in [
            "S-1", "S-1/A", "S-3", "S-3ASR", "F-1", "F-3", "424B4", "424B5",
        ] {
            assert!(direct_offering_form(f).is_some(), "{f}");
        }
        for f in ["4", "8-K", "10-Q", "10-K", "SCHEDULE 13G"] {
            assert!(direct_offering_form(f).is_none(), "{f}");
        }
        let dilutive = "Item 1.01. The Company entered into a Securities Purchase \
            Agreement for a registered direct offering of 3,000,000 shares and \
            pre-funded warrants.";
        let kws = offering_keywords_in(dilutive);
        assert!(kws.contains(&"registered direct"), "{kws:?}");
        assert!(kws.contains(&"securities purchase agreement"), "{kws:?}");
        assert!(kws.contains(&"pre-funded warrants"), "{kws:?}");

        let commercial = "<html><body>Item 1.01. Master Cloud License Agreement. \
            Each party represents and warrants that it is duly organized and in \
            good standing without warrant of merchantability.</body></html>";
        assert!(offering_keywords_in(commercial).is_empty());

        for text in [
            "Item 1.01. Software subscription agreement for our cloud platform.",
            "Each party warrants that it has authority to sign this agreement.",
            "The seller warrants the goods and warrants that title is clear.",
            "Licensor warrants to the other party that the warrants of its \
             officers are in order.",
            "Entry into a subscription agreement for 12 user seats; Supplier \
             warrants the service levels.",
            "Item 1.01. The Company warrants that the equipment is in good order.",
            "Item 1.01. Lease. Tenant warrants quiet use. Shares of the \
             building's cost are split.",
        ] {
            assert!(offering_keywords_in(text).is_empty(), "{text}");
        }
        let sub = offering_keywords_in(
            "Item 1.01. The Company signed a subscription agreement to sell \
             2,000,000 shares of common stock at a purchase price per share of $1.50.",
        );
        assert_eq!(sub, vec!["subscription agreement"]);
        let w = offering_keywords_in(
            "Item 3.02. The Company issued warrants to purchase 500,000 shares \
             of common stock.",
        );
        assert_eq!(w, vec!["warrants"]);
        assert!(offering_keywords_in("a leftover warrants line").is_empty());
    }

    #[test]
    fn overnight_quotes_need_a_recent_time_stamp() {
        let now = at(22, 15, 0);
        let ms = |d: Duration| Some((now - d).timestamp_millis());
        assert!(overnight_quote_fresh(ms(Duration::minutes(5)), now));
        assert!(!overnight_quote_fresh(ms(Duration::minutes(31)), now));
        assert!(!overnight_quote_fresh(None, now));
        assert!(!overnight_quote_fresh(ms(-Duration::hours(1)), now));
    }

    #[test]
    fn offering_backoff_doubles_up_to_thirty_minutes() {
        let mins = |d: StdDuration| d.as_secs() / 60;
        let mut w = offering_next_backoff(None);
        let mut seq = vec![mins(w)];
        for _ in 0..5 {
            w = offering_next_backoff(Some(w));
            seq.push(mins(w));
        }
        assert_eq!(seq, vec![5, 10, 20, 30, 30, 30]);
        assert!(offering_error_backs_off("HTTP 503"));
        assert!(offering_error_backs_off("no connection (timed out)"));
        assert!(!offering_error_backs_off("HTTP 403"));
        assert!(!offering_error_backs_off(&format!(
            "{OFFERING_WAITING_WORDS}, no sooner"
        )));
        assert!(!offering_error_backs_off("HTTP 429"));
        assert!(!offering_error_backs_off(crate::vendors::SEC_NOT_ASKED));
        assert!(!offering_error_backs_off(OFFERING_BUDGET_WORDS));
    }

    fn print_of(
        print_at: Option<DateTime<Utc>>,
        read_at: DateTime<Utc>,
    ) -> crate::scanner::feed::Print {
        crate::scanner::feed::Print {
            symbol: "ABCD".into(),
            last: Some(4.0),
            bid: None,
            ask: None,
            prev_close: Some(3.0),
            change_pct: None,
            volume: None,
            high: None,
            low: None,
            open: None,
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at,
            realtime: None,
            exchange: None,
            asset_sub_type: None,
            source: "test",
            tape: crate::scanner::feed::Tape::Whole,
            read_at,
        }
    }

    #[test]
    fn a_cached_overnight_price_is_fresh_and_measured_from_the_days_own_close() {
        let now = at(22, 15, 0);
        let m = |n: i64| Duration::minutes(n);
        let pair = |print_at, read_at, close: Option<DateTime<Utc>>| {
            let s = crate::scanner::engine::Sym {
                print: Some(print_of(print_at, read_at)),
                day_close: close.map(|read| (3.9, read)),
                ..Default::default()
            };
            cached_overnight_pair(&s, now)
        };
        let after = Some(at(17, 0, 0));
        // Yesterday's close is 3.0; the day itself closed at 3.9.
        assert_eq!(pair(Some(now - m(5)), now, after), Some((4.0, Some(3.9))));
        assert_eq!(
            pair(Some(now - m(5)), now, Some(at(11, 0, 0))),
            Some((4.0, None)),
            "a price of the session is not its close"
        );
        assert_eq!(pair(Some(now - m(90)), now, after), None);
        assert_eq!(pair(None, now, after), None);
        assert_eq!(pair(Some(now + m(30)), now, after), None);
        assert_eq!(
            pair(Some(now - m(1)), now - Duration::hours(3), after),
            None
        );
    }

    #[test]
    fn overnight_band_uses_configurable_settings_and_marks_unverified() {
        let def = OvernightBandSettings::default();
        let low_px = compute_overnight_band(2.0, &def).unwrap();
        assert!((low_px.width - 3.0).abs() < 1e-9);
        assert!((low_px.upper - 5.0).abs() < 1e-9);
        assert!(low_px.lower.is_none());
        let w_up = evaluate_overnight_band(4.50, 2.0, &def).expect("near upper");
        assert_eq!(w_up.side, "upper");
        assert_eq!(w_up.stage, "near");
        assert!(w_up.detail.contains(OVERNIGHT_BAND_NOTE));
        assert!(evaluate_overnight_band(0.50, 2.0, &def).is_none());

        let hi_px = compute_overnight_band(20.0, &def).unwrap();
        assert!((hi_px.width - 4.0).abs() < 1e-9);
        assert!((hi_px.upper - 24.0).abs() < 1e-9);
        assert_eq!(hi_px.lower, Some(16.0));
        assert!(evaluate_overnight_band(22.0, 20.0, &def).is_none());
        let w_lo = evaluate_overnight_band(16.50, 20.0, &def).expect("near lower");
        assert_eq!(w_lo.side, "lower");
        assert!(w_lo.detail.contains(OVERNIGHT_BAND_NOTE));

        let custom = OvernightBandSettings {
            band_pct: 25.0,
            pivot_usd: 10.0,
            min_band_usd: 2.5,
            warn_within_pct: 10.0,
        };
        assert!(overnight_band_ok(&custom).is_ok());
        let cb = compute_overnight_band(12.0, &custom).unwrap();
        assert!((cb.width - 3.0).abs() < 1e-9);
        assert!(
            overnight_band_ok(&OvernightBandSettings {
                band_pct: 0.0,
                ..def
            })
            .is_err()
        );
    }

    #[test]
    fn overnight_band_words_stay_to_the_letter() {
        let s = OvernightBandSettings::default();
        let told = |price: f64, reference: f64| {
            let w = evaluate_overnight_band(price, reference, &s).unwrap();
            let band = w
                .detail
                .strip_prefix(
                    "Overnight band warning (unverified: check the exchange rule): price ",
                )
                .and_then(|d| d.strip_suffix("; rule 20% above $15.00, $3.00 min width)"));
            (w.dedupe, band.unwrap().to_string(), w.side, w.stage)
        };
        for (price, reference, key, words, side, stage) in [
            (
                24.0,
                20.0,
                "ovb:upper:hit",
                "$24.00 is at/above $24.00 upper band (ref $20.00, +/-$4.00 band, lower $16.00",
                "upper",
                "hit",
            ),
            (
                5.5,
                2.0,
                "ovb:upper:hit",
                "$5.50 is at/above $5.00 upper band (ref $2.00, +/-$3.00 band, lower <= $0",
                "upper",
                "hit",
            ),
            (
                23.5,
                20.0,
                "ovb:upper:near",
                "$23.50 is $0.50 from $24.00 upper band (ref $20.00, +/-$4.00 band, lower $16.00",
                "upper",
                "near",
            ),
            (
                15.5,
                20.0,
                "ovb:lower:hit",
                "$15.50 is at/below $16.00 lower band (ref $20.00, +/-$4.00 band, upper $24.00",
                "lower",
                "hit",
            ),
            (
                16.5,
                20.0,
                "ovb:lower:near",
                "$16.50 is $0.50 above $16.00 lower band (ref $20.00, +/-$4.00 band, upper $24.00",
                "lower",
                "near",
            ),
        ] {
            assert_eq!(
                told(price, reference),
                (key.to_string(), words.to_string(), side, stage)
            );
        }
    }

    #[test]
    fn screen_only_alerts_are_dropped_by_shared_filter_before_watches_or_telegram() {
        let now = Utc::now();
        let blocked = store::NewAlert {
            day: "2026-12-07".into(),
            at: now,
            symbol: "ALPA".into(),
            kind: Kind::Offering.key().into(),
            price: None,
            detail: "Alpaca-derived".into(),
            dedupe: "alp1".into(),
            snapshot: json!({"source": "Alpaca"}),
            screen_only: true,
        };
        assert!(
            crate::scanner::wall::filter_non_screen_only(vec![blocked]).is_empty(),
            "screen_only alert must never pass alert_pack's non-screen filter"
        );
    }
}
