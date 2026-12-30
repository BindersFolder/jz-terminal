pub fn mask(account: &str) -> String {
    let n = account.chars().count();
    if n <= 3 {
        return "…".to_string();
    }
    let tail: String = account.chars().skip(n - 3).collect();
    format!("…{tail}")
}

pub struct Scrub {
    known: Vec<String>,
}

impl Scrub {
    pub fn new() -> Self {
        Self { known: Vec::new() }
    }

    pub fn add(&mut self, s: &str) {
        let s = s.trim();
        if s.len() >= 3 {
            self.known.push(s.to_string());
            let enc = encode(s);
            if enc != s {
                self.known.push(enc);
            }
        }
    }

    pub fn text(&self, raw: &str) -> String {
        let mut known = self.known.clone();
        known.sort_by_key(|k| std::cmp::Reverse(k.len()));
        let mut t = raw.to_string();
        for k in &known {
            t = t.replace(k.as_str(), "[hidden]");
        }
        generic(&t)
    }
}

impl Default for Scrub {
    fn default() -> Self {
        Self::new()
    }
}

fn generic(t: &str) -> String {
    let keyish = |c: char| c.is_ascii_alphanumeric() || "-_.~+/=@%".contains(c);
    let mut out = String::with_capacity(t.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        let long_with_digits = run.chars().count() >= 20 && run.chars().any(|c| c.is_ascii_digit());
        if long_with_digits || longest_digit_run(run) >= 6 {
            out.push_str("[hidden]");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in t.chars() {
        if keyish(c) {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

fn longest_digit_run(s: &str) -> usize {
    let (mut best, mut cur) = (0, 0);
    for c in s.chars() {
        if c.is_ascii_digit() {
            cur += 1;
            best = best.max(cur);
        } else {
            cur = 0;
        }
    }
    best
}

pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_keeps_the_last_three_only() {
        assert_eq!(mask("12345678"), "…678");
        assert_eq!(mask("123"), "…");
        assert!(!mask("98765432").contains("98"));
    }

    #[test]
    fn scrub_blanks_known_and_secret_looking_text() {
        let mut s = Scrub::new();
        s.add("abc@def");
        let t = s.text(
            "code abc%40def and abc@def, account 12345678, token AbCdEfGhIjKlMnOpQrStUv.x9, ok 2025, unsupported_grant_type and unsupported_token_type",
        );
        assert!(!t.contains("abc"), "{t}");
        assert!(!t.contains("12345678"), "{t}");
        assert!(!t.contains("AbCdEfGh"), "{t}");
        assert!(t.contains("ok 2025"), "{t}");
        assert!(
            t.contains("unsupported_grant_type and unsupported_token_type"),
            "{t}"
        );
    }

    #[test]
    fn encoding_goes_both_ways() {
        let s = "https://127.0.0.1/a b@c";
        assert_eq!(decode(&encode(s)).as_deref(), Some(s));
        assert_eq!(decode("C0.x%40").as_deref(), Some("C0.x@"));
        assert_eq!(decode("%4"), None);
    }
}
