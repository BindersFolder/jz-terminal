use crate::json::Value;
use std::sync::LazyLock;

pub const JS_WS: &[char] = &[
    '\t', '\n', '\u{0b}', '\u{0c}', '\r', ' ', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2001}',
    '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}',
    '\u{200a}', '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}', '\u{feff}',
];

pub fn trim(s: &str) -> &str {
    s.trim_matches(JS_WS)
}

static DECIMAL: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^[+-]?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][+-]?[0-9]+)?$").unwrap()
});

pub fn string_to_number(s: &str) -> f64 {
    let t = trim(s);
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let radix = |p: &str, r: u32| -> f64 {
        if p.is_empty() || !p.chars().all(|c| c.is_digit(r)) {
            return f64::NAN;
        }
        radix_pow2_to_f64(p, r)
    };
    let lower = t.get(..2).map(|p| p.to_ascii_lowercase());
    match lower.as_deref() {
        Some("0x") => return radix(&t[2..], 16),
        Some("0o") => return radix(&t[2..], 8),
        Some("0b") => return radix(&t[2..], 2),
        _ => {}
    }
    if DECIMAL.is_match(t) {
        t.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

fn radix_pow2_to_f64(digits: &str, radix: u32) -> f64 {
    let bits_per = radix.trailing_zeros();
    let mut bits: Vec<bool> = Vec::with_capacity(digits.len() * bits_per as usize);
    for c in digits.chars() {
        let d = c.to_digit(radix).unwrap_or(0);
        for i in (0..bits_per).rev() {
            let b = (d >> i) & 1 == 1;
            if b || !bits.is_empty() {
                bits.push(b);
            }
        }
    }
    let n = bits.len();
    let mut mantissa: u64 = 0;
    for &b in bits.iter().take(53) {
        mantissa = (mantissa << 1) | u64::from(b);
    }
    if n <= 53 {
        return mantissa as f64;
    }
    let round = bits[53];
    let sticky = bits[54..].iter().any(|&b| b);
    if round && (sticky || mantissa & 1 == 1) {
        mantissa += 1;
    }
    let exp = n - 53;
    if exp > 1100 {
        return f64::INFINITY;
    }
    mantissa as f64 * 2f64.powi(exp as i32)
}

pub fn to_number(v: Option<&Value>) -> f64 {
    match v {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => string_to_number(s),
        Some(v @ Value::Array(_)) => string_to_number(&to_string(Some(v))),
        Some(Value::Object(_)) => f64::NAN,
    }
}

pub fn to_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => crate::jsjson::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::Null => String::new(),
                x => to_string(Some(x)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { b } else { a }
    } else if a > b {
        a
    } else {
        b
    }
}

pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == b {
        if a.is_sign_negative() { a } else { b }
    } else if a < b {
        a
    } else {
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn json(text: &str) -> Value {
        parse(text).unwrap()
    }

    #[test]
    fn number_and_string_conversions() {
        assert_eq!(string_to_number(" 50 "), 50.0);
        assert_eq!(string_to_number(""), 0.0);
        assert_eq!(string_to_number("0x10"), 16.0);
        assert_eq!(string_to_number("0x200000000000011"), 144115188075855904.0);
        assert_eq!(string_to_number("0x20000000000001"), 9007199254740992.0);
        assert_eq!(string_to_number("0x20000000000003"), 9007199254740996.0);
        assert_eq!(string_to_number("0x1fffffffffffff"), 9007199254740991.0);
        assert_eq!(string_to_number("0x0000000000000000000ff"), 255.0);
        assert_eq!(string_to_number("0o777"), 511.0);
        assert_eq!(string_to_number("0B101"), 5.0);
        assert_eq!(
            string_to_number(&format!("0x1{}", "0".repeat(300))),
            f64::INFINITY
        );
        assert_eq!(
            string_to_number(&format!("0x{}", "f".repeat(256))),
            f64::INFINITY
        );
        assert_eq!(
            string_to_number(&format!("0x{}", "f".repeat(255))),
            2f64.powi(1020)
        );
        assert_eq!(string_to_number("1e3"), 1000.0);
        assert!(string_to_number("abc").is_nan());
        assert!(string_to_number("inf").is_nan());
        assert!(string_to_number("1,2").is_nan());
        assert_eq!(to_number(Some(&json("true"))), 1.0);
        assert!(to_number(None).is_nan());
        assert_eq!(to_string(Some(&json(r#"[1, null, "a"]"#))), "1,,a");
        assert_eq!(to_string(Some(&json("1.0"))), "1");
        assert_eq!(to_string(None), "undefined");
        assert!(!truthy(Some(&json("0"))));
        assert!(truthy(Some(&json(r#""0""#))));
    }

    #[test]
    fn max_and_min() {
        assert!(max(1.0, f64::NAN).is_nan());
        assert!(max(-0.0, 0.0).is_sign_positive() && min(0.0, -0.0).is_sign_negative());
    }
}
