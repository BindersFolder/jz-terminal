use crate::maths::jsnum;
use crate::maths::params::INT_MAX;
use crate::maths::registry::Calc;
use crate::maths::ta;
use crate::maths::{Candle, JsVal, Obj, Params, Result};

const N: f64 = f64::NAN;

pub const CALCS: &[(&str, Calc)] = &[
    ("elder", elder as Calc),
    ("bop", bop as Calc),
    ("rvgi", rvgi as Calc),
    ("dmi", dmi as Calc),
    ("adx", adx as Calc),
    ("aroon", aroon as Calc),
    ("vortex", vortex as Calc),
    ("chop", chop as Calc),
    ("chopzone", chopzone as Calc),
    ("trendstrength", trendstrength as Calc),
    ("mass", mass as Calc),
    ("psar", psar as Calc),
    ("supertrend", supertrend as Calc),
    ("vstop", vstop as Calc),
    ("cks", cks as Calc),
    ("ichimoku", ichimoku as Calc),
    ("alligator", alligator as Calc),
    ("pivots", pivots as Calc),
    ("pdhl", pdhl as Calc),
    ("pivotshl", pivotshl as Calc),
    ("zigzag", zigzag as Calc),
];

fn offset(p: &Params, key: &str) -> Result<f64> {
    p.int_min(key, -(INT_MAX as i64))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dmi {
    pub plus: Vec<f64>,
    pub minus: Vec<f64>,
    pub adx: Vec<f64>,
}

pub fn dmi_of(bars: &[Candle], di_len: usize, adx_len: usize) -> Dmi {
    let t = ta::tr(bars);
    let plus_dm: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if i == 0 {
                return N;
            }
            let up = b.high - bars[i - 1].high;
            let down = bars[i - 1].low - b.low;
            if up > down && up > 0.0 { up } else { 0.0 }
        })
        .collect();
    let minus_dm: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if i == 0 {
                return N;
            }
            let up = b.high - bars[i - 1].high;
            let down = bars[i - 1].low - b.low;
            if down > up && down > 0.0 { down } else { 0.0 }
        })
        .collect();
    let t1: Vec<f64> = t
        .iter()
        .enumerate()
        .map(|(i, &v)| if i != 0 { v } else { N })
        .collect();
    let trur = ta::rma(&t1, di_len);
    let plus: Vec<f64> = ta::rma(&plus_dm, di_len)
        .iter()
        .enumerate()
        .map(|(i, &v)| (100.0 * v) / trur[i])
        .collect();
    let minus: Vec<f64> = ta::rma(&minus_dm, di_len)
        .iter()
        .enumerate()
        .map(|(i, &v)| (100.0 * v) / trur[i])
        .collect();
    let dx: Vec<f64> = plus
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let s = v + minus[i];
            (v - minus[i]).abs() / (if s == 0.0 { 1.0 } else { s })
        })
        .collect();
    let adx = ta::rma(&dx, adx_len)
        .into_iter()
        .map(|v| 100.0 * v)
        .collect();
    Dmi { plus, minus, adx }
}

pub fn psar_of(bars: &[Candle], start: f64, inc: f64, max: f64) -> Vec<f64> {
    let mut out = vec![N; bars.len()];
    if bars.len() < 2 {
        return out;
    }
    let mut up = bars[1].close >= bars[0].close;
    let mut af = start;
    let mut ep = if up { bars[0].high } else { bars[0].low };
    let mut sar = if up { bars[0].low } else { bars[0].high };
    for i in 1..bars.len() {
        let b = &bars[i];
        let p = &bars[i - 1];
        sar = sar + af * (ep - sar);
        if up {
            sar = jsnum::min3(sar, p.low, if i > 1 { bars[i - 2].low } else { p.low });
            if b.low < sar {
                up = false;
                sar = ep;
                ep = b.low;
                af = start;
            } else if b.high > ep {
                ep = b.high;
                af = jsnum::min(af + inc, max);
            }
        } else {
            sar = jsnum::max3(sar, p.high, if i > 1 { bars[i - 2].high } else { p.high });
            if b.high > sar {
                up = true;
                sar = ep;
                ep = b.high;
                af = start;
            } else if b.low < ep {
                ep = b.low;
                af = jsnum::min(af + inc, max);
            }
        }
        out[i] = sar;
    }
    out
}

pub fn supertrend_of(bars: &[Candle], factor: f64, atr_len: usize) -> (Vec<f64>, Vec<f64>) {
    let a = ta::atr(bars, atr_len);
    let mut st = vec![N; bars.len()];
    let mut dir = vec![N; bars.len()];
    let mut prev_upper = N;
    let mut prev_lower = N;
    let mut prev_st = N;
    for i in 0..bars.len() {
        let b = &bars[i];
        let mid = (b.high + b.low) / 2.0;
        if !jsnum::is_num(a[i]) {
            continue;
        }
        let mut upper = mid + factor * a[i];
        let mut lower = mid - factor * a[i];
        let prev_close = if i != 0 { bars[i - 1].close } else { N };
        if jsnum::is_num(prev_lower) {
            lower = if lower > prev_lower || prev_close < prev_lower {
                lower
            } else {
                prev_lower
            };
        }
        if jsnum::is_num(prev_upper) {
            upper = if upper < prev_upper || prev_close > prev_upper {
                upper
            } else {
                prev_upper
            };
        }
        let d: f64 = if !jsnum::is_num(prev_st) {
            1.0
        } else if prev_st == prev_upper {
            if b.close > upper { -1.0 } else { 1.0 }
        } else if b.close < lower {
            1.0
        } else {
            -1.0
        };
        st[i] = if d == -1.0 { lower } else { upper };
        dir[i] = d;
        prev_upper = upper;
        prev_lower = lower;
        prev_st = st[i];
    }
    (st, dir)
}

pub fn vstop_of(bars: &[Candle], length: usize, factor: f64) -> (Vec<f64>, Vec<f64>) {
    let a = ta::atr(bars, length);
    let t = ta::tr(bars);
    let mut up = vec![N; bars.len()];
    let mut down = vec![N; bars.len()];
    let mut max = N;
    let mut min = N;
    let mut stop = N;
    let mut uptrend = true;
    for (i, b) in bars.iter().enumerate() {
        let m = if jsnum::is_num(a[i]) {
            a[i] * factor
        } else {
            t[i]
        };
        max = if i != 0 {
            jsnum::max(max, b.close)
        } else {
            b.close
        };
        min = if i != 0 {
            jsnum::min(min, b.close)
        } else {
            b.close
        };
        stop = if !jsnum::is_num(stop) {
            b.close
        } else if uptrend {
            jsnum::max(stop, max - m)
        } else {
            jsnum::min(stop, min + m)
        };
        let was = uptrend;
        uptrend = b.close - stop >= 0.0;
        if uptrend != was {
            max = b.close;
            min = b.close;
            stop = if uptrend { max - m } else { min + m };
        }
        if uptrend {
            up[i] = stop;
        } else {
            down[i] = stop;
        }
    }
    (up, down)
}

pub fn zigzag_of(bars: &[Candle], deviation: f64, depth: f64) -> Vec<f64> {
    let n = bars.len();
    let mut out = vec![N; n];
    let dev = deviation / 100.0;
    let mut piv: Vec<(usize, f64)> = Vec::new();
    let mut dir: i32 = 0;
    let mut ext: usize = 0;
    let mut hi_i: usize = 0;
    let mut lo_i: usize = 0;
    for i in 1..n {
        let b = &bars[i];
        if dir == 0 {
            if b.high > bars[hi_i].high {
                hi_i = i;
            }
            if b.low < bars[lo_i].low {
                lo_i = i;
            }
            if i > hi_i && b.low <= bars[hi_i].high * (1.0 - dev) {
                piv.push((hi_i, bars[hi_i].high));
                dir = -1;
                ext = i;
            } else if i > lo_i && b.high >= bars[lo_i].low * (1.0 + dev) {
                piv.push((lo_i, bars[lo_i].low));
                dir = 1;
                ext = i;
            }
            continue;
        }
        let last = *piv.last().expect("a pivot once a leg is confirmed");
        let lp = piv.len() - 1;
        if dir == 1 {
            if b.high > bars[ext].high {
                ext = i;
            } else if b.low <= bars[ext].high * (1.0 - dev) && ext as f64 - last.0 as f64 >= depth {
                piv.push((ext, bars[ext].high));
                dir = -1;
                ext = i;
            } else if b.low < last.1 {
                piv[lp] = (i, b.low);
                ext = i;
            }
        } else if b.low < bars[ext].low {
            ext = i;
        } else if b.high >= bars[ext].low * (1.0 + dev) && ext as f64 - last.0 as f64 >= depth {
            piv.push((ext, bars[ext].low));
            dir = 1;
            ext = i;
        } else if b.high > last.1 {
            piv[lp] = (i, b.high);
            ext = i;
        }
    }
    if dir != 0 && ext > piv[piv.len() - 1].0 {
        piv.push((
            ext,
            if dir == 1 {
                bars[ext].high
            } else {
                bars[ext].low
            },
        ));
    }
    for k in 0..piv.len() {
        let a = piv[k];
        out[a.0] = a.1;
        if let Some(&b) = piv.get(k + 1) {
            let mut i = a.0 + 1;
            while i < b.0 {
                out[i] = a.1 + ((b.1 - a.1) * (i as f64 - a.0 as f64)) / (b.0 as f64 - a.0 as f64);
                i += 1;
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pivots {
    pub p: Vec<f64>,
    pub r1: Vec<f64>,
    pub s1: Vec<f64>,
    pub r2: Vec<f64>,
    pub s2: Vec<f64>,
    pub r3: Vec<f64>,
    pub s3: Vec<f64>,
    pub breaks: Vec<bool>,
}

pub fn pivots_of(bars: &[Candle], period: &str) -> Pivots {
    let mut per = period;
    if per == "auto" {
        let step = if bars.len() > 1 {
            bars[1].time - bars[0].time
        } else {
            86400.0
        };
        per = if step <= 900.0 {
            "day"
        } else if step < 86400.0 {
            "week"
        } else if step < 7.0 * 86400.0 {
            "month"
        } else {
            "year"
        };
    }
    let n = bars.len();
    let mut o = Pivots {
        p: vec![N; n],
        r1: vec![N; n],
        s1: vec![N; n],
        r2: vec![N; n],
        s2: vec![N; n],
        r3: vec![N; n],
        s3: vec![N; n],
        breaks: vec![false; n],
    };
    let mut key: Option<String> = None;
    let mut cur: Option<(f64, f64, f64)> = None;
    let mut prev: Option<(f64, f64, f64)> = None;
    for (i, b) in bars.iter().enumerate() {
        let k = ta::period_key(b.time, per);
        if key.as_deref() != Some(k.as_str()) {
            if cur.is_some() {
                prev = cur;
            }
            cur = Some((b.high, b.low, b.close));
            key = Some(k);
            o.breaks[i] = true;
        } else if let Some(c) = cur.as_mut() {
            c.0 = jsnum::max(c.0, b.high);
            c.1 = jsnum::min(c.1, b.low);
            c.2 = b.close;
        }
        if let Some((h, l, c)) = prev {
            let pp = (h + l + c) / 3.0;
            o.p[i] = pp;
            o.r1[i] = 2.0 * pp - l;
            o.s1[i] = 2.0 * pp - h;
            o.r2[i] = pp + (h - l);
            o.s2[i] = pp - (h - l);
            o.r3[i] = h + 2.0 * (pp - l);
            o.s3[i] = l - 2.0 * (h - pp);
        }
    }
    o
}

pub fn pivot_markers(bars: &[Candle], left: usize, right: usize) -> Vec<JsVal> {
    let mut markers = Vec::new();
    let mut c = left;
    while c + right < bars.len() {
        let b = &bars[c];
        let mut is_high = true;
        let mut is_low = true;
        for j in 1..=left {
            if bars[c - j].high >= b.high {
                is_high = false;
            }
            if bars[c - j].low <= b.low {
                is_low = false;
            }
        }
        for j in 1..=right {
            if bars[c + j].high > b.high {
                is_high = false;
            }
            if bars[c + j].low < b.low {
                is_low = false;
            }
        }
        if is_high {
            markers.push(marker(b.time, "aboveBar", "#ef5350", b.high));
        }
        if is_low {
            markers.push(marker(b.time, "belowBar", "#26a69a", b.low));
        }
        c += 1;
    }
    markers
}

fn marker(time: f64, position: &str, color: &str, price: f64) -> JsVal {
    let mut m = Obj::with_capacity(5);
    m.set("time", time);
    m.set("position", position);
    m.set("shape", "circle");
    m.set("color", color);
    m.set("text", jsnum::to_string(price));
    JsVal::Obj(m)
}

fn obj(entries: Vec<(&str, JsVal)>) -> Result<JsVal> {
    let mut o = Obj::with_capacity(entries.len());
    for (k, v) in entries {
        o.set(k, v);
    }
    Ok(JsVal::Obj(o))
}

fn elder(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let e = ta::ema(&ta::source(bars, "close"), n);
    let bull: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| b.high - e[i])
        .collect();
    let bear: Vec<f64> = bars.iter().enumerate().map(|(i, b)| b.low - e[i]).collect();
    obj(vec![("bull", bull.into()), ("bear", bear.into())])
}

fn bop(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    let value: Vec<f64> = bars
        .iter()
        .map(|b| {
            if b.high == b.low {
                0.0
            } else {
                (b.close - b.open) / (b.high - b.low)
            }
        })
        .collect();
    obj(vec![("value", value.into())])
}

fn rvgi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let num = ta::swma(&bars.iter().map(|b| b.close - b.open).collect::<Vec<_>>());
    let den = ta::swma(&bars.iter().map(|b| b.high - b.low).collect::<Vec<_>>());
    let sn = ta::sum(&num, n);
    let sd = ta::sum(&den, n);
    let value: Vec<f64> = sn.iter().enumerate().map(|(i, &v)| v / sd[i]).collect();
    let signal = ta::swma(&value);
    obj(vec![("value", value.into()), ("signal", signal.into())])
}

fn dmi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let d = dmi_of(bars, p.len("diLength")?, p.len("adxSmoothing")?);
    obj(vec![
        ("plus", d.plus.into()),
        ("minus", d.minus.into()),
        ("adx", d.adx.into()),
    ])
}

fn adx(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let d = dmi_of(bars, p.len("diLength")?, p.len("adxSmoothing")?);
    obj(vec![("adx", d.adx.into())])
}

fn aroon(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let nf = n as f64;
    let hb = ta::extreme_bars(&ta::source(bars, "high"), n + 1, |a, b| a > b);
    let lb = ta::extreme_bars(&ta::source(bars, "low"), n + 1, |a, b| a < b);
    let up: Vec<f64> = hb.iter().map(|&v| (100.0 * (v + nf)) / nf).collect();
    let down: Vec<f64> = lb.iter().map(|&v| (100.0 * (v + nf)) / nf).collect();
    obj(vec![("up", up.into()), ("down", down.into())])
}

fn vortex(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let vmp = ta::sum(
        &bars
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if i != 0 {
                    (b.high - bars[i - 1].low).abs()
                } else {
                    N
                }
            })
            .collect::<Vec<_>>(),
        n,
    );
    let vmm = ta::sum(
        &bars
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if i != 0 {
                    (b.low - bars[i - 1].high).abs()
                } else {
                    N
                }
            })
            .collect::<Vec<_>>(),
        n,
    );
    let st = ta::sum(
        &ta::tr(bars)
            .iter()
            .enumerate()
            .map(|(i, &v)| if i != 0 { v } else { N })
            .collect::<Vec<_>>(),
        n,
    );
    let plus: Vec<f64> = vmp.iter().enumerate().map(|(i, &v)| v / st[i]).collect();
    let minus: Vec<f64> = vmm.iter().enumerate().map(|(i, &v)| v / st[i]).collect();
    obj(vec![("plus", plus.into()), ("minus", minus.into())])
}

fn chop(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let s = ta::sum(&ta::tr(bars), n);
    let hh = ta::highest(&ta::source(bars, "high"), n);
    let ll = ta::lowest(&ta::source(bars, "low"), n);
    let nf = n as f64;
    let value: Vec<f64> = s
        .iter()
        .enumerate()
        .map(|(i, &v)| (100.0 * jsnum::log10(v / (hh[i] - ll[i]))) / jsnum::log10(nf))
        .collect();
    obj(vec![("value", value.into())])
}

fn chopzone(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    let e = ta::ema(&ta::source(bars, "close"), 34);
    let avg = ta::source(bars, "hlc3");
    let hh = ta::highest(&ta::source(bars, "high"), 30);
    let ll = ta::lowest(&ta::source(bars, "low"), 30);
    let mut colors: Vec<&'static str> = vec!["#FDD835"; bars.len()];
    let value: Vec<f64> = (0..bars.len())
        .map(|i| {
            if i == 0 || !jsnum::is_num(e[i - 1]) || !jsnum::is_num(e[i]) {
                return N;
            }
            let span = (25.0 / (hh[i] - ll[i])) * ll[i];
            let y2 = ((e[i - 1] - e[i]) / avg[i]) * span;
            let a1 = jsnum::round(
                (180.0 * jsnum::acos(1.0 / (1.0 + y2 * y2).sqrt())) / std::f64::consts::PI,
            );
            let a = if y2 > 0.0 { -a1 } else { a1 };
            colors[i] = if a >= 5.0 {
                "#26C6DA"
            } else if a >= 3.57 {
                "#43A047"
            } else if a >= 2.14 {
                "#A5D6A7"
            } else if a >= 0.71 {
                "#009688"
            } else if a <= -5.0 {
                "#D50000"
            } else if a <= -3.57 {
                "#E91E63"
            } else if a <= -2.14 {
                "#FF6D00"
            } else if a <= -0.71 {
                "#FFB74D"
            } else {
                "#FDD835"
            };
            1.0
        })
        .collect();
    let colors: Vec<JsVal> = colors.into_iter().map(JsVal::from).collect();
    obj(vec![
        ("value", value.into()),
        ("colors", JsVal::Arr(colors)),
    ])
}

fn trendstrength(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let c = ta::source(bars, "close");
    let idx: Vec<f64> = (0..n).map(|k| k as f64).collect();
    let value: Vec<f64> = (0..c.len())
        .map(|i| {
            if i + 1 < n {
                return N;
            }
            let w = &c[i + 1 - n..=i];
            if w.iter().all(|&v| jsnum::is_num(v)) {
                ta::pearson(&idx, w)
            } else {
                N
            }
        })
        .collect();
    obj(vec![("value", value.into())])
}

fn mass(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let span: Vec<f64> = bars.iter().map(|b| b.high - b.low).collect();
    let e1 = ta::ema(&span, 9);
    let e2 = ta::ema(&e1, 9);
    let r: Vec<f64> = e1.iter().enumerate().map(|(i, &v)| v / e2[i]).collect();
    obj(vec![("value", ta::sum(&r, n).into())])
}

fn psar(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let (start, inc, max) = (p.num("start")?, p.num("inc")?, p.num("max")?);
    obj(vec![("value", psar_of(bars, start, inc, max).into())])
}

fn supertrend(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let atr_len = p.len("atrLength")?;
    let factor = p.num("factor")?;
    let (st, dir) = supertrend_of(bars, factor, atr_len);
    let up: Vec<f64> = st
        .iter()
        .enumerate()
        .map(|(i, &v)| if dir[i] < 0.0 { v } else { N })
        .collect();
    let down: Vec<f64> = st
        .iter()
        .enumerate()
        .map(|(i, &v)| if dir[i] > 0.0 { v } else { N })
        .collect();
    obj(vec![
        ("up", up.into()),
        ("down", down.into()),
        ("direction", dir.into()),
    ])
}

fn vstop(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let factor = p.num("factor")?;
    let (up, down) = vstop_of(bars, length, factor);
    obj(vec![("up", up.into()), ("down", down.into())])
}

fn cks(bars: &[Candle], params: &Params) -> Result<JsVal> {
    let p = params.len("p")?;
    let x = params.num("x")?;
    let q = params.len("q")?;
    let a = ta::atr(bars, p);
    let hh = ta::highest(&ta::source(bars, "high"), p);
    let ll = ta::lowest(&ta::source(bars, "low"), p);
    let first_high: Vec<f64> = hh.iter().enumerate().map(|(i, &v)| v - x * a[i]).collect();
    let first_low: Vec<f64> = ll.iter().enumerate().map(|(i, &v)| v + x * a[i]).collect();
    let stop_short = ta::whole(&ta::highest(&first_high, q), &first_high, q);
    let stop_long = ta::whole(&ta::lowest(&first_low, q), &first_low, q);
    obj(vec![
        ("stopShort", stop_short.into()),
        ("stopLong", stop_long.into()),
    ])
}

fn ichimoku(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let conv_n = p.len("conversion")?;
    let base_n = p.len("base")?;
    let span_b_n = p.len("spanB")?;
    let displacement = offset(p, "displacement")?;
    let hi = ta::source(bars, "high");
    let lo = ta::source(bars, "low");
    let mid = |n: usize| -> Vec<f64> {
        let ll = ta::lowest(&lo, n);
        ta::highest(&hi, n)
            .iter()
            .enumerate()
            .map(|(i, &v)| (v + ll[i]) / 2.0)
            .collect()
    };
    let conversion = mid(conv_n);
    let base = mid(base_n);
    let a: Vec<f64> = conversion
        .iter()
        .enumerate()
        .map(|(i, &v)| (v + base[i]) / 2.0)
        .collect();
    let b = mid(span_b_n);
    let off = displacement - 1.0;
    let lagging = ta::shift_forward(&ta::source(bars, "close"), (-off) as i64);
    let span_a = ta::shift_forward(&a, off as i64);
    let span_b = ta::shift_forward(&b, off as i64);
    obj(vec![
        ("conversion", conversion.into()),
        ("base", base.into()),
        ("lagging", lagging.into()),
        ("spanA", span_a.into()),
        ("spanB", span_b.into()),
        ("extendBars", JsVal::Num(off)),
    ])
}

fn alligator(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let jaw_len = p.len("jawLength")?;
    let jaw_off = offset(p, "jawOffset")?;
    let teeth_len = p.len("teethLength")?;
    let teeth_off = offset(p, "teethOffset")?;
    let lips_len = p.len("lipsLength")?;
    let lips_off = offset(p, "lipsOffset")?;
    let h2 = ta::source(bars, "hl2");
    let jaw = ta::shift_forward(&ta::rma(&h2, jaw_len), jaw_off as i64);
    let teeth = ta::shift_forward(&ta::rma(&h2, teeth_len), teeth_off as i64);
    let lips = ta::shift_forward(&ta::rma(&h2, lips_len), lips_off as i64);
    obj(vec![
        ("jaw", jaw.into()),
        ("teeth", teeth.into()),
        ("lips", lips.into()),
        (
            "extendBars",
            JsVal::Num(jsnum::max3(jaw_off, teeth_off, lips_off)),
        ),
    ])
}

fn pivots(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let o = pivots_of(bars, p.str("period")?);
    obj(vec![
        ("p", o.p.into()),
        ("r1", o.r1.into()),
        ("s1", o.s1.into()),
        ("r2", o.r2.into()),
        ("s2", o.s2.into()),
        ("r3", o.r3.into()),
        ("s3", o.s3.into()),
        ("breaks", o.breaks.into()),
    ])
}

fn pdhl(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let period = p.str("period")?;
    let n = bars.len();
    let mut high = vec![N; n];
    let mut low = vec![N; n];
    let mut breaks = vec![false; n];
    let mut key: Option<String> = None;
    let mut cur: Option<(f64, f64)> = None;
    let mut prev: Option<(f64, f64)> = None;
    for (i, b) in bars.iter().enumerate() {
        let k = ta::period_key(b.time, period);
        if key.as_deref() != Some(k.as_str()) {
            prev = cur;
            cur = Some((b.high, b.low));
            key = Some(k);
            breaks[i] = true;
        } else if let Some(c) = cur.as_mut() {
            c.0 = jsnum::max(c.0, b.high);
            c.1 = jsnum::min(c.1, b.low);
        }
        if let Some((h, l)) = prev {
            high[i] = h;
            low[i] = l;
        }
    }
    obj(vec![
        ("high", high.into()),
        ("low", low.into()),
        ("breaks", breaks.into()),
    ])
}

fn pivotshl(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let left = p.int_min("left", 0)? as usize;
    let right = p.int_min("right", 0)? as usize;
    obj(vec![(
        "markers",
        JsVal::Arr(pivot_markers(bars, left, right)),
    )])
}

fn zigzag(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let deviation = p.num("deviation")?;
    let depth = offset(p, "depth")?;
    obj(vec![("value", zigzag_of(bars, deviation, depth).into())])
}
