use serde_json::{Map, Value};

pub fn shape(v: &Value) -> Value {
    match v {
        Value::Null => "null".into(),
        Value::Bool(_) => "bool".into(),
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer".into(),
        Value::Number(_) => "number".into(),
        Value::String(_) => "string".into(),
        Value::Array(items) => {
            let mut merged: Option<Value> = None;
            for i in items {
                let s = shape(i);
                merged = Some(match merged {
                    None => s,
                    Some(m) => merge(m, s),
                });
            }
            Value::Array(merged.into_iter().collect())
        }
        Value::Object(o) => {
            let mut out = Map::new();
            for (k, v) in o {
                let k = name(k);
                let s = shape(v);
                let s = match out.remove(&k) {
                    Some(m) => merge(m, s),
                    None => s,
                };
                out.insert(k, s);
            }
            Value::Object(out)
        }
    }
}

pub fn name(k: &str) -> String {
    let digits = k.chars().filter(|c| c.is_ascii_digit()).count();
    let ok = (1..=48).contains(&k.len())
        && k.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '$' || c == '_')
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_$.-".contains(c))
        && digits <= 2;
    if ok { k.to_string() } else { "<key>".into() }
}

fn merge(a: Value, b: Value) -> Value {
    if a == b {
        return a;
    }
    match (a, b) {
        (Value::Object(mut x), Value::Object(y)) => {
            for (k, v) in y {
                let m = match x.remove(&k) {
                    Some(old) => merge(old, v),
                    None => v,
                };
                x.insert(k, m);
            }
            Value::Object(x)
        }
        (Value::Array(x), Value::Array(y)) => {
            let m = x.into_iter().chain(y).reduce(merge);
            Value::Array(m.into_iter().collect())
        }
        (Value::String(x), Value::String(y)) => {
            let mut kinds: Vec<&str> = x.split(" | ").chain(y.split(" | ")).collect();
            kinds.sort();
            kinds.dedup();
            Value::String(kinds.join(" | "))
        }
        (x, y) => Value::String(format!("{} | {}", kind(&x), kind(&y))),
    }
}

fn kind(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(_) => "array".into(),
        Value::Object(_) => "object".into(),
        _ => "?".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_shape_keeps_names_and_types_and_no_value() {
        let secrets = [
            "12345678",
            "7A3F09C2E1B4D5A6F7E8D9C0B1A2F3E4D5C6B7A8F9E0D1C2B3A4F5E6D7C8B9A0",
            "tok.ACCESS-abcdefgh",
            "SPY-PRICE-412.33",
            "Jeszie Q. Person",
        ];
        let answer = json!({
            "accounts": [
                {"accountNumber": secrets[0], "hashValue": secrets[1]},
                {"accountNumber": "87654321", "hashValue": "FFEE", "extra": true}
            ],
            secrets[0]: {"x": 1},
            secrets[1]: secrets[2],
            "SPY": {"quote": {"lastPrice": 412.33, "quoteTime": 1764612345678u64, "desc": secrets[3]}},
            "owner": secrets[4],
            "candles": [{"close": 1.5}, {"close": 2}],
            "empty": [],
            "nothing": null
        });
        let s = shape(&answer);
        let text = s.to_string();
        for v in secrets
            .iter()
            .chain(["87654321", "FFEE", "412.33", "1764612345678"].iter())
        {
            assert!(!text.contains(v), "{v} in {text}");
        }
        assert_eq!(s["accounts"][0]["accountNumber"], "string");
        assert_eq!(s["accounts"][0]["extra"], "bool");
        assert_eq!(s["SPY"]["quote"]["quoteTime"], "integer");
        assert_eq!(s["candles"][0]["close"], "integer | number");
        assert_eq!(s["empty"], json!([]));
        assert!(s.get("<key>").is_some());
    }
}
