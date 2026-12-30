use crate::json::Value;
use crate::maths::jsnum;
use crate::maths::registry::Calc;
use crate::maths::ta::{self, at};
use crate::maths::{Candle, JsVal, Obj, Params, Result};

pub const CALCS: &[(&str, Calc)] = &[
    ("rsi", rsi as Calc),
    ("rsibars", rsibars as Calc),
    ("crsi", crsi as Calc),
    ("stoch", stoch as Calc),
    ("stochrsi", stochrsi as Calc),
    ("macd", macd as Calc),
    ("cci", cci as Calc),
    ("willr", willr as Calc),
    ("fisher", fisher as Calc),
    ("roc", roc as Calc),
    ("mom", mom as Calc),
    ("mfi", mfi as Calc),
    ("cmo", cmo as Calc),
    ("rci", rci as Calc),
    ("trix", trix as Calc),
    ("ao", ao as Calc),
    ("uo", uo as Calc),
    ("tsi", tsi as Calc),
    ("smiergodic", smiergodic as Calc),
    ("ppo", ppo as Calc),
    ("coppock", coppock as Calc),
    ("kst", kst as Calc),
    ("dpo", dpo as Calc),
];

const N: f64 = f64::NAN;

fn vol_or0(b: &Candle) -> f64 {
    if b.volume == 0.0 || b.volume.is_nan() {
        0.0
    } else {
        b.volume
    }
}

fn obj(entries: Vec<(&str, JsVal)>) -> JsVal {
    let mut o = Obj::with_capacity(entries.len());
    for (k, v) in entries {
        o.set(k, v);
    }
    JsVal::Obj(o)
}

fn strs(v: Vec<&'static str>) -> JsVal {
    JsVal::Arr(v.into_iter().map(JsVal::from).collect())
}

pub fn macd_from(s: &[f64], fast: usize, slow: usize, signal: usize) -> Obj {
    let f = ta::ema(s, fast);
    let sl = ta::ema(s, slow);
    let macd: Vec<f64> = f.iter().enumerate().map(|(i, &v)| v - sl[i]).collect();
    let sig = ta::ema(&macd, signal);
    let histv: Vec<f64> = macd.iter().enumerate().map(|(i, &v)| v - sig[i]).collect();
    let colors: Vec<&'static str> = histv
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let prev = if i != 0 { histv[i - 1] } else { 0.0 };
            if v >= 0.0 {
                return if v >= prev { "#26a69a" } else { "#b2dfdb" };
            }
            if v <= prev { "#ef5350" } else { "#ffcdd2" }
        })
        .collect();
    let mut o = Obj::with_capacity(4);
    o.set("macd", macd);
    o.set("signal", sig);
    o.set("hist", histv);
    o.set("colors", strs(colors));
    o
}

fn rsi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let value = ta::rsi_of(&ta::source(bars, p.source()?), length);
    let ma_len = p.int_min("maLength", 0)?;
    let ma = if ma_len > 0.0 {
        ta::sma(&value, ma_len as usize)
    } else {
        vec![N; value.len()]
    };
    Ok(obj(vec![("value", value.into()), ("ma", ma.into())]))
}

fn rsibars(bars: &[Candle], p: &Params) -> Result<JsVal> {
    const ZONES: [&str; 6] = [
        "#1565c0", "#26c6da", "#ef9a9a", "#a5d6a7", "#ff9800", "#d500f9",
    ];
    let length = p.len("length")?;
    let source = p.source()?;
    let cuts = [
        p.num("z1")?,
        p.num("z2")?,
        p.num("z3")?,
        p.num("z4")?,
        p.num("z5")?,
    ];
    let r = ta::rsi_of(&ta::source(bars, source), length);
    let colors: Vec<JsVal> = r
        .iter()
        .map(|&v| {
            if v.is_finite() {
                let k = cuts.iter().filter(|&&c| v >= c).count();
                JsVal::from(ZONES[k])
            } else {
                JsVal::Null
            }
        })
        .collect();
    Ok(obj(vec![("barColors", JsVal::Arr(colors))]))
}

fn crsi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let rsi_len = p.len("rsiLength")?;
    let streak_len = p.len("streakLength")?;
    let rank_len = p.len("rankLength")?;
    let c = ta::source(bars, "close");
    let price = ta::rsi_of(&c, rsi_len);
    let streak = ta::rsi_of(&ta::updown_streak(&c), streak_len);
    let roc1: Vec<f64> = c
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            if i != 0 {
                (100.0 * (v - c[i - 1])) / c[i - 1]
            } else {
                N
            }
        })
        .collect();
    let rank = ta::percent_rank(&roc1, rank_len);
    let value: Vec<f64> = price
        .iter()
        .enumerate()
        .map(|(i, &v)| (v + streak[i] + rank[i]) / 3.0)
        .collect();
    Ok(obj(vec![("value", value.into())]))
}

fn stoch(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let kn = p.len("k")?;
    let smooth_k = p.len("smoothK")?;
    let dn = p.len("d")?;
    let k = ta::sma(
        &ta::stoch_of(
            &ta::source(bars, "close"),
            &ta::source(bars, "high"),
            &ta::source(bars, "low"),
            kn,
        ),
        smooth_k,
    );
    let d = ta::sma(&k, dn);
    Ok(obj(vec![("k", k.into()), ("d", d.into())]))
}

fn stochrsi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let smooth_k = p.len("smoothK")?;
    let smooth_d = p.len("smoothD")?;
    let rsi_len = p.len("rsiLength")?;
    let stoch_len = p.len("stochLength")?;
    let r = ta::rsi_of(&ta::source(bars, p.source()?), rsi_len);
    let k = ta::sma(&ta::stoch_of(&r, &r, &r, stoch_len), smooth_k);
    let d = ta::sma(&k, smooth_d);
    Ok(obj(vec![("k", k.into()), ("d", d.into())]))
}

fn macd(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let fast = p.len("fast")?;
    let slow = p.len("slow")?;
    let signal = p.len("signal")?;
    let s = ta::source(bars, p.source()?);
    Ok(JsVal::Obj(macd_from(&s, fast, slow, signal)))
}

fn cci(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let s = ta::source(bars, p.source()?);
    let m = ta::sma(&s, length);
    let d = ta::dev(&s, length);
    let value: Vec<f64> = s
        .iter()
        .enumerate()
        .map(|(i, &v)| (v - m[i]) / (0.015 * d[i]))
        .collect();
    Ok(obj(vec![("value", value.into())]))
}

fn willr(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let hh = ta::highest(&ta::source(bars, "high"), length);
    let ll = ta::lowest(&ta::source(bars, "low"), length);
    let value: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| (100.0 * (b.close - hh[i])) / (hh[i] - ll[i]))
        .collect();
    Ok(obj(vec![("value", value.into())]))
}

fn fisher(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let h2 = ta::source(bars, "hl2");
    let hi = ta::highest(&h2, length);
    let lo = ta::lowest(&h2, length);
    let mut fisher = vec![N; bars.len()];
    let mut value = 0.0f64;
    let mut fish = 0.0f64;
    for i in (length - 1)..bars.len() {
        let ratio = if hi[i] == lo[i] {
            0.0
        } else {
            (h2[i] - lo[i]) / (hi[i] - lo[i])
        };
        let v = 0.66 * (ratio - 0.5) + 0.67 * value;
        value = if v > 0.99 {
            0.999
        } else if v < -0.99 {
            -0.999
        } else {
            v
        };
        fish = 0.5 * jsnum::log((1.0 + value) / (1.0 - value)) + 0.5 * fish;
        fisher[i] = fish;
    }
    let trigger: Vec<f64> = (0..fisher.len())
        .map(|i| if i != 0 { fisher[i - 1] } else { N })
        .collect();
    Ok(obj(vec![
        ("fisher", fisher.into()),
        ("trigger", trigger.into()),
    ]))
}

fn roc_of(c: &[f64], n: usize) -> Vec<f64> {
    c.iter()
        .enumerate()
        .map(|(i, &v)| {
            if i >= n {
                (100.0 * (v - c[i - n])) / c[i - n]
            } else {
                N
            }
        })
        .collect()
}

fn roc(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let s = ta::source(bars, p.source()?);
    Ok(obj(vec![("value", roc_of(&s, length).into())]))
}

fn mom(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    Ok(obj(vec![(
        "value",
        ta::change(&ta::source(bars, p.source()?), length).into(),
    )]))
}

fn mfi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let tp = ta::source(bars, "hlc3");
    let ch = ta::change(&tp, 1);
    let ups: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if jsnum::is_num(ch[i]) {
                if ch[i] <= 0.0 {
                    0.0
                } else {
                    vol_or0(b) * tp[i]
                }
            } else {
                N
            }
        })
        .collect();
    let up = ta::sum(&ups, length);
    let dns: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if jsnum::is_num(ch[i]) {
                if ch[i] >= 0.0 {
                    0.0
                } else {
                    vol_or0(b) * tp[i]
                }
            } else {
                N
            }
        })
        .collect();
    let dn = ta::sum(&dns, length);
    let value: Vec<f64> = up
        .iter()
        .enumerate()
        .map(|(i, &u)| {
            if dn[i] == 0.0 {
                100.0
            } else {
                100.0 - 100.0 / (1.0 + u / dn[i])
            }
        })
        .collect();
    Ok(obj(vec![("value", value.into())]))
}

fn cmo(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let ch = ta::change(&ta::source(bars, p.source()?), 1);
    let su = ta::sum(
        &ch.iter()
            .map(|&v| {
                if jsnum::is_num(v) {
                    jsnum::max(v, 0.0)
                } else {
                    N
                }
            })
            .collect::<Vec<_>>(),
        length,
    );
    let sd = ta::sum(
        &ch.iter()
            .map(|&v| {
                if jsnum::is_num(v) {
                    jsnum::max(-v, 0.0)
                } else {
                    N
                }
            })
            .collect::<Vec<_>>(),
        length,
    );
    let value: Vec<f64> = su
        .iter()
        .enumerate()
        .map(|(i, &u)| (100.0 * (u - sd[i])) / (u + sd[i]))
        .collect();
    Ok(obj(vec![("value", value.into())]))
}

fn rci(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let c = ta::source(bars, "close");
    let time: Vec<f64> = (0..length).map(|k| (k + 1) as f64).collect();
    let value: Vec<f64> = (0..c.len())
        .map(|i| {
            if i + 1 < length {
                return N;
            }
            let w = &c[i + 1 - length..i + 1];
            if w.iter().all(|&v| jsnum::is_num(v)) {
                100.0 * ta::pearson(&time, &ta::avg_ranks(w))
            } else {
                N
            }
        })
        .collect();
    Ok(obj(vec![("value", value.into())]))
}

fn trix(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let l: Vec<f64> = bars.iter().map(|b| jsnum::log(b.close)).collect();
    let e = ta::ema(&ta::ema(&ta::ema(&l, length), length), length);
    let value: Vec<f64> = ta::change(&e, 1).into_iter().map(|v| 10000.0 * v).collect();
    Ok(obj(vec![("value", value.into())]))
}

fn ao(bars: &[Candle], _p: &Params) -> Result<JsVal> {
    let hl2 = ta::source(bars, "hl2");
    let slow = ta::sma(&hl2, 34);
    let v: Vec<f64> = ta::sma(&hl2, 5)
        .iter()
        .enumerate()
        .map(|(i, &x)| x - slow[i])
        .collect();
    let colors: Vec<&'static str> = v
        .iter()
        .enumerate()
        .map(|(i, &x)| {
            if i != 0 && x >= v[i - 1] {
                "#26a69a"
            } else {
                "#ef5350"
            }
        })
        .collect();
    Ok(obj(vec![("value", v.into()), ("colors", strs(colors))]))
}

fn uo(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let fast = p.len("fast")?;
    let middle = p.len("middle")?;
    let slow = p.len("slow")?;
    let bp: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if i != 0 {
                b.close - jsnum::min(b.low, bars[i - 1].close)
            } else {
                N
            }
        })
        .collect();
    let trr: Vec<f64> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if i != 0 {
                jsnum::max(b.high, bars[i - 1].close) - jsnum::min(b.low, bars[i - 1].close)
            } else {
                N
            }
        })
        .collect();
    let avg = |n: usize| -> Vec<f64> {
        let t = ta::sum(&trr, n);
        ta::sum(&bp, n)
            .iter()
            .enumerate()
            .map(|(i, &v)| v / t[i])
            .collect()
    };
    let a = avg(fast);
    let b = avg(middle);
    let c = avg(slow);
    let value: Vec<f64> = a
        .iter()
        .enumerate()
        .map(|(i, &v)| (100.0 * (4.0 * v + 2.0 * b[i] + c[i])) / 7.0)
        .collect();
    Ok(obj(vec![("value", value.into())]))
}

fn tsi(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let long = p.len("long")?;
    let short = p.len("short")?;
    let signal = p.len("signal")?;
    let pc = ta::change(&ta::source(bars, "close"), 1);
    let num = ta::ema(&ta::ema(&pc, long), short);
    let abs: Vec<f64> = pc.iter().map(|v| v.abs()).collect();
    let den = ta::ema(&ta::ema(&abs, long), short);
    let value: Vec<f64> = num
        .iter()
        .enumerate()
        .map(|(i, &v)| (100.0 * v) / den[i])
        .collect();
    let sig = ta::ema(&value, signal);
    Ok(obj(vec![("value", value.into()), ("signal", sig.into())]))
}

fn smiergodic(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let long = p.len("long")?;
    let short = p.len("short")?;
    let signal = p.len("signal")?;
    let pc = ta::change(&ta::source(bars, "close"), 1);
    let num = ta::ema(&ta::ema(&pc, short), long);
    let abs: Vec<f64> = pc.iter().map(|v| v.abs()).collect();
    let den = ta::ema(&ta::ema(&abs, short), long);
    let smi: Vec<f64> = num.iter().enumerate().map(|(i, &v)| v / den[i]).collect();
    let sig = ta::ema(&smi, signal);
    let osc: Vec<f64> = smi.iter().enumerate().map(|(i, &v)| v - sig[i]).collect();
    Ok(obj(vec![
        ("smi", smi.into()),
        ("signal", sig.into()),
        ("osc", osc.into()),
    ]))
}

fn ppo(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let fast = p.len("fast")?;
    let slow = p.len("slow")?;
    let signal = p.len("signal")?;
    let s = ta::source(bars, p.source()?);
    let f = ta::ema(&s, fast);
    let sl = ta::ema(&s, slow);
    let value: Vec<f64> = f
        .iter()
        .enumerate()
        .map(|(i, &v)| ((v - sl[i]) / sl[i]) * 100.0)
        .collect();
    let sig = ta::ema(&value, signal);
    Ok(obj(vec![("value", value.into()), ("signal", sig.into())]))
}

fn coppock(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let wma_len = p.len("wma")?;
    let long = p.len("long")?;
    let short = p.len("short")?;
    let c = ta::source(bars, "close");
    let l = roc_of(&c, long);
    let s = roc_of(&c, short);
    let sum: Vec<f64> = l.iter().enumerate().map(|(i, &v)| v + s[i]).collect();
    Ok(obj(vec![("value", ta::wma(&sum, wma_len).into())]))
}

fn kst(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let (r1, r2, r3, r4) = (
        p.len("roc1")?,
        p.len("roc2")?,
        p.len("roc3")?,
        p.len("roc4")?,
    );
    let (s1, s2, s3, s4) = (
        p.len("sma1")?,
        p.len("sma2")?,
        p.len("sma3")?,
        p.len("sma4")?,
    );
    let signal = p.len("signal")?;
    let c = ta::source(bars, "close");
    let sma_roc = |r: usize, s: usize| ta::sma(&roc_of(&c, r), s);
    let a = sma_roc(r1, s1);
    let b = sma_roc(r2, s2);
    let d = sma_roc(r3, s3);
    let e = sma_roc(r4, s4);
    let kst: Vec<f64> = a
        .iter()
        .enumerate()
        .map(|(i, &v)| v + 2.0 * b[i] + 3.0 * d[i] + 4.0 * e[i])
        .collect();
    let sig = ta::sma(&kst, signal);
    Ok(obj(vec![("kst", kst.into()), ("signal", sig.into())]))
}

fn dpo(bars: &[Candle], p: &Params) -> Result<JsVal> {
    let length = p.len("length")?;
    let c = ta::source(bars, "close");
    let back = (length as f64 / 2.0).floor() + 1.0;
    let back_i = back as i64;
    let ma = ta::sma(&c, length);
    let on = matches!(p.raw("centered"), Some(Value::String(s)) if s == "On");
    if on {
        let d: Vec<f64> = ma
            .iter()
            .enumerate()
            .map(|(i, &m)| at(&c, i as i64 - back_i) - m)
            .collect();
        return Ok(obj(vec![("value", ta::shift_forward(&d, -back_i).into())]));
    }
    let value: Vec<f64> = c
        .iter()
        .enumerate()
        .map(|(i, &v)| v - at(&ma, i as i64 - back_i))
        .collect();
    Ok(obj(vec![("value", value.into())]))
}
