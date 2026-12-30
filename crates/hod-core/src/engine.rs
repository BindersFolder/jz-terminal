use std::collections::HashMap;

use crate::config::ScannerConfig;
use crate::ring_buffer::RollingWindow;
use crate::types::{
    AlertEvent, CollapsedAlert, EngineError, NewsCatalyst, NewsFreshness, RankedScannerKind,
    StrategyKind, SymbolReference, SymbolSnapshot, TradeTick, is_non_common_symbol,
    validate_symbol,
};

#[derive(Debug, Clone)]
struct LastTrigger {
    timestamp_ms: u64,
    price: f64,
}

#[derive(Debug, Clone)]
struct BurstState {
    group_id: u64,
    first_timestamp_ms: u64,
    last_timestamp_ms: u64,
    merged_strategies: Vec<StrategyKind>,
    children: Vec<AlertEvent>,
}

#[derive(Debug, Clone)]
struct SymbolState {
    reference: SymbolReference,
    session_open: Option<f64>,
    session_high: f64,
    session_low: Option<f64>,
    cum_volume: u64,
    dollar_volume: f64,
    last_price: f64,
    last_timestamp_ms: u64,
    window: RollingWindow,
    news: Option<NewsCatalyst>,
    last_triggers: HashMap<StrategyKind, LastTrigger>,
    active_burst: Option<BurstState>,
}

impl SymbolState {
    fn new(reference: SymbolReference) -> Self {
        let session_open = reference.session_open;
        let session_low = reference.day_low.filter(|v| v.is_finite() && *v > 0.0);
        let last_price = session_open.unwrap_or(reference.prev_close);
        Self {
            reference,
            session_open,
            session_high: 0.0,
            session_low,
            cum_volume: 0,
            dollar_volume: 0.0,
            last_price,
            last_timestamp_ms: 0,
            window: RollingWindow::new(),
            news: None,
            last_triggers: HashMap::new(),
            active_burst: None,
        }
    }
}

/// Deterministic, zero-unsafe, single-threaded core scanner engine.
/// Wrap in a dedicated actor task or `Mutex` for multi-task server ingestion.
pub struct ScannerEngine {
    config: ScannerConfig,
    symbols: HashMap<String, SymbolState>,
    next_event_id: u64,
}

impl ScannerEngine {
    pub fn new(config: ScannerConfig) -> Self {
        Self {
            config,
            symbols: HashMap::new(),
            next_event_id: 1,
        }
    }

    pub fn config(&self) -> &ScannerConfig {
        &self.config
    }

    pub fn tracked_symbol_count(&self) -> usize {
        self.symbols.len()
    }

    /// Upsert nightly / pre-market reference metadata for a symbol.
    pub fn upsert_reference(&mut self, reference: SymbolReference) -> Result<(), EngineError> {
        validate_symbol(&reference.symbol)?;
        if !reference.prev_close.is_finite()
            || reference.prev_close <= 0.0
            || [reference.relative_volume, reference.avg_5m_volume]
                .into_iter()
                .flatten()
                .any(|v| !v.is_finite() || v < 0.0)
        {
            return Err(EngineError::InvalidReference);
        }

        if let Some(state) = self.symbols.get_mut(&reference.symbol) {
            if state.session_open.is_none() {
                state.session_open = reference.session_open;
            }
            if let Some(lo) = reference.day_low.filter(|v| v.is_finite() && *v > 0.0) {
                state.session_low = Some(state.session_low.map_or(lo, |cur| cur.min(lo)));
            }
            state.reference = reference;
            return Ok(());
        }

        if self.symbols.len() >= self.config.max_symbols {
            return Err(EngineError::SymbolCapacityReached(self.config.max_symbols));
        }

        let sym = reference.symbol.clone();
        self.symbols.insert(sym, SymbolState::new(reference));
        Ok(())
    }

    /// Seed a symbol first seen mid-day with the day's high and volume so far. Does nothing once
    /// a tick has come; says whether it did.
    pub fn seed_intraday_snapshot(
        &mut self,
        symbol: &str,
        session_high: f64,
        cum_volume: u64,
        price: f64,
    ) -> Result<bool, EngineError> {
        validate_symbol(symbol)?;
        if !session_high.is_finite() || session_high < 0.0 || !price.is_finite() || price <= 0.0 {
            return Err(EngineError::InvalidPrice);
        }
        let Some(state) = self.symbols.get_mut(symbol) else {
            return Ok(false);
        };
        if state.last_timestamp_ms != 0 {
            return Ok(false);
        }
        state.session_high = session_high;
        state.session_low = Some(state.session_low.map_or(price, |lo| lo.min(price)));
        state.cum_volume = cum_volume;
        state.last_price = price;
        state.dollar_volume = (cum_volume as f64) * price;
        Ok(true)
    }

    /// The day's volume first known after ticks have come: it is raised to that, and no part of it
    /// counts as the last minutes' trades.
    pub fn raise_volume(&mut self, symbol: &str, cum_volume: u64) {
        if let Some(state) = self.symbols.get_mut(symbol) {
            let more = cum_volume.saturating_sub(state.cum_volume);
            state.cum_volume += more;
            state.dollar_volume += (more as f64) * state.last_price;
        }
    }

    /// Compute a ranked snapshot for any of the 13 Day Trade Dash-style ranked scanners.
    pub fn ranked_scan(
        &self,
        kind: RankedScannerKind,
        now_ms: u64,
        limit: usize,
    ) -> Vec<SymbolSnapshot> {
        self.ranked_scan_live(kind, now_ms, limit, None, false)
    }

    /// Ranked scan with live NY session time (`ny_minute_of_day`: 0..1440) and dead-volume pruning.
    /// When `enforce_live_volume` is true, symbols trading `<= dead_vol_5m_max` (default 1,000 shares)
    /// over the last 5 minutes are dropped from active live scanners (halted & multi-day lists exempt).
    /// From `vol_surge_start_ny_min` (10:00 AM ET) onward, a >= 2:1 5m-to-15m average volume surge
    /// flags `vol_surge_2x` as a fresh catalyst signal.
    pub fn ranked_scan_live(
        &self,
        kind: RankedScannerKind,
        now_ms: u64,
        limit: usize,
        ny_minute_of_day: Option<u32>,
        enforce_live_volume: bool,
    ) -> Vec<SymbolSnapshot> {
        let now_sec = now_ms / 1_000;
        let after_10am = ny_minute_of_day.is_some_and(|m| m >= self.config.vol_surge_start_ny_min);
        let structural_list = matches!(
            kind,
            RankedScannerKind::Continuation
                | RankedScannerKind::RecentReverseSplits
                | RankedScannerKind::RecentIpoTopMoving
        );

        let mut out: Vec<SymbolSnapshot> = self
            .symbols
            .values()
            .filter_map(|state| {
                let price = state.last_price;
                if !price.is_finite() || price <= 0.0 {
                    return None;
                }
                let prev_close = state.reference.prev_close;
                let open_price = state.session_open.unwrap_or(prev_close);
                let gap_pct = ((open_price - prev_close) / prev_close) * 100.0;
                let change_from_close_pct = ((price - prev_close) / prev_close) * 100.0;
                let change_since_open_pct = if open_price > 0.0 {
                    ((price - open_price) / open_price) * 100.0
                } else {
                    0.0
                };
                let query_sec = now_sec.max(state.last_timestamp_ms / 1_000);
                let w5 = state.window.query(query_sec, 300);
                let w15 = state.window.query(query_sec, 900);

                let vol_5m: Option<u64> = match (w5.volume > 0, state.reference.recent_vol_5m) {
                    (true, Some(bar_v)) => Some(w5.volume.max(bar_v)),
                    (true, None) => Some(w5.volume),
                    (false, Some(bar_v)) => Some(bar_v),
                    (false, None) => {
                        let print_age_sec = now_sec.saturating_sub(state.last_timestamp_ms / 1_000);
                        if print_age_sec >= 300 { Some(0) } else { None }
                    }
                };
                let vol_15m: Option<u64> = match (w15.volume > 0, state.reference.recent_vol_15m) {
                    (true, Some(bar_v)) => Some(w15.volume.max(bar_v)),
                    (true, None) => Some(w15.volume),
                    (false, Some(bar_v)) => Some(bar_v),
                    (false, None) => vol_5m,
                };

                if enforce_live_volume
                    && !structural_list
                    && !state.reference.is_halted
                    && vol_5m.is_some_and(|v| v <= self.config.dead_vol_5m_max)
                {
                    return None;
                }

                let avg_vol_5m = vol_5m.map(|v| round2(v as f64 / 5.0));
                let avg_vol_15m = vol_15m.map(|v| round2(v as f64 / 15.0));
                let vol_ratio_5m_15m = match (avg_vol_5m, avg_vol_15m) {
                    (Some(a5), Some(a15)) if a15 > 0.0 => Some(round2(a5 / a15)),
                    _ => None,
                };
                let vol_surge_2x = after_10am
                    && vol_5m.is_some_and(|v| v > self.config.dead_vol_5m_max)
                    && vol_ratio_5m_15m.is_some_and(|r| r >= self.config.vol_surge_ratio_min);

                let rvol_5m_pct = five_min_pct(vol_5m.unwrap_or(w5.volume), &state.reference);
                let news_freshness = classify_news_freshness(
                    state.news.as_ref(),
                    now_ms.max(state.last_timestamp_ms),
                    self.config.breaking_news_max_age_secs,
                );

                let pos_in_range_pct = state.session_low.and_then(|lo| {
                    let hi = state.session_high.max(price);
                    let lo = lo.min(price);
                    let span = hi - lo;
                    (span > 1e-9).then(|| round2(((price - lo) / span * 100.0).clamp(0.0, 100.0)))
                });

                let snap = SymbolSnapshot {
                    symbol: state.reference.symbol.clone(),
                    price: round2(price),
                    volume: state.cum_volume,
                    dollar_volume: round2(state.dollar_volume),
                    float_shares: state.reference.float_shares,
                    relative_volume_daily: state.reference.relative_volume.map(round2),
                    relative_volume_5m_pct: rvol_5m_pct.map(round2),
                    gap_pct: round2(gap_pct),
                    change_from_close_pct: round2(change_from_close_pct),
                    change_since_open_pct: round2(change_since_open_pct),
                    moving_2w_pct: round2(state.reference.moving_2w_pct),
                    short_interest: state.reference.short_interest,
                    is_former_momo: state.reference.is_former_momo,
                    is_recent_reverse_split: state.reference.is_recent_reverse_split,
                    is_recent_ipo: state.reference.is_recent_ipo,
                    pos_in_range_pct,
                    news: state.news.clone(),
                    news_freshness,
                    last_timestamp_ms: state.last_timestamp_ms,
                    vol_5m,
                    avg_vol_5m,
                    avg_vol_15m,
                    vol_ratio_5m_15m,
                    vol_surge_2x,
                };

                let quality = !state.reference.is_otc && !is_non_common_symbol(&snap.symbol);
                let strict_five = quality
                    && snap.price >= self.config.five_pillars_min_price
                    && snap.price <= self.config.mid_price_split
                    && snap
                        .float_shares
                        .map(|f| f <= self.config.low_float_max)
                        .unwrap_or(false)
                    && snap.relative_volume_daily >= Some(5.0)
                    && snap.change_from_close_pct >= 10.0
                    && snap.news_freshness != NewsFreshness::None;

                let keep = match kind {
                    RankedScannerKind::TopGainers => {
                        quality
                            && snap.price >= self.config.top_gainers_min_price
                            && snap.change_from_close_pct > 0.0
                    }
                    RankedScannerKind::Continuation => snap.moving_2w_pct >= 50.0,
                    RankedScannerKind::TopGappers => snap.gap_pct >= 4.0,
                    RankedScannerKind::FivePillars => strict_five,
                    RankedScannerKind::OutsidePillars => {
                        quality
                            && !strict_five
                            && snap.price >= self.config.five_pillars_min_price
                            && snap.change_from_close_pct >= 10.0
                            && snap.dollar_volume >= self.config.outside_pillars_min_dollar_vol
                    }
                    RankedScannerKind::PennyTopGainers => {
                        quality
                            && snap.price >= self.config.top_gainers_min_price
                            && snap.price < self.config.penny_max_price
                            && snap.change_from_close_pct >= 10.0
                            && snap.volume >= self.config.penny_min_vol
                            && snap.dollar_volume >= self.config.penny_min_dollar_vol
                    }
                    RankedScannerKind::LowFloatTopGainers => {
                        quality
                            && snap.price >= self.config.top_gainers_min_price
                            && snap.change_from_close_pct > 0.0
                            && snap
                                .float_shares
                                .map(|f| f <= self.config.low_float_max)
                                .unwrap_or(false)
                    }
                    RankedScannerKind::TopRelativeVolume => snap.relative_volume_daily >= Some(1.5),
                    RankedScannerKind::TopVolume5Min => {
                        snap.vol_surge_2x || snap.relative_volume_5m_pct > Some(0.0)
                    }
                    RankedScannerKind::TopChangeSinceOpen => snap.change_since_open_pct > 0.0,
                    RankedScannerKind::TopLosers => snap.change_from_close_pct < 0.0,
                    RankedScannerKind::RecentReverseSplits => snap.is_recent_reverse_split,
                    RankedScannerKind::RecentIpoTopMoving => snap.is_recent_ipo,
                    RankedScannerKind::LargeCapTopGainers => {
                        snap.price >= self.config.mid_price_split
                            && snap.change_from_close_pct > 0.0
                    }
                };

                if keep { Some(snap) } else { None }
            })
            .collect();

        out.sort_by(|a, b| {
            let ord = match kind {
                RankedScannerKind::Continuation => b.moving_2w_pct.total_cmp(&a.moving_2w_pct),
                RankedScannerKind::TopGappers => b.gap_pct.total_cmp(&a.gap_pct),
                RankedScannerKind::FivePillars | RankedScannerKind::TopRelativeVolume => {
                    known(b.relative_volume_daily).total_cmp(&known(a.relative_volume_daily))
                }
                RankedScannerKind::TopVolume5Min => b
                    .vol_surge_2x
                    .cmp(&a.vol_surge_2x)
                    .then_with(|| known(b.vol_ratio_5m_15m).total_cmp(&known(a.vol_ratio_5m_15m)))
                    .then_with(|| {
                        known(b.relative_volume_5m_pct).total_cmp(&known(a.relative_volume_5m_pct))
                    }),
                RankedScannerKind::TopChangeSinceOpen => {
                    b.change_since_open_pct.total_cmp(&a.change_since_open_pct)
                }
                RankedScannerKind::TopLosers => {
                    a.change_from_close_pct.total_cmp(&b.change_from_close_pct)
                }
                _ => b.change_from_close_pct.total_cmp(&a.change_from_close_pct),
            };
            ord.then_with(|| a.symbol.cmp(&b.symbol))
        });

        out.truncate(limit);
        out
    }

    /// Attach or update the latest breaking news / SEC filing for a symbol.
    pub fn update_news(&mut self, symbol: &str, catalyst: NewsCatalyst) -> Result<(), EngineError> {
        validate_symbol(symbol)?;
        if let Some(state) = self.symbols.get_mut(symbol) {
            state.news = Some(catalyst);
        }
        Ok(())
    }

    /// Process a single incoming trade/aggregate tick and emit zero or more collapsed alerts.
    pub fn process_tick(&mut self, tick: &TradeTick) -> Result<Vec<CollapsedAlert>, EngineError> {
        validate_symbol(&tick.symbol)?;
        if !tick.price.is_finite() || tick.price <= 0.0 {
            return Err(EngineError::InvalidPrice);
        }

        let Some(state) = self.symbols.get_mut(&tick.symbol) else {
            // Untracked symbol (no reference data loaded yet).
            return Ok(Vec::new());
        };

        // Update session open if not yet set.
        if state.session_open.is_none() {
            state.session_open = Some(tick.price);
        }

        let epoch_sec = tick.timestamp_ms / 1_000;
        let is_new_hod = state.session_high > 0.0 && tick.price > state.session_high;
        if tick.price > state.session_high {
            state.session_high = tick.price;
        }
        state.session_low = Some(
            state
                .session_low
                .map_or(tick.price, |lo| lo.min(tick.price)),
        );

        state.cum_volume = state.cum_volume.saturating_add(tick.size);
        state.dollar_volume += (tick.size as f64) * tick.price;
        state.last_price = tick.price;
        if tick.timestamp_ms > state.last_timestamp_ms {
            state.last_timestamp_ms = tick.timestamp_ms;
        }
        state.window.record(epoch_sec, tick.price, tick.size);

        // Compute derived metrics.
        let prev_close = state.reference.prev_close;
        let open_price = state.session_open.unwrap_or(tick.price);
        let gap_pct = ((open_price - prev_close) / prev_close) * 100.0;
        let change_from_close_pct = ((tick.price - prev_close) / prev_close) * 100.0;

        // Not known, it passes no strategy that asks for it.
        let rvol_daily = known(state.reference.relative_volume);

        let w5 = state.window.query(epoch_sec, 300);
        let w10 = state.window.query(epoch_sec, 600);
        let five_min = five_min_pct(w5.volume, &state.reference);
        let rvol_5m_pct = known(five_min);

        let gain_5m_pct = w5
            .min_price
            .filter(|&lo| lo > 0.0)
            .map(|lo| ((tick.price - lo) / lo) * 100.0)
            .unwrap_or(0.0);
        let gain_10m_pct = w10
            .min_price
            .filter(|&lo| lo > 0.0)
            .map(|lo| ((tick.price - lo) / lo) * 100.0)
            .unwrap_or(0.0);

        let float_shares = state.reference.float_shares;
        let is_low_float = float_shares
            .map(|f| f <= self.config.low_float_max)
            .unwrap_or(false);
        let is_ultra_low_float = float_shares
            .map(|f| f <= self.config.ultra_low_float_max)
            .unwrap_or(false);
        let is_medium_float = float_shares
            .map(|f| f > self.config.low_float_max && f <= self.config.medium_float_max)
            .unwrap_or(false);
        let is_momo_or_squeeze_float = float_shares
            .map(|f| f <= self.config.momo_and_squeeze_float_max)
            .unwrap_or(true);

        let price = tick.price;
        let cum_vol = state.cum_volume;
        let under_20 = price >= self.config.min_price && price < self.config.mid_price_split;
        let over_20 = price >= self.config.mid_price_split;
        let squeeze_hod_ok = !self.config.squeeze_require_hod || is_new_hod;

        let mut matched: Vec<StrategyKind> = Vec::with_capacity(4);

        // 1. Low Float - High Rel Vol (Float <= 10M, Vol >= 1M, Daily RVOL >= 2x, 5m RVOL >= 2,000%)
        if is_new_hod
            && is_low_float
            && under_20
            && cum_vol >= self.config.low_float_rvol_min_vol
            && rvol_daily >= self.config.low_float_high_rvol
            && rvol_5m_pct >= self.config.high_rvol_5m_pct
            && change_from_close_pct >= 10.0
        {
            matched.push(StrategyKind::LowFloatHighRelVol);
        }

        // 2. Low Float - Med Rel Vol (Float <= 10M, Vol >= 500K, Daily RVOL >= 2x, 5m RVOL 400%..2,000%)
        if is_new_hod
            && is_low_float
            && under_20
            && cum_vol >= self.config.low_float_med_rvol_min_vol
            && rvol_daily >= self.config.low_float_med_rvol
            && rvol_5m_pct >= self.config.med_rvol_5m_pct
            && rvol_5m_pct < self.config.high_rvol_5m_pct
            && change_from_close_pct >= 5.0
        {
            matched.push(StrategyKind::LowFloatMedRelVol);
        }

        // 3. Low Float - High Rel Vol - Price $20+
        if is_new_hod
            && is_low_float
            && over_20
            && cum_vol >= self.config.low_float_rvol_min_vol
            && rvol_daily >= self.config.low_float_high_rvol
            && rvol_5m_pct >= self.config.high_rvol_5m_pct
            && change_from_close_pct >= 5.0
        {
            matched.push(StrategyKind::LowFloatHighRelVolOver20);
        }

        // 4. Low Float Volatility Hunter (Early ultra-low float <= 5M, Vol 50K..500K, 5m RVOL >= 500%)
        if is_new_hod
            && is_ultra_low_float
            && under_20
            && cum_vol >= self.config.vol_hunter_min_vol
            && cum_vol <= self.config.vol_hunter_max_vol
            && rvol_5m_pct >= self.config.vol_hunter_5m_rvol_pct
            && change_from_close_pct >= 3.0
        {
            matched.push(StrategyKind::LowFloatVolatilityHunter);
        }

        // 5. Medium Float - High Rel Vol - Price under $20 (Float 10M..250M, Vol >= 500K, 5m RVOL >= 2,000%)
        if is_new_hod
            && is_medium_float
            && under_20
            && cum_vol >= self.config.med_float_low_price_min_vol
            && rvol_daily >= self.config.med_float_high_rvol
            && rvol_5m_pct >= self.config.high_rvol_5m_pct
            && change_from_close_pct >= 2.0
        {
            matched.push(StrategyKind::MediumFloatHighRelVolUnder20);
        }

        // 6. Medium Float - High Rel Vol - Price $20+ (Float 10M..250M, Vol >= 1M, 5m RVOL >= 2,000%)
        if is_new_hod
            && is_medium_float
            && over_20
            && cum_vol >= self.config.med_float_high_price_high_min_vol
            && rvol_daily >= self.config.med_float_high_rvol
            && rvol_5m_pct >= self.config.high_rvol_5m_pct
            && change_from_close_pct >= 2.0
        {
            matched.push(StrategyKind::MediumFloatHighRelVolOver20);
        }

        // 7. Medium Float - Med Rel Vol - Price $20+ (Float 10M..250M, Vol 250K..<1M, 5m RVOL >= 2,000%)
        if is_new_hod
            && is_medium_float
            && over_20
            && cum_vol >= self.config.med_float_high_price_med_min_vol
            && cum_vol < self.config.med_float_high_price_high_min_vol
            && rvol_daily >= self.config.med_float_med_rvol
            && rvol_5m_pct >= self.config.high_rvol_5m_pct
        {
            matched.push(StrategyKind::MediumFloatMedRelVolOver20);
        }

        // 8. Squeeze Alert - Up 5% in 5min (Price >= $1.50, Vol >= 25K, 5m RVOL >= 200%, HOD-gated by default)
        if squeeze_hod_ok
            && is_momo_or_squeeze_float
            && price >= self.config.squeeze_min_price
            && cum_vol >= self.config.squeeze_5m_min_vol
            && rvol_5m_pct >= self.config.squeeze_5m_rvol_pct
            && gain_5m_pct >= self.config.squeeze_5m_pct
            && should_fire_squeeze(&self.config, state, StrategyKind::SqueezeUp5In5Min, tick)
        {
            matched.push(StrategyKind::SqueezeUp5In5Min);
        }

        // 9. Squeeze Alert - Up 10% in 10min (Price >= $1.50, Vol >= 25K, 5m RVOL >= 200%, HOD-gated by default)
        if squeeze_hod_ok
            && is_momo_or_squeeze_float
            && price >= self.config.squeeze_min_price
            && cum_vol >= self.config.squeeze_10m_min_vol
            && rvol_5m_pct >= self.config.squeeze_5m_rvol_pct
            && gain_10m_pct >= self.config.squeeze_10m_pct
            && should_fire_squeeze(&self.config, state, StrategyKind::SqueezeUp10In10Min, tick)
        {
            matched.push(StrategyKind::SqueezeUp10In10Min);
        }

        // 10. Squeeze Alert - 52wk Breakout
        if let Some(high_52w) = state.reference.high_52w
            && is_new_hod
            && high_52w > 0.0
            && price > high_52w
            && gain_5m_pct >= 3.0
            && rvol_daily >= 2.0
        {
            matched.push(StrategyKind::Squeeze52WkBreakout);
        }

        // 11. Former Momo Stock (Price $1..$20, Float <= 50M, Vol >= 25K, 5m RVOL >= 100%, Chg >= +5%)
        if state.reference.is_former_momo
            && is_new_hod
            && is_momo_or_squeeze_float
            && under_20
            && cum_vol >= self.config.former_momo_min_vol
            && rvol_5m_pct >= self.config.former_momo_5m_rvol_pct
            && change_from_close_pct >= self.config.former_momo_min_change_pct
        {
            matched.push(StrategyKind::FormerMomoStock);
        }

        if matched.is_empty() {
            return Ok(Vec::new());
        }

        // Sort matched strategies highest-priority first & deduplicate.
        matched.sort_by_key(|s| std::cmp::Reverse(s.priority()));
        matched.dedup();

        let news_freshness = classify_news_freshness(
            state.news.as_ref(),
            tick.timestamp_ms,
            self.config.breaking_news_max_age_secs,
        );

        let burst_window_ms = self.config.burst_window_secs.saturating_mul(1_000);
        let id = self.next_event_id;
        self.next_event_id = self.next_event_id.saturating_add(1);

        for &strategy in &matched {
            state.last_triggers.insert(
                strategy,
                LastTrigger {
                    timestamp_ms: tick.timestamp_ms,
                    price,
                },
            );
        }

        let primary = matched[0];
        let tick_event = AlertEvent {
            id,
            timestamp_ms: tick.timestamp_ms,
            symbol: tick.symbol.clone(),
            price,
            volume: state.cum_volume,
            float_shares: state.reference.float_shares,
            relative_volume_daily: state.reference.relative_volume.map(round2),
            relative_volume_5m_pct: five_min.map(round2),
            gap_pct: round2(gap_pct),
            change_from_close_pct: round2(change_from_close_pct),
            short_interest: state.reference.short_interest,
            strategy: primary,
            strategy_name: primary.display_name().to_string(),
            row_color: primary.row_color_hex().to_string(),
            matched_strategies: matched.clone(),
            news: state.news.clone(),
            news_freshness,
        };

        // Consolidate bursts per symbol within `burst_window_secs`, unioning all matched strategies.
        let collapsed = match state.active_burst.as_mut() {
            Some(burst)
                if tick.timestamp_ms.saturating_sub(burst.last_timestamp_ms) <= burst_window_ms =>
            {
                burst.last_timestamp_ms = tick.timestamp_ms;
                for s in &matched {
                    if !burst.merged_strategies.contains(s) {
                        burst.merged_strategies.push(*s);
                    }
                }
                burst
                    .merged_strategies
                    .sort_by_key(|s| std::cmp::Reverse(s.priority()));

                burst.children.insert(0, tick_event.clone());
                if burst.children.len() > self.config.max_burst_children {
                    burst.children.truncate(self.config.max_burst_children);
                }

                let merged_primary = burst.merged_strategies[0];
                let mut parent_latest = tick_event;
                parent_latest.strategy = merged_primary;
                parent_latest.strategy_name = merged_primary.display_name().to_string();
                parent_latest.row_color = merged_primary.row_color_hex().to_string();
                parent_latest.matched_strategies = burst.merged_strategies.clone();

                let span_secs = ((burst
                    .last_timestamp_ms
                    .saturating_sub(burst.first_timestamp_ms))
                    / 1_000)
                    .max(1);

                CollapsedAlert {
                    group_id: burst.group_id,
                    latest: parent_latest,
                    burst_count: burst.children.len(),
                    burst_span_secs: span_secs,
                    is_group_update: true,
                    children: burst.children.clone(),
                }
            }
            _ => {
                let burst = BurstState {
                    group_id: id,
                    first_timestamp_ms: tick.timestamp_ms,
                    last_timestamp_ms: tick.timestamp_ms,
                    merged_strategies: matched,
                    children: vec![tick_event.clone()],
                };
                let collapsed = CollapsedAlert {
                    group_id: id,
                    latest: tick_event,
                    burst_count: 1,
                    burst_span_secs: 0,
                    is_group_update: false,
                    children: burst.children.clone(),
                };
                state.active_burst = Some(burst);
                collapsed
            }
        };

        Ok(vec![collapsed])
    }
}

fn should_fire_squeeze(
    config: &ScannerConfig,
    state: &SymbolState,
    strategy: StrategyKind,
    tick: &TradeTick,
) -> bool {
    match state.last_triggers.get(&strategy) {
        None => true,
        Some(prev) => {
            let elapsed_ms = tick.timestamp_ms.saturating_sub(prev.timestamp_ms);
            let cooldown_passed = elapsed_ms >= config.squeeze_cooldown_secs * 1_000;
            let price_stepped = tick.price >= prev.price * (1.0 + config.squeeze_retrigger_step);
            cooldown_passed || price_stepped
        }
    }
}

fn classify_news_freshness(
    news: Option<&NewsCatalyst>,
    now_ms: u64,
    breaking_max_age_secs: u64,
) -> NewsFreshness {
    let Some(item) = news else {
        return NewsFreshness::None;
    };
    let age_secs = now_ms.saturating_sub(item.published_at_ms) / 1_000;
    if age_secs <= breaking_max_age_secs {
        NewsFreshness::Breaking
    } else if age_secs <= 24 * 3_600 {
        NewsFreshness::SameDay
    } else {
        NewsFreshness::None
    }
}

/// One that is not known sorts last and passes no filter.
fn known(v: Option<f64>) -> f64 {
    v.unwrap_or(-1.0)
}

/// The volume of the last five minutes in percent of the usual five minutes'.
fn five_min_pct(volume: u64, r: &SymbolReference) -> Option<f64> {
    if volume > 0
        && let Some(usual) = r.avg_5m_volume.filter(|u| u.is_finite() && *u > 0.0)
    {
        return Some(volume as f64 / usual.max(1.0) * 100.0);
    }
    r.relative_volume_5m_pct
        .filter(|v| v.is_finite() && *v >= 0.0)
        .or_else(|| {
            r.avg_5m_volume
                .filter(|u| u.is_finite() && *u > 0.0)
                .map(|usual| volume as f64 / usual.max(1.0) * 100.0)
        })
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_ref(sym: &str) -> SymbolReference {
        SymbolReference {
            symbol: sym.into(),
            prev_close: 4.0,
            session_open: Some(4.2),
            float_shares: Some(3_500_000),
            short_interest: None,
            high_52w: Some(8.0),
            relative_volume: Some(6.0),
            avg_5m_volume: Some(10_000.0),
            moving_2w_pct: 65.0,
            is_former_momo: true,
            is_recent_reverse_split: false,
            is_recent_ipo: false,
            day_low: Some(3.9),
            is_otc: false,
            relative_volume_5m_pct: None,
            recent_vol_5m: None,
            recent_vol_15m: None,
            is_halted: false,
        }
    }

    #[test]
    fn hod_strategies_confluence_and_burst_collapse() {
        let mut engine = ScannerEngine::new(ScannerConfig::default());
        engine.upsert_reference(mk_ref("ABCD")).unwrap();
        let t0 = 1_700_000_000_000u64;
        // Seed session high & volume via opening tick, then break HOD with strong 5m surge.
        let r0 = engine
            .process_tick(&TradeTick {
                symbol: "ABCD".into(),
                price: 4.20,
                size: 800_000,
                timestamp_ms: t0,
            })
            .unwrap();
        assert!(r0.is_empty());

        let r1 = engine
            .process_tick(&TradeTick {
                symbol: "ABCD".into(),
                price: 5.10,
                size: 400_000,
                timestamp_ms: t0 + 2_000,
            })
            .unwrap();
        assert_eq!(r1.len(), 1);
        assert!(r1[0].latest.matched_strategies.len() >= 2);
        assert_eq!(r1[0].burst_count, 1);

        // Second HOD within 6s burst window collapses into the active group.
        let r2 = engine
            .process_tick(&TradeTick {
                symbol: "ABCD".into(),
                price: 5.25,
                size: 100_000,
                timestamp_ms: t0 + 4_000,
            })
            .unwrap();
        assert_eq!(r2.len(), 1);
        assert!(r2[0].is_group_update);
        assert_eq!(r2[0].burst_count, 2);
        assert_eq!(r2[0].group_id, r1[0].group_id);
    }

    #[test]
    fn an_unknown_relative_volume_passes_no_filter_and_is_not_invented() {
        let mut engine = ScannerEngine::new(ScannerConfig::default());
        let unknown = SymbolReference {
            relative_volume: None,
            avg_5m_volume: None,
            ..mk_ref("UNKN")
        };
        engine.upsert_reference(unknown).unwrap();
        for (price, size, ms) in [(4.2, 800_000, 0), (5.1, 4_000_000, 2_000)] {
            engine
                .process_tick(&TradeTick {
                    symbol: "UNKN".into(),
                    price,
                    size,
                    timestamp_ms: 1_700_000_000_000 + ms,
                })
                .unwrap();
        }
        let scan = |kind| engine.ranked_scan(kind, 1_700_000_060_000, 10);
        assert!(scan(RankedScannerKind::TopRelativeVolume).is_empty());
        assert!(scan(RankedScannerKind::TopVolume5Min).is_empty());
        let row = &scan(RankedScannerKind::TopGainers)[0];
        assert_eq!(row.relative_volume_daily, None);
        assert_eq!(row.relative_volume_5m_pct, None);
    }

    #[test]
    fn ranked_scanners_populate_across_categories() {
        let mut engine = ScannerEngine::new(ScannerConfig::default());
        engine.upsert_reference(mk_ref("RUNR")).unwrap();
        engine
            .update_news(
                "RUNR",
                NewsCatalyst {
                    headline: "Contract win".into(),
                    published_at_ms: 1_700_000_000_000,
                    source: "SEC".into(),
                },
            )
            .unwrap();
        engine
            .process_tick(&TradeTick {
                symbol: "RUNR".into(),
                price: 5.0,
                size: 2_500_000,
                timestamp_ms: 1_700_000_060_000,
            })
            .unwrap();

        let gainers = engine.ranked_scan(RankedScannerKind::TopGainers, 1_700_000_060_000, 10);
        assert_eq!(gainers.len(), 1);
        let pillars = engine.ranked_scan(RankedScannerKind::FivePillars, 1_700_000_060_000, 10);
        assert_eq!(pillars.len(), 1);
        let cont = engine.ranked_scan(RankedScannerKind::Continuation, 1_700_000_060_000, 10);
        assert_eq!(cont.len(), 1);
        let losers = engine.ranked_scan(RankedScannerKind::TopLosers, 1_700_000_060_000, 10);
        assert!(losers.is_empty());
    }

    #[test]
    fn three_scanner_versions_and_penny_quality_filters() {
        let mut engine = ScannerEngine::new(ScannerConfig::default());
        let t0 = 1_700_000_000_000u64;

        // 1) Strict 5 Pillars stock (BODI-like): $2.80, +40%, 80x RVOL, 3M float, news
        engine
            .upsert_reference(SymbolReference {
                symbol: "BODI".into(),
                prev_close: 2.0,
                session_open: Some(2.2),
                float_shares: Some(3_000_000),
                relative_volume: Some(80.0),
                day_low: Some(2.1),
                ..mk_ref("BODI")
            })
            .unwrap();
        engine
            .update_news(
                "BODI",
                NewsCatalyst {
                    headline: "Launch".into(),
                    published_at_ms: t0,
                    source: "PR".into(),
                },
            )
            .unwrap();
        engine
            .process_tick(&TradeTick {
                symbol: "BODI".into(),
                price: 2.8,
                size: 2_000_000,
                timestamp_ms: t0 + 1_000,
            })
            .unwrap();

        // 2) Second Strict 5 Pillars stock with HIGHER RVOL (should sort #1 on FivePillars)
        engine
            .upsert_reference(SymbolReference {
                symbol: "SPPL".into(),
                prev_close: 2.1,
                session_open: Some(2.8),
                float_shares: Some(9_000_000),
                relative_volume: Some(1_500.0),
                day_low: Some(2.5),
                ..mk_ref("SPPL")
            })
            .unwrap();
        engine
            .update_news(
                "SPPL",
                NewsCatalyst {
                    headline: "Growth".into(),
                    published_at_ms: t0,
                    source: "PR".into(),
                },
            )
            .unwrap();
        engine
            .process_tick(&TradeTick {
                symbol: "SPPL".into(),
                price: 2.9,
                size: 10_000_000,
                timestamp_ms: t0 + 1_000,
            })
            .unwrap();

        // 3) Outside the Pillars (BDAI-like): $2.50, +90%, 13M float, no news, $10M traded
        engine
            .upsert_reference(SymbolReference {
                symbol: "BDAI".into(),
                prev_close: 1.3,
                session_open: Some(1.5),
                float_shares: Some(13_000_000),
                relative_volume: Some(500.0),
                day_low: Some(1.4),
                ..mk_ref("BDAI")
            })
            .unwrap();
        engine
            .process_tick(&TradeTick {
                symbol: "BDAI".into(),
                price: 2.5,
                size: 4_000_000,
                timestamp_ms: t0 + 1_000,
            })
            .unwrap();

        // 4) Quality Penny / Micro-Cap (SXTC-like): $0.80, +60%, 2M shares, $1.6M traded
        engine
            .upsert_reference(SymbolReference {
                symbol: "SXTC".into(),
                prev_close: 0.50,
                session_open: Some(0.55),
                float_shares: Some(500_000),
                relative_volume: Some(100.0),
                day_low: Some(0.55),
                ..mk_ref("SXTC")
            })
            .unwrap();
        engine
            .process_tick(&TradeTick {
                symbol: "SXTC".into(),
                price: 0.80,
                size: 2_000_000,
                timestamp_ms: t0 + 1_000,
            })
            .unwrap();

        // 5) Junk pennies/warrants/OTC that MUST be filtered out
        for (sym, prev, px, vol, otc) in [
            ("PTOP", 0.005, 0.01, 5_000_000, false), // sub-$0.50
            ("COOTW", 0.80, 1.50, 2_000_000, false), // warrant
            ("RIBBU", 10.0, 15.0, 2_000_000, false), // unit
            ("OTCJ", 0.80, 1.40, 2_000_000, true),   // OTC
            ("THIN", 0.80, 1.20, 100_000, false),    // thin penny (<500K vol / <$1M)
        ] {
            engine
                .upsert_reference(SymbolReference {
                    symbol: sym.into(),
                    prev_close: prev,
                    session_open: Some(px),
                    is_otc: otc,
                    ..mk_ref(sym)
                })
                .unwrap();
            engine
                .process_tick(&TradeTick {
                    symbol: sym.into(),
                    price: px,
                    size: vol,
                    timestamp_ms: t0 + 1_000,
                })
                .unwrap();
        }

        let five = engine.ranked_scan(RankedScannerKind::FivePillars, t0 + 5_000, 20);
        let five_syms: Vec<&str> = five.iter().map(|r| r.symbol.as_str()).collect();
        assert_eq!(
            five_syms,
            vec!["SPPL", "BODI"],
            "5 Pillars sorts by Daily RVOL"
        );
        assert!(five[0].pos_in_range_pct.is_some());

        let outside = engine.ranked_scan(RankedScannerKind::OutsidePillars, t0 + 5_000, 20);
        let out_syms: Vec<&str> = outside.iter().map(|r| r.symbol.as_str()).collect();
        assert_eq!(
            out_syms,
            vec!["BDAI"],
            "Outside excludes strict 5P and units"
        );

        let penny = engine.ranked_scan(RankedScannerKind::PennyTopGainers, t0 + 5_000, 20);
        let penny_syms: Vec<&str> = penny.iter().map(|r| r.symbol.as_str()).collect();
        assert_eq!(
            penny_syms,
            vec!["SXTC"],
            "Penny filters sub-$0.50, warrants, OTC, thin"
        );

        let gainers = engine.ranked_scan(RankedScannerKind::TopGainers, t0 + 5_000, 20);
        let gain_syms: Vec<&str> = gainers.iter().map(|r| r.symbol.as_str()).collect();
        assert!(!gain_syms.contains(&"PTOP"));
        assert!(!gain_syms.contains(&"COOTW"));
        assert!(!gain_syms.contains(&"RIBBU"));
        assert!(!gain_syms.contains(&"OTCJ"));
        assert!(gain_syms.contains(&"SXTC"));
        assert!(gain_syms.contains(&"BDAI"));
    }

    #[test]
    fn squeeze_fires_without_new_hod_and_low_float_med_rvol_fires_at_900k() {
        let mut engine = ScannerEngine::new(ScannerConfig::default());
        let t0 = 1_700_000_000_000u64;

        // Squeeze bounce off lows while still below HOD (INTS-like, red on the day)
        engine
            .upsert_reference(SymbolReference {
                symbol: "INTS".into(),
                prev_close: 3.0,
                session_open: Some(2.9),
                float_shares: Some(3_000_000),
                relative_volume: Some(3.0),
                avg_5m_volume: Some(5_000.0),
                ..mk_ref("INTS")
            })
            .unwrap();
        engine
            .seed_intraday_snapshot("INTS", 2.95, 20_000, 2.20)
            .unwrap();
        engine
            .process_tick(&TradeTick {
                symbol: "INTS".into(),
                price: 2.20,
                size: 10_000,
                timestamp_ms: t0,
            })
            .unwrap();
        let emitted = engine
            .process_tick(&TradeTick {
                symbol: "INTS".into(),
                price: 2.40, // +9% off $2.20 low in 5m, still below $2.95 HOD
                size: 20_000,
                timestamp_ms: t0 + 60_000,
            })
            .unwrap();
        assert!(
            emitted.iter().any(|a| a
                .latest
                .matched_strategies
                .contains(&StrategyKind::SqueezeUp5In5Min)),
            "squeeze +5%/5m fires on sharp bounce below HOD"
        );

        // Low Float - Med Rel Vol at 900K shares (NFE-like)
        engine
            .upsert_reference(SymbolReference {
                symbol: "NFE".into(),
                prev_close: 4.3,
                session_open: Some(4.5),
                float_shares: Some(8_800_000),
                relative_volume: Some(6.0),
                avg_5m_volume: Some(20_000.0),
                ..mk_ref("NFE")
            })
            .unwrap();
        engine
            .process_tick(&TradeTick {
                symbol: "NFE".into(),
                price: 5.50,
                size: 750_000,
                timestamp_ms: t0,
            })
            .unwrap();
        let emitted2 = engine
            .process_tick(&TradeTick {
                symbol: "NFE".into(),
                price: 5.70,
                size: 150_000, // 900K total, 5m rvol = 4500% -> wait let's make 5m rvol 750% (Med)
                timestamp_ms: t0 + 305_000,
            })
            .unwrap();
        assert!(
            emitted2.iter().any(|a| a
                .latest
                .matched_strategies
                .contains(&StrategyKind::LowFloatMedRelVol)),
            "Low Float - Med Rel Vol fires at 900K volume"
        );
    }

    #[test]
    fn five_min_pct_uses_reference_fallback_before_live_window_fills() {
        let mut r = mk_ref("FALL");
        r.relative_volume_5m_pct = Some(340.0);
        assert_eq!(five_min_pct(0, &r), Some(340.0));
        assert_eq!(five_min_pct(50_000, &r), Some(500.0));
    }

    #[test]
    fn live_ranked_scan_ignores_dead_volume_at_or_below_1000_but_keeps_halted_and_continuation() {
        let mut eng = ScannerEngine::new(ScannerConfig::default());
        let now_ms = 1_700_000_000_000u64;

        let mut dead = mk_ref("DEAD");
        dead.recent_vol_5m = Some(1_000);
        dead.recent_vol_15m = Some(9_000);
        dead.moving_2w_pct = 80.0;
        eng.upsert_reference(dead).unwrap();
        let _ = eng.seed_intraday_snapshot("DEAD", 6.0, 2_000_000, 6.0);
        let _ = eng.process_tick(&TradeTick {
            symbol: "DEAD".into(),
            price: 6.0,
            size: 0,
            timestamp_ms: now_ms,
        });

        let mut halted = mk_ref("HALT");
        halted.recent_vol_5m = Some(0);
        halted.is_halted = true;
        eng.upsert_reference(halted).unwrap();
        let _ = eng.seed_intraday_snapshot("HALT", 6.0, 2_000_000, 6.0);
        let _ = eng.process_tick(&TradeTick {
            symbol: "HALT".into(),
            price: 6.0,
            size: 0,
            timestamp_ms: now_ms,
        });

        let mut alive = mk_ref("LIVE");
        alive.recent_vol_5m = Some(25_000);
        alive.recent_vol_15m = Some(30_000);
        eng.upsert_reference(alive).unwrap();
        let _ = eng.seed_intraday_snapshot("LIVE", 6.0, 2_000_000, 6.0);
        let _ = eng.process_tick(&TradeTick {
            symbol: "LIVE".into(),
            price: 6.0,
            size: 0,
            timestamp_ms: now_ms,
        });

        let gainers = eng.ranked_scan_live(
            RankedScannerKind::TopGainers,
            now_ms,
            50,
            Some(10 * 60 + 30),
            true,
        );
        let syms: Vec<&str> = gainers.iter().map(|r| r.symbol.as_str()).collect();
        assert!(
            !syms.contains(&"DEAD"),
            "DEAD (<= 1,000 5m vol) should be dropped: {syms:?}"
        );
        assert!(
            syms.contains(&"HALT"),
            "HALT (halted) should stay: {syms:?}"
        );
        assert!(syms.contains(&"LIVE"), "LIVE should stay: {syms:?}");

        let cont = eng.ranked_scan_live(
            RankedScannerKind::Continuation,
            now_ms,
            50,
            Some(10 * 60 + 30),
            true,
        );
        assert!(cont.iter().any(|r| r.symbol == "DEAD"));
    }

    #[test]
    fn vol_surge_2x_flags_from_10am_et_onward_and_not_before() {
        let mut eng = ScannerEngine::new(ScannerConfig::default());
        let now_ms = 1_700_000_000_000u64;

        let mut surge = mk_ref("CATS");
        surge.recent_vol_5m = Some(20_000);
        surge.recent_vol_15m = Some(24_000);
        eng.upsert_reference(surge).unwrap();
        let _ = eng.seed_intraday_snapshot("CATS", 6.0, 500_000, 6.0);
        let _ = eng.process_tick(&TradeTick {
            symbol: "CATS".into(),
            price: 6.0,
            size: 0,
            timestamp_ms: now_ms,
        });

        let before = eng.ranked_scan_live(
            RankedScannerKind::TopGainers,
            now_ms,
            50,
            Some(9 * 60 + 45),
            true,
        );
        let row_before = before.iter().find(|r| r.symbol == "CATS").unwrap();
        assert!(!row_before.vol_surge_2x);
        assert_eq!(row_before.vol_ratio_5m_15m, Some(2.5));

        let after = eng.ranked_scan_live(
            RankedScannerKind::TopGainers,
            now_ms,
            50,
            Some(10 * 60),
            true,
        );
        let row_after = after.iter().find(|r| r.symbol == "CATS").unwrap();
        assert!(row_after.vol_surge_2x);
        assert_eq!(row_after.avg_vol_5m, Some(4000.0));
        assert_eq!(row_after.avg_vol_15m, Some(1600.0));
    }
}
