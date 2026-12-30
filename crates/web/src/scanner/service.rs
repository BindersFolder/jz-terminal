use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;

use ::engine::calendar;
use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use super::alerts as rules;
use super::daily;
use super::engine::{self, Given, Settings};
use super::feed::Sources;
use super::pillars::{self, Preset, Thresholds};
use super::sources::{
    AlpacaScannerFeed, FallbackFeed, SchwabFeed, SecFloatFeed, StoredNewsEach, WebullScannerFeed,
    since_close,
};
use super::wide;
use crate::{Answer, ApiError, App, BY, Inner};
use ::engine::OrderPort;
use alerts::Messenger;

const NEWS_TICK_ROWS: usize = 50;
/// How long a stock counts as moving after an alert or its last time in the main list.
const MOVING_FOR: chrono::Duration = chrono::Duration::minutes(30);
/// How long a built table gives a change told as of now. It is built every few seconds.
const TABLE_FRESH_FOR: chrono::Duration = chrono::Duration::minutes(2);

/// True for a row the main list shows under these settings.
/// Which of the trader's settings keeps a row off the list.
fn hidden_why(r: &Value, set: &Settings) -> Option<&'static str> {
    if !set.show_collapsed && r["collapsed"]["flagged"] == true {
        Some("crash bounce")
    } else if !set.show_outside_price && r["outside_price"] == true {
        Some("outside the price range")
    } else if !set.show_stale && engine::row_is_dead(r) {
        Some("no late trade, or below the floors")
    } else if super::view::country_hidden(r, &set.hide_countries) {
        Some("a country you hide")
    } else {
        None
    }
}

fn row_shown(r: &Value, set: &Settings) -> bool {
    hidden_why(r, set).is_none()
}

fn cached_float_from_read(
    sym: &str,
    fl: &super::feed::FloatRead,
    today: NaiveDate,
    now: DateTime<Utc>,
) -> Option<store::CachedFloat> {
    let valid_ceiling = fl.ceiling.as_ref().filter(|c| {
        c.value.is_finite()
            && c.value >= super::sec::MIN_SANE_SHARES
            && today.signed_duration_since(c.end).num_days() <= super::sec::MAX_SHARE_AGE_DAYS
    });
    let short_interest = fl.short_interest.filter(|v| v.is_finite() && *v > 0.0);
    if valid_ceiling.is_none() && short_interest.is_none() {
        return None;
    }
    Some(store::CachedFloat {
        symbol: sym.trim().to_ascii_uppercase(),
        shares: valid_ceiling.map(|c| c.value),
        as_of: valid_ceiling.map(|c| c.end),
        form: valid_ceiling.map(|c| c.form.clone()).unwrap_or_default(),
        source: fl.source.to_string(),
        short_interest,
        updated_at: now,
    })
}

fn static_float_source(src: &str) -> &'static str {
    match src {
        "SEC" => super::sources::SEC,
        "Finnhub" => super::sources::FINNHUB_FLOAT,
        "Schwab" => super::sources::SCHWAB_FLOAT,
        _ => "cached",
    }
}

fn hydrate_cached_floats(
    st: &mut engine::State,
    cache: &BTreeMap<String, store::CachedFloat>,
    today: NaiveDate,
    now: DateTime<Utc>,
) {
    if cache.is_empty() {
        return;
    }
    for (sym, s) in st.syms.iter_mut() {
        if s.float.is_some() {
            continue;
        }
        let Some(cf) = cache.get(sym) else {
            continue;
        };
        let ceiling = match (cf.shares, cf.as_of) {
            (Some(shares), Some(as_of))
                if shares.is_finite()
                    && shares >= super::sec::MIN_SANE_SHARES
                    && today.signed_duration_since(as_of).num_days()
                        <= super::sec::MAX_SHARE_AGE_DAYS =>
            {
                Some(super::sec::Fact {
                    value: shares,
                    end: as_of,
                    filed: as_of,
                    form: if cf.form.is_empty() {
                        "cached".into()
                    } else {
                        cf.form.clone()
                    },
                    accn: String::new(),
                })
            }
            _ => None,
        };
        if ceiling.is_none() && cf.short_interest.is_none() {
            continue;
        }
        s.float = Some(super::feed::FloatRead {
            float: None,
            ceiling,
            stale: None,
            foreign: false,
            profile: None,
            corporate_actions: None,
            ipo: None,
            short_interest: cf.short_interest,
            source: static_float_source(&cf.source),
            read_at: cf.updated_at.min(now),
        });
        if calendar::scanner_day(cf.updated_at) == today && s.float_tried.is_none() {
            s.float_tried = Some(today);
        }
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn scanner_settings(&self) -> Settings {
        engine::settings(&|k| self.store().scanner_setting(k).ok().flatten())
    }

    pub fn scanner_history_loads(&self) -> usize {
        self.scanner.history_loads.load(SeqCst)
    }

    fn scanner_sources(self: &Arc<Self>) -> Sources {
        let helper = self.schwab.helper.clone();
        let schwab = Arc::new(SchwabFeed::new(
            self.root.clone(),
            self.schwab.client(),
            self.schwab.market.lanes(),
            Box::new(move || helper.recent()),
        ));
        let (a1, a2, a3, a4, a5, a6) = (
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
            self.clone(),
        );
        let sec = Arc::new(SecFloatFeed {
            door: Box::new(move || {
                a1.sec_door()
                    .map(|s| Box::new(s) as Box<dyn super::sources::SecOps>)
                    .map_err(|(_, w, _)| w)
            }),
            map: Box::new(move |now| a2.sec_map(now)),
            keep: Box::new(move |now, m| a3.sec_map_keep(now, m)),
            on_submissions: Some(Box::new(move |sym, cik, sub, now| {
                if !a5.switched_on(news::sec::SOURCE) || news::sec::is_fund(sub) {
                    return;
                }
                let since = now - chrono::Duration::days(store::NEWS_KEEP_DAYS);
                let hs = news::sec::headlines(sub, sym, cik, since, 20);
                if !hs.is_empty() {
                    let _ = a5.keep(&hs);
                }
            })),
            finnhub_profile: Some(Box::new(move |sym| {
                if !a6.switched_on(news::finnhub::SOURCE) || !news::finnhub::covers(sym) {
                    return Ok(None);
                }
                let Some(f) = station_core::Env::load(&a6.root)
                    .ok()
                    .and_then(|e| crate::vendors::Finnhub::from_env(&e))
                else {
                    return Ok(None);
                };
                let r = f.company_profile2(sym);
                a6.count_call(crate::newsfeed::FINNHUB_VENDOR, r.is_ok());
                r.map(Some)
            })),
            schwab_fundamental: {
                let sf = schwab.clone();
                Some(Box::new(move |sym, now| sf.fundamental(sym, now)))
            },
            exchange_merged_day: std::sync::Mutex::new(None),
        });
        let (a7, a8) = (self.clone(), self.clone());
        let news = Arc::new(StoredNewsEach::with_rev(
            Box::new(move |s| {
                a4.store()
                    .news_screen(None, &[s.to_string()], None, NEWS_TICK_ROWS)
                    .map_err(|e| e.to_string())
            }),
            Box::new(move |syms| {
                a7.store()
                    .news_screen_each(syms, NEWS_TICK_ROWS)
                    .map_err(|e| e.to_string())
            }),
            Box::new(move || a8.store().news_rev()),
        ));
        let root = self.root.clone();
        let alpaca_read: wide::AlpacaRead = Arc::new(move |ask| {
            let a = station_core::Env::load(&root)
                .ok()
                .and_then(|e| crate::vendors::Alpaca::from_env(&e))
                .ok_or_else(|| "no Alpaca paper key is set; nothing asked".to_string())?;
            match ask {
                wide::AlpacaAsk::Movers => a.movers(),
                wide::AlpacaAsk::Actives => a.most_actives(),
                wide::AlpacaAsk::Overnight(l) => a.overnight_snapshots(l),
            }
        });
        let ledger = self.scanner.alpaca.clone();
        let alpaca_lists = Arc::new(wide::AlpacaLists::new(alpaca_read.clone(), ledger.clone()));
        let overnight = Arc::new(wide::AlpacaOvernight::new(alpaca_read, ledger));
        let sm = schwab.clone();
        let schwab_movers = Arc::new(wide::SchwabMovers::new(Box::new(move |i, now| {
            sm.movers(i, now)
        })));
        let aw = self.clone();
        let webull = Arc::new(wide::WebullGainers::new(
            Box::new(move |rank_type, losers| aw.webull_rank_symbols(rank_type, losers)),
            self.scanner.webull.clone(),
        ));
        let market_wide: Vec<Arc<dyn super::feed::Feed>> =
            vec![alpaca_lists, schwab_movers, webull];
        let (wc1, wc2, wc3, wc4) = (self.clone(), self.clone(), self.clone(), self.clone());
        let webull_feed: Arc<dyn super::feed::Feed> = Arc::new(WebullScannerFeed::new(
            Arc::new(move |syms, now, res| wc1.webull_scanner_prints(syms, now, res)),
            Arc::new(move |sym, now, res| wc2.webull_scanner_day_volumes(sym, now, res)),
            Arc::new(move |sym, now, res| wc3.webull_scanner_bar_volumes(sym, now, res)),
            Arc::new(move |sym, now, res| wc4.webull_scanner_minute_bars(sym, now, res)),
        ));
        let (ac1, ac2) = (self.clone(), self.clone());
        let alpaca_feed: Arc<dyn super::feed::Feed> = Arc::new(AlpacaScannerFeed::new(
            self.root.clone(),
            Arc::new(move || ac1.alpaca_market.try_sip()),
            Arc::new(move || ac2.alpaca_market.note_sip_denied()),
        ));
        let quotes_and_bars: Arc<dyn super::feed::Feed> = Arc::new(FallbackFeed::new(
            schwab.clone(),
            vec![webull_feed, alpaca_feed],
        ));
        Sources {
            market_wide,
            sweep: Some(quotes_and_bars.clone()),
            prints: quotes_and_bars.clone(),
            history: quotes_and_bars,
            float: sec,
            news,
            instrument: None,
            overnight: Some(overnight),
        }
    }

    /// The scanner's quotes and candles (Schwab, then Webull, then Alpaca) for
    /// other readers. They keep the scanner's pace, so a stop's reads come first.
    pub(crate) fn market_reader(self: &Arc<Self>) -> Arc<dyn super::feed::Feed> {
        self.scanner_sources().history
    }

    pub(crate) fn scanner_health_json(&self) -> Value {
        let h = self.scanner.health.lock().expect("scanner").clone();
        let on = self.scanner_settings().on;
        let tracked = self.scanner.state.lock().expect("scanner").syms.len();
        let (hod_tracked, hod_alerts) = self.scanner.hod.lock().expect("hod").stats();
        json!({
            "on": on,
            "ticks": h.ticks,
            "last_tick_at": h.last_tick_at,
            "last_tick_ms": h.last_tick_ms,
            "max_tick_ms": h.max_tick_ms,
            "last_phase_ms": h.last_phase_ms,
            "enrichment_runs": h.enrichment_runs,
            "last_enrichment_ms": h.last_enrichment_ms,
            "enrichment_backlog": h.enrichment_backlog,
            "ws_ticks_ingested": h.ws_ticks_ingested,
            "ws_last_tick_at": h.ws_last_tick_at,
            "history_loads": self.scanner_history_loads(),
            "tracked_symbols": tracked,
            "hod_tracked_symbols": hod_tracked,
            "hod_alert_rows": hod_alerts,
            "schwab_stream_connected": self.schwab.market.stream.connected(),
            "alpaca_stream_connected": self.alpaca_market.stream_connected(),
        })
    }

    pub fn scanner_step(self: &Arc<Self>, src: &Sources, set: &Settings, now: DateTime<Utc>) {
        let t_start = std::time::Instant::now();
        let mut phases: BTreeMap<String, u64> = BTreeMap::new();
        self.scanner.enabled.store(set.on, SeqCst);
        let extra = self.scanner_extra(now);
        let checklist = self.host.engine.exclusions().map(|x| x.0).ok();
        let h = self.scanner.clone();
        let a = self;
        let today = calendar::scanner_day(now);
        let mut st = h.state.lock().expect("scanner").clone();
        let mut filed = vec![];
        let cached_floats = {
            let mut guard = h.float_cache.lock().expect("scanner");
            if guard.is_none() {
                let map = a
                    .store()
                    .scanner_float_cache_load()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|row| (row.symbol.clone(), row))
                    .collect();
                *guard = Some(map);
            }
            guard.clone().unwrap_or_default()
        };
        if st.day == Some(today) {
            let patches = std::mem::take(&mut *h.enrichment_inbox.lock().expect("scanner"));
            if !patches.is_empty() {
                let mut to_cache: Vec<store::CachedFloat> = vec![];
                for patch in &patches {
                    if let engine::EnrichmentPayload::Float(ref boxed) = patch.payload
                        && let Ok(ref fl) = **boxed
                        && let Some(cf) = cached_float_from_read(&patch.sym, fl, today, patch.now)
                    {
                        to_cache.push(cf);
                    }
                }
                if !to_cache.is_empty() {
                    let mut guard = h.float_cache.lock().expect("scanner");
                    let map = guard.get_or_insert_with(BTreeMap::new);
                    for cf in to_cache {
                        let _ = a.store().scanner_float_cache_save(&cf);
                        map.insert(cf.symbol.clone(), cf);
                    }
                }
                filed.extend(patches.iter().map(|p| p.key()));
                engine::apply_enrichment_patches(&mut st, patches, today);
            }
        }
        hydrate_cached_floats(&mut st, &cached_floats, today, now);
        st.audit_hits = a
            .store()
            .scanner_first_hits(&today.to_string())
            .unwrap_or_default();
        let excluded = |s: &str| {
            checklist
                .as_ref()
                .and_then(|x| x.blocking(s))
                .map(|i| i.name.clone())
        };
        let floats: BTreeMap<String, (f64, NaiveDate)> = a
            .store()
            .scanner_floats()
            .unwrap_or_default()
            .into_iter()
            .map(|(s, f, d)| (s, (f, d)))
            .collect();
        let manual = |s: &str| floats.get(s).copied();
        let asked = h.news_asked.lock().expect("scanner").clone();
        let news_asked = |s: &str| {
            asked
                .get(s)
                .cloned()
                .filter(|(_, t)| calendar::scanner_day(*t) == calendar::scanner_day(now))
        };
        let p_hist = std::time::Instant::now();
        let (momos, fade_map) = if !set.on {
            (BTreeMap::new(), BTreeMap::new())
        } else {
            let cached = h
                .history_cache
                .lock()
                .expect("scanner")
                .as_ref()
                .filter(|c| !c.needs_refresh(today, now))
                .map(|c| (c.former_momo.clone(), c.fade_map.clone()));
            if let Some(hit) = cached {
                hit
            } else {
                h.history_loads.fetch_add(1, SeqCst);
                let today_str = today.to_string();
                let since_90 = (today - chrono::Duration::days(90)).to_string();
                let momos = a
                    .store()
                    .scanner_former_momo_map(
                        &today_str,
                        rules::FORMER_MOMO_PCT,
                        rules::FORMER_MOMO_DAYS,
                    )
                    .unwrap_or_default();
                let prior_hits = a
                    .store()
                    .scanner_prior_hit_days(&today_str, &since_90)
                    .unwrap_or_default();
                let mut marks = super::view::DayMarks::default();
                if a.store()
                    .scanner_bars_for_prior_hit_days(&since_90, &today_str, |b| marks.add(&b))
                    .is_err()
                {
                    marks = Default::default();
                }
                let daily_ohlc = a.store().daily_ohlc_since(&since_90).unwrap_or_default();
                let fade_map = super::view::compute_fade_map(&prior_hits, &marks, &daily_ohlc);
                *h.history_cache.lock().expect("scanner") = Some(engine::HistoryCache {
                    day: today,
                    loaded_at: now,
                    dirty: false,
                    former_momo: momos.clone(),
                    fade_map: fade_map.clone(),
                });
                (momos, fade_map)
            }
        };
        phases.insert("history".into(), p_hist.elapsed().as_millis() as u64);
        let former_momo = |s: &str| momos.get(s).cloned();
        let fade_history = |s: &str| fade_map.get(s).cloned();
        let g = Given {
            now,
            settings: set,
            extra: &extra,
            excluded: &excluded,
            manual: &manual,
            news_asked: &news_asked,
            former_momo: &former_momo,
            fade_history: &fade_history,
        };
        let p_eng = std::time::Instant::now();
        let before = st.day;
        engine::tick(src, &mut st, &g);
        hydrate_cached_floats(&mut st, &cached_floats, today, now);
        if st.day != before {
            let _ = a.store().scanner_hits_prune(today);
            if before.is_some()
                && let Some(c) = h.history_cache.lock().expect("scanner").as_mut()
            {
                c.dirty = true;
            }
        }
        phases.insert("engine".into(), p_eng.elapsed().as_millis() as u64);
        st.own_last = self.scanner_own_last(&st, now);
        let p_tbl = std::time::Instant::now();
        let t = engine::table(&st, &g, engine::cap_hit(&st));
        phases.insert("table".into(), p_tbl.elapsed().as_millis() as u64);
        if set.on {
            let p_keep = std::time::Instant::now();
            keep_record(a, &mut st, &t, set, &excluded, now);
            phases.insert("keep_record".into(), p_keep.elapsed().as_millis() as u64);
            let p_daily = std::time::Instant::now();
            let told = daily_step(a, &t, &st, &g);
            five_step(a, &t, &st, &g, &told);
            phases.insert("daily".into(), p_daily.elapsed().as_millis() as u64);
        }
        let p_hod = std::time::Instant::now();
        h.hod.lock().expect("hod").ingest_table(&t, &st, now);
        if set.on {
            self.pattern_bot_step(&st, now);
        }
        phases.insert("hod".into(), p_hod.elapsed().as_millis() as u64);
        if set.on {
            self.warm_scanner_streams(&t, now);
            let mut shown = h.shown.lock().expect("scanner");
            for r in t["rows"].as_array().into_iter().flatten() {
                if let Some(sym) = r["symbol"].as_str().filter(|_| row_shown(r, set)) {
                    shown.insert(sym.to_string(), now);
                }
            }
            shown.retain(|_, at| now - *at <= MOVING_FOR);
        }
        *h.state.lock().expect("scanner") = st;
        if !filed.is_empty() {
            let mut inflight = h.enrichment_inflight.lock().expect("scanner");
            for k in &filed {
                inflight.remove(k);
            }
        }
        *h.table.lock().expect("scanner") = Some(Arc::new(t));
        let total_ms = t_start.elapsed().as_millis() as u64;
        let mut health = h.health.lock().expect("scanner");
        health.ticks += 1;
        health.last_tick_at = Some(now);
        health.last_tick_ms = total_ms;
        health.max_tick_ms = health.max_tick_ms.max(total_ms);
        health.last_phase_ms = phases;
    }

    fn warm_scanner_streams(&self, table: &Value, now: DateTime<Utc>) {
        use chrono::Timelike;
        let today = calendar::scanner_day(now);
        if !calendar::is_trading_day(today) {
            return;
        }
        let (_, ny_t) = calendar::ny(now);
        if ny_t.hour() < 4 || ny_t.hour() >= 20 {
            return;
        }
        let syms: Vec<String> = table["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .take(15)
            .filter_map(|r| r["symbol"].as_str().map(str::to_string))
            .collect();
        if syms.is_empty() {
            return;
        }
        {
            let mut warmed = self.scanner.stream_warmed_at.lock().expect("scanner");
            if warmed.is_some_and(|t| now - t < chrono::Duration::seconds(30)) {
                return;
            }
            *warmed = Some(now);
        }
        if schwab::market::signed_in(&self.root, now) {
            for sym in &syms {
                self.schwab_want_stream(sym, false);
            }
        } else {
            self.alpaca_market.want_stream(&syms, &self.root);
        }
    }

    pub fn scanner_enrichment_step(
        self: &Arc<Self>,
        src: &Sources,
        set: &Settings,
        now: DateTime<Utc>,
    ) -> usize {
        if !set.on {
            return 0;
        }
        let h = &self.scanner;
        let today = calendar::scanner_day(now);
        let checklist = self.host.engine.exclusions().map(|x| x.0).ok();
        let excluded = |s: &str| {
            checklist
                .as_ref()
                .and_then(|x| x.blocking(s))
                .map(|i| i.name.clone())
        };
        let waited_for = self.alpaca_market.lines().to_look_up(now);
        let manual = |_: &str| None;
        let news_asked = |_: &str| None;
        let former_momo = |_: &str| None;
        let fade_history = |_: &str| None;
        let g = Given {
            now,
            settings: set,
            extra: &waited_for,
            excluded: &excluded,
            manual: &manual,
            news_asked: &news_asked,
            former_momo: &former_momo,
            fade_history: &fade_history,
        };
        let (batch, keys) = {
            let st = h.state.lock().expect("scanner");
            if st.day != Some(today) {
                return 0;
            }
            let mut inflight = h.enrichment_inflight.lock().expect("scanner");
            let b = engine::pick_enrichment_batch(&st, &g, src.instrument.is_some(), &inflight);
            let keys = b.keys();
            for k in &keys {
                inflight.insert(k.clone());
            }
            (b, keys)
        };
        let backlog = batch.backlog;
        if batch.is_empty() {
            h.health.lock().expect("scanner").enrichment_backlog = backlog;
            return backlog;
        }
        let t0 = std::time::Instant::now();
        let patches = engine::run_enrichment_batch(src, &batch, today, now);
        let elapsed_ms = t0.elapsed().as_millis() as u64;
        // A read with an answer stays marked until the next round has filed it.
        for k in keys
            .iter()
            .filter(|k| !patches.iter().any(|p| p.key() == **k))
        {
            h.enrichment_inflight.lock().expect("scanner").remove(k);
        }
        h.enrichment_inbox.lock().expect("scanner").extend(patches);
        let mut health = h.health.lock().expect("scanner");
        health.enrichment_runs += 1;
        health.last_enrichment_ms = elapsed_ms;
        health.enrichment_backlog = backlog;
        backlog
    }

    fn scanner_own_last(
        &self,
        st: &engine::State,
        now: DateTime<Utc>,
    ) -> Option<super::feed::LastSession> {
        let h = &self.scanner;
        let mut own = h.own_last.lock().expect("scanner");
        if !h.own_last_loaded.swap(true, SeqCst) {
            *own = self
                .store()
                .scanner_setting(engine::LAST_SESSION)
                .ok()
                .flatten()
                .and_then(|v| serde_json::from_str(&v).ok());
        }
        if engine::session_has_prints(st, now) {
            let mut saved = h.own_last_saved.lock().expect("scanner");
            if saved.is_none_or(|t| now - t >= engine::LAST_SESSION_SAVE_EVERY)
                && let Some(snap) = engine::session_snapshot(st, now)
                && let Ok(text) = serde_json::to_string(&snap)
                && self
                    .store()
                    .set_scanner_setting(engine::LAST_SESSION, &text, "scanner")
                    .is_ok()
            {
                *saved = Some(now);
                *own = Some(snap);
            }
        }
        own.clone()
    }

    fn scanner_extra(&self, now: DateTime<Utc>) -> Vec<String> {
        let ok = |s: &str| schwab::market::symbol_ok(s) && !s.contains('$') && !s.contains('/');
        let mut out: Vec<String> = vec![];
        for l in self.store().watchlists().unwrap_or_default() {
            out.extend(
                l.items
                    .into_iter()
                    .map(|i| i.symbol.to_ascii_uppercase())
                    .filter(|s| ok(s)),
            );
        }
        let since = since_close(now);
        for r in self
            .store()
            .news_screen(None, &[], None, 500)
            .unwrap_or_default()
        {
            let fresh = DateTime::parse_from_rfc3339(&r.published_at)
                .is_ok_and(|t| t.with_timezone(&Utc) >= since);
            if fresh {
                out.extend(r.symbols.into_iter().filter(|s| ok(s)));
            }
        }
        // Keep recent 14-day 50%+ runners tracked so Continuation follows them on flat/red days.
        let today_str = calendar::scanner_day(now).to_string();
        if let Ok(runners) = self.store().scanner_former_momo_map(&today_str, 50.0, 14) {
            let mut ranked: Vec<(String, f64)> = runners
                .into_iter()
                .filter(|(s, _)| ok(s))
                .map(|(s, (_, pct))| (s, pct))
                .collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            out.extend(ranked.into_iter().take(40).map(|(s, _)| s));
        }
        out
    }

    pub fn scanner_visible_news_symbols(&self, unchecked_only: bool) -> Vec<String> {
        let set = self.scanner_settings();
        if !set.on {
            return vec![];
        }
        let now = self.host.now();
        let since = super::sources::news_since(now, set.news_hours);
        let th = set.preset.thresholds(&set.my_own);
        let mut unchecked: Vec<String> = vec![];
        let mut checked: Vec<String> = vec![];
        let table = self.scanner.table.lock().expect("scanner").clone();
        if let Some(t) = table
            && let Some(rows) = t["rows"].as_array()
        {
            let mut vis: Vec<Value> = rows
                .iter()
                .filter_map(|r| {
                    let mut r = r.clone();
                    refresh_dynamic_row(&mut r, &set, &th, now);
                    row_shown(&r, &set).then_some(r)
                })
                .collect();
            let _ = engine::sort_rows(&mut vis, "rank");
            let ask: Vec<String> = vis
                .iter()
                .filter(|r| r["news"]["state"] != "found")
                .filter_map(|r| r["symbol"].as_str().filter(|s| crate::symbol_ok(s)))
                .map(str::to_string)
                .collect();
            let stored = self
                .store()
                .news_screen_each(&ask, NEWS_TICK_ROWS)
                .unwrap_or_default();
            for r in &vis {
                let Some(sym) = r["symbol"].as_str().filter(|s| crate::symbol_ok(s)) else {
                    continue;
                };
                let has_stored = r["news"]["state"] == "found"
                    || stored.get(sym).is_some_and(|rows| {
                        matches!(
                            super::sources::news_of(rows, since),
                            super::feed::News::Found { .. }
                        )
                    });
                let is_checked = has_stored
                    || r["news"]["state"] == "none_found"
                    || self.scanner_asked(sym, now).is_some();
                if is_checked {
                    if !unchecked_only && !checked.iter().any(|x| x == sym) {
                        checked.push(sym.to_string());
                    }
                } else if !unchecked.iter().any(|x| x == sym) {
                    unchecked.push(sym.to_string());
                }
            }
        } else {
            let st = self.scanner.state.lock().expect("scanner");
            for sym in st.syms.keys() {
                if !crate::symbol_ok(sym) {
                    continue;
                }
                let is_checked = self.scanner_asked(sym, now).is_some();
                if is_checked {
                    if !unchecked_only {
                        checked.push(sym.clone());
                    }
                } else {
                    unchecked.push(sym.clone());
                }
            }
        }
        unchecked.extend(checked);
        unchecked
    }

    /// The stocks the scanner alerted, or showed in its main list, in the last half hour. An alert
    /// raised because a stock is held or watched is none of the scanner's, nor one of Alpaca's news
    /// alone.
    pub(crate) fn scanner_moving(&self, now: DateTime<Utc>) -> HashSet<String> {
        let set = self.scanner_settings();
        if !set.on {
            return HashSet::new();
        }
        let since = now - MOVING_FOR;
        let mut out: HashSet<String> = {
            let shown = self.scanner.shown.lock().expect("scanner");
            let recent = shown.iter().filter(|(_, at)| **at >= since);
            recent.map(|(s, _)| s.clone()).collect()
        };
        let day = calendar::scanner_day(now).to_string();
        let off = self.store().scanner_alerts_off();
        let alerts = super::wall::filter_non_screen_only(
            self.store()
                .scanner_alerts(&day, &off, usize::MAX)
                .unwrap_or_default(),
        );
        out.extend(
            alerts
                .into_iter()
                .filter(|a| rules::Kind::parse(&a.kind).is_some_and(|k| k.is_filtered()))
                .filter(|a| DateTime::parse_from_rfc3339(&a.at).is_ok_and(|t| t >= since))
                .filter(|a| {
                    rules::snapshot_passes_strict_filter(&a.kind, &a.snapshot, &set.alert_filter)
                })
                .map(|a| a.symbol),
        );
        out.extend(self.scanner.hod.lock().expect("hod").alerted_since(since));
        out
    }

    /// The day's change in the scanner's own row of a stock, as "+2.1%". None once the table or
    /// the row's last trade is old: a number of this morning, or of yesterday, says nothing now.
    pub(crate) fn scanner_change(&self, symbol: &str, now: DateTime<Utc>) -> Option<String> {
        let built = self.scanner.health.lock().expect("scanner").last_tick_at?;
        if !self.scanner_settings().on || now - built > TABLE_FRESH_FOR {
            return None;
        }
        let table = self.scanner.table.lock().expect("scanner").clone()?;
        let row = table["rows"]
            .as_array()?
            .iter()
            .find(|r| r["symbol"] == symbol && r["print_stale"] != true)?;
        let tenths = (row["change_pct"].as_f64()? * 10.0).round() as i64;
        Some(format!("{:+.1}%", tenths as f64 / 10.0))
    }

    pub(crate) fn known_and_scanner_symbols(&self) -> Vec<String> {
        let mut out = self.my_symbols();
        for s in self.scanner_visible_news_symbols(false) {
            if !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    if app.scanner.running.swap(true, SeqCst) {
        return;
    }
    let sources: Arc<std::sync::Mutex<Option<Sources>>> = Arc::new(std::sync::Mutex::new(None));
    let get_sources = |a: &App<P, M>, slot: &Arc<std::sync::Mutex<Option<Sources>>>| -> Sources {
        slot.lock()
            .expect("scanner sources")
            .get_or_insert_with(|| a.scanner_sources())
            .clone()
    };

    let copier = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(daily::COPY_EVERY).await;
            let now = copier.host.now();
            let a = copier.clone();
            let _ = tokio::task::spawn_blocking(move || daily_copy_step(&a, now)).await;
        }
    });

    let enrich_app = app.clone();
    let enrich_sources = sources.clone();
    tokio::spawn(async move {
        let mut wait = std::time::Duration::from_secs(2);
        loop {
            tokio::time::sleep(wait).await;
            let set = enrich_app.scanner_settings();
            if !set.on {
                wait = std::time::Duration::from_secs(2);
                continue;
            }
            let src = get_sources(&enrich_app, &enrich_sources);
            let now = enrich_app.host.now();
            let a = enrich_app.clone();
            let backlog =
                tokio::task::spawn_blocking(move || a.scanner_enrichment_step(&src, &set, now))
                    .await
                    .unwrap_or(0);
            wait = if backlog > 0 {
                std::time::Duration::from_millis(500)
            } else {
                std::time::Duration::from_secs(2)
            };
        }
    });

    let ws_app = app.clone();
    tokio::spawn(async move {
        let mut schwab_rx = ws_app.schwab.market.stream.subscribe();
        let mut alpaca_rx = ws_app.alpaca_market.subscribe_stream();
        let mut schwab_open = true;
        let mut alpaca_open = true;
        while schwab_open || alpaca_open {
            tokio::select! {
                ev = schwab_rx.recv(), if schwab_open => match ev {
                    Ok(crate::schwab_stream::SchwabEvent::Tick { symbol, tick }) => {
                        if !ws_app.scanner.enabled.load(std::sync::atomic::Ordering::Relaxed) {
                            continue;
                        }
                        let Some(price) = tick["price"].as_f64().filter(|p| p.is_finite() && *p > 0.0) else {
                            continue;
                        };
                        let size = tick["size"].as_f64().unwrap_or(0.0).max(0.0) as u64;
                        let now = ws_app.host.now();
                        ws_app.scanner.hod.lock().expect("hod").ingest_ws_tick(&symbol, price, size, tick["time_ms"].as_i64(), now);
                        let mut h = ws_app.scanner.health.lock().expect("scanner");
                        h.ws_ticks_ingested += 1;
                        h.ws_last_tick_at = Some(now);
                    }
                    Ok(crate::schwab_stream::SchwabEvent::Quote { symbol, payload }) => {
                        if !ws_app.scanner.enabled.load(std::sync::atomic::Ordering::Relaxed) {
                            continue;
                        }
                        let Some(price) = payload["last"].as_f64().filter(|p| p.is_finite() && *p > 0.0) else {
                            continue;
                        };
                        let now = ws_app.host.now();
                        let price_ms = payload["trade_time"]
                            .as_i64()
                            .or_else(|| payload["quote_time"].as_i64());
                        ws_app.scanner.hod.lock().expect("hod").ingest_ws_tick(&symbol, price, 0, price_ms, now);
                        let mut h = ws_app.scanner.health.lock().expect("scanner");
                        h.ws_ticks_ingested += 1;
                        h.ws_last_tick_at = Some(now);
                    }
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => schwab_open = false,
                },
                ev = alpaca_rx.recv(), if alpaca_open => match ev {
                    Ok(t) => {
                        if !ws_app.scanner.enabled.load(std::sync::atomic::Ordering::Relaxed) {
                            continue;
                        }
                        let Some(price) = t.last.filter(|p| p.is_finite() && *p > 0.0) else {
                            continue;
                        };
                        let size = t.size.unwrap_or(0.0).max(0.0) as u64;
                        let now = ws_app.host.now();
                        ws_app.scanner.hod.lock().expect("hod").ingest_ws_tick(&t.symbol, price, size, t.trade_ms, now);
                        let mut h = ws_app.scanner.health.lock().expect("scanner");
                        h.ws_ticks_ingested += 1;
                        h.ws_last_tick_at = Some(now);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => alpaca_open = false,
                },
            }
        }
    });

    let guard_app = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            let (a, now) = (guard_app.clone(), guard_app.host.now());
            let _ = tokio::task::spawn_blocking(move || a.scanner_guard_step(now)).await;
        }
    });

    let app = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(engine::TICK).await;
            let set = app.scanner_settings();
            app.scanner.enabled.store(set.on, SeqCst);
            if !set.on {
                continue;
            }
            let src = get_sources(&app, &sources);
            let now = app.host.now();
            let a = app.clone();
            let _ = tokio::task::spawn_blocking(move || a.scanner_step(&src, &set, now)).await;
        }
    });
}

fn keep_record<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &Arc<Inner<P, M>>,
    st: &mut engine::State,
    table: &Value,
    set: &Settings,
    excluded: &dyn Fn(&str) -> Option<String>,
    now: DateTime<Utc>,
) {
    let day = calendar::scanner_day(now);
    let halts = |s: &str| a.scanner_halts(s, now);
    let ran = |s: &str| {
        a.store()
            .scanner_ran_before(s, &day.to_string(), rules::RAN_BEFORE_PCT)
            .ok()
            .flatten()
    };
    let inp = rules::Inputs {
        halts: &halts,
        ran_before: &ran,
    };
    let mut keep = |e: &rules::Event| {
        let Some(row) = table["rows"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["symbol"] == e.symbol.as_str()))
        else {
            return false;
        };
        if e.kind.is_filtered() && !rules::passes_strict_filter(row, &set.alert_filter) {
            return false;
        }
        let added = a.store().scanner_alert_add(&store::NewAlert {
            snapshot: super::view::snapshot_of(row, &table["preset"]),
            day: day.to_string(),
            at: e.at,
            symbol: e.symbol.clone(),
            kind: e.kind.key().into(),
            price: e.price,
            detail: e.detail.clone(),
            dedupe: e.dedupe.clone(),
            screen_only: e.screen_only,
        });
        if matches!(added, Ok(true)) {
            a.scanner_kept();
        }
        added.is_ok()
    };
    rules::evaluate_kept(st, now, set, excluded, &inp, &mut keep);
    let hits = rules::hits_of(table, st, now, &|r| hidden_why(r, set));
    let _ = a.store().scanner_hits_add_batch(&hits);
    let today_str = day.to_string();
    let mut history_changed = false;
    for (sym, s) in st.syms.iter_mut() {
        let Some(b) = &s.bars else {
            continue;
        };
        if s.bars_saved_at == Some(b.read_at) || b.candles.is_empty() {
            continue;
        }
        if let Ok(changed) = save_candles(a.store(), sym, b, &today_str) {
            s.bars_saved_at = Some(b.read_at);
            history_changed |= changed;
        }
    }
    if history_changed && let Some(c) = a.scanner.history_cache.lock().expect("scanner").as_mut() {
        c.dirty = true;
    }
}

/// True when the history would read differently now: it is made of the bars on a symbol's earlier hit days.
fn save_candles(
    store: &store::Store,
    sym: &str,
    bars: &super::feed::BarVolumes,
    today: &str,
) -> anyhow::Result<bool> {
    let (earlier, todays): (Vec<_>, Vec<_>) = bars
        .candles
        .iter()
        .filter(|c| c.close.is_finite() && c.close > 0.0)
        .map(|c| store::ScannerBar {
            symbol: sym.to_string(),
            day: calendar::ny(c.at).0.to_string(),
            at: c.at,
            open: c.open,
            high: c.high,
            low: c.low,
            close: c.close,
            volume: c.volume,
        })
        .partition(|b| b.day.as_str() < today);
    let put = |b: &[store::ScannerBar]| match bars.tape {
        super::feed::Tape::Whole => store.scanner_bars_put(b),
        super::feed::Tape::OneExchange => store.scanner_bars_fill(b),
    };
    put(&todays)?;
    let changed = put(&earlier)? > 0;
    let first = earlier.iter().map(|b| b.day.as_str()).min();
    Ok(changed && first.is_some_and(|d| store.scanner_hit_between(sym, d, today).unwrap_or(true)))
}

fn daily_alert_on(off: &[String]) -> bool {
    !off.iter().any(|k| k == daily::KIND)
}

/// The daily list, the REACHED alert and its Telegram line, once a symbol a
/// day (the store's row is the record, a restart included). Gives the symbols whose
/// Telegram line said that they meet all five.
fn daily_step<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &Arc<Inner<P, M>>,
    table: &Value,
    st: &engine::State,
    g: &Given,
) -> Vec<String> {
    let (set, now) = (g.settings, g.now);
    let d = &set.daily;
    let alert_on = daily_alert_on(&a.store().scanner_alerts_off());
    if !d.list && !alert_on && !d.telegram {
        return vec![];
    }
    let today = calendar::scanner_day(now);
    if !calendar::is_trading_day(today) {
        return vec![];
    }
    let day = today.to_string();
    let s = a.store();
    let seen = {
        let mut mem = a.scanner.daily.lock().expect("scanner daily");
        if mem.day != Some(today) {
            let Ok(names) = s.daily_names(&day) else {
                return vec![];
            };
            *mem = daily::Mem {
                day: Some(today),
                seen: names.iter().map(|n| n.symbol.clone()).collect(),
                unlisted: names
                    .iter()
                    .filter(|n| !n.listed)
                    .map(|n| n.symbol.clone())
                    .collect(),
                copy: std::mem::take(&mut mem.copy),
                copy_next: mem.copy_next,
                copy_failures: mem.copy_failures,
                delete_failed: std::mem::take(&mut mem.delete_failed),
                webull_others: mem.webull_others,
                ..Default::default()
            };
        }
        mem.seen.clone()
    };
    let reached = daily_reached(a, table, st, g, &seen);
    let mut mem = a.scanner.daily.lock().expect("scanner daily");
    let mut told = vec![];
    for r in reached {
        if mem.seen.contains(&r.symbol) {
            continue;
        }
        match s.daily_reach(&day, &r.symbol, now, r.met, d.line) {
            Ok(true) => {}
            Ok(false) => {
                mem.seen.insert(r.symbol.clone());
                continue;
            }
            Err(_) => continue,
        }
        mem.seen.insert(r.symbol.clone());
        mem.unlisted.insert(r.symbol.clone());
        if alert_on {
            for kept in super::wall::filter_non_screen_only(vec![store::NewAlert {
                snapshot: super::view::snapshot_of(&r.row, &table["preset"]),
                day: day.clone(),
                at: now,
                symbol: r.symbol.clone(),
                kind: daily::KIND.into(),
                price: r.price,
                detail: daily::detail(d.line, r.met),
                dedupe: "day".into(),
                screen_only: false,
            }]) {
                if matches!(s.scanner_alert_add(&kept), Ok(true)) {
                    a.scanner_kept();
                }
            }
        }
        if d.telegram {
            told.push(r);
        }
    }
    if d.list {
        match daily::fill_list(s, today, d.keep_days, &mut mem, now) {
            Ok(n) if n > 0 => {
                let w = format!("{} names on {}", mem.seen.len(), daily::list_name(today));
                mem.say(w);
            }
            Ok(_) => {}
            Err(e) => mem.say(e),
        }
    }
    drop(mem);
    if !told.is_empty() {
        tell_telegram(a, daily::telegram_text(d.line, &told));
    }
    let five = told.into_iter().filter(|r| r.met == daily::ALL);
    five.map(|r| r.symbol).collect()
}

fn tell_telegram<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &Arc<Inner<P, M>>,
    text: String,
) {
    let h = a.host.clone();
    std::thread::spawn(move || {
        let send = |t: &str| h.send_message(t);
        let wait = || std::thread::sleep(daily::TELEGRAM_EVERY);
        if let Err(e) = daily::send_retrying(&text, &send, &wait) {
            h.note_not_sent(&text, &e);
        }
    });
}

/// A stock that meets all five pillars, whether or not it is on a list: once a day each, an alert
/// that every page shows at once. The screen's own count, so Alpaca's headline makes a pillar
/// here; the Telegram line goes only when the count holds without it, and not after one that
/// already said 5/5 (`told`).
fn five_step<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &Arc<Inner<P, M>>,
    table: &Value,
    st: &engine::State,
    g: &Given,
    told: &[String],
) {
    let kind = rules::Kind::AllFive.key();
    let today = calendar::scanner_day(g.now);
    let hidden = &g.settings.hide_countries;
    let rows = table["rows"].as_array().into_iter().flatten();
    let all: Vec<(&Value, daily::Reach)> = rows
        .filter_map(|r| Some((r, daily::reach(r, daily::ALL, hidden)?)))
        .collect();
    if all.is_empty()
        || !calendar::is_trading_day(today)
        || a.store().scanner_alerts_off().iter().any(|k| k == kind)
    {
        return;
    }
    let mut lines = vec![];
    for (row, r) in all {
        {
            let mut mem = a.scanner.daily.lock().expect("scanner daily");
            if mem.five_day != Some(today) {
                mem.five_day = Some(today);
                mem.five.clear();
            }
            if !mem.five.insert(r.symbol.clone()) {
                continue;
            }
        }
        match keep_five(a, table, row, &r, g.now) {
            Ok(true) => {}
            // Told before a restart.
            Ok(false) => continue,
            Err(_) => {
                let mut mem = a.scanner.daily.lock().expect("scanner daily");
                mem.five.remove(&r.symbol);
                continue;
            }
        }
        a.tell_screens(json!({"five": {
            "symbol": r.symbol,
            "change": r.change_pct.map(|c| format!("{c:+.1}%")),
            "words": super::view::five_words(row),
            "at": g.now,
        }}));
        if g.settings.daily.telegram && !told.contains(&r.symbol) {
            lines.extend(
                clean_row(a, row, st, g).and_then(|c| daily::reach(&c, daily::ALL, hidden)),
            );
        }
    }
    if !lines.is_empty() {
        tell_telegram(a, daily::five_text(&lines));
    }
}

/// Keeps that alert for the screen, marked when a screen-only headline is in it, and sends nothing.
fn keep_five<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &Arc<Inner<P, M>>,
    table: &Value,
    row: &Value,
    r: &daily::Reach,
    now: DateTime<Utc>,
) -> anyhow::Result<bool> {
    let on_screen = |v: &Value| super::wall::json_news_is_screen_only(v);
    let added = a.store().scanner_alert_add(&store::NewAlert {
        snapshot: super::view::snapshot_of(row, &table["preset"]),
        day: calendar::scanner_day(now).to_string(),
        at: now,
        symbol: r.symbol.clone(),
        kind: rules::Kind::AllFive.key().into(),
        price: r.price,
        detail: "meets all five pillars".into(),
        dedupe: "day".into(),
        screen_only: on_screen(&row["news"]) || on_screen(&row["news_lane"]),
    })?;
    if added {
        a.scanner_kept();
    }
    Ok(added)
}

/// The row as it reads with screen-only news put aside, as ASKJ's table has it; the screen's own
/// where its readings hold none.
fn clean_row<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &Arc<Inner<P, M>>,
    row: &Value,
    st: &engine::State,
    g: &Given,
) -> Option<Value> {
    let sym = row["symbol"].as_str()?;
    let Some(s) = st
        .syms
        .get(sym)
        .filter(|s| super::panel::sym_has_screen_only(s))
    else {
        return Some(row.clone());
    };
    let since = super::sources::news_since(g.now, g.settings.news_hours);
    let th = g.settings.preset.thresholds(&g.settings.my_own);
    let asked =
        |x: &str| (g.news_asked)(x).filter(|(src, _)| !super::wall::is_screen_only_source(src));
    let clean_g = Given {
        news_asked: &asked,
        ..*g
    };
    let mut s = s.clone();
    a.scanner_clean_sym(sym, &mut s, g.now, since);
    let mut out = engine::row_json(sym, &s, &clean_g, &th);
    out["rank"] = row["rank"].clone();
    out["theme"] = row["theme"].clone();
    Some(out)
}

/// The symbols at the line that were not seen today. Every row within one
/// pillar of it is read (putting news aside moves MET by one at most): a row
/// whose readings hold a screen-only headline is built again from its
/// readings with that news put aside, as ASKJ's table is; the others are
/// the screen's rows.
fn daily_reached<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &Arc<Inner<P, M>>,
    table: &Value,
    st: &engine::State,
    g: &Given,
    seen: &std::collections::BTreeSet<String>,
) -> Vec<daily::Reach> {
    let line = g.settings.daily.line;
    let near = u64::from(line.saturating_sub(1));
    table["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["score"]["met"].as_u64().is_some_and(|m| m >= near))
        .filter(|r| r["symbol"].as_str().is_some_and(|x| !seen.contains(x)))
        .filter_map(|r| daily::reach(&clean_row(a, r, st, g)?, line, &g.settings.hide_countries))
        .collect()
}

/// The copy of the day's list at Webull, on its own loop so a slow or
/// failing Webull never holds the scanner.
fn daily_copy_step<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &Arc<Inner<P, M>>,
    now: DateTime<Utc>,
) {
    let set = a.scanner_settings();
    if !set.on || !set.daily.list {
        return;
    }
    let today = calendar::scanner_day(now);
    if a.scanner
        .daily
        .lock()
        .expect("scanner daily")
        .copy_next
        .is_some_and(|t| now < t)
    {
        return;
    }
    let round = match a.daily_list_copier() {
        Err(e) => daily::Round {
            error: Some(format!("not asked: {e}")),
            ..Default::default()
        },
        Ok(copier) => {
            let ledger = a.scanner.copy_ledger.clone();
            let mut room = || {
                if ledger.used(now) >= daily::COPY_PER_MINUTE {
                    return false;
                }
                ledger.note(now);
                true
            };
            let mut failed =
                std::mem::take(&mut a.scanner.daily.lock().expect("scanner daily").delete_failed);
            let round = daily::copy_round(a.store(), &copier, today, now, &mut room, &mut failed);
            let mut mem = a.scanner.daily.lock().expect("scanner daily");
            mem.delete_failed = failed;
            if round.others.is_some() {
                mem.webull_others = round.others;
            }
            round
        }
    };
    let mut mem = a.scanner.daily.lock().expect("scanner daily");
    mem.copy.last_tried = Some(now);
    mem.copy.rows += round.copied;
    match &round.error {
        None => {
            mem.copy_failures = 0;
            mem.copy_next = None;
            mem.copy.last_ok = Some(now);
            mem.copy.words = if round.said.is_empty() {
                "answered".into()
            } else {
                format!("answered; {}", round.said.join("; "))
            };
        }
        Some(e) => {
            let mins = super::wide::BACKOFF_MINS;
            let wait = mins[mem.copy_failures.min(mins.len() - 1)];
            mem.copy_failures += 1;
            mem.copy_next = Some(now + chrono::Duration::minutes(wait));
            mem.copy.words = format!("{e}; tried again in {wait} min");
        }
    }
}

fn off_json(s: &Settings, now: DateTime<Utc>) -> Value {
    json!({
        "on": false,
        "preset": s.preset,
        "thresholds": s.preset.thresholds(&s.my_own),
        "relvol_days": s.relvol_days,
        "news_hours": s.news_hours,
        "floor_settings": super::view::floor_settings_json(&s.floors, now),
        "pm_vol_min_pct": s.pm_vol_min_pct,
        "alert_filter": s.alert_filter,
        "show_collapsed": s.show_collapsed,
        "collapsed_hidden": 0,
        "show_outside_price": s.show_outside_price,
        "outside_price_hidden": 0,
        "show_stale": s.show_stale,
        "stale_hidden": 0,
        "hide_countries": s.hide_countries,
        "country_hidden": 0,
        "outside_pillars": [],
        "dropped": [],
        "news_lane": "all",
        "news_lanes": super::view::NEWS_LANES,
        "news_lane_counts": {"all": 0, "fresh": 0, "older": 0, "none": 0},
        "min_atr_mult": Value::Null,
        "rows": [],
        "themes": [],
        "reversal_lane": {"view_only": true, "count": 0, "rows": []},
        "words": "the scanner is off (Setup); nothing is asked",
    })
}

fn refresh_dynamic_row(r: &mut Value, s: &Settings, th: &Thresholds, now: DateTime<Utc>) {
    let fc = super::view::check_floors(
        r["dollar_volume"].as_f64(),
        r["spread_pct"].as_f64(),
        &s.floors,
        now,
    );
    if let Some(at_str) = r["print_at"].as_str()
        && let Ok(at) = DateTime::parse_from_rfc3339(at_str)
    {
        r["print_stale"] = json!(pillars::print_stale(Some(at.with_timezone(&Utc)), now));
    }
    r["below_floor"] = json!(fc.below);
    r["floor_reasons"] = json!(fc.reasons);
    r["floor_reason"] = json!(fc.reason);
    r["dead"] = json!(r["print_stale"] == true || fc.below);
    r["outside_price"] = json!(
        r["price"]
            .as_f64()
            .is_some_and(|px| px < th.price_min || px > th.price_max)
    );
    r["pm_valid_min_pct"] = json!(s.pm_vol_min_pct);
    r["pm_levels_valid"] = json!(
        r["pm_volume"].as_f64().is_some()
            && r["pm_vol_pct"]
                .as_f64()
                .is_some_and(|p| p >= s.pm_vol_min_pct)
    );
}

fn refresh_row_news<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    r: &mut Value,
    s: &Settings,
    now: DateTime<Utc>,
    stored: &std::collections::BTreeMap<String, Vec<store::NewsRow>>,
) {
    if r["news"]["state"] != "not_checked" {
        return;
    }
    let Some(sym) = r["symbol"].as_str().map(str::to_string) else {
        return;
    };
    let since = super::sources::news_since(now, s.news_hours);
    let stored = stored.get(&sym).map(Vec::as_slice).unwrap_or_default();
    let snap = super::sources::news_snapshot_of(stored, now);
    match super::sources::news_of(stored, since) {
        found @ super::feed::News::Found { .. } => {
            r["news_lane"] = super::view::news_lane(&found, snap.latest.as_ref(), now);
            r["news"] = json!(found);
            r["catalyst"] = super::view::catalyst(&r["news"], snap.latest.as_ref());
        }
        super::feed::News::NotChecked { .. } => {
            if let Some((source, asked_at)) = app.scanner_asked(&sym, now) {
                let none = super::feed::News::NoneFound {
                    screen_only: store::is_screen_only_source(&source),
                    source,
                    asked_at,
                };
                r["news_lane"] = super::view::news_lane(&none, snap.latest.as_ref(), now);
                r["news"] = json!(none);
                r["catalyst"] = super::view::catalyst(&r["news"], None);
            }
        }
        other => {
            r["news_lane"] = super::view::news_lane(&other, snap.latest.as_ref(), now);
            r["news"] = json!(other);
            r["catalyst"] = super::view::catalyst(&r["news"], snap.latest.as_ref());
        }
    }
}

#[derive(Deserialize)]
pub struct ViewQ {
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    news_lane: Option<String>,
    #[serde(default)]
    min_atr_mult: Option<f64>,
}

pub async fn view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ViewQ>,
) -> Answer {
    app.require(&headers)?;
    let asked = q.sort.as_deref().unwrap_or("auto").to_string();
    if asked != "auto" && !engine::SORTS.contains(&asked.as_str()) {
        return Err(ApiError::bad(format!(
            "sort: auto, {}",
            engine::SORTS.join(", ")
        )));
    }
    let lane = q.news_lane.as_deref().unwrap_or("all").to_string();
    if !super::view::NEWS_LANES.contains(&lane.as_str()) {
        return Err(ApiError::bad("news_lane: all, fresh, older, none"));
    }
    let min_atr_mult = match q.min_atr_mult {
        Some(x) if !x.is_finite() || !(0.0..=100.0).contains(&x) => {
            return Err(ApiError::bad("min_atr_mult: 0 to 100"));
        }
        Some(x) if x > 0.0 => Some(x),
        _ => None,
    };
    let v = tokio::task::spawn_blocking(move || {
        let mut v = build_view(&app, &asked, &lane, min_atr_mult)?;
        v["light"] = app.scanner_light();
        Ok::<Value, ApiError>(v)
    })
    .await
    .map_err(|e| ApiError::new(axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(v))
}

fn build_view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    asked: &str,
    lane: &str,
    min_atr_mult: Option<f64>,
) -> Result<Value, ApiError> {
    let s = app.scanner_settings();
    let now = app.host.now();
    let ob = app.overnight_band_settings().to_json();
    let by = engine::sort_for(asked, s.preset);
    let daily_v = daily::json(
        &s.daily,
        daily_alert_on(&app.store().scanner_alerts_off()),
        &app.scanner.daily.lock().expect("scanner daily"),
        calendar::scanner_day(now),
    );
    if !s.on {
        let mut v = off_json(&s, now);
        v["overnight_band"] = ob;
        v["daily"] = daily_v;
        return Ok(v);
    }
    let t = app.scanner.table.lock().expect("scanner").clone();
    let mut v = t.as_deref().cloned().unwrap_or_else(|| {
        let mut v = off_json(&s, now);
        v["on"] = json!(true);
        v["words"] = json!("on; the first read is under way");
        v
    });
    let th = s.preset.thresholds(&s.my_own);
    v["preset"] = json!(s.preset);
    v["thresholds"] = json!(th);
    v["hours"] = json!(super::view::hours_badge(th.hours, now));
    v["floor_settings"] = super::view::floor_settings_json(&s.floors, now);
    v["pm_vol_min_pct"] = json!(s.pm_vol_min_pct);
    v["alert_filter"] = json!(s.alert_filter);
    let mut collapsed_hidden = 0usize;
    let mut outside_price_hidden = 0usize;
    let mut stale_hidden = 0usize;
    let mut lane_counts = json!({"all": 0, "fresh": 0, "older": 0, "none": 0});
    let mut themes_summary = json!([]);
    let rev_all = t
        .as_ref()
        .and_then(|t| t["reversal_lane"]["rows"].as_array())
        .map_or(&[][..], Vec::as_slice);
    let mut lane_only_hidden = 0usize;
    if let Some(rev_rows) = v["reversal_lane"]["rows"].as_array_mut() {
        rev_rows.retain(|r| !super::view::country_hidden(r, &s.hide_countries));
        for r in rev_rows.iter_mut() {
            refresh_dynamic_row(r, &s, &th, now);
        }
    }
    if let Some(rows) = v["rows"].as_array_mut() {
        for r in rows.iter_mut() {
            refresh_dynamic_row(r, &s, &th, now);
        }
    }
    let ask: Vec<String> = [&v["reversal_lane"]["rows"], &v["rows"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .filter(|r| r["news"]["state"] == "not_checked")
        .filter_map(|r| r["symbol"].as_str().map(str::to_string))
        .collect();
    let stored = app
        .store()
        .news_screen_each(&ask, NEWS_TICK_ROWS)
        .unwrap_or_default();
    if let Some(rev_rows) = v["reversal_lane"]["rows"].as_array_mut() {
        for r in rev_rows.iter_mut() {
            refresh_row_news(app, r, &s, now, &stored);
        }
        engine::sort_reversal_rows(rev_rows);
        let n = rev_rows.len();
        v["reversal_lane"]["count"] = json!(n);
    }
    let mut country_hidden = 0usize;
    let mut outside_pillars: Vec<Value> = vec![];
    let mut dropped: Vec<Value> = vec![];
    if let Some(rows) = v["rows"].as_array_mut() {
        for r in rows.iter_mut() {
            refresh_row_news(app, r, &s, now, &stored);
            r["setup_pct"] = super::view::setup_pct(r, th.relvol_min);
        }
        (outside_pillars, dropped) = sub_lists(rows, &s.hide_countries, &th);
        (collapsed_hidden, outside_price_hidden, stale_hidden) =
            apply_switch_filters(rows, &s, min_atr_mult, lane);
        lane_only_hidden = lane_only_country_hidden(rev_all, rows, &s.hide_countries);
        country_hidden = hide_by_country(rows, &s.hide_countries, min_atr_mult, lane);
        drop_listed(&mut dropped, rows, &outside_pillars);
        engine::sort_rows(rows, "rank").map_err(ApiError::bad)?;
        for (idx, r) in rows.iter_mut().enumerate() {
            r["rank"] = json!(idx + 1);
        }
        if let Some(min_atr) = min_atr_mult {
            rows.retain(|r| r["atr_multiple"].as_f64().is_some_and(|m| m >= min_atr));
        }
        lane_counts = super::view::news_lane_counts(rows);
        if lane != "all" {
            rows.retain(|r| r["news_lane"]["lane"].as_str() == Some(lane));
        }
        themes_summary = json!(super::view::assign_themes(rows));
        engine::sort_rows(rows, by).map_err(ApiError::bad)?;
        let day = calendar::scanner_day(app.host.now()).to_string();
        if let Ok(counts) = app.store().checklist_day_counts(&day) {
            for r in rows.iter_mut() {
                if let Some(sym) = r["symbol"].as_str()
                    && let Some(&(checked, total)) = counts.get(sym)
                {
                    r["checklist"] = json!({"checked": checked, "total": total});
                }
            }
        }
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
        v["nothing_meets"] = json!(nothing);
        v["one_short_count"] = json!(one_short);
        v["empty_words"] = json!(empty_words);
    }
    v["show_collapsed"] = json!(s.show_collapsed);
    v["collapsed_hidden"] = json!(collapsed_hidden);
    v["show_outside_price"] = json!(s.show_outside_price);
    v["outside_price_hidden"] = json!(outside_price_hidden);
    v["show_stale"] = json!(s.show_stale);
    v["stale_hidden"] = json!(stale_hidden);
    v["hide_countries"] = json!(s.hide_countries);
    v["country_hidden"] = json!(country_hidden + lane_only_hidden);
    v["outside_pillars"] = Value::Array(outside_pillars);
    v["dropped"] = Value::Array(dropped);
    v["themes"] = themes_summary;
    v["news_lane"] = json!(lane);
    v["news_lanes"] = json!(super::view::NEWS_LANES);
    v["news_lane_counts"] = lane_counts;
    v["min_atr_mult"] = json!(min_atr_mult);
    v["sort"] = json!(by);
    v["sort_asked"] = json!(asked);
    v["sorts"] = json!(engine::SORTS);
    v["overnight_band"] = ob;
    v["feeds"][daily::COPY_FEED] = daily_v["copy"].clone();
    v["daily"] = daily_v;
    Ok(v)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwitchBody {
    on: bool,
    #[serde(default)]
    confirm: bool,
}

pub async fn switch<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SwitchBody>,
) -> Answer {
    app.require(&headers)?;
    if b.on && !b.confirm {
        return Err(ApiError::bad("turning the scanner on takes a confirm"));
    }
    app.store()
        .set_scanner_setting(engine::ON, if b.on { "true" } else { "false" }, BY)?;
    app.log(
        "/api/setup/scanner",
        peer,
        if b.on { "scanner on" } else { "scanner off" },
    );
    Ok(Json(
        json!({"saved": true, "on": app.scanner_settings().on}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsBody {
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    relvol_days: Option<usize>,
    #[serde(default)]
    news_hours: Option<u32>,
    #[serde(default)]
    my_own: Option<Thresholds>,
    #[serde(default)]
    alerts_off: Option<Vec<String>>,
    #[serde(default)]
    sound_off: Option<bool>,
    #[serde(default)]
    floors: Option<engine::Floors>,
    #[serde(default)]
    pm_vol_min_pct: Option<f64>,
    #[serde(default)]
    alert_filter: Option<engine::AlertFilter>,
    #[serde(default)]
    overnight_band: Option<crate::alert_pack::OvernightBandSettings>,
    #[serde(default)]
    show_collapsed: Option<bool>,
    #[serde(default)]
    show_outside_price: Option<bool>,
    #[serde(default)]
    show_stale: Option<bool>,
    #[serde(default)]
    hide_countries: Option<Vec<String>>,
    #[serde(default)]
    daily_line: Option<u8>,
    #[serde(default)]
    daily_list: Option<bool>,
    #[serde(default)]
    daily_alert: Option<bool>,
    #[serde(default)]
    daily_telegram: Option<bool>,
    #[serde(default)]
    daily_keep: Option<u32>,
}

pub async fn set<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SettingsBody>,
) -> Answer {
    app.require(&headers)?;
    let preset = match &b.preset {
        Some(p) => {
            Some(Preset::parse(p).ok_or_else(|| ApiError::bad("preset: 5 PILLARS or A QUALITY"))?)
        }
        None => None,
    };
    if let Some(d) = b.relvol_days
        && !pillars::RELVOL_DAYS.contains(&d)
    {
        return Err(ApiError::bad("relative volume days: 30 or 50"));
    }
    if let Some(n) = b.news_hours {
        engine::news_hours_ok(n).map_err(ApiError::bad)?;
    }
    if let Some(t) = &b.my_own {
        pillars::thresholds_ok(t).map_err(ApiError::bad)?;
    }
    if let Some(fl) = &b.floors {
        engine::floors_ok(fl).map_err(ApiError::bad)?;
    }
    if let Some(p) = b.pm_vol_min_pct {
        engine::pm_vol_min_ok(p).map_err(ApiError::bad)?;
    }
    if let Some(af) = &b.alert_filter {
        engine::alert_filter_ok(af).map_err(ApiError::bad)?;
    }
    if let Some(ob) = &b.overnight_band {
        crate::alert_pack::overnight_band_ok(ob).map_err(ApiError::bad)?;
    }
    let hide_countries = b.hide_countries.as_ref().map(|c| {
        let mut c: Vec<String> = c.iter().map(|x| x.trim().to_ascii_uppercase()).collect();
        c.sort();
        c.dedup();
        c
    });
    if let Some(c) = &hide_countries {
        engine::hide_countries_ok(c).map_err(ApiError::bad)?;
    }
    if let Some(k) = &b.alerts_off
        && let Some(bad) = k.iter().find(|k| rules::Kind::parse(k).is_none())
    {
        return Err(ApiError::bad(format!(
            "alert kind {bad:?}: not one of ours"
        )));
    }
    if let Some(n) = b.daily_line {
        engine::daily_line_ok(n).map_err(ApiError::bad)?;
    }
    if let Some(n) = b.daily_keep {
        engine::daily_keep_ok(n).map_err(ApiError::bad)?;
    }
    let s = app.store();
    if b.alerts_off.is_some() || b.daily_alert.is_some() {
        let mut k = b
            .alerts_off
            .clone()
            .unwrap_or_else(|| s.scanner_alerts_off());
        match b.daily_alert {
            Some(true) => k.retain(|x| x != daily::KIND),
            Some(false) => k.push(daily::KIND.into()),
            None => {}
        }
        k.sort();
        k.dedup();
        s.set_scanner_setting("alerts_off", &k.join(","), BY)?;
    }
    if let Some(n) = b.daily_line {
        s.set_scanner_setting(engine::DAILY_LINE, &n.to_string(), BY)?;
    }
    if let Some(on) = b.daily_list {
        s.set_scanner_setting(engine::DAILY_LIST, &on.to_string(), BY)?;
    }
    if let Some(on) = b.daily_telegram {
        s.set_scanner_setting(engine::DAILY_TELEGRAM, &on.to_string(), BY)?;
    }
    if let Some(n) = b.daily_keep {
        s.set_scanner_setting(engine::DAILY_KEEP, &n.to_string(), BY)?;
    }
    if let Some(m) = b.sound_off {
        s.set_scanner_setting(engine::SOUND_OFF, &m.to_string(), BY)?;
    }
    if let Some(p) = preset {
        s.set_scanner_setting(engine::PRESET, p.words(), BY)?;
    }
    if let Some(d) = b.relvol_days {
        s.set_scanner_setting(engine::RELVOL_DAYS, &d.to_string(), BY)?;
    }
    if let Some(n) = b.news_hours {
        s.set_scanner_setting(engine::NEWS_HOURS, &n.to_string(), BY)?;
    }
    if let Some(t) = &b.my_own {
        s.set_scanner_setting(
            engine::MY_OWN,
            &serde_json::to_string(t).unwrap_or_default(),
            BY,
        )?;
    }
    if let Some(fl) = &b.floors {
        s.set_scanner_setting(
            engine::FLOOR_DOLLAR_VOL,
            &fl.min_dollar_volume.to_string(),
            BY,
        )?;
        s.set_scanner_setting(
            engine::FLOOR_SPREAD_REG_PCT,
            &fl.spread_max_regular_pct.to_string(),
            BY,
        )?;
        s.set_scanner_setting(
            engine::FLOOR_SPREAD_EXT_PCT,
            &fl.spread_max_ext_pct.to_string(),
            BY,
        )?;
    }
    if let Some(p) = b.pm_vol_min_pct {
        s.set_scanner_setting(engine::PM_VOL_MIN_PCT, &p.to_string(), BY)?;
    }
    if let Some(af) = &b.alert_filter {
        let mut af = af.clone();
        af.silent_kinds.clear();
        s.set_scanner_setting(
            engine::ALERT_FILTER,
            &serde_json::to_string(&af).unwrap_or_default(),
            BY,
        )?;
    }
    if let Some(ob) = &b.overnight_band {
        s.set_scanner_setting(
            crate::alert_pack::OVERNIGHT_BAND_KEY,
            &serde_json::to_string(ob).unwrap_or_default(),
            BY,
        )?;
    }
    if let Some(sc) = b.show_collapsed {
        s.set_scanner_setting(engine::SHOW_COLLAPSED, &sc.to_string(), BY)?;
    }
    if let Some(sop) = b.show_outside_price {
        s.set_scanner_setting(engine::SHOW_OUTSIDE_PRICE, &sop.to_string(), BY)?;
    }
    if let Some(ss) = b.show_stale {
        s.set_scanner_setting(engine::SHOW_STALE, &ss.to_string(), BY)?;
    }
    if let Some(c) = &hide_countries {
        s.set_scanner_setting(
            engine::HIDE_COUNTRIES,
            &serde_json::to_string(c).unwrap_or_default(),
            BY,
        )?;
    }
    app.log("/api/scanner/settings", peer, "saved");
    let now = app.scanner_settings();
    Ok(Json(json!({
        "saved": true,
        "preset": now.preset,
        "thresholds": now.preset.thresholds(&now.my_own),
        "relvol_days": now.relvol_days,
        "news_hours": now.news_hours,
        "my_own": now.my_own,
        "floor_settings": super::view::floor_settings_json(&now.floors, app.host.now()),
        "pm_vol_min_pct": now.pm_vol_min_pct,
        "alert_filter": now.alert_filter,
        "show_collapsed": now.show_collapsed,
        "show_outside_price": now.show_outside_price,
        "show_stale": now.show_stale,
        "hide_countries": now.hide_countries,
        "overnight_band": app.overnight_band_settings().to_json(),
        "alerts_off": s.scanner_alerts_off(),
        "sound": now.sound,
        "daily": now.daily,
        "daily_alert": daily_alert_on(&s.scanner_alerts_off()),
    })))
}

pub(crate) fn apply_switch_filters(
    rows: &mut Vec<Value>,
    s: &Settings,
    min_atr_mult: Option<f64>,
    lane: &str,
) -> (usize, usize, usize) {
    let passes_view_filters = |r: &Value| {
        min_atr_mult.is_none_or(|min_atr| r["atr_multiple"].as_f64().is_some_and(|m| m >= min_atr))
            && (lane == "all" || r["news_lane"]["lane"].as_str() == Some(lane))
    };
    let mut collapsed_hidden = 0usize;
    let mut outside_price_hidden = 0usize;
    let mut stale_hidden = 0usize;
    if !s.show_collapsed {
        rows.retain(|r| {
            let hide = r["collapsed"]["flagged"] == true;
            if hide && passes_view_filters(r) {
                collapsed_hidden += 1;
            }
            !hide
        });
    }
    if !s.show_outside_price {
        rows.retain(|r| {
            let hide = r["outside_price"] == true;
            if hide && passes_view_filters(r) {
                outside_price_hidden += 1;
            }
            !hide
        });
    }
    if !s.show_stale {
        rows.retain(|r| {
            let hide = engine::row_is_dead(r);
            if hide && passes_view_filters(r) {
                stale_hidden += 1;
            }
            !hide
        });
    }
    (collapsed_hidden, outside_price_hidden, stale_hidden)
}

pub(crate) fn hide_by_country(
    rows: &mut Vec<Value>,
    hidden: &[String],
    min_atr_mult: Option<f64>,
    lane: &str,
) -> usize {
    let mut n = 0usize;
    rows.retain(|r| {
        let hide = super::view::country_hidden(r, hidden);
        if hide
            && min_atr_mult.is_none_or(|m| r["atr_multiple"].as_f64().is_some_and(|x| x >= m))
            && (lane == "all" || r["news_lane"]["lane"].as_str() == Some(lane))
        {
            n += 1;
        }
        !hide
    });
    n
}

/// Names the country switch hides from the reversal lane that the table's
/// own count does not hold (each name once).
pub(crate) fn lane_only_country_hidden(rev: &[Value], rows: &[Value], hidden: &[String]) -> usize {
    let sym = |r: &Value| r["symbol"].as_str().map(str::to_string);
    let in_rows: std::collections::BTreeSet<String> = rows
        .iter()
        .filter(|r| super::view::country_hidden(r, hidden))
        .filter_map(sym)
        .collect();
    rev.iter()
        .filter(|r| super::view::country_hidden(r, hidden))
        .filter_map(sym)
        .filter(|s| !in_rows.contains(s))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

/// OUTSIDE THE PILLARS, and each name up past the line with why a hide switch
/// takes it out. Read before the switches; `drop_listed` then leaves DROPPED.
pub(crate) fn sub_lists(
    all: &[Value],
    hidden: &[String],
    th: &Thresholds,
) -> (Vec<Value>, Vec<Value>) {
    let outside: Vec<Value> = all
        .iter()
        .filter(|r| super::view::outside_pillars(r, th.price_max))
        .filter(|r| !super::view::country_hidden(r, hidden))
        .cloned()
        .collect();
    let up = all
        .iter()
        .filter(|r| r["change_pct"].as_f64().is_some_and(|c| c >= th.up_min_pct))
        .map(|r| {
            json!({
                "symbol": r["symbol"],
                "change_pct": r["change_pct"],
                "price": r["price"],
                "reasons": super::view::drop_reasons(r, th.price_min, th.price_max, hidden),
            })
        })
        .collect();
    (outside, up)
}

fn drop_listed(up: &mut Vec<Value>, shown: &[Value], outside: &[Value]) {
    let listed: std::collections::HashSet<&str> = shown
        .iter()
        .chain(outside)
        .filter_map(|x| x["symbol"].as_str())
        .collect();
    up.retain(|r| r["symbol"].as_str().is_none_or(|s| !listed.contains(s)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_or_corrected_bar_of_an_earlier_hit_day_asks_for_the_history_again() {
        let store = store::Store::open_in_memory().unwrap();
        let hit = |day: u32| {
            let date = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
            store
                .scanner_hit_add(&store::Hit {
                    day: date.to_string(),
                    symbol: "ABCD".into(),
                    at: calendar::ny_time(date, 10, 0),
                    rank: Some(1),
                    change_pct: Some(40.0),
                    met: 5,
                    is_hit: true,
                    shown: "5 / 5".into(),
                    price: Some(5.1),
                    snapshot: json!({}),
                })
                .unwrap();
        };
        hit(4);
        let of = |day: u32, close: f64, volume: f64| super::super::feed::CandleBar {
            at: calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, day).unwrap(), 10, 0),
            open: 5.0,
            high: 5.5,
            low: 4.9,
            close,
            volume,
        };
        let bar = |day: u32, close: f64| of(day, close, 1000.0);
        use super::super::feed::{BarVolumes, CandleBar, Tape};
        let read = |c: &[CandleBar], tape: Tape| BarVolumes {
            bars: vec![],
            candles: c.to_vec(),
            minutes: 5,
            source: "stand-in",
            tape,
            read_at: c[0].at,
        };
        let put = |sym: &str, c: &[CandleBar], tape: Tape| {
            save_candles(&store, sym, &read(c, tape), "2026-12-07").unwrap()
        };
        let save = |c: &[CandleBar]| put("ABCD", c, Tape::Whole);
        assert!(save(&[bar(4, 5.1), bar(7, 6.0)]));
        assert!(!save(&[bar(4, 5.1), bar(7, 6.0)]), "read again, the same");
        assert!(!save(&[bar(4, 5.1), bar(7, 6.4)]), "only today moved");
        assert!(
            save(&[bar(4, 5.2), bar(7, 6.4)]),
            "an earlier day corrected"
        );
        let one = [of(4, 5.9, 40.0), of(7, 6.5, 40.0), of(8, 6.6, 40.0)];
        assert!(!put("ABCD", &one, Tape::OneExchange));
        let mut kept = vec![];
        store
            .scanner_bars_for_prior_hit_days("2026-12-01", "2026-12-08", |b| kept.push(b.close))
            .unwrap();
        assert_eq!(kept, [5.2]);
        assert_eq!(store.scanner_bars_count("2026-12-01").unwrap(), 3);
        hit(7);
        hit(8);
        kept.clear();
        store
            .scanner_bars_for_prior_hit_days("2026-12-07", "2026-12-09", |b| kept.push(b.close))
            .unwrap();
        assert_eq!(kept, [6.4, 6.6], "one exchange's only where there was none");
        assert!(
            !put("WXYZ", &[bar(4, 5.1), bar(7, 6.0)], Tape::Whole),
            "never a hit, so in no history"
        );
    }

    #[test]
    fn hidden_counts_reflect_min_atr_and_news_lane_filters_without_double_counting_overlaps() {
        let mk = |sym: &str, col: bool, out_px: bool, dead: bool, atr: f64, lane: &str| {
            json!({
                "symbol": sym,
                "collapsed": {"flagged": col},
                "outside_price": out_px,
                "dead": dead,
                "print_stale": dead,
                "below_floor": false,
                "atr_multiple": atr,
                "news_lane": {"lane": lane},
            })
        };
        let seed = vec![
            mk("KEEP", false, false, false, 3.5, "fresh"),
            mk("COL_ALL", true, true, true, 3.0, "fresh"),
            mk("COL_LOW_ATR", true, false, false, 1.1, "fresh"),
            mk("COL_OLDER", true, false, false, 4.0, "older"),
            mk("OUT_AND_DEAD", false, true, true, 2.5, "fresh"),
            mk("OUT_NONE", false, true, false, 2.8, "none"),
            mk("DEAD_FRESH", false, false, true, 2.2, "fresh"),
            mk("DEAD_LOW_ATR", false, false, true, 0.8, "fresh"),
        ];

        let mut s = Settings {
            on: true,
            show_collapsed: false,
            show_outside_price: false,
            show_stale: false,
            ..Default::default()
        };

        let mut r_all = seed.clone();
        assert_eq!(apply_switch_filters(&mut r_all, &s, None, "all"), (3, 2, 2));

        let mut r_filt = seed.clone();
        assert_eq!(
            apply_switch_filters(&mut r_filt, &s, Some(2.0), "fresh"),
            (1, 1, 1)
        );
        let kept: Vec<&str> = r_filt
            .iter()
            .map(|r| r["symbol"].as_str().unwrap())
            .collect();
        assert_eq!(kept, vec!["KEEP"]);

        s.show_collapsed = true;
        let mut r_col_on = seed;
        assert_eq!(
            apply_switch_filters(&mut r_col_on, &s, Some(2.0), "fresh"),
            (0, 2, 1)
        );
    }

    #[test]
    fn hidden_countries_are_counted_and_the_sub_lists_name_every_dropped_name_once() {
        let mk = |sym: &str, chg: f64, px: f64, ctry: &str, news: &str| {
            json!({
                "symbol": sym, "change_pct": chg, "price": px,
                "news": {"state": news}, "news_lane": {"lane": "fresh"},
                "dead": false, "print_stale": false, "below_floor": false,
                "collapsed": {"flagged": false}, "outside_price": px > 20.0,
                "listing": {"country": {"code": ctry}},
            })
        };
        let all = vec![
            mk("KEEP", 30.0, 5.0, "US", "found"),
            mk("CHNA", 40.0, 4.0, "CN", "found"),
            mk("BIGG", 20.0, 45.0, "US", "found"),
            mk("BIGN", 25.0, 45.0, "US", "none_found"),
            mk("SLOW", 3.0, 45.0, "US", "none_found"),
            mk("CNBG", 20.0, 45.0, "CN", "found"),
        ];
        let s = Settings {
            on: true,
            hide_countries: vec!["CN".into()],
            ..Default::default()
        };
        let mut rows = all.clone();
        apply_switch_filters(&mut rows, &s, None, "all");
        assert_eq!(
            hide_by_country(&mut rows, &s.hide_countries, None, "all"),
            1
        );
        let syms = |v: &[Value]| {
            v.iter()
                .map(|r| r["symbol"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(syms(&rows), vec!["KEEP"]);
        let (outside, mut dropped) = sub_lists(&all, &s.hide_countries, &pillars::FIVE_PILLARS);
        drop_listed(&mut dropped, &rows, &outside);
        assert_eq!(
            syms(&outside),
            vec!["BIGG"],
            "a hidden country is not outside"
        );
        assert_eq!(syms(&dropped), vec!["CHNA", "BIGN", "CNBG"]);
        assert_eq!(dropped[0]["reasons"], json!(["country hidden"]));
        assert_eq!(dropped[1]["reasons"], json!(["outside price"]));
        assert!(
            dropped[2]["reasons"]
                .as_array()
                .unwrap()
                .contains(&json!("country hidden"))
        );
        assert!(engine::hide_countries_ok(&["CN".into(), "IL".into()]).is_ok());
        assert!(engine::hide_countries_ok(&["China".into()]).is_err());
    }

    #[test]
    fn reversal_lane_rows_hidden_by_country_are_counted_once() {
        let r = |sym: &str, c: &str| json!({"symbol": sym, "listing": {"country": {"code": c}}});
        let hidden = ["CN".to_string()];
        let rev = [
            r("BOTH", "CN"),
            r("LANE", "CN"),
            r("LANE", "CN"),
            r("SHOW", "US"),
        ];
        let rows = [r("BOTH", "CN"), r("ROWS", "CN"), r("SHOW", "US")];
        assert_eq!(lane_only_country_hidden(&rev, &rows, &hidden), 1);
        assert_eq!(lane_only_country_hidden(&rev, &[], &hidden), 2);
        assert_eq!(lane_only_country_hidden(&rev, &rows, &[]), 0);
    }
}
