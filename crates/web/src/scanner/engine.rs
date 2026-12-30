use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use engine::calendar;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::feed::{
    BarVolumes, DayVolumes, FloatRead, FloatState, InstrumentStatus, LastRow, LastSession,
    MinuteBars, News, NewsSnapshot, Print, Sources, Tape, float_state,
};
use super::pillars::{self, Preset, Thresholds};
use super::relvol;
use super::view;
use super::wide;

pub const TICK: StdDuration = StdDuration::from_secs(5);
pub const SHORT_LIST_MAX: usize = 30;
pub const LOSERS_SHORT_MAX: usize = 6;
pub const SHORT_EVERY: Duration = Duration::seconds(10);
pub const PENDING_MAX: usize = 40;
pub const PENDING_ASK_EVERY: Duration = Duration::minutes(2);
pub const FRESH_PER_READ: usize = 10;
pub const DISCOVER_EVERY: Duration = Duration::seconds(60);
pub const AUDIT_CYCLE: Duration = Duration::minutes(5);
pub const AUDIT_PER_CYCLE: u32 = 3;
pub const AUDIT_RETRY: Duration = Duration::minutes(2);
pub const MINUTE_BARS_EVERY: Duration = Duration::seconds(60);
/// How long minute candles wait, at most, for the history of a stock off the short list.
const MINUTE_BARS_LATE: Duration = Duration::seconds(90);
/// After a failed history or float read; doubled for each more in a row.
pub const RETRY_FIRST: Duration = Duration::minutes(5);
pub const RETRY_MOST: Duration = Duration::minutes(60);
/// The names one request for prices holds, at every source.
pub const READ_MAX: usize = 50;
/// Of the names read beside the short list, at most this many go to the movers, so that every
/// known name gets its turn.
const MOVERS_PER_READ: usize = 35;
/// A stock up this much, or on a market list, is read again after `MOVER_AGAIN`.
const MOVER_UP_PCT: f64 = 10.0;
const MOVER_AGAIN: Duration = Duration::seconds(60);
/// After this many refusals in a row the next names get their turn.
const REFUSED_MAX: u8 = 3;
pub const READINGS_KEEP: Duration = Duration::minutes(20);
pub const FIVE_SLACK: Duration = Duration::minutes(2);

pub const ON: &str = "on";
pub const PRESET: &str = "preset";
pub const RELVOL_DAYS: &str = "relvol_days";
pub const NEWS_HOURS: &str = "news_hours";
pub const NEWS_HOURS_DEFAULT: u32 = 24;
pub const NEWS_HOURS_MAX: u32 = 168;
pub const MY_OWN: &str = "my_own";
pub const SOUND_OFF: &str = "sound_off";
pub const FLOOR_DOLLAR_VOL: &str = "floor_dollar_vol";
pub const FLOOR_SPREAD_REG_PCT: &str = "floor_spread_reg_pct";
pub const FLOOR_SPREAD_EXT_PCT: &str = "floor_spread_ext_pct";

pub const FLOOR_DOLLAR_VOL_DEFAULT: f64 = 250_000.0;
pub const FLOOR_SPREAD_REG_PCT_DEFAULT: f64 = 3.0;
pub const FLOOR_SPREAD_EXT_PCT_DEFAULT: f64 = 5.0;
pub const PM_VOL_MIN_PCT: &str = "pm_vol_min_pct";
pub const ALERT_FILTER: &str = "alert_filter";
pub const SHOW_COLLAPSED: &str = "show_collapsed";
pub const SHOW_OUTSIDE_PRICE: &str = "show_outside_price";
pub const SHOW_STALE: &str = "show_stale";
pub const HIDE_COUNTRIES: &str = "hide_countries";
pub const HIDE_COUNTRIES_MAX: usize = 60;

/// Two-letter country codes, upper case, at most 60.
pub fn hide_countries_ok(codes: &[String]) -> Result<(), String> {
    if codes.len() > HIDE_COUNTRIES_MAX {
        return Err(format!("countries to hide: at most {HIDE_COUNTRIES_MAX}"));
    }
    match codes
        .iter()
        .find(|c| c.len() != 2 || !c.chars().all(|x| x.is_ascii_uppercase()))
    {
        Some(bad) => Err(format!("country {bad:?}: a two-letter code")),
        None => Ok(()),
    }
}

pub fn pm_vol_min_ok(x: f64) -> Result<(), String> {
    if !x.is_finite() || !(0.0..=1000.0).contains(&x) {
        return Err("pre-market volume %: 0% to 1000%".into());
    }
    Ok(())
}

fn default_min_pillars() -> u8 {
    4
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertFilter {
    pub up_min_pct: f64,
    pub relvol_min: f64,
    pub price_min: f64,
    pub price_max: f64,
    pub float_max: f64,
    #[serde(default = "default_min_pillars")]
    pub min_pillars: u8,
    pub require_news: bool,
    pub require_floors: bool,
    pub former_momo_loose: bool,
    /// No longer used. The screen still sends it and old saved filters hold it, so it is taken
    /// and emptied.
    pub silent_kinds: Vec<String>,
}

impl Default for AlertFilter {
    fn default() -> Self {
        let p = pillars::FIVE_PILLARS;
        Self {
            up_min_pct: p.up_min_pct,
            relvol_min: p.relvol_min,
            price_min: p.price_min,
            price_max: p.price_max,
            float_max: p.float_max,
            min_pillars: default_min_pillars(),
            require_news: false,
            require_floors: true,
            former_momo_loose: false,
            silent_kinds: vec![],
        }
    }
}

pub fn alert_filter_ok(f: &AlertFilter) -> Result<(), String> {
    pillars::thresholds_ok(&Thresholds {
        up_min_pct: f.up_min_pct,
        relvol_min: f.relvol_min,
        price_min: f.price_min,
        price_max: f.price_max,
        float_max: f.float_max,
        hours: None,
    })?;
    if !(1..=5).contains(&f.min_pillars) {
        return Err("min pillars must be between 1 and 5".into());
    }
    if let Some(bad) = f
        .silent_kinds
        .iter()
        .find(|k| super::alerts::Kind::parse(k).is_none())
    {
        return Err(format!("silent kind {bad:?}: not one of ours"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Floors {
    pub min_dollar_volume: f64,
    pub spread_max_regular_pct: f64,
    pub spread_max_ext_pct: f64,
}

impl Default for Floors {
    fn default() -> Self {
        Self {
            min_dollar_volume: FLOOR_DOLLAR_VOL_DEFAULT,
            spread_max_regular_pct: FLOOR_SPREAD_REG_PCT_DEFAULT,
            spread_max_ext_pct: FLOOR_SPREAD_EXT_PCT_DEFAULT,
        }
    }
}

pub fn floors_ok(f: &Floors) -> Result<(), String> {
    let all = [
        f.min_dollar_volume,
        f.spread_max_regular_pct,
        f.spread_max_ext_pct,
    ];
    if all.iter().any(|x| !x.is_finite() || *x < 0.0) {
        return Err("every floor number: zero or more".into());
    }
    if f.min_dollar_volume > 1.0e12 {
        return Err("minimum dollar volume: too large".into());
    }
    if f.spread_max_regular_pct > 100.0 || f.spread_max_ext_pct > 100.0 {
        return Err("spread limit: 0% to 100%".into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Settings {
    pub on: bool,
    pub preset: Preset,
    pub relvol_days: usize,
    pub news_hours: u32,
    pub my_own: Thresholds,
    pub sound: bool,
    pub floors: Floors,
    pub pm_vol_min_pct: f64,
    pub alert_filter: AlertFilter,
    pub show_collapsed: bool,
    pub show_outside_price: bool,
    pub show_stale: bool,
    pub hide_countries: Vec<String>,
    pub daily: Daily,
}

pub const DAILY_LINE: &str = "daily_line";
pub const DAILY_LIST: &str = "daily_list";
pub const DAILY_TELEGRAM: &str = "daily_telegram";
pub const DAILY_KEEP: &str = "daily_keep";
pub const DAILY_LINES: [u8; 3] = [3, 4, 5];
pub const DAILY_KEEP_DEFAULT: u32 = 10;
/// Webull holds 20 watchlists; Bot 1's list takes one here.
pub const DAILY_KEEP_MAX: u32 = 19;

/// The daily list and its REACHED alert. The alert itself is switched by
/// its chip (alerts_off), like every other kind.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Daily {
    pub line: u8,
    pub list: bool,
    pub telegram: bool,
    pub keep_days: u32,
}

impl Default for Daily {
    fn default() -> Self {
        Self {
            line: 4,
            list: true,
            telegram: true,
            keep_days: DAILY_KEEP_DEFAULT,
        }
    }
}

pub fn daily_keep_ok(n: u32) -> Result<(), String> {
    if (1..=DAILY_KEEP_MAX).contains(&n) {
        Ok(())
    } else {
        Err(format!("days of lists kept: 1 to {DAILY_KEEP_MAX}"))
    }
}

pub fn daily_line_ok(n: u8) -> Result<(), String> {
    if DAILY_LINES.contains(&n) {
        Ok(())
    } else {
        Err("the line: 3, 4 or 5 pillars met".into())
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            on: false,
            preset: Preset::FivePillars,
            relvol_days: pillars::RELVOL_DAYS_DEFAULT,
            news_hours: NEWS_HOURS_DEFAULT,
            my_own: pillars::FIVE_PILLARS,
            sound: true,
            floors: Floors::default(),
            pm_vol_min_pct: pillars::PM_VOL_MIN_PCT_DEFAULT,
            alert_filter: AlertFilter::default(),
            show_collapsed: false,
            show_outside_price: false,
            show_stale: true,
            hide_countries: vec![],
            daily: Daily::default(),
        }
    }
}

pub fn news_hours_ok(n: u32) -> Result<(), String> {
    if (1..=NEWS_HOURS_MAX).contains(&n) {
        Ok(())
    } else {
        Err(format!("news within: 1 to {NEWS_HOURS_MAX} hours"))
    }
}

pub fn settings(get: &dyn Fn(&str) -> Option<String>) -> Settings {
    let d = Settings::default();
    let parse_num = |key: &str| get(key).and_then(|v| v.parse::<f64>().ok());
    let floors = Floors {
        min_dollar_volume: parse_num(FLOOR_DOLLAR_VOL)
            .filter(|x| x.is_finite() && *x >= 0.0 && *x <= 1.0e12)
            .unwrap_or(d.floors.min_dollar_volume),
        spread_max_regular_pct: parse_num(FLOOR_SPREAD_REG_PCT)
            .filter(|x| x.is_finite() && (0.0..=100.0).contains(x))
            .unwrap_or(d.floors.spread_max_regular_pct),
        spread_max_ext_pct: parse_num(FLOOR_SPREAD_EXT_PCT)
            .filter(|x| x.is_finite() && (0.0..=100.0).contains(x))
            .unwrap_or(d.floors.spread_max_ext_pct),
    };
    Settings {
        sound: get(SOUND_OFF).as_deref() != Some("true"),
        on: get(ON).as_deref() == Some("true"),
        preset: get(PRESET)
            .and_then(|p| Preset::parse(&p))
            .unwrap_or(d.preset),
        relvol_days: get(RELVOL_DAYS)
            .and_then(|v| v.parse().ok())
            .filter(|n| pillars::RELVOL_DAYS.contains(n))
            .unwrap_or(d.relvol_days),
        news_hours: get(NEWS_HOURS)
            .and_then(|v| v.parse().ok())
            .filter(|n| news_hours_ok(*n).is_ok())
            .unwrap_or(d.news_hours),
        my_own: get(MY_OWN)
            .and_then(|v| serde_json::from_str::<Thresholds>(&v).ok())
            .map(|mut t| {
                t.price_min = t.price_min.max(pillars::PRICE_FLOOR);
                t
            })
            .filter(|t| pillars::thresholds_ok(t).is_ok())
            .unwrap_or(d.my_own),
        floors,
        pm_vol_min_pct: parse_num(PM_VOL_MIN_PCT)
            .filter(|x| pm_vol_min_ok(*x).is_ok())
            .unwrap_or(d.pm_vol_min_pct),
        alert_filter: get(ALERT_FILTER)
            .and_then(|v| serde_json::from_str::<AlertFilter>(&v).ok())
            .filter(|f| alert_filter_ok(f).is_ok())
            .map(|f| AlertFilter {
                silent_kinds: vec![],
                ..f
            })
            .unwrap_or(d.alert_filter),
        show_collapsed: get(SHOW_COLLAPSED).as_deref() == Some("true"),
        show_outside_price: get(SHOW_OUTSIDE_PRICE).as_deref() == Some("true"),
        show_stale: get(SHOW_STALE).as_deref() != Some("false"),
        hide_countries: get(HIDE_COUNTRIES)
            .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
            .filter(|c| hide_countries_ok(c).is_ok())
            .unwrap_or_default(),
        daily: Daily {
            line: get(DAILY_LINE)
                .and_then(|v| v.parse().ok())
                .filter(|n| daily_line_ok(*n).is_ok())
                .unwrap_or(d.daily.line),
            list: get(DAILY_LIST).as_deref() != Some("false"),
            telegram: get(DAILY_TELEGRAM).as_deref() != Some("false"),
            keep_days: get(DAILY_KEEP)
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|n| *n >= 1)
                .map(|n| n.min(DAILY_KEEP_MAX))
                .unwrap_or(d.daily.keep_days),
        },
    }
}

/// A read that failed, and when it is asked again.
#[derive(Debug, Clone, Copy, Default)]
pub struct Retry {
    at: Option<DateTime<Utc>>,
    fails: u32,
}

impl Retry {
    fn waits(&self, now: DateTime<Utc>) -> bool {
        self.at.is_some_and(|t| now < t)
    }

    /// Done for the day only on an answer.
    fn note(&mut self, ok: bool, today: NaiveDate, now: DateTime<Utc>) -> Option<NaiveDate> {
        if ok {
            *self = Retry::default();
            return Some(today);
        }
        let wait = RETRY_FIRST * 2_i32.pow(self.fails.min(8));
        self.at = Some(now + wait.min(RETRY_MOST));
        self.fails += 1;
        None
    }
}

#[derive(Debug, Clone, Default)]
pub struct Sym {
    pub found_by: BTreeSet<&'static str>,
    pub rank: Option<u32>,
    pub print: Option<Print>,
    /// Who read the price in `print`: not always who read the rest of it.
    pub price_source: Option<&'static str>,
    /// The regular session's last price, and when it was read.
    pub day_close: Option<(f64, DateTime<Utc>)>,
    /// Who read the volume in `print`, and when, once a newer read brought only a price.
    pub volume_held: Option<(&'static str, DateTime<Utc>)>,
    /// The whole market's volume at each read.
    pub readings: Vec<(DateTime<Utc>, f64)>,
    pub prices: Vec<(DateTime<Utc>, f64)>,
    pub mem: super::alerts::Mem,
    pub day: Option<DayVolumes>,
    pub bars: Option<BarVolumes>,
    pub bars_saved_at: Option<DateTime<Utc>>,
    pub minute_bars: Option<MinuteBars>,
    pub minute_tried: Option<DateTime<Utc>>,
    pub history_tried: (Option<NaiveDate>, Option<NaiveDate>),
    pub history_retry: (Retry, Retry),
    pub audit_tried: Option<DateTime<Utc>>,
    pub float: Option<FloatRead>,
    pub float_tried: Option<NaiveDate>,
    pub float_retry: Retry,
    pub float_words: Option<String>,
    pub news: Option<News>,
    pub news_snap: Option<NewsSnapshot>,
    pub pm_volume_seen: Option<f64>,
    pub pm_high_seen: Option<f64>,
    pub pm_low_seen: Option<f64>,
    pub instrument: Option<InstrumentStatus>,
    pub instrument_tried: Option<NaiveDate>,
    pub instrument_words: Option<String>,
}

impl Sym {
    fn day_due(&self, today: NaiveDate, now: DateTime<Utc>) -> bool {
        self.history_tried.0 != Some(today) && !self.history_retry.0.waits(now)
    }

    fn bars_due(&self, today: NaiveDate, now: DateTime<Utc>) -> bool {
        self.history_tried.1 != Some(today) && !self.history_retry.1.waits(now)
    }

    /// Due and nothing read, not even one exchange's.
    fn unread_day(&self, today: NaiveDate, now: DateTime<Utc>) -> bool {
        self.day.is_none() && self.day_due(today, now)
    }

    fn unread_bars(&self, today: NaiveDate, now: DateTime<Utc>) -> bool {
        self.bars.is_none() && self.bars_due(today, now)
    }

    fn float_due(&self, today: NaiveDate, now: DateTime<Utc>) -> bool {
        self.float_tried != Some(today) && !self.float_retry.waits(now)
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct FeedWord {
    pub last_ok: Option<DateTime<Utc>>,
    pub last_tried: Option<DateTime<Utc>>,
    pub words: String,
    pub rows: usize,
}

#[derive(Debug, Clone, Default)]
pub struct State {
    pub day: Option<NaiveDate>,
    pub syms: BTreeMap<String, Sym>,
    pub feeds: BTreeMap<&'static str, FeedWord>,
    pub last_short: Option<DateTime<Utc>>,
    pub last_wide: Option<DateTime<Utc>>,
    pub read_at: Option<DateTime<Utc>>,
    pub last_hit: BTreeMap<String, DateTime<Utc>>,
    pub audit_hits: Vec<(String, DateTime<Utc>)>,
    pub audit_cycle: Option<(DateTime<Utc>, u32)>,
    pub minute_unoffered: bool,
    pub last_overnight: Option<DateTime<Utc>>,
    pub last_lists: Vec<LastSession>,
    pub own_last: Option<LastSession>,
    pub pending: BTreeMap<String, Pending>,
    /// New names not read yet, and since when.
    pub fresh: BTreeMap<String, DateTime<Utc>>,
    /// The names on the market lists now.
    pub listed: BTreeSet<String>,
    pub asked: BTreeMap<String, Asked>,
}

/// When a name was last in a request for prices that was answered.
#[derive(Clone, Debug, Default)]
pub struct Asked {
    pub at: Option<DateTime<Utc>>,
    pub refused: u8,
    /// Some source has had a price for it.
    pub known: bool,
}

fn note_answered(st: &mut State, names: &[String], got: &BTreeSet<String>, now: DateTime<Utc>) {
    for k in names {
        let a = st.asked.entry(k.clone()).or_default();
        a.at = Some(now);
        a.refused = 0;
        a.known |= got.contains(k);
    }
}

fn note_refused(st: &mut State, names: &[String], now: DateTime<Utc>) {
    for k in names {
        let a = st.asked.entry(k.clone()).or_default();
        a.refused += 1;
        if a.refused >= REFUSED_MAX {
            a.at = Some(now);
            a.refused = 0;
        }
    }
}

/// The next names to read, whatever the preset, the floors and the show settings say: first those
/// up 10% or on a market list and not read for a minute, then those that waited longest.
fn next_reads(
    st: &State,
    g: &Given,
    room: usize,
    skip: &[String],
    known_only: bool,
) -> Vec<String> {
    let skip: BTreeSet<&str> = skip.iter().map(String::as_str).collect();
    let names: BTreeSet<&String> = st
        .syms
        .keys()
        .chain(g.extra)
        .chain(st.pending.keys())
        .collect();
    let mut movers = vec![];
    let mut others = vec![];
    for k in names {
        let asked = st.asked.get(k);
        if skip.contains(k.as_str())
            || !schwab::market::symbol_ok(k)
            || (known_only && !asked.is_some_and(|a| a.known))
            || (g.excluded)(k).is_some()
        {
            continue;
        }
        let at = asked.and_then(|a| a.at);
        let up = || {
            let p = st.syms.get(k).and_then(|s| s.print.as_ref());
            p.and_then(|p| p.change_pct)
                .is_some_and(|c| c >= MOVER_UP_PCT)
        };
        if at.is_none_or(|t| g.now - t >= MOVER_AGAIN) && (st.listed.contains(k) || up()) {
            movers.push((at, k));
        } else {
            others.push((at, k));
        }
    }
    movers.sort();
    others.sort();
    let lead = movers.len().min(
        room.min(MOVERS_PER_READ)
            .max(room.saturating_sub(others.len())),
    );
    let rest = movers.split_off(lead);
    movers
        .into_iter()
        .chain(others)
        .chain(rest)
        .take(room)
        .map(|(_, k)| k.clone())
        .collect()
}

#[derive(Clone, Debug)]
pub struct Pending {
    pub feed: &'static str,
    pub rank: Option<u32>,
    pub added: DateTime<Utc>,
    pub last_asked: Option<DateTime<Utc>>,
    pub asks: u32,
}

impl Pending {
    fn place(&self) -> DateTime<Utc> {
        self.last_asked.unwrap_or(self.added)
    }

    fn due(&self, now: DateTime<Utc>) -> bool {
        self.last_asked.is_none_or(|t| now - t >= PENDING_ASK_EVERY)
    }
}

fn has_session_print(st: &State, sym: &str, now: DateTime<Utc>) -> bool {
    let start = calendar::scanner_day_start(now);
    st.syms
        .get(sym)
        .and_then(|s| s.print.as_ref())
        .and_then(|p| p.print_at)
        .is_some_and(|t| t >= start && t <= now + Duration::minutes(5))
}

fn promote_pending(st: &mut State, now: DateTime<Utc>) {
    let ready: Vec<String> = st
        .pending
        .keys()
        .filter(|k| has_session_print(st, k, now))
        .cloned()
        .collect();
    for k in ready {
        if let Some(p) = st.pending.remove(&k) {
            let s = st.syms.entry(k).or_default();
            s.found_by.insert(p.feed);
            s.rank = p.rank.or(s.rank);
        }
    }
}

fn add_pending(st: &mut State, found: &super::feed::Found, now: DateTime<Utc>) {
    if let Some(v) = st.pending.get_mut(&found.symbol) {
        v.feed = found.feed;
        v.rank = found.rank.or(v.rank);
        return;
    }
    if st.pending.len() >= PENDING_MAX {
        let worst = st
            .pending
            .iter()
            .min_by(|a, b| {
                b.1.asks
                    .cmp(&a.1.asks)
                    .then_with(|| a.1.place().cmp(&b.1.place()))
                    .then_with(|| a.0.cmp(b.0))
            })
            .map(|(k, _)| k.clone());
        if let Some(k) = worst {
            st.pending.remove(&k);
        }
    }
    st.pending.insert(
        found.symbol.clone(),
        Pending {
            feed: found.feed,
            rank: found.rank,
            added: now,
            last_asked: None,
            asks: 0,
        },
    );
}

fn audit_marks(day: NaiveDate, at: DateTime<Utc>) -> Vec<DateTime<Utc>> {
    let ct = calendar::close_time(day);
    let close = calendar::ny_time(day, ct.hour(), ct.minute());
    let mut v = vec![at + Duration::minutes(8), at + Duration::minutes(36)];
    if at < close {
        v.push(close + Duration::minutes(2));
    }
    v
}

fn audit_due(st: &State, now: DateTime<Utc>) -> Option<(String, (DateTime<Utc>, u32))> {
    let (start, used) = st
        .audit_cycle
        .filter(|(s, _)| now - *s < AUDIT_CYCLE)
        .unwrap_or((now, 0));
    if used >= AUDIT_PER_CYCLE {
        return None;
    }
    let day = st.day?;
    let mut best: Option<(DateTime<Utc>, &str)> = None;
    for (sym, at) in &st.audit_hits {
        let s = st.syms.get(sym);
        if s.and_then(|s| s.audit_tried)
            .is_some_and(|t| now - t < AUDIT_RETRY)
        {
            continue;
        }
        let read = s.and_then(|s| s.bars.as_ref()).map(|b| b.read_at);
        let due = audit_marks(day, *at)
            .into_iter()
            .filter(|m| *m <= now && read.is_none_or(|r| r < *m))
            .min();
        if let Some(m) = due
            && best.is_none_or(|(b, _)| m < b)
        {
            best = Some((m, sym));
        }
    }
    best.map(|(_, sym)| (sym.to_string(), (start, used + 1)))
}

pub type NewsAsked = (String, DateTime<Utc>);

pub struct Given<'a> {
    pub now: DateTime<Utc>,
    pub settings: &'a Settings,
    pub extra: &'a [String],
    pub excluded: &'a dyn Fn(&str) -> Option<String>,
    pub manual: &'a dyn Fn(&str) -> Option<(f64, NaiveDate)>,
    pub news_asked: &'a dyn Fn(&str) -> Option<NewsAsked>,
    pub former_momo: &'a dyn Fn(&str) -> Option<(String, f64)>,
    pub fade_history: &'a dyn Fn(&str) -> Option<view::FadeHistory>,
}

fn word(st: &mut State, name: &'static str, now: DateTime<Utc>, r: Result<usize, String>) {
    let w = st.feeds.entry(name).or_default();
    w.last_tried = Some(now);
    match r {
        Ok(n) => {
            w.last_ok = Some(now);
            w.rows = n;
            w.words = "answered".into();
        }
        Err(e) => w.words = e,
    }
}

fn take_print(st: &mut State, mut p: Print) {
    let today = calendar::scanner_day(p.read_at);
    let traded = calendar::scanner_day(p.print_at.unwrap_or(p.read_at));
    if traded < today && calendar::is_trading_day(today) {
        // No trade yet today: the count is still the last session's.
        p.volume = None;
    }
    let held = st
        .syms
        .get(&p.symbol)
        .and_then(|s| s.print.as_ref()?.whole_volume());
    if p.read_at >= calendar::ny_time(today, 20, 0) && p.whole_volume() < held {
        // The day is over: a smaller count is the coming session's.
        p.volume = None;
    }
    let s = st.syms.entry(p.symbol.clone()).or_default();
    if let Some(c) = p.regular_last {
        s.day_close = Some((c, p.read_at));
    }
    if p.read_at >= calendar::ny_time(today, 20, 0) {
        // Until 4 AM the day keeps the close it was measured from: a quote's moves on before that.
        let held = s.print.as_ref().and_then(|h| h.prev_close);
        if held.is_some() && held != p.prev_close {
            p.prev_close = held;
            p.change_pct = change_of(p.last, held).or(p.change_pct);
        }
    }
    let volume = p.whole_volume();
    if let Some(v) = volume {
        s.readings.push((p.read_at, v));
        let keep_from = p.read_at - READINGS_KEEP;
        s.readings.retain(|(t, _)| *t >= keep_from);
    }
    let older = s.print.as_ref().is_some_and(|h| older_trade(&p, h));
    if p.last.is_some() && !older {
        s.price_source = Some(p.source);
    }
    if let Some(last) = p.last {
        let at = p.print_at.unwrap_or(p.read_at);
        if s.prices.last().is_none_or(|(t, _)| at > *t) {
            s.prices.push((at, last));
            let keep_from = p.read_at - READINGS_KEEP;
            s.prices.retain(|(t, _)| *t >= keep_from);
        }
    }
    let at = p.print_at.unwrap_or(p.read_at);
    if pillars::is_premarket_ny(at) && calendar::scanner_day(at) == calendar::scanner_day(p.read_at)
    {
        if let Some(v) = volume {
            s.pm_volume_seen = Some(s.pm_volume_seen.map_or(v, |prev| prev.max(v)));
        }
        for hi in [p.high, p.last]
            .into_iter()
            .flatten()
            .filter(|x| x.is_finite() && *x > 0.0)
        {
            s.pm_high_seen = Some(s.pm_high_seen.map_or(hi, |prev| prev.max(hi)));
        }
        for lo in [p.low, p.last]
            .into_iter()
            .flatten()
            .filter(|x| x.is_finite() && *x > 0.0)
        {
            s.pm_low_seen = Some(s.pm_low_seen.map_or(lo, |prev| prev.min(lo)));
        }
    }
    s.print = Some(match s.print.take() {
        Some(h) if volume.is_none() && h.whole_volume().is_some() => {
            s.volume_held.get_or_insert((h.source, h.read_at));
            with_price_of(h, p)
        }
        Some(h) if older => {
            s.volume_held = None;
            p.last = h.last;
            p.print_at = h.print_at;
            p.change_pct = change_of(p.last, p.prev_close).or(h.change_pct);
            p
        }
        _ => {
            s.volume_held = None;
            p
        }
    });
}

fn change_of(last: Option<f64>, close: Option<f64>) -> Option<f64> {
    let close = close.filter(|c| *c > 0.0)?;
    Some((last? / close - 1.0) * 100.0)
}

/// Whether `p` has no price, or one of an older trade than `h`. A trade time ahead of the clock
/// says nothing.
fn older_trade(p: &Print, h: &Print) -> bool {
    let of_h = h
        .print_at
        .filter(|t| *t <= p.read_at + Duration::minutes(1));
    h.last.is_some() && (p.last.is_none() || p.print_at.zip(of_h).is_some_and(|(p, h)| p < h))
}

/// A market list's price for a stock already read: taken when the list is newer than the trade
/// held. The rest of the read stands.
fn take_list_price(s: &mut Sym, p: Print, listed_at: DateTime<Utc>) {
    let Some(h) = s.print.take() else {
        return;
    };
    if p.last.is_none() || p.last == h.last || h.print_at.is_some_and(|t| listed_at <= t) {
        s.print = Some(h);
        return;
    }
    if h.whole_volume().is_some() {
        s.volume_held.get_or_insert((h.source, h.read_at));
    }
    s.price_source = Some(p.source);
    if let Some(last) = p.last {
        s.prices.push((listed_at, last));
    }
    s.print = Some(with_price_of(
        h,
        Print {
            print_at: Some(listed_at),
            ..p
        },
    ));
}

/// The held read with the price of a newer one that knows less of the day.
fn with_price_of(mut h: Print, p: Print) -> Print {
    if !older_trade(&p, &h) {
        h.last = p.last;
        h.print_at = p.print_at;
    }
    if p.bid.is_some() || p.ask.is_some() {
        h.bid = p.bid;
        h.ask = p.ask;
    }
    h.high = p.high.into_iter().chain(h.high).reduce(f64::max);
    h.low = p.low.into_iter().chain(h.low).reduce(f64::min);
    h.prev_close = h.prev_close.or(p.prev_close);
    h.regular_last = p.regular_last;
    h.change_pct = change_of(h.last, h.prev_close).or(h.change_pct);
    h.source = p.source;
    h.read_at = p.read_at;
    h
}

fn take_overnight(st: &mut State, mut p: Print) {
    if let Some(h) = st.syms.get(&p.symbol).and_then(|s| s.print.clone()) {
        // The day is over: the night adds nothing to its high, low or volume.
        (p.high, p.low, p.volume) = (None, None, None);
        if h.whole_volume().is_none() {
            p = with_price_of(h, p);
        }
    }
    take_print(st, p);
}

/// The regular session's close that a price of the night is measured from: the quote's, read after
/// that close, or the last regular candle read after it.
pub fn close_of_the_day(s: &Sym, now: DateTime<Utc>) -> Option<f64> {
    let (open, end) = (0..=10)
        .map(|n| calendar::ny(now).0 - Duration::days(n))
        .filter(|d| calendar::is_trading_day(*d))
        .map(|d| {
            let t = calendar::close_time(d);
            let end = calendar::ny_time(d, t.hour(), t.minute());
            (calendar::ny_time(d, 9, 30), end)
        })
        .find(|(_, end)| *end <= now)?;
    if let Some((close, _)) = s.day_close.filter(|(_, read)| *read >= end) {
        return Some(close);
    }
    let bars = s
        .bars
        .as_ref()
        .filter(|b| b.tape == Tape::Whole && b.read_at >= end)?;
    let last = bars.candles.iter().filter(|c| c.at >= open && c.at < end);
    last.max_by_key(|c| c.at).map(|c| c.close)
}

pub fn session_has_prints(st: &State, now: DateTime<Utc>) -> bool {
    let start = calendar::scanner_day_start(now);
    st.syms.values().any(|s| {
        s.print
            .as_ref()
            .and_then(|p| p.print_at)
            .is_some_and(|t| t >= start && t <= now + Duration::minutes(5))
    })
}

pub fn session_snapshot(st: &State, now: DateTime<Utc>) -> Option<LastSession> {
    let start = calendar::scanner_day_start(now);
    let mut rows: Vec<(&String, &Sym, &Print, f64, DateTime<Utc>)> = st
        .syms
        .iter()
        .filter_map(|(k, s)| {
            let p = s.print.as_ref()?;
            let at = p.print_at.filter(|t| *t >= start)?;
            Some((k, s, p, p.change_pct?, at))
        })
        .filter(|r| r.3 > 0.0)
        .collect();
    rows.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| a.0.cmp(b.0)));
    rows.truncate(wide::LAST_SESSION_ROWS);
    let at = rows.iter().map(|r| r.4).max()?;
    Some(LastSession {
        at,
        source: "the scanner's own readings".into(),
        rows: rows
            .into_iter()
            .map(|(k, s, p, c, _)| LastRow {
                symbol: k.clone(),
                change_pct: Some(c),
                price: p.last,
                volume: p.volume,
                sources: s
                    .found_by
                    .iter()
                    .map(|f| f.to_string())
                    .chain(std::iter::once(p.source.to_string()))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            })
            .collect(),
    })
}

pub fn last_session_label(at: DateTime<Utc>) -> String {
    let (d, t) = calendar::ny(at);
    let h = t.hour() % 12;
    format!(
        "last session ({} {}:{:02} {})",
        d.format("%a"),
        if h == 0 { 12 } else { h },
        t.minute(),
        if t.hour() < 12 { "am" } else { "pm" }
    )
}

pub fn last_session_view(st: &State, now: DateTime<Utc>) -> Option<Value> {
    if session_has_prints(st, now) {
        return None;
    }
    let lists: Vec<&LastSession> = st.own_last.iter().chain(st.last_lists.iter()).collect();
    let at = lists.iter().map(|l| l.at).max()?;
    let mut rows: Vec<LastRow> = vec![];
    for l in &lists {
        for r in &l.rows {
            match rows.iter_mut().find(|x| x.symbol == r.symbol) {
                Some(x) => {
                    for s in &r.sources {
                        if !x.sources.contains(s) {
                            x.sources.push(s.clone());
                        }
                    }
                }
                None => rows.push(r.clone()),
            }
        }
    }
    rows.sort_by(|a, b| {
        b.change_pct
            .unwrap_or(f64::MIN)
            .total_cmp(&a.change_pct.unwrap_or(f64::MIN))
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
    Some(json!({
        "label": last_session_label(at),
        "at": at,
        "from": lists.iter().map(|l| l.source.clone()).collect::<Vec<_>>(),
        "rows": rows,
    }))
}

pub fn short_list(st: &State, excluded: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    short_list_for(st, &Settings::default(), None, excluded)
}

fn sym_is_collapsed(s: &Sym, today: NaiveDate) -> bool {
    let p = s.print.as_ref();
    let split_m = pillars::split_adjusted_metrics(
        p,
        s.day.as_ref(),
        s.float.as_ref(),
        s.news_snap.as_ref(),
        today,
    );
    let candles = if split_m.history_ok {
        s.day.as_ref().map_or(&[][..], |d| &d.candles)
    } else {
        &[][..]
    };
    pillars::collapsed_status(
        p.and_then(|p| p.last),
        p.and_then(|p| p.week52_high),
        candles,
        today,
    )
    .flagged
}

pub fn short_list_for(
    st: &State,
    settings: &Settings,
    today: Option<NaiveDate>,
    excluded: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let (mut out, losers) = short_list_parts(st, settings, today, excluded);
    out.extend(losers);
    out
}

/// Stocks up `MOVER_UP_PCT` or more past the short list's last place, floors and price range as
/// on the list. The alerts look at them too: a stock's rank says nothing about its pillars.
pub fn movers_past(
    st: &State,
    settings: &Settings,
    excluded: &dyn Fn(&str) -> Option<String>,
    listed: &[String],
) -> Vec<String> {
    let listed: std::collections::HashSet<&str> = listed.iter().map(String::as_str).collect();
    let th = settings.preset.thresholds(&settings.my_own);
    let mut out: Vec<(&String, f64)> = st
        .syms
        .iter()
        .filter(|(k, _)| !listed.contains(k.as_str()))
        .filter_map(|(k, s)| {
            let up = change_on(s, st.day).filter(|c| *c >= MOVER_UP_PCT)?;
            (!held_back(s, settings, &th, st.day) && excluded(k).is_none()).then_some((k, up))
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    out.into_iter().map(|r| r.0.clone()).collect()
}

fn change_on(s: &Sym, day: Option<NaiveDate>) -> Option<f64> {
    match day {
        Some(d) => {
            pillars::split_adjusted_metrics(
                s.print.as_ref(),
                s.day.as_ref(),
                s.float.as_ref(),
                s.news_snap.as_ref(),
                d,
            )
            .change_pct
        }
        None => s.print.as_ref().and_then(|p| p.change_pct),
    }
}

/// Under a floor, out of the price range or collapsed, by what the settings hide.
fn held_back(s: &Sym, settings: &Settings, th: &Thresholds, day: Option<NaiveDate>) -> bool {
    let p = s.print.as_ref();
    let outside_price = p
        .and_then(|p| p.last)
        .is_some_and(|px| px < th.price_min || px > th.price_max);
    let dv = view::dollar_volume(p.and_then(|p| p.last), p.and_then(Print::whole_volume));
    let sp = view::spread(p.and_then(|p| p.bid), p.and_then(|p| p.ask)).map(|x| x.1);
    let below_floor = dv.is_some_and(|v| v < settings.floors.min_dollar_volume)
        || sp.is_some_and(|pct| {
            pct > settings
                .floors
                .spread_max_regular_pct
                .max(settings.floors.spread_max_ext_pct)
        });
    below_floor
        || (!settings.show_outside_price && outside_price)
        || (!settings.show_collapsed && day.is_some_and(|d| sym_is_collapsed(s, d)))
}

/// The short list as its gainer slots and its loser slots.
fn short_list_parts(
    st: &State,
    settings: &Settings,
    today: Option<NaiveDate>,
    excluded: &dyn Fn(&str) -> Option<String>,
) -> (Vec<String>, Vec<String>) {
    let day = today.or(st.day);
    let th = settings.preset.thresholds(&settings.my_own);
    let mut gainers: Vec<(&String, Option<f64>, bool)> = vec![];
    let mut losers: Vec<(&String, Option<f64>)> = vec![];
    for (k, s) in &st.syms {
        if excluded(k).is_some() || (s.print.is_none() && s.found_by.is_empty()) {
            continue;
        }
        let chg = change_on(s, day);
        if chg.is_some_and(|c| c < 0.0) {
            losers.push((k, chg));
        } else {
            gainers.push((k, chg, held_back(s, settings, &th, day)));
        }
    }
    gainers.sort_by(|a, b| {
        a.2.cmp(&b.2).then_with(|| match (a.1, b.1) {
            (Some(x), Some(y)) => y.total_cmp(&x).then_with(|| a.0.cmp(b.0)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.0.cmp(b.0),
        })
    });
    losers.sort_by(|a, b| match (a.1, b.1) {
        (Some(x), Some(y)) => x.total_cmp(&y).then_with(|| a.0.cmp(b.0)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.0.cmp(b.0),
    });

    let gainer_limit = SHORT_LIST_MAX.saturating_sub(losers.len().min(LOSERS_SHORT_MAX));
    let mut out: Vec<String> = gainers
        .iter()
        .filter(|r| r.1.is_some() && !r.2)
        .map(|r| r.0.clone())
        .take(gainer_limit)
        .collect();
    for (k, _, _) in gainers.iter().filter(|r| r.1.is_none() && !r.2) {
        if out.len() >= gainer_limit {
            break;
        }
        out.push((*k).clone());
    }
    let mut queue: Vec<(&String, &Pending)> = st.pending.iter().collect();
    queue.sort_by(|a, b| a.1.place().cmp(&b.1.place()).then_with(|| a.0.cmp(b.0)));
    for (k, _) in queue {
        if out.len() >= gainer_limit {
            break;
        }
        if excluded(k).is_none() && !out.contains(k) {
            out.push(k.clone());
        }
    }
    for (k, _, _) in gainers.iter().filter(|r| r.2) {
        if out.len() >= gainer_limit {
            break;
        }
        out.push((*k).clone());
    }
    let room = SHORT_LIST_MAX.saturating_sub(out.len());
    let losers = losers
        .iter()
        .take(room)
        .map(|(k, _)| (*k).clone())
        .collect();
    (out, losers)
}

/// Fresh names lead the read; room for them comes off the gainers' tail.
fn read_list(fresh: Vec<String>, gainers: Vec<String>, losers: Vec<String>) -> Vec<String> {
    let mut ask = fresh;
    ask.truncate(SHORT_LIST_MAX);
    let losers: Vec<String> = losers.into_iter().filter(|k| !ask.contains(k)).collect();
    let keep_losers = losers.len().min(SHORT_LIST_MAX - ask.len());
    let gainer_room = SHORT_LIST_MAX - ask.len() - keep_losers;
    let gainers: Vec<String> = gainers
        .into_iter()
        .filter(|k| !ask.contains(k))
        .take(gainer_room)
        .collect();
    ask.extend(gainers);
    ask.extend(losers.into_iter().take(keep_losers));
    ask
}

/// One round of quick reads. The slow ones, history and floats, run beside it as enrichment.
pub fn tick(src: &Sources, st: &mut State, g: &Given) {
    if !g.settings.on {
        return;
    }
    let now = g.now;
    let today = calendar::scanner_day(now);
    if st.day != Some(today) {
        *st = State {
            day: Some(today),
            ..Default::default()
        };
    }
    if st.last_wide.is_none_or(|t| now - t >= DISCOVER_EVERY) {
        st.last_wide = Some(now);
        let wide_results: Vec<_> = if src.market_wide.len() > 1 {
            std::thread::scope(|scope| {
                let handles: Vec<_> = src
                    .market_wide
                    .iter()
                    .map(|f| {
                        scope.spawn(move || {
                            let r = f.discover(now);
                            (
                                f.name(),
                                f.needs_current_print(),
                                r,
                                f.side_lines(),
                                f.last_session(),
                            )
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("market_wide feed"))
                    .collect()
            })
        } else {
            src.market_wide
                .iter()
                .map(|f| {
                    let r = f.discover(now);
                    (
                        f.name(),
                        f.needs_current_print(),
                        r,
                        f.side_lines(),
                        f.last_session(),
                    )
                })
                .collect()
        };
        let mut sessions = Vec::new();
        let mut listed = BTreeSet::new();
        for (name, needs_print, r, side_lines, last_session) in wide_results {
            let n = r.as_ref().map(Vec::len).map_err(Clone::clone);
            for found in r.unwrap_or_default() {
                listed.insert(found.symbol.clone());
                if !st.syms.contains_key(&found.symbol) && !st.pending.contains_key(&found.symbol) {
                    st.fresh.insert(found.symbol.clone(), now);
                }
                if needs_print && !has_session_print(st, &found.symbol, now) {
                    add_pending(st, &found, now);
                    continue;
                }
                let s = st.syms.entry(found.symbol.clone()).or_default();
                s.found_by.insert(found.feed);
                s.rank = found.rank.or(s.rank);
                match found.print {
                    Some(p) if s.print.is_some() => take_list_price(s, p, found.at),
                    Some(p) => take_print(st, p),
                    None => {}
                }
            }
            word(st, name, now, n);
            for (side_name, sr) in side_lines {
                word(st, side_name, now, sr);
            }
            if let Some(sess) = last_session {
                sessions.push(sess);
            }
        }
        st.last_lists = sessions;
        if !listed.is_empty() {
            st.listed = listed;
        }
    }
    promote_pending(st, now);
    let (mut gainers, mut losers) = short_list_parts(st, g.settings, Some(today), g.excluded);
    gainers.retain(|k| st.pending.get(k).is_none_or(|p| p.due(now)));
    losers.retain(|k| st.pending.get(k).is_none_or(|p| p.due(now)));
    st.fresh.retain(|k, _| (g.excluded)(k).is_none());
    let mut fresh: Vec<(DateTime<Utc>, String)> =
        st.fresh.iter().map(|(k, t)| (*t, k.clone())).collect();
    fresh.sort();
    let fresh = fresh.into_iter().take(FRESH_PER_READ).map(|(_, k)| k);
    let fresh: Vec<String> = fresh.collect();
    let short: Vec<String> = gainers.iter().chain(&losers).cloned().collect();
    let ask = read_list(fresh, gainers, losers);
    if !ask.is_empty() && st.last_short.is_none_or(|t| now - t >= SHORT_EVERY) {
        st.last_short = Some(now);
        let also = filling(st, g, &ask);
        let r = src.prints.prints_and(&ask, &also, now);
        let n = r.as_ref().map(Vec::len).map_err(Clone::clone);
        // Refused, the names stay unread and are asked again.
        if let Ok(got) = r {
            let had = got.iter().map(|p| p.symbol.clone()).collect();
            for p in got {
                take_print(st, p);
            }
            note_answered(st, &ask, &had, now);
            note_answered(st, &also, &had, now);
            for k in &ask {
                st.fresh.remove(k);
                if let Some(p) = st.pending.get_mut(k) {
                    p.last_asked = Some(now);
                    p.asks += 1;
                }
            }
        }
        promote_pending(st, now);
        word(st, "short list", now, n);
    } else if let Some(sw) = src.sweep.as_ref() {
        run_sweep(sw.as_ref(), st, g, now);
    }
    if let Some(ov) = src.overnight.as_ref()
        && !short.is_empty()
        && wide::is_overnight(now)
        && st
            .last_overnight
            .is_none_or(|t| now - t >= wide::OVERNIGHT_EVERY)
    {
        st.last_overnight = Some(now);
        let r = ov.prints(&short, now);
        let n = r.as_ref().map(Vec::len).map_err(Clone::clone);
        for p in r.unwrap_or_default() {
            take_overnight(st, p);
        }
        word(st, ov.name(), now, n);
    }
    if src.instrument.is_none() {
        for s in st.syms.values_mut() {
            s.instrument = None;
            s.instrument_words = None;
        }
    }
    let since = super::sources::news_since(now, g.settings.news_hours);
    let news_syms: Vec<String> = st
        .syms
        .keys()
        .filter(|sym| (g.excluded)(sym).is_none())
        .cloned()
        .collect();
    src.news.news_ahead(&news_syms, now);
    for sym in &news_syms {
        let r = src.news.news(sym, since, now);
        let snap = src.news.news_snapshot(sym, now).ok();
        let s = st.syms.entry(sym.clone()).or_default();
        s.news = Some(match r {
            Ok(News::NotChecked { why }) => match (g.news_asked)(sym) {
                Some((source, asked_at)) => News::NoneFound {
                    screen_only: store::is_screen_only_source(&source),
                    source,
                    asked_at,
                },
                None => News::NotChecked { why },
            },
            Ok(n) => n,
            Err(e) => News::NotChecked { why: e },
        });
        if let Some(snap) = snap {
            s.news_snap = Some(snap);
        }
    }
    st.read_at = Some(now);
}

/// The names that fill a short read up to `READ_MAX`: half the room for the highest of the stocks
/// up 10% the short list left out, the rest for `next_reads`.
fn filling(st: &State, g: &Given, ask: &[String]) -> Vec<String> {
    let room = READ_MAX.saturating_sub(ask.len());
    let mut up: Vec<(f64, &String)> = st
        .syms
        .iter()
        .filter(|(k, _)| {
            schwab::market::symbol_ok(k)
                && !ask.contains(k)
                && st.asked.get(*k).is_some_and(|a| a.known)
                && (g.excluded)(k).is_none()
        })
        .filter_map(|(k, s)| Some((s.print.as_ref()?.change_pct?, k)))
        .filter(|(c, _)| *c >= MOVER_UP_PCT)
        .collect();
    up.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    let mut also: Vec<String> = up
        .into_iter()
        .take(room / 2)
        .map(|(_, k)| k.clone())
        .collect();
    let skip: Vec<String> = ask.iter().chain(&also).cloned().collect();
    also.extend(next_reads(st, g, room - also.len(), &skip, true));
    also
}

fn run_sweep(sw: &dyn super::feed::Feed, st: &mut State, g: &Given, now: DateTime<Utc>) {
    let names = next_reads(st, g, READ_MAX, &[], false);
    sw.set_universe(&names);
    let r = sw.discover(now);
    let n = r.as_ref().map(Vec::len).map_err(Clone::clone);
    match r {
        Ok(got) => {
            let had = got.iter().map(|f| f.symbol.clone()).collect();
            note_answered(st, &names, &had, now);
            for found in got {
                st.fresh.remove(&found.symbol);
                let waits = st.pending.contains_key(&found.symbol);
                let s = st.syms.entry(found.symbol.clone()).or_default();
                if !waits {
                    s.found_by.insert(found.feed);
                }
                if let Some(p) = found.print {
                    take_print(st, p);
                }
            }
            promote_pending(st, now);
        }
        Err(_) => note_refused(st, &names, now),
    }
    word(st, sw.name(), now, n);
}

#[derive(Debug, Clone)]
pub enum EnrichmentJob {
    DayVolumes(String),
    BarVolumes(String),
    AuditBars {
        sym: String,
        cycle: (DateTime<Utc>, u32),
    },
    MinuteBars(String),
}

#[derive(Debug, Default, Clone)]
pub struct EnrichmentBatch {
    pub history: Option<EnrichmentJob>,
    pub float: Option<String>,
    pub instrument: Option<String>,
    pub backlog: usize,
}

impl EnrichmentBatch {
    pub fn is_empty(&self) -> bool {
        self.history.is_none() && self.float.is_none() && self.instrument.is_none()
    }

    pub fn keys(&self) -> Vec<(String, &'static str)> {
        let mut out = Vec::new();
        if let Some(job) = &self.history {
            let key = match job {
                EnrichmentJob::DayVolumes(s) => (s.clone(), "day"),
                EnrichmentJob::BarVolumes(s) => (s.clone(), "bars"),
                EnrichmentJob::AuditBars { sym, .. } => (sym.clone(), "audit"),
                EnrichmentJob::MinuteBars(s) => (s.clone(), "minute"),
            };
            out.push(key);
        }
        if let Some(s) = &self.float {
            out.push((s.clone(), "float"));
        }
        if let Some(s) = &self.instrument {
            out.push((s.clone(), "instrument"));
        }
        out
    }
}

#[derive(Debug)]
pub enum EnrichmentPayload {
    Day(Result<DayVolumes, String>),
    Bars(Result<BarVolumes, String>),
    AuditBars {
        cycle: (DateTime<Utc>, u32),
        res: Result<BarVolumes, String>,
    },
    MinuteBars(Result<MinuteBars, String>),
    Float(Box<Result<FloatRead, String>>),
    Instrument(Result<InstrumentStatus, String>),
}

#[derive(Debug)]
pub struct EnrichmentPatch {
    pub day: NaiveDate,
    pub now: DateTime<Utc>,
    pub sym: String,
    pub feed_name: &'static str,
    pub payload: EnrichmentPayload,
}

impl EnrichmentPatch {
    /// The key its job had in `EnrichmentBatch::keys`.
    pub fn key(&self) -> (String, &'static str) {
        let what = match self.payload {
            EnrichmentPayload::Day(_) => "day",
            EnrichmentPayload::Bars(_) => "bars",
            EnrichmentPayload::AuditBars { .. } => "audit",
            EnrichmentPayload::MinuteBars(_) => "minute",
            EnrichmentPayload::Float(_) => "float",
            EnrichmentPayload::Instrument(_) => "instrument",
        };
        (self.sym.clone(), what)
    }
}

/// The name whose 1-minute candles are due and have waited longest.
fn due_minute_name(
    st: &State,
    short: &[String],
    now: DateTime<Utc>,
    inflight: &BTreeSet<(String, &'static str)>,
) -> Option<String> {
    if st.minute_unoffered {
        return None;
    }
    let tried = |s: &String| st.syms.get(s).and_then(|x| x.minute_tried);
    short
        .iter()
        .filter(|s| {
            !inflight.contains(&((*s).clone(), "minute"))
                && tried(s).is_none_or(|t| now - t >= MINUTE_BARS_EVERY)
        })
        .min_by_key(|s| tried(s))
        .cloned()
}

/// Candles asked for in the calm: those of the short list read from one exchange only, then those
/// of the stocks off it that are up enough, whatever keeps them off.
fn later_history(
    st: &State,
    g: &Given,
    short: &[String],
    inflight: &BTreeSet<(String, &'static str)>,
) -> Option<EnrichmentJob> {
    let today = calendar::scanner_day(g.now);
    let th = g.settings.preset.thresholds(&g.settings.my_own);
    let next = |sym: &String, s: &Sym| {
        let busy = |what| inflight.contains(&(sym.clone(), what));
        if s.day_due(today, g.now) && !busy("day") {
            Some(EnrichmentJob::DayVolumes(sym.clone()))
        } else if s.bars_due(today, g.now) && !busy("bars") {
            Some(EnrichmentJob::BarVolumes(sym.clone()))
        } else {
            None
        }
    };
    let on_list = short.iter().find_map(|sym| next(sym, st.syms.get(sym)?));
    on_list.or_else(|| {
        let off_list = |(sym, s): (&String, &Sym)| {
            let p = s.print.as_ref()?;
            let priced = p
                .last
                .is_some_and(|x| (th.price_min..=th.price_max).contains(&x));
            if !priced
                || p.change_pct.is_none_or(|c| c < th.up_min_pct)
                || pillars::print_stale(p.print_at, g.now)
                || (g.excluded)(sym).is_some()
            {
                return None;
            }
            next(sym, s).map(|job| (p.change_pct, job))
        };
        let most = st.syms.iter().filter_map(off_list);
        most.max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(_, job)| job)
    })
}

pub fn pick_enrichment_batch(
    st: &State,
    g: &Given,
    has_instrument: bool,
    inflight: &BTreeSet<(String, &'static str)>,
) -> EnrichmentBatch {
    let now = g.now;
    let today = calendar::scanner_day(now);
    if !g.settings.on || st.day != Some(today) {
        return EnrichmentBatch::default();
    }
    let (mut gainers, mut losers) = short_list_parts(st, g.settings, Some(today), g.excluded);
    gainers.retain(|k| st.pending.get(k).is_none_or(|p| p.due(now)));
    losers.retain(|k| st.pending.get(k).is_none_or(|p| p.due(now)));
    let short: Vec<String> = gainers.into_iter().chain(losers).collect();

    let mut backlog = 0usize;
    for sym in &short {
        let s = st.syms.get(sym);
        if s.is_none_or(|x| x.unread_day(today, now) || x.unread_bars(today, now)) {
            backlog += 1;
        }
        if s.is_some_and(|x| x.float_due(today, now)) {
            backlog += 1;
        }
    }

    let history = short
        .iter()
        .find_map(|sym| {
            let s = st.syms.get(sym);
            if inflight.contains(&(sym.clone(), "day")) {
                None
            } else if s.is_none_or(|x| x.unread_day(today, now)) {
                Some(EnrichmentJob::DayVolumes(sym.clone()))
            } else if s.is_some_and(|x| x.unread_bars(today, now))
                && !inflight.contains(&(sym.clone(), "bars"))
            {
                Some(EnrichmentJob::BarVolumes(sym.clone()))
            } else {
                None
            }
        })
        .or_else(|| {
            audit_due(st, now)
                .filter(|(sym, _)| !inflight.contains(&(sym.clone(), "audit")))
                .map(|(sym, cycle)| EnrichmentJob::AuditBars { sym, cycle })
        })
        .or_else(|| {
            let minute = due_minute_name(st, &short, now, inflight);
            let late = minute.as_ref().is_some_and(|s| {
                let tried = st.syms.get(s).and_then(|x| x.minute_tried);
                tried.is_none_or(|t| now - t >= MINUTE_BARS_LATE)
            });
            let rest = || later_history(st, g, &short, inflight);
            let minute = minute.map(EnrichmentJob::MinuteBars);
            // With a backlog the loop runs faster, and that is for the short list.
            if late || backlog > 0 {
                minute
            } else {
                rest().or(minute)
            }
        });

    let float = next_float_symbol(st, g.settings, today, now, &short, &|s| {
        inflight.contains(&(s.to_string(), "float")) || (g.excluded)(s).is_some()
    });

    let instrument = if has_instrument {
        short
            .iter()
            .find(|s| {
                !inflight.contains(&((*s).clone(), "instrument"))
                    && st
                        .syms
                        .get(*s)
                        .is_some_and(|x| x.instrument_tried != Some(today))
            })
            .cloned()
    } else {
        None
    };

    // What someone looks at and waits for goes first.
    let waited_for = |key: &'static str, due: fn(&Sym, NaiveDate, DateTime<Utc>) -> bool| {
        let due = |s: &&String| {
            st.syms.get(*s).is_some_and(|x| due(x, today, now))
                && !inflight.contains(&((*s).clone(), key))
        };
        g.extra.iter().find(due).cloned()
    };
    EnrichmentBatch {
        history: waited_for("day", Sym::day_due)
            .map(EnrichmentJob::DayVolumes)
            .or(history),
        float: waited_for("float", Sym::float_due).or(float),
        instrument,
        backlog,
    }
}

pub fn run_enrichment_batch(
    src: &Sources,
    batch: &EnrichmentBatch,
    today: NaiveDate,
    now: DateTime<Utc>,
) -> Vec<EnrichmentPatch> {
    std::thread::scope(|scope| {
        let hist_h = batch.history.as_ref().map(|job| {
            let job = job.clone();
            scope.spawn(move || match job {
                EnrichmentJob::DayVolumes(sym) => EnrichmentPatch {
                    day: today,
                    now,
                    feed_name: "day history",
                    payload: EnrichmentPayload::Day(src.history.day_volumes(&sym, now)),
                    sym,
                },
                EnrichmentJob::BarVolumes(sym) => EnrichmentPatch {
                    day: today,
                    now,
                    feed_name: "intraday history",
                    payload: EnrichmentPayload::Bars(src.history.bar_volumes(&sym, now)),
                    sym,
                },
                EnrichmentJob::AuditBars { sym, cycle } => EnrichmentPatch {
                    day: today,
                    now,
                    feed_name: "audit bars",
                    payload: EnrichmentPayload::AuditBars {
                        cycle,
                        res: src.history.bar_volumes(&sym, now),
                    },
                    sym,
                },
                EnrichmentJob::MinuteBars(sym) => EnrichmentPatch {
                    day: today,
                    now,
                    feed_name: "minute bars",
                    payload: EnrichmentPayload::MinuteBars(src.history.minute_bars(&sym, now)),
                    sym,
                },
            })
        });
        let float_h = batch.float.as_ref().map(|sym| {
            let sym = sym.clone();
            scope.spawn(move || EnrichmentPatch {
                day: today,
                now,
                feed_name: src.float.name(),
                payload: EnrichmentPayload::Float(Box::new(src.float.float(&sym, now))),
                sym,
            })
        });
        let inst_h = match (&src.instrument, &batch.instrument) {
            (Some(inst_feed), Some(sym)) => {
                let sym = sym.clone();
                let inst_feed = inst_feed.clone();
                Some(scope.spawn(move || EnrichmentPatch {
                    day: today,
                    now,
                    feed_name: inst_feed.name(),
                    payload: EnrichmentPayload::Instrument(inst_feed.instrument_status(&sym, now)),
                    sym,
                }))
            }
            _ => None,
        };
        let mut out = Vec::new();
        if let Some(h) = hist_h {
            out.push(h.join().expect("enrichment history"));
        }
        if let Some(h) = float_h {
            out.push(h.join().expect("enrichment float"));
        }
        if let Some(h) = inst_h {
            out.push(h.join().expect("enrichment instrument"));
        }
        out
    })
}

fn no_candles(b: &BarVolumes) -> bool {
    b.bars.is_empty() && b.candles.is_empty()
}

/// What to keep of an answer, and whether that is enough for the day. One exchange's candles never
/// take the place of the whole market's, and leave them to be asked for again.
fn kept<T>(
    held: Option<T>,
    read: Result<T, String>,
    tape: fn(&T) -> Tape,
    empty: fn(&T) -> bool,
) -> (Option<T>, bool) {
    let whole = |x: &T| tape(x) == Tape::Whole;
    match read {
        // An answer without candles takes nothing away.
        Ok(new) if empty(&new) && held.is_some() => (held, true),
        Ok(new) if whole(&new) => (Some(new), true),
        Ok(new) => match held.filter(whole) {
            Some(held) => (Some(held), true),
            None => (Some(new), false),
        },
        Err(_) => (held, false),
    }
}

pub fn apply_enrichment_patches(st: &mut State, patches: Vec<EnrichmentPatch>, today: NaiveDate) {
    if st.day != Some(today) {
        return;
    }
    for patch in patches {
        if patch.day != today {
            continue;
        }
        match patch.payload {
            EnrichmentPayload::Day(r) => {
                let n = r.as_ref().map(|d| d.days.len()).map_err(Clone::clone);
                let s = st.syms.entry(patch.sym).or_default();
                let done;
                (s.day, done) = kept(s.day.take(), r, |d| d.tape, |d| d.days.is_empty());
                s.history_tried.0 = s.history_retry.0.note(done, today, patch.now);
                word(st, patch.feed_name, patch.now, n);
            }
            EnrichmentPayload::Bars(r) => {
                let n = r.as_ref().map(|d| d.bars.len()).map_err(Clone::clone);
                let s = st.syms.entry(patch.sym).or_default();
                let done;
                (s.bars, done) = kept(s.bars.take(), r, |b| b.tape, no_candles);
                s.history_tried.1 = s.history_retry.1.note(done, today, patch.now);
                word(st, patch.feed_name, patch.now, n);
            }
            EnrichmentPayload::AuditBars { cycle, res } => {
                st.audit_cycle = Some(cycle);
                let n = res.as_ref().map(|d| d.bars.len()).map_err(Clone::clone);
                let s = st.syms.entry(patch.sym).or_default();
                s.audit_tried = Some(patch.now);
                // The audit is after the candles: the earlier days' volumes stay when only those
                // are missing.
                let res = res.map(|mut b| {
                    if b.bars.is_empty()
                        && let Some(had) = s.bars.as_ref().filter(|h| h.tape == b.tape)
                    {
                        b.bars.clone_from(&had.bars);
                    }
                    b
                });
                (s.bars, _) = kept(s.bars.take(), res, |b| b.tape, no_candles);
                word(st, patch.feed_name, patch.now, n);
            }
            EnrichmentPayload::MinuteBars(r) => match r {
                Err(ref e) if e == super::feed::NOT_OFFERED => {
                    st.minute_unoffered = true;
                }
                _ => {
                    let n = r.as_ref().map(|m| m.bars.len()).map_err(Clone::clone);
                    let s = st.syms.entry(patch.sym).or_default();
                    s.minute_tried = Some(patch.now);
                    s.minute_bars = r.ok().or(s.minute_bars.take());
                    word(st, patch.feed_name, patch.now, n);
                }
            },
            EnrichmentPayload::Float(r) => {
                let s = st.syms.entry(patch.sym).or_default();
                s.float_tried = s.float_retry.note(r.is_ok(), today, patch.now);
                match *r {
                    Ok(f) => {
                        s.float = Some(f);
                        s.float_words = None;
                    }
                    Err(e) => s.float_words = Some(e),
                }
                let n = r_count(s);
                word(st, patch.feed_name, patch.now, n);
            }
            EnrichmentPayload::Instrument(r) => {
                let n = r.as_ref().map(|_| 1usize).map_err(Clone::clone);
                let s = st.syms.entry(patch.sym).or_default();
                s.instrument_tried = Some(today);
                match r {
                    Ok(status) => {
                        s.instrument = Some(status);
                        s.instrument_words = None;
                    }
                    Err(e) => {
                        s.instrument = None;
                        s.instrument_words = Some(e);
                    }
                }
                word(st, patch.feed_name, patch.now, n);
            }
        }
    }
}

fn r_count(s: &Sym) -> Result<usize, String> {
    match &s.float_words {
        Some(w) => Err(w.clone()),
        None => Ok(1),
    }
}

fn next_float_symbol(
    st: &State,
    settings: &Settings,
    today: NaiveDate,
    now: DateTime<Utc>,
    short: &[String],
    skip: &dyn Fn(&str) -> bool,
) -> Option<String> {
    if let Some(sym) = short
        .iter()
        .filter(|s| !skip(s))
        .find(|s| st.syms.get(*s).is_some_and(|x| x.float_due(today, now)))
    {
        return Some(sym.clone());
    }
    let th = settings.preset.thresholds(&settings.my_own);
    let mut rest: Vec<(bool, Option<f64>, &String)> = Vec::new();
    for (k, s) in &st.syms {
        if !s.float_due(today, now) || skip(k) || (s.print.is_none() && s.found_by.is_empty()) {
            continue;
        }
        let p = s.print.as_ref();
        let m = pillars::split_adjusted_metrics(
            p,
            s.day.as_ref(),
            s.float.as_ref(),
            s.news_snap.as_ref(),
            today,
        );
        let outside_price = p
            .and_then(|p| p.last)
            .is_some_and(|px| px < th.price_min || px > th.price_max);
        let dead = pillars::print_stale(p.and_then(|p| p.print_at), now);
        let hidden = (!settings.show_collapsed && sym_is_collapsed(s, today))
            || (!settings.show_outside_price && outside_price)
            || (!settings.show_stale && dead);
        if hidden {
            continue;
        }
        rest.push((dead, m.change_pct, k));
    }
    rest.sort_by(|a, b| {
        a.0.cmp(&b.0).then_with(|| match (a.1, b.1) {
            (Some(x), Some(y)) => y.total_cmp(&x).then_with(|| a.2.cmp(b.2)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.2.cmp(b.2),
        })
    });
    rest.first().map(|(_, _, k)| (*k).clone())
}

fn merge(into: &mut Value, more: Value) {
    if let (Some(a), Value::Object(b)) = (into.as_object_mut(), more) {
        a.extend(b);
    }
}

fn float_shares(f: &FloatState) -> Option<f64> {
    match f {
        FloatState::Manual { shares, .. } | FloatState::Known { shares, .. } => Some(*shares),
        _ => None,
    }
}

pub fn pm_for_sym(s: &Sym, today: NaiveDate) -> (Option<f64>, Option<f64>, Option<f64>) {
    let bar_pm = s
        .bars
        .as_ref()
        .map(|b| pillars::pm_stats(&b.candles, today));
    let whole = s.bars.as_ref().is_some_and(|b| b.tape == Tape::Whole);
    let bar_volume = bar_pm.and_then(|x| x.volume).filter(|_| whole);
    let pm_vol = match (bar_volume, s.pm_volume_seen) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let pm_high = match (bar_pm.and_then(|x| x.high), s.pm_high_seen) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let pm_low = match (bar_pm.and_then(|x| x.low), s.pm_low_seen) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    (pm_vol, pm_high, pm_low)
}

pub fn row_json(sym: &str, s: &Sym, g: &Given, t: &Thresholds) -> Value {
    let now = g.now;
    let today = calendar::scanner_day(now);
    let p = s.print.as_ref();
    let volume = p.and_then(Print::whole_volume);
    let rv = relvol::of(s, now, g.settings.relvol_days, t.relvol_min);
    let last5 = pillars::volume_in_last(&s.readings, now, Duration::minutes(5), FIVE_SLACK)
        .or_else(|| {
            s.minute_bars
                .as_ref()
                .and_then(|mb| pillars::volume_in_last_minutes(&mb.whole(now), now, 5))
        });
    let normal5 = relvol::normal_day(s, today)
        .and_then(|n| pillars::normal_last_five(&n, now))
        .or_else(|| relvol::average(s, today, g.settings.relvol_days).map(|avg| avg / 78.0));
    let five = pillars::five_min_relvol(last5, normal5);
    let float = match (&s.float, &s.float_words) {
        (None, Some(w)) if (g.manual)(sym).is_none() => FloatState::Unknown { why: w.clone() },
        _ => float_state((g.manual)(sym), s.float.as_ref()),
    };
    let news = match s.news.clone() {
        Some(News::NotChecked { why }) => match (g.news_asked)(sym) {
            Some((source, asked_at)) => News::NoneFound {
                screen_only: store::is_screen_only_source(&source),
                source,
                asked_at,
            },
            None => News::NotChecked { why },
        },
        Some(n) => n,
        None => match (g.news_asked)(sym) {
            Some((source, asked_at)) => News::NoneFound {
                screen_only: store::is_screen_only_source(&source),
                source,
                asked_at,
            },
            None => News::NotChecked {
                why: "no stored headline since the last close; waiting for news check".into(),
            },
        },
    };
    let news_lane = view::news_lane(
        &news,
        s.news_snap.as_ref().and_then(|n| n.latest.as_ref()),
        now,
    );
    let listing = view::listing_badges(p, s.float.as_ref(), s.news_snap.as_ref());
    let split_m = pillars::split_adjusted_metrics(
        p,
        s.day.as_ref(),
        s.float.as_ref(),
        s.news_snap.as_ref(),
        today,
    );
    let v = pillars::Values {
        change_pct: split_m.change_pct,
        relvol: rv.scored,
        news: &news,
        price: p.and_then(|p| p.last),
        float: &float,
    };
    let score = pillars::score(&v, t, now);
    let outside_price = v
        .price
        .is_some_and(|px| px < t.price_min || px > t.price_max);
    let dv = view::dollar_volume(v.price, volume);
    let sp = view::spread(p.and_then(|p| p.bid), p.and_then(|p| p.ask));
    let fc = view::check_floors(dv, sp.map(|x| x.1), &g.settings.floors, now);
    let print_stale = pillars::print_stale(p.and_then(|p| p.print_at), now);
    let dead = print_stale || fc.below;
    let avg_20d = relvol::average(s, today, pillars::PM_AVG_DAYS);
    let atr_14 = split_m.atr_14;
    let today_move = split_m.today_move;
    let atr_multiple = split_m.atr_multiple;
    let valid_daily_candles = if split_m.history_ok {
        s.day.as_ref().map_or(&[][..], |d| &d.candles)
    } else {
        &[][..]
    };
    let runaway_gap =
        pillars::runaway_gap(valid_daily_candles, p, atr_14, avg_20d, rv.value, today);
    let (pm_volume, pm_high, pm_low) = pm_for_sym(s, today);
    let pm_vol_pct = pillars::pm_vol_pct(pm_volume, avg_20d);
    let pm_levels_valid =
        pm_volume.is_some() && pm_vol_pct.is_some_and(|pct| pct >= g.settings.pm_vol_min_pct);
    let momo = (g.former_momo)(sym);
    let former_momo_json = momo.as_ref().map(|(d, pct)| {
        json!({
            "day": d,
            "gain_pct": pct,
            "window_days": super::alerts::FORMER_MOMO_DAYS,
            "min_pct": super::alerts::FORMER_MOMO_PCT,
            "src": "table scanner_hits",
        })
    });
    let mut out = json!({
        "symbol": sym,
        "found_by": s.found_by,
        "feed_rank": s.rank,
        "change_pct": v.change_pct,
        "raw_change_pct": p.and_then(|p| p.change_pct),
        "price": v.price,
        "outside_price": outside_price,
        "bid": p.and_then(|p| p.bid),
        "ask": p.and_then(|p| p.ask),
        "prev_close": split_m.prev_close,
        "high": p.and_then(|p| p.high),
        "volume": p.and_then(|p| p.volume),
        "dollar_volume": dv,
        "spread_usd": sp.map(|x| x.0),
        "spread_pct": sp.map(|x| x.1),
        "below_floor": fc.below,
        "floor_reasons": fc.reasons,
        "floor_reason": fc.reason,
        "is_former_momo": momo.is_some(),
        "former_momo": former_momo_json,
        "avg_vol_20d": avg_20d,
        "atr_14": atr_14,
        "today_move": today_move,
        "atr_multiple": atr_multiple,
        "runaway_gap": runaway_gap,
        "pm_volume": pm_volume,
        "pm_vol_pct": pm_vol_pct,
        "pm_high": pm_high,
        "pm_low": pm_low,
        "pm_levels_valid": pm_levels_valid,
        "pm_valid_min_pct": g.settings.pm_vol_min_pct,
        "print_at": p.and_then(|p| p.print_at),
        "print_stale": print_stale,
        "dead": dead,
        "read_at": p.map(|p| p.read_at),
        "relvol": rv.value,
        "relvol_basis": rv.basis,
        "relvol_day": rv.day,
        "relvol_avg": rv.avg,
        "relvol_days": g.settings.relvol_days,
        "relvol_by_time": rv.by_time,
    });
    out["price_source"] = json!(s.price_source);
    let micro_float = pillars::micro_float(&float);
    let float_rotation = pillars::float_rotation_view(volume, &float);
    let float_disagree = pillars::float_disagreement((g.manual)(sym), s.float.as_ref());
    merge(
        &mut out,
        json!({
            "relvol_read": rv,
            "five_min_volume": last5,
            "five_min_relvol": five,
            "five_min_pct": five.map(|x| x * 100.0),
            "low_volume": view::low_volume(volume),
            "open": p.and_then(|p| p.open),
            "day_low": p.and_then(|p| p.low),
            "week52_high": p.and_then(|p| p.week52_high),
            "week52_low": p.and_then(|p| p.week52_low),
            "gap_pct": split_m.gap_pct,
            "reverse_split": split_m.reverse_split,
            "tick": view::tick_of(&s.prices),
            "heat": {
                "change": view::heat_change(v.change_pct),
                "volume": view::heat_volume(volume),
                "float": view::heat_float(float_shares(&float)),
            },
            "float": float,
            "short_interest": s.float.as_ref().and_then(|f| f.short_interest),
            "rotation": pillars::rotation(volume, &float),
            "float_rotation": float_rotation,
            "micro_float": micro_float,
            "is_micro_float": micro_float.is_some(),
            "float_disagree": float_disagree,
            "news": news,
            "news_lane": news_lane,
            "news_fresh": match &news {
                News::Found { at, .. } => Some(super::panel::freshness(*at, now)),
                _ => None,
            },
            "profile": s.float.as_ref().and_then(|f| f.profile.clone()),
            "industry": s.float.as_ref().and_then(|f| f.profile.as_ref()?.sector.clone()),
            "listing": listing,
            "country_read": s.float_tried == Some(today)
                || s.float.as_ref().is_some_and(|f| f.profile.is_some()),
        }),
    );
    out["catalyst"] = view::catalyst(
        &out["news"],
        s.news_snap.as_ref().and_then(|n| n.latest.as_ref()),
    );
    let minute_bars = s.minute_bars.as_ref().map_or(vec![], |m| m.whole(g.now));
    let five_min_bars = s.bars.as_ref().map_or(vec![], |b| b.whole(g.now));
    let down_move = view::down_move_signal(&out, &minute_bars, &five_min_bars, g.now);
    let setup = view::setup_signals(&minute_bars, v.price, pm_high, pm_levels_valid, g.now);
    let body_expansion = pillars::body_expansion(&minute_bars, &five_min_bars, v.price, g.now);
    let collapsed = pillars::collapsed_status(
        v.price,
        p.and_then(|p| p.week52_high),
        valid_daily_candles,
        today,
    );
    let caution = view::caution_marks(
        &listing,
        s.float.as_ref(),
        (g.fade_history)(sym).as_ref(),
        s.instrument.as_ref(),
    );
    merge(
        &mut out,
        json!({
            "collapsed": collapsed,
            "down_move": down_move,
            "setup": setup,
            "body_expansion": body_expansion,
            "caution": caution,
            "score": score,
            "missing": score.missing.iter().map(|m| m.words()).collect::<Vec<_>>(),
            "src_line": format!(
                "prints: {}; day volume: {}; float: {}; the scanner's table, last read {}",
                p.map_or("none", |p| p.source),
                s.day.as_ref().map_or("none", |d| d.source),
                s.float.as_ref().map_or("none", |f| f.source),
                p.map_or_else(|| "never".to_string(), |p| p.read_at.to_rfc3339()),
            ),
            "src": {
                "prints": p.map(|p| p.source),
                "day_history": s.day.as_ref().map(|d| d.source),
                "intraday_history": s.bars.as_ref().map(|b| b.source),
                "float": s.float.as_ref().map(|f| f.source),
                "profile": s.float.as_ref().and_then(|f| f.profile.as_ref()).map(|_| "SEC submissions"),
            },
        }),
    );
    out["setup_pct"] = view::setup_pct(&out, t.relvol_min);
    out
}

pub fn row_is_dead(r: &Value) -> bool {
    r["dead"] == true || r["print_stale"] == true
}

pub fn sort_reversal_rows(rows: &mut [Value]) {
    rows.sort_by(|a, b| {
        let ca = a["change_pct"].as_f64().unwrap_or(0.0);
        let cb = b["change_pct"].as_f64().unwrap_or(0.0);
        row_is_dead(a)
            .cmp(&row_is_dead(b))
            .then_with(|| ca.total_cmp(&cb))
            .then_with(|| {
                let ra = a["relvol"].as_f64().unwrap_or(-1.0);
                let rb = b["relvol"].as_f64().unwrap_or(-1.0);
                rb.total_cmp(&ra)
            })
            .then_with(|| {
                a["symbol"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["symbol"].as_str().unwrap_or(""))
            })
    });
    for (idx, lr) in rows.iter_mut().enumerate() {
        lr["lane_rank"] = json!(idx + 1);
    }
}

pub fn table(st: &State, g: &Given, cap_hit: bool) -> Value {
    let t = g.settings.preset.thresholds(&g.settings.my_own);
    let mut rows = vec![];
    let mut reversal_rows = vec![];
    let mut excluded = vec![];
    for (k, s) in &st.syms {
        if let Some(line) = (g.excluded)(k) {
            excluded.push(json!({"symbol": k, "line": line}));
            continue;
        }
        let r = row_json(k, s, g, &t);
        if r["down_move"].is_object() {
            let mut lr = r.clone();
            lr["note"] = json!(view::reversal_lane_note(&lr));
            reversal_rows.push(lr);
        }
        rows.push(r);
    }
    rows.sort_by(|a, b| {
        row_is_dead(a)
            .cmp(&row_is_dead(b))
            .then_with(
                || match (a["change_pct"].as_f64(), b["change_pct"].as_f64()) {
                    (Some(x), Some(y)) => y.total_cmp(&x),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                },
            )
            .then_with(|| {
                a["symbol"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["symbol"].as_str().unwrap_or(""))
            })
    });
    for (idx, r) in rows.iter_mut().enumerate() {
        r["rank"] = json!(idx + 1);
    }
    sort_reversal_rows(&mut reversal_rows);
    let themes = view::assign_themes(&mut rows);
    let groups: Vec<pillars::Group> = rows
        .iter()
        .map(|r| match r["score"]["group"].as_str() {
            Some("meets_all") if r["score"]["counts"] != false => pillars::Group::MeetsAll,
            Some("one_short") => pillars::Group::OneShort,
            _ => pillars::Group::TwoOrMore,
        })
        .collect();
    let nothing = pillars::nothing_meets(&groups);
    let one_short = groups
        .iter()
        .filter(|g| **g == pillars::Group::OneShort)
        .count();
    let empty_words = (nothing.is_some() && !rows.is_empty())
        .then(|| format!("No stock meets all 5. {one_short} one short."));
    let mut v = json!({
        "on": g.settings.on,
        "preset": g.settings.preset,
        "thresholds": t,
        "hours": view::hours_badge(t.hours, g.now),
        "relvol_days": g.settings.relvol_days,
        "news_hours": g.settings.news_hours,
        "read_at": st.read_at,
        "themes": themes,
        "reversal_lane": {
            "view_only": true,
            "count": reversal_rows.len(),
        },
        "nothing_meets": nothing,
        "one_short_count": one_short,
        "empty_words": empty_words,
        "excluded_by_checklist": excluded,
        "short_list": {"cap": SHORT_LIST_MAX, "cap_hit": cap_hit},
        "feeds": st.feeds,
        "last_session": last_session_view(st, g.now),
        "floors": "the screener's floors (price over $5, average volume over 500,000) are not applied",
        "floor_settings": view::floor_settings_json(&g.settings.floors, g.now),
        "pm_vol_min_pct": g.settings.pm_vol_min_pct,
        "alert_filter": g.settings.alert_filter,
        "news_lane": "all",
        "news_lanes": view::NEWS_LANES,
        "news_lane_counts": view::news_lane_counts(&rows),
        "schwab_budget": {
            "per_minute": schwab::market::SCANNER_PER_MINUTE,
            "gives_way_with_room_left": schwab::market::SCANNER_MARGIN,
            "per_request": schwab::market::QUOTES_MAX,
            "short_list_every_secs": SHORT_EVERY.num_seconds(),
        },
    });
    // Moved in: json! would copy every row.
    v["rows"] = Value::Array(rows);
    v["reversal_lane"]["rows"] = Value::Array(reversal_rows);
    v
}

pub const SORTS: [&str; 19] = [
    "rank",
    "met",
    "setup_pct",
    "news_new",
    "news_old",
    "change",
    "relvol",
    "dollar_vol",
    "spread",
    "pm_vol",
    "five_min",
    "price",
    "float",
    "rotation",
    "volume",
    "gap",
    "atr_mult",
    "theme",
    "body_ratio",
];

pub fn sort_for(asked: &str, _preset: Preset) -> &str {
    match asked {
        "auto" => "met",
        other => other,
    }
}

pub fn sort_rows(rows: &mut [Value], by: &str) -> Result<(), String> {
    let key = |r: &Value| -> Option<f64> {
        match by {
            "change" => r["change_pct"].as_f64(),
            "relvol" => r["relvol"].as_f64(),
            "dollar_vol" => r["dollar_volume"].as_f64(),
            "spread" => r["spread_pct"].as_f64().map(|s| -s),
            "pm_vol" => r["pm_vol_pct"].as_f64(),
            "five_min" => r["five_min_relvol"].as_f64(),
            "price" => r["price"].as_f64().map(|p| -p),
            "float" => r["float"]["shares"].as_f64().map(|p| -p),
            "rotation" => r["rotation"]["times"].as_f64(),
            "volume" => r["volume"].as_f64(),
            "gap" => r["gap_pct"].as_f64(),
            "atr_mult" => r["atr_multiple"].as_f64(),
            "body_ratio" => r["body_expansion"]["best_ratio"].as_f64(),
            "setup_pct" => r["setup_pct"]["pct"].as_f64(),
            _ => None,
        }
    };
    let pct = |r: &Value| r["change_pct"].as_f64();
    let by_pct = |a: &Value, b: &Value| match (pct(a), pct(b)) {
        (Some(x), Some(y)) => y.total_cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    };
    let news_at = |r: &Value| -> Option<DateTime<Utc>> {
        (r["news"]["state"].as_str() == Some("found"))
            .then(|| r["news"]["at"].as_str())
            .flatten()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc))
    };
    match by {
        "rank" => rows.sort_by_key(row_is_dead),
        "met" => rows.sort_by(|a, b| {
            let m = |r: &Value| r["score"]["met"].as_u64().unwrap_or(0);
            row_is_dead(a)
                .cmp(&row_is_dead(b))
                .then_with(|| m(b).cmp(&m(a)))
                .then_with(|| by_pct(a, b))
        }),
        "news_new" | "news_old" => rows.sort_by(|a, b| {
            row_is_dead(a)
                .cmp(&row_is_dead(b))
                .then_with(|| match (news_at(a), news_at(b)) {
                    (Some(x), Some(y)) if by == "news_new" => y.cmp(&x).then_with(|| by_pct(a, b)),
                    (Some(x), Some(y)) => x.cmp(&y).then_with(|| by_pct(a, b)),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => by_pct(a, b),
                })
        }),
        "change" | "relvol" | "dollar_vol" | "spread" | "pm_vol" | "five_min" | "price"
        | "float" | "rotation" | "volume" | "gap" | "atr_mult" | "body_ratio" | "setup_pct" => {
            rows.sort_by(|a, b| {
                row_is_dead(a)
                    .cmp(&row_is_dead(b))
                    .then_with(|| match (key(a), key(b)) {
                        (Some(x), Some(y)) => y.total_cmp(&x),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => std::cmp::Ordering::Equal,
                    })
            });
        }
        "theme" => {
            let tier = |r: &Value| -> u8 {
                if r["theme"]["state"].as_str() == Some("known") {
                    if r["theme"]["size"].as_u64().unwrap_or(0) >= 2 {
                        0
                    } else {
                        1
                    }
                } else {
                    2
                }
            };
            rows.sort_by(|a, b| {
                row_is_dead(a)
                    .cmp(&row_is_dead(b))
                    .then_with(|| tier(a).cmp(&tier(b)))
                    .then_with(|| {
                        b["theme"]["group_score"]
                            .as_f64()
                            .unwrap_or(-1e9)
                            .total_cmp(&a["theme"]["group_score"].as_f64().unwrap_or(-1e9))
                    })
                    .then_with(|| {
                        a["theme"]["label"]
                            .as_str()
                            .unwrap_or("")
                            .cmp(b["theme"]["label"].as_str().unwrap_or(""))
                    })
                    .then_with(|| {
                        a["theme"]["rank"]
                            .as_u64()
                            .unwrap_or(u64::MAX)
                            .cmp(&b["theme"]["rank"].as_u64().unwrap_or(u64::MAX))
                    })
                    .then_with(|| {
                        b["change_pct"]
                            .as_f64()
                            .unwrap_or(-1e9)
                            .total_cmp(&a["change_pct"].as_f64().unwrap_or(-1e9))
                    })
                    .then_with(|| {
                        a["symbol"]
                            .as_str()
                            .unwrap_or("")
                            .cmp(b["symbol"].as_str().unwrap_or(""))
                    })
            });
        }
        other => return Err(format!("sort {other:?}: {}", SORTS.join(", "))),
    }
    Ok(())
}

pub const HISTORY_CACHE_TTL: Duration = Duration::minutes(5);

#[derive(Debug, Clone)]
pub struct HistoryCache {
    pub day: NaiveDate,
    pub loaded_at: DateTime<Utc>,
    pub dirty: bool,
    pub former_momo: BTreeMap<String, (String, f64)>,
    pub fade_map: BTreeMap<String, view::FadeHistory>,
}

impl HistoryCache {
    pub fn needs_refresh(&self, today: NaiveDate, now: DateTime<Utc>) -> bool {
        self.dirty
            || self.day != today
            || now < self.loaded_at
            || now - self.loaded_at >= HISTORY_CACHE_TTL
    }
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct ScannerHealth {
    pub ticks: u64,
    pub last_tick_at: Option<DateTime<Utc>>,
    pub last_tick_ms: u64,
    pub max_tick_ms: u64,
    pub last_phase_ms: BTreeMap<String, u64>,
    pub enrichment_runs: u64,
    pub last_enrichment_ms: u64,
    pub enrichment_backlog: usize,
    pub ws_ticks_ingested: u64,
    pub ws_last_tick_at: Option<DateTime<Utc>>,
}

#[derive(Default)]
pub struct Shared {
    pub state: Mutex<State>,
    pub table: Mutex<Option<Arc<Value>>>,
    pub news_asked: Mutex<BTreeMap<String, (String, DateTime<Utc>)>>,
    pub manual_news_asked: Mutex<BTreeMap<String, DateTime<Utc>>>,
    pub history_cache: Mutex<Option<HistoryCache>>,
    pub history_loads: std::sync::atomic::AtomicUsize,
    pub running: std::sync::atomic::AtomicBool,
    pub enabled: std::sync::atomic::AtomicBool,
    pub alpaca: Arc<wide::Ledger>,
    pub webull: Arc<wide::Ledger>,
    pub own_last: Mutex<Option<LastSession>>,
    pub own_last_saved: Mutex<Option<DateTime<Utc>>>,
    pub own_last_loaded: std::sync::atomic::AtomicBool,
    pub daily: Mutex<super::daily::Mem>,
    pub copy_ledger: Arc<wide::Ledger>,
    pub hod: Mutex<super::hod::HodState>,
    pub guards: Mutex<super::guards::Guards>,
    pub health: Mutex<ScannerHealth>,
    pub enrichment_inbox: Mutex<Vec<EnrichmentPatch>>,
    /// Persisted float & short-interest cache hydrated from SQLite so restarts don't blank floats.
    pub float_cache: Mutex<Option<BTreeMap<String, store::CachedFloat>>>,
    pub enrichment_inflight: Mutex<BTreeSet<(String, &'static str)>>,
    pub stream_warmed_at: Mutex<Option<DateTime<Utc>>>,
    /// When each stock was last in the main list as the trader's settings show it.
    pub shown: Mutex<BTreeMap<String, DateTime<Utc>>>,
    /// The exit cues' last look at each stock held.
    pub exit_looks: Mutex<BTreeMap<String, ExitLook>>,
}

#[derive(Debug, Default, Clone)]
pub struct ExitLook {
    pub tried: Option<DateTime<Utc>>,
    /// The last look that had candles to go by.
    pub looked: Option<DateTime<Utc>>,
    /// The start of the last finished candle judged.
    pub candle: Option<DateTime<Utc>>,
    /// Since when no candles came, and why.
    pub failing: Option<(DateTime<Utc>, String)>,
}

pub const LAST_SESSION: &str = "last_session";
pub const LAST_SESSION_SAVE_EVERY: Duration = Duration::minutes(5);

pub type Handle = Arc<Shared>;

pub fn cap_hit(st: &State) -> bool {
    st.syms.values().filter(|s| s.print.is_some()).count() > SHORT_LIST_MAX
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::feed::{Feed, Found};
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[derive(Default)]
    struct Counting {
        calls: AtomicUsize,
        universe: Mutex<Vec<String>>,
    }

    fn pr(sym: &str, chg: f64, vol: f64, now: DateTime<Utc>) -> Print {
        Print {
            symbol: sym.into(),
            last: Some(6.42),
            bid: Some(6.40),
            ask: Some(6.44),
            prev_close: Some(4.64),
            change_pct: Some(chg),
            volume: Some(vol),
            high: Some(6.5),
            low: None,
            open: None,
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: Some(now),
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            source: "stand-in",
            tape: Tape::Whole,
            read_at: now,
        }
    }

    impl Feed for Counting {
        fn name(&self) -> &'static str {
            "stand-in"
        }
        fn set_universe(&self, s: &[String]) {
            *self.universe.lock().unwrap() = s.to_vec();
        }
        fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
            self.calls.fetch_add(1, SeqCst);
            Ok(["ABCD", "WXYZ", "XCLD"]
                .iter()
                .enumerate()
                .map(|(i, s)| Found {
                    symbol: s.to_string(),
                    feed: "stand-in",
                    rank: Some(i as u32 + 1),
                    at: now,
                    print: None,
                })
                .collect())
        }
        fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
            self.calls.fetch_add(1, SeqCst);
            Ok(symbols
                .iter()
                .map(|s| match s.as_str() {
                    "ABCD" => pr(s, 38.4, 4.21e6, now),
                    "WXYZ" => pr(s, 21.7, 1.87e6, now),
                    _ => pr(s, 5.0, 1e5, now),
                })
                .collect())
        }
        fn day_volumes(&self, _s: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
            self.calls.fetch_add(1, SeqCst);
            let start = calendar::scanner_day(now) - Duration::days(80);
            Ok(DayVolumes {
                days: (0..70)
                    .map(|i| (start + Duration::days(i), 334_000.0))
                    .collect(),
                candles: vec![],
                split_adjusted: None,
                source: "stand-in",
                tape: Tape::Whole,
                read_at: now,
            })
        }
        fn bar_volumes(&self, _s: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
            self.calls.fetch_add(1, SeqCst);
            Ok(BarVolumes {
                bars: vec![],
                candles: vec![],
                minutes: 5,
                source: "stand-in",
                tape: Tape::Whole,
                read_at: now,
            })
        }
        fn float(&self, _s: &str, _now: DateTime<Utc>) -> Result<FloatRead, String> {
            self.calls.fetch_add(1, SeqCst);
            Err("no SEC contact set".into())
        }
        fn news(&self, s: &str, _since: DateTime<Utc>, now: DateTime<Utc>) -> Result<News, String> {
            self.calls.fetch_add(1, SeqCst);
            Ok(if s == "ABCD" {
                News::Found {
                    headline: "Sample headline".into(),
                    source: "SEC".into(),
                    at: now,
                    id: "SEC|Sample headline".into(),
                    screen_only: false,
                }
            } else {
                News::NotChecked { why: "w".into() }
            })
        }
    }

    fn sources(f: &Arc<Counting>) -> Sources {
        Sources {
            market_wide: vec![f.clone()],
            sweep: Some(f.clone()),
            prints: f.clone(),
            history: f.clone(),
            float: f.clone(),
            news: f.clone(),
            instrument: None,
            overnight: None,
        }
    }

    /// A round as it runs live and one turn of the reads beside it, filed at once.
    fn round(src: &Sources, st: &mut State, g: &Given) {
        tick(src, st, g);
        let today = calendar::scanner_day(g.now);
        let batch = pick_enrichment_batch(st, g, src.instrument.is_some(), &BTreeSet::new());
        let patches = run_enrichment_batch(src, &batch, today, g.now);
        apply_enrichment_patches(st, patches, today);
    }

    fn at(h: u32, m: u32, s: i64) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), h, m)
            + Duration::seconds(s)
    }

    #[test]
    fn the_default_is_off_and_off_asks_nothing() {
        let s = settings(&|_| None);
        assert!(!s.on);
        let s2 = settings(&|k| (k == ON).then(|| "yes".into()));
        assert!(!s2.on, "only the word true turns it on");
        let f = Arc::new(Counting::default());
        let mut st = State::default();
        for i in 0..20 {
            round(
                &sources(&f),
                &mut st,
                &Given {
                    now: at(7, 0, i * 5),
                    settings: &s,
                    extra: &["AAAA".into()],
                    excluded: &|_| None,
                    manual: &|_| None,
                    news_asked: &|_| None,
                    former_momo: &|_| None,
                    fade_history: &|_| None,
                },
            );
        }
        assert_eq!(f.calls.load(SeqCst), 0);
        assert!(st.read_at.is_none());
    }

    #[test]
    fn a_saved_filter_s_old_silent_kinds_are_dropped_on_read() {
        let af = AlertFilter {
            up_min_pct: 12.0,
            silent_kinds: vec!["up_5_in_5".into()],
            ..AlertFilter::default()
        };
        let saved = serde_json::to_string(&af).unwrap();
        let s = settings(&|k| (k == ALERT_FILTER).then(|| saved.clone()));
        assert_eq!(s.alert_filter.up_min_pct, 12.0);
        assert!(s.alert_filter.silent_kinds.is_empty());
    }

    #[test]
    fn settings_out_of_range_fall_back_to_the_defaults() {
        let s = settings(&|k| match k {
            ON => Some("true".into()),
            PRESET => Some("A QUALITY".into()),
            RELVOL_DAYS => Some("40".into()),
            MY_OWN => Some("{\"up_min_pct\": -1}".into()),
            NEWS_HOURS => Some("0".into()),
            _ => None,
        });
        assert_eq!(s.news_hours, NEWS_HOURS_DEFAULT);
        assert_eq!(
            settings(&|k| (k == NEWS_HOURS).then(|| "6".into())).news_hours,
            6
        );
        assert!(news_hours_ok(169).is_err() && news_hours_ok(1).is_ok());
        assert!(s.on);
        assert!(s.sound, "the chime is on until muted");
        assert!(!settings(&|k| (k == SOUND_OFF).then(|| "true".into())).sound);
        assert_eq!(s.preset, Preset::AQuality);
        assert_eq!(s.relvol_days, 50);
        assert_eq!(s.my_own, pillars::FIVE_PILLARS);
    }

    #[test]
    fn the_news_pillar_asks_for_headlines_within_the_set_hours() {
        struct Since(Mutex<Vec<DateTime<Utc>>>, Arc<Counting>);
        impl Feed for Since {
            fn name(&self) -> &'static str {
                "since"
            }
            fn news(
                &self,
                s: &str,
                since: DateTime<Utc>,
                now: DateTime<Utc>,
            ) -> Result<News, String> {
                self.0.lock().unwrap().push(since);
                self.1.news(s, since, now)
            }
        }
        let f = Arc::new(Counting::default());
        let n = Arc::new(Since(Mutex::new(vec![]), f.clone()));
        let mut src = sources(&f);
        src.news = n.clone();
        let s = Settings {
            on: true,
            news_hours: 6,
            ..Settings::default()
        };
        let now = at(10, 0, 0);
        let mut st = State::default();
        tick(&src, &mut st, &given(&s, now));
        let asked = n.0.lock().unwrap().clone();
        assert!(!asked.is_empty());
        let since = super::super::sources::news_since(now, 6);
        assert!(since < now - Duration::hours(6), "since the last close");
        assert!(asked.iter().all(|t| *t == since));
    }

    #[test]
    fn a_my_own_price_may_start_at_one_dollar_and_never_below() {
        let mine = |min: f64| Thresholds {
            price_min: min,
            ..pillars::FIVE_PILLARS
        };
        assert!(pillars::thresholds_ok(&mine(1.0)).is_ok());
        assert!(pillars::thresholds_ok(&mine(0.5)).is_err());
        assert_eq!(pillars::FIVE_PILLARS.price_min, 2.0);
        let stored = serde_json::to_string(&mine(0.5)).unwrap();
        let s = settings(&|k| (k == MY_OWN).then(|| stored.clone()));
        assert_eq!(s.my_own.price_min, 1.0);
        assert_eq!(s.my_own.float_max, pillars::FIVE_PILLARS.float_max);
    }

    #[test]
    fn on_it_finds_quotes_and_scores_with_few_asks_a_round() {
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let f = Arc::new(Counting::default());
        let src = sources(&f);
        let mut st = State::default();
        let excluded = |s: &str| (s == "XCLD").then(|| "Chinese ADRs".to_string());
        let manual =
            |s: &str| (s == "ABCD").then(|| (8.1e6, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()));
        let mut ticks = 0;
        for i in 0..12 {
            let before = f.calls.load(SeqCst);
            let g = Given {
                now: at(7, 0, i * 5),
                settings: &s,
                extra: &["AAAA".into()],
                excluded: &excluded,
                manual: &manual,
                news_asked: &|_| None,
                former_momo: &|_| None,
                fade_history: &|_| None,
            };
            round(&src, &mut st, &g);
            ticks += 1;
            let asked = f.calls.load(SeqCst) - before;
            assert!(asked <= 1 + 1 + 1 + SHORT_LIST_MAX, "{asked}");
        }
        assert_eq!(ticks, 12);
        let g = Given {
            now: at(7, 1, 0),
            settings: &s,
            extra: &[],
            excluded: &excluded,
            manual: &manual,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let t = table(&st, &g, false);
        let rows = t["rows"].as_array().unwrap();
        assert_eq!(rows[0]["symbol"], "ABCD");
        assert_eq!(rows[0]["rank"], 1);
        assert_eq!(rows[0]["score"]["shown"], "5 / 5", "{}", rows[0]);
        assert!((rows[0]["relvol"].as_f64().unwrap() - 4.21e6 / 334_000.0).abs() < 1e-6);
        assert_eq!(rows[0]["float"]["state"], "manual");
        assert_eq!(rows[1]["symbol"], "WXYZ");
        assert_eq!(rows[1]["float"]["state"], "unknown");
        assert_eq!(rows[1]["news"]["state"], "not_checked");
        assert!(rows[1]["missing"].as_array().unwrap().len() >= 2);
        assert_eq!(t["excluded_by_checklist"][0]["line"], "Chinese ADRs");
        assert!(rows.iter().all(|r| r["symbol"] != "XCLD"));
        assert!(!f.universe.lock().unwrap().contains(&"XCLD".to_string()));
        assert!(f.universe.lock().unwrap().contains(&"AAAA".to_string()));
        assert_eq!(t["schwab_budget"]["per_minute"], 12);
        assert_eq!(rows[0]["news_fresh"], "hot", "{}", rows[0]);
        assert!(rows[1]["news_fresh"].is_null());
        assert!(
            rows[0]["src_line"]
                .as_str()
                .unwrap()
                .contains("prints: stand-in")
        );
        assert!(t["empty_words"].is_null(), "ABCD meets all 5");
        assert_eq!(t["one_short_count"], 0);
        assert!(t["floors"].as_str().unwrap().contains("not applied"));
    }

    #[test]
    fn the_days_state_survives_midnight_and_resets_once_at_four() {
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let f = Arc::new(Counting::default());
        let src = sources(&f);
        let mut st = State::default();
        let step = |st: &mut State, now| tick(&src, st, &given(&s, now));
        step(&mut st, at(23, 59, 0));
        let day = st.day;
        assert_eq!(day, Some(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()));
        st.syms.entry("KEEP".into()).or_default();
        step(&mut st, at(23, 59, 0) + Duration::minutes(2));
        assert_eq!(st.day, day, "00:01 is still Monday's scanner day");
        assert!(st.syms.contains_key("KEEP"), "nothing reset at midnight");
        step(&mut st, at(3, 59, 0) + Duration::days(1));
        assert_eq!(st.day, day);
        assert!(st.syms.contains_key("KEEP"), "nothing reset at 3:59");
        step(&mut st, at(4, 0, 1) + Duration::days(1));
        assert_eq!(
            st.day,
            Some(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap()),
            "4:00 starts Tuesday's"
        );
        assert!(!st.syms.contains_key("KEEP"), "reset at 4:00");
        st.syms.entry("KEEP".into()).or_default();
        step(&mut st, at(4, 5, 0) + Duration::days(1));
        assert!(st.syms.contains_key("KEEP"), "once, not again");
    }

    fn given<'a>(s: &'a Settings, now: DateTime<Utc>) -> Given<'a> {
        Given {
            now,
            settings: s,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        }
    }

    #[test]
    fn a_row_carries_gap_tick_heat_the_thin_flag_and_the_basis_of_its_relative_volume() {
        let s = Settings::default();
        let now = at(10, 0, 0);
        let mut sym = Sym::default();
        let mut p = pr("ABCD", 25.0, 400_000.0, now);
        p.open = Some(5.1);
        p.prev_close = Some(4.64);
        p.week52_high = Some(12.0);
        sym.print = Some(p);
        sym.prices = vec![(now - Duration::seconds(10), 6.3), (now, 6.42)];
        sym.day = Some(DayVolumes {
            days: (1..=60)
                .map(|i| {
                    (
                        NaiveDate::from_ymd_opt(2026, 12, 7).unwrap() - Duration::days(i),
                        100_000.0,
                    )
                })
                .collect(),
            candles: vec![],
            split_adjusted: None,
            source: "t",
            tape: Tape::Whole,
            read_at: now,
        });
        let r = row_json("ABCD", &sym, &given(&s, now), &pillars::FIVE_PILLARS);
        assert_eq!(r["low_volume"], true);
        assert_eq!(r["tick"], "up");
        assert!((r["gap_pct"].as_f64().unwrap() - 9.913).abs() < 0.01, "{r}");
        assert_eq!(r["week52_high"], 12.0);
        assert_eq!(r["heat"]["change"], 1);
        assert_eq!(r["relvol_basis"], "day");
        assert_eq!(r["relvol"], 4.0);
        let rv = r["score"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c[0] == "rel_vol")
            .unwrap();
        assert_eq!(rv[1], "unknown", "{r}");
    }

    #[test]
    fn the_five_minute_window_rolls_with_the_clock() {
        let r = |m: i64, v: f64| (at(9, 30, 0) + Duration::minutes(m), v);
        let readings = vec![
            r(0, 100.0),
            r(1, 200.0),
            r(2, 350.0),
            r(6, 900.0),
            r(7, 1000.0),
        ];
        let w = |now| pillars::volume_in_last(&readings, now, Duration::minutes(5), FIVE_SLACK);
        assert_eq!(w(at(9, 30, 0) + Duration::minutes(6)), Some(900.0 - 200.0));
        assert_eq!(w(at(9, 30, 0) + Duration::minutes(7)), Some(1000.0 - 350.0));
    }

    #[test]
    fn auto_sorts_the_five_pillars_by_the_day_rate_and_the_rest_by_rank() {
        assert_eq!(sort_for("auto", Preset::FivePillars), "met");
        assert_eq!(sort_for("auto", Preset::AQuality), "met");
        assert_eq!(sort_for("price", Preset::FivePillars), "price");
    }

    #[test]
    fn rows_sort_by_the_number_asked_with_a_missing_one_last() {
        let mut rows: Vec<Value> = vec![
            json!({"symbol": "A", "change_pct": 10.0, "relvol": null, "price": 9.0, "float": {"state": "unknown"}}),
            json!({"symbol": "B", "change_pct": 30.0, "relvol": 6.0, "price": 3.0, "float": {"state": "known", "shares": 8.0e6}}),
            json!({"symbol": "C", "change_pct": 20.0, "relvol": 9.0, "price": 5.0, "float": {"state": "known", "shares": 2.0e6}}),
        ];
        let order = |rows: &[Value]| -> String {
            rows.iter().map(|r| r["symbol"].as_str().unwrap()).collect()
        };
        sort_rows(&mut rows, "rank").unwrap();
        assert_eq!(order(&rows), "ABC");
        sort_rows(&mut rows, "change").unwrap();
        assert_eq!(order(&rows), "BCA");
        sort_rows(&mut rows, "relvol").unwrap();
        assert_eq!(order(&rows), "CBA");
        sort_rows(&mut rows, "price").unwrap();
        assert_eq!(order(&rows), "BCA");
        sort_rows(&mut rows, "float").unwrap();
        assert_eq!(order(&rows), "CBA");
        assert!(sort_rows(&mut rows, "bogus").is_err());
        for s in SORTS {
            assert!(sort_rows(&mut rows, s).is_ok());
        }
    }

    #[test]
    fn reversal_lane_sorts_live_rows_before_dead_ones_and_a_split_does_not_move_a_row() {
        let r = |sym: &str, chg: f64, dead: bool, unadj: bool| {
            json!({
                "symbol": sym, "change_pct": chg, "relvol": 3.0, "dead": dead,
                "print_stale": dead, "below_floor": false,
                "reverse_split": {"check": unadj},
            })
        };
        let mut rows = vec![
            r("LIVE2", -12.0, false, false),
            r("STALE", -80.0, true, false),
            r("SPLIT", -60.0, false, true),
            r("LIVE1", -25.0, false, false),
            r("THIN", -70.0, true, false),
        ];
        sort_reversal_rows(&mut rows);
        let order: Vec<&str> = rows.iter().map(|x| x["symbol"].as_str().unwrap()).collect();
        assert_eq!(order, vec!["SPLIT", "LIVE1", "LIVE2", "STALE", "THIN"]);
        let ranks: Vec<u64> = rows
            .iter()
            .map(|x| x["lane_rank"].as_u64().unwrap())
            .collect();
        assert_eq!(ranks, vec![1, 2, 3, 4, 5]);
        let top2: Vec<&str> = rows
            .iter()
            .take(2)
            .map(|x| x["symbol"].as_str().unwrap())
            .collect();
        assert_eq!(top2, vec!["SPLIT", "LIVE1"]);
    }

    #[test]
    fn met_sorts_most_pillars_then_percent_up_and_news_keeps_rows_without_last() {
        let r = |sym: &str, met: u64, chg: f64, news: Value| json!({"symbol": sym, "change_pct": chg, "score": {"met": met}, "news": news});
        let found = |at: &str| json!({"state": "found", "at": at});
        let mut rows = vec![
            r("A", 3, 50.0, json!({"state": "not_checked"})),
            r("B", 5, 10.0, found("2026-12-07T14:00:00Z")),
            r("C", 5, 30.0, found("2026-12-07T12:00:00Z")),
            r("D", 4, 90.0, json!({"state": "none_found"})),
        ];
        let order = |rows: &[Value]| -> String {
            rows.iter().map(|r| r["symbol"].as_str().unwrap()).collect()
        };
        sort_rows(&mut rows, "met").unwrap();
        assert_eq!(order(&rows), "CBDA");
        sort_rows(&mut rows, "news_new").unwrap();
        assert_eq!(order(&rows), "BCDA");
        sort_rows(&mut rows, "news_old").unwrap();
        assert_eq!(order(&rows), "CBDA");
    }

    #[test]
    fn a_question_answered_with_nothing_stored_is_none_found_and_unasked_is_not_checked() {
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let f = Arc::new(Counting::default());
        let none = |_: &str| -> Option<String> { None };
        let no_float = |_: &str| -> Option<(f64, NaiveDate)> { None };
        let asked = |s: &str| (s == "WXYZ").then(|| ("IBKR".to_string(), at(7, 0, 0)));
        let mut st = State::default();
        for i in 0..4 {
            let g = Given {
                now: at(7, 0, i * 5),
                settings: &s,
                extra: &[],
                excluded: &none,
                manual: &no_float,
                news_asked: &asked,
                former_momo: &|_| None,
                fade_history: &|_| None,
            };
            tick(&sources(&f), &mut st, &g);
        }
        let news = |sym: &str| serde_json::to_value(st.syms[sym].news.clone().unwrap()).unwrap();
        assert_eq!(news("WXYZ")["state"], "none_found");
        assert_eq!(news("XCLD")["state"], "not_checked");
        assert_eq!(news("ABCD")["state"], "found");
    }

    #[test]
    fn a_new_day_starts_an_empty_table() {
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let f = Arc::new(Counting::default());
        let mut st = State::default();
        let none = |_: &str| -> Option<String> { None };
        let no_float = |_: &str| -> Option<(f64, NaiveDate)> { None };
        let g = |now| Given {
            now,
            settings: &s,
            extra: &[],
            excluded: &none,
            manual: &no_float,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        tick(&sources(&f), &mut st, &g(at(7, 0, 0)));
        assert!(!st.syms.is_empty());
        let next = calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(), 6, 0);
        st.syms.insert("OLD".into(), Sym::default());
        tick(&sources(&f), &mut st, &g(next));
        assert!(!st.syms.contains_key("OLD"));
    }

    #[test]
    fn dollar_volume_spread_and_floors_show_on_rows_and_sort() {
        let s = Settings::default();
        let now = at(10, 0, 0);
        let mut thin_sym = Sym::default();
        let mut p1 = pr("THIN", 40.0, 12_500.0, now);
        p1.last = Some(6.40);
        p1.bid = Some(6.39);
        p1.ask = Some(6.41);
        thin_sym.print = Some(p1);
        let mut wide_sym = Sym::default();
        let mut p2 = pr("WIDE", 30.0, 100_000.0, now);
        p2.last = Some(5.00);
        p2.bid = Some(4.90);
        p2.ask = Some(5.10);
        wide_sym.print = Some(p2);

        let mut st = State::default();
        st.syms.insert("THIN".into(), thin_sym);
        st.syms.insert("WIDE".into(), wide_sym);
        let t = table(&st, &given(&s, now), false);
        let mut rows = t["rows"].as_array().unwrap().clone();
        assert_eq!(rows[0]["symbol"], "THIN");
        assert_eq!(rows[0]["dollar_volume"], 80_000.0);
        assert_eq!(rows[0]["below_floor"], true);
        assert_eq!(rows[0]["floor_reason"], "thin: $80k today");
        assert_eq!(rows[1]["symbol"], "WIDE");
        assert_eq!(rows[1]["below_floor"], true);
        assert!(
            rows[1]["floor_reason"]
                .as_str()
                .unwrap()
                .contains("wide spread")
        );
        assert_eq!(t["floor_settings"]["min_dollar_volume"], 250_000.0);
        assert_eq!(t["floor_settings"]["spread_limit_pct"], 3.0);
        sort_rows(&mut rows, "dollar_vol").unwrap();
        assert_eq!(rows[0]["symbol"], "WIDE");
        sort_rows(&mut rows, "spread").unwrap();
        assert_eq!(rows[0]["symbol"], "THIN");
    }

    #[test]
    fn floor_settings_default_and_fall_back_when_invalid() {
        let s = settings(&|k| match k {
            FLOOR_DOLLAR_VOL => Some("500000".into()),
            FLOOR_SPREAD_REG_PCT => Some("-1".into()),
            FLOOR_SPREAD_EXT_PCT => Some("3.5".into()),
            _ => None,
        });
        assert_eq!(s.floors.min_dollar_volume, 500_000.0);
        assert_eq!(
            s.floors.spread_max_regular_pct,
            FLOOR_SPREAD_REG_PCT_DEFAULT
        );
        assert_eq!(s.floors.spread_max_ext_pct, 3.5);
        assert!(floors_ok(&s.floors).is_ok());
        assert!(
            floors_ok(&Floors {
                spread_max_regular_pct: 120.0,
                ..Floors::default()
            })
            .is_err()
        );
    }

    #[test]
    fn premarket_volume_pct_and_validity_show_on_rows_and_sort() {
        let s = Settings {
            pm_vol_min_pct: 10.0,
            ..Default::default()
        };
        let now = at(10, 0, 0);
        let today = calendar::scanner_day(now);
        let days: Vec<(NaiveDate, f64)> = (1..=20)
            .map(|i| (today - Duration::days(i), 1_000_000.0))
            .collect();
        let day_vols = DayVolumes {
            days,
            candles: vec![],
            split_adjusted: None,
            source: "test",
            tape: Tape::Whole,
            read_at: now,
        };
        let mk_candle =
            |h: u32, m: u32, hi: f64, lo: f64, vol: f64| super::super::feed::CandleBar {
                at: calendar::ny_time(today, h, m),
                open: lo,
                high: hi,
                low: lo,
                close: hi,
                volume: vol,
            };

        let sym_hi = Sym {
            print: Some(pr("HIGHPM", 30.0, 500_000.0, now)),
            day: Some(day_vols.clone()),
            bars: Some(BarVolumes {
                bars: vec![],
                candles: vec![
                    mk_candle(8, 0, 5.5, 4.1, 80_000.0),
                    mk_candle(9, 15, 6.2, 4.4, 70_000.0),
                    mk_candle(9, 30, 8.9, 6.0, 200_000.0),
                ],
                minutes: 5,
                source: "test",
                tape: Tape::Whole,
                read_at: now,
            }),
            ..Default::default()
        };
        let sym_lo = Sym {
            print: Some(pr("LOWPM", 40.0, 400_000.0, now)),
            day: Some(day_vols),
            bars: Some(BarVolumes {
                bars: vec![],
                candles: vec![mk_candle(8, 30, 4.8, 4.0, 50_000.0)],
                minutes: 5,
                source: "test",
                tape: Tape::Whole,
                read_at: now,
            }),
            ..Default::default()
        };

        let mut st = State::default();
        st.syms.insert("HIGHPM".into(), sym_hi);
        st.syms.insert("LOWPM".into(), sym_lo);
        let t = table(&st, &given(&s, now), false);
        assert_eq!(t["pm_vol_min_pct"], 10.0);
        let mut rows = t["rows"].as_array().unwrap().clone();
        assert_eq!(rows[0]["symbol"], "LOWPM");
        assert_eq!(rows[0]["pm_vol_pct"], 5.0);
        assert_eq!(rows[0]["pm_levels_valid"], false);
        assert_eq!(rows[1]["symbol"], "HIGHPM");
        assert_eq!(rows[1]["pm_vol_pct"], 15.0);
        assert_eq!(rows[1]["pm_high"], 6.2);
        assert_eq!(rows[1]["pm_low"], 4.1);
        assert_eq!(rows[1]["pm_levels_valid"], true);
        sort_rows(&mut rows, "pm_vol").unwrap();
        assert_eq!(rows[0]["symbol"], "HIGHPM");
    }

    #[test]
    fn former_momo_flag_shows_on_loose_rows_and_alert_filter_defaults_are_valid() {
        let s = settings(&|_| None);
        assert!(alert_filter_ok(&s.alert_filter).is_ok());
        assert_eq!(s.alert_filter.min_pillars, 4);
        assert!(!s.alert_filter.require_news);
        assert!(s.alert_filter.require_floors);
        assert!(!s.alert_filter.former_momo_loose);
        assert!(
            s.alert_filter.silent_kinds.is_empty(),
            "every kind sounds by default"
        );

        let bad = settings(&|k| (k == ALERT_FILTER).then(|| "{\"up_min_pct\":-5}".into()));
        assert_eq!(bad.alert_filter, AlertFilter::default());

        let now = at(10, 0, 0);
        let sym = Sym {
            print: Some(pr("MOMO", 15.0, 200_000.0, now)),
            ..Default::default()
        };
        let mut st = State::default();
        st.syms.insert("MOMO".into(), sym);
        let fm = |sym: &str| (sym == "MOMO").then(|| ("2026-12-01".to_string(), 62.0));
        let g = Given {
            now,
            settings: &s,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &fm,
            fade_history: &|_| None,
        };
        let t = table(&st, &g, false);
        assert_eq!(t["rows"][0]["is_former_momo"], true);
        assert_eq!(t["rows"][0]["former_momo"]["gain_pct"], 62.0);
        assert_eq!(t["rows"][0]["former_momo"]["day"], "2026-12-01");
        assert!(t["alert_filter"]["require_floors"] == true);
    }

    #[test]
    fn news_lane_splits_table_rows_and_counts() {
        let s = settings(&|_| None);
        let now = at(10, 0, 0);
        let fresh_sym = Sym {
            print: Some(pr("FRSH", 30.0, 200_000.0, now)),
            news: Some(News::Found {
                headline: "Win".into(),
                source: "PR".into(),
                at: now - Duration::hours(1),
                id: "1".into(),
                screen_only: false,
            }),
            ..Default::default()
        };
        let older_sym = Sym {
            print: Some(pr("OLDR", 20.0, 200_000.0, now)),
            news_snap: Some(NewsSnapshot {
                latest: Some(super::super::feed::LatestHeadline {
                    link: None,
                    headline: "Old news".into(),
                    source: "SEC".into(),
                    at: now - Duration::hours(48),
                    id: "2".into(),
                    screen_only: false,
                }),
                reverse_split_headline: None,
            }),
            ..Default::default()
        };
        let none_sym = Sym {
            print: Some(pr("NONE", 15.0, 200_000.0, now)),
            ..Default::default()
        };
        let mut st = State::default();
        st.syms.insert("FRSH".into(), fresh_sym);
        st.syms.insert("OLDR".into(), older_sym);
        st.syms.insert("NONE".into(), none_sym);
        let t = table(&st, &given(&s, now), false);
        assert_eq!(t["rows"][0]["news_lane"]["lane"], "fresh");
        assert_eq!(t["rows"][1]["news_lane"]["lane"], "older");
        assert_eq!(t["rows"][2]["news_lane"]["lane"], "none");
        assert_eq!(
            t["news_lane_counts"],
            json!({"all": 3, "fresh": 1, "older": 1, "none": 1})
        );
    }

    #[test]
    fn a_country_counts_as_read_only_when_tried_today_or_kept_with_a_profile() {
        use crate::scanner::sec::Profile;
        let s = settings(&|_| None);
        let now = at(10, 0, 0);
        let today = calendar::scanner_day(now);
        let shares_only = |profile: Option<Profile>| FloatRead {
            float: Some((12_000_000.0, today - Duration::days(1))),
            ceiling: None,
            stale: None,
            foreign: false,
            profile,
            corporate_actions: None,
            ipo: None,
            source: "Finnhub",
            short_interest: None,
            read_at: now - Duration::days(1),
        };
        let read = |float: Option<FloatRead>, tried: Option<NaiveDate>| {
            let mut st = State::default();
            st.syms.insert(
                "ABCD".into(),
                Sym {
                    print: Some(pr("ABCD", 25.0, 400_000.0, now)),
                    float,
                    float_tried: tried,
                    ..Default::default()
                },
            );
            table(&st, &given(&s, now), false)["rows"][0]["country_read"].clone()
        };
        let yesterday = Some(today - Duration::days(1));
        assert_eq!(read(None, None), false, "not read");
        assert_eq!(
            read(Some(shares_only(None)), yesterday),
            false,
            "kept from an earlier day with no country: waits for today's read"
        );
        assert_eq!(read(Some(shares_only(None)), Some(today)), true);
        assert_eq!(read(None, Some(today)), true, "a failed read today");
        let profile = Profile {
            name: "Co".into(),
            exchange: Some("Nasdaq".into()),
            sic: None,
            sector: None,
            country: Some("CN".into()),
            business_code: None,
            incorporation: None,
        };
        assert_eq!(read(Some(shares_only(Some(profile))), yesterday), true);
    }

    #[test]
    fn listing_badges_appear_on_rows_and_default_to_unknown() {
        let s = settings(&|_| None);
        let now = at(10, 0, 0);
        let mut p = pr("NYCO", 25.0, 400_000.0, now);
        p.exchange = Some("NYSE".into());
        let sym = Sym {
            print: Some(p),
            ..Default::default()
        };
        let mut st = State::default();
        st.syms.insert("NYCO".into(), sym);
        let t = table(&st, &given(&s, now), false);
        assert_eq!(t["rows"][0]["listing"]["exchange"]["group"], "NYSE");
        assert_eq!(
            t["rows"][0]["listing"]["exchange"]["indicative_halts"],
            false
        );
        assert_eq!(t["rows"][0]["listing"]["country"]["state"], "unknown");
        assert_eq!(
            t["rows"][0]["listing"]["corporate_actions"]["state"],
            "unknown"
        );
    }

    #[test]
    fn minute_bars_are_read_beside_the_rounds() {
        #[derive(Default)]
        struct WithMinutes {
            inner: Counting,
            minute_calls: AtomicUsize,
        }
        impl Feed for WithMinutes {
            fn name(&self) -> &'static str {
                self.inner.name()
            }
            fn set_universe(&self, s: &[String]) {
                self.inner.set_universe(s);
            }
            fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
                self.inner.discover(now)
            }
            fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
                self.inner.prints(symbols, now)
            }
            fn day_volumes(&self, s: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
                self.inner.day_volumes(s, now)
            }
            fn bar_volumes(&self, s: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
                self.inner.bar_volumes(s, now)
            }
            fn minute_bars(&self, _s: &str, now: DateTime<Utc>) -> Result<MinuteBars, String> {
                self.inner.calls.fetch_add(1, SeqCst);
                self.minute_calls.fetch_add(1, SeqCst);
                Ok(MinuteBars {
                    bars: vec![crate::scanner::feed::MinuteBar {
                        at: now - Duration::minutes(1),
                        open: 5.0,
                        high: 5.4,
                        low: 5.0,
                        close: 5.3,
                        volume: 10_000.0,
                    }],
                    source: "stand-in",
                    tape: Tape::Whole,
                    read_at: now,
                })
            }
            fn float(&self, s: &str, now: DateTime<Utc>) -> Result<FloatRead, String> {
                self.inner.float(s, now)
            }
            fn news(
                &self,
                s: &str,
                since: DateTime<Utc>,
                now: DateTime<Utc>,
            ) -> Result<News, String> {
                self.inner.news(s, since, now)
            }
        }

        let s = Settings {
            on: true,
            ..Default::default()
        };
        let f = Arc::new(WithMinutes::default());
        let src = Sources {
            market_wide: vec![f.clone()],
            sweep: Some(f.clone()),
            prints: f.clone(),
            history: f.clone(),
            float: f.clone(),
            news: f.clone(),
            instrument: None,
            overnight: None,
        };
        let mut st = State::default();
        for i in 0..16 {
            let before = f.inner.calls.load(SeqCst);
            round(&src, &mut st, &given(&s, at(7, 0, i * 5)));
            let asked = f.inner.calls.load(SeqCst) - before;
            assert!(asked <= 1 + 1 + 1 + SHORT_LIST_MAX, "{asked}");
        }
        assert!(f.minute_calls.load(SeqCst) >= 1);
        assert!(st.syms["ABCD"].minute_bars.is_some());
        assert_eq!(st.feeds["minute bars"].words, "answered");
    }

    #[test]
    fn row_json_exposes_atr_14_multiple_and_sorts_by_atr_mult() {
        let s = Settings::default();
        let now = at(10, 0, 0);
        let today = calendar::scanner_day(now);
        let candles: Vec<super::super::feed::DailyBar> = (1..=20)
            .rev()
            .map(|i| super::super::feed::DailyBar {
                date: today - Duration::days(i),
                open: 10.0,
                high: 11.0,
                low: 9.0,
                close: 10.0,
                volume: 500_000.0,
            })
            .collect();
        let mut p1 = pr("ATRHI", 40.0, 1_000_000.0, now);
        p1.prev_close = Some(10.0);
        p1.high = Some(16.0);
        p1.low = Some(12.0);
        p1.last = Some(15.5);
        let s1 = Sym {
            print: Some(p1),
            day: Some(DayVolumes {
                days: candles.iter().map(|c| (c.date, c.volume)).collect(),
                candles: candles.clone(),
                split_adjusted: None,
                source: "t",
                tape: Tape::Whole,
                read_at: now,
            }),
            ..Default::default()
        };
        let mut p2 = pr("ATRLO", 15.0, 1_000_000.0, now);
        p2.prev_close = Some(10.0);
        p2.high = Some(11.5);
        p2.low = Some(10.0);
        p2.last = Some(11.5);
        let s2 = Sym {
            print: Some(p2),
            day: Some(DayVolumes {
                days: candles.iter().map(|c| (c.date, c.volume)).collect(),
                candles,
                split_adjusted: None,
                source: "t",
                tape: Tape::Whole,
                read_at: now,
            }),
            ..Default::default()
        };
        let s3 = Sym {
            print: Some(pr("NOATR", 20.0, 1_000_000.0, now)),
            ..Default::default()
        };
        let mut st = State::default();
        st.syms.insert("ATRLO".into(), s2);
        st.syms.insert("NOATR".into(), s3);
        st.syms.insert("ATRHI".into(), s1);
        let t = table(&st, &given(&s, now), false);
        let mut rows = t["rows"].as_array().unwrap().clone();
        let hi = rows.iter().find(|r| r["symbol"] == "ATRHI").unwrap();
        assert_eq!(hi["atr_14"], 2.0);
        assert_eq!(hi["today_move"], 6.0);
        assert_eq!(hi["atr_multiple"], 3.0);
        sort_rows(&mut rows, "atr_mult").unwrap();
        let syms: Vec<&str> = rows.iter().map(|r| r["symbol"].as_str().unwrap()).collect();
        assert_eq!(syms, vec!["ATRHI", "ATRLO", "NOATR"]);
    }

    #[test]
    fn row_json_marks_unknown_float_rotation_and_micro_float_badges() {
        let s = Settings::default();
        let now = at(10, 0, 0);
        let micro_sym = Sym {
            print: Some(pr("NANO", 40.0, 2_700_000.0, now)),
            ..Default::default()
        };
        let unk_sym = Sym {
            print: Some(pr("UNKN", 20.0, 1_500_000.0, now)),
            float_words: Some("no SEC contact set".into()),
            ..Default::default()
        };
        let d_manual = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let manual = |sym: &str| (sym == "NANO").then_some((900_000.0, d_manual));
        let g = Given {
            now,
            settings: &s,
            extra: &[],
            excluded: &|_| None,
            manual: &manual,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let r_nano = row_json("NANO", &micro_sym, &g, &pillars::FIVE_PILLARS);
        assert_eq!(r_nano["is_micro_float"], true);
        assert_eq!(r_nano["micro_float"]["tier"], "sub_1m");
        assert_eq!(r_nano["micro_float"]["label"], "MICRO <1M");
        assert_eq!(r_nano["float_rotation"]["state"], "known");
        assert_eq!(r_nano["float_rotation"]["times"], 3.0);

        let r_unk = row_json("UNKN", &unk_sym, &g, &pillars::FIVE_PILLARS);
        assert_eq!(r_unk["is_micro_float"], false);
        assert!(r_unk["micro_float"].is_null());
        assert_eq!(r_unk["float_rotation"]["state"], "unknown");
        assert_eq!(r_unk["float_rotation"]["label"], "unknown");

        let mut rows = vec![r_unk, r_nano];
        sort_rows(&mut rows, "rotation").unwrap();
        assert_eq!(rows[0]["symbol"], "NANO");
        assert_eq!(rows[1]["symbol"], "UNKN");
    }

    #[test]
    fn fresh_names_take_their_room_from_the_gainers_tail_and_keep_the_loser_slots() {
        let gainers: Vec<String> = (0..24).map(|i| format!("G{i:02}")).collect();
        let losers: Vec<String> = (0..6).map(|i| format!("L{i}")).collect();
        let mut fresh: Vec<String> = (0..10).map(|i| format!("F{i}")).collect();
        fresh.push("G00".into());
        fresh.truncate(FRESH_PER_READ);
        let ask = read_list(fresh, gainers, losers);
        assert_eq!(ask.len(), SHORT_LIST_MAX);
        assert_eq!(
            &ask[..10],
            &(0..10).map(|i| format!("F{i}")).collect::<Vec<_>>()[..]
        );
        assert_eq!(
            &ask[10..24],
            &(0..14).map(|i| format!("G{i:02}")).collect::<Vec<_>>()[..]
        );
        assert_eq!(
            &ask[24..],
            &(0..6).map(|i| format!("L{i}")).collect::<Vec<_>>()[..]
        );
        let few = read_list(vec!["F0".into()], vec!["G00".into()], vec!["L0".into()]);
        assert_eq!(few, vec!["F0", "G00", "L0"]);
    }

    #[test]
    fn short_list_reserves_loser_slots_and_table_separates_reversal_lane() {
        let s = Settings::default();
        let now = at(10, 0, 0);
        let mut st = State::default();
        for i in 0..32 {
            let sym = format!("GAIN{i:02}");
            st.syms.insert(
                sym.clone(),
                Sym {
                    print: Some(pr(&sym, 50.0 - i as f64, 1_000_000.0, now)),
                    ..Default::default()
                },
            );
        }
        for (sym, chg, rv_days_vol) in [
            ("CLMX1", -28.0, 2_000_000.0),
            ("CLMX2", -18.0, 1_600_000.0),
            ("MILDL", -5.0, 1_600_000.0),
        ] {
            let mut p = pr(sym, chg, rv_days_vol, now);
            p.low = Some(4.0);
            p.last = Some(4.5);
            let start = calendar::scanner_day(now) - Duration::days(80);
            st.syms.insert(
                sym.into(),
                Sym {
                    print: Some(p),
                    day: Some(DayVolumes {
                        days: (0..70)
                            .map(|d| (start + Duration::days(d), 400_000.0))
                            .collect(),
                        candles: vec![],
                        split_adjusted: None,
                        source: "t",
                        tape: Tape::Whole,
                        read_at: now,
                    }),
                    ..Default::default()
                },
            );
        }
        let short = short_list(&st, &|_| None);
        assert_eq!(short.len(), SHORT_LIST_MAX);
        assert!(short.contains(&"GAIN00".to_string()));
        assert!(short.contains(&"CLMX1".to_string()));
        assert!(short.contains(&"CLMX2".to_string()));
        assert!(short.contains(&"MILDL".to_string()));

        let t = table(&st, &given(&s, now), false);

        let rev = &t["reversal_lane"];
        assert_eq!(rev["view_only"], true);
        assert_eq!(rev["count"], 2);
        let rrows = rev["rows"].as_array().unwrap();
        assert_eq!(rrows[0]["symbol"], "CLMX1");
        assert_eq!(rrows[0]["lane_rank"], 1);
        assert_eq!(rrows[1]["symbol"], "CLMX2");
        assert_eq!(rrows[1]["lane_rank"], 2);
        assert!(rrows[0]["note"].as_str().unwrap().contains("view only"));
    }

    #[test]
    fn table_assigns_themes_and_theme_sort_orders_leaders_above_laggards() {
        use crate::scanner::sec::Profile;
        let s = Settings::default();
        let now = at(10, 0, 0);
        let mk_sec = |sic: Option<&str>, sector: Option<&str>| FloatRead {
            float: Some((12_000_000.0, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap())),
            ceiling: None,
            stale: None,
            foreign: false,
            profile: Some(Profile {
                name: "Co".into(),
                exchange: Some("Nasdaq".into()),
                sic: sic.map(str::to_string),
                sector: sector.map(str::to_string),
                country: Some("US".into()),
                business_code: Some("NY".into()),
                incorporation: None,
            }),
            corporate_actions: None,
            ipo: None,
            source: "SEC",
            short_interest: None,
            read_at: now,
        };
        let mut st = State::default();
        let mut p_lag = pr("BIOL", 60.0, 400_000.0, now);
        p_lag.last = Some(3.0);
        st.syms.insert(
            "BIOL".into(),
            Sym {
                print: Some(p_lag),
                float: Some(mk_sec(Some("2836"), Some("Biological Products"))),
                ..Default::default()
            },
        );
        let mut p_lead = pr("BIOA", 35.0, 8_000_000.0, now);
        p_lead.last = Some(8.0);
        st.syms.insert(
            "BIOA".into(),
            Sym {
                print: Some(p_lead),
                float: Some(mk_sec(Some("2836"), Some("Biological Products"))),
                news: Some(News::Found {
                    headline: "FDA Fast Track".into(),
                    source: "PR".into(),
                    at: now - Duration::minutes(20),
                    id: "1".into(),
                    screen_only: false,
                }),
                ..Default::default()
            },
        );
        let mut p_solo = pr("SOLO", 70.0, 2_000_000.0, now);
        p_solo.last = Some(5.0);
        st.syms.insert(
            "SOLO".into(),
            Sym {
                print: Some(p_solo),
                float: Some(mk_sec(Some("7372"), Some("Prepackaged Software"))),
                ..Default::default()
            },
        );
        st.syms.insert(
            "UNKN".into(),
            Sym {
                print: Some(pr("UNKN", 80.0, 2_000_000.0, now)),
                ..Default::default()
            },
        );

        let t = table(&st, &given(&s, now), false);
        assert_eq!(t["themes"][0]["leader_symbol"], "BIOA");
        let mut rows = t["rows"].as_array().unwrap().clone();
        sort_rows(&mut rows, "theme").unwrap();
        let syms: Vec<&str> = rows.iter().map(|r| r["symbol"].as_str().unwrap()).collect();
        assert_eq!(syms, vec!["BIOA", "BIOL", "SOLO", "UNKN"]);
    }

    #[test]
    fn row_json_attaches_setup_signals_and_marks_unknown_without_minutes() {
        let s = Settings::default();
        let now = at(10, 30, 0);
        let without_bars = Sym {
            print: Some(pr("NOMB", 20.0, 1_000_000.0, now)),
            ..Default::default()
        };
        let r0 = row_json(
            "NOMB",
            &without_bars,
            &given(&s, now),
            &pillars::FIVE_PILLARS,
        );
        assert_eq!(r0["setup"]["macd"]["state"], "unknown");
        assert_eq!(r0["setup"]["vwap"]["state"], "unknown");
        assert_eq!(r0["setup"]["retest"]["state"], "unknown");

        let mut bars = Vec::new();
        for i in 0..40 {
            let px = 4.0 + i as f64 * 0.05 + if i >= 30 { (i - 29) as f64 * 0.25 } else { 0.0 };
            bars.push(crate::scanner::feed::MinuteBar {
                at: now - Duration::minutes(40 - i),
                open: px - 0.03,
                high: px + 0.03,
                low: px - 0.03,
                close: px,
                volume: 20_000.0,
            });
        }
        let mut p = pr("SETP", 30.0, 2_000_000.0, now);
        p.last = Some(9.0);
        let with_bars = Sym {
            print: Some(p),
            minute_bars: Some(MinuteBars {
                bars,
                source: "t",
                tape: Tape::Whole,
                read_at: now,
            }),
            ..Default::default()
        };
        let r1 = row_json("SETP", &with_bars, &given(&s, now), &pillars::FIVE_PILLARS);
        assert_eq!(r1["setup"]["macd"]["state"], "green");
        assert_eq!(r1["setup"]["vwap"]["state"], "above");
    }

    #[test]
    fn a_row_leaves_out_a_candle_read_before_it_ended() {
        use crate::scanner::feed::{CandleBar, MinuteBar};
        let s = Settings::default();
        let now = at(10, 15, 0);
        let mut p = pr("PART", -20.0, 2_000_000.0, now);
        p.last = Some(5.0);
        let minutes: Vec<MinuteBar> = (0..40)
            .map(|i| MinuteBar {
                at: now - Duration::minutes(40 - i),
                open: 5.0,
                high: 5.1,
                low: 4.9,
                close: 5.0,
                volume: 20_000.0,
            })
            .collect();
        let fives: Vec<CandleBar> = (0..8)
            .map(|i| CandleBar {
                at: now - Duration::minutes(5 * (8 - i)),
                open: 5.0,
                high: 5.1,
                low: 4.9,
                close: 5.0,
                volume: [40_000.0, 900_000.0, 1_000.0][(i.max(5) - 5) as usize],
            })
            .collect();
        let row = |read_at: DateTime<Utc>| {
            let sym = Sym {
                print: Some(p.clone()),
                minute_bars: Some(MinuteBars {
                    bars: minutes.clone(),
                    source: "t",
                    tape: Tape::Whole,
                    read_at,
                }),
                bars: Some(BarVolumes {
                    bars: vec![],
                    candles: fives.clone(),
                    minutes: 5,
                    source: "t",
                    tape: Tape::Whole,
                    read_at,
                }),
                ..Default::default()
            };
            row_json("PART", &sym, &given(&s, now), &pillars::FIVE_PILLARS)
        };
        let whole = row(now);
        assert_eq!(whole["setup"]["macd"]["bars"], 40);
        assert!(whole["down_move"].is_null(), "{}", whole["down_move"]);
        let cut = row(now - Duration::seconds(30));
        assert_eq!(cut["setup"]["macd"]["bars"], 39);
        assert_eq!(
            cut["down_move"]["climax_basis"], "bar_spike",
            "the last whole 5 minutes were the heavy ones: {}",
            cut["down_move"]
        );
    }

    #[test]
    fn row_json_computes_runaway_gap_body_expansion_and_sorts_by_body_ratio() {
        let s = Settings::default();
        let now = at(10, 15, 0);
        let today = calendar::scanner_day(now);
        let candles: Vec<crate::scanner::feed::DailyBar> = (1..=20)
            .map(|i| crate::scanner::feed::DailyBar {
                date: today - Duration::days(21 - i),
                open: 5.0 + i as f64 * 0.15,
                high: 5.5 + i as f64 * 0.15,
                low: 5.0 + i as f64 * 0.15,
                close: 5.4 + i as f64 * 0.15,
                volume: 200_000.0,
            })
            .collect();
        let mut p1 = pr("EXPH", 25.0, 600_000.0, now);
        p1.low = Some(9.5);
        p1.last = Some(10.0);
        p1.prev_close = Some(8.4);
        let s_hi = Sym {
            print: Some(p1),
            day: Some(DayVolumes {
                days: candles.iter().map(|c| (c.date, c.volume)).collect(),
                candles,
                split_adjusted: None,
                source: "t",
                tape: Tape::Whole,
                read_at: now,
            }),
            minute_bars: Some(MinuteBars {
                bars: vec![
                    crate::scanner::feed::MinuteBar {
                        at: now - Duration::minutes(4),
                        open: 9.4,
                        high: 9.5,
                        low: 9.4,
                        close: 9.5,
                        volume: 10_000.0,
                    },
                    crate::scanner::feed::MinuteBar {
                        at: now - Duration::minutes(3),
                        open: 9.5,
                        high: 9.6,
                        low: 9.5,
                        close: 9.6,
                        volume: 10_000.0,
                    },
                    crate::scanner::feed::MinuteBar {
                        at: now - Duration::minutes(2),
                        open: 9.6,
                        high: 9.7,
                        low: 9.6,
                        close: 9.7,
                        volume: 10_000.0,
                    },
                    crate::scanner::feed::MinuteBar {
                        at: now - Duration::minutes(1),
                        open: 9.7,
                        high: 10.2,
                        low: 9.7,
                        close: 10.1,
                        volume: 30_000.0,
                    },
                ],
                source: "t",
                tape: Tape::Whole,
                read_at: now,
            }),
            ..Default::default()
        };
        let s_lo = Sym {
            print: Some(pr("EXPL", 30.0, 200_000.0, now)),
            ..Default::default()
        };
        let r_hi = row_json("EXPH", &s_hi, &given(&s, now), &pillars::FIVE_PILLARS);
        let r_lo = row_json("EXPL", &s_lo, &given(&s, now), &pillars::FIVE_PILLARS);
        assert_eq!(r_hi["runaway_gap"]["flagged"], true);
        assert_eq!(r_hi["body_expansion"]["volume_ok"], true);
        assert!((r_hi["body_expansion"]["best_ratio"].as_f64().unwrap() - 4.0).abs() < 1e-6);
        assert!(r_lo["body_expansion"]["best_ratio"].is_null());

        let mut rows = vec![r_lo, r_hi];
        sort_rows(&mut rows, "body_ratio").unwrap();
        assert_eq!(rows[0]["symbol"], "EXPH");
        assert_eq!(rows[1]["symbol"], "EXPL");
    }

    #[test]
    fn a_round_reads_instrument_status_hook_when_configured_and_leaves_unknown_when_none() {
        use std::sync::atomic::AtomicBool;

        #[derive(Default)]
        struct InstFeed {
            fail: AtomicBool,
        }
        impl Feed for InstFeed {
            fn name(&self) -> &'static str {
                "inst-hook"
            }
            fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
                Ok(vec![Found {
                    symbol: "RSTR".into(),
                    feed: "inst-hook",
                    rank: Some(1),
                    at: now,
                    print: None,
                }])
            }
            fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
                Ok(symbols
                    .iter()
                    .map(|s| pr(s, 30.0, 2_000_000.0, now))
                    .collect())
            }
            fn day_volumes(&self, s: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
                Counting::default().day_volumes(s, now)
            }
            fn bar_volumes(&self, s: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
                Counting::default().bar_volumes(s, now)
            }
            fn instrument_status(
                &self,
                _symbol: &str,
                now: DateTime<Utc>,
            ) -> Result<InstrumentStatus, String> {
                if self.fail.load(SeqCst) {
                    return Err("HTTP 503".into());
                }
                Ok(InstrumentStatus::from_webull_json(
                    &json!({"liquidate_only": true, "overnight_tradable": false, "reason": "Halted/close only"}),
                    "Webull hook",
                    now,
                ))
            }
        }
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let now = at(10, 0, 0);
        let inst = Arc::new(InstFeed::default());
        let src_with = Sources {
            market_wide: vec![inst.clone()],
            sweep: None,
            prints: inst.clone(),
            history: inst.clone(),
            float: inst.clone(),
            news: inst.clone(),
            instrument: Some(inst.clone()),
            overnight: None,
        };
        let mut st = State::default();
        round(&src_with, &mut st, &given(&s, now));
        let t = table(&st, &given(&s, now), false);
        assert_eq!(t["rows"][0]["caution"]["buy_blocked"]["flagged"], true);
        assert_eq!(t["rows"][0]["caution"]["no_overnight"]["flagged"], true);

        inst.fail.store(true, SeqCst);
        st.syms.get_mut("RSTR").unwrap().instrument_tried = None;
        round(&src_with, &mut st, &given(&s, now + Duration::seconds(10)));
        assert!(st.syms["RSTR"].instrument.is_none());
        assert_eq!(
            st.syms["RSTR"].instrument_words.as_deref(),
            Some("HTTP 503")
        );
        let t_after_fail = table(&st, &given(&s, now + Duration::seconds(10)), false);
        assert_eq!(
            t_after_fail["rows"][0]["caution"]["buy_blocked"]["state"],
            "unknown"
        );
        assert_eq!(
            t_after_fail["rows"][0]["caution"]["buy_blocked"]["flagged"],
            false
        );
        assert_eq!(
            t_after_fail["rows"][0]["caution"]["no_overnight"]["state"],
            "unknown"
        );
        assert_eq!(
            t_after_fail["rows"][0]["caution"]["no_overnight"]["flagged"],
            false
        );

        let f = Arc::new(Counting::default());
        let src_none = sources(&f);
        let mut st_none = State::default();
        round(&src_none, &mut st_none, &given(&s, now));
        let t_none = table(&st_none, &given(&s, now), false);
        assert_eq!(
            t_none["rows"][0]["caution"]["buy_blocked"]["state"],
            "unknown"
        );
        assert_eq!(
            t_none["rows"][0]["caution"]["no_overnight"]["state"],
            "unknown"
        );
    }

    #[test]
    fn collapsed_rows_carry_status_and_do_not_crowd_short_list_when_hidden() {
        let now = at(10, 0, 0);
        let today = calendar::scanner_day(now);
        let mut st = State {
            day: Some(today),
            ..Default::default()
        };
        for i in 0..28 {
            let sym = format!("GOOD{i:02}");
            let mut p = pr(&sym, 15.0 + i as f64, 800_000.0, now);
            p.week52_high = Some(10.0);
            p.last = Some(6.0);
            st.syms.insert(
                sym,
                Sym {
                    print: Some(p),
                    ..Default::default()
                },
            );
        }
        for i in 0..5 {
            let sym = format!("WRCK{i}");
            let mut p = pr(&sym, 95.0 + i as f64, 800_000.0, now);
            p.week52_high = Some(20.0);
            p.last = Some(2.50);
            st.syms.insert(
                sym,
                Sym {
                    print: Some(p),
                    ..Default::default()
                },
            );
        }
        let s_hide = Settings::default();
        assert!(!s_hide.show_collapsed);
        let short_hidden = short_list_for(&st, &s_hide, Some(today), &|_| None);
        assert_eq!(short_hidden.len(), SHORT_LIST_MAX);
        assert!(
            short_hidden
                .iter()
                .filter(|s| s.starts_with("GOOD"))
                .count()
                == 28
        );

        let s_show = Settings {
            show_collapsed: true,
            ..Default::default()
        };
        let short_shown = short_list_for(&st, &s_show, Some(today), &|_| None);
        assert!(short_shown[0].starts_with("WRCK"));

        let r_wreck = row_json(
            "WRCK0",
            &st.syms["WRCK0"],
            &given(&s_hide, now),
            &pillars::FIVE_PILLARS,
        );
        assert_eq!(r_wreck["collapsed"]["flagged"], true);
        assert_eq!(r_wreck["collapsed"]["label"], "COLLAPSED");
        let r_good = row_json(
            "GOOD00",
            &st.syms["GOOD00"],
            &given(&s_hide, now),
            &pillars::FIVE_PILLARS,
        );
        assert_eq!(r_good["collapsed"]["flagged"], false);
        assert_eq!(r_good["collapsed"]["state"], "unknown");
        assert_eq!(r_good["collapsed"]["label"], "history unknown");
    }

    #[test]
    fn a_recent_reverse_split_keeps_its_change_and_place_and_is_marked() {
        use crate::scanner::sec::{CorporateActions, ReverseSplitFact};

        let s = Settings::default();
        let now = at(10, 0, 0);
        let today = calendar::scanner_day(now);

        let mut p_real = pr("REAL", 22.0, 1_500_000.0, now);
        p_real.last = Some(6.10);
        p_real.prev_close = Some(5.00);
        p_real.open = Some(5.25);

        let mut p_split = pr("RVSP", 1850.0, 1_500_000.0, now);
        p_split.last = Some(3.90);
        p_split.prev_close = Some(3.00);
        p_split.change_pct = Some(30.0);
        p_split.open = Some(3.80);

        let mut st = State {
            day: Some(today),
            ..Default::default()
        };
        st.syms.insert(
            "REAL".into(),
            Sym {
                print: Some(p_real),
                news: Some(News::Found {
                    headline: "Contract win".into(),
                    source: "PR".into(),
                    at: now - Duration::minutes(15),
                    id: "1".into(),
                    screen_only: false,
                }),
                ..Default::default()
            },
        );
        st.syms.insert(
            "RVSP".into(),
            Sym {
                print: Some(p_split),
                float: Some(FloatRead {
                    float: Some((2_000_000.0, today)),
                    ceiling: None,
                    stale: None,
                    foreign: false,
                    profile: None,
                    corporate_actions: Some(CorporateActions {
                        reverse_split: Some(ReverseSplitFact {
                            date: NaiveDate::from_ymd_opt(2026, 12, 4).unwrap(),
                            confirmed: true,
                            form: "8-K".into(),
                            detail: "1-for-20 reverse stock split".into(),
                            source: "SEC submissions",
                        }),
                        ..Default::default()
                    }),
                    ipo: None,
                    short_interest: None,
                    source: "SEC",
                    read_at: now,
                }),
                news: Some(News::Found {
                    headline: "Reverse split effective".into(),
                    source: "SEC".into(),
                    at: now - Duration::minutes(30),
                    id: "2".into(),
                    screen_only: false,
                }),
                ..Default::default()
            },
        );

        let t = table(&st, &given(&s, now), false);
        let mut rows = t["rows"].as_array().unwrap().clone();
        assert_eq!(rows[0]["symbol"], "RVSP");
        assert_eq!(rows[0]["rank"], 1);
        assert_eq!(rows[1]["symbol"], "REAL");
        assert_eq!(rows[0]["reverse_split"]["check"], true);
        assert_eq!(rows[0]["reverse_split"]["label"], "split, check");
        assert_eq!(rows[0]["change_pct"], 30.0);
        assert!(rows[0]["gap_pct"].is_number());
        assert_eq!(
            rows[0]["listing"]["corporate_actions"]["marks"][0]["label"],
            "REV SPLIT"
        );

        sort_rows(&mut rows, "change").unwrap();
        assert_eq!(rows[0]["symbol"], "RVSP");
    }

    #[test]
    fn rows_outside_preset_price_range_mark_outside_price_and_yield_short_list_slots_when_hidden() {
        let now = at(10, 0, 0);
        let today = calendar::scanner_day(now);
        let mut st = State {
            day: Some(today),
            ..Default::default()
        };
        for i in 0..26 {
            let sym = format!("INR{i:02}");
            let mut p = pr(&sym, 12.0 + i as f64, 900_000.0, now);
            p.last = Some(4.50);
            st.syms.insert(
                sym,
                Sym {
                    print: Some(p),
                    ..Default::default()
                },
            );
        }
        for (sym, px) in [("PEN1", 0.10), ("PEN2", 0.31), ("HIGHP", 42.0)] {
            let mut p = pr(sym, 120.0, 900_000.0, now);
            p.last = Some(px);
            st.syms.insert(
                sym.into(),
                Sym {
                    print: Some(p),
                    ..Default::default()
                },
            );
        }
        let s_hide = Settings::default();
        assert!(!s_hide.show_outside_price);
        let short = short_list_for(&st, &s_hide, Some(today), &|_| None);
        assert_eq!(
            short.iter().filter(|s| s.starts_with("INR")).count(),
            26,
            "{short:?}"
        );

        let r_pen = row_json(
            "PEN1",
            &st.syms["PEN1"],
            &given(&s_hide, now),
            &pillars::FIVE_PILLARS,
        );
        assert_eq!(r_pen["outside_price"], true);
        let r_inr = row_json(
            "INR00",
            &st.syms["INR00"],
            &given(&s_hide, now),
            &pillars::FIVE_PILLARS,
        );
        assert_eq!(r_inr["outside_price"], false);
        let r_nopr = row_json(
            "NOPX",
            &Sym::default(),
            &given(&s_hide, now),
            &pillars::FIVE_PILLARS,
        );
        assert_eq!(r_nopr["outside_price"], false);
    }

    #[test]
    fn dead_rows_stale_thin_or_wide_spread_sort_below_all_live_rows_regardless_of_met() {
        let now = at(10, 0, 0);
        let s = settings(&|_| None);
        assert!(s.show_stale, "Show stale defaults to true");
        assert!(!settings(&|k| (k == SHOW_STALE).then(|| "false".into())).show_stale);

        let mut p_live = pr("LIVE2", 12.0, 500_000.0, now);
        p_live.last = Some(5.00);
        p_live.bid = Some(4.99);
        p_live.ask = Some(5.01);

        let mut p_stale = pr("STAL5", 80.0, 2_000_000.0, now);
        p_stale.print_at = Some(now - Duration::minutes(10));

        let mut p_thin = pr("THIN4", 70.0, 10_000.0, now);
        p_thin.last = Some(5.00);
        p_thin.bid = Some(4.99);
        p_thin.ask = Some(5.01);

        let mut p_wide = pr("WIDE4", 65.0, 1_000_000.0, now);
        p_wide.last = Some(5.00);
        p_wide.bid = Some(4.80);
        p_wide.ask = Some(5.20);

        let found_news = Some(News::Found {
            headline: "Catalyst".into(),
            source: "PR".into(),
            at: now - Duration::minutes(5),
            id: "1".into(),
            screen_only: false,
        });
        let manual = |sym: &str| {
            (sym != "LIVE2").then(|| (3_000_000.0, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()))
        };
        let g = Given {
            now,
            settings: &s,
            extra: &[],
            excluded: &|_| None,
            manual: &manual,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let mut st = State::default();
        st.syms.insert(
            "LIVE2".into(),
            Sym {
                print: Some(p_live),
                ..Default::default()
            },
        );
        for (sym, p) in [("STAL5", p_stale), ("THIN4", p_thin), ("WIDE4", p_wide)] {
            st.syms.insert(
                sym.into(),
                Sym {
                    print: Some(p),
                    news: found_news.clone(),
                    ..Default::default()
                },
            );
        }

        let t = table(&st, &g, false);
        let mut rows = t["rows"].as_array().unwrap().clone();
        assert_eq!(rows[0]["symbol"], "LIVE2");
        assert_eq!(rows[0]["dead"], false);
        assert!(rows[0]["score"]["met"].as_u64().unwrap() < 4);
        for dead_row in &rows[1..] {
            assert_eq!(dead_row["dead"], true, "{dead_row}");
            assert!(dead_row["score"]["met"].as_u64().unwrap() >= 4);
        }

        for by in SORTS {
            sort_rows(&mut rows, by).unwrap();
            assert_eq!(
                rows[0]["symbol"], "LIVE2",
                "LIVE2 must stay above higher-MET dead rows on sort={by}"
            );
        }
    }

    #[test]
    fn stored_news_and_source_checks_cover_every_visible_row_beyond_short_list_cap() {
        struct ManyNews;
        impl Feed for ManyNews {
            fn name(&self) -> &'static str {
                "many-news"
            }
            fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
                Ok((0..45)
                    .map(|i| {
                        let sym = format!("M{:02}", i + 1);
                        let chg = 50.0 - (i as f64) * 0.5;
                        Found {
                            symbol: sym.clone(),
                            feed: "many-news",
                            rank: Some(i as u32 + 1),
                            at: now,
                            print: Some(pr(&sym, chg, 1.5e6, now)),
                        }
                    })
                    .collect())
            }
            fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
                Ok(symbols
                    .iter()
                    .enumerate()
                    .map(|(i, s)| pr(s, 50.0 - (i as f64) * 0.5, 1.5e6, now))
                    .collect())
            }
            fn float(&self, _s: &str, _now: DateTime<Utc>) -> Result<FloatRead, String> {
                Err("no SEC contact set".into())
            }
            fn news(
                &self,
                s: &str,
                _since: DateTime<Utc>,
                now: DateTime<Utc>,
            ) -> Result<News, String> {
                if s == "M40" {
                    Ok(News::Found {
                        headline: "M40 wins Phase 3 trial".into(),
                        source: "Alpaca".into(),
                        at: now,
                        id: "ALPACA|m40".into(),
                        screen_only: true,
                    })
                } else {
                    Ok(News::NotChecked {
                        why: "no stored headline".into(),
                    })
                }
            }
        }

        let feed: Arc<dyn Feed> = Arc::new(ManyNews);
        let src = Sources {
            market_wide: vec![feed.clone()],
            sweep: None,
            prints: feed.clone(),
            history: feed.clone(),
            float: feed.clone(),
            news: feed,
            instrument: None,
            overnight: None,
        };
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let now = at(8, 35, 0);
        let asked = |sym: &str| (sym == "M42").then(|| ("Finnhub".to_string(), now));
        let g = Given {
            now,
            settings: &s,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &asked,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let mut st = State::default();
        tick(&src, &mut st, &g);

        let t = table(&st, &g, cap_hit(&st));
        let rows = t["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 45);
        let m40 = rows.iter().find(|r| r["symbol"] == "M40").unwrap();
        assert_eq!(m40["news"]["state"], "found", "{m40}");
        assert_eq!(m40["news_lane"]["lane"], "fresh", "{m40}");
        let m42 = rows.iter().find(|r| r["symbol"] == "M42").unwrap();
        assert_eq!(m42["news"]["state"], "none_found", "{m42}");
        assert_eq!(m42["news"]["source"], "Finnhub", "{m42}");
        assert_eq!(m42["news_lane"]["checked"], true, "{m42}");
        assert_eq!(
            m42["news_lane"]["why"], "asked Finnhub; no headline found",
            "{m42}"
        );
    }

    #[test]
    fn float_reads_advance_past_short_list_cap_across_all_visible_rows() {
        struct WideFloats;
        impl Feed for WideFloats {
            fn name(&self) -> &'static str {
                "wide-floats"
            }
            fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
                Ok((1..=35)
                    .map(|i| {
                        let sym = format!("F{i:02}");
                        let chg = 60.0 - (i as f64) * 0.5;
                        Found {
                            symbol: sym.clone(),
                            feed: "wide-floats",
                            rank: Some(i),
                            at: now,
                            print: Some(pr(&sym, chg, 1.5e6, now)),
                        }
                    })
                    .collect())
            }
            fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
                Ok(symbols
                    .iter()
                    .enumerate()
                    .map(|(i, s)| pr(s, 60.0 - (i as f64) * 0.5, 1.5e6, now))
                    .collect())
            }
            fn float(&self, _s: &str, now: DateTime<Utc>) -> Result<FloatRead, String> {
                Ok(FloatRead {
                    float: None,
                    ceiling: Some(crate::scanner::sec::Fact {
                        value: 8_200_000.0,
                        end: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
                        filed: NaiveDate::from_ymd_opt(2026, 11, 10).unwrap(),
                        form: "10-Q".into(),
                        accn: String::new(),
                    }),
                    stale: None,
                    foreign: false,
                    profile: None,
                    corporate_actions: None,
                    ipo: None,
                    source: "SEC",
                    short_interest: None,
                    read_at: now,
                })
            }
            fn news(
                &self,
                _s: &str,
                _since: DateTime<Utc>,
                _now: DateTime<Utc>,
            ) -> Result<News, String> {
                Ok(News::NotChecked { why: "w".into() })
            }
        }

        let feed: Arc<dyn Feed> = Arc::new(WideFloats);
        let src = Sources {
            market_wide: vec![feed.clone()],
            sweep: None,
            prints: feed.clone(),
            history: feed.clone(),
            float: feed.clone(),
            news: feed,
            instrument: None,
            overnight: None,
        };
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let mut st = State::default();
        let base = at(8, 0, 0);
        for i in 0..35 {
            let g = Given {
                now: base + Duration::seconds(i * 5),
                settings: &s,
                extra: &[],
                excluded: &|_| None,
                manual: &|_| None,
                news_asked: &|_| None,
                former_momo: &|_| None,
                fade_history: &|_| None,
            };
            round(&src, &mut st, &g);
        }
        let g = Given {
            now: base + Duration::seconds(35 * 5),
            settings: &s,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let t = table(&st, &g, cap_hit(&st));
        let rows = t["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 35);
        for sym in ["F31", "F35"] {
            let r = rows.iter().find(|r| r["symbol"] == sym).unwrap();
            assert_eq!(r["float"]["state"], "ceiling", "{r}");
            assert_eq!(r["float"]["shares"], 8_200_000.0, "{r}");
        }
    }

    #[test]
    fn a_tick_skips_slow_feeds_and_enrichment_merges_without_clobbering_newer_prints() {
        struct SplitFeed {
            hist_calls: AtomicUsize,
            float_calls: AtomicUsize,
            t: DateTime<Utc>,
        }
        impl Feed for SplitFeed {
            fn name(&self) -> &'static str {
                "split"
            }
            fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
                Ok(vec![Found {
                    symbol: "FAST".into(),
                    feed: "split",
                    rank: Some(1),
                    at: now,
                    print: Some(pr("FAST", 30.0, 200_000.0, now)),
                }])
            }
            fn prints(&self, syms: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
                Ok(syms.iter().map(|s| pr(s, 32.0, 250_000.0, now)).collect())
            }
            fn day_volumes(&self, _sym: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
                self.hist_calls.fetch_add(1, SeqCst);
                Ok(DayVolumes {
                    days: vec![(calendar::scanner_day(now), 100_000.0)],
                    candles: vec![],
                    split_adjusted: Some(true),
                    source: "split",
                    tape: Tape::Whole,
                    read_at: now,
                })
            }
            fn float(&self, _sym: &str, now: DateTime<Utc>) -> Result<FloatRead, String> {
                self.float_calls.fetch_add(1, SeqCst);
                Ok(FloatRead {
                    float: Some((4_500_000.0, calendar::scanner_day(now))),
                    ceiling: None,
                    stale: None,
                    foreign: false,
                    profile: None,
                    corporate_actions: None,
                    ipo: None,
                    source: "SEC",
                    short_interest: None,
                    read_at: now.max(self.t),
                })
            }
            fn news(
                &self,
                _s: &str,
                _since: DateTime<Utc>,
                _n: DateTime<Utc>,
            ) -> Result<News, String> {
                Ok(News::NotChecked { why: "none".into() })
            }
        }
        let base = at(8, 0, 0);
        let feed = Arc::new(SplitFeed {
            hist_calls: AtomicUsize::new(0),
            float_calls: AtomicUsize::new(0),
            t: base,
        });
        let src = Sources {
            market_wide: vec![feed.clone()],
            sweep: None,
            prints: feed.clone(),
            history: feed.clone(),
            float: feed.clone(),
            news: feed.clone(),
            instrument: None,
            overnight: None,
        };
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let g = |now: DateTime<Utc>| Given {
            now,
            settings: &s,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let mut st = State::default();
        tick(&src, &mut st, &g(base));
        assert_eq!(feed.hist_calls.load(SeqCst), 0);
        assert_eq!(feed.float_calls.load(SeqCst), 0);

        let inflight = BTreeSet::new();
        let batch = pick_enrichment_batch(&st, &g(base), false, &inflight);
        assert!(!batch.is_empty());
        assert!(batch.backlog >= 2);
        st.syms.insert("SLOW".into(), Sym::default());
        let waited = ["GONE".to_string(), "SLOW".to_string()];
        let first = Given {
            extra: &waited,
            ..g(base)
        };
        let mut busy = BTreeSet::new();
        let slow = pick_enrichment_batch(&st, &first, false, &busy).keys();
        assert_eq!(slow, [("SLOW".into(), "day"), ("SLOW".into(), "float")]);
        busy.extend(slow);
        let rest = pick_enrichment_batch(&st, &first, false, &busy).keys();
        assert_eq!(rest, batch.keys(), "each is read once");
        st.syms.remove("SLOW");

        let patches = run_enrichment_batch(&src, &batch, calendar::scanner_day(base), base);
        assert_eq!(feed.hist_calls.load(SeqCst), 1);
        assert_eq!(feed.float_calls.load(SeqCst), 1);

        // Simulate a newer live print arriving before the enrichment patch lands.
        let newer = base + Duration::seconds(15);
        take_print(&mut st, pr("FAST", 45.0, 500_000.0, newer));
        apply_enrichment_patches(&mut st, patches, calendar::scanner_day(base));

        let sym = &st.syms["FAST"];
        assert_eq!(sym.print.as_ref().unwrap().volume, Some(500_000.0));
        assert!(sym.day.is_some());
        assert_eq!(
            sym.float.as_ref().unwrap().float.map(|(v, _)| v),
            Some(4_500_000.0)
        );
    }

    #[test]
    fn one_minute_candles_go_to_the_name_that_waited_longest() {
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let now = at(10, 0, 0);
        let today = calendar::scanner_day(now);
        let mut st = State {
            day: Some(today),
            ..Default::default()
        };
        let ago = |s: i64| Some(now - Duration::seconds(s));
        for (sym, change, tried) in [
            ("TOPP", 90.0, ago(65)),
            ("MIDD", 60.0, ago(200)),
            ("LOWW", 30.0, None),
        ] {
            st.syms.insert(
                sym.into(),
                Sym {
                    print: Some(pr(sym, change, 1e6, now)),
                    history_tried: (Some(today), Some(today)),
                    float_tried: Some(today),
                    minute_tried: tried,
                    ..Default::default()
                },
            );
        }
        let g = given(&s, now);
        let mut busy = BTreeSet::new();
        for want in ["LOWW", "MIDD", "TOPP"] {
            let next = pick_enrichment_batch(&st, &g, false, &busy).keys();
            assert_eq!(next, [(want.to_string(), "minute")]);
            busy.extend(next);
        }
    }

    #[test]
    fn a_failed_history_or_float_read_is_tried_again_after_a_few_minutes() {
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let start = at(7, 0, 0);
        let today = calendar::scanner_day(start);
        let mut st = State {
            day: Some(today),
            ..Default::default()
        };
        let abcd = Sym {
            print: Some(pr("ABCD", 38.4, 4.21e6, start)),
            ..Default::default()
        };
        st.syms.insert("ABCD".into(), abcd);
        let patch = |now: DateTime<Utc>, payload| EnrichmentPatch {
            day: today,
            now,
            sym: "ABCD".into(),
            feed_name: "stand-in",
            payload,
        };
        let next = |st: &State, now: DateTime<Utc>| {
            let b = pick_enrichment_batch(st, &given(&s, now), false, &BTreeSet::new());
            let what: Vec<&str> = b.keys().iter().map(|k| k.1).collect();
            (what, b.backlog)
        };
        assert_eq!(next(&st, start), (vec!["day", "float"], 2));
        let mut now = start;
        for wait in [6, 11] {
            let no = || "no answer".to_string();
            let failed = vec![
                patch(now, EnrichmentPayload::Day(Err(no()))),
                patch(now, EnrichmentPayload::Bars(Err(no()))),
                patch(now, EnrichmentPayload::Float(Box::new(Err(no())))),
            ];
            apply_enrichment_patches(&mut st, failed, today);
            let soon = now + Duration::minutes(1);
            assert_eq!(next(&st, soon), (vec!["minute"], 0), "not again at once");
            now += Duration::minutes(wait);
            assert_eq!(next(&st, now), (vec!["day", "float"], 2), "{now}");
        }
        let read = DayVolumes {
            days: vec![],
            candles: vec![],
            split_adjusted: None,
            source: "stand-in",
            tape: Tape::Whole,
            read_at: now,
        };
        apply_enrichment_patches(
            &mut st,
            vec![patch(now, EnrichmentPayload::Day(Ok(read)))],
            today,
        );
        assert_eq!(
            next(&st, now).0,
            ["bars", "float"],
            "an answer is for the day"
        );
        assert_eq!(next(&st, at(15, 0, 0)).0, ["bars", "float"]);
    }

    #[test]
    fn parallel_market_wide_discovery_preserves_feed_order() {
        struct NamedWide {
            name: &'static str,
            rank: u32,
            delay_ms: u64,
        }
        impl Feed for NamedWide {
            fn name(&self) -> &'static str {
                self.name
            }
            fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
                std::thread::sleep(std::time::Duration::from_millis(self.delay_ms));
                Ok(vec![Found {
                    symbol: "SAME".into(),
                    feed: self.name,
                    rank: Some(self.rank),
                    at: now,
                    print: None,
                }])
            }
        }
        struct Empty;
        impl Feed for Empty {
            fn name(&self) -> &'static str {
                "empty"
            }
        }
        let empty = Arc::new(Empty);
        let src = Sources {
            market_wide: vec![
                Arc::new(NamedWide {
                    name: "first",
                    rank: 1,
                    delay_ms: 25,
                }),
                Arc::new(NamedWide {
                    name: "second",
                    rank: 2,
                    delay_ms: 1,
                }),
            ],
            sweep: None,
            prints: empty.clone(),
            history: empty.clone(),
            float: empty.clone(),
            news: empty,
            instrument: None,
            overnight: None,
        };
        let s = Settings {
            on: true,
            ..Default::default()
        };
        let base = at(8, 0, 0);
        let g = Given {
            now: base,
            settings: &s,
            extra: &[],
            excluded: &|_| None,
            manual: &|_| None,
            news_asked: &|_| None,
            former_momo: &|_| None,
            fade_history: &|_| None,
        };
        let mut st = State::default();
        tick(&src, &mut st, &g);
        let sym = &st.syms["SAME"];
        assert!(sym.found_by.contains("first"));
        assert!(sym.found_by.contains("second"));
        // Second feed overwrites first feed's rank deterministically even though first finished later.
        assert_eq!(sym.rank, Some(2));
    }

    /// How the three sources answer in a counted quarter of an hour.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Answers {
        All,
        /// Schwab gives eight reads a minute and refuses the rest.
        SchwabPaced,
        SchwabOut,
        /// Schwab is out and Webull does not know one name in ten.
        WebullPart,
        OnlyAlpaca,
    }

    const COUNTED: usize = 1_500;

    fn counted_name(i: usize) -> String {
        let l = |n: usize| char::from(b'A' + (n % 26) as u8);
        [l(i / 676), l(i / 26), l(i), 'Q'].iter().collect()
    }

    type Requests = Arc<Mutex<Vec<(DateTime<Utc>, Vec<String>)>>>;

    fn counted_source(
        asked: Requests,
        start: DateTime<Utc>,
        answer: impl Fn(&str) -> bool + Send + Sync + 'static,
        a_minute: usize,
    ) -> Arc<dyn Feed> {
        let no = |w: &str| -> String { w.into() };
        Arc::new(super::super::sources::WebullScannerFeed::new(
            Arc::new(move |names: &[String], now, _| {
                let minute = |t: DateTime<Utc>| (t - start).num_minutes();
                let mut a = asked.lock().unwrap();
                let before = a.iter().filter(|x| minute(x.0) == minute(now)).count();
                assert!(names.len() <= 50, "one request");
                a.push((now, names.to_vec()));
                if before >= a_minute {
                    return Err("the scanner gives way".into());
                }
                Ok(names
                    .iter()
                    .filter(|n| answer(n))
                    .map(|n| {
                        let i = (0..COUNTED).find(|i| counted_name(*i) == **n).unwrap_or(0);
                        let up = if i % 15 == 0 {
                            10.0 + (i % 50) as f64
                        } else {
                            (i % 9) as f64
                        };
                        let mut p = pr(n, up, 1e6, now);
                        // One in seven stands with a wide spread, one in eleven under $2.
                        if i % 7 == 0 {
                            p.bid = Some(5.0);
                        }
                        if i % 11 == 0 {
                            p.last = Some(1.4);
                            p.prev_close = Some(1.4 / (1.0 + up / 100.0));
                        }
                        p
                    })
                    .collect())
            }),
            Arc::new(move |_: &str, _, _| Err(no("not asked"))),
            Arc::new(move |_: &str, _, _| Err(no("not asked"))),
            Arc::new(move |_: &str, _, _| Err(no("not asked"))),
        ))
    }

    /// Requests per minute at Schwab, Webull and Alpaca, the names never answered, and the
    /// longest wait in seconds of a stock up 10%.
    fn counted(how: Answers) -> ([Vec<usize>; 3], usize, i64) {
        const MINUTES: i64 = 15;
        let start = at(10, 0, 0);
        let asked: [Requests; 3] = Default::default();
        let schwab = counted_source(
            asked[0].clone(),
            start,
            |_| true,
            match how {
                Answers::All => 1_000,
                Answers::SchwabPaced => 8,
                _ => 0,
            },
        );
        let webull = counted_source(
            asked[1].clone(),
            start,
            move |n| {
                how != Answers::WebullPart
                    || !n.starts_with(['C', 'F', 'K']) && n.as_bytes()[2] % 10 != 5
            },
            if how == Answers::OnlyAlpaca { 0 } else { 1_000 },
        );
        let alpaca = counted_source(asked[2].clone(), start, |_| true, 1_000);
        let reads: Arc<dyn Feed> = Arc::new(super::super::sources::FallbackFeed::new(
            schwab,
            vec![webull, alpaca],
        ));
        struct Lists;
        impl Feed for Lists {
            fn name(&self) -> &'static str {
                "lists"
            }
            fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
                Ok((0..COUNTED)
                    .filter(|i| i % 15 == 0)
                    .take(60)
                    .map(|i| Found {
                        symbol: counted_name(i),
                        feed: "lists",
                        rank: None,
                        at: now,
                        print: None,
                    })
                    .collect())
            }
        }
        let none = Arc::new(Lists);
        let src = Sources {
            market_wide: vec![none.clone()],
            sweep: Some(reads.clone()),
            prints: reads,
            history: none.clone(),
            float: none.clone(),
            news: none,
            instrument: None,
            overnight: None,
        };
        let mut st = State {
            day: Some(calendar::scanner_day(start)),
            ..Default::default()
        };
        for i in 0..COUNTED {
            st.syms
                .entry(counted_name(i))
                .or_default()
                .found_by
                .insert("lists");
        }
        let s = Settings {
            on: true,
            ..Settings::default()
        };
        let mut read_at: BTreeMap<String, DateTime<Utc>> = BTreeMap::new();
        let mut longest = 0;
        for i in 0..MINUTES * 12 {
            let now = start + Duration::seconds(i * 5);
            tick(&src, &mut st, &given(&s, now));
            for (k, x) in &st.syms {
                if let Some(p) = &x.print {
                    read_at.insert(k.clone(), p.read_at);
                }
            }
            // In the first six minutes the movers are still being found.
            for m in (0..COUNTED).step_by(15).filter(|_| i >= 72) {
                let was = read_at.get(&counted_name(m)).copied().unwrap_or(start);
                longest = longest.max((now - was).num_seconds());
            }
        }
        let a_minute = |a: &Requests| {
            let a = a.lock().unwrap();
            (0..MINUTES)
                .map(|m| {
                    a.iter()
                        .filter(|x| (x.0 - start).num_minutes() == m)
                        .count()
                })
                .collect()
        };
        (
            [
                a_minute(&asked[0]),
                a_minute(&asked[1]),
                a_minute(&asked[2]),
            ],
            COUNTED - read_at.len(),
            longest,
        )
    }

    #[test]
    fn the_reads_cost_no_more_requests_and_every_name_gets_its_turn() {
        for (how, requests, at_most) in [
            (Answers::All, [12, 0, 0], 60),
            (Answers::SchwabPaced, [12, 4, 0], 60),
            (Answers::SchwabOut, [12, 12, 0], 60),
            (Answers::WebullPart, [12, 12, 6], 60),
            (Answers::OnlyAlpaca, [12, 12, 12], 60),
        ] {
            let (n, never, longest) = counted(how);
            eprintln!("COUNT {how:?} {n:?} never {never} longest {longest}");
            for (n, most) in n.iter().zip(requests) {
                assert!(n.iter().all(|x| *x <= most), "{how:?} {n:?}");
            }
            if how != Answers::WebullPart {
                assert_eq!(never, 0, "{how:?}");
                assert!(longest <= at_most, "{how:?} {longest}");
            }
        }
    }

    /// Answers every name, or refuses, and keeps what it was asked.
    #[derive(Default)]
    struct Door {
        shut: std::sync::atomic::AtomicBool,
        asked: Mutex<Vec<Vec<String>>>,
    }

    impl Feed for Door {
        fn name(&self) -> &'static str {
            "stand-in"
        }
        fn set_universe(&self, s: &[String]) {
            self.asked.lock().unwrap().push(s.to_vec());
        }
        fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
            if self.shut.load(SeqCst) {
                return Err("gives way".into());
            }
            let names = self.asked.lock().unwrap().last().cloned();
            let found = |s: String| Found {
                print: Some(pr(&s, 3.0, 1e5, now)),
                symbol: s,
                feed: "stand-in",
                rank: None,
                at: now,
            };
            Ok(names.unwrap_or_default().into_iter().map(found).collect())
        }
        fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
            self.asked.lock().unwrap().push(symbols.to_vec());
            if self.shut.load(SeqCst) {
                return Err("gives way".into());
            }
            Ok(symbols.iter().map(|s| pr(s, 3.0, 1e5, now)).collect())
        }
    }

    #[test]
    fn a_refused_read_is_no_read_and_after_three_the_next_names_get_their_turn() {
        let s = Settings::default();
        let door = Door::default();
        let now = at(10, 0, 0);
        let mut st = State::default();
        for i in 0..80 {
            st.syms.entry(format!("A{i:02}")).or_default();
        }
        door.shut.store(true, SeqCst);
        for i in 0..4 {
            let now = now + Duration::seconds(i * 10);
            run_sweep(&door, &mut st, &given(&s, now), now);
        }
        let asked = std::mem::take(&mut *door.asked.lock().unwrap());
        assert!(asked[0] == asked[1] && asked[1] == asked[2]);
        assert!(asked[3].contains(&"A79".to_string()));
        door.shut.store(false, SeqCst);
        let later = now + Duration::seconds(50);
        let watched = ["ZZZZ".to_string()];
        let g = Given {
            extra: &watched,
            ..given(&s, later)
        };
        run_sweep(&door, &mut st, &g, later);
        let asked = door.asked.lock().unwrap().last().cloned().unwrap();
        assert!(asked.contains(&"ZZZZ".to_string()), "a watched name too");
        assert_eq!(st.asked["ZZZZ"].at, Some(later));

        // A new name the short read was refused for is still new.
        let mut st = State::default();
        st.fresh.insert("NEWX".into(), now);
        st.syms
            .entry("NEWX".into())
            .or_default()
            .found_by
            .insert("l");
        let door = Arc::new(Door::default());
        let src = Sources {
            market_wide: vec![],
            sweep: None,
            prints: door.clone(),
            history: door.clone(),
            float: door.clone(),
            news: door.clone(),
            instrument: None,
            overnight: None,
        };
        let on = Settings {
            on: true,
            ..Settings::default()
        };
        st.day = Some(calendar::scanner_day(now));
        door.shut.store(true, SeqCst);
        tick(&src, &mut st, &given(&on, now));
        assert!(st.fresh.contains_key("NEWX"));
        door.shut.store(false, SeqCst);
        tick(&src, &mut st, &given(&on, now + Duration::seconds(10)));
        assert!(st.fresh.is_empty() && st.syms["NEWX"].print.is_some());
    }

    #[test]
    fn a_wide_spread_or_a_price_outside_the_preset_does_not_stop_the_reading() {
        let s = Settings::default();
        let now = at(10, 0, 0);
        let mut st = State::default();
        let mut put = |sym: &str, up: f64, bid: f64, last: f64| {
            let mut p = pr(sym, up, 1e6, now);
            (p.bid, p.last) = (Some(bid), Some(last));
            st.syms.entry(sym.into()).or_default().print = Some(p);
            let known = Asked {
                at: Some(now),
                known: true,
                ..Default::default()
            };
            st.asked.insert(sym.into(), known);
        };
        for i in 0..40 {
            put(&format!("IN{i:02}"), 60.0 - f64::from(i), 6.40, 6.42);
        }
        put("WIDE", 204.0, 5.00, 6.42);
        put("CHEAP", 180.0, 1.39, 1.40);
        let g = given(&s, now);
        let short = short_list_for(&st, &s, None, &|_| None);
        assert!(!short.contains(&"WIDE".to_string()));
        let also = filling(&st, &g, &short);
        assert_eq!(also[..2], ["WIDE", "CHEAP"]);
        assert_eq!(short.len() + also.len(), 42, "all of them, in one request");
    }

    #[test]
    fn an_older_trade_never_replaces_a_newer_one() {
        let now = at(10, 0, 0);
        let mut st = State::default();
        let mut p = pr("ABCD", 25.0, 4e5, now);
        (p.last, p.prev_close, p.source) = (Some(5.0), Some(4.0), "Schwab");
        take_print(&mut st, p.clone());
        p.print_at = Some(now - Duration::minutes(3));
        p.read_at = now + Duration::seconds(10);
        (p.last, p.volume, p.source) = (Some(4.2), Some(5e5), "Webull");
        take_print(&mut st, p.clone());
        let s = &st.syms["ABCD"];
        let held = s.print.as_ref().unwrap();
        assert_eq!((held.last, held.print_at), (Some(5.0), Some(now)));
        assert_eq!((held.volume, held.change_pct), (Some(5e5), Some(25.0)));
        assert_eq!(s.price_source, Some("Schwab"));

        // One without a price leaves the price; a trade time ahead of the clock says nothing.
        p.last = None;
        take_print(&mut st, p.clone());
        assert_eq!(st.syms["ABCD"].print.as_ref().unwrap().last, Some(5.0));
        let s = st.syms.get_mut("ABCD").unwrap();
        s.print.as_mut().unwrap().print_at = Some(now + Duration::hours(2));
        p.last = Some(4.4);
        take_print(&mut st, p);
        assert_eq!(st.syms["ABCD"].print.as_ref().unwrap().last, Some(4.4));
    }

    #[test]
    fn a_newer_price_from_a_market_list_is_taken_and_the_rest_of_the_read_stands() {
        let now = at(10, 0, 0);
        let mut st = State::default();
        let mut p = pr("ABCD", 25.0, 4e5, now);
        (p.last, p.prev_close) = (Some(5.0), Some(4.0));
        take_print(&mut st, p);
        let mut l = pr("ABCD", 50.0, 0.0, now + Duration::minutes(4));
        (l.last, l.bid, l.ask, l.volume) = (Some(6.0), None, None, None);
        (l.print_at, l.source) = (None, "Alpaca movers");
        let s = st.syms.get_mut("ABCD").unwrap();
        take_list_price(s, l.clone(), now - Duration::minutes(1));
        assert_eq!(s.print.as_ref().unwrap().last, Some(5.0), "an older list");
        let listed_at = now + Duration::minutes(3);
        take_list_price(s, l, listed_at);
        let held = s.print.as_ref().unwrap();
        assert_eq!((held.last, held.change_pct), (Some(6.0), Some(50.0)));
        assert_eq!((held.bid, held.volume), (Some(6.40), Some(4e5)));
        assert_eq!(held.print_at, Some(listed_at));
        assert_eq!(s.price_source, Some("Alpaca movers"));
        assert_eq!(s.volume_held, Some(("stand-in", now)));
    }

    #[test]
    fn the_night_keeps_the_close_the_day_began_with_and_knows_the_days_own() {
        let eve = at(18, 0, 0);
        let mut st = State::default();
        let mut p = pr("ABCD", 0.0, 1e6, eve);
        (p.last, p.prev_close, p.regular_last) = (Some(9.2), Some(4.7), Some(9.0));
        take_print(&mut st, p.clone());
        assert_eq!(close_of_the_day(&st.syms["ABCD"], eve), Some(9.0));
        // From half past three the quote measures from the day just ended.
        let night = at(3, 45, 0) + Duration::days(1);
        (p.read_at, p.print_at) = (night, Some(night));
        (p.last, p.prev_close, p.change_pct) = (Some(9.1), Some(9.0), Some(1.1));
        take_print(&mut st, p);
        let held = st.syms["ABCD"].print.as_ref().unwrap();
        assert_eq!(held.prev_close, Some(4.7));
        assert!((held.change_pct.unwrap() - (9.1 / 4.7 - 1.0) * 100.0).abs() < 1e-9);

        // Read while the session still ran, the last price is not its close; the last candle is.
        let mut s = Sym {
            day_close: Some((8.0, at(14, 0, 0))),
            ..Default::default()
        };
        assert_eq!(close_of_the_day(&s, night), None);
        let candle = |at, close| crate::scanner::feed::CandleBar {
            at,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        };
        let mut bars = BarVolumes {
            bars: vec![],
            candles: vec![
                candle(at(15, 50, 0), 8.8),
                candle(at(15, 55, 0), 9.0),
                candle(at(16, 0, 0), 9.4),
            ],
            minutes: 5,
            source: "t",
            tape: Tape::Whole,
            read_at: at(17, 0, 0),
        };
        s.bars = Some(bars.clone());
        assert_eq!(close_of_the_day(&s, night), Some(9.0));
        bars.tape = Tape::OneExchange;
        s.bars = Some(bars);
        assert_eq!(close_of_the_day(&s, night), None);
    }
}
