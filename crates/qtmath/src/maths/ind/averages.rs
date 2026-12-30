use crate::json::Value;
use crate::maths::registry::Calc;
use crate::maths::ta::{self, at};
use crate::maths::{Candle, JsVal, Obj, Params, Result, fallback, jsnum, vol};

pub const CALCS: &[(&str, Calc)] = &[
    ("sma", sma as Calc),
    ("ema", ema as Calc),
    ("wma", wma as Calc),
    ("vwma", vwma as Calc),
    ("hma", hma as Calc),
    ("dema", dema as Calc),
    ("tema", tema as Calc),
    ("smma", smma as Calc),
    ("alma", alma as Calc),
    ("lsma", lsma as Calc),
    ("mcginley", mcginley as Calc),
    ("macross", macross as Calc),
    ("ribbon", ribbon as Calc),
    ("guppy", guppy as Calc),
    ("vwap", vwap as Calc),
    ("avwap", avwap as Calc),
    ("twap", twap as Calc),
    ("bb", bb as Calc),
    ("bbpb", bbpb as Calc),
    ("bbw", bbw as Calc),
    ("bbtrend", bbtrend as Calc),
    ("kc", kc as Calc),
    ("donchian", donchian as Calc),
    ("envelope", envelope as Calc),
    ("atr", atr as Calc),
    ("stdev", stdev as Calc),
    ("hv", hv as Calc),
    ("rvi", rvi as Calc),
];

#[inline]
fn truthy(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}

fn obj1(key: &str, v: Vec<f64>) -> JsVal {
    let mut o = Obj::with_capacity(1);
    o.set(key, v);
    JsVal::Obj(o)
}

fn src(bars: &[Candle], p: &Params) -> Result<Vec<f64>> {
    Ok(ta::source(bars, p.source()?))
}

fn sma(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::sma(&s, p.len("length")?)))
}

fn ema(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::ema(&s, p.len("length")?)))
}

fn wma(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::wma(&s, p.len("length")?)))
}

fn vwma(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = p.len("length")?;
    Ok(obj1("value", ta::vwma(&s, &ta::source(bars, "volume"), n)))
}

fn hma(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::hma(&s, p.len("length")?)))
}

fn dema(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::dema(&s, p.len("length")?)))
}

fn tema(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::tema(&s, p.len("length")?)))
}

fn smma(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::rma(&s, p.len("length")?)))
}

fn alma(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = p.len("length")?;
    let (offset, sigma) = (p.num("offset")?, p.num("sigma")?);
    Ok(obj1("value", ta::alma(&s, n, offset, sigma)))
}

fn lsma(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::linreg(&s, p.len("length")?, 0.0)))
}

fn mcginley(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = p.len("length")?;
    let e = ta::ema(&s, n);
    let len = n as f64;
    let mut prev = f64::NAN;
    let value: Vec<f64> = s
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            prev = if jsnum::is_num(prev) {
                prev + (v - prev) / (len * jsnum::pow(v / prev, 4.0))
            } else {
                e[i]
            };
            prev
        })
        .collect();
    Ok(obj1("value", value))
}

fn marker(time: f64, position: &str, shape: &str, color: &str, text: &str) -> JsVal {
    let mut m = Obj::with_capacity(5);
    m.set("time", time)
        .set("position", position)
        .set("shape", shape)
        .set("color", color)
        .set("text", text);
    JsVal::Obj(m)
}

fn macross(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let use_sma = matches!(p.raw("type"), Some(Value::String(t)) if t == "SMA");
    let (nf, ns) = (p.len("fast")?, p.len("slow")?);
    let f = |n: usize| {
        if use_sma {
            ta::sma(&s, n)
        } else {
            ta::ema(&s, n)
        }
    };
    let fast = f(nf);
    let slow = f(ns);
    let up = ta::crossover(&fast, &slow);
    let dn = ta::crossunder(&fast, &slow);
    let mut markers = Vec::new();
    for (i, b) in bars.iter().enumerate() {
        if up[i] {
            markers.push(marker(b.time, "belowBar", "arrowUp", "#26a69a", "Cross up"));
        }
        if dn[i] {
            markers.push(marker(
                b.time,
                "aboveBar",
                "arrowDown",
                "#ef5350",
                "Cross down",
            ));
        }
    }
    let mut o = Obj::with_capacity(3);
    o.set("fast", fast)
        .set("slow", slow)
        .set("markers", JsVal::Arr(markers));
    Ok(JsVal::Obj(o))
}

fn ribbon(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let mut o = Obj::with_capacity(4);
    o.set("m20", ta::ema(&s, 20))
        .set("m50", ta::ema(&s, 50))
        .set("m100", ta::ema(&s, 100))
        .set("m200", ta::ema(&s, 200));
    Ok(JsVal::Obj(o))
}

const GUPPY: [usize; 12] = [3, 5, 8, 10, 12, 15, 30, 35, 40, 45, 50, 60];

fn guppy(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    let c = ta::source(bars, "close");
    let mut o = Obj::with_capacity(GUPPY.len());
    for n in GUPPY {
        o.set(format!("ema{n}"), ta::ema(&c, n));
    }
    Ok(JsVal::Obj(o))
}

fn period_name(v: Option<&Value>) -> &str {
    match v {
        Some(Value::String(s)) => s,
        _ => "week",
    }
}

fn period_or_day(v: Option<&Value>) -> &str {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => "day",
        Some(Value::String(s)) if s.is_empty() => "day",
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => "day",
        other => period_name(other),
    }
}

fn vwap(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let anchor = period_or_day(p.raw("anchor"));
    let mut key: Option<String> = None;
    let mut start = 0usize;
    let mut pv = 0.0f64;
    let mut v = 0.0f64;
    let mut breaks = vec![false; bars.len()];
    let value: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let k = ta::period_key(b.time, anchor);
            if key.as_deref() != Some(k.as_str()) {
                breaks[i] = ta::session_break(key.as_deref(), start, i);
                key = Some(k);
                start = i;
                pv = 0.0;
                v = 0.0;
            }
            let vo = vol(b);
            pv += s[i] * vo;
            v += vo;
            if truthy(v) { pv / v } else { s[i] }
        })
        .collect();
    let mut o = Obj::with_capacity(2);
    o.set("value", value).set("breaks", breaks);
    Ok(JsVal::Obj(o))
}

fn avwap(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = bars.len();
    let anchor: Option<f64> = match p.raw("anchor") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::String(t)) if t.is_empty() => None,
        Some(Value::Number(x)) => match x.as_f64() {
            Some(x) if x.is_finite() => {
                if x == 0.0 {
                    None
                } else {
                    Some(x)
                }
            }
            _ => return fallback("setting anchor isn't a finite number"),
        },
        _ => return fallback("setting anchor is neither a number nor empty"),
    };
    let (band1, band2) = (p.num("band1")?, p.num("band2")?);
    let a: usize = match anchor {
        None => {
            let m = jsnum::max(0.0, n as f64 - 150.0);
            m as usize
        }
        Some(t) if n != 0 && t <= bars[0].time => 0,
        Some(t) => match bars.iter().position(|b| b.time >= t) {
            Some(i) => i,
            None => n,
        },
    };
    let mut value = Vec::with_capacity(n);
    let mut upper1 = Vec::with_capacity(n);
    let mut lower1 = Vec::with_capacity(n);
    let mut upper2 = Vec::with_capacity(n);
    let mut lower2 = Vec::with_capacity(n);
    let (mut pv, mut pv2, mut v) = (0.0f64, 0.0f64, 0.0f64);
    let nan = f64::NAN;
    for i in 0..n {
        if i < a {
            value.push(nan);
            upper1.push(nan);
            lower1.push(nan);
            upper2.push(nan);
            lower2.push(nan);
            continue;
        }
        let vo = vol(&bars[i]);
        pv += s[i] * vo;
        pv2 += s[i] * s[i] * vo;
        v += vo;
        let vw = if truthy(v) { pv / v } else { s[i] };
        let sd = if truthy(v) {
            jsnum::max(0.0, pv2 / v - vw * vw).sqrt()
        } else {
            0.0
        };
        value.push(vw);
        upper1.push(if truthy(band1) { vw + band1 * sd } else { nan });
        lower1.push(if truthy(band1) { vw - band1 * sd } else { nan });
        upper2.push(if truthy(band2) { vw + band2 * sd } else { nan });
        lower2.push(if truthy(band2) { vw - band2 * sd } else { nan });
    }
    let mut o = Obj::with_capacity(5);
    o.set("value", value)
        .set("upper1", upper1)
        .set("lower1", lower1)
        .set("upper2", upper2)
        .set("lower2", lower2);
    Ok(JsVal::Obj(o))
}

fn twap(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = ta::source(bars, "ohlc4");
    let anchor = period_name(p.raw("anchor"));
    let mut key: Option<String> = None;
    let mut start = 0usize;
    let mut total = 0.0f64;
    let mut count = 0.0f64;
    let mut breaks = vec![false; bars.len()];
    let value: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let k = ta::period_key(b.time, anchor);
            if key.as_deref() != Some(k.as_str()) {
                breaks[i] = ta::session_break(key.as_deref(), start, i);
                key = Some(k);
                start = i;
                total = 0.0;
                count = 0.0;
            }
            total += s[i];
            count += 1.0;
            total / count
        })
        .collect();
    let mut o = Obj::with_capacity(2);
    o.set("value", value).set("breaks", breaks);
    Ok(JsVal::Obj(o))
}

fn bb(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = p.len("length")?;
    let mult = p.num("mult")?;
    let basis = ta::sma(&s, n);
    let sd = ta::stdev(&s, n);
    let upper: Vec<f64> = basis
        .iter()
        .enumerate()
        .map(|(i, &v)| v + mult * sd[i])
        .collect();
    let lower: Vec<f64> = basis
        .iter()
        .enumerate()
        .map(|(i, &v)| v - mult * sd[i])
        .collect();
    let mut o = Obj::with_capacity(3);
    o.set("basis", basis)
        .set("upper", upper)
        .set("lower", lower);
    Ok(JsVal::Obj(o))
}

fn bbpb(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = p.len("length")?;
    let mult = p.num("mult")?;
    let basis = ta::sma(&s, n);
    let sd = ta::stdev(&s, n);
    let value: Vec<f64> = s
        .iter()
        .enumerate()
        .map(|(i, &v)| (v - (basis[i] - mult * sd[i])) / (2.0 * mult * sd[i]))
        .collect();
    Ok(obj1("value", value))
}

fn bbw(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = p.len("length")?;
    let mult = p.num("mult")?;
    let basis = ta::sma(&s, n);
    let sd = ta::stdev(&s, n);
    let value: Vec<f64> = basis
        .iter()
        .enumerate()
        .map(|(i, &b)| ((2.0 * mult * sd[i]) / b) * 100.0)
        .collect();
    Ok(obj1("value", value))
}

fn bbtrend(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let c = ta::source(bars, "close");
    let (ns, nl) = (
        p.int_min("short", 0)? as usize,
        p.int_min("long", 0)? as usize,
    );
    let mult = p.num("mult")?;
    let bands = |n: usize| {
        let mid = ta::sma(&c, n);
        let sd = ta::stdev(&c, n);
        let upper: Vec<f64> = mid
            .iter()
            .enumerate()
            .map(|(i, &v)| v + mult * sd[i])
            .collect();
        let lower: Vec<f64> = mid
            .iter()
            .enumerate()
            .map(|(i, &v)| v - mult * sd[i])
            .collect();
        (mid, upper, lower)
    };
    let (s_mid, s_upper, s_lower) = bands(ns);
    let (_l_mid, l_upper, l_lower) = bands(nl);
    let value: Vec<f64> = s_mid
        .iter()
        .enumerate()
        .map(|(i, &m)| {
            (((s_lower[i] - l_lower[i]).abs() - (s_upper[i] - l_upper[i]).abs()) / m) * 100.0
        })
        .collect();
    let colors: Vec<JsVal> = value
        .iter()
        .map(|&v| JsVal::Str(if v >= 0.0 { "#26a69a" } else { "#ef5350" }.into()))
        .collect();
    let mut o = Obj::with_capacity(2);
    o.set("value", value).set("colors", JsVal::Arr(colors));
    Ok(JsVal::Obj(o))
}

fn kc(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = p.len("length")?;
    // "atrLength" is an int without a minimum: 0 gives an all-NaN ATR, as in JS.
    let an = p.int_min("atrLength", 0)? as usize;
    let mult = p.num("mult")?;
    let basis = ta::ema(&s, n);
    let a = ta::atr(bars, an);
    let upper: Vec<f64> = basis
        .iter()
        .enumerate()
        .map(|(i, &v)| v + mult * a[i])
        .collect();
    let lower: Vec<f64> = basis
        .iter()
        .enumerate()
        .map(|(i, &v)| v - mult * a[i])
        .collect();
    let mut o = Obj::with_capacity(3);
    o.set("basis", basis)
        .set("upper", upper)
        .set("lower", lower);
    Ok(JsVal::Obj(o))
}

fn donchian(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let upper = ta::highest(&ta::source(bars, "high"), n);
    let lower = ta::lowest(&ta::source(bars, "low"), n);
    let basis: Vec<f64> = upper
        .iter()
        .enumerate()
        .map(|(i, &v)| (v + lower[i]) / 2.0)
        .collect();
    let mut o = Obj::with_capacity(3);
    o.set("upper", upper)
        .set("lower", lower)
        .set("basis", basis);
    Ok(JsVal::Obj(o))
}

fn envelope(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    let n = p.len("length")?;
    let k = p.num("percent")? / 100.0;
    let basis = ta::sma(&s, n);
    let upper: Vec<f64> = basis.iter().map(|&v| v * (1.0 + k)).collect();
    let lower: Vec<f64> = basis.iter().map(|&v| v * (1.0 - k)).collect();
    let mut o = Obj::with_capacity(3);
    o.set("basis", basis)
        .set("upper", upper)
        .set("lower", lower);
    Ok(JsVal::Obj(o))
}

fn atr(bars: &[Candle], p: &Params) -> Result<JsVal> {
    Ok(obj1("value", ta::atr(bars, p.len("length")?)))
}

fn stdev(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let s = src(bars, p)?;
    Ok(obj1("value", ta::stdev(&s, p.len("length")?)))
}

fn hv(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let annual = p.num("annual")?;
    let lr: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if i != 0 {
                jsnum::log(b.close / bars[i - 1].close)
            } else {
                f64::NAN
            }
        })
        .collect();
    let k = annual.sqrt();
    let value: Vec<f64> = ta::stdev(&lr, n)
        .into_iter()
        .map(|v| 100.0 * v * k)
        .collect();
    Ok(obj1("value", value))
}

fn rvi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    // "smoothing" is an int without a minimum: 0 gives an all-NaN EMA, as in JS.
    let sm = p.int_min("smoothing", 0)? as usize;
    let c = ta::source(bars, "close");
    let ch = ta::change(&c, 1);
    let sd = ta::stdev(&c, n);
    let ups: Vec<f64> = ch
        .iter()
        .enumerate()
        .map(|(i, &v)| if v <= 0.0 { 0.0 } else { sd[i] })
        .collect();
    let up = ta::ema(&ups, sm);
    let dns: Vec<f64> = ch
        .iter()
        .enumerate()
        .map(|(i, &v)| if v > 0.0 { 0.0 } else { sd[i] })
        .collect();
    let down = ta::ema(&dns, sm);
    let value: Vec<f64> = up
        .iter()
        .enumerate()
        .map(|(i, &u)| (100.0 * u) / (u + at(&down, i as i64)))
        .collect();
    Ok(obj1("value", value))
}
