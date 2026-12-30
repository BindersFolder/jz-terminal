use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use alerts::Messenger;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use engine::{OrderPort, calendar};
use hod_core::{
    CollapsedAlert, CollapsedReversalAlert, NewsCatalyst, NewsFreshness, OhlcBar, PatternHit,
    RankedScannerKind, ReversalIndicators, ReversalInput, ReversalTracker, ScannerConfig,
    ScannerEngine, StrategyKind, SymbolReference, SymbolSnapshot, TradeTick,
    detect_latest_patterns,
};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use super::engine as sc_engine;
use super::feed::{DayVolumes, Print};
use super::pillars::{PRINT_STALE_AFTER, is_premarket_ny};
use super::wide::{ALPACA_MOVERS, SCHWAB_MOVERS, WEBULL_GAINERS};
use crate::{Answer, ApiError, App, Inner};

const MAX_HOD_ALERTS: usize = 1000;
const RANKED_LIMIT: usize = 100;
/// Rows kept for a page slow to take them; one further behind asks for the whole list.
const LIVE_CAP: usize = 64;
/// The light goes amber past this: prices are read every 10 seconds, and a page asks every 5 to 15.
const SLOW_AFTER: Duration = Duration::seconds(40);
/// The light goes red past this in regular hours; before and after them trades are thinner.
const LOST_AFTER: Duration = Duration::seconds(120);
/// The light goes amber too when the scanner has read no price for its list for this long, though
/// live ones still tick for the stocks it has.
const READ_LATE_AFTER: Duration = Duration::seconds(60);
/// And when no list of movers has answered for this long: prices go on, but new stocks then come
/// only from the news and the watchlists.
const MOVERS_LATE_AFTER: Duration = Duration::minutes(5);
/// The lists of the market's movers.
pub(super) const MOVER_LISTS: [&str; 3] = [ALPACA_MOVERS, SCHWAB_MOVERS, WEBULL_GAINERS];

/// Trading days in the two weeks of the Continuation list.
const TWO_WEEKS: usize = 10;

/// True when the listing exchange is OTC / pink sheets.
fn is_otc_exchange(raw: Option<&str>) -> bool {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let u = s.to_ascii_uppercase();
    u.contains("OTC")
        || u.contains("PINK")
        || u.contains("GREY")
        || u.contains("EXPERT")
        || matches!(
            u.as_str(),
            "PINX" | "PK" | "OTCM" | "OTCB" | "OTCQ" | "OTCG"
        )
}

/// The day's high as its source gives it, once the regular session has traded: before that some
/// sources still give yesterday's.
fn day_high(print: &Print, today: NaiveDate) -> Option<f64> {
    let at = print.print_at?;
    let ours = calendar::scanner_day(at) == today && !is_premarket_ny(at);
    print.high.filter(|h| ours && h.is_finite())
}

/// The move in percent since the close ten trading days ago; 0 while that is not known.
fn two_week_move(day: Option<&DayVolumes>, price: f64, today: NaiveDate) -> f64 {
    let mut closes: Vec<_> = day
        .iter()
        .flat_map(|d| &d.candles)
        .filter(|c| c.date < today && c.close.is_finite() && c.close > 0.0)
        .map(|c| (c.date, c.close))
        .collect();
    closes.sort_by_key(|(date, _)| *date);
    let then = closes.len().checked_sub(TWO_WEEKS).map(|i| closes[i].1);
    then.map_or(0.0, |then| (price / then - 1.0) * 100.0)
}

#[derive(Debug, Clone)]
struct ReversalSymMeta {
    prev_close: f64,
    float_shares: Option<u64>,
    short_interest: Option<u64>,
    relative_volume_daily: Option<f64>,
    relative_volume_5m_pct: Option<f64>,
    is_otc: bool,
    news: Option<NewsCatalyst>,
    news_freshness: NewsFreshness,
}

pub struct HodState {
    engine: ScannerEngine,
    day: Option<NaiveDate>,
    prev_vol: BTreeMap<String, u64>,
    alerts: VecDeque<CollapsedAlert>,
    reversals: VecDeque<CollapsedReversalAlert>,
    reversal_tracker: ReversalTracker,
    reversal_meta: BTreeMap<String, ReversalSymMeta>,
    patterns_by_symbol: BTreeMap<String, Vec<PatternHit>>,
    jz_by_symbol: BTreeMap<String, Value>,
    updated_at: Option<DateTime<Utc>>,
    cached_snap: Option<(bool, Arc<Value>)>,
    /// Alert ids start again with each run: the program's start and each new day.
    run: i64,
    /// Counts the rows of this run, so a page sees when it missed one.
    seq: u64,
    live: broadcast::Sender<Arc<str>>,
    /// The time of the newest price itself, not of its reading.
    data_at: Option<DateTime<Utc>>,
    /// When the scanner last read a price for its list; a live tick is not a read.
    read_at: Option<DateTime<Utc>>,
    /// When a list of movers last answered, or was first asked when none has yet.
    movers_at: Option<DateTime<Utc>>,
}

impl Default for HodState {
    fn default() -> Self {
        Self::new()
    }
}

impl HodState {
    pub fn new() -> Self {
        Self {
            engine: ScannerEngine::new(ScannerConfig::default()),
            day: None,
            prev_vol: BTreeMap::new(),
            alerts: VecDeque::new(),
            reversals: VecDeque::new(),
            reversal_tracker: ReversalTracker::new(),
            reversal_meta: BTreeMap::new(),
            patterns_by_symbol: BTreeMap::new(),
            jz_by_symbol: BTreeMap::new(),
            updated_at: None,
            cached_snap: None,
            run: Utc::now().timestamp_millis(),
            seq: 0,
            live: broadcast::channel(LIVE_CAP).0,
            data_at: None,
            read_at: None,
            movers_at: None,
        }
    }

    /// The stocks with an alert at `since` or later.
    pub fn alerted_since(&self, since: DateTime<Utc>) -> Vec<String> {
        let since = u64::try_from(since.timestamp_millis()).unwrap_or(0);
        self.alerts
            .iter()
            .filter(|a| a.latest.timestamp_ms >= since)
            .map(|a| a.latest.symbol.clone())
            .collect()
    }

    /// Each new row as it comes, and a word when the kept alerts have a new one.
    pub fn listen(&self) -> broadcast::Receiver<Arc<str>> {
        self.live.subscribe()
    }

    pub fn tell_kept(&self) {
        let _ = self.live.send(r#"{"kept":true}"#.into());
    }

    /// Puts a row on top, in place of its burst's last one, and sends it to every page.
    fn put(&mut self, ev: CollapsedAlert) {
        if ev.is_group_update
            && let Some(idx) = self.alerts.iter().position(|a| a.group_id == ev.group_id)
        {
            self.alerts.remove(idx);
        }
        self.seq += 1;
        if self.live.receiver_count() > 0 {
            let row = json!({
                "run": self.run,
                "seq": self.seq,
                "alert": ev,
                "jz": self.jz_by_symbol.get(&ev.latest.symbol),
            });
            let _ = self.live.send(row.to_string().into());
        }
        self.alerts.push_front(ev);
        self.alerts.truncate(MAX_HOD_ALERTS);
    }

    /// Puts a reversal row on top, replacing its burst's last one, and sends it to every page.
    fn put_reversal(&mut self, ev: CollapsedReversalAlert) {
        if ev.is_group_update
            && let Some(idx) = self
                .reversals
                .iter()
                .position(|a| a.group_id == ev.group_id)
        {
            self.reversals.remove(idx);
        }
        self.seq += 1;
        if self.live.receiver_count() > 0 {
            let row = json!({
                "run": self.run,
                "seq": self.seq,
                "reversal": ev,
                "jz": self.jz_by_symbol.get(&ev.latest.symbol),
            });
            let _ = self.live.send(row.to_string().into());
        }
        self.reversals.push_front(ev);
        self.reversals.truncate(MAX_HOD_ALERTS);
    }

    /// A price is no newer than when it was heard: a time ahead of that would hold the light
    /// green. One far ahead is a bad one.
    fn note_price_time(&mut self, at: DateTime<Utc>, heard: DateTime<Utc>) {
        if at <= heard + SLOW_AFTER {
            self.data_at = self.data_at.max(Some(at.min(heard)));
        }
    }

    /// What the light in the scanner's header goes by. The page keeps the age itself, so it
    /// turns amber and red when nothing more comes from here.
    /// The newest price that was also read, or the day's opening at 4 AM. None while the market is
    /// closed, before and after hours included.
    pub fn price_at(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        if !matches!(
            calendar::session_phase(now),
            calendar::Phase::Pre | calendar::Phase::Regular | calendar::Phase::Post
        ) {
            return None;
        }
        let opened = calendar::ny_time(calendar::ny(now).0, 4, 0);
        let newest = self.data_at.zip(self.read_at).map(|(d, r)| d.min(r));
        Some(newest.map_or(opened, |t| t.max(opened)))
    }

    pub fn light(&self, now: DateTime<Utc>, on: bool) -> Value {
        let (day, _) = calendar::ny(now);
        let start = |d| calendar::ny_time(d, 4, 0);
        let phase = calendar::session_phase(now);
        let open = matches!(
            phase,
            calendar::Phase::Pre | calendar::Phase::Regular | calendar::Phase::Post
        );
        let turns_at = if open {
            let end = calendar::after_hours_end(day);
            Some(calendar::ny_time(day, end.hour(), end.minute()))
        } else if calendar::is_trading_day(day) && now < start(day) {
            Some(start(day))
        } else {
            calendar::next_trading_day(day).map(start)
        };
        let lost = if phase == calendar::Phase::Regular {
            LOST_AFTER
        } else {
            PRINT_STALE_AFTER
        };
        let ms = |t: DateTime<Utc>| t.timestamp_millis();
        json!({
            "now": ms(now),
            "on": on,
            "open": open,
            "opened_at": open.then(|| ms(start(day))),
            "started_at": (self.run <= ms(now)).then_some(self.run),
            "turns_at": turns_at.map(ms),
            "data_at": self.data_at.map(ms),
            "read_at": self.read_at.map(ms),
            "movers_at": self.movers_at.map(ms),
            "slow_s": SLOW_AFTER.num_seconds(),
            "lost_s": lost.num_seconds(),
            "read_late_s": READ_LATE_AFTER.num_seconds(),
            "movers_late_s": MOVERS_LATE_AFTER.num_seconds(),
        })
    }

    pub fn ingest_table(&mut self, table: &Value, st: &sc_engine::State, now: DateTime<Utc>) {
        if st.day.is_some() && st.day != self.day {
            self.engine = ScannerEngine::new(ScannerConfig::default());
            self.prev_vol.clear();
            self.alerts.clear();
            self.reversals.clear();
            self.reversal_tracker.clear();
            self.reversal_meta.clear();
            self.patterns_by_symbol.clear();
            self.jz_by_symbol.clear();
            self.day = st.day;
            self.run = now.timestamp_millis().max(self.run + 1);
            self.seq = 0;
        }
        for p in st.syms.values().filter_map(|s| s.print.as_ref()) {
            self.read_at = self.read_at.max(Some(p.read_at));
            if let Some(at) = p.print_at {
                self.note_price_time(at, p.read_at);
            }
        }
        let lists: Vec<_> = MOVER_LISTS.iter().filter_map(|n| st.feeds.get(n)).collect();
        let answered = lists.iter().filter_map(|w| w.last_ok).max();
        self.movers_at = self.movers_at.max(answered);
        if self.movers_at.is_none() && !lists.is_empty() {
            self.movers_at = Some(now);
        }

        let Some(rows) = table["rows"].as_array() else {
            return;
        };

        let mut row_by_sym: BTreeMap<&str, &Value> = BTreeMap::new();
        self.jz_by_symbol.clear();
        for row in rows {
            let Some(sym) = row["symbol"].as_str() else {
                continue;
            };
            row_by_sym.insert(sym, row);
            self.jz_by_symbol.insert(sym.to_string(), jz_row(sym, row));
        }

        let today = st.day.unwrap_or_else(|| calendar::scanner_day(now));

        for (sym, row) in row_by_sym {
            let Some(sym_state) = st.syms.get(sym) else {
                continue;
            };
            let Some(print) = sym_state.print.as_ref() else {
                continue;
            };
            let Some(price) = print.last.filter(|p| p.is_finite() && *p > 0.0) else {
                continue;
            };
            let Some(prev_close) = row["prev_close"]
                .as_f64()
                .or(print.prev_close)
                .filter(|v| v.is_finite() && *v > 0.0)
            else {
                continue;
            };

            let avg_daily_volume = row["avg_vol_20d"]
                .as_f64()
                .or_else(|| row["relvol_avg"].as_f64())
                .filter(|v| v.is_finite() && *v > 0.0);
            let float_shares = row["float"]["shares"]
                .as_f64()
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v as u64);

            let split = |k: &str| row["reverse_split"][k] == true;
            let recent_split = split("recent_5d") || split("check");
            let moving_2w_pct = if recent_split {
                0.0
            } else {
                two_week_move(sym_state.day.as_ref(), price, today)
            };
            let filings = sym_state.float.as_ref();
            let filings = filings.and_then(|f| f.corporate_actions.as_ref());

            let short_interest = row["short_interest"]
                .as_f64()
                .or_else(|| sym_state.float.as_ref().and_then(|f| f.short_interest))
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| v.round() as u64);
            let relative_volume = row["relvol"].as_f64().filter(|v| v.is_finite());
            let relative_volume_5m_pct = row["five_min_pct"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0);
            let day_low = row["day_low"]
                .as_f64()
                .or(print.low)
                .filter(|v| v.is_finite() && *v > 0.0);
            let is_otc = is_otc_exchange(
                print
                    .exchange
                    .as_deref()
                    .or_else(|| row["listing"]["exchange"]["label"].as_str()),
            );

            let reference = SymbolReference {
                symbol: sym.to_string(),
                prev_close,
                session_open: row["open"]
                    .as_f64()
                    .or(print.open)
                    .filter(|v| v.is_finite() && *v > 0.0),
                float_shares,
                short_interest,
                high_52w: row["week52_high"]
                    .as_f64()
                    .or(print.week52_high)
                    .filter(|v| v.is_finite() && *v > 0.0),
                relative_volume,
                avg_5m_volume: avg_daily_volume.map(|v| (v / 78.0).max(100.0)),
                moving_2w_pct,
                is_former_momo: row["is_former_momo"].as_bool() == Some(true),
                is_recent_reverse_split: recent_split,
                is_recent_ipo: filings.is_some_and(|c| c.recent_ipo.is_some()),
                day_low,
                is_otc,
                relative_volume_5m_pct,
                recent_vol_5m: sym_state.minute_bars.as_ref().map(|mb| {
                    let cutoff_5 = now - Duration::minutes(5);
                    mb.whole(now)
                        .into_iter()
                        .filter(|b| calendar::scanner_day(b.at) == today && b.at >= cutoff_5)
                        .map(|b| b.volume.max(0.0) as u64)
                        .sum()
                }),
                recent_vol_15m: sym_state.minute_bars.as_ref().map(|mb| {
                    let cutoff_15 = now - Duration::minutes(15);
                    mb.whole(now)
                        .into_iter()
                        .filter(|b| calendar::scanner_day(b.at) == today && b.at >= cutoff_15)
                        .map(|b| b.volume.max(0.0) as u64)
                        .sum()
                }),
                is_halted: row["halted"].as_bool() == Some(true),
            };

            if self.engine.upsert_reference(reference).is_err() {
                continue;
            }

            let news_catalyst = if row["news"]["state"].as_str() == Some("found")
                && let Some(headline) = row["news"]["headline"].as_str()
            {
                let published_at_ms = row["news"]["at"]
                    .as_str()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|t| t.timestamp_millis().max(0) as u64)
                    .unwrap_or_else(|| now.timestamp_millis().max(0) as u64);
                let cat = NewsCatalyst {
                    headline: headline.to_string(),
                    published_at_ms,
                    source: row["news"]["source"].as_str().unwrap_or("").to_string(),
                };
                let _ = self.engine.update_news(sym, cat.clone());
                Some(cat)
            } else {
                None
            };

            let cum_vol = print.whole_volume().map(|v| v as u64);
            let prev = self.prev_vol.get(sym).copied();
            let high = day_high(print, today).map_or(price, |h| h.max(price));
            let seeded = self
                .engine
                .seed_intraday_snapshot(sym, high, cum_vol.unwrap_or(0), price);
            let delta = match (seeded, cum_vol, prev) {
                (Ok(true), ..) | (_, None, _) => 0,
                (_, Some(v), Some(prev)) => v.saturating_sub(prev),
                (_, Some(v), None) => {
                    self.engine.raise_volume(sym, v);
                    0
                }
            };
            if let Some(v) = cum_vol.max(prev) {
                self.prev_vol.insert(sym.to_string(), v);
            }

            let timestamp_ms = print.print_at.unwrap_or(now).timestamp_millis().max(0) as u64;
            if let Ok(emitted) = self.engine.process_tick(&TradeTick {
                symbol: sym.to_string(),
                price,
                size: delta,
                timestamp_ms,
            }) {
                for ev in emitted {
                    self.put(ev);
                }
            }

            let m1_bars: Vec<OhlcBar> = sym_state
                .minute_bars
                .as_ref()
                .map(|mb| {
                    mb.whole(now)
                        .into_iter()
                        .filter(|b| calendar::scanner_day(b.at) == today)
                        .map(|b| OhlcBar {
                            at_secs: b.at.timestamp(),
                            open: b.open,
                            high: b.high,
                            low: b.low,
                            close: b.close,
                            volume: b.volume,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let m5_bars: Vec<OhlcBar> = sym_state
                .bars
                .as_ref()
                .filter(|bv| bv.minutes == 5)
                .map(|bv| {
                    bv.whole(now)
                        .into_iter()
                        .filter(|b| calendar::scanner_day(b.at) == today)
                        .map(|b| OhlcBar {
                            at_secs: b.at.timestamp(),
                            open: b.open,
                            high: b.high,
                            low: b.low,
                            close: b.close,
                            volume: b.volume,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let indicators = ReversalIndicators::from_bars(&m1_bars, &m5_bars);
            let pats = detect_latest_patterns(&m1_bars, &m5_bars, indicators.rsi_2m);
            if pats.is_empty() {
                self.patterns_by_symbol.remove(sym);
            } else {
                if let Some(jz) = self.jz_by_symbol.get_mut(sym) {
                    jz["patterns"] = json!(&pats);
                }
                self.patterns_by_symbol.insert(sym.to_string(), pats);
            }
            let news_freshness = classify_rev_news(news_catalyst.as_ref(), timestamp_ms);
            let change_from_close_pct = ((price - prev_close) / prev_close) * 100.0;
            let eff_vol = cum_vol.or(prev).unwrap_or(0);
            self.reversal_meta.insert(
                sym.to_string(),
                ReversalSymMeta {
                    prev_close,
                    float_shares,
                    short_interest,
                    relative_volume_daily: relative_volume,
                    relative_volume_5m_pct,
                    is_otc,
                    news: news_catalyst.clone(),
                    news_freshness,
                },
            );
            if let Some(rev) = self.reversal_tracker.evaluate(ReversalInput {
                symbol: sym,
                price,
                day_high: Some(high),
                day_low,
                volume: eff_vol,
                float_shares,
                short_interest,
                relative_volume_daily: relative_volume,
                relative_volume_5m_pct,
                change_from_close_pct,
                is_otc,
                indicators,
                news: news_catalyst,
                news_freshness,
                timestamp_ms,
            }) {
                self.put_reversal(rev);
            }
        }

        self.updated_at = Some(now);
        self.cached_snap = None;
    }

    /// `price_ms` is the price's own time; without one it counts as now, but not as fresh.
    pub fn ingest_ws_tick(
        &mut self,
        symbol: &str,
        price: f64,
        size: u64,
        price_ms: Option<i64>,
        now: DateTime<Utc>,
    ) -> usize {
        if !price.is_finite() || price <= 0.0 || !self.jz_by_symbol.contains_key(symbol) {
            return 0;
        }
        if let Some(at) = price_ms.and_then(DateTime::from_timestamp_millis) {
            self.note_price_time(at, now);
        }
        let timestamp_ms = price_ms.unwrap_or_else(|| now.timestamp_millis()).max(0) as u64;
        if let Some(known) = self.prev_vol.get_mut(symbol) {
            *known += size;
        }
        let mut count = 0usize;
        if let Ok(emitted) = self.engine.process_tick(&TradeTick {
            symbol: symbol.to_string(),
            price,
            size,
            timestamp_ms,
        }) {
            for ev in emitted {
                self.put(ev);
                count += 1;
            }
        }
        if let Some(meta) = self.reversal_meta.get(symbol).cloned() {
            let eff_vol = self.prev_vol.get(symbol).copied().unwrap_or(size);
            let indicators = self.reversal_tracker.indicators(symbol);
            let change_from_close_pct = ((price - meta.prev_close) / meta.prev_close) * 100.0;
            if let Some(rev) = self.reversal_tracker.evaluate(ReversalInput {
                symbol,
                price,
                day_high: None,
                day_low: None,
                volume: eff_vol,
                float_shares: meta.float_shares,
                short_interest: meta.short_interest,
                relative_volume_daily: meta.relative_volume_daily,
                relative_volume_5m_pct: meta.relative_volume_5m_pct,
                change_from_close_pct,
                is_otc: meta.is_otc,
                indicators,
                news: meta.news,
                news_freshness: meta.news_freshness,
                timestamp_ms,
            }) {
                self.put_reversal(rev);
                count += 1;
            }
        }
        self.updated_at = Some(now);
        self.cached_snap = None;
        count
    }

    pub fn snapshot_cached(&mut self, now: DateTime<Utc>, on: bool) -> Arc<Value> {
        if let Some((cached_on, snap)) = &self.cached_snap
            && *cached_on == on
        {
            return Arc::clone(snap);
        }
        let snap = Arc::new(self.snapshot(now, on));
        self.cached_snap = Some((on, Arc::clone(&snap)));
        snap
    }

    pub fn symbol_summary(&self, sym: &str) -> (Option<Value>, Vec<Value>) {
        let row = self.jz_by_symbol.get(sym).cloned();
        let alerts = self
            .alerts
            .iter()
            .filter(|a| a.latest.symbol.eq_ignore_ascii_case(sym))
            .take(5)
            .filter_map(|a| serde_json::to_value(a).ok())
            .collect();
        (row, alerts)
    }

    pub fn stats(&self) -> (usize, usize) {
        (self.engine.tracked_symbol_count(), self.alerts.len())
    }

    /// Active symbols per ranked scanner kind + detected candlestick patterns for the post-scanner paper bot.
    pub fn pattern_bot_candidates(
        &self,
        now: DateTime<Utc>,
        wanted_scanners: &[String],
    ) -> Vec<(String, String, Vec<PatternHit>)> {
        let now_ms = now.timestamp_millis().max(0) as u64;
        let mut out = Vec::new();
        for kind in RankedScannerKind::ALL {
            let Ok(kv) = serde_json::to_value(kind) else {
                continue;
            };
            let Some(key) = kv.as_str() else {
                continue;
            };
            if !wanted_scanners.iter().any(|w| w == key) {
                continue;
            }
            for row in self.engine.ranked_scan(kind, now_ms, 30) {
                if let Some(pats) = self.patterns_by_symbol.get(&row.symbol)
                    && !pats.is_empty()
                {
                    out.push((key.to_string(), row.symbol, pats.clone()));
                }
            }
        }
        out
    }

    pub fn snapshot(&self, now: DateTime<Utc>, on: bool) -> Value {
        let now_ms = now.timestamp_millis().max(0) as u64;
        let (ny_day, ny_time) = calendar::ny(now);
        let ny_min = ny_time.hour() * 60 + ny_time.minute();
        let weekday = chrono::Datelike::weekday(&ny_day);
        let market_active = !matches!(weekday, chrono::Weekday::Sat | chrono::Weekday::Sun)
            && (4 * 60..20 * 60).contains(&ny_min);

        let mut scanners = serde_json::Map::new();
        struct SurgeMeta {
            vol_5m: Option<u64>,
            avg_vol_5m: Option<f64>,
            avg_vol_15m: Option<f64>,
            vol_ratio_5m_15m: Option<f64>,
            vol_surge_2x: bool,
        }
        let mut surge_meta: BTreeMap<String, SurgeMeta> = BTreeMap::new();
        for kind in RankedScannerKind::ALL {
            let Ok(key_val) = serde_json::to_value(kind) else {
                continue;
            };
            let Some(key) = key_val.as_str() else {
                continue;
            };
            let rows: Vec<SymbolSnapshot> = self.engine.ranked_scan_live(
                kind,
                now_ms,
                RANKED_LIMIT,
                Some(ny_min),
                market_active,
            );
            for r in &rows {
                surge_meta.entry(r.symbol.clone()).or_insert(SurgeMeta {
                    vol_5m: r.vol_5m,
                    avg_vol_5m: r.avg_vol_5m,
                    avg_vol_15m: r.avg_vol_15m,
                    vol_ratio_5m_15m: r.vol_ratio_5m_15m,
                    vol_surge_2x: r.vol_surge_2x,
                });
            }
            scanners.insert(key.to_string(), json!(rows));
        }

        let mut jz_out = self.jz_by_symbol.clone();
        for (sym, m) in surge_meta {
            if let Some(obj) = jz_out.get_mut(&sym).and_then(|v| v.as_object_mut()) {
                obj.insert("vol_5m".into(), json!(m.vol_5m));
                obj.insert("avg_vol_5m".into(), json!(m.avg_vol_5m));
                obj.insert("avg_vol_15m".into(), json!(m.avg_vol_15m));
                obj.insert("vol_ratio_5m_15m".into(), json!(m.vol_ratio_5m_15m));
                obj.insert("vol_surge_2x".into(), json!(m.vol_surge_2x));
            }
        }

        let strategies: Vec<_> = StrategyKind::ALL.iter().map(|s| s.metadata()).collect();
        let ranked_meta: Vec<_> = RankedScannerKind::ALL
            .iter()
            .map(|k| k.metadata())
            .collect();

        json!({
            "on": on,
            "updated_at": self.updated_at,
            "day": self.day.map(|d| d.to_string()),
            "run": self.run,
            "seq": self.seq,
            "alerts": self.alerts,
            "reversals": self.reversals,
            "patterns_by_symbol": self.patterns_by_symbol,
            "scanners": scanners,
            "strategies": strategies,
            "ranked_meta": ranked_meta,
            "jz_by_symbol": jz_out,
            "stats": {
                "tracked_symbols": self.engine.tracked_symbol_count(),
                "alert_rows": self.alerts.len(),
                "reversal_rows": self.reversals.len(),
                "scanner_count": RankedScannerKind::ALL.len(),
            },
        })
    }
}

fn classify_rev_news(news: Option<&NewsCatalyst>, now_ms: u64) -> NewsFreshness {
    let Some(item) = news else {
        return NewsFreshness::None;
    };
    let age_secs = now_ms.saturating_sub(item.published_at_ms) / 1_000;
    if age_secs <= 1_800 {
        NewsFreshness::Breaking
    } else if age_secs <= 24 * 3_600 {
        NewsFreshness::SameDay
    } else {
        NewsFreshness::None
    }
}

/// What HOD keeps of one row of the scanner's table.
fn jz_row(sym: &str, row: &Value) -> Value {
    json!({
        "symbol": sym,
        "price": row["price"],
        "change_pct": row["change_pct"],
        "gap_pct": row["gap_pct"],
        "relvol": row["relvol"],
        "five_min_relvol": row["five_min_relvol"],
        "dollar_volume": row["dollar_volume"],
        "spread_pct": row["spread_pct"],
        "pm_vol_pct": row["pm_vol_pct"],
        "float": row["float"],
        "short_interest": row["short_interest"],
        "score": row["score"],
        "missing": row["missing"],
        "setup": row["setup"],
        "setup_pct": row["setup_pct"],
        "caution": row["caution"],
        "news_lane": row["news_lane"],
        "catalyst": row["catalyst"],
        "collapsed": row["collapsed"],
        "reverse_split": row["reverse_split"],
        "is_former_momo": row["is_former_momo"],
        "below_floor": row["below_floor"],
        "floor_reason": row["floor_reason"],
        "low_volume": row["low_volume"],
        "print_at": row["print_at"],
        "print_stale": row["print_stale"],
        "listing": row["listing"],
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn scanner_light(&self) -> Value {
        let on = self.scanner_settings().on;
        let now = self.host.now();
        let mut light = self.scanner.hod.lock().expect("hod").light(now, on);
        light["faults"] = self.scanner.guards.lock().expect("guards").faults();
        light
    }

    /// Looks whether the scanner's numbers can be right. It runs apart from the scanner's own
    /// step, so it also speaks when that one stands still.
    pub fn scanner_guard_step(&self, now: DateTime<Utc>) {
        let on = self.scanner_settings().on;
        let price_at = self.scanner.hod.lock().expect("hod").price_at(now);
        let table = self.scanner.table.lock().expect("scanner").clone();
        let said = {
            let st = self.scanner.state.lock().expect("scanner");
            let mut guards = self.scanner.guards.lock().expect("guards");
            guards.check(&super::guards::Seen {
                now,
                open: on && price_at.is_some(),
                price_at: price_at.unwrap_or(now),
                st: &st,
                table: table.as_deref(),
            })
        };
        for (key, words) in said.lines {
            let _ = crate::notices::note(self.store(), &key, &words, now.timestamp_millis());
        }
        for words in said.notes {
            eprintln!("scanner: {words}");
        }
    }

    /// Says to every page that a scanner alert was kept, so it reads them at once.
    pub fn scanner_kept(&self) {
        self.scanner.hod.lock().expect("hod").tell_kept();
    }

    /// A symbol's HOD row as an AI or an MCP client may have it: built again from the scanner's
    /// readings with screen-only news put aside. None once the readings are gone.
    pub(crate) fn hod_row_for_ai(&self, sym: &str) -> Option<Value> {
        let set = self.scanner_settings();
        let now = self.host.now();
        let (mut s, table_now) = {
            let st = self.scanner.state.lock().expect("scanner");
            (st.syms.get(sym)?.clone(), st.read_at.unwrap_or(now))
        };
        let news_now = now.max(table_now);
        let since = super::sources::news_since(news_now, set.news_hours);
        self.scanner_clean_sym(sym, &mut s, news_now, since);
        let th = set.preset.thresholds(&set.my_own);
        let row = self.with_clean_given(&set, table_now, news_now, |g| {
            sc_engine::row_json(sym, &s, g, &th)
        });
        Some(jz_row(sym, &row))
    }
}

/// Empty while it is not known.
fn known(v: Option<f64>) -> String {
    v.map_or(String::new(), |v| format!("{v:.2}"))
}

fn csv_cell(raw: &str) -> String {
    if raw.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw.to_string()
    }
}

pub fn build_csv(alerts: &VecDeque<CollapsedAlert>) -> String {
    let mut out = String::from(
        "timestamp_ms,time_et,symbol,strategy,matched_strategies,burst_count,burst_span_secs,price,volume,float_shares,relative_volume_daily,relative_volume_5m_pct,gap_pct,change_from_close_pct,news_freshness,headline\n",
    );
    for row in alerts {
        let ev = &row.latest;
        let dt = DateTime::<Utc>::from_timestamp_millis(ev.timestamp_ms as i64).unwrap_or_default();
        let (_, ny_t) = calendar::ny(dt);
        let time_et = format!(
            "{:02}:{:02}:{:02}",
            ny_t.hour(),
            ny_t.minute(),
            ny_t.second()
        );
        let matched = ev
            .matched_strategies
            .iter()
            .map(|s| s.short_label())
            .collect::<Vec<_>>()
            .join("|");
        let float_str = ev.float_shares.map(|f| f.to_string()).unwrap_or_default();
        let news_str = match ev.news_freshness {
            hod_core::NewsFreshness::Breaking => "breaking",
            hod_core::NewsFreshness::SameDay => "same_day",
            hod_core::NewsFreshness::None => "none",
        };
        let headline = ev.news.as_ref().map(|n| n.headline.as_str()).unwrap_or("");
        let line = format!(
            "{},{},{},{},{},{},{},{:.4},{},{},{},{},{:.2},{:.2},{},{}\n",
            ev.timestamp_ms,
            csv_cell(&time_et),
            csv_cell(&ev.symbol),
            csv_cell(&ev.strategy_name),
            csv_cell(&matched),
            row.burst_count,
            row.burst_span_secs,
            ev.price,
            ev.volume,
            csv_cell(&float_str),
            known(ev.relative_volume_daily),
            known(ev.relative_volume_5m_pct),
            ev.gap_pct,
            ev.change_from_close_pct,
            news_str,
            csv_cell(headline),
        );
        out.push_str(&line);
    }
    out
}

pub async fn view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let now = app.host.now();
    let on = app.scanner_settings().on;
    let faults = app.scanner.guards.lock().expect("guards").faults();
    let mut hod = app.scanner.hod.lock().expect("hod");
    let snap = hod.snapshot_cached(now, on);
    let mut light = hod.light(now, on);
    light["faults"] = faults;
    drop(hod);
    let mut v = (*snap).clone();
    v["light"] = light;
    Ok(Json(v))
}

pub async fn export_csv<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    app.require(&headers)?;
    let csv = {
        let hod = app.scanner.hod.lock().expect("hod");
        build_csv(&hod.alerts)
    };
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"hod-alerts.csv\"",
            ),
        ],
        csv,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::feed::{Print, Tape};

    #[test]
    fn ingest_table_seeds_jz_enrichment_and_triggers_hod_alert() {
        let mut hod = HodState::new();
        let day = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let t0 = DateTime::parse_from_rfc3339("2026-12-17T14:35:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut st = sc_engine::State {
            day: Some(day),
            ..Default::default()
        };

        let make_sym = |price: f64, vol: f64, at: DateTime<Utc>| sc_engine::Sym {
            print: Some(Print {
                symbol: "MOMO".into(),
                last: Some(price),
                bid: Some(price - 0.01),
                ask: Some(price + 0.01),
                prev_close: Some(4.0),
                change_pct: Some(((price - 4.0) / 4.0) * 100.0),
                volume: Some(vol),
                high: Some(price),
                low: Some(4.0),
                open: Some(4.1),
                week52_high: Some(9.0),
                week52_low: Some(1.5),
                regular_last: None,
                print_at: Some(at),
                realtime: Some(true),
                exchange: None,
                asset_sub_type: None,
                source: "test_feed",
                tape: Tape::Whole,
                read_at: at,
            }),
            ..Default::default()
        };

        st.syms.insert("MOMO".into(), make_sym(4.2, 800_000.0, t0));
        let table = |px: f64| {
            json!({
                "rows": [{
                    "symbol": "MOMO",
                    "price": px,
                    "prev_close": 4.0,
                    "open": 4.1,
                    "avg_vol_20d": 400_000.0,
                "relvol": 6.0,
                    "float": { "shares": 3_200_000.0 },
                    "is_former_momo": true,
                    "score": { "met": 5 },
                    "missing": [],
                    "setup": { "macd_ok": true },
                    "caution": { "flags": [] },
                    "news": { "state": "found", "headline": "Contract, \"big\" win", "source": "SEC", "at": "2026-12-17T14:30:00Z" },
                    "news_lane": { "lane": "fresh" },
                }]
            })
        };

        hod.ingest_table(&table(4.2), &st, t0);
        let t1 = t0 + chrono::Duration::seconds(2);
        st.syms
            .insert("MOMO".into(), make_sym(5.2, 1_300_000.0, t1));
        hod.ingest_table(&table(5.2), &st, t1);

        let snap = hod.snapshot(t1, true);
        assert_eq!(snap["jz_by_symbol"]["MOMO"]["score"]["met"], 5);
        assert!(!snap["alerts"].as_array().unwrap().is_empty());
        assert!(hod.alerted_since(t0).contains(&"MOMO".to_string()));
        assert!(hod.alerted_since(t1 + Duration::seconds(1)).is_empty());

        let csv = build_csv(&hod.alerts);
        assert!(csv.contains("MOMO"));
        assert!(csv.contains("\"Contract, \"\"big\"\" win\""));

        // Day reset clears alerts and resets state.
        let next_day = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let mut st_next = sc_engine::State {
            day: Some(next_day),
            ..Default::default()
        };
        st_next
            .syms
            .insert("MOMO".into(), make_sym(5.3, 10_000.0, t1));
        hod.ingest_table(&json!({ "rows": [] }), &st_next, t1);
        assert!(hod.alerts.is_empty());
    }

    #[test]
    fn a_kept_row_has_every_warning_the_ranked_row_has() {
        let row = json!({
            "listing": { "country": { "state": "known", "code": "KY", "high_risk": true } },
            "print_stale": true,
            "print_at": "2026-12-17T14:20:00Z",
            "below_floor": true,
            "floor_reason": "thin: $80k today",
            "low_volume": true,
        });
        let kept = jz_row("ABCD", &row);
        for k in row.as_object().unwrap().keys() {
            assert_eq!(kept[k], row[k], "{k}");
        }
    }

    #[test]
    fn snapshot_cached_reuses_arc_until_ingest_or_on_toggle() {
        let mut hod = HodState::new();
        let t0 = DateTime::parse_from_rfc3339("2026-12-17T14:35:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let a = hod.snapshot_cached(t0, true);
        let b = hod.snapshot_cached(t0 + chrono::Duration::seconds(1), true);
        assert!(Arc::ptr_eq(&a, &b));

        let c = hod.snapshot_cached(t0 + chrono::Duration::seconds(1), false);
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(c["on"], false);

        let d = hod.snapshot_cached(t0 + chrono::Duration::seconds(2), false);
        assert!(Arc::ptr_eq(&c, &d));

        let st = sc_engine::State {
            day: Some(NaiveDate::from_ymd_opt(2026, 12, 17).unwrap()),
            ..Default::default()
        };
        hod.ingest_table(&json!({ "rows": [] }), &st, t0);
        let e = hod.snapshot_cached(t0, false);
        assert!(!Arc::ptr_eq(&d, &e));
    }

    #[test]
    fn ingest_ws_tick_triggers_alert_tracks_volume_and_ignores_untracked() {
        let mut hod = HodState::new();
        let day = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let t0 = DateTime::parse_from_rfc3339("2026-12-17T14:35:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut st = sc_engine::State {
            day: Some(day),
            ..Default::default()
        };
        st.syms.insert(
            "MOMO".into(),
            sc_engine::Sym {
                print: Some(Print {
                    symbol: "MOMO".into(),
                    last: Some(4.2),
                    bid: Some(4.19),
                    ask: Some(4.21),
                    prev_close: Some(4.0),
                    change_pct: Some(5.0),
                    volume: Some(800_000.0),
                    high: Some(4.2),
                    low: Some(4.0),
                    open: Some(4.1),
                    week52_high: Some(9.0),
                    week52_low: Some(1.5),
                    regular_last: None,
                    print_at: Some(t0),
                    realtime: Some(true),
                    exchange: None,
                    asset_sub_type: None,
                    source: "test_feed",
                    tape: Tape::Whole,
                    read_at: t0,
                }),
                ..Default::default()
            },
        );
        let table = json!({
            "rows": [{
                "symbol": "MOMO",
                "price": 4.2,
                "prev_close": 4.0,
                "open": 4.1,
                "avg_vol_20d": 400_000.0,
                "relvol": 6.0,
                "float": { "shares": 3_200_000.0 },
                "is_former_momo": true,
            }]
        });
        hod.ingest_table(&table, &st, t0);
        let cached_before = hod.snapshot_cached(t0, true);
        assert_eq!(
            hod.ingest_ws_tick("NOPE", 10.0, 50_000, Some(t0.timestamp_millis()), t0),
            0
        );
        assert!(Arc::ptr_eq(&cached_before, &hod.snapshot_cached(t0, true)));

        let t1 = t0 + chrono::Duration::seconds(1);
        let emitted = hod.ingest_ws_tick("MOMO", 5.2, 500_000, Some(t1.timestamp_millis()), t1);
        assert!(emitted > 0);
        assert_eq!(hod.prev_vol["MOMO"], 1_300_000);
        let cached_after = hod.snapshot_cached(t1, true);
        assert!(!Arc::ptr_eq(&cached_before, &cached_after));

        // Subsequent REST ingest with same cumulative volume adds zero duplicate volume.
        if let Some(p) = st.syms.get_mut("MOMO").and_then(|s| s.print.as_mut()) {
            p.last = Some(5.2);
            p.volume = Some(1_300_000.0);
            p.print_at = Some(t1);
        }
        hod.ingest_table(&table, &st, t1);
        assert_eq!(hod.prev_vol["MOMO"], 1_300_000);
    }

    fn utc(at: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(at)
            .unwrap()
            .with_timezone(&Utc)
    }

    /// The scanner's state and table with one stock, its last trade at `traded`.
    fn one_stock(price: f64, volume: f64, traded: DateTime<Utc>) -> (sc_engine::State, Value) {
        let print = Print {
            symbol: "MOMO".into(),
            last: Some(price),
            bid: None,
            ask: None,
            prev_close: Some(4.0),
            change_pct: Some((price / 4.0 - 1.0) * 100.0),
            volume: Some(volume),
            high: Some(price),
            low: Some(4.0),
            open: Some(4.1),
            week52_high: Some(9.0),
            week52_low: Some(1.5),
            regular_last: None,
            print_at: Some(traded),
            realtime: Some(true),
            exchange: None,
            asset_sub_type: None,
            source: "test_feed",
            tape: Tape::Whole,
            read_at: traded,
        };
        let mut st = sc_engine::State {
            day: Some(calendar::scanner_day(traded)),
            ..Default::default()
        };
        st.syms.insert(
            "MOMO".into(),
            sc_engine::Sym {
                print: Some(print),
                ..Default::default()
            },
        );
        let table = json!({"rows": [{
            "symbol": "MOMO",
            "price": price,
            "prev_close": 4.0,
            "open": 4.1,
            "avg_vol_20d": 400_000.0,
                "relvol": 6.0,
            "float": {"shares": 3_200_000.0},
            "is_former_momo": true,
            "caution": {"buy_blocked": {"flagged": true}},
        }]});
        (st, table)
    }

    #[test]
    fn a_stock_first_seen_mid_day_starts_from_the_days_known_high_and_volume() {
        let mut hod = HodState::new();
        let t0 = utc("2026-12-17T16:00:00Z");
        let mut step = |secs: i64, price: f64, volume: f64| {
            let now = t0 + Duration::seconds(secs);
            let (mut st, table) = one_stock(price, volume, now);
            let print = st.syms.get_mut("MOMO").unwrap().print.as_mut().unwrap();
            print.high = Some(price.max(6.0));
            hod.ingest_table(&table, &st, now);
            let ms = now.timestamp_millis() as u64;
            let row = hod
                .engine
                .ranked_scan(RankedScannerKind::TopGainers, ms, 5)
                .remove(0);
            (row, hod.alerts.len())
        };
        let (row, _) = step(0, 5.0, 2_000_000.0);
        assert_eq!(row.volume, 2_000_000);
        assert_eq!(row.dollar_volume, 10_000_000.0);
        assert_eq!(
            row.relative_volume_5m_pct,
            Some(0.0),
            "the day is no 5 minutes"
        );
        let (row, alerts) = step(5, 5.2, 2_300_000.0);
        assert!(row.relative_volume_5m_pct > Some(0.0));
        assert_eq!(alerts, 0, "5.20 is no new high: 6.00 was");
        let (_, alerts) = step(10, 6.1, 2_600_000.0);
        assert_eq!(alerts, 1);
    }

    #[test]
    fn relative_volume_is_the_rows_own_and_unknown_when_the_row_has_none() {
        let read = |now: DateTime<Utc>, relvol: Option<f64>, usual: Option<f64>| {
            let (st, mut table) = one_stock(5.0, 300_000.0, now);
            table["rows"][0]["relvol"] = json!(relvol);
            table["rows"][0]["avg_vol_20d"] = json!(usual);
            let mut hod = HodState::new();
            hod.ingest_table(&table, &st, now);
            let ms = now.timestamp_millis() as u64;
            let mut rows = hod.engine.ranked_scan(RankedScannerKind::TopGainers, ms, 5);
            let listed = hod
                .engine
                .ranked_scan(RankedScannerKind::TopRelativeVolume, ms, 5);
            let row = rows.remove(0);
            (
                row.relative_volume_daily,
                row.relative_volume_5m_pct,
                listed.len(),
            )
        };
        // 9:29 and 9:31 in New York: the open alone changes nothing.
        for at in ["2026-12-17T14:29:00Z", "2026-12-17T14:31:00Z"] {
            let known = read(utc(at), Some(1.6), Some(400_000.0));
            assert_eq!(known, (Some(1.6), Some(0.0), 1), "{at}");
            assert_eq!(read(utc(at), None, None), (None, None, 0), "{at}");
        }
    }

    #[test]
    fn a_volume_first_known_late_is_no_burst_of_trades() {
        for first in [(Tape::OneExchange, Some(3_000.0)), (Tape::Whole, None)] {
            let mut hod = HodState::new();
            let t0 = utc("2026-12-17T16:00:00Z");
            let mut step = |secs: i64, (tape, volume): (Tape, Option<f64>)| {
                let now = t0 + Duration::seconds(secs);
                let (mut st, table) = one_stock(5.0, 0.0, now);
                let print = st.syms.get_mut("MOMO").unwrap().print.as_mut().unwrap();
                (print.tape, print.volume) = (tape, volume);
                hod.ingest_table(&table, &st, now);
                let ms = now.timestamp_millis() as u64;
                let row = hod
                    .engine
                    .ranked_scan(RankedScannerKind::TopGainers, ms, 5)
                    .remove(0);
                (row.volume, row.relative_volume_5m_pct)
            };
            assert_eq!(step(0, first), (0, Some(0.0)), "{first:?}");
            let whole = |v| (Tape::Whole, Some(v));
            assert_eq!(
                step(5, whole(5_000_000.0)),
                (5_000_000, Some(0.0)),
                "{first:?}"
            );
            let (volume, five) = step(10, whole(5_100_000.0));
            assert_eq!(volume, 5_100_000);
            assert!(five > Some(0.0));
        }
    }

    #[test]
    fn a_high_from_before_the_open_is_not_taken_for_todays() {
        let mut hod = HodState::new();
        let t0 = utc("2026-12-17T13:00:00Z");
        for (secs, price, volume) in [(0, 5.0, 2_000_000.0), (5, 5.2, 2_300_000.0)] {
            let now = t0 + Duration::seconds(secs);
            let (mut st, table) = one_stock(price, volume, now);
            let print = st.syms.get_mut("MOMO").unwrap().print.as_mut().unwrap();
            print.high = Some(9.0);
            hod.ingest_table(&table, &st, now);
        }
        assert_eq!(hod.alerts.len(), 1, "9.00 may be yesterday's");
    }

    #[test]
    fn the_two_week_and_recent_ipo_lists_fill_from_what_the_scanner_read() {
        use super::super::feed::{DailyBar, DayVolumes, FloatRead, Tape};
        use super::super::sec::{CorporateActions, RecentIpoFact};
        let t0 = utc("2026-12-17T16:00:00Z");
        let today = calendar::scanner_day(t0);
        let lists = |then: f64, unadjusted: bool| {
            let (mut st, mut table) = one_stock(5.0, 2_000_000.0, t0);
            table["rows"][0]["reverse_split"] = json!({"recent_5d": unadjusted});
            let s = st.syms.get_mut("MOMO").unwrap();
            s.day = Some(DayVolumes {
                days: vec![],
                candles: (1..=12)
                    .map(|back| DailyBar {
                        date: today - Duration::days(back),
                        open: then,
                        high: then,
                        low: then,
                        close: if back <= 9 { 4.0 } else { then },
                        volume: 1_000.0,
                    })
                    .collect(),
                split_adjusted: None,
                source: "t",
                tape: Tape::Whole,
                read_at: t0,
            });
            s.float = Some(FloatRead {
                float: None,
                ceiling: None,
                stale: None,
                foreign: false,
                profile: None,
                corporate_actions: Some(CorporateActions {
                    recent_ipo: Some(RecentIpoFact {
                        filed: today - Duration::days(20),
                        form: "424B4".into(),
                        days_ago: 20,
                        source: "SEC submissions",
                    }),
                    ..Default::default()
                }),
                ipo: None,
                source: "t",
                short_interest: None,
                read_at: t0,
            });
            let mut hod = HodState::new();
            hod.ingest_table(&table, &st, t0);
            let ms = t0.timestamp_millis() as u64;
            [
                RankedScannerKind::Continuation,
                RankedScannerKind::RecentIpoTopMoving,
            ]
            .map(|k| hod.engine.ranked_scan(k, ms, 5))
        };
        let [two_weeks, ipos] = lists(2.5, false);
        assert_eq!(ipos.len(), 1);
        assert_eq!(two_weeks.len(), 1);
        assert_eq!(two_weeks[0].moving_2w_pct, 100.0);
        assert!(lists(4.0, false)[0].is_empty(), "up 25% is too little");
        assert!(lists(2.5, true)[0].is_empty(), "closes from before a split");
    }

    #[test]
    fn a_new_row_goes_to_a_listening_page_at_once_with_its_place_in_the_run() {
        let mut hod = HodState::new();
        let t0 = utc("2026-12-17T14:35:00Z");
        let (st, table) = one_stock(4.2, 800_000.0, t0);
        hod.ingest_table(&table, &st, t0);
        let before = hod.snapshot(t0, true);
        let mut page = hod.listen();

        let mut sent: Vec<Value> = vec![];
        for (secs, price) in [(1, 5.2), (2, 5.3), (20, 5.6)] {
            let t = t0 + Duration::seconds(secs);
            assert!(hod.ingest_ws_tick("MOMO", price, 500_000, Some(t.timestamp_millis()), t) > 0);
            sent.push(serde_json::from_str(&page.try_recv().unwrap()).unwrap());
        }
        assert!(page.try_recv().is_err(), "one word for each row");
        let first = before["seq"].as_u64().unwrap();
        for (i, row) in sent.iter().enumerate() {
            assert_eq!(row["run"], before["run"]);
            assert_eq!(row["seq"], first + 1 + i as u64);
            assert_eq!(row["jz"]["caution"]["buy_blocked"]["flagged"], true);
        }
        assert_eq!(sent[1]["alert"]["group_id"], sent[0]["alert"]["group_id"]);
        assert_ne!(sent[2]["alert"]["group_id"], sent[1]["alert"]["group_id"]);

        // What a page that was away reads: the same rows, a burst once, and how far they go.
        let after = hod.snapshot(t0, true);
        assert_eq!(after["seq"], sent[2]["seq"]);
        assert_eq!(after["alerts"][0], sent[2]["alert"]);
        assert_eq!(after["alerts"][1], sent[1]["alert"]);
        assert_eq!(
            after["alerts"].as_array().unwrap().len(),
            before["alerts"].as_array().unwrap().len() + 2
        );

        let t1 = utc("2026-12-18T14:35:00Z");
        let (st, table) = one_stock(4.2, 800_000.0, t1);
        hod.ingest_table(&table, &st, t1);
        let next_day = hod.snapshot(t1, true);
        assert!(next_day["run"].as_i64() > after["run"].as_i64());
        assert_eq!(
            next_day["seq"].as_u64().unwrap() as usize,
            next_day["alerts"].as_array().unwrap().len()
        );
    }

    #[test]
    fn a_page_too_slow_to_keep_up_is_told_and_no_page_costs_nothing() {
        let mut hod = HodState::new();
        let mut page = hod.listen();
        for _ in 0..=LIVE_CAP {
            hod.tell_kept();
        }
        assert!(matches!(
            page.try_recv(),
            Err(broadcast::error::TryRecvError::Lagged(1))
        ));
        assert_eq!(&*page.try_recv().unwrap(), r#"{"kept":true}"#);
        drop(page);
        hod.tell_kept();
        let t0 = utc("2026-12-17T14:35:00Z");
        let (st, table) = one_stock(5.2, 1_800_000.0, t0);
        hod.ingest_table(&table, &st, t0);
        assert!(hod.snapshot(t0, true)["run"].is_i64());
    }

    #[test]
    fn the_light_goes_by_the_time_of_the_price_not_of_its_reading() {
        let mut hod = HodState::new();
        let t0 = utc("2026-12-17T14:35:00Z");
        assert!(hod.light(t0, true)["data_at"].is_null());
        assert!(hod.light(t0, true)["read_at"].is_null());

        let traded = t0 - Duration::seconds(45);
        let (st, table) = one_stock(4.2, 800_000.0, traded);
        hod.ingest_table(&table, &st, t0);
        let data_at = |hod: &HodState| hod.light(t0, true)["data_at"].as_i64().unwrap();
        assert_eq!(data_at(&hod), traded.timestamp_millis());

        // A price with no time of its own, one of another stock, and one from ahead of the clock.
        hod.ingest_ws_tick("MOMO", 4.2, 100, None, t0);
        hod.ingest_ws_tick("SPY", 600.0, 100, Some(t0.timestamp_millis()), t0);
        let ahead = t0 + Duration::minutes(10);
        hod.ingest_ws_tick("MOMO", 4.2, 100, Some(ahead.timestamp_millis()), t0);
        assert_eq!(data_at(&hod), traded.timestamp_millis());

        let t = t0 - Duration::seconds(2);
        hod.ingest_ws_tick("MOMO", 4.2, 100, Some(t.timestamp_millis()), t0);
        assert_eq!(data_at(&hod), t.timestamp_millis());

        // The scanner's own reads fail while live prices still tick: its loop goes on, but it has read nothing new.
        let later = t0 + Duration::minutes(5);
        hod.ingest_table(&table, &st, later);
        hod.ingest_ws_tick("MOMO", 4.2, 100, Some(later.timestamp_millis()), later);
        assert_eq!(data_at(&hod), later.timestamp_millis());
        assert_eq!(hod.light(later, true)["read_at"], traded.timestamp_millis());
    }

    #[test]
    fn a_price_from_ahead_of_the_clock_is_no_fresher_than_its_reading() {
        let mut hod = HodState::new();
        let t0 = utc("2026-12-17T14:35:00Z");
        let data_at = |hod: &HodState| hod.light(t0, true)["data_at"].as_i64().unwrap();
        let (mut st, table) = one_stock(4.2, 800_000.0, t0 + Duration::seconds(30));
        let momo = st.syms.get_mut("MOMO").unwrap();
        momo.print.as_mut().unwrap().read_at = t0;
        // The same print in every step after its feed died.
        for secs in [0, 5, 30] {
            hod.ingest_table(&table, &st, t0 + Duration::seconds(secs));
            assert_eq!(data_at(&hod), t0.timestamp_millis());
        }
        let t1 = t0 + Duration::seconds(2);
        let ahead = t1 + Duration::seconds(30);
        hod.ingest_ws_tick("MOMO", 4.2, 100, Some(ahead.timestamp_millis()), t1);
        assert_eq!(data_at(&hod), t1.timestamp_millis());
    }

    #[test]
    fn the_light_knows_when_no_list_of_movers_answers() {
        let mut hod = HodState::new();
        let t0 = utc("2026-12-17T14:35:00Z");
        let (mut st, table) = one_stock(4.2, 800_000.0, t0);
        let ms = |t: DateTime<Utc>| json!(t.timestamp_millis());
        hod.ingest_table(&table, &st, t0);
        assert!(hod.light(t0, true)["movers_at"].is_null(), "none asked yet");

        // All fail from the start: it counts from the first ask, not again from each.
        for name in MOVER_LISTS {
            st.feeds.insert(name, sc_engine::FeedWord::default());
        }
        for secs in [5, 65] {
            hod.ingest_table(&table, &st, t0 + Duration::seconds(secs));
        }
        assert_eq!(
            hod.light(t0, true)["movers_at"],
            ms(t0 + Duration::seconds(5))
        );

        // One of them is enough; a source of anything else is not one of them.
        let t1 = t0 + Duration::minutes(2);
        st.feeds.get_mut(SCHWAB_MOVERS).unwrap().last_ok = Some(t1);
        let quotes = sc_engine::FeedWord {
            last_ok: Some(t1 + Duration::minutes(9)),
            ..Default::default()
        };
        st.feeds.insert("Schwab quotes", quotes);
        hod.ingest_table(&table, &st, t1 + Duration::minutes(9));
        let light = hod.light(t1, true);
        assert_eq!(light["movers_at"], ms(t1));
        assert_eq!(light["movers_late_s"], 300);
    }

    #[test]
    fn the_light_knows_nights_weekends_holidays_and_early_closes() {
        let hod = HodState::new();
        let ny = |d: u32, h: u32, m: u32| {
            calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, d).unwrap(), h, m)
        };
        for (now, open, turns_at, lost_s, why) in [
            (
                ny(23, 3, 59),
                false,
                ny(23, 4, 0),
                300,
                "before the first trade",
            ),
            (ny(23, 4, 0), true, ny(23, 20, 0), 300, "premarket"),
            (ny(23, 10, 0), true, ny(23, 20, 0), 120, "regular hours"),
            (ny(23, 19, 59), true, ny(23, 20, 0), 300, "after hours"),
            (ny(23, 20, 0), false, ny(24, 4, 0), 300, "night"),
            (
                ny(24, 14, 0),
                true,
                ny(24, 17, 0),
                300,
                "after an early close",
            ),
            (
                ny(24, 17, 30),
                false,
                ny(28, 4, 0),
                300,
                "an early close's night",
            ),
            (ny(25, 11, 0), false, ny(28, 4, 0), 300, "a holiday"),
            (ny(26, 11, 0), false, ny(28, 4, 0), 300, "a Saturday"),
        ] {
            let v = hod.light(now, true);
            assert_eq!(v["open"], open, "{why}");
            assert_eq!(v["turns_at"], turns_at.timestamp_millis(), "{why}");
            assert_eq!(v["lost_s"], lost_s, "{why}");
            assert_eq!(v["opened_at"].is_i64(), open, "{why}");
        }
        assert_eq!(hod.light(ny(23, 10, 0), false)["on"], false);
    }

    #[test]
    fn ingest_table_emits_reversal_alert_and_keeps_short_interest() {
        use crate::scanner::feed::{MinuteBar, MinuteBars};

        let mut hod = HodState::new();
        let day = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        let t0 = DateTime::parse_from_rfc3339("2026-12-28T15:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut st = sc_engine::State {
            day: Some(day),
            ..Default::default()
        };

        // Build 36 strictly rising 1m bars -> 18 2m bars (high RSI) and 6+ consecutive green 5m bars.
        let bars: Vec<MinuteBar> = (0..36)
            .map(|i| {
                let at = t0 - chrono::Duration::minutes(36 - i);
                let open = 5.0 + (i as f64) * 0.05;
                let close = open + 0.04;
                MinuteBar {
                    at,
                    open,
                    high: close + 0.01,
                    low: open - 0.01,
                    close,
                    volume: 20_000.0,
                }
            })
            .collect();

        let mk_sym = |price: f64, vol: f64, at: DateTime<Utc>| sc_engine::Sym {
            print: Some(Print {
                symbol: "REVR".into(),
                last: Some(price),
                bid: Some(price - 0.01),
                ask: Some(price + 0.01),
                prev_close: Some(4.8),
                change_pct: Some(((price - 4.8) / 4.8) * 100.0),
                volume: Some(vol),
                high: Some(price),
                low: Some(4.9),
                open: Some(5.0),
                week52_high: Some(12.0),
                week52_low: Some(1.5),
                regular_last: None,
                print_at: Some(at),
                realtime: Some(true),
                exchange: Some("NASDAQ".into()),
                asset_sub_type: None,
                source: "test_feed",
                tape: Tape::Whole,
                read_at: at,
            }),
            minute_bars: Some(MinuteBars {
                bars: bars.clone(),
                source: "test_feed",
                tape: Tape::Whole,
                read_at: at,
            }),
            ..Default::default()
        };

        let table = |px: f64| {
            json!({
                "rows": [{
                    "symbol": "REVR",
                    "price": px,
                    "prev_close": 4.8,
                    "open": 5.0,
                    "day_low": 4.9,
                    "avg_vol_20d": 300_000.0,
                    "relvol": 4.5,
                    "five_min_pct": 280.0,
                    "short_interest": 850_000.0,
                    "float": { "shares": 6_000_000.0 },
                    "score": { "met": 4 },
                    "missing": ["news"],
                }]
            })
        };

        st.syms.insert("REVR".into(), mk_sym(6.80, 650_000.0, t0));
        hod.ingest_table(&table(6.80), &st, t0);
        let t1 = t0 + chrono::Duration::seconds(5);
        st.syms.insert("REVR".into(), mk_sym(6.95, 700_000.0, t1));
        hod.ingest_table(&table(6.95), &st, t1);

        let snap = hod.snapshot(t1, true);
        let revs = snap["reversals"].as_array().expect("reversals array");
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0]["latest"]["symbol"], "REVR");
        assert_eq!(revs[0]["latest"]["event"], "new_high");
        assert_eq!(revs[0]["latest"]["short_interest"], 850_000);
        assert_eq!(revs[0]["latest"]["relative_volume_5m_pct"], 280.0);
        assert!(revs[0]["latest"]["consec_5m"].as_i64().unwrap() >= 5);
    }
}
