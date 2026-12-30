mod support;

use qtmath::json::{Value, parse};
use qtmath::maths::{MathsError, NoCustoms, registry};
use support::{bar_set, compute_canon};

fn json(text: &str) -> Value {
    parse(text).unwrap()
}

#[test]
fn all_89_built_ins_are_native() {
    let all = registry::builtins();
    assert_eq!(all.len(), 89);
    let missing: Vec<&str> = all
        .iter()
        .filter(|b| b.calc.is_none())
        .map(|b| b.meta.id.as_str())
        .collect();
    assert!(missing.is_empty(), "no Rust calc for: {missing:?}");
    let listed = json(&qtmath::Maths::new().list_indicators());
    let ids: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        all.iter().map(|b| b.meta.id.as_str()).collect::<Vec<_>>()
    );
}

#[test]
fn unknown_and_prototype_ids() {
    let good = bar_set("short-30");
    assert!(matches!(
        registry::compute("constructor", &good, None, &NoCustoms),
        Err(MathsError::Fallback(_))
    ));
    assert_eq!(
        registry::compute("nope", &good, None, &NoCustoms),
        Err(MathsError::Thrown("Unknown indicator: nope".into()))
    );
    let m = qtmath::Maths::new();
    assert_eq!(m.indicator_meta("nope"), Ok(None));
    assert!(matches!(
        m.indicator_meta("toString"),
        Err(MathsError::Fallback(_))
    ));
    assert_eq!(
        m.indicator_meta("sma").unwrap().unwrap()["outputs"],
        json(r#"["value"]"#)
    );
    assert_eq!(
        m.indicator_defaults("sma").unwrap(),
        json(r#"{"length":20,"source":"close"}"#)
    );
    assert!(matches!(
        m.compute("sma", &bar_set("null-prices-200"), None),
        Err(MathsError::Fallback(_))
    ));
}

#[test]
fn heavy_calls_are_refused() {
    let bars = bar_set("btc-1d");
    let n = bars.len() as f64;
    let run = |id: &str, p: Value| registry::compute(id, &bars, Some(&p), &NoCustoms);
    assert!(run("sma", json(r#"{ "length": 200 }"#)).is_ok());
    assert!(run("avwap", json(r#"{ "anchor": 1700000000000 }"#)).is_ok());
    assert!(
        run("envelope", json(r#"{ "percent": 1000000 }"#)).is_ok(),
        "not a window"
    );
    let big = (registry::WORK_BUDGET / n).floor();
    let length = |x: f64| {
        Value::Object(
            [("length".to_string(), Value::from(x))]
                .into_iter()
                .collect(),
        )
    };
    assert!(run("wma", length(big)).is_ok(), "just inside the budget");
    assert!(matches!(
        run("wma", json(r#"{ "length": 1000000 }"#)),
        Err(MathsError::Fallback(_))
    ));
    assert!(run("rci", json(r#"{ "length": 20 }"#)).is_ok());
    assert!(
        run("rci", json(r#"{ "length": 5000 }"#)).is_ok(),
        "longer than the bars: no window, no work"
    );
    assert!(run("rci", json(r#"{ "length": 100 }"#)).is_ok());
    let long = bar_set("hourly-2000");
    assert_eq!(long.len(), 2000);
    let heavy = registry::compute(
        "rci",
        &long,
        Some(&json(r#"{ "length": 1300 }"#)),
        &NoCustoms,
    );
    assert!(matches!(heavy, Err(MathsError::Fallback(_))));
}

struct OneCustom;

impl qtmath::Customs for OneCustom {
    fn meta(&self, id: &str) -> Option<std::sync::Arc<registry::Meta>> {
        (id == "mine").then(|| {
            std::sync::Arc::new(registry::Meta {
                id: "mine".into(),
                name: None,
                inputs: vec![],
                outputs: vec!["value".into()],
                custom: true,
            })
        })
    }
    fn compute(
        &self,
        _id: &str,
        _bars: &[qtmath::Candle],
        _params: Option<&Value>,
    ) -> qtmath::maths::Result<qtmath::JsVal> {
        let mut o = qtmath::maths::Obj::new();
        o.set(
            "value",
            qtmath::JsVal::Arr(vec![qtmath::JsVal::Opaque(Box::new(qtmath::JsVal::Null))]),
        );
        Ok(qtmath::JsVal::Obj(o))
    }
}

#[test]
fn a_custom_indicator_is_refused_not_cut_down() {
    let m = qtmath::Maths::with_customs(std::sync::Arc::new(OneCustom));
    let bars = bar_set("btc-1d");
    assert!(matches!(
        m.compute("mine", &bars, None),
        Err(MathsError::Fallback(_))
    ));
    assert!(matches!(
        m.compute_value("mine", &bars, None),
        Err(MathsError::Fallback(_))
    ));
    assert!(matches!(
        compute_canon(&m, "mine", &bars, None),
        Err(MathsError::Fallback(_))
    ));
}
