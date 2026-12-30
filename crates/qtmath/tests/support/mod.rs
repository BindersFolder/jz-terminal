#![allow(dead_code)]

use qtmath::json::{self, Value};
use qtmath::maths::engine::Maths;
use qtmath::maths::{JsVal, MathsError, NoCustoms, Obj, backtest, quant};
use qtmath::series::Candle;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

pub fn vectors() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vectors/maths")
}

pub fn bar_set_names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(vectors().join("bars"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".json"))
                .map(String::from)
        })
        .collect();
    names.sort();
    names.insert(0, "btc-1d".into());
    names
}

pub fn bar_set_json(name: &str) -> String {
    let path = if name == "btc-1d" {
        vectors().join("bars-btc-1d.json")
    } else {
        vectors().join("bars").join(format!("{name}.json"))
    };
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn bar_set(name: &str) -> Vec<Candle> {
    candles_from_json(&bar_set_json(name)).unwrap_or_else(|e| panic!("bar set {name}: {e}"))
}

pub fn has_null_price(bars: &[Candle]) -> bool {
    bars.iter().any(|b| {
        b.time.is_nan() || b.open.is_nan() || b.high.is_nan() || b.low.is_nan() || b.close.is_nan()
    })
}

pub fn sha(text: &str) -> String {
    let d = Sha256::digest(text.as_bytes());
    d.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

pub fn read_json(path: &PathBuf) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    json::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub fn uses_custom(v: &Value) -> bool {
    qtmath::jsjson::stringify(v).contains("custom:")
}

pub fn case_key(id: &str, params: &Value, set: &str) -> String {
    format!("{id}|{}|{set}", qtmath::jsjson::stringify(params))
}

pub fn load_expected(group: &str) -> BTreeMap<String, String> {
    let v = read_json(&vectors().join(format!("expected-{group}.json")));
    v.as_object()
        .expect("an object of hashes")
        .iter()
        .map(|(k, h)| (k.clone(), h.as_str().expect("a hash").to_string()))
        .collect()
}

#[derive(Debug, Default)]
pub struct Report {
    pub node_same: usize,
    pub node_differ: Vec<String>,
    pub node_missing: Vec<String>,
    pub refused_as_expected: usize,
    pub unexpected_refusals: BTreeMap<String, String>,
    pub unexpected_answers: Vec<String>,
    pub internal: Vec<String>,
    pub skipped_custom: usize,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut s = format!(
            "{} same as Node, {} DIFFER, {} without a Node hash | {} refused as expected, {} refused unexpectedly, {} answered unexpectedly, {} internal errors | {} skipped (custom JavaScript indicator)",
            self.node_same,
            self.node_differ.len(),
            self.node_missing.len(),
            self.refused_as_expected,
            self.unexpected_refusals.len(),
            self.unexpected_answers.len(),
            self.internal.len(),
            self.skipped_custom
        );
        for k in self.node_differ.iter().take(25) {
            s.push_str(&format!("\n  DIFFERS vs Node: {k}"));
        }
        for k in self.node_missing.iter().take(25) {
            s.push_str(&format!("\n  no Node hash: {k}"));
        }
        for (k, v) in self.unexpected_refusals.iter().take(25) {
            s.push_str(&format!("\n  refused: {k}: {v}"));
        }
        for k in self.unexpected_answers.iter().take(25) {
            s.push_str(&format!("\n  answered (expected a refusal): {k}"));
        }
        for k in self.internal.iter().take(25) {
            s.push_str(&format!("\n  internal error: {k}"));
        }
        s
    }

    pub fn assert_clean(&self) {
        let ok = self.node_differ.is_empty()
            && self.node_missing.is_empty()
            && self.unexpected_refusals.is_empty()
            && self.unexpected_answers.is_empty()
            && self.internal.is_empty();
        assert!(ok, "{}", self.summary());
        assert!(self.node_same > 0, "no case was compared");
    }

    fn judge(
        &mut self,
        key: String,
        answer: Result<String, MathsError>,
        refusal_expected: bool,
        may_refuse: bool,
        expected: &BTreeMap<String, String>,
    ) {
        let text = match answer {
            Ok(t) => t,
            Err(MathsError::Thrown(m)) => format!("throws:{m}"),
            Err(MathsError::Fallback(why)) => {
                if refusal_expected || may_refuse {
                    self.refused_as_expected += 1;
                } else {
                    self.unexpected_refusals.insert(key, why);
                }
                return;
            }
            Err(MathsError::Internal(why)) => {
                self.internal.push(format!("{key}: {why}"));
                return;
            }
        };
        if refusal_expected {
            self.unexpected_answers.push(key.clone());
        }
        match expected.get(&key) {
            Some(want) if *want == sha(&text) => self.node_same += 1,
            Some(_) => self.node_differ.push(key),
            None => self.node_missing.push(key),
        }
    }
}

pub fn run_indicator_cases(group: &str) -> Report {
    let cases = read_json(&vectors().join(format!("cases-{group}.json")));
    let expected = load_expected(group);
    let maths = Maths::new();
    let sets: Vec<(String, Vec<Candle>)> = bar_set_names()
        .into_iter()
        .map(|s| (s.clone(), bar_set(&s)))
        .collect();
    let mut report = Report::default();
    for (id, list) in cases["cases"].as_object().expect("cases") {
        for params in list.as_array().expect("a list of settings") {
            for (set, bars) in &sets {
                let key = case_key(id, params, set);
                let answer = compute_canon(&maths, id, bars, Some(params));
                report.judge(key, answer, false, has_null_price(bars), &expected);
            }
        }
    }
    if let Some(fb) = cases["fallback"].as_object() {
        let bars = bar_set("short-30");
        for (id, list) in fb {
            for params in list.as_array().expect("a list of settings") {
                let key = case_key(id, params, "short-30");
                match compute_canon(&maths, id, &bars, Some(params)) {
                    Err(MathsError::Fallback(_)) => report.refused_as_expected += 1,
                    other => report
                        .unexpected_answers
                        .push(format!("{key}: {:?}", other.map(|t| t.len()))),
                }
            }
        }
    }
    report
}

#[derive(Debug, Clone)]
pub struct StrategyCase {
    pub name: String,
    pub strategy: Value,
    pub bars: Vec<String>,
    pub sub: Option<String>,
    pub fallback: bool,
}

pub const DEFAULT_STRATEGY_SETS: [&str; 4] = ["btc-1d", "walk-1500", "stocks-800", "short-30"];

pub fn load_strategy_cases(group: &str) -> Vec<StrategyCase> {
    let v = read_json(&vectors().join(format!("strategies-{group}.json")));
    v.as_array()
        .expect("a list of cases")
        .iter()
        .map(|c| StrategyCase {
            name: c["name"].as_str().expect("a name").to_string(),
            strategy: c["strategy"].clone(),
            bars: c["bars"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|s| s.as_str().expect("a set name").to_string())
                        .collect()
                })
                .unwrap_or_default(),
            sub: c["sub"].as_str().map(String::from),
            fallback: c["fallback"].as_bool().unwrap_or(false),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Backtest,
    Quant,
}

pub fn run_strategy_cases(group: &str, kind: Kind) -> Report {
    let cases = load_strategy_cases(group);
    let expected = load_expected(group);
    let mut report = Report::default();
    for case in &cases {
        let sets: Vec<String> = if case.bars.is_empty() {
            DEFAULT_STRATEGY_SETS
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            case.bars.clone()
        };
        if uses_custom(&case.strategy) {
            report.skipped_custom += sets.len();
            continue;
        }
        for set in &sets {
            let bars = bar_set(set);
            let sub = case.sub.as_deref().map(bar_set);
            let key = format!("{}|{set}", case.name);
            let answer = match kind {
                Kind::Backtest => backtest_canon(&bars, &case.strategy, sub.as_deref()),
                Kind::Quant => quant_canon(&bars, &case.strategy, sub.as_deref()),
            };
            let may_refuse = has_null_price(&bars) || sub.as_deref().is_some_and(has_null_price);
            report.judge(key, answer, case.fallback, may_refuse, &expected);
        }
    }
    report
}

pub fn candle(v: &Value) -> Result<Candle, String> {
    let Value::Object(m) = v else {
        return Err("a bar isn't an object".into());
    };
    let f = |k: &str, required: bool| -> Result<f64, String> {
        match m.get(k) {
            None if required => Err(format!("a bar has no {k}")),
            None => Ok(0.0),
            Some(Value::Null) => Ok(f64::NAN),
            Some(Value::Number(n)) => Ok(n.as_f64().unwrap_or(f64::NAN)),
            Some(_) => Err(format!("a bar's {k} isn't a number")),
        }
    };
    Ok(Candle {
        time: f("time", true)?,
        open: f("open", true)?,
        high: f("high", true)?,
        low: f("low", true)?,
        close: f("close", true)?,
        volume: f("volume", false)?,
    })
}

pub fn candles_from_json(text: &str) -> Result<Vec<Candle>, String> {
    let v = json::parse(text).map_err(|e| e.to_string())?;
    let Value::Array(a) = v else {
        return Err("bars must be a list".into());
    };
    a.iter().map(candle).collect()
}

/// An answer as text with every number in its bits, to compare bit by bit with the original's.
pub fn to_canon(v: &JsVal) -> String {
    let mut s = String::with_capacity(1024);
    write_canon(v, &mut s, false);
    s
}

fn write_canon(v: &JsVal, out: &mut String, in_array: bool) {
    match v {
        JsVal::Undef => out.push_str(if in_array { "#NaN" } else { "undefined" }),
        JsVal::Null => out.push_str("null"),
        JsVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsVal::Num(x) => canon_num(out, *x),
        JsVal::Str(s) => out.push_str(&qtmath::jsjson::quote(s)),
        JsVal::Nums(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canon_num(out, *x);
            }
            out.push(']');
        }
        JsVal::Bools(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(if *x { "true" } else { "false" });
            }
            out.push(']');
        }
        JsVal::Arr(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canon(x, out, true);
            }
            out.push(']');
        }
        JsVal::Obj(o) => {
            out.push('{');
            let mut first = true;
            for (k, v) in o.js_order() {
                if matches!(v, JsVal::Undef) {
                    continue;
                }
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str(&qtmath::jsjson::quote(k));
                out.push(':');
                write_canon(v, out, false);
            }
            out.push('}');
        }
        JsVal::Opaque(_) => out.push_str("\"<opaque>\""),
    }
}

fn canon_num(out: &mut String, x: f64) {
    if x.is_nan() {
        out.push_str("#NaN");
    } else {
        let _ = write!(out, "#{:016x}", x.to_bits());
    }
}

pub fn compute_canon(
    maths: &Maths,
    id: &str,
    bars: &[Candle],
    params: Option<&Value>,
) -> Result<String, MathsError> {
    maths.compute_value(id, bars, params).map(|v| to_canon(&v))
}

fn backtest_canon(
    bars: &[Candle],
    strategy: &Value,
    sub_bars: Option<&[Candle]>,
) -> Result<String, MathsError> {
    let bt = backtest::backtest(bars, strategy, sub_bars, &NoCustoms)?;
    let mut o = Obj::with_capacity(3);
    o.set("trades", bt.trades_val());
    o.set("equity", bt.equity_val());
    o.set("stats", JsVal::Obj(bt.stats.clone()));
    Ok(to_canon(&JsVal::Obj(o)))
}

fn quant_canon(
    bars: &[Candle],
    strategy: &Value,
    sub_bars: Option<&[Candle]>,
) -> Result<String, MathsError> {
    quant::quant_checks(bars, strategy, sub_bars, &NoCustoms).map(|v| to_canon(&v))
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct CanonDiff {
    pub numbers: usize,
    pub differing: usize,
    pub max_rel: f64,
    pub first: Option<(usize, f64, f64)>,
    pub structure: Option<String>,
}

pub fn canon_diff(a: &str, b: &str) -> CanonDiff {
    let mut d = CanonDiff::default();
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    let num_end = |s: &[u8], from: usize| -> usize {
        let mut k = from + 1;
        while k < s.len() && (s[k].is_ascii_hexdigit() || s[k] == b'N' || s[k] == b'a') {
            k += 1;
        }
        k
    };
    let parse = |t: &str| -> f64 {
        if t == "#NaN" {
            f64::NAN
        } else {
            u64::from_str_radix(&t[1..], 16)
                .map(f64::from_bits)
                .unwrap_or(f64::NAN)
        }
    };
    let mut in_string = false;
    while i < ab.len() && j < bb.len() {
        if !in_string && ab[i] == b'#' && bb[j] == b'#' {
            let (ie, je) = (num_end(ab, i), num_end(bb, j));
            let (ta, tb) = (&a[i..ie], &b[j..je]);
            d.numbers += 1;
            if ta != tb {
                let (x, y) = (parse(ta), parse(tb));
                d.differing += 1;
                // An infinity on either side is an infinite difference ((x - y) / y would be NaN,
                // and f64::max drops NaN, so a finite against an infinite looked "close").
                let rel = if x.is_nan()
                    || y.is_nan()
                    || x.is_infinite()
                    || y.is_infinite()
                    || x == 0.0
                    || y == 0.0
                    || (x < 0.0) != (y < 0.0)
                {
                    if x == y { 0.0 } else { f64::INFINITY }
                } else {
                    ((x - y) / y).abs()
                };
                if rel > d.max_rel || d.first.is_none() {
                    d.max_rel = d.max_rel.max(rel);
                }
                d.first.get_or_insert((i, x, y));
            }
            i = ie;
            j = je;
            continue;
        }
        if ab[i] != bb[j] {
            let ctx = |s: &str, k: usize| {
                let from = s[..k]
                    .char_indices()
                    .rev()
                    .nth(60)
                    .map(|(p, _)| p)
                    .unwrap_or(0);
                let to = s[k..]
                    .char_indices()
                    .nth(60)
                    .map(|(p, _)| k + p)
                    .unwrap_or(s.len());
                s[from..to].to_string()
            };
            d.structure = Some(format!(
                "at byte {i}: `{}` against `{}`",
                ctx(a, i),
                ctx(b, j)
            ));
            return d;
        }
        if ab[i] == b'"' {
            let mut bs = 0;
            let mut k = i;
            while k > 0 && ab[k - 1] == b'\\' {
                bs += 1;
                k -= 1;
            }
            if bs % 2 == 0 {
                in_string = !in_string;
            }
        }
        i += 1;
        j += 1;
    }
    if i != ab.len() || j != bb.len() {
        d.structure = Some(format!(
            "one text ends early (lengths {} and {})",
            a.len(),
            b.len()
        ));
    }
    d
}
