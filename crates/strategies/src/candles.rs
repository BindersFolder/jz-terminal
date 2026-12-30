use std::ops::{Add, Div, Mul};

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, Serialize)]
pub struct Candle<N = f64> {
    #[serde(rename = "o")]
    pub open: N,
    #[serde(rename = "h")]
    pub high: N,
    #[serde(rename = "l")]
    pub low: N,
    #[serde(rename = "c")]
    pub close: N,
    #[serde(rename = "v")]
    pub volume: N,
}

/// What a candle's numbers are: the scanner's, or whole ones where an order may follow.
pub trait Number:
    Copy
    + Default
    + PartialOrd
    + From<i8>
    + Add<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
{
}
impl Number for f64 {}
impl Number for i128 {}

/// The day's VWAP as it stood after each candle.
pub fn vwaps<N: Number, C: Copy + Into<Candle<N>>>(day: &[C]) -> Vec<Option<N>> {
    let none = N::default();
    let (mut paid, mut volume) = (none, none);
    let mut out = Vec::with_capacity(day.len());
    for c in day {
        let c: Candle<N> = (*c).into();
        if c.volume > none {
            paid = paid + (c.high + c.low + c.close) / N::from(3) * c.volume;
            volume = volume + c.volume;
        }
        out.push((volume > none).then(|| paid / volume));
    }
    out
}

/// A run up to a high, with the pullback after it still going on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Run<N> {
    /// The candle with the run's high.
    pub peak: usize,
    /// The run's lowest price.
    pub low: N,
}

/// The run before the last 1 to `most` candles, none of which went over its high. It goes back
/// as far as no candle in it pulled back.
pub fn run<N: Number, C: Copy + Into<Candle<N>>>(c: &[C], most: usize) -> Option<Run<N>> {
    let at = |i: usize| -> Candle<N> { c[i].into() };
    let n = c.len();
    if n < 2 {
        return None;
    }
    let mut peak = n.saturating_sub(most.saturating_add(1));
    for i in (peak + 1)..(n - 1) {
        if at(i).high > at(peak).high {
            peak = i;
        }
    }
    let top = at(peak);
    if peak + 1 == n || (peak + 1..n).any(|i| at(i).high > top.high) {
        return None;
    }
    let mut from = peak;
    let mut low = top.low;
    while from > 0 {
        let (prev, cur) = (at(from - 1), at(from));
        let pulled_back = (cur.close < cur.open && cur.high <= prev.high)
            || (cur.close < prev.close && cur.high < prev.high);
        if pulled_back || prev.high > cur.high {
            break;
        }
        from -= 1;
        if prev.low < low {
            low = prev.low;
        }
    }
    let one_red = from == peak && top.close <= top.open;
    (!one_red).then_some(Run { peak, low })
}

/// With the last candle closed over the VWAP again: the first of the closes at or under it just
/// before, if there was one over it before them.
pub fn under_since<N: Number, C: Copy + Into<Candle<N>>>(
    c: &[C],
    vwaps: &[Option<N>],
) -> Option<usize> {
    let last = c.len().checked_sub(1)?;
    let mut from = last;
    while from > 0 {
        let before: Candle<N> = c[from - 1].into();
        if before.close > vwaps[from - 1]? {
            return (from < last).then_some(from);
        }
        from -= 1;
    }
    None
}

fn parts(b: &Candle) -> (f64, f64, f64, f64) {
    let rng = b.high - b.low;
    let body = (b.close - b.open).abs();
    (
        rng,
        body,
        b.high - b.open.max(b.close),
        b.open.min(b.close) - b.low,
    )
}

fn green(b: &Candle) -> bool {
    b.close > b.open
}
fn red(b: &Candle) -> bool {
    b.close < b.open
}

pub const PATTERNS: &[(&str, &str)] = &[
    ("Dragonfly Doji", "bullish"),
    ("Gravestone Doji", "bearish"),
    ("Doji", "neutral"),
    ("Hammer", "bullish"),
    ("Hanging Man", "bearish"),
    ("Inverted Hammer", "bullish"),
    ("Shooting Star", "bearish"),
    ("Spinning Top", "neutral"),
    ("Bullish Engulfing", "bullish"),
    ("Bearish Engulfing", "bearish"),
    ("Bullish Harami", "bullish"),
    ("Bearish Harami", "bearish"),
    ("Morning Star", "bullish"),
    ("Evening Star", "bearish"),
    ("Three White Soldiers", "bullish"),
    ("Three Black Crows", "bearish"),
];

pub const NEUTRAL_ONLY_WHEN_ASKED: &[&str] = &["Doji", "Spinning Top"];

pub fn detect(b: &[Candle], i: usize) -> Vec<(&'static str, &'static str)> {
    let mut hits = vec![];
    if i < 8 || i >= b.len() {
        return hits;
    }
    let (b0, b1, b2) = (&b[i], &b[i - 1], &b[i - 2]);
    let (r, body, up, lo) = parts(b0);
    let (r1, body1, _, _) = parts(b1);
    let (r2, body2, _, _) = parts(b2);
    if r <= 0.0 {
        return hits;
    }
    let fell = |n: usize| b[i - n].close < b[i - n - 5].close;
    let rose = |n: usize| b[i - n].close > b[i - n - 5].close;
    let small = 0.1 * r < body && body <= 0.35 * r;
    if body <= 0.1 * r {
        if lo >= 0.6 * r && up <= 0.1 * r {
            hits.push(("Dragonfly Doji", "bullish"));
        } else if up >= 0.6 * r && lo <= 0.1 * r {
            hits.push(("Gravestone Doji", "bearish"));
        } else {
            hits.push(("Doji", "neutral"));
        }
    } else if small && lo >= 2.0 * body && up <= 0.15 * r && (fell(1) || rose(1)) {
        hits.push(if fell(1) {
            ("Hammer", "bullish")
        } else {
            ("Hanging Man", "bearish")
        });
    } else if small && up >= 2.0 * body && lo <= 0.15 * r && (fell(1) || rose(1)) {
        hits.push(if fell(1) {
            ("Inverted Hammer", "bullish")
        } else {
            ("Shooting Star", "bearish")
        });
    } else if body <= 0.3 * r && up >= body && lo >= body {
        hits.push(("Spinning Top", "neutral"));
    }
    if red(b1) && green(b0) && b0.open <= b1.close && b0.close >= b1.open && body > body1 && fell(2)
    {
        hits.push(("Bullish Engulfing", "bullish"));
    }
    if green(b1) && red(b0) && b0.open >= b1.close && b0.close <= b1.open && body > body1 && rose(2)
    {
        hits.push(("Bearish Engulfing", "bearish"));
    }
    let long1 = r1 > 0.0 && body1 >= 0.6 * r1;
    if long1
        && red(b1)
        && green(b0)
        && b0.open >= b1.close
        && b0.close <= b1.open
        && body <= 0.5 * body1
        && fell(2)
    {
        hits.push(("Bullish Harami", "bullish"));
    }
    if long1
        && green(b1)
        && red(b0)
        && b0.open <= b1.close
        && b0.close >= b1.open
        && body <= 0.5 * body1
        && rose(2)
    {
        hits.push(("Bearish Harami", "bearish"));
    }
    let long2 = r2 > 0.0 && body2 >= 0.6 * r2;
    let mid2 = (b2.open + b2.close) / 2.0;
    let small1 = r1 > 0.0 && body1 <= 0.3 * r1;
    if long2
        && red(b2)
        && small1
        && b1.open.max(b1.close) < mid2
        && green(b0)
        && b0.close > mid2
        && fell(3)
    {
        hits.push(("Morning Star", "bullish"));
    }
    if long2
        && green(b2)
        && small1
        && b1.open.min(b1.close) > mid2
        && red(b0)
        && b0.close < mid2
        && rose(3)
    {
        hits.push(("Evening Star", "bearish"));
    }
    let soldier = |c: &Candle, p: &Candle| {
        let (rr, bd, u, _) = parts(c);
        green(c)
            && rr > 0.0
            && bd >= 0.5 * rr
            && u <= 0.25 * rr
            && c.close > p.close
            && p.open <= c.open
            && c.open <= p.close
    };
    let crow = |c: &Candle, p: &Candle| {
        let (rr, bd, _, l) = parts(c);
        red(c)
            && rr > 0.0
            && bd >= 0.5 * rr
            && l <= 0.25 * rr
            && c.close < p.close
            && p.close <= c.open
            && c.open <= p.open
    };
    if green(b2) && long2 && soldier(b1, b2) && soldier(b0, b1) {
        hits.push(("Three White Soldiers", "bullish"));
    }
    if red(b2) && long2 && crow(b1, b2) && crow(b0, b1) {
        hits.push(("Three Black Crows", "bearish"));
    }
    hits
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Context {
    pub zone: &'static str,
    pub range_pos: f64,
    pub rel_volume: Option<f64>,
}

pub const LOOK: usize = 21;

pub fn context(b: &[Candle], i: usize, look: usize) -> Context {
    let w = &b[(i + 1).saturating_sub(look)..=i];
    let lo = w.iter().map(|x| x.low).fold(f64::INFINITY, f64::min);
    let hi = w.iter().map(|x| x.high).fold(f64::NEG_INFINITY, f64::max);
    let pos = if hi > lo {
        (b[i].close - lo) / (hi - lo)
    } else {
        0.5
    };
    let prev = &b[i.saturating_sub(10)..i];
    let sum: f64 = prev.iter().map(|x| x.volume).sum();
    let rel = if !prev.is_empty() && sum != 0.0 {
        Some(b[i].volume / (sum / prev.len() as f64))
    } else {
        None
    };
    Context {
        zone: if pos <= 0.25 {
            "low"
        } else if pos >= 0.75 {
            "high"
        } else {
            "mid"
        },
        range_pos: pos,
        rel_volume: rel,
    }
}

pub fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

pub fn in_position(bias: &str, zone: &str) -> bool {
    (bias == "bullish" && zone == "low") || (bias == "bearish" && zone == "high")
}

pub fn volume_spike(b: &[Candle], i: usize, threshold: f64) -> Option<f64> {
    context(b, i, LOOK).rel_volume.filter(|r| *r >= threshold)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(o: f64, h: f64, l: f64, cl: f64, v: f64) -> Candle {
        Candle {
            open: o,
            high: h,
            low: l,
            close: cl,
            volume: v,
        }
    }

    #[test]
    fn a_hammer_after_a_fall_on_three_times_the_volume() {
        let mut b: Vec<Candle> = (0..9)
            .map(|k| {
                let d = 3.0 * k as f64;
                c(130.0 - d, 131.0 - d, 128.0 - d, 129.0 - d, 100.0)
            })
            .collect();
        b.push(c(99.0, 100.3, 96.0, 100.0, 300.0));
        let i = b.len() - 1;
        assert_eq!(detect(&b, i), [("Hammer", "bullish")]);
        let ctx = context(&b, i, LOOK);
        assert_eq!(ctx.zone, "low");
        assert_eq!(round2(ctx.rel_volume.unwrap()), 3.0);
        assert_eq!(volume_spike(&b, i, 2.0).map(round2), Some(3.0));
        assert!(in_position("bullish", ctx.zone));
        assert!(detect(&b[..8], 7).is_empty());
    }

    #[test]
    fn round2_is_pythons_round() {
        assert_eq!(round2(0.125), 0.12);
        assert_eq!(round2(0.375), 0.38);
        assert_eq!(round2(2.675), 2.67);
        assert_eq!(round2(1.005), 1.0);
        assert_eq!(round2(0.5), 0.5);
    }
}
