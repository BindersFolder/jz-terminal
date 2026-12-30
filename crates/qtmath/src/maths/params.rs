use super::{Result, fallback};
use crate::json::{Map, Value};

pub const INT_MAX: f64 = 1_000_000.0;

#[derive(Debug, Clone)]
pub struct Params {
    map: Map<String, Value>,
}

impl Params {
    pub fn new(defaults: &Map<String, Value>, params: Option<&Value>) -> Params {
        let mut map = defaults.clone();
        if let Some(Value::Object(m)) = params {
            for (k, v) in m {
                map.insert(k.clone(), v.clone());
            }
        }
        Params { map }
    }

    pub fn raw(&self, key: &str) -> Option<&Value> {
        self.map.get(key)
    }

    pub fn num(&self, key: &str) -> Result<f64> {
        match self.map.get(key) {
            Some(Value::Number(n)) => match n.as_f64() {
                Some(x) if x.is_finite() => Ok(x),
                _ => fallback(format!("setting {key} isn't a finite number")),
            },
            _ => fallback(format!("setting {key} isn't a number")),
        }
    }

    pub fn int_min(&self, key: &str, min: i64) -> Result<f64> {
        let x = self.num(key)?;
        if x.fract() != 0.0 || x < min as f64 || x > INT_MAX {
            return fallback(format!("setting {key} isn't a whole number from {min} up"));
        }
        Ok(x)
    }

    pub fn len(&self, key: &str) -> Result<usize> {
        Ok(self.int_min(key, 1)? as usize)
    }

    pub fn str(&self, key: &str) -> Result<&str> {
        match self.map.get(key) {
            Some(Value::String(s)) => Ok(s),
            _ => fallback(format!("setting {key} isn't text")),
        }
    }

    pub fn source(&self) -> Result<&str> {
        match self.map.get("source") {
            None => Ok("close"),
            Some(Value::String(s)) => Ok(s),
            _ => fallback("setting source isn't text"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maths::MathsError;

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    #[test]
    fn getters_guard_their_types() {
        let d = json(r#"{ "length": 14, "mult": 2.0, "source": "close" }"#);
        let p = Params::new(
            d.as_object().unwrap(),
            Some(&json(r#"{ "length": 20, "extra": 1 }"#)),
        );
        assert_eq!(p.len("length").unwrap(), 20);
        assert_eq!(p.num("mult").unwrap(), 2.0);
        assert_eq!(p.source().unwrap(), "close");
        for bad in [
            r#"{ "length": 0 }"#,
            r#"{ "length": 2.5 }"#,
            r#"{ "length": "14" }"#,
            r#"{ "length": null }"#,
            r#"{ "length": 1e7 }"#,
        ]
        .map(json)
        {
            let p = Params::new(d.as_object().unwrap(), Some(&bad));
            assert!(
                matches!(p.len("length"), Err(MathsError::Fallback(_))),
                "{bad}"
            );
        }
        let p = Params::new(d.as_object().unwrap(), Some(&json(r#""abc""#)));
        assert_eq!(p.len("length").unwrap(), 14);
        assert!(matches!(p.num("nope"), Err(MathsError::Fallback(_))));
    }
}
