use std::collections::HashMap;

use crate::types::{
    CollapsedReversalAlert, NewsCatalyst, NewsFreshness, ReversalAlert, ReversalEventKind,
    ReversalStrategyKind, is_non_common_symbol,
};

/// Minimal OHLCV bar used to compute 2-minute RSI and consecutive 1m / 5m candles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OhlcBar {
    /// Bar start time in Unix seconds (UTC).
    pub at_secs: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl OhlcBar {
    fn valid(&self) -> bool {
        self.open.is_finite()
            && self.high.is_finite()
            && self.low.is_finite()
            && self.close.is_finite()
            && self.open > 0.0
            && self.close > 0.0
    }
}

/// Group 1-minute (or finer) OHLC bars into aligned `bucket_minutes` buckets.
pub fn aggregate_bars(bars: &[OhlcBar], bucket_minutes: i64) -> Vec<OhlcBar> {
    if bars.is_empty() || bucket_minutes <= 0 {
        return Vec::new();
    }
    let step = bucket_minutes * 60;
    let mut sorted: Vec<OhlcBar> = bars.iter().copied().filter(OhlcBar::valid).collect();
    sorted.sort_by_key(|b| b.at_secs);
    let mut out: Vec<OhlcBar> = Vec::new();
    for b in sorted {
        let bucket = b.at_secs - b.at_secs.rem_euclid(step);
        if let Some(last) = out.last_mut()
            && last.at_secs == bucket
        {
            last.high = last.high.max(b.high);
            last.low = last.low.min(b.low);
            last.close = b.close;
            last.volume += b.volume.max(0.0);
        } else {
            out.push(OhlcBar {
                at_secs: bucket,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: b.volume.max(0.0),
            });
        }
    }
    out
}

/// Count consecutive green (`+N`, `close >= open`) or red (`-N`, `close < open`) candles
/// walking backwards from the most recent valid bar.
pub fn consecutive_candles(bars: &[OhlcBar]) -> i32 {
    let mut valid: Vec<&OhlcBar> = bars.iter().filter(|b| b.valid()).collect();
    if valid.is_empty() {
        return 0;
    }
    valid.sort_by_key(|b| b.at_secs);
    let last_green = valid.last().unwrap().close >= valid.last().unwrap().open;
    let mut count = 0i32;
    for b in valid.iter().rev() {
        let green = b.close >= b.open;
        if green == last_green {
            count += 1;
        } else {
            break;
        }
    }
    if last_green { count } else { -count }
}

/// Standard Wilder RSI over `closes` (requires at least `period + 1` finite closes).
pub fn wilder_rsi(closes: &[f64], period: usize) -> Option<f64> {
    if period == 0 || closes.len() < period + 1 {
        return None;
    }
    if closes.iter().any(|c| !c.is_finite() || *c <= 0.0) {
        return None;
    }
    let mut gain_sum = 0.0;
    let mut loss_sum = 0.0;
    for w in closes[..=period].windows(2) {
        let diff = w[1] - w[0];
        if diff > 0.0 {
            gain_sum += diff;
        } else {
            loss_sum += -diff;
        }
    }
    let p = period as f64;
    let mut avg_gain = gain_sum / p;
    let mut avg_loss = loss_sum / p;
    for w in closes[period..].windows(2) {
        let diff = w[1] - w[0];
        let gain = if diff > 0.0 { diff } else { 0.0 };
        let loss = if diff < 0.0 { -diff } else { 0.0 };
        avg_gain = (avg_gain * (p - 1.0) + gain) / p;
        avg_loss = (avg_loss * (p - 1.0) + loss) / p;
    }
    let rsi = if avg_loss <= 1e-12 {
        if avg_gain <= 1e-12 { 50.0 } else { 100.0 }
    } else {
        let rs = avg_gain / avg_loss;
        100.0 - (100.0 / (1.0 + rs))
    };
    Some((rsi * 100.0).round() / 100.0)
}

/// Compute 14-period Wilder RSI on 2-minute candles aggregated from 1-minute bars.
pub fn rsi_2m_from_1m(minute_bars: &[OhlcBar]) -> Option<f64> {
    let bars_2m = aggregate_bars(minute_bars, 2);
    let closes: Vec<f64> = bars_2m.into_iter().map(|b| b.close).collect();
    wilder_rsi(&closes, 14)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ReversalIndicators {
    pub rsi_2m: Option<f64>,
    pub consec_1m: i32,
    pub consec_5m: i32,
}

impl ReversalIndicators {
    /// Compute 2m RSI and 1m / 5m consecutive candle counts from 1-minute bars and optional 5-minute bars.
    pub fn from_bars(minute_bars: &[OhlcBar], five_min_bars: &[OhlcBar]) -> Self {
        let rsi_2m = rsi_2m_from_1m(minute_bars);
        let consec_1m = consecutive_candles(minute_bars);
        let consec_5m = if !five_min_bars.is_empty() {
            consecutive_candles(five_min_bars)
        } else {
            let agg5 = aggregate_bars(minute_bars, 5);
            consecutive_candles(&agg5)
        };
        Self {
            rsi_2m,
            consec_1m,
            consec_5m,
        }
    }
}

pub struct ReversalInput<'a> {
    pub symbol: &'a str,
    pub price: f64,
    pub day_high: Option<f64>,
    pub day_low: Option<f64>,
    pub volume: u64,
    pub float_shares: Option<u64>,
    pub short_interest: Option<u64>,
    pub relative_volume_daily: Option<f64>,
    pub relative_volume_5m_pct: Option<f64>,
    pub change_from_close_pct: f64,
    pub is_otc: bool,
    pub indicators: ReversalIndicators,
    pub news: Option<NewsCatalyst>,
    pub news_freshness: NewsFreshness,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone)]
struct ReversalBurst {
    group_id: u64,
    event: ReversalEventKind,
    first_ms: u64,
    last_ms: u64,
    children: Vec<ReversalAlert>,
}

#[derive(Debug, Clone)]
struct LastRevFire {
    timestamp_ms: u64,
    price: f64,
}

#[derive(Debug, Clone, Default)]
struct SymReversalState {
    seeded: bool,
    high_seen: f64,
    low_seen: f64,
    indicators: ReversalIndicators,
    last_fired: HashMap<(ReversalEventKind, ReversalStrategyKind), LastRevFire>,
    active_burst: Option<ReversalBurst>,
}

/// Stateful per-day tracker emitting Warrior-Trading-style live Reversal alerts
/// (`Consecutive Candles (5min)`, `Top Reversal`, `Bottom Reversal`) with 6s burst collapse.
#[derive(Debug, Default)]
pub struct ReversalTracker {
    symbols: HashMap<String, SymReversalState>,
    next_id: u64,
}

const MIN_REVERSAL_PRICE: f64 = 1.0;
const MIN_REVERSAL_VOLUME: u64 = 200_000;
const BURST_WINDOW_MS: u64 = 6_000;
const COOLDOWN_MS: u64 = 60_000;
const RETRIGGER_STEP: f64 = 0.005;

impl ReversalTracker {
    pub fn new() -> Self {
        Self {
            symbols: HashMap::new(),
            next_id: 1,
        }
    }

    pub fn clear(&mut self) {
        self.symbols.clear();
        self.next_id = 1;
    }

    pub fn indicators(&self, symbol: &str) -> ReversalIndicators {
        self.symbols
            .get(symbol)
            .map(|s| s.indicators)
            .unwrap_or_default()
    }

    /// Evaluate a symbol update (from a scanner poll or live WebSocket tick).
    /// First observation seeds day high/low without firing a false alert.
    pub fn evaluate(&mut self, input: ReversalInput<'_>) -> Option<CollapsedReversalAlert> {
        if !input.price.is_finite()
            || input.price < MIN_REVERSAL_PRICE
            || input.is_otc
            || is_non_common_symbol(input.symbol)
        {
            return None;
        }
        let st = self.symbols.entry(input.symbol.to_string()).or_default();
        st.indicators = input.indicators;

        let init_high = input
            .day_high
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(input.price, |h| h.max(input.price));
        let init_low = input
            .day_low
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(input.price, |l| l.min(input.price));

        if !st.seeded {
            st.seeded = true;
            st.high_seen = init_high;
            st.low_seen = init_low;
            return None;
        }

        let is_new_high = input.price > st.high_seen + 1e-6;
        let is_new_low = input.price < st.low_seen - 1e-6;
        st.high_seen = st.high_seen.max(init_high);
        st.low_seen = st.low_seen.min(init_low);

        if input.volume < MIN_REVERSAL_VOLUME {
            return None;
        }

        let (event, strategy) = if is_new_high {
            let strat = classify_high(input.indicators)?;
            (ReversalEventKind::NewHigh, strat)
        } else if is_new_low {
            let strat = classify_low(input.indicators)?;
            (ReversalEventKind::NewLow, strat)
        } else {
            return None;
        };

        // Respect cooldown unless price pushed >= 0.5% further into the extreme.
        if let Some(prev) = st.last_fired.get(&(event, strategy)) {
            let elapsed = input.timestamp_ms.saturating_sub(prev.timestamp_ms);
            let pushed = match event {
                ReversalEventKind::NewHigh => input.price >= prev.price * (1.0 + RETRIGGER_STEP),
                ReversalEventKind::NewLow => input.price <= prev.price * (1.0 - RETRIGGER_STEP),
            };
            if elapsed < COOLDOWN_MS && !pushed {
                return None;
            }
        }

        st.last_fired.insert(
            (event, strategy),
            LastRevFire {
                timestamp_ms: input.timestamp_ms,
                price: input.price,
            },
        );

        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);

        let alert = ReversalAlert {
            id,
            timestamp_ms: input.timestamp_ms,
            symbol: input.symbol.to_string(),
            event,
            event_label: event.display_name().to_string(),
            price: round2(input.price),
            rsi_2m: input.indicators.rsi_2m.map(round2),
            consec_1m: input.indicators.consec_1m,
            consec_5m: input.indicators.consec_5m,
            volume: input.volume,
            float_shares: input.float_shares,
            short_interest: input.short_interest,
            relative_volume_daily: input.relative_volume_daily.map(round2),
            relative_volume_5m_pct: input.relative_volume_5m_pct.map(round2),
            change_from_close_pct: round2(input.change_from_close_pct),
            strategy,
            strategy_name: strategy.display_name().to_string(),
            row_color: strategy.row_color_hex().to_string(),
            news: input.news,
            news_freshness: input.news_freshness,
        };

        let collapsed = match st.active_burst.as_mut() {
            Some(burst)
                if burst.event == event
                    && input.timestamp_ms.saturating_sub(burst.last_ms) <= BURST_WINDOW_MS =>
            {
                burst.last_ms = input.timestamp_ms;
                burst.children.insert(0, alert.clone());
                let span_secs = (burst.last_ms.saturating_sub(burst.first_ms) / 1_000).max(1);
                CollapsedReversalAlert {
                    group_id: burst.group_id,
                    latest: alert,
                    burst_count: burst.children.len(),
                    burst_span_secs: span_secs,
                    is_group_update: true,
                    children: burst.children.clone(),
                }
            }
            _ => {
                let burst = ReversalBurst {
                    group_id: id,
                    event,
                    first_ms: input.timestamp_ms,
                    last_ms: input.timestamp_ms,
                    children: vec![alert.clone()],
                };
                let collapsed = CollapsedReversalAlert {
                    group_id: id,
                    latest: alert,
                    burst_count: 1,
                    burst_span_secs: 0,
                    is_group_update: false,
                    children: burst.children.clone(),
                };
                st.active_burst = Some(burst);
                collapsed
            }
        };

        Some(collapsed)
    }
}

fn classify_high(ind: ReversalIndicators) -> Option<ReversalStrategyKind> {
    if ind.consec_5m >= 5 || (ind.consec_5m >= 4 && ind.rsi_2m.is_some_and(|r| r >= 75.0)) {
        return Some(ReversalStrategyKind::ConsecutiveCandles5m);
    }
    if ind.rsi_2m.is_some_and(|r| r >= 80.0) && ind.consec_5m >= 3 {
        return Some(ReversalStrategyKind::TopReversal);
    }
    if ind.consec_1m >= 5 && ind.rsi_2m.is_some_and(|r| r >= 82.0) {
        return Some(ReversalStrategyKind::TopReversal);
    }
    None
}

fn classify_low(ind: ReversalIndicators) -> Option<ReversalStrategyKind> {
    if ind.consec_5m <= -5 || (ind.consec_5m <= -4 && ind.rsi_2m.is_some_and(|r| r <= 25.0)) {
        return Some(ReversalStrategyKind::ConsecutiveCandles5m);
    }
    if ind.rsi_2m.is_some_and(|r| r <= 20.0) && ind.consec_5m <= -3 {
        return Some(ReversalStrategyKind::BottomReversal);
    }
    if ind.consec_1m <= -5 && ind.rsi_2m.is_some_and(|r| r <= 18.0) {
        return Some(ReversalStrategyKind::BottomReversal);
    }
    None
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_bars(closes: &[(f64, f64)], step_secs: i64) -> Vec<OhlcBar> {
        closes
            .iter()
            .enumerate()
            .map(|(i, &(o, c))| OhlcBar {
                at_secs: 1_700_000_400 + (i as i64) * step_secs,
                open: o,
                high: o.max(c),
                low: o.min(c),
                close: c,
                volume: 10_000.0,
            })
            .collect()
    }

    #[test]
    fn consecutive_candles_counts_green_and_red_streaks() {
        let up = mk_bars(&[(1.0, 0.9), (1.0, 1.1), (1.1, 1.2), (1.2, 1.3)], 300);
        assert_eq!(consecutive_candles(&up), 3);
        let down = mk_bars(&[(1.0, 1.2), (1.2, 1.1), (1.1, 1.0)], 300);
        assert_eq!(consecutive_candles(&down), -2);
    }

    #[test]
    fn wilder_rsi_extremes_and_aggregation() {
        let mut rising = Vec::new();
        for i in 0..36 {
            let p = 10.0 + (i as f64) * 0.1;
            rising.push((p, p + 0.08));
        }
        let m1 = mk_bars(&rising, 60);
        let rsi = rsi_2m_from_1m(&m1).expect("rsi computed");
        assert!(
            rsi >= 99.0,
            "strictly rising closes yield near-100 RSI, got {rsi}"
        );

        let falling: Vec<(f64, f64)> = (0..36)
            .map(|i| {
                let p = 20.0 - (i as f64) * 0.1;
                (p, p - 0.08)
            })
            .collect();
        let m1_down = mk_bars(&falling, 60);
        let rsi_down = rsi_2m_from_1m(&m1_down).expect("rsi computed");
        assert!(
            rsi_down <= 1.0,
            "strictly falling closes yield near-0 RSI, got {rsi_down}"
        );
    }

    #[test]
    fn tracker_fires_consecutive_and_bottom_reversals_with_burst_collapse() {
        let mut tr = ReversalTracker::new();
        let t0 = 1_700_000_000_000u64;
        // Seed first observation (no fire).
        assert!(
            tr.evaluate(ReversalInput {
                symbol: "XRX",
                price: 5.0,
                day_high: Some(5.0),
                day_low: Some(4.5),
                volume: 600_000,
                float_shares: Some(8_000_000),
                short_interest: Some(1_200_000),
                relative_volume_daily: Some(3.2),
                relative_volume_5m_pct: Some(280.0),
                change_from_close_pct: 12.0,
                is_otc: false,
                indicators: ReversalIndicators {
                    rsi_2m: Some(85.0),
                    consec_1m: 6,
                    consec_5m: 6,
                },
                news: None,
                news_freshness: NewsFreshness::None,
                timestamp_ms: t0,
            })
            .is_none()
        );

        // New high triggers Consecutive Candles (5min).
        let a1 = tr
            .evaluate(ReversalInput {
                symbol: "XRX",
                price: 5.10,
                day_high: Some(5.10),
                day_low: Some(4.5),
                volume: 650_000,
                float_shares: Some(8_000_000),
                short_interest: Some(1_200_000),
                relative_volume_daily: Some(3.4),
                relative_volume_5m_pct: Some(310.0),
                change_from_close_pct: 14.2,
                is_otc: false,
                indicators: ReversalIndicators {
                    rsi_2m: Some(87.0),
                    consec_1m: 7,
                    consec_5m: 6,
                },
                news: None,
                news_freshness: NewsFreshness::None,
                timestamp_ms: t0 + 2_000,
            })
            .expect("should fire consecutive 5m");
        assert_eq!(a1.latest.event, ReversalEventKind::NewHigh);
        assert_eq!(
            a1.latest.strategy,
            ReversalStrategyKind::ConsecutiveCandles5m
        );
        assert_eq!(a1.latest.short_interest, Some(1_200_000));
        assert_eq!(a1.burst_count, 1);

        // Push >= 0.5% within 6s collapses into same burst.
        let a2 = tr
            .evaluate(ReversalInput {
                symbol: "XRX",
                price: 5.20,
                day_high: Some(5.20),
                day_low: Some(4.5),
                volume: 700_000,
                float_shares: Some(8_000_000),
                short_interest: Some(1_200_000),
                relative_volume_daily: Some(3.5),
                relative_volume_5m_pct: Some(340.0),
                change_from_close_pct: 16.5,
                is_otc: false,
                indicators: ReversalIndicators {
                    rsi_2m: Some(90.0),
                    consec_1m: 8,
                    consec_5m: 6,
                },
                news: None,
                news_freshness: NewsFreshness::None,
                timestamp_ms: t0 + 5_000,
            })
            .expect("should collapse into burst");
        assert!(a2.is_group_update);
        assert_eq!(a2.group_id, a1.group_id);
        assert_eq!(a2.burst_count, 2);

        // Bottom reversal on new low with RSI <= 20 and -3 5m candles.
        assert!(
            tr.evaluate(ReversalInput {
                symbol: "BLSH",
                price: 10.0,
                day_high: Some(11.0),
                day_low: Some(10.0),
                volume: 700_000,
                float_shares: None,
                short_interest: None,
                relative_volume_daily: Some(1.4),
                relative_volume_5m_pct: Some(160.0),
                change_from_close_pct: -6.0,
                is_otc: false,
                indicators: ReversalIndicators {
                    rsi_2m: Some(18.5),
                    consec_1m: -4,
                    consec_5m: -3,
                },
                news: None,
                news_freshness: NewsFreshness::None,
                timestamp_ms: t0,
            })
            .is_none()
        );
        let b1 = tr
            .evaluate(ReversalInput {
                symbol: "BLSH",
                price: 9.85,
                day_high: Some(11.0),
                day_low: Some(9.85),
                volume: 720_000,
                float_shares: None,
                short_interest: None,
                relative_volume_daily: Some(1.5),
                relative_volume_5m_pct: Some(190.0),
                change_from_close_pct: -7.5,
                is_otc: false,
                indicators: ReversalIndicators {
                    rsi_2m: Some(17.2),
                    consec_1m: -5,
                    consec_5m: -3,
                },
                news: None,
                news_freshness: NewsFreshness::None,
                timestamp_ms: t0 + 3_000,
            })
            .expect("bottom reversal fires");
        assert_eq!(b1.latest.event, ReversalEventKind::NewLow);
        assert_eq!(b1.latest.strategy, ReversalStrategyKind::BottomReversal);
    }
}
