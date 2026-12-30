pub mod fdlibm;
pub mod jsnum;
pub mod params;
pub mod registry;
pub mod value;

pub mod backtest;
pub mod ind;
pub mod quant;
pub mod ta;

pub mod engine;

pub use crate::series::Candle;
pub use params::Params;
pub use value::{JsVal, Obj};

use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum MathsError {
    Thrown(String),
    Fallback(String),
    Internal(String),
}

impl MathsError {
    pub fn fallback(m: impl Into<String>) -> MathsError {
        MathsError::Fallback(m.into())
    }
}

impl std::fmt::Display for MathsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MathsError::Thrown(m) => f.write_str(m),
            MathsError::Fallback(m) => write!(f, "not covered by the Rust maths: {m}"),
            MathsError::Internal(m) => write!(f, "internal error in the maths: {m}"),
        }
    }
}
impl std::error::Error for MathsError {}

pub type Result<T> = std::result::Result<T, MathsError>;

pub fn fallback<T>(why: impl Into<String>) -> Result<T> {
    Err(MathsError::Fallback(why.into()))
}

pub trait Customs: Send + Sync {
    fn meta(&self, id: &str) -> Option<Arc<registry::Meta>>;

    fn compute(
        &self,
        id: &str,
        bars: &[Candle],
        params: Option<&crate::json::Value>,
    ) -> Result<JsVal>;
}

pub struct NoCustoms;

impl Customs for NoCustoms {
    fn meta(&self, _id: &str) -> Option<Arc<registry::Meta>> {
        None
    }
    fn compute(
        &self,
        id: &str,
        _bars: &[Candle],
        _params: Option<&crate::json::Value>,
    ) -> Result<JsVal> {
        Err(MathsError::Thrown(format!("Unknown indicator: {id}")))
    }
}

pub fn guard_bars(bars: &[Candle]) -> Result<()> {
    for b in bars {
        if b.time.is_nan()
            || b.open.is_nan()
            || b.high.is_nan()
            || b.low.is_nan()
            || b.close.is_nan()
        {
            return fallback("a bar with a missing time or price");
        }
    }
    Ok(())
}

#[inline]
pub fn vol(b: &Candle) -> f64 {
    if b.volume.is_nan() { 0.0 } else { b.volume }
}

pub const OBJECT_PROTO_KEYS: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];
