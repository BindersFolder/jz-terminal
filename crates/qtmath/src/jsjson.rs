use crate::json::{Number, Value};
use std::fmt::Write as _;

pub fn stringify(v: &Value) -> String {
    let mut out = String::with_capacity(128);
    write_value(&mut out, v, None, 0);
    out
}

pub fn stringify_pretty(v: &Value) -> String {
    let mut out = String::with_capacity(256);
    write_value(&mut out, v, Some(2), 0);
    out
}

pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    write_str(&mut out, s);
    out
}

pub fn number(x: f64) -> String {
    if x.is_finite() {
        number_to_string(x)
    } else {
        "null".into()
    }
}

pub fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if x == 0.0 {
        return "0".into();
    }
    let e = format!("{:e}", x.abs());
    let (mant, exp) = e.split_once('e').expect("LowerExp always has an exponent");
    let exp: i32 = exp.parse().expect("integer exponent");
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp + 1;
    let mut s = String::with_capacity(k as usize + 8);
    if x < 0.0 {
        s.push('-');
    }
    if k <= n && n <= 21 {
        s.push_str(&digits);
        for _ in 0..(n - k) {
            s.push('0');
        }
    } else if 0 < n && n <= 21 {
        s.push_str(&digits[..n as usize]);
        s.push('.');
        s.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        s.push_str("0.");
        for _ in 0..(-n) {
            s.push('0');
        }
        s.push_str(&digits);
    } else {
        let e = n - 1;
        s.push_str(&digits[..1]);
        if k > 1 {
            s.push('.');
            s.push_str(&digits[1..]);
        }
        s.push('e');
        s.push(if e < 0 { '-' } else { '+' });
        let _ = write!(s, "{}", e.abs());
    }
    s
}

fn write_number(out: &mut String, n: &Number) {
    const SAFE: u64 = 1 << 53;
    if let Some(u) = n.as_u64() {
        if u <= SAFE {
            let _ = write!(out, "{u}");
            return;
        }
        out.push_str(&number(u as f64));
    } else if let Some(i) = n.as_i64() {
        if i.unsigned_abs() <= SAFE {
            let _ = write!(out, "{i}");
            return;
        }
        out.push_str(&number(i as f64));
    } else {
        out.push_str(&number(n.as_f64().unwrap_or(f64::NAN)));
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn array_index(k: &str) -> Option<u32> {
    if k.is_empty() || k.len() > 10 || !k.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if k.len() > 1 && k.starts_with('0') {
        return None;
    }
    let v: u64 = k.parse().ok()?;
    (v < u32::MAX as u64).then_some(v as u32)
}

pub fn js_key_order(m: &crate::json::Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut ints: Vec<(u32, (&String, &Value))> = vec![];
    let mut rest = vec![];
    for (k, v) in m {
        match array_index(k) {
            Some(i) => ints.push((i, (k, v))),
            None => rest.push((k, v)),
        }
    }
    if ints.is_empty() {
        return rest;
    }
    ints.sort_by_key(|(i, _)| *i);
    ints.into_iter().map(|(_, kv)| kv).chain(rest).collect()
}

fn newline(out: &mut String, indent: Option<usize>, depth: usize) {
    if let Some(w) = indent {
        out.push('\n');
        for _ in 0..w * depth {
            out.push(' ');
        }
    }
}

fn write_value(out: &mut String, v: &Value, indent: Option<usize>, depth: usize) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_number(out, n),
        Value::String(s) => write_str(out, s),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, indent, depth + 1);
                write_value(out, x, indent, depth + 1);
            }
            newline(out, indent, depth);
            out.push(']');
        }
        Value::Object(m) => {
            if m.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, x)) in js_key_order(m).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, indent, depth + 1);
                write_str(out, k);
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
                write_value(out, x, indent, depth + 1);
            }
            newline(out, indent, depth);
            out.push('}');
        }
    }
}

pub fn num(x: f64) -> Value {
    Number::from_f64(x)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

pub fn parse(text: &str) -> Result<Value, crate::json::ParseError> {
    crate::json::parse(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_like_javascript() {
        let cases: &[(f64, &str)] = &[
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (1000.0, "1000"),
            (-1.5, "-1.5"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (123456789012345680000.0, "123456789012345680000"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (0.000001, "0.000001"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (43137.94, "43137.94"),
            (2.5e-5, "0.000025"),
            (-1.234e25, "-1.234e+25"),
        ];
        for (x, want) in cases {
            assert_eq!(number_to_string(*x), *want, "{x:?}");
        }
        assert_eq!(number_to_string(f64::NAN), "NaN");
        assert_eq!(number(f64::INFINITY), "null");
    }

    #[test]
    fn objects_and_pretty_print() {
        let v =
            parse(r#"{ "b": 1.0, "10": true, "a": [], "2": {}, "s": "q\"\n\u0001é" }"#).unwrap();
        assert_eq!(
            stringify(&v),
            r#"{"2":{},"10":true,"b":1,"a":[],"s":"q\"\n\u0001é"}"#
        );
        let p = parse(r#"{ "x": [1, { "y": null }], "z": {} }"#).unwrap();
        assert_eq!(
            stringify_pretty(&p),
            "{\n  \"x\": [\n    1,\n    {\n      \"y\": null\n    }\n  ],\n  \"z\": {}\n}"
        );
        let big: Value = parse("12345678901234567890").unwrap();
        assert_eq!(stringify(&big), "12345678901234567000");
    }
}
