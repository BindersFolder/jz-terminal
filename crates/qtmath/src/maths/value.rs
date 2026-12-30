use crate::json::Value;
use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq)]
pub enum JsVal {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Nums(Vec<f64>),
    Bools(Vec<bool>),
    Arr(Vec<JsVal>),
    Obj(Obj),
    Opaque(Box<JsVal>),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Obj(pub Vec<(String, JsVal)>);

impl Obj {
    pub fn new() -> Obj {
        Obj(Vec::new())
    }
    pub fn with_capacity(n: usize) -> Obj {
        Obj(Vec::with_capacity(n))
    }
    pub fn set(&mut self, key: impl Into<String>, v: impl Into<JsVal>) -> &mut Obj {
        let key = key.into();
        let v = v.into();
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = v,
            None => self.0.push((key, v)),
        }
        self
    }
    pub fn get(&self, key: &str) -> Option<&JsVal> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    pub fn js_order(&self) -> Vec<(&str, &JsVal)> {
        let mut ints: Vec<(u32, &str, &JsVal)> = vec![];
        let mut rest: Vec<(&str, &JsVal)> = vec![];
        for (k, v) in &self.0 {
            match array_index(k) {
                Some(i) => ints.push((i, k, v)),
                None => rest.push((k, v)),
            }
        }
        if ints.is_empty() {
            return rest;
        }
        ints.sort_by_key(|x| x.0);
        ints.into_iter()
            .map(|(_, k, v)| (k, v))
            .chain(rest)
            .collect()
    }
}

fn array_index(k: &str) -> Option<u32> {
    if k.is_empty()
        || k.len() > 10
        || (k.len() > 1 && k.starts_with('0'))
        || !k.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    k.parse::<u64>()
        .ok()
        .filter(|n| *n < 4294967295)
        .map(|n| n as u32)
}

impl From<f64> for JsVal {
    fn from(x: f64) -> JsVal {
        JsVal::Num(x)
    }
}
impl From<bool> for JsVal {
    fn from(x: bool) -> JsVal {
        JsVal::Bool(x)
    }
}
impl From<&str> for JsVal {
    fn from(x: &str) -> JsVal {
        JsVal::Str(x.to_string())
    }
}
impl From<String> for JsVal {
    fn from(x: String) -> JsVal {
        JsVal::Str(x)
    }
}
impl From<Vec<f64>> for JsVal {
    fn from(x: Vec<f64>) -> JsVal {
        JsVal::Nums(x)
    }
}
impl From<Vec<bool>> for JsVal {
    fn from(x: Vec<bool>) -> JsVal {
        JsVal::Bools(x)
    }
}
impl From<Vec<JsVal>> for JsVal {
    fn from(x: Vec<JsVal>) -> JsVal {
        JsVal::Arr(x)
    }
}
impl From<Obj> for JsVal {
    fn from(x: Obj) -> JsVal {
        JsVal::Obj(x)
    }
}
impl<T: Into<JsVal>> From<Option<T>> for JsVal {
    fn from(x: Option<T>) -> JsVal {
        x.map(Into::into).unwrap_or(JsVal::Null)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Prim<'a> {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(Cow<'a, str>),
}

impl Prim<'_> {
    pub fn to_number(&self) -> f64 {
        match self {
            Prim::Undef => f64::NAN,
            Prim::Null => 0.0,
            Prim::Bool(b) => f64::from(u8::from(*b)),
            Prim::Num(x) => *x,
            Prim::Str(s) => crate::jsval::string_to_number(s),
        }
    }
}

pub fn js_less(a: &Prim, b: &Prim) -> Option<bool> {
    if let (Prim::Str(x), Prim::Str(y)) = (a, b) {
        return Some(x.encode_utf16().lt(y.encode_utf16()));
    }
    let (x, y) = (a.to_number(), b.to_number());
    if x.is_nan() || y.is_nan() {
        None
    } else {
        Some(x < y)
    }
}
pub fn js_lt(a: &Prim, b: &Prim) -> bool {
    js_less(a, b) == Some(true)
}
pub fn js_gt(a: &Prim, b: &Prim) -> bool {
    js_less(b, a) == Some(true)
}
pub fn js_le(a: &Prim, b: &Prim) -> bool {
    js_less(b, a) == Some(false)
}
pub fn js_ge(a: &Prim, b: &Prim) -> bool {
    js_less(a, b) == Some(false)
}

impl JsVal {
    pub fn is_array(&self) -> bool {
        matches!(self, JsVal::Nums(_) | JsVal::Bools(_) | JsVal::Arr(_))
    }

    pub fn len(&self) -> usize {
        match self {
            JsVal::Nums(a) => a.len(),
            JsVal::Bools(a) => a.len(),
            JsVal::Arr(a) => a.len(),
            _ => 0,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn at(&self, i: i64) -> JsVal {
        if i < 0 {
            return JsVal::Undef;
        }
        let i = i as usize;
        match self {
            JsVal::Nums(a) => a.get(i).map(|x| JsVal::Num(*x)).unwrap_or(JsVal::Undef),
            JsVal::Bools(a) => a.get(i).map(|x| JsVal::Bool(*x)).unwrap_or(JsVal::Undef),
            JsVal::Arr(a) => a.get(i).cloned().unwrap_or(JsVal::Undef),
            _ => JsVal::Undef,
        }
    }

    pub fn as_obj(&self) -> Option<&Obj> {
        match self {
            JsVal::Obj(o) => Some(o),
            _ => None,
        }
    }

    pub fn to_js_string(&self) -> String {
        match self {
            JsVal::Undef => "undefined".into(),
            JsVal::Null => "null".into(),
            JsVal::Bool(b) => b.to_string(),
            JsVal::Num(x) => crate::jsjson::number_to_string(*x),
            JsVal::Str(s) => s.clone(),
            JsVal::Nums(a) => a
                .iter()
                .map(|x| crate::jsjson::number_to_string(*x))
                .collect::<Vec<_>>()
                .join(","),
            JsVal::Bools(a) => a
                .iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(","),
            JsVal::Arr(a) => a
                .iter()
                .map(|x| match x {
                    JsVal::Undef | JsVal::Null => String::new(),
                    x => x.to_js_string(),
                })
                .collect::<Vec<_>>()
                .join(","),
            JsVal::Obj(_) => "[object Object]".into(),
            JsVal::Opaque(p) => p.to_js_string(),
        }
    }

    pub fn to_prim(&self) -> Prim<'_> {
        match self {
            JsVal::Undef => Prim::Undef,
            JsVal::Null => Prim::Null,
            JsVal::Bool(b) => Prim::Bool(*b),
            JsVal::Num(x) => Prim::Num(*x),
            JsVal::Str(s) => Prim::Str(Cow::Borrowed(s)),
            JsVal::Opaque(p) => match p.to_prim() {
                Prim::Str(s) => Prim::Str(Cow::Owned(s.into_owned())),
                Prim::Undef => Prim::Undef,
                Prim::Null => Prim::Null,
                Prim::Bool(b) => Prim::Bool(b),
                Prim::Num(x) => Prim::Num(x),
            },
            other => Prim::Str(Cow::Owned(other.to_js_string())),
        }
    }

    pub fn from_json(v: &Value) -> JsVal {
        match v {
            Value::Null => JsVal::Null,
            Value::Bool(b) => JsVal::Bool(*b),
            Value::Number(n) => JsVal::Num(n.as_f64().unwrap_or(f64::NAN)),
            Value::String(s) => JsVal::Str(s.clone()),
            Value::Array(a) => {
                if !a.is_empty() && a.iter().all(Value::is_number) {
                    JsVal::Nums(a.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect())
                } else if !a.is_empty() && a.iter().all(Value::is_boolean) {
                    JsVal::Bools(a.iter().map(|x| x.as_bool().unwrap_or(false)).collect())
                } else {
                    JsVal::Arr(a.iter().map(JsVal::from_json).collect())
                }
            }
            Value::Object(m) => JsVal::Obj(Obj(m
                .iter()
                .map(|(k, v)| (k.clone(), JsVal::from_json(v)))
                .collect())),
        }
    }

    pub fn to_json(&self) -> String {
        let mut s = String::with_capacity(256);
        self.write_json(&mut s);
        s
    }

    fn write_json(&self, out: &mut String) {
        match self {
            JsVal::Undef | JsVal::Null => out.push_str("null"),
            JsVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsVal::Num(x) => out.push_str(&crate::jsjson::number(*x)),
            JsVal::Str(s) => out.push_str(&crate::jsjson::quote(s)),
            JsVal::Nums(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&crate::jsjson::number(*x));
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
                    x.write_json(out);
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
                    out.push_str(&crate::jsjson::quote(k));
                    out.push(':');
                    v.write_json(out);
                }
                out.push('}');
            }
            JsVal::Opaque(_) => out.push_str("{}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_writer() {
        let mut o = Obj::new();
        o.set("value", vec![f64::NAN, 1.5, -0.0, f64::INFINITY]);
        o.set("flags", vec![true, false]);
        o.set("10", 1.0);
        o.set("2", "x");
        o.set("skip", JsVal::Undef);
        o.set(
            "mixed",
            vec![
                JsVal::Undef,
                JsVal::Null,
                JsVal::Str("a\"b".into()),
                JsVal::Num(f64::NAN),
            ],
        );
        let v = JsVal::Obj(o);
        assert_eq!(
            v.to_json(),
            r#"{"2":"x","10":1,"value":[null,1.5,0,null],"flags":[true,false],"mixed":[null,null,"a\"b",null]}"#
        );
    }

    #[test]
    fn comparisons_follow_javascript() {
        let p = |v: &JsVal| v.to_prim().to_number();
        assert_eq!(p(&JsVal::Null), 0.0);
        assert!(p(&JsVal::Undef).is_nan());
        assert!(js_ge(&JsVal::Null.to_prim(), &JsVal::Num(0.0).to_prim()));
        assert!(!js_ge(&JsVal::Undef.to_prim(), &JsVal::Num(0.0).to_prim()));
        assert!(js_gt(
            &JsVal::Bool(true).to_prim(),
            &JsVal::Num(0.5).to_prim()
        ));
        assert!(
            js_lt(
                &JsVal::Str("10".into()).to_prim(),
                &JsVal::Str("9".into()).to_prim()
            ),
            "two strings compare as text"
        );
        assert!(js_gt(
            &JsVal::Str("10".into()).to_prim(),
            &JsVal::Num(9.0).to_prim()
        ));
        let o = JsVal::Obj(Obj::new());
        assert!(
            js_ge(&o.to_prim(), &o.to_prim()),
            "[object Object] >= [object Object]"
        );
        assert!(!js_ge(&o.to_prim(), &JsVal::Num(1.0).to_prim()));
        assert!(
            js_ge(
                &JsVal::Arr(vec![JsVal::Num(5.0)]).to_prim(),
                &JsVal::Num(5.0).to_prim()
            ),
            "[5] >= 5"
        );
        assert_eq!(JsVal::Nums(vec![1.0, 2.5]).at(1), JsVal::Num(2.5));
        assert_eq!(JsVal::Nums(vec![1.0]).at(-1), JsVal::Undef);
    }
}
