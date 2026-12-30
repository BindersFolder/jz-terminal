use super::backtest;
use super::registry;
use super::{Candle, Customs, JsVal, MathsError, NoCustoms, Obj, Result, quant};
use crate::jsjson;
use crate::json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub struct Maths {
    customs: Arc<dyn Customs>,
}

impl Default for Maths {
    fn default() -> Maths {
        Maths::new()
    }
}

impl std::fmt::Debug for Maths {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Maths")
    }
}

fn parse(text: &str) -> Result<Value> {
    jsjson::parse(text).map_err(|e| MathsError::Fallback(format!("an argument didn't parse: {e}")))
}

impl Maths {
    pub fn new() -> Maths {
        Maths {
            customs: Arc::new(NoCustoms),
        }
    }

    pub fn with_customs(customs: Arc<dyn Customs>) -> Maths {
        Maths { customs }
    }

    fn run<T>(&self, f: impl FnOnce(&dyn Customs) -> Result<T>) -> Result<T> {
        let env = &*self.customs;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(env))) {
            Ok(r) => r,
            Err(p) => {
                let why = p
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".into());
                Err(MathsError::Internal(why))
            }
        }
    }

    pub fn list_indicators(&self) -> String {
        let out: Vec<Value> = registry::builtins()
            .iter()
            .map(|b| b.meta.list_entry())
            .collect();
        jsjson::stringify(&Value::Array(out))
    }

    pub fn indicator_count(&self) -> usize {
        registry::builtins().len()
    }

    pub fn indicator_meta(&self, id: &str) -> Result<Option<Value>> {
        self.run(|env| {
            if super::OBJECT_PROTO_KEYS.contains(&id) {
                return super::fallback("an Object.prototype name as an indicator id");
            }
            Ok(registry::meta(id, env).map(|m| m.list_entry()))
        })
    }

    pub fn indicator_defaults(&self, id: &str) -> Result<Value> {
        self.run(|env| {
            if super::OBJECT_PROTO_KEYS.contains(&id) {
                return super::fallback("an Object.prototype name as an indicator id");
            }
            Ok(Value::Object(registry::defaults(id, env)))
        })
    }

    pub fn compute(&self, id: &str, bars: &[Candle], params_json: Option<&str>) -> Result<String> {
        self.run(|env| {
            let params = params_json.map(parse).transpose()?;
            let params = params.as_ref().filter(|v| !v.is_null());
            Ok(registry::compute(id, bars, params, env)?.to_json())
        })
    }

    pub fn compute_value(
        &self,
        id: &str,
        bars: &[Candle],
        params: Option<&Value>,
    ) -> Result<JsVal> {
        self.run(|env| registry::compute(id, bars, params.filter(|v| !v.is_null()), env))
    }

    pub fn magnifier_tf(&self, tf_seconds: f64, span_seconds: f64) -> Option<(String, f64)> {
        backtest::magnifier_tf(tf_seconds, span_seconds).map(|(tf, s)| (tf.to_string(), s))
    }

    pub fn backtest_reply(
        &self,
        head: &Value,
        bars: &[Candle],
        strategy: &Value,
        sub_bars: Option<&[Candle]>,
        with_equity: bool,
        with_quant: bool,
    ) -> Result<String> {
        self.run(|env| {
            let bt = backtest::backtest(bars, strategy, sub_bars, env)?;
            let q = if with_quant {
                Some(quant::quant_checks(bars, strategy, sub_bars, env)?)
            } else {
                None
            };
            let JsVal::Obj(mut out) = JsVal::from_json(head) else {
                return super::fallback("the head isn't an object");
            };
            out.set("stats", JsVal::Obj(bt.stats.clone()));
            out.set("trades", bt.trades_val());
            if with_equity {
                out.set("equity", bt.equity_val());
            }
            if let Some(q) = q {
                out.set("quantChecks", quant_shape(&q)?);
            }
            Ok(JsVal::Obj(out).to_json())
        })
    }

    pub fn backtest(
        &self,
        bars: &[Candle],
        strategy: &Value,
        sub_bars: Option<&[Candle]>,
    ) -> Result<String> {
        self.run(|env| {
            let bt = backtest::backtest(bars, strategy, sub_bars, env)?;
            let mut out = Obj::with_capacity(3);
            out.set("stats", JsVal::Obj(bt.stats.clone()));
            out.set("trades", bt.trades_val());
            out.set("equity", bt.equity_val());
            Ok(JsVal::Obj(out).to_json())
        })
    }
}

pub fn quant_shape(q: &JsVal) -> Result<JsVal> {
    let Some(q) = q.as_obj() else {
        return super::fallback("quantChecks didn't return an object");
    };
    let Some(JsVal::Arr(gates)) = q.get("gates") else {
        return super::fallback("quantChecks has no gates");
    };
    let mut out = Obj::with_capacity(5);
    out.set("passed", q.get("passed").cloned().unwrap_or(JsVal::Undef));
    out.set("total", gates.len() as f64);
    let mut shaped = Vec::with_capacity(gates.len());
    for g in gates {
        let Some(g) = g.as_obj() else {
            return super::fallback("a gate isn't an object");
        };
        let mut o = Obj::with_capacity(3);
        for k in ["label", "value", "pass"] {
            o.set(k, g.get(k).cloned().unwrap_or(JsVal::Undef));
        }
        shaped.push(JsVal::Obj(o));
    }
    out.set("gates", JsVal::Arr(shaped));
    out.set(
        "walkForward",
        q.get("walkForward").cloned().unwrap_or(JsVal::Undef),
    );
    out.set(
        "monteCarlo",
        q.get("monteCarlo").cloned().unwrap_or(JsVal::Undef),
    );
    Ok(JsVal::Obj(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse as json;

    fn bars(n: usize) -> Vec<Candle> {
        (0..n)
            .map(|i| {
                let x = i as f64;
                let c = 100.0 + (x * 0.37).sin() * 5.0 + x * 0.1;
                Candle {
                    time: 1_700_000_000.0 + x * 86400.0,
                    open: c - 0.5,
                    high: c + 1.0,
                    low: c - 1.0,
                    close: c,
                    volume: 1000.0 + x,
                }
            })
            .collect()
    }

    #[test]
    fn whole_calls_answer() {
        let m = Maths::new();
        let b = bars(300);
        assert_eq!(m.indicator_count(), 89);
        assert!(m.list_indicators().starts_with("[{\"id\":"));
        assert!(
            m.compute("sma", &b, Some(r#"{"length":5}"#))
                .unwrap()
                .starts_with("{\"value\":[null,null,null,null,")
        );
        assert_eq!(
            m.compute("nope", &b, None),
            Err(MathsError::Thrown("Unknown indicator: nope".into()))
        );
        assert!(matches!(
            m.compute("constructor", &b, None),
            Err(MathsError::Fallback(_))
        ));
        let strategy = json(r#"{ "indicators": { "fast": { "id": "ema", "params": { "length": 9 } }, "slow": { "id": "ema", "params": { "length": 21 } } },
            "entryLong": [{ "left": "fast", "op": "crossesAbove", "right": "slow" }],
            "exitLong": [{ "left": "fast", "op": "crossesBelow", "right": "slow" }] }"#)
        .unwrap();
        let bt = m.backtest(&b, &strategy, None).unwrap();
        assert!(
            bt.starts_with("{\"stats\":{")
                && bt.contains("\"trades\":[")
                && bt.contains("\"equity\":[")
        );
        let reply = m
            .backtest_reply(
                &json(r#"{"symbol":"X"}"#).unwrap(),
                &b,
                &strategy,
                None,
                false,
                true,
            )
            .unwrap();
        assert!(
            reply.starts_with("{\"symbol\":\"X\",\"stats\":")
                && reply.contains("\"quantChecks\":{\"passed\":")
                && !reply.contains("\"equity\"")
        );
        assert_eq!(
            m.magnifier_tf(86400.0, 86400.0 * 10.0),
            Some(("1m".into(), 60.0))
        );
    }
}
