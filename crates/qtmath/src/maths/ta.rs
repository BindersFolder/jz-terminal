use super::jsnum;
use super::{Candle, vol};

#[inline]
pub fn at(src: &[f64], i: i64) -> f64 {
    if i >= 0 && (i as u64) < src.len() as u64 {
        src[i as usize]
    } else {
        f64::NAN
    }
}

#[inline]
fn truthy(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}

#[inline]
fn nans(len: usize) -> Vec<f64> {
    vec![f64::NAN; len]
}

pub fn source(bars: &[Candle], name: &str) -> Vec<f64> {
    match name {
        "open" => bars.iter().map(|b| b.open).collect(),
        "high" => bars.iter().map(|b| b.high).collect(),
        "low" => bars.iter().map(|b| b.low).collect(),
        "volume" => bars.iter().map(vol).collect(),
        "hl2" => bars.iter().map(|b| (b.high + b.low) / 2.0).collect(),
        "hlc3" => bars
            .iter()
            .map(|b| (b.high + b.low + b.close) / 3.0)
            .collect(),
        "ohlc4" => bars
            .iter()
            .map(|b| (b.open + b.high + b.low + b.close) / 4.0)
            .collect(),
        "hlcc4" => bars
            .iter()
            .map(|b| (b.high + b.low + 2.0 * b.close) / 4.0)
            .collect(),
        _ => bars.iter().map(|b| b.close).collect(),
    }
}

pub fn change(src: &[f64], n: usize) -> Vec<f64> {
    src.iter()
        .enumerate()
        .map(|(i, &v)| if i >= n { v - src[i - n] } else { f64::NAN })
        .collect()
}

pub fn sum(src: &[f64], n: usize) -> Vec<f64> {
    let mut out = nans(src.len());
    let ni = n as i64;
    let mut s = 0.0f64;
    let mut valid: i64 = 0;
    for i in 0..src.len() {
        let ii = i as i64;
        if jsnum::is_num(src[i]) {
            s += src[i];
            valid += 1;
        }
        if ii >= ni && jsnum::is_num(at(src, ii - ni)) {
            s -= at(src, ii - ni);
            valid -= 1;
        }
        if ii >= ni - 1 && valid == ni {
            out[i] = s;
        }
    }
    out
}

pub fn sma(src: &[f64], n: usize) -> Vec<f64> {
    let nf = n as f64;
    sum(src, n).into_iter().map(|v| v / nf).collect()
}

pub fn smoothed(src: &[f64], n: usize, alpha: f64) -> Vec<f64> {
    let mut out = nans(src.len());
    let nf = n as f64;
    let mut prev = f64::NAN;
    let mut seed_sum = 0.0f64;
    let mut seed_count: usize = 0;
    for i in 0..src.len() {
        let v = src[i];
        if !jsnum::is_num(v) {
            continue;
        }
        if !jsnum::is_num(prev) {
            seed_sum += v;
            seed_count += 1;
            if seed_count == n {
                prev = seed_sum / nf;
                out[i] = prev;
            }
            continue;
        }
        prev = alpha * v + (1.0 - alpha) * prev;
        out[i] = prev;
    }
    out
}

pub fn ema(src: &[f64], n: usize) -> Vec<f64> {
    smoothed(src, n, 2.0 / (n as f64 + 1.0))
}

pub fn rma(src: &[f64], n: usize) -> Vec<f64> {
    smoothed(src, n, 1.0 / n as f64)
}

pub fn wma(src: &[f64], n: usize) -> Vec<f64> {
    let mut out = nans(src.len());
    let nf = n as f64;
    let denom = (nf * (nf + 1.0)) / 2.0;
    let start = n.saturating_sub(1);
    for i in start..src.len() {
        let mut s = 0.0f64;
        let mut ok = true;
        for j in 0..n {
            let v = at(src, i as i64 - j as i64);
            if !jsnum::is_num(v) {
                ok = false;
                break;
            }
            s += v * ((n - j) as f64);
        }
        if ok {
            out[i] = s / denom;
        }
    }
    out
}

pub fn vwma(src: &[f64], vol: &[f64], n: usize) -> Vec<f64> {
    let prod: Vec<f64> = src
        .iter()
        .enumerate()
        .map(|(i, &v)| v * at(vol, i as i64))
        .collect();
    let pv = sma(&prod, n);
    let vv = sma(vol, n);
    pv.iter()
        .enumerate()
        .map(|(i, &v)| {
            let d = at(&vv, i as i64);
            if truthy(d) { v / d } else { f64::NAN }
        })
        .collect()
}

pub fn hma(src: &[f64], n: usize) -> Vec<f64> {
    let half = wma(src, std::cmp::max(1, n / 2));
    let full = wma(src, n);
    let diff: Vec<f64> = half
        .iter()
        .enumerate()
        .map(|(i, &v)| 2.0 * v - full[i])
        .collect();
    let sq = (n as f64).sqrt().floor();
    let m = if sq < 1.0 { 1 } else { sq as usize };
    wma(&diff, m)
}

pub fn dema(src: &[f64], n: usize) -> Vec<f64> {
    let e1 = ema(src, n);
    let e2 = ema(&e1, n);
    e1.iter()
        .enumerate()
        .map(|(i, &v)| 2.0 * v - e2[i])
        .collect()
}

pub fn tema(src: &[f64], n: usize) -> Vec<f64> {
    let e1 = ema(src, n);
    let e2 = ema(&e1, n);
    let e3 = ema(&e2, n);
    e1.iter()
        .enumerate()
        .map(|(i, &v)| 3.0 * (v - e2[i]) + e3[i])
        .collect()
}

pub fn alma(src: &[f64], n: usize, offset: f64, sigma: f64) -> Vec<f64> {
    let nf = n as f64;
    let m = offset * (nf - 1.0);
    let s = nf / sigma;
    let w: Vec<f64> = (0..n)
        .map(|i| jsnum::exp(-jsnum::pow(i as f64 - m, 2.0) / (2.0 * s * s)))
        .collect();
    let mut norm = 0.0f64;
    for &x in &w {
        norm += x;
    }
    let mut out = nans(src.len());
    let start = n.saturating_sub(1);
    for t in start..src.len() {
        let mut acc = 0.0f64;
        let mut ok = true;
        for i in 0..n {
            let v = at(src, t as i64 - (n as i64 - 1 - i as i64));
            if !jsnum::is_num(v) {
                ok = false;
                break;
            }
            acc += v * w[i];
        }
        if ok {
            out[t] = acc / norm;
        }
    }
    out
}

pub fn linreg(src: &[f64], n: usize, offset: f64) -> Vec<f64> {
    let nf = n as f64;
    let mut out = nans(src.len());
    let start = n.saturating_sub(1);
    for t in start..src.len() {
        let (mut sx, mut sy, mut sxy, mut sxx) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        let mut ok = true;
        for i in 0..n {
            let y = at(src, t as i64 - n as i64 + 1 + i as i64);
            if !jsnum::is_num(y) {
                ok = false;
                break;
            }
            let fi = i as f64;
            sx += fi;
            sy += y;
            sxy += fi * y;
            sxx += fi * fi;
        }
        if !ok {
            continue;
        }
        let slope = (nf * sxy - sx * sy) / (nf * sxx - sx * sx);
        let intercept = (sy - slope * sx) / nf;
        out[t] = intercept + slope * (nf - 1.0 - offset);
    }
    out
}

pub fn stdev(src: &[f64], n: usize) -> Vec<f64> {
    let m = sma(src, n);
    let sq: Vec<f64> = src.iter().map(|&v| v * v).collect();
    let m2 = sma(&sq, n);
    m.iter()
        .enumerate()
        .map(|(i, &v)| jsnum::max(0.0, m2[i] - v * v).sqrt())
        .collect()
}

pub fn dev(src: &[f64], n: usize) -> Vec<f64> {
    let m = sma(src, n);
    let nf = n as f64;
    m.iter()
        .enumerate()
        .map(|(i, &mean)| {
            if !jsnum::is_num(mean) {
                return f64::NAN;
            }
            let mut s = 0.0f64;
            for j in 0..n {
                s += (at(src, i as i64 - j as i64) - mean).abs();
            }
            s / nf
        })
        .collect()
}

pub fn highest(src: &[f64], n: usize) -> Vec<f64> {
    let mut out = nans(src.len());
    let start = n.saturating_sub(1);
    for i in start..src.len() {
        let mut h = f64::NEG_INFINITY;
        for j in 0..n {
            let v = at(src, i as i64 - j as i64);
            if v > h {
                h = v;
            }
        }
        out[i] = h;
    }
    out
}

pub fn lowest(src: &[f64], n: usize) -> Vec<f64> {
    let mut out = nans(src.len());
    let start = n.saturating_sub(1);
    for i in start..src.len() {
        let mut l = f64::INFINITY;
        for j in 0..n {
            let v = at(src, i as i64 - j as i64);
            if v < l {
                l = v;
            }
        }
        out[i] = l;
    }
    out
}

pub fn extreme_bars(src: &[f64], n: usize, cmp: impl Fn(f64, f64) -> bool) -> Vec<f64> {
    let mut out = nans(src.len());
    let start = n.saturating_sub(1);
    for i in start..src.len() {
        let mut best = src[i];
        let mut off = 0.0f64;
        for j in 1..n {
            let v = at(src, i as i64 - j as i64);
            if cmp(v, best) {
                best = v;
                off = -(j as f64);
            }
        }
        out[i] = off;
    }
    out
}

pub fn tr(bars: &[Candle]) -> Vec<f64> {
    bars.iter()
        .enumerate()
        .map(|(i, b)| {
            if i == 0 {
                b.high - b.low
            } else {
                let pc = bars[i - 1].close;
                jsnum::max3(b.high - b.low, (b.high - pc).abs(), (b.low - pc).abs())
            }
        })
        .collect()
}

pub fn atr(bars: &[Candle], n: usize) -> Vec<f64> {
    rma(&tr(bars), n)
}

pub fn crossover(a: &[f64], b: &[f64]) -> Vec<bool> {
    (0..a.len())
        .map(|i| i > 0 && a[i] > at(b, i as i64) && a[i - 1] <= at(b, i as i64 - 1))
        .collect()
}

pub fn crossunder(a: &[f64], b: &[f64]) -> Vec<bool> {
    (0..a.len())
        .map(|i| i > 0 && a[i] < at(b, i as i64) && a[i - 1] >= at(b, i as i64 - 1))
        .collect()
}

pub fn rsi_of(src: &[f64], n: usize) -> Vec<f64> {
    let ch = change(src, 1);
    let ups: Vec<f64> = ch
        .iter()
        .map(|&v| {
            if jsnum::is_num(v) {
                jsnum::max(v, 0.0)
            } else {
                f64::NAN
            }
        })
        .collect();
    let up = rma(&ups, n);
    let dns: Vec<f64> = ch
        .iter()
        .map(|&v| {
            if jsnum::is_num(v) {
                jsnum::max(-v, 0.0)
            } else {
                f64::NAN
            }
        })
        .collect();
    let dn = rma(&dns, n);
    up.iter()
        .enumerate()
        .map(|(i, &u)| {
            let d = dn[i];
            if !jsnum::is_num(u) || !jsnum::is_num(d) {
                return f64::NAN;
            }
            if d == 0.0 {
                return 100.0;
            }
            if u == 0.0 {
                return 0.0;
            }
            100.0 - 100.0 / (1.0 + u / d)
        })
        .collect()
}

pub fn stoch_of(src: &[f64], high: &[f64], low: &[f64], n: usize) -> Vec<f64> {
    let hh = highest(high, n);
    let ll = lowest(low, n);
    src.iter()
        .enumerate()
        .map(|(i, &v)| {
            let (h, l) = (at(&hh, i as i64), at(&ll, i as i64));
            if h - l == 0.0 {
                f64::NAN
            } else {
                (100.0 * (v - l)) / (h - l)
            }
        })
        .collect()
}

pub fn cum(src: &[f64]) -> Vec<f64> {
    let mut s = 0.0f64;
    src.iter()
        .map(|&v| {
            s += if jsnum::is_num(v) { v } else { 0.0 };
            s
        })
        .collect()
}

pub fn shift_forward(src: &[f64], k: i64) -> Vec<f64> {
    let extra = if k > 0 { k as usize } else { 0 };
    let mut out = nans(src.len() + extra);
    for (i, &v) in src.iter().enumerate() {
        let to = i as i64 + k;
        if to >= 0 {
            out[to as usize] = v;
        }
    }
    out
}

pub fn whole(out: &[f64], src: &[f64], n: usize) -> Vec<f64> {
    out.iter()
        .enumerate()
        .map(|(i, &v)| {
            for j in 0..n {
                if !jsnum::is_num(at(src, i as i64 - j as i64)) {
                    return f64::NAN;
                }
            }
            v
        })
        .collect()
}

pub fn pearson(x: &[f64], y: &[f64]) -> f64 {
    let n = x.len();
    let nf = n as f64;
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    for i in 0..n {
        sx += x[i];
        sy += at(y, i as i64);
    }
    let mx = sx / nf;
    let my = sy / nf;
    let (mut sxy, mut sxx, mut syy) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..n {
        let yi = at(y, i as i64);
        sxy += (x[i] - mx) * (yi - my);
        sxx += jsnum::pow(x[i] - mx, 2.0);
        syy += jsnum::pow(yi - my, 2.0);
    }
    if truthy(sxx) && truthy(syy) {
        sxy / (sxx * syy).sqrt()
    } else {
        f64::NAN
    }
}

pub fn avg_ranks(v: &[f64]) -> Vec<f64> {
    v.iter()
        .map(|&a| {
            let mut less = 0.0f64;
            let mut eq = 0.0f64;
            for &b in v {
                if b < a {
                    less += 1.0;
                } else if b == a {
                    eq += 1.0;
                }
            }
            less + (eq + 1.0) / 2.0
        })
        .collect()
}

pub fn percent_rank(src: &[f64], n: usize) -> Vec<f64> {
    let nf = n as f64;
    src.iter()
        .enumerate()
        .map(|(i, &v)| {
            if i < n || !jsnum::is_num(v) {
                return f64::NAN;
            }
            let mut less = 0.0f64;
            for j in 1..=n {
                let w = at(src, i as i64 - j as i64);
                if !jsnum::is_num(w) {
                    return f64::NAN;
                }
                if w <= v {
                    less += 1.0;
                }
            }
            (100.0 * less) / nf
        })
        .collect()
}

pub fn updown_streak(src: &[f64]) -> Vec<f64> {
    let mut ud = 0.0f64;
    src.iter()
        .enumerate()
        .map(|(i, &v)| {
            if i == 0 || v == src[i - 1] {
                ud = 0.0;
            } else if v > src[i - 1] {
                ud = if ud <= 0.0 { 1.0 } else { ud + 1.0 };
            } else {
                ud = if ud >= 0.0 { -1.0 } else { ud - 1.0 };
            }
            ud
        })
        .collect()
}

pub fn swma(src: &[f64]) -> Vec<f64> {
    (0..src.len())
        .map(|i| {
            if i >= 3 {
                (src[i - 3] + 2.0 * src[i - 2] + 2.0 * src[i - 1] + src[i]) / 6.0
            } else {
                f64::NAN
            }
        })
        .collect()
}

pub fn period_key(t: f64, period: &str) -> String {
    if period == "day" || period == "month" || period == "year" {
        let ms = t * 1000.0;
        let ymd = if ms.is_finite() && ms.abs() <= 8.64e15 {
            let ms = ms.trunc() as i64;
            let days = ms.div_euclid(86_400_000);
            Some(crate::series::civil_from_days(days))
        } else {
            None
        };
        let f = |x: Option<i64>| match x {
            Some(v) => v.to_string(),
            None => "NaN".to_string(),
        };
        let (y, m, d) = match ymd {
            Some((y, m, d)) => (Some(y), Some(m - 1), Some(d)),
            None => (None, None, None),
        };
        return match period {
            "day" => format!("{}-{}-{}", f(y), f(m), f(d)),
            "month" => format!("{}-{}", f(y), f(m)),
            _ => f(y),
        };
    }
    let day = (t / 86400.0).floor();
    format!("w{}", jsnum::to_string(((day + 3.0) / 7.0).floor()))
}

pub fn session_break(key: Option<&str>, start: usize, i: usize) -> bool {
    key.is_some() && (i as i64 - start as i64) > 1
}
