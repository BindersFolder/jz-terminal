use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub const ALGORITHM: &str = "HMAC-SHA256";
pub const VERSION: &str = "1.0";

#[derive(Clone, Copy)]
pub struct Signing<'a> {
    pub path: &'a str,
    pub query: &'a [(&'a str, &'a str)],
    pub body: Option<&'a [u8]>,
    pub host: &'a str,
    pub app_key: &'a str,
    pub timestamp: &'a str,
    pub nonce: &'a str,
}

impl std::fmt::Debug for Signing<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Signing({}, [hidden])", self.path)
    }
}

pub fn body_digest(body: &[u8]) -> String {
    Sha256::digest(body)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

pub fn canonical(s: &Signing) -> String {
    let mut pairs: Vec<(&str, &str)> = s.query.to_vec();
    pairs.extend([
        ("x-app-key", s.app_key),
        ("x-timestamp", s.timestamp),
        ("x-signature-algorithm", ALGORITHM),
        ("x-signature-version", VERSION),
        ("x-signature-nonce", s.nonce),
        ("host", s.host),
    ]);
    pairs.sort();
    // One buffer, sized first so it never moves, wiped when dropped: it
    // holds the App Key.
    let pairs_len: usize = pairs.iter().map(|(k, v)| k.len() + v.len() + 2).sum();
    let size = s.path.len() + 80 + pairs_len;
    let mut out = String::with_capacity(size);
    out.push_str(s.path);
    for (k, v) in &pairs {
        out.push('&');
        out.push_str(k);
        out.push('=');
        out.push_str(v);
    }
    if let Some(b) = s.body.filter(|b| !b.is_empty()) {
        out.push('&');
        out.push_str(&body_digest(b));
    }
    out
}

pub fn encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[usize::from(b >> 4)] as char);
            out.push(HEX[usize::from(b & 15)] as char);
        }
    }
    out
}

pub fn signature(secret: &str, s: &Signing) -> String {
    let mut key = Zeroizing::new(String::with_capacity(secret.len() + 1));
    key.push_str(secret);
    key.push('&');
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC takes any key");
    let canon = Zeroizing::new(canonical(s));
    let encoded = Zeroizing::new(encode(&canon));
    mac.update(encoded.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

pub fn timestamp(t: chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn nonce() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h = Sha256::new();
    h.update(n.to_le_bytes());
    h.update(nanos.to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    h.finalize()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signing_shows_no_key_in_debug() {
        let s = Signing {
            path: "/trading/accounts/list",
            query: &[("q", "QUERYVALUE")],
            body: Some(b"BODYBYTES"),
            host: "h",
            app_key: "APPKEYVALUE-0001",
            timestamp: "t",
            nonce: "NONCEVALUE",
        };
        for text in [format!("{s:?}"), format!("{s:#?}")] {
            for hidden in ["APPKEYVALUE", "QUERYVALUE", "BODYBYTES", "NONCEVALUE"] {
                assert!(!text.contains(hidden), "{text}");
            }
        }
    }

    const VECTOR_BODY: &str =
        r#"{"k1":123,"k2":"this is the api request body","k3":true,"k4":{"foo":[1,2]}}"#;
    const VECTOR_QUERY: [(&str, &str); 4] = [
        ("a1", "webull"),
        ("a2", "123"),
        ("a3", "xxx"),
        ("q1", "yyy"),
    ];

    fn vector_host() -> String {
        ["api.", "webull", ".com"].concat()
    }

    fn vector<'a>(host: &'a str) -> Signing<'a> {
        Signing {
            path: "/trade/place_order",
            query: &VECTOR_QUERY,
            body: Some(VECTOR_BODY.as_bytes()),
            host,
            app_key: "776da210ab4a452795d74e726ebd74b6",
            timestamp: "2022-01-04T03:55:31Z",
            nonce: "48ef5afed43d4d91ae514aaeafbc29ba",
        }
    }

    #[test]
    fn webull_s_official_example_signs_byte_for_byte() {
        let host = vector_host();
        let s = vector(&host);
        assert_eq!(
            body_digest(VECTOR_BODY.as_bytes()),
            "08B9F294222127D6BA471D2A53634393B4FB8E8F038B09183AF6B2164F610C08"
        );
        assert_eq!(
            canonical(&s),
            format!(
                "/trade/place_order&a1=webull&a2=123&a3=xxx&host={host}&q1=yyy\
                 &x-app-key=776da210ab4a452795d74e726ebd74b6\
                 &x-signature-algorithm=HMAC-SHA256\
                 &x-signature-nonce=48ef5afed43d4d91ae514aaeafbc29ba\
                 &x-signature-version=1.0&x-timestamp=2022-01-04T03:55:31Z\
                 &08B9F294222127D6BA471D2A53634393B4FB8E8F038B09183AF6B2164F610C08"
            )
        );
        assert_eq!(
            signature("0f50a2e853334a9aae1a783bee120c1f", &s),
            "WmKFpDtQMSUhCYjmgA66EX5dQo+pS4qOwu3Kl0tb6KU="
        );
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231() {
        let mut mac = Hmac::<Sha256>::new_from_slice(b"Jefe").unwrap();
        mac.update(b"what do ya want for nothing?");
        let hex: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn no_body_ends_at_the_sorted_pairs() {
        let s = Signing {
            path: "/trading/accounts/list",
            query: &[],
            body: None,
            host: "h",
            app_key: "k",
            timestamp: "t",
            nonce: "n",
        };
        let c = "/trading/accounts/list&host=h&x-app-key=k&x-signature-algorithm=HMAC-SHA256\
                 &x-signature-nonce=n&x-signature-version=1.0&x-timestamp=t";
        assert_eq!(canonical(&s), c);
        assert_eq!(
            canonical(&Signing {
                body: Some(b""),
                ..s
            }),
            c
        );
    }

    #[test]
    fn every_byte_but_the_unreserved_is_encoded_upper_case() {
        assert_eq!(encode("/a&b=c"), "%2Fa%26b%3Dc");
        assert_eq!(encode("A-z_0.9~"), "A-z_0.9~");
        assert_eq!(encode(" +:,{}\"é"), "%20%2B%3A%2C%7B%7D%22%C3%A9");
    }

    #[test]
    fn a_change_of_any_part_changes_the_signature() {
        let host = vector_host();
        let s = vector(&host);
        let base = signature("secret", &s);
        let other = [
            Signing {
                path: "/trade/x",
                ..s
            },
            Signing { body: None, ..s },
            Signing {
                body: Some(b"{\"k1\":124}"),
                ..s
            },
            Signing { host: "h", ..s },
            Signing { app_key: "k", ..s },
            Signing {
                timestamp: "t",
                ..s
            },
            Signing { nonce: "n", ..s },
            Signing { query: &[], ..s },
        ];
        for o in &other {
            assert_ne!(signature("secret", o), base, "{o:?}");
        }
        assert_ne!(signature("secret2", &s), base);
    }

    #[test]
    fn the_timestamp_is_utc_to_the_second_and_nonces_differ() {
        use chrono::TimeZone;
        let t = chrono::Utc.with_ymd_and_hms(2022, 1, 4, 3, 55, 31).unwrap();
        assert_eq!(timestamp(t), "2022-01-04T03:55:31Z");
        let (a, b) = (nonce(), nonce());
        assert_ne!(a, b);
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    }
}
