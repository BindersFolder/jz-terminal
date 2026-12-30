use super::{
    Candle, Customs, JsVal, MathsError, OBJECT_PROTO_KEYS, Params, Result, fallback, guard_bars,
};
use crate::json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

#[derive(Debug, Clone, PartialEq)]
pub struct Input {
    pub key: String,
    pub label: Option<String>,
    pub kind: String,
    pub default: Option<Value>,
    pub options: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    pub id: String,
    pub name: Option<String>,
    pub inputs: Vec<Input>,
    pub outputs: Vec<String>,
    pub custom: bool,
}

impl Meta {
    pub fn from_json(v: &Value, custom: bool) -> Option<Meta> {
        let s = |x: Option<&Value>| x.and_then(Value::as_str).map(String::from);
        let inputs = v
            .get("inputs")?
            .as_array()?
            .iter()
            .map(|i| {
                Some(Input {
                    key: s(i.get("key"))?,
                    label: s(i.get("label")),
                    kind: s(i.get("type"))?,
                    default: i.get("default").cloned(),
                    options: i.get("options").cloned(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let outputs = v
            .get("outputs")?
            .as_array()?
            .iter()
            .map(|o| s(Some(o)))
            .collect::<Option<Vec<_>>>()?;
        Some(Meta {
            id: s(v.get("id"))?,
            name: s(v.get("name")),
            inputs,
            outputs,
            custom,
        })
    }

    pub fn defaults(&self) -> Map<String, Value> {
        let mut m = Map::new();
        for i in &self.inputs {
            if let Some(d) = &i.default {
                m.insert(i.key.clone(), d.clone());
            }
        }
        m
    }

    pub fn list_entry(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), Value::String(self.id.clone()));
        if let Some(n) = &self.name {
            m.insert("name".into(), Value::String(n.clone()));
        }
        let inputs = self
            .inputs
            .iter()
            .map(|i| {
                let mut o = Map::new();
                o.insert("key".into(), Value::String(i.key.clone()));
                o.insert("type".into(), Value::String(i.kind.clone()));
                if let Some(d) = &i.default {
                    o.insert("default".into(), d.clone());
                }
                if let Some(opts) = &i.options {
                    o.insert("options".into(), opts.clone());
                }
                Value::Object(o)
            })
            .collect();
        m.insert("inputs".into(), Value::Array(inputs));
        m.insert(
            "outputs".into(),
            Value::Array(
                self.outputs
                    .iter()
                    .map(|k| Value::String(k.clone()))
                    .collect(),
            ),
        );
        Value::Object(m)
    }
}

pub type Calc = fn(&[Candle], &Params) -> Result<JsVal>;

pub struct Builtin {
    pub meta: Arc<Meta>,
    pub defaults: Map<String, Value>,
    pub calc: Option<Calc>,
}

static BUILTINS: LazyLock<Vec<Builtin>> = LazyLock::new(|| {
    let metas: Value =
        crate::json::parse(include_str!("builtin_meta.json")).expect("builtin_meta.json");
    let calcs: HashMap<&'static str, Calc> = super::ind::calcs().into_iter().collect();
    metas
        .as_array()
        .expect("a list")
        .iter()
        .map(|v| {
            let meta = Meta::from_json(v, false).expect("a built-in's description");
            Builtin {
                defaults: meta.defaults(),
                calc: calcs.get(meta.id.as_str()).copied(),
                meta: Arc::new(meta),
            }
        })
        .collect()
});

static BY_ID: LazyLock<HashMap<&'static str, usize>> = LazyLock::new(|| {
    BUILTINS
        .iter()
        .enumerate()
        .map(|(i, b)| (b.meta.id.as_str(), i))
        .collect()
});

pub fn builtins() -> &'static [Builtin] {
    &BUILTINS
}

pub fn builtin(id: &str) -> Option<&'static Builtin> {
    BY_ID.get(id).map(|i| &BUILTINS[*i])
}

pub fn meta(id: &str, env: &dyn Customs) -> Option<Arc<Meta>> {
    env.meta(id).or_else(|| builtin(id).map(|b| b.meta.clone()))
}

pub fn defaults(id: &str, env: &dyn Customs) -> Map<String, Value> {
    meta(id, env).map(|m| m.defaults()).unwrap_or_default()
}

pub fn compute(
    id: &str,
    bars: &[Candle],
    params: Option<&Value>,
    env: &dyn Customs,
) -> Result<JsVal> {
    if env.meta(id).is_some() {
        return fallback(format!(
            "indicator {id} is a custom indicator, which this crate cannot compute"
        ));
    }
    let Some(b) = builtin(id) else {
        if OBJECT_PROTO_KEYS.contains(&id) {
            return fallback(format!(
                "indicator id {id} names an Object.prototype property"
            ));
        }
        return Err(MathsError::Thrown(format!("Unknown indicator: {id}")));
    };
    let Some(calc) = b.calc else {
        return fallback(format!("indicator {id} isn't ported"));
    };
    guard_bars(bars)?;
    let p = Params::new(&b.defaults, params);
    guard_work(&b.meta, bars.len(), &p)?;
    calc(bars, &p)
}

pub const WORK_BUDGET: f64 = 5e8;

fn guard_work(meta: &Meta, bars: usize, p: &Params) -> Result<()> {
    let id = meta.id.as_str();
    let n = bars as f64;
    let w = meta
        .inputs
        .iter()
        .filter(|i| i.kind == "int")
        .filter_map(|i| p.raw(&i.key).and_then(Value::as_f64))
        .filter(|x| *x <= super::params::INT_MAX)
        .fold(1.0, f64::max);
    let cost = if id == "rci" {
        (n - w + 1.0).max(0.0) * w * w
    } else {
        n * w
    };
    if cost > WORK_BUDGET {
        return fallback(format!(
            "indicator {id}: {bars} bars with a setting of {w} is past the work budget"
        ));
    }
    Ok(())
}
