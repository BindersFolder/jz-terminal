use serde::{Deserialize, Serialize};

use crate::reversal::{OhlcBar, aggregate_bars};

/// Calibrated candlestick setups evaluated on live 1m and 5m scanner bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternKind {
    PullbackBullFlag,
    BullishEngulfing,
    Hammer,
    InsideBarBreak,
    ToppingTail,
}

impl PatternKind {
    pub const ALL: [PatternKind; 5] = [
        Self::PullbackBullFlag,
        Self::BullishEngulfing,
        Self::Hammer,
        Self::InsideBarBreak,
        Self::ToppingTail,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::PullbackBullFlag => "pullback_bull_flag",
            Self::BullishEngulfing => "bullish_engulfing",
            Self::Hammer => "hammer",
            Self::InsideBarBreak => "inside_bar_break",
            Self::ToppingTail => "topping_tail",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PullbackBullFlag => "Pullback / Bull Flag",
            Self::BullishEngulfing => "Bullish Engulfing",
            Self::Hammer => "Hammer / Bottom Tail",
            Self::InsideBarBreak => "Inside Bar Break",
            Self::ToppingTail => "Topping Tail / Star",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::PullbackBullFlag => "Bull Flag",
            Self::BullishEngulfing => "Engulfing",
            Self::Hammer => "Hammer",
            Self::InsideBarBreak => "Inside Brk",
            Self::ToppingTail => "Top Tail",
        }
    }

    pub const fn is_bullish(self) -> bool {
        !matches!(self, Self::ToppingTail)
    }
}

/// One active candlestick pattern detected on the most recent 1m or 5m candle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternHit {
    pub kind: PatternKind,
    pub key: String,
    pub label: String,
    pub short_label: String,
    pub bullish: bool,
    pub timeframe: String,
    pub bar_at_secs: i64,
    pub trigger_price: f64,
    /// Natural technical stop level (pullback/pattern low for bullish, high for bearish).
    pub stop_price: f64,
}

fn body(b: &OhlcBar) -> f64 {
    (b.close - b.open).abs()
}

fn rng(b: &OhlcBar) -> f64 {
    (b.high - b.low).max(1e-9)
}

fn is_green(b: &OhlcBar) -> bool {
    b.close >= b.open
}

fn is_red(b: &OhlcBar) -> bool {
    b.close < b.open
}

fn valid_bar(b: &OhlcBar) -> bool {
    b.open.is_finite()
        && b.high.is_finite()
        && b.low.is_finite()
        && b.close.is_finite()
        && b.volume.is_finite()
        && b.open > 0.0
        && b.close >= 0.50
        && b.low > 0.0
        && b.high >= b.low
}

/// Detect patterns on the last bar of `bars` for `timeframe` ("1m" or "5m").
pub fn detect_on_bars(bars: &[OhlcBar], timeframe: &str, rsi_2m: Option<f64>) -> Vec<PatternHit> {
    let mut clean: Vec<OhlcBar> = bars.iter().copied().filter(valid_bar).collect();
    if clean.len() < 5 {
        return Vec::new();
    }
    clean.sort_by_key(|b| b.at_secs);
    let i = clean.len() - 1;
    let b = &clean[i];
    let prev = &clean[i - 1];
    let prev2 = &clean[i - 2];
    if b.volume <= 0.0 {
        return Vec::new();
    }

    let b_body = body(b);
    let b_rng = rng(b);
    let upper_wick = (b.high - b.open.max(b.close)).max(0.0);
    let lower_wick = (b.open.min(b.close) - b.low).max(0.0);
    let mut hits: Vec<PatternHit> = Vec::new();

    let push_hit = |hits: &mut Vec<PatternHit>, kind: PatternKind, stop_price: f64| {
        hits.push(PatternHit {
            kind,
            key: kind.key().to_string(),
            label: kind.label().to_string(),
            short_label: kind.short_label().to_string(),
            bullish: kind.is_bullish(),
            timeframe: timeframe.to_string(),
            bar_at_secs: b.at_secs,
            trigger_price: round4(b.close),
            stop_price: round4(stop_price.max(0.01)),
        });
    };

    // 1. Pullback / Bull Flag Break
    let min_push_pct = if timeframe == "1m" { 0.008 } else { 0.015 };
    for pb_len in 1..=3usize {
        if i <= pb_len + 1 {
            continue;
        }
        let pb = &clean[i - pb_len..i];
        let push = &clean[i - pb_len - 1];
        if !is_green(push) || (push.close - push.open) / push.open.max(1e-6) < min_push_pct {
            continue;
        }
        if !pb
            .iter()
            .all(|x| x.low >= push.open * 0.995 && x.high <= push.high * 1.005)
        {
            continue;
        }
        if !pb.iter().any(is_red) {
            continue;
        }
        let pb_avg_vol = pb.iter().map(|x| x.volume).sum::<f64>() / pb.len() as f64;
        if push.volume <= 0.0 || pb_avg_vol >= push.volume * 0.85 {
            continue;
        }
        if is_green(b) && b.close > prev.high && b.volume >= prev.volume * 1.1 {
            let pb_low = pb.iter().map(|x| x.low).fold(b.low, f64::min);
            push_hit(&mut hits, PatternKind::PullbackBullFlag, pb_low);
            break;
        }
    }

    // 2. Bullish Engulfing
    if is_red(prev)
        && is_green(b)
        && b.open <= prev.close * 1.002
        && b.close >= prev.open
        && b_body > body(prev) * 1.15
        && b_body / b_rng >= 0.55
        && b.volume > prev.volume * 1.1
        && (is_red(prev2) || prev.close < prev2.close)
    {
        push_hit(
            &mut hits,
            PatternKind::BullishEngulfing,
            b.low.min(prev.low),
        );
    }

    // 3. Hammer / Bottoming Tail
    let min_hammer_rng = if timeframe == "1m" { 0.006 } else { 0.01 };
    if b_rng / b.open.max(1e-6) >= min_hammer_rng
        && lower_wick >= (b_body * 2.0).max(b_rng * 0.55)
        && upper_wick <= b_rng * 0.2
        && (b.close - b.low) / b_rng >= 0.65
        && b.low <= prev.low
        && is_red(prev)
        && is_red(prev2)
    {
        push_hit(&mut hits, PatternKind::Hammer, b.low);
    }

    // 4. Inside Bar Breakout
    if prev.high <= prev2.high
        && prev.low >= prev2.low
        && rng(prev) <= rng(prev2) * 0.65
        && is_green(b)
        && b.close > prev2.high
        && b.volume > prev.volume * 1.3
    {
        push_hit(&mut hits, PatternKind::InsideBarBreak, prev.low.min(b.low));
    }

    // 5. Topping Tail / Shooting Star (gated on extended run: >= 3 green bars OR RSI 2m >= 75)
    let extended_green = is_green(prev)
        && is_green(prev2)
        && ((i >= 3 && is_green(&clean[i - 3])) || rsi_2m.is_some_and(|r| r >= 75.0));
    let min_top_rng = if timeframe == "1m" { 0.008 } else { 0.012 };
    if extended_green
        && b_rng / b.open.max(1e-6) >= min_top_rng
        && upper_wick >= (b_body * 2.0).max(b_rng * 0.55)
        && lower_wick <= b_rng * 0.2
        && (b.high - b.close) / b_rng >= 0.65
        && b.high >= prev.high
    {
        push_hit(&mut hits, PatternKind::ToppingTail, b.high);
    }

    hits
}

/// Evaluate live patterns across both 1-minute and 5-minute bars (aggregating 1m -> 5m if needed).
pub fn detect_latest_patterns(
    m1_bars: &[OhlcBar],
    m5_bars: &[OhlcBar],
    rsi_2m: Option<f64>,
) -> Vec<PatternHit> {
    let mut out = detect_on_bars(m1_bars, "1m", rsi_2m);
    let owned_5m;
    let bars_5m = if m5_bars.len() >= 5 {
        m5_bars
    } else {
        owned_5m = aggregate_bars(m1_bars, 5);
        &owned_5m
    };
    out.extend(detect_on_bars(bars_5m, "5m", rsi_2m));
    out
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(i: i64, o: f64, h: f64, l: f64, c: f64, v: f64) -> OhlcBar {
        OhlcBar {
            at_secs: 1_700_000_000 + i * 300,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: v,
        }
    }

    #[test]
    fn detects_bull_flag_pullback_break() {
        let bars = vec![
            mk(0, 3.00, 3.05, 2.98, 3.02, 50_000.0),
            mk(1, 3.02, 3.06, 3.00, 3.04, 60_000.0),
            mk(2, 3.04, 3.25, 3.03, 3.22, 300_000.0), // push (+5.9%)
            mk(3, 3.21, 3.22, 3.13, 3.16, 90_000.0),  // red pullback on light vol
            mk(4, 3.16, 3.28, 3.15, 3.26, 220_000.0), // breakout above prev high
        ];
        let hits = detect_on_bars(&bars, "5m", None);
        assert!(hits.iter().any(|h| h.kind == PatternKind::PullbackBullFlag));
    }

    #[test]
    fn detects_hammer_after_red_bars() {
        let bars = vec![
            mk(0, 5.20, 5.25, 5.10, 5.15, 40_000.0),
            mk(1, 5.15, 5.18, 5.05, 5.08, 45_000.0),
            mk(2, 5.08, 5.10, 4.95, 4.98, 50_000.0),
            mk(3, 4.98, 5.00, 4.86, 4.88, 60_000.0),
            mk(4, 4.88, 4.92, 4.70, 4.90, 90_000.0), // long lower wick hammer
        ];
        let hits = detect_on_bars(&bars, "5m", None);
        assert!(hits.iter().any(|h| h.kind == PatternKind::Hammer));
    }

    #[test]
    fn topping_tail_requires_extended_run() {
        let bars_extended = vec![
            mk(0, 4.00, 4.08, 3.98, 4.06, 40_000.0),
            mk(1, 4.06, 4.18, 4.05, 4.16, 50_000.0),
            mk(2, 4.16, 4.30, 4.15, 4.28, 60_000.0),
            mk(3, 4.28, 4.44, 4.27, 4.42, 70_000.0),
            mk(4, 4.42, 4.65, 4.40, 4.44, 120_000.0), // long upper wick at highs
        ];
        let hits = detect_on_bars(&bars_extended, "5m", Some(82.0));
        assert!(hits.iter().any(|h| h.kind == PatternKind::ToppingTail));
    }
}
