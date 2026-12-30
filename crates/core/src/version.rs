use serde_json::Value;
use sha2::{Digest, Sha256};

pub fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    write(v, &mut out);
    out
}

fn write(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push(':');
                write(&map[*k], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Number(n) => out.push_str(&number(n)),
        other => out.push_str(&other.to_string()),
    }
}

const EXACT_INT: f64 = 9_007_199_254_740_992.0;

fn number(n: &serde_json::Number) -> String {
    if n.is_f64()
        && let Some(x) = n.as_f64()
        && x.is_finite()
        && x.fract() == 0.0
        && x.abs() < EXACT_INT
    {
        return format!("{}", x as i64);
    }
    n.to_string()
}

pub fn version_id(settings: &Value) -> String {
    let digest = Sha256::digest(canonical_json(settings).as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_order_does_not_matter() {
        let a: Value = serde_json::from_str(r#"{"b":1,"a":{"y":[1,2],"x":"s"}}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":{"x":"s","y":[1,2]},"b":1}"#).unwrap();
        assert_eq!(canonical_json(&a), r#"{"a":{"x":"s","y":[1,2]},"b":1}"#);
        assert_eq!(version_id(&a), version_id(&b));
    }

    #[test]
    fn matches_sha256sum() {
        let v = json!({"name": "trend", "line_days": 200});
        assert_eq!(version_id(&v), "2bfd70d987d843b7");
    }

    #[test]
    fn whole_float_and_integer_are_the_same_setting() {
        let int = json!({"line_days": 200, "inner": {"days": [5, 10]}});
        let float = json!({"line_days": 200.0, "inner": {"days": [5.0, 10.0]}});
        assert_eq!(canonical_json(&float), canonical_json(&int));
        assert_eq!(version_id(&float), version_id(&int));
        assert_eq!(
            version_id(&json!({"name": "trend", "line_days": 200.0})),
            "2bfd70d987d843b7"
        );
        assert_eq!(canonical_json(&json!({"x": -0.0})), r#"{"x":0}"#);
        assert_ne!(
            version_id(&json!({"line_days": 200.5})),
            version_id(&json!({"line_days": 200}))
        );
        assert_eq!(canonical_json(&json!({"x": 0.08})), r#"{"x":0.08}"#);
    }

    #[test]
    fn sixteen_hex_characters() {
        let id = version_id(&json!({"a": 1}));
        assert_eq!(id.len(), 16);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
