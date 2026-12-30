use super::value::{Prim, js_ge, js_gt, js_le, js_lt};
use super::{
    Candle, Customs, JsVal, MathsError, OBJECT_PROTO_KEYS, Obj, Result, fallback, guard_bars,
    jsnum, registry, ta,
};
use crate::json::{Map, Value};
use crate::jsval;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    pub side: &'static str,
    pub entry_time: f64,
    pub exit_time: f64,
    pub entry_price: f64,
    pub exit_price: f64,
    pub qty: f64,
    pub pnl: f64,
    pub pnl_pct: f64,
    pub bars: f64,
    pub entry_reason: String,
    pub exit_reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EquityPoint {
    pub time: f64,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Backtest {
    pub trades: Vec<Trade>,
    pub equity: Vec<EquityPoint>,
    pub stats: Obj,
}

impl Backtest {
    pub fn trades_val(&self) -> JsVal {
        JsVal::Arr(
            self.trades
                .iter()
                .map(|t| {
                    let mut o = Obj::with_capacity(11);
                    o.set("side", t.side);
                    o.set("entryTime", t.entry_time);
                    o.set("exitTime", t.exit_time);
                    o.set("entryPrice", t.entry_price);
                    o.set("exitPrice", t.exit_price);
                    o.set("qty", t.qty);
                    o.set("pnl", t.pnl);
                    o.set("pnlPct", t.pnl_pct);
                    o.set("bars", t.bars);
                    o.set("entryReason", t.entry_reason.as_str());
                    o.set("exitReason", t.exit_reason.as_str());
                    JsVal::Obj(o)
                })
                .collect(),
        )
    }

    pub fn equity_val(&self) -> JsVal {
        JsVal::Arr(
            self.equity
                .iter()
                .map(|e| {
                    let mut o = Obj::with_capacity(2);
                    o.set("time", e.time);
                    o.set("value", e.value);
                    JsVal::Obj(o)
                })
                .collect(),
        )
    }
}

const PRICE_FIELDS: [&str; 9] = [
    "open", "high", "low", "close", "volume", "hl2", "hlc3", "ohlc4", "hlcc4",
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Extend {
    None,
    Right,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub struct LinePrice {
    t1: f64,
    p1: f64,
    t2: f64,
    slope: f64,
    lo: f64,
    hi: f64,
    extend: Extend,
}

impl LinePrice {
    fn from_json(line: &Value) -> Option<LinePrice> {
        let Value::Object(m) = line else { return None };
        let num = |k: &str| match m.get(k) {
            Some(Value::Number(n)) => n.as_f64(),
            _ => None,
        };
        let (t1, p1, t2, p2) = (num("t1")?, num("p1")?, num("t2")?, num("p2")?);
        let extend = match m.get("extend") {
            None => Extend::None,
            Some(Value::String(s)) if s == "none" => Extend::None,
            Some(Value::String(s)) if s == "right" => Extend::Right,
            Some(_) => Extend::Other,
        };
        Some(LinePrice::new(t1, p1, t2, p2, extend))
    }

    fn new(t1: f64, p1: f64, t2: f64, p2: f64, extend: Extend) -> LinePrice {
        let slope = if t2 != t1 { (p2 - p1) / (t2 - t1) } else { 0.0 };
        let lo = jsnum::min(t1, t2);
        let hi = jsnum::max(t1, t2);
        LinePrice {
            t1,
            p1,
            t2,
            slope,
            lo,
            hi,
            extend,
        }
    }

    pub fn at(&self, t: f64) -> f64 {
        if self.extend == Extend::None && (t < self.lo || t > self.hi) {
            return f64::NAN;
        }
        if self.extend == Extend::Right
            && self.t2 != self.t1
            && (t - self.t1) * (self.t2 - self.t1) < 0.0
        {
            return f64::NAN;
        }
        self.p1 + self.slope * (t - self.t1)
    }
}

#[derive(Debug, Clone)]
enum Operand {
    Const(f64),
    Line(Arc<Vec<f64>>),
    Price(Arc<Vec<f64>>),
    Series(Arc<JsVal>),
}

#[derive(Debug, Clone, Copy)]
enum Cell<'a> {
    Num(f64),
    Bool(bool),
    Undef,
    Val(&'a JsVal),
}

impl Operand {
    fn cell(&self, i: i64) -> Cell<'_> {
        let idx = if i < 0 { None } else { Some(i as usize) };
        match self {
            Operand::Const(x) => Cell::Num(*x),
            Operand::Line(v) | Operand::Price(v) => {
                Cell::Num(idx.and_then(|k| v.get(k).copied()).unwrap_or(f64::NAN))
            }
            Operand::Series(s) => {
                let Some(k) = idx else { return Cell::Undef };
                match &**s {
                    JsVal::Nums(a) => a.get(k).map(|x| Cell::Num(*x)).unwrap_or(Cell::Undef),
                    JsVal::Bools(a) => a.get(k).map(|x| Cell::Bool(*x)).unwrap_or(Cell::Undef),
                    JsVal::Arr(a) => a.get(k).map(Cell::Val).unwrap_or(Cell::Undef),
                    _ => Cell::Undef,
                }
            }
        }
    }
}

impl Cell<'_> {
    fn unusable(&self) -> bool {
        match self {
            Cell::Num(x) => x.is_nan(),
            Cell::Bool(_) => false,
            Cell::Undef => true,
            Cell::Val(JsVal::Num(x)) => x.is_nan(),
            Cell::Val(JsVal::Undef) => true,
            Cell::Val(_) => false,
        }
    }
    fn prim(&self) -> Prim<'_> {
        match self {
            Cell::Num(x) => Prim::Num(*x),
            Cell::Bool(b) => Prim::Bool(*b),
            Cell::Undef => Prim::Undef,
            Cell::Val(v) => v.to_prim(),
        }
    }
}

fn lt(a: Cell, b: Cell) -> bool {
    match (a, b) {
        (Cell::Num(x), Cell::Num(y)) => x < y,
        _ => js_lt(&a.prim(), &b.prim()),
    }
}
fn gt(a: Cell, b: Cell) -> bool {
    match (a, b) {
        (Cell::Num(x), Cell::Num(y)) => x > y,
        _ => js_gt(&a.prim(), &b.prim()),
    }
}
fn le(a: Cell, b: Cell) -> bool {
    match (a, b) {
        (Cell::Num(x), Cell::Num(y)) => x <= y,
        _ => js_le(&a.prim(), &b.prim()),
    }
}
fn ge(a: Cell, b: Cell) -> bool {
    match (a, b) {
        (Cell::Num(x), Cell::Num(y)) => x >= y,
        _ => js_ge(&a.prim(), &b.prim()),
    }
}

#[derive(Debug, Clone)]
enum Op {
    Gt,
    Lt,
    Ge,
    Le,
    CrossesAbove,
    CrossesBelow,
    Crosses,
    Unknown(String),
}

pub fn magnifier_tf(tf_seconds: f64, span_seconds: f64) -> Option<(&'static str, f64)> {
    let max = 20000.0;
    for (tf, sec) in [
        ("1m", 60.0),
        ("5m", 300.0),
        ("15m", 900.0),
        ("1h", 3600.0),
        ("4h", 14400.0),
    ] {
        if sec < tf_seconds && span_seconds / sec <= max {
            return Some((tf, sec));
        }
    }
    None
}

pub struct Conditions<'a> {
    bars: &'a [Candle],
    indicators: Option<&'a Map<String, Value>>,
    env: &'a dyn Customs,
    prices: HashMap<String, Arc<Vec<f64>>>,
    results: HashMap<String, Arc<Vec<(String, Arc<JsVal>)>>>,
    times: Option<Arc<Vec<f64>>>,
}

pub struct Rule {
    l: Operand,
    r: Operand,
    op: Op,
}

impl<'a> Conditions<'a> {
    pub fn new(
        bars: &'a [Candle],
        indicators: Option<&'a Value>,
        env: &'a dyn Customs,
    ) -> Result<Conditions<'a>> {
        let indicators = match indicators {
            None | Some(Value::Null) | Some(Value::Bool(false)) => None,
            Some(Value::Object(m)) => Some(m),
            Some(Value::Number(_)) | Some(Value::String(_)) if !jsval::truthy(indicators) => {
                return fallback("indicators is 0 or an empty string");
            }
            Some(_) => return fallback("indicators isn't an object"),
        };
        Conditions::with_map(bars, indicators, env)
    }

    fn with_map(
        bars: &'a [Candle],
        indicators: Option<&'a Map<String, Value>>,
        env: &'a dyn Customs,
    ) -> Result<Conditions<'a>> {
        guard_bars(bars)?;
        Ok(Conditions {
            bars,
            indicators,
            env,
            prices: HashMap::new(),
            results: HashMap::new(),
            times: None,
        })
    }

    pub fn rule(&mut self, rule: &Value) -> Result<Rule> {
        let Value::Object(m) = rule else {
            return fallback("a rule that isn't an object");
        };
        let l = self.get(m.get("left"))?;
        let r = self.get(m.get("right"))?;
        let op = match m.get("op") {
            Some(Value::String(s)) => match s.as_str() {
                ">" => Op::Gt,
                "<" => Op::Lt,
                ">=" => Op::Ge,
                "<=" => Op::Le,
                "crossesAbove" => Op::CrossesAbove,
                "crossesBelow" => Op::CrossesBelow,
                "crosses" => Op::Crosses,
                _ => Op::Unknown(s.clone()),
            },
            other => Op::Unknown(jsval::to_string(other)),
        };
        Ok(Rule { l, r, op })
    }

    fn get(&mut self, operand: Option<&Value>) -> Result<Operand> {
        if let Some(Value::Object(m)) = operand {
            if jsval::truthy(m.get("line")) {
                let Some(line) = LinePrice::from_json(&m["line"]) else {
                    return fallback(
                        "a line operand whose line isn't { t1, p1, t2, p2 } of numbers",
                    );
                };
                let times = self
                    .times
                    .get_or_insert_with(|| Arc::new(self.bars.iter().map(|b| b.time).collect()))
                    .clone();
                return Ok(Operand::Line(Arc::new(
                    times.iter().map(|&t| line.at(t)).collect(),
                )));
            }
        }
        if let Some(Value::Number(n)) = operand {
            return Ok(Operand::Const(n.as_f64().unwrap_or(f64::NAN)));
        }
        if let Some(Value::String(s)) = operand {
            if !jsval::trim(s).is_empty() {
                let n = jsval::string_to_number(s);
                if !n.is_nan() {
                    return Ok(Operand::Const(n));
                }
            }
            if PRICE_FIELDS.contains(&s.as_str()) {
                let bars = self.bars;
                let p = self
                    .prices
                    .entry(s.clone())
                    .or_insert_with(|| Arc::new(ta::source(bars, s)))
                    .clone();
                return Ok(Operand::Price(p));
            }
        }
        let text = jsval::to_string(operand);
        let mut pieces = text.split('.');
        let key = pieces.next().unwrap_or("");
        let out = pieces.next();
        let unknown = || {
            MathsError::Thrown(format!(
                "Unknown operand \"{text}\". Define it under indicators or use a price field or number."
            ))
        };
        let spec = match self.indicators.and_then(|m| m.get(key)) {
            Some(v) => v,
            None => {
                if OBJECT_PROTO_KEYS.contains(&key) {
                    return fallback(format!("operand {key} names an Object.prototype property"));
                }
                return Err(unknown());
            }
        };
        if !jsval::truthy(Some(spec)) {
            return Err(unknown());
        }
        let (id, params, output) = match spec {
            Value::Object(o) => (
                jsval::to_string(o.get("id")),
                o.get("params").filter(|p| jsval::truthy(Some(p))),
                o.get("output")
                    .filter(|p| jsval::truthy(Some(p)))
                    .map(|p| jsval::to_string(Some(p))),
            ),
            _ => ("undefined".to_string(), None, None),
        };
        let res = match self.results.get(key) {
            Some(r) => r.clone(),
            None => {
                let computed = registry::compute(&id, self.bars, params, self.env)?;
                let JsVal::Obj(o) = computed else {
                    return fallback("an indicator returned something that isn't an object");
                };
                let r: Arc<Vec<(String, Arc<JsVal>)>> =
                    Arc::new(o.0.into_iter().map(|(k, v)| (k, Arc::new(v))).collect());
                self.results.insert(key.to_string(), r.clone());
                r
            }
        };
        let out_key = match (out.filter(|o| !o.is_empty()), output) {
            (Some(o), _) => o.to_string(),
            (None, Some(o)) => o,
            (None, None) => {
                let Some(meta) = registry::meta(&id, self.env) else {
                    return fallback(format!("no description for indicator {id}"));
                };
                match meta.outputs.first().filter(|k| !k.is_empty()) {
                    Some(k) => k.clone(),
                    None => "value".to_string(),
                }
            }
        };
        match res.iter().find(|(k, _)| *k == out_key) {
            Some((_, s)) if s.is_array() => Ok(Operand::Series(s.clone())),
            _ => Err(MathsError::Thrown(format!(
                "Indicator \"{key}\" ({id}) has no output \"{out_key}\""
            ))),
        }
    }
}

impl Rule {
    pub fn test(&self, i: i64) -> Result<bool> {
        let l = self.l.cell(i);
        let r = self.r.cell(i);
        if l.unusable() || r.unusable() {
            return Ok(false);
        }
        let prev = || (self.l.cell(i - 1), self.r.cell(i - 1));
        Ok(match &self.op {
            Op::Gt => gt(l, r),
            Op::Lt => lt(l, r),
            Op::Ge => ge(l, r),
            Op::Le => le(l, r),
            Op::CrossesAbove => {
                i > 0 && gt(l, r) && {
                    let (pl, pr) = prev();
                    le(pl, pr)
                }
            }
            Op::CrossesBelow => {
                i > 0 && lt(l, r) && {
                    let (pl, pr) = prev();
                    ge(pl, pr)
                }
            }
            Op::Crosses => {
                i > 0
                    && ((gt(l, r) && {
                        let (pl, pr) = prev();
                        le(pl, pr)
                    }) || (lt(l, r) && {
                        let (pl, pr) = prev();
                        ge(pl, pr)
                    }))
            }
            Op::Unknown(op) => {
                return Err(MathsError::Thrown(format!("Unknown operator \"{op}\"")));
            }
        })
    }
}

fn all_of(fns: &[Rule], i: i64) -> Result<bool> {
    if fns.is_empty() {
        return Ok(false);
    }
    for f in fns {
        if !f.test(i)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn any_of(fns: &[Rule], i: i64) -> Result<bool> {
    for f in fns {
        if f.test(i)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn path_of(x: &Candle) -> [f64; 4] {
    if (x.open - x.high).abs() < (x.open - x.low).abs() {
        [x.open, x.high, x.low, x.close]
    } else {
        [x.open, x.low, x.high, x.close]
    }
}

fn periods_per_year(bars: &[Candle]) -> f64 {
    if bars.len() < 2 {
        return 252.0;
    }
    let step = (bars[bars.len() - 1].time - bars[0].time) / (bars.len() - 1) as f64;
    (365.0 * 86400.0) / step
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub initial_capital: f64,
    pub position_pct: f64,
    pub fee_pct: f64,
    pub slippage_pct: f64,
    pub spread_pct: f64,
    pub stop_loss_pct: f64,
    pub take_profit_pct: f64,
    pub trailing_stop_pct: f64,
    pub max_bars_in_trade: f64,
    pub intrabar: Intrabar,
    pub exit_any: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Intrabar {
    Worst,
    Ohlc,
    Magnifier,
}

fn num_field(m: &Map<String, Value>, key: &str, default: f64) -> Result<f64> {
    match m.get(key) {
        None => Ok(default),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(x) => Ok(x),
            None => fallback(format!("strategy.{key} isn't a number the port can read")),
        },
        Some(_) => fallback(format!("strategy.{key} isn't a number")),
    }
}

fn rule_list<'v>(m: &'v Map<String, Value>, key: &str) -> Result<Vec<&'v Value>> {
    match m.get(key) {
        None => Ok(vec![]),
        Some(Value::Array(a)) => {
            for r in a {
                if !r.is_object() {
                    return fallback(format!("a rule of strategy.{key} isn't an object"));
                }
            }
            Ok(a.iter().collect())
        }
        Some(_) => fallback(format!("strategy.{key} isn't a list")),
    }
}

#[derive(Debug, Clone)]
struct Pos {
    side: f64,
    qty: f64,
    entry: f64,
    entry_time: f64,
    entry_index: usize,
    reason: &'static str,
    peak: f64,
    stop: Option<f64>,
    target: Option<f64>,
}

#[derive(Debug, Clone)]
struct Pending {
    close: bool,
    reason: &'static str,
    side: f64,
}

struct Run<'b> {
    bars: &'b [Candle],
    s: &'b Settings,
    fee: f64,
    slip: f64,
    half: f64,
    cash: f64,
    pos: Option<Pos>,
    trades: Vec<Trade>,
}

impl Run<'_> {
    fn pos(&self) -> &Pos {
        self.pos.as_ref().expect("an open position")
    }

    fn exit_quote(&self, price: f64) -> f64 {
        price * (1.0 - self.pos().side * self.half)
    }

    fn open_pos(&mut self, i: usize, side: f64, price: f64, reason: &'static str) {
        let fill = price * (1.0 + side * self.half) * (1.0 + side * self.slip);
        let alloc = (self.cash * self.s.position_pct) / 100.0;
        let qty = alloc / (fill * (1.0 + self.fee));
        if qty <= 0.0 {
            return;
        }
        self.cash -= qty * fill * (1.0 + self.fee);
        self.pos = Some(Pos {
            side,
            qty,
            entry: fill,
            entry_time: self.bars[i].time,
            entry_index: i,
            reason,
            peak: fill,
            stop: if self.s.stop_loss_pct != 0.0 {
                Some(fill * (1.0 - (side * self.s.stop_loss_pct) / 100.0))
            } else {
                None
            },
            target: if self.s.take_profit_pct != 0.0 {
                Some(fill * (1.0 + (side * self.s.take_profit_pct) / 100.0))
            } else {
                None
            },
        });
    }

    fn close_pos(&mut self, i: usize, price: f64, reason: &'static str) {
        let pos = self.pos.take().expect("an open position");
        let fill = price * (1.0 - pos.side * self.slip);
        let proceeds = if pos.side == 1.0 {
            pos.qty * fill
        } else {
            pos.qty * (2.0 * pos.entry - fill)
        };
        let net = proceeds * (1.0 - self.fee);
        let cost = pos.qty * pos.entry * (1.0 + self.fee);
        self.cash += net;
        self.trades.push(Trade {
            side: if pos.side == 1.0 { "long" } else { "short" },
            entry_time: pos.entry_time,
            exit_time: self.bars[i].time,
            entry_price: pos.entry,
            exit_price: fill,
            qty: pos.qty,
            pnl: net - cost,
            pnl_pct: ((net - cost) / cost) * 100.0,
            bars: i as f64 - pos.entry_index as f64,
            entry_reason: pos.reason.to_string(),
            exit_reason: reason.to_string(),
        });
    }

    fn trail(&mut self, p: f64) {
        let tsp = self.s.trailing_stop_pct;
        let pos = self.pos.as_mut().expect("an open position");
        pos.peak = if pos.side == 1.0 {
            jsnum::max(pos.peak, p)
        } else {
            jsnum::min(pos.peak, p)
        };
        let t = pos.peak * (1.0 - (pos.side * tsp) / 100.0);
        pos.stop = Some(match pos.stop {
            None => t,
            Some(stop) => {
                if pos.side == 1.0 {
                    jsnum::max(stop, t)
                } else {
                    jsnum::min(stop, t)
                }
            }
        });
    }

    fn beyond(&self, p: f64, level: Option<f64>, favour: bool) -> bool {
        match level {
            None => false,
            Some(level) => {
                if (self.pos().side == 1.0) == favour {
                    p >= level
                } else {
                    p <= level
                }
            }
        }
    }

    fn worst_exit(&mut self, i: usize, b: &Candle) {
        let hi = self.exit_quote(b.high);
        let lo = self.exit_quote(b.low);
        let op = self.exit_quote(b.open);
        let long = self.pos().side == 1.0;
        if self.s.trailing_stop_pct != 0.0 {
            self.trail(if long { hi } else { lo });
        }
        let (stop, target) = (self.pos().stop, self.pos().target);
        if self.beyond(if long { lo } else { hi }, stop, false) {
            let stop = stop.expect("beyond a stop that exists");
            self.close_pos(
                i,
                if long {
                    jsnum::min(stop, op)
                } else {
                    jsnum::max(stop, op)
                },
                "Stop",
            );
        } else if self.beyond(if long { hi } else { lo }, target, true) {
            let target = target.expect("beyond a target that exists");
            self.close_pos(
                i,
                if long {
                    jsnum::max(target, op)
                } else {
                    jsnum::min(target, op)
                },
                "Target",
            );
        }
    }

    fn walk_exit(&mut self, i: usize, segs: &[Candle]) {
        let tsp = self.s.trailing_stop_pct != 0.0;
        for seg in segs {
            let path = path_of(seg);
            let pts = [
                self.exit_quote(path[0]),
                self.exit_quote(path[1]),
                self.exit_quote(path[2]),
                self.exit_quote(path[3]),
            ];
            for k in 0..pts.len() {
                let p = pts[k];
                if k == 0 {
                    if tsp {
                        self.trail(p);
                    }
                    if self.beyond(p, self.pos().stop, false) {
                        return self.close_pos(i, p, "Stop");
                    }
                    if self.beyond(p, self.pos().target, true) {
                        return self.close_pos(i, p, "Target");
                    }
                    continue;
                }
                let favour = if self.pos().side == 1.0 {
                    p > pts[k - 1]
                } else {
                    p < pts[k - 1]
                };
                if favour {
                    let target = self.pos().target;
                    if self.beyond(p, target, true) {
                        return self.close_pos(
                            i,
                            target.expect("beyond a target that exists"),
                            "Target",
                        );
                    }
                    if tsp {
                        self.trail(p);
                    }
                } else {
                    let stop = self.pos().stop;
                    if self.beyond(p, stop, false) {
                        return self.close_pos(i, stop.expect("beyond a stop that exists"), "Stop");
                    }
                }
            }
        }
    }
}

pub fn backtest(
    bars: &[Candle],
    strategy: &Value,
    sub_bars: Option<&[Candle]>,
    env: &dyn Customs,
) -> Result<Backtest> {
    guard_bars(bars)?;
    let Value::Object(st) = strategy else {
        return fallback("the strategy isn't an object");
    };
    let s = Settings {
        initial_capital: num_field(st, "initialCapital", 10000.0)?,
        position_pct: num_field(st, "positionPct", 100.0)?,
        fee_pct: num_field(st, "feePct", 0.1)?,
        slippage_pct: num_field(st, "slippagePct", 0.05)?,
        spread_pct: num_field(st, "spreadPct", 0.0)?,
        stop_loss_pct: num_field(st, "stopLossPct", 0.0)?,
        take_profit_pct: num_field(st, "takeProfitPct", 0.0)?,
        trailing_stop_pct: num_field(st, "trailingStopPct", 0.0)?,
        max_bars_in_trade: num_field(st, "maxBarsInTrade", 0.0)?,
        intrabar: match st.get("intrabar") {
            Some(Value::String(x)) if x == "ohlc" => Intrabar::Ohlc,
            Some(Value::String(x)) if x == "magnifier" => Intrabar::Magnifier,
            _ => Intrabar::Worst,
        },
        exit_any: matches!(st.get("exitMatch"), Some(Value::String(x)) if x == "any"),
    };
    let entry_long = rule_list(st, "entryLong")?;
    let exit_long = rule_list(st, "exitLong")?;
    let entry_short = rule_list(st, "entryShort")?;
    let exit_short = rule_list(st, "exitShort")?;
    let indicators = match st.get("indicators") {
        v if !jsval::truthy(v) => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => return fallback("strategy.indicators isn't an object"),
        None => None,
    };
    let sub: &[Candle] = sub_bars.unwrap_or(&[]);
    if s.intrabar == Intrabar::Magnifier && !sub.is_empty() {
        guard_bars(sub)?;
    }

    let mut cond = Conditions::with_map(bars, indicators, env)?;
    let mut make =
        |list: &[&Value]| -> Result<Vec<Rule>> { list.iter().map(|r| cond.rule(r)).collect() };
    let e_l = make(&entry_long)?;
    let x_l = make(&exit_long)?;
    let e_s = make(&entry_short)?;
    let x_s = make(&exit_short)?;
    let exits = |fns: &[Rule], i: i64| {
        if s.exit_any {
            any_of(fns, i)
        } else {
            all_of(fns, i)
        }
    };

    let fee = s.fee_pct / 100.0;
    let slip = s.slippage_pct / 100.0;
    let half = s.spread_pct / 200.0;

    let n = bars.len();
    let mut sub_at: Vec<(usize, usize)> = Vec::new();
    let mut covered = 0usize;
    if s.intrabar == Intrabar::Magnifier && !sub.is_empty() {
        let mut j = 0usize;
        for i in 0..n {
            let end = if i + 1 < n {
                bars[i + 1].time
            } else {
                bars[i].time
                    + (if i != 0 {
                        bars[i].time - bars[i - 1].time
                    } else {
                        86400.0
                    })
            };
            while j < sub.len() && sub[j].time < bars[i].time {
                j += 1;
            }
            let from = j;
            while j < sub.len() && sub[j].time < end {
                j += 1;
            }
            sub_at.push((from, j));
            if j > from {
                covered += 1;
            }
        }
    }

    let mut run = Run {
        bars,
        s: &s,
        fee,
        slip,
        half,
        cash: s.initial_capital,
        pos: None,
        trades: Vec::new(),
    };
    let mut equity: Vec<EquityPoint> = Vec::with_capacity(n);
    let mut pending: Option<Pending> = None;

    for i in 0..n {
        let b = &bars[i];
        let ii = i as i64;
        if let Some(p) = pending.take() {
            if p.close && run.pos.is_some() {
                let q = run.exit_quote(b.open);
                run.close_pos(i, q, p.reason);
            }
            if p.side != 0.0 && run.pos.is_none() {
                run.open_pos(i, p.side, b.open, p.reason);
            }
        }
        let check = run.pos.as_ref().is_some_and(|pos| {
            pos.stop.is_some() || pos.target.is_some() || s.trailing_stop_pct != 0.0
        });
        if check {
            if s.intrabar == Intrabar::Ohlc || s.intrabar == Intrabar::Magnifier {
                let (from, to) = sub_at.get(i).copied().unwrap_or((0, 0));
                if to > from {
                    run.walk_exit(i, &sub[from..to]);
                } else {
                    run.walk_exit(i, std::slice::from_ref(b));
                }
            } else {
                run.worst_exit(i, b);
            }
        }
        if (i as f64) < n as f64 - 1.0 {
            let side = run.pos.as_ref().map(|p| p.side);
            if side == Some(1.0) && (exits(&x_l, ii)? || all_of(&e_s, ii)?) {
                let reason = if exits(&x_l, ii)? {
                    "Exit long"
                } else {
                    "Reverse"
                };
                let side = if all_of(&e_s, ii)? { -1.0 } else { 0.0 };
                pending = Some(Pending {
                    close: true,
                    reason,
                    side,
                });
            } else if side == Some(-1.0) && (exits(&x_s, ii)? || all_of(&e_l, ii)?) {
                let reason = if exits(&x_s, ii)? {
                    "Exit short"
                } else {
                    "Reverse"
                };
                let side = if all_of(&e_l, ii)? { 1.0 } else { 0.0 };
                pending = Some(Pending {
                    close: true,
                    reason,
                    side,
                });
            } else if run.pos.as_ref().is_some_and(|p| {
                s.max_bars_in_trade > 0.0
                    && i as f64 - p.entry_index as f64 + 1.0 >= s.max_bars_in_trade
            }) {
                pending = Some(Pending {
                    close: true,
                    reason: "Time exit",
                    side: 0.0,
                });
            } else if run.pos.is_none() && all_of(&e_l, ii)? {
                pending = Some(Pending {
                    close: false,
                    reason: "Long entry",
                    side: 1.0,
                });
            } else if run.pos.is_none() && all_of(&e_s, ii)? {
                pending = Some(Pending {
                    close: false,
                    reason: "Short entry",
                    side: -1.0,
                });
            }
        }
        let mtm = match &run.pos {
            Some(p) => {
                if p.side == 1.0 {
                    p.qty * b.close
                } else {
                    p.qty * (2.0 * p.entry - b.close)
                }
            }
            None => 0.0,
        };
        equity.push(EquityPoint {
            time: b.time,
            value: run.cash + mtm,
        });
    }
    if run.pos.is_some() {
        let q = run.exit_quote(bars[n - 1].close);
        run.close_pos(n - 1, q, "End of data");
    }
    if let Some(last) = equity.last_mut() {
        last.value = run.cash;
    }

    let trades = run.trades;
    let mut st = stats(bars, &trades, &equity, &s);
    let fills = match s.intrabar {
        Intrabar::Magnifier => format!(
            "Bar magnifier: lower-timeframe bars inside {} of {} bars{}",
            jsnum::to_string(covered as f64),
            jsnum::to_string(n as f64),
            if covered < n {
                ", the rest on the OHLC path"
            } else {
                ""
            }
        ),
        Intrabar::Ohlc => "OHLC path: open, nearer extreme, far extreme, close".to_string(),
        Intrabar::Worst => "Stop first when a bar touches both".to_string(),
    };
    st.set("fills", fills);
    st.set("intrabarCovered", covered as f64);
    Ok(Backtest {
        trades,
        equity,
        stats: st,
    })
}

fn round2(v: f64) -> JsVal {
    if v.is_finite() {
        JsVal::Num(jsnum::to_fixed_num(v, 2))
    } else {
        JsVal::Null
    }
}

pub fn stats(bars: &[Candle], trades: &[Trade], equity: &[EquityPoint], s: &Settings) -> Obj {
    let n = bars.len();
    let start = s.initial_capital;
    let end = equity.last().map(|e| e.value).unwrap_or(start);
    let mut peak = f64::NEG_INFINITY;
    let mut max_dd = 0.0;
    for e in equity {
        peak = jsnum::max(peak, e.value);
        max_dd = jsnum::max(max_dd, (peak - e.value) / peak);
    }
    let rets: Vec<f64> = equity
        .iter()
        .skip(1)
        .enumerate()
        .map(|(i, e)| e.value / equity[i].value - 1.0)
        .collect();
    let denom = if rets.is_empty() {
        1.0
    } else {
        rets.len() as f64
    };
    let mut sum = 0.0;
    for r in &rets {
        sum += r;
    }
    let mean = sum / denom;
    let mut acc = 0.0;
    for r in &rets {
        acc += jsnum::pow(r - mean, 2.0);
    }
    let sd = (acc / denom).sqrt();
    let mut acc = 0.0;
    for r in &rets {
        acc += jsnum::pow(jsnum::min(*r, 0.0), 2.0);
    }
    let downside = (acc / denom).sqrt();
    let ppy = periods_per_year(bars);
    let wins: Vec<&Trade> = trades.iter().filter(|t| t.pnl > 0.0).collect();
    let losses: Vec<&Trade> = trades.iter().filter(|t| t.pnl <= 0.0).collect();
    let mut gross_win = 0.0;
    for t in &wins {
        gross_win += t.pnl;
    }
    let mut gl = 0.0;
    for t in &losses {
        gl += t.pnl;
    }
    let gross_loss = -gl;
    let years = if n > 1 {
        (bars[n - 1].time - bars[0].time) / (365.0 * 86400.0)
    } else {
        0.0
    };
    let mut in_market = 0.0;
    for t in trades {
        in_market += t.bars;
    }
    let sum_pct = |list: &[&Trade]| {
        let mut a = 0.0;
        for t in list {
            a += t.pnl_pct;
        }
        a
    };

    let mut o = Obj::with_capacity(20);
    o.set("netProfit", round2(end - start));
    o.set("netProfitPct", round2(((end - start) / start) * 100.0));
    o.set(
        "buyHoldPct",
        if n != 0 {
            round2(((bars[n - 1].close - bars[0].close) / bars[0].close) * 100.0)
        } else {
            JsVal::Null
        },
    );
    o.set(
        "cagrPct",
        if years > 0.0 && end > 0.0 {
            round2((jsnum::pow(end / start, 1.0 / years) - 1.0) * 100.0)
        } else {
            JsVal::Null
        },
    );
    o.set("totalTrades", trades.len() as f64);
    o.set(
        "winRatePct",
        if !trades.is_empty() {
            round2((wins.len() as f64 / trades.len() as f64) * 100.0)
        } else {
            JsVal::Null
        },
    );
    o.set(
        "profitFactor",
        if gross_loss > 0.0 {
            round2(gross_win / gross_loss)
        } else if !wins.is_empty() {
            JsVal::Null
        } else {
            JsVal::Num(0.0)
        },
    );
    o.set("maxDrawdownPct", round2(max_dd * 100.0));
    o.set(
        "avgTradePct",
        if !trades.is_empty() {
            round2(sum_pct(&trades.iter().collect::<Vec<_>>()) / trades.len() as f64)
        } else {
            JsVal::Null
        },
    );
    o.set(
        "avgWinPct",
        if !wins.is_empty() {
            round2(sum_pct(&wins) / wins.len() as f64)
        } else {
            JsVal::Null
        },
    );
    o.set(
        "avgLossPct",
        if !losses.is_empty() {
            round2(sum_pct(&losses) / losses.len() as f64)
        } else {
            JsVal::Null
        },
    );
    o.set(
        "largestWin",
        if !wins.is_empty() {
            round2(jsnum::max_of(
                &wins.iter().map(|t| t.pnl).collect::<Vec<_>>(),
            ))
        } else {
            JsVal::Null
        },
    );
    o.set(
        "largestLoss",
        if !losses.is_empty() {
            round2(jsnum::min_of(
                &losses.iter().map(|t| t.pnl).collect::<Vec<_>>(),
            ))
        } else {
            JsVal::Null
        },
    );
    o.set(
        "sharpe",
        if sd > 0.0 {
            round2((mean / sd) * ppy.sqrt())
        } else {
            JsVal::Null
        },
    );
    o.set(
        "sortino",
        if downside > 0.0 {
            round2((mean / downside) * ppy.sqrt())
        } else {
            JsVal::Null
        },
    );
    o.set(
        "exposurePct",
        if n != 0 {
            round2((in_market / n as f64) * 100.0)
        } else {
            JsVal::Null
        },
    );
    o.set(
        "feesAndSlippage",
        format!(
            "{}% fee + {}% slippage per side{}",
            jsnum::to_string(s.fee_pct),
            jsnum::to_string(s.slippage_pct),
            if s.spread_pct != 0.0 {
                format!(" + {}% spread", jsnum::to_string(s.spread_pct))
            } else {
                String::new()
            }
        ),
    );
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnifier_tf_picks_the_finest() {
        assert_eq!(magnifier_tf(86400.0, 86400.0 * 10.0), Some(("1m", 60.0)));
        assert_eq!(magnifier_tf(86400.0, 86400.0 * 365.0), Some(("1h", 3600.0)));
        assert_eq!(magnifier_tf(60.0, 1e9), None);
    }

    #[test]
    fn line_price_reaches() {
        let l = LinePrice::new(10.0, 1.0, 20.0, 2.0, Extend::None);
        assert!(l.at(9.0).is_nan());
        assert_eq!(l.at(15.0), 1.5);
        let r = LinePrice::new(10.0, 1.0, 20.0, 2.0, Extend::Right);
        assert!(r.at(9.0).is_nan());
        assert_eq!(r.at(30.0), 3.0);
        let b = LinePrice::new(10.0, 1.0, 20.0, 2.0, Extend::Other);
        assert_eq!(b.at(0.0), 0.0);
    }
}
