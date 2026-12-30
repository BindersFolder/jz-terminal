use crate::json::Value;
use crate::maths::jsnum;
use crate::maths::registry::Calc;
use crate::maths::ta;
use crate::maths::{Candle, JsVal, Obj, Params, Result, fallback, vol};

pub const CALCS: &[(&str, Calc)] = &[
    ("volume", volume as Calc),
    ("obv", obv as Calc),
    ("cmf", cmf as Calc),
    ("ad", ad as Calc),
    ("chaikinosc", chaikinosc as Calc),
    ("pvt", pvt as Calc),
    ("eom", eom as Calc),
    ("efi", efi as Calc),
    ("kvo", kvo as Calc),
    ("volosc", volosc as Calc),
    ("netvol", netvol as Calc),
    ("markov", markov as Calc),
    ("vpvr", vpvr as Calc),
    ("svp", svp as Calc),
    ("frvp", frvp as Calc),
    ("patterns", patterns as Calc),
    ("fractals", fractals as Calc),
];

#[inline]
fn truthy(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}

fn strs(v: Vec<&'static str>) -> JsVal {
    JsVal::Arr(v.into_iter().map(JsVal::from).collect())
}

#[inline]
fn vol_truthy(b: &Candle) -> bool {
    truthy(b.volume)
}

fn obj(entries: Vec<(&str, JsVal)>) -> JsVal {
    let mut o = Obj::with_capacity(entries.len());
    for (k, v) in entries {
        o.set(k, v);
    }
    JsVal::Obj(o)
}

fn volume(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let ma_len = p.int_min("maLength", -(crate::maths::params::INT_MAX as i64))?;
    let v = ta::source(bars, "volume");
    let colors = bars
        .iter()
        .map(|b| {
            if b.close >= b.open {
                "rgba(38,166,154,0.6)"
            } else {
                "rgba(239,83,80,0.6)"
            }
        })
        .collect();
    let ma = if ma_len > 0.0 {
        ta::sma(&v, ma_len as usize)
    } else {
        v.iter().map(|_| f64::NAN).collect()
    };
    Ok(obj(vec![
        ("value", JsVal::Nums(v)),
        ("colors", strs(colors)),
        ("ma", JsVal::Nums(ma)),
    ]))
}

fn obv(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    let x: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if i != 0 {
                jsnum::sign(b.close - bars[i - 1].close) * vol(b)
            } else {
                0.0
            }
        })
        .collect();
    Ok(obj(vec![("value", JsVal::Nums(ta::cum(&x)))]))
}

fn ad_values(bars: &[Candle]) -> Vec<f64> {
    bars.iter()
        .map(|b| {
            if b.high == b.low {
                0.0
            } else {
                ((2.0 * b.close - b.low - b.high) / (b.high - b.low)) * vol(b)
            }
        })
        .collect()
}

fn cmf(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let ad = ad_values(bars);
    let sv = ta::sum(&ta::source(bars, "volume"), n);
    let value = ta::sum(&ad, n)
        .iter()
        .enumerate()
        .map(|(i, &v)| if truthy(sv[i]) { v / sv[i] } else { 0.0 })
        .collect();
    Ok(obj(vec![("value", JsVal::Nums(value))]))
}

fn ad_series(bars: &[Candle]) -> Vec<f64> {
    ta::cum(&ad_values(bars))
}

fn ad(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    Ok(obj(vec![("value", JsVal::Nums(ad_series(bars)))]))
}

fn chaikinosc(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let fast_n = p.len("fast")?;
    let slow_n = p.len("slow")?;
    let ad = ad_series(bars);
    let fast = ta::ema(&ad, fast_n);
    let slow = ta::ema(&ad, slow_n);
    let value = fast.iter().enumerate().map(|(i, &v)| v - slow[i]).collect();
    Ok(obj(vec![("value", JsVal::Nums(value))]))
}

fn pvt(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    let x: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if i != 0 {
                ((b.close - bars[i - 1].close) / bars[i - 1].close) * vol(b)
            } else {
                0.0
            }
        })
        .collect();
    Ok(obj(vec![("value", JsVal::Nums(ta::cum(&x)))]))
}

fn eom(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let divisor = p.num("divisor")?;
    let hl2 = ta::source(bars, "hl2");
    let ch = ta::change(&hl2, 1);
    let x: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if vol_truthy(b) {
                (divisor * ch[i] * (b.high - b.low)) / b.volume
            } else {
                0.0
            }
        })
        .collect();
    Ok(obj(vec![("value", JsVal::Nums(ta::sma(&x, n)))]))
}

fn efi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.len("length")?;
    let ch = ta::change(&ta::source(bars, "close"), 1);
    let v = ta::source(bars, "volume");
    let x: Vec<f64> = ch.iter().enumerate().map(|(i, &c)| c * v[i]).collect();
    Ok(obj(vec![("value", JsVal::Nums(ta::ema(&x, n)))]))
}

fn kvo(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let fast_n = p.len("fast")?;
    let slow_n = p.len("slow")?;
    let signal_n = p.len("signal")?;
    let ch = ta::change(&ta::source(bars, "hlc3"), 1);
    let v = ta::source(bars, "volume");
    let sv: Vec<f64> = ch
        .iter()
        .enumerate()
        .map(|(i, &c)| if c >= 0.0 { v[i] } else { -v[i] })
        .collect();
    let f = ta::ema(&sv, fast_n);
    let s = ta::ema(&sv, slow_n);
    let k: Vec<f64> = f.iter().enumerate().map(|(i, &x)| x - s[i]).collect();
    let signal = ta::ema(&k, signal_n);
    Ok(obj(vec![
        ("kvo", JsVal::Nums(k)),
        ("signal", JsVal::Nums(signal)),
    ]))
}

fn volosc(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let short_n = p.len("short")?;
    let long_n = p.len("long")?;
    let v = ta::source(bars, "volume");
    let s = ta::ema(&v, short_n);
    let l = ta::ema(&v, long_n);
    let value = s
        .iter()
        .enumerate()
        .map(|(i, &x)| (100.0 * (x - l[i])) / l[i])
        .collect();
    Ok(obj(vec![("value", JsVal::Nums(value))]))
}

fn netvol(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    let ch = ta::change(&ta::source(bars, "close"), 1);
    let v = ta::source(bars, "volume");
    let value: Vec<f64> = ch
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            if c > 0.0 {
                v[i]
            } else if c < 0.0 {
                -v[i]
            } else {
                0.0
            }
        })
        .collect();
    let colors = value
        .iter()
        .map(|&x| {
            if x >= 0.0 {
                "rgba(38,166,154,0.6)"
            } else {
                "rgba(239,83,80,0.6)"
            }
        })
        .collect();
    Ok(obj(vec![
        ("value", JsVal::Nums(value)),
        ("colors", strs(colors)),
    ]))
}

fn markov(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let lookback = p.int_min("lookback", 0)?;
    let threshold = p.num("threshold")?;
    let min_history = p.num("minHistory")?;
    let n = bars.len();
    let th = threshold / 100.0;
    let mut state = vec![f64::NAN; n];
    let mut signal = vec![f64::NAN; n];
    let mut pbull = vec![f64::NAN; n];
    let mut pbear = vec![f64::NAN; n];
    let mut colors: Vec<&'static str> = vec!["#9598a1"; n];
    let mut counts = [[0.0f64; 3]; 3];
    let mut seen = 0.0f64;
    let lb = lookback as usize;
    let mut i = lb;
    while i < n {
        let r = bars[i].close / bars[i - lb].close - 1.0;
        state[i] = if r >= th {
            1.0
        } else if r <= -th {
            -1.0
        } else {
            0.0
        };
        let prev = if i >= 1 { state[i - 1] } else { f64::NAN };
        if prev.is_finite() {
            counts[(prev + 1.0) as usize][(state[i] + 1.0) as usize] += 1.0;
            seen += 1.0;
        }
        let row = counts[(state[i] + 1.0) as usize];
        let total = row[0] + row[1] + row[2];
        colors[i] = if state[i] == 1.0 {
            "#26a69a"
        } else if state[i] == -1.0 {
            "#ef5350"
        } else {
            "#9598a1"
        };
        if seen >= min_history && total > 0.0 {
            pbull[i] = row[2] / total;
            pbear[i] = row[0] / total;
            signal[i] = pbull[i] - pbear[i];
        }
        i += 1;
    }
    Ok(obj(vec![
        ("signal", JsVal::Nums(signal)),
        ("pbull", JsVal::Nums(pbull)),
        ("pbear", JsVal::Nums(pbear)),
        ("state", JsVal::Nums(state)),
        ("colors", strs(colors)),
    ]))
}

fn echo(p: &Params, key: &str) -> Result<JsVal> {
    match p.raw(key) {
        None => Ok(JsVal::Undef),
        Some(Value::Null) => Ok(JsVal::Null),
        Some(Value::Bool(b)) => Ok(JsVal::Bool(*b)),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(x) => Ok(JsVal::Num(x)),
            None => fallback(format!("setting {key} isn't a plain number")),
        },
        Some(Value::String(s)) => Ok(JsVal::Str(s.clone())),
        Some(_) => fallback(format!("setting {key} is an object or an array")),
    }
}

fn profile(p: &Params, out_key: &str, keys: &[&str]) -> Result<JsVal> {
    let mut inner = Obj::with_capacity(keys.len());
    for k in keys {
        inner.set(*k, echo(p, k)?);
    }
    Ok(obj(vec![(out_key, JsVal::Obj(inner))]))
}

fn vpvr(_bars: &[Candle], p: &Params) -> Result<JsVal> {
    profile(p, "volumeProfile", &["rows", "width", "valueArea"])
}

fn svp(_bars: &[Candle], p: &Params) -> Result<JsVal> {
    profile(
        p,
        "sessionProfile",
        &["period", "rows", "width", "valueArea"],
    )
}

fn frvp(_bars: &[Candle], p: &Params) -> Result<JsVal> {
    profile(
        p,
        "rangeProfile",
        &["from", "to", "rows", "width", "valueArea"],
    )
}

pub fn candle_patterns(bars: &[Candle]) -> Vec<JsVal> {
    let mut markers = Vec::new();
    for i in 2..bars.len() {
        let b = &bars[i];
        let p = &bars[i - 1];
        let pp = &bars[i - 2];
        let body = (b.close - b.open).abs();
        let range = {
            let r = b.high - b.low;
            if truthy(r) { r } else { 1e-12 }
        };
        let upper = b.high - jsnum::max(b.open, b.close);
        let lower = jsnum::min(b.open, b.close) - b.low;
        let p_body = (p.close - p.open).abs();
        let bull = b.close > b.open;
        let p_bull = p.close > p.open;
        let p_range = {
            let r = p.high - p.low;
            if truthy(r) { r } else { 1.0 }
        };
        let mut name: Option<&'static str> = None;
        let mut up = true;
        if !p_bull && bull && b.open <= p.close && b.close >= p.open && body > p_body {
            name = Some("Engulfing");
        } else if p_bull && !bull && b.open >= p.close && b.close <= p.open && body > p_body {
            name = Some("Engulfing");
            up = false;
        } else if lower >= 2.0 * body && upper <= body * 0.5 && body / range < 0.35 {
            name = Some("Hammer");
        } else if upper >= 2.0 * body && lower <= body * 0.5 && body / range < 0.35 {
            name = Some("Star");
            up = false;
        } else if pp.close < pp.open
            && (p.close - p.open).abs() / p_range < 0.3
            && bull
            && b.close > (pp.open + pp.close) / 2.0
        {
            name = Some("Star");
        } else if pp.close > pp.open
            && (p.close - p.open).abs() / p_range < 0.3
            && !bull
            && b.close < (pp.open + pp.close) / 2.0
        {
            name = Some("Star");
            up = false;
        }
        if let Some(name) = name {
            let mut m = Obj::with_capacity(5);
            m.set("time", b.time);
            m.set("position", if !up { "aboveBar" } else { "belowBar" });
            m.set("shape", if up { "arrowUp" } else { "arrowDown" });
            m.set("color", if up { "#26a69a" } else { "#ef5350" });
            m.set("text", name);
            markers.push(JsVal::Obj(m));
        }
    }
    markers
}

fn patterns(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    Ok(obj(vec![("markers", JsVal::Arr(candle_patterns(bars)))]))
}

pub fn fractal_markers(bars: &[Candle], n: i64) -> Vec<JsVal> {
    let len = bars.len() as i64;
    let high = |i: i64| {
        if i >= 0 && i < len {
            bars[i as usize].high
        } else {
            f64::NAN
        }
    };
    let low = |i: i64| {
        if i >= 0 && i < len {
            -bars[i as usize].low
        } else {
            f64::NAN
        }
    };
    let is_fractal = |c: i64, val: &dyn Fn(i64) -> f64| -> bool {
        let x = val(c);
        for j in 1..=n {
            if !(val(c + j) < x) {
                return false;
            }
        }
        for k in 0..=4i64 {
            let mut ok = true;
            for j in 1..=k {
                if !(val(c - j) <= x) {
                    ok = false;
                }
            }
            let mut j = 1;
            while j <= n && ok {
                if !(val(c - k - j) < x) {
                    ok = false;
                }
                j += 1;
            }
            if ok {
                return true;
            }
        }
        false
    };
    let mut markers = Vec::new();
    let mut c = n;
    while c + n < len {
        if is_fractal(c, &high) {
            let mut m = Obj::with_capacity(4);
            m.set("time", bars[c as usize].time);
            m.set("position", "aboveBar");
            m.set("shape", "arrowDown");
            m.set("color", "#ef5350");
            markers.push(JsVal::Obj(m));
        }
        if is_fractal(c, &low) {
            let mut m = Obj::with_capacity(4);
            m.set("time", bars[c as usize].time);
            m.set("position", "belowBar");
            m.set("shape", "arrowUp");
            m.set("color", "#26a69a");
            markers.push(JsVal::Obj(m));
        }
        c += 1;
    }
    markers
}

fn fractals(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let n = p.int_min("periods", 0)? as i64;
    Ok(obj(vec![("markers", JsVal::Arr(fractal_markers(bars, n)))]))
}
