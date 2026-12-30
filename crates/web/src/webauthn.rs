use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature, VerifyingKey};
use sha2::{Digest as _, Sha256};

pub const ES256: i64 = -7;
pub const USER_ID: &[u8] = b"jz-terminal-user";
pub const MAX_CRED_ID: usize = 1023;

const UP: u8 = 0x01;
const UV: u8 = 0x04;
const AT: u8 = 0x40;
const ED: u8 = 0x80;

pub fn b64(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(b)
}

pub fn unb64(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).ok()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rp {
    pub id: String,
    pub origin: String,
}

impl Rp {
    pub fn from_address(address: &str) -> Option<Self> {
        let origin = address.trim().trim_end_matches('/');
        let host = origin.strip_prefix("https://")?;
        if host.is_empty()
            || host.contains(['/', ':', '@', '?', '#'])
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        {
            return None;
        }
        Some(Self {
            id: host.to_ascii_lowercase(),
            origin: format!("https://{}", host.to_ascii_lowercase()),
        })
    }

    fn id_hash(&self) -> [u8; 32] {
        Sha256::digest(self.id.as_bytes()).into()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cbor<'a> {
    Uint(u64),
    Nint(i128),
    Bytes(&'a [u8]),
    Text(&'a str),
    Array(Vec<Cbor<'a>>),
    Map(Vec<(Cbor<'a>, Cbor<'a>)>),
    Bool(bool),
    Null,
}

impl<'a> Cbor<'a> {
    fn get_int(&self, k: i128) -> Option<&Cbor<'a>> {
        match self {
            Cbor::Map(m) => m.iter().find(|(key, _)| key.int() == Some(k)).map(|e| &e.1),
            _ => None,
        }
    }

    fn get_text(&self, k: &str) -> Option<&Cbor<'a>> {
        match self {
            Cbor::Map(m) => m
                .iter()
                .find(|(key, _)| matches!(key, Cbor::Text(t) if *t == k))
                .map(|e| &e.1),
            _ => None,
        }
    }

    fn int(&self) -> Option<i128> {
        match self {
            Cbor::Uint(u) => Some(*u as i128),
            Cbor::Nint(n) => Some(*n),
            _ => None,
        }
    }
}

const MAX_DEPTH: usize = 8;
const MAX_ITEMS: u64 = 64;

pub(crate) fn cbor(b: &[u8]) -> Result<(Cbor<'_>, usize), &'static str> {
    let mut at = 0;
    let v = item(b, &mut at, 0)?;
    Ok((v, at))
}

fn take<'a>(b: &'a [u8], at: &mut usize, n: usize) -> Result<&'a [u8], &'static str> {
    let end = at.checked_add(n).ok_or("cbor: too long")?;
    let s = b.get(*at..end).ok_or("cbor: cut short")?;
    *at = end;
    Ok(s)
}

fn head(b: &[u8], at: &mut usize) -> Result<(u8, u64), &'static str> {
    let first = take(b, at, 1)?[0];
    let (major, ai) = (first >> 5, first & 0x1f);
    let n = match ai {
        0..=23 => ai as u64,
        24 => take(b, at, 1)?[0] as u64,
        25 => u16::from_be_bytes(take(b, at, 2)?.try_into().unwrap()) as u64,
        26 => u32::from_be_bytes(take(b, at, 4)?.try_into().unwrap()) as u64,
        27 => u64::from_be_bytes(take(b, at, 8)?.try_into().unwrap()),
        _ => return Err("cbor: indefinite or reserved length"),
    };
    Ok((major, n))
}

fn item<'a>(b: &'a [u8], at: &mut usize, depth: usize) -> Result<Cbor<'a>, &'static str> {
    if depth > MAX_DEPTH {
        return Err("cbor: too deep");
    }
    let (major, n) = head(b, at)?;
    Ok(match major {
        0 => Cbor::Uint(n),
        1 => Cbor::Nint(-1 - n as i128),
        2 => Cbor::Bytes(take(
            b,
            at,
            usize::try_from(n).map_err(|_| "cbor: too long")?,
        )?),
        3 => Cbor::Text(
            std::str::from_utf8(take(
                b,
                at,
                usize::try_from(n).map_err(|_| "cbor: too long")?,
            )?)
            .map_err(|_| "cbor: text is not utf-8")?,
        ),
        4 => {
            if n > MAX_ITEMS {
                return Err("cbor: too many items");
            }
            let mut v = Vec::with_capacity(n as usize);
            for _ in 0..n {
                v.push(item(b, at, depth + 1)?);
            }
            Cbor::Array(v)
        }
        5 => {
            if n > MAX_ITEMS {
                return Err("cbor: too many items");
            }
            let mut v = Vec::with_capacity(n as usize);
            for _ in 0..n {
                let k = item(b, at, depth + 1)?;
                let val = item(b, at, depth + 1)?;
                if v.iter().any(|(old, _)| *old == k) {
                    return Err("cbor: a key twice");
                }
                v.push((k, val));
            }
            Cbor::Map(v)
        }
        7 => match n {
            20 => Cbor::Bool(false),
            21 => Cbor::Bool(true),
            22 => Cbor::Null,
            _ => return Err("cbor: not a value taken here"),
        },
        _ => return Err("cbor: a tag is not taken here"),
    })
}

fn cbor_all(b: &[u8]) -> Result<Cbor<'_>, &'static str> {
    let (v, n) = cbor(b)?;
    if n != b.len() {
        return Err("cbor: bytes after the item");
    }
    Ok(v)
}

pub type Refusal = &'static str;

fn client_data(raw: &[u8], kind: &str, rp: &Rp) -> Result<String, Refusal> {
    let v: serde_json::Value =
        serde_json::from_slice(raw).map_err(|_| "the browser's answer is not readable")?;
    if v["type"] != kind {
        return Err("not the kind of answer asked for");
    }
    if v["origin"].as_str() != Some(rp.origin.as_str()) {
        return Err("from another address than this terminal's");
    }
    if v["crossOrigin"] == true || v.get("topOrigin").is_some() {
        return Err("from a page inside another site's page");
    }
    v["challenge"]
        .as_str()
        .map(str::to_string)
        .ok_or("no challenge in the browser's answer")
}

pub fn challenge_of(client_data_json: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(client_data_json).ok()?;
    v["challenge"].as_str().map(str::to_string)
}

struct AuthData {
    flags: u8,
    count: u32,
}

fn auth_head(raw: &[u8], rp: &Rp) -> Result<AuthData, Refusal> {
    if raw.len() < 37 {
        return Err("the key's answer is cut short");
    }
    if raw[..32] != rp.id_hash() {
        return Err("the key signed for another site");
    }
    Ok(AuthData {
        flags: raw[32],
        count: u32::from_be_bytes(raw[33..37].try_into().unwrap()),
    })
}

fn cose_p256(k: &Cbor<'_>) -> Result<Vec<u8>, Refusal> {
    let int = |n: i128| k.get_int(n).and_then(Cbor::int);
    if int(1) != Some(2) || int(3) != Some(ES256 as i128) || int(-1) != Some(1) {
        return Err("not an ES256 key on P-256");
    }
    let (Some(Cbor::Bytes(x)), Some(Cbor::Bytes(y))) = (k.get_int(-2), k.get_int(-3)) else {
        return Err("the key's point is missing");
    };
    if x.len() != 32 || y.len() != 32 {
        return Err("the key's point is not P-256's size");
    }
    let mut p = Vec::with_capacity(65);
    p.push(4);
    p.extend_from_slice(x);
    p.extend_from_slice(y);
    VerifyingKey::from_sec1_bytes(&p).map_err(|_| "the key's point is not on the curve")?;
    Ok(p)
}

/// ECDSA P-256 with SHA-256 over `msg`, from a DER signature. A signature
/// with a high S (authenticators do not normalise it) counts as its low-S
/// twin, which is valid for the same message.
pub fn es256_ok(point: &[u8], msg: &[u8], der: &[u8]) -> bool {
    let Ok(key) = VerifyingKey::from_sec1_bytes(point) else {
        return false;
    };
    let Ok(sig) = Signature::from_der(der) else {
        return false;
    };
    let sig = sig.normalize_s().unwrap_or(sig);
    key.verify(msg, &sig).is_ok()
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewKey {
    pub cred_id: Vec<u8>,
    pub point: Vec<u8>,
    pub count: u32,
    pub verified: bool,
}

pub fn check_new_key(
    rp: &Rp,
    challenge: &[u8],
    client_data_json: &[u8],
    attestation_object: &[u8],
) -> Result<NewKey, Refusal> {
    let c = client_data(client_data_json, "webauthn.create", rp)?;
    if c != b64(challenge) {
        return Err("an answer to another challenge");
    }
    let att = cbor_all(attestation_object).map_err(|_| "the key's answer is not readable")?;
    let Some(Cbor::Bytes(auth)) = att.get_text("authData") else {
        return Err("the key's answer has no authenticator data");
    };
    if !matches!(att.get_text("fmt"), Some(Cbor::Text(_))) {
        return Err("the key's answer has no format");
    }
    let head = auth_head(auth, rp)?;
    if head.flags & UP == 0 {
        return Err("no one touched the key");
    }
    if head.flags & UV == 0 {
        return Err("the key did not check a fingerprint, a face or its PIN");
    }
    if head.flags & AT == 0 {
        return Err("the key's answer holds no new key");
    }
    let mut at = 37;
    let aaguid_end = at + 16;
    let len_bytes = auth.get(aaguid_end..aaguid_end + 2).ok_or("cut short")?;
    let len = u16::from_be_bytes([len_bytes[0], len_bytes[1]]) as usize;
    if len == 0 || len > MAX_CRED_ID {
        return Err("the key's id is not a size taken");
    }
    at = aaguid_end + 2;
    let cred_id = auth.get(at..at + len).ok_or("cut short")?.to_vec();
    at += len;
    let (cose, n) = cbor(&auth[at..]).map_err(|_| "the new key is not readable")?;
    let point = cose_p256(&cose)?;
    at += n;
    if head.flags & ED != 0 {
        let (_, n) = cbor(&auth[at..]).map_err(|_| "the key's extensions are not readable")?;
        at += n;
    }
    if at != auth.len() {
        return Err("bytes after the key's answer");
    }
    Ok(NewKey {
        cred_id,
        point,
        count: head.count,
        verified: true,
    })
}

#[derive(Debug, Clone)]
pub struct Assertion {
    pub client_data_json: Vec<u8>,
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
    pub user_handle: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Used {
    pub count: u32,
    pub verified: bool,
}

pub fn check_assertion(
    rp: &Rp,
    challenge: &[u8],
    point: &[u8],
    count: u32,
    touch_ok: bool,
    a: &Assertion,
) -> Result<Used, Refusal> {
    let c = client_data(&a.client_data_json, "webauthn.get", rp)?;
    if c != b64(challenge) {
        return Err("an answer to another challenge");
    }
    let head = auth_head(&a.authenticator_data, rp)?;
    if head.flags & UP == 0 {
        return Err("no one touched the key");
    }
    let verified = head.flags & UV != 0;
    if !verified && !touch_ok {
        return Err("the key did not check a fingerprint, a face or its PIN");
    }
    if let Some(u) = &a.user_handle
        && u.as_slice() != USER_ID
    {
        return Err("the key is for another user");
    }
    let mut msg = a.authenticator_data.clone();
    msg.extend_from_slice(&Sha256::digest(&a.client_data_json));
    if !es256_ok(point, &msg, &a.signature) {
        return Err("the signature does not check");
    }
    if (count != 0 || head.count != 0) && head.count <= count {
        return Err("the key's counter went back: it may have been copied");
    }
    Ok(Used {
        count: head.count,
        verified,
    })
}

pub fn app_message(
    origin: &str,
    purpose: &str,
    action: &str,
    challenge: &str,
    session: &str,
) -> Option<String> {
    let fields = [origin, purpose, action, challenge, session];
    if fields.iter().any(|f| f.contains(['\n', '\r'])) {
        return None;
    }
    Some(format!("JZT-SIGN-1\n{}", fields.join("\n")))
}

pub fn app_key(public_key_b64: &str) -> Option<(Vec<u8>, String)> {
    let p = unb64(public_key_b64)?;
    if p.len() != 65 || p[0] != 4 || VerifyingKey::from_sec1_bytes(&p).is_err() {
        return None;
    }
    let id = b64(&Sha256::digest(&p));
    Some((p, id))
}

#[cfg(test)]
pub(crate) mod stand_in {
    use super::*;
    use p256::ecdsa::SigningKey;
    use p256::ecdsa::signature::Signer as _;

    pub struct Authenticator {
        pub key: SigningKey,
        pub cred_id: Vec<u8>,
        pub count: u32,
        pub flags: u8,
        pub rp_id: String,
    }

    pub fn cbor_head(major: u8, n: u64, out: &mut Vec<u8>) {
        let m = major << 5;
        match n {
            0..=23 => out.push(m | n as u8),
            24..=0xff => out.extend([m | 24, n as u8]),
            0x100..=0xffff => {
                out.push(m | 25);
                out.extend((n as u16).to_be_bytes());
            }
            _ => {
                out.push(m | 26);
                out.extend((n as u32).to_be_bytes());
            }
        }
    }

    pub fn int(n: i64, out: &mut Vec<u8>) {
        if n >= 0 {
            cbor_head(0, n as u64, out);
        } else {
            cbor_head(1, (-1 - n) as u64, out);
        }
    }

    pub fn bytes(b: &[u8], out: &mut Vec<u8>) {
        cbor_head(2, b.len() as u64, out);
        out.extend_from_slice(b);
    }

    pub fn text(t: &str, out: &mut Vec<u8>) {
        cbor_head(3, t.len() as u64, out);
        out.extend_from_slice(t.as_bytes());
    }

    impl Authenticator {
        pub fn new(seed: u8, rp_id: &str) -> Self {
            let key = SigningKey::from_bytes(&[seed; 32].into()).unwrap();
            Self {
                key,
                cred_id: vec![seed; 20],
                count: 0,
                flags: UP | UV,
                rp_id: rp_id.into(),
            }
        }

        pub fn point(&self) -> Vec<u8> {
            self.key
                .verifying_key()
                .to_encoded_point(false)
                .as_bytes()
                .to_vec()
        }

        pub fn cose(&self) -> Vec<u8> {
            let p = self.point();
            let mut c = vec![];
            cbor_head(5, 5, &mut c);
            int(1, &mut c);
            int(2, &mut c);
            int(3, &mut c);
            int(-7, &mut c);
            int(-1, &mut c);
            int(1, &mut c);
            int(-2, &mut c);
            bytes(&p[1..33], &mut c);
            int(-3, &mut c);
            bytes(&p[33..], &mut c);
            c
        }

        pub fn client_data(kind: &str, challenge: &str, origin: &str) -> Vec<u8> {
            serde_json::json!({"type": kind, "challenge": challenge, "origin": origin, "crossOrigin": false})
                .to_string()
                .into_bytes()
        }

        pub fn auth_data(&self, flags: u8, attested: bool) -> Vec<u8> {
            let mut a = Sha256::digest(self.rp_id.as_bytes()).to_vec();
            a.push(flags | if attested { AT } else { 0 });
            a.extend(self.count.to_be_bytes());
            if attested {
                a.extend([7u8; 16]);
                a.extend((self.cred_id.len() as u16).to_be_bytes());
                a.extend(&self.cred_id);
                a.extend(self.cose());
            }
            a
        }

        pub fn create(&self, challenge: &str, origin: &str) -> (Vec<u8>, Vec<u8>) {
            let cd = Self::client_data("webauthn.create", challenge, origin);
            let mut att = vec![];
            cbor_head(5, 3, &mut att);
            text("fmt", &mut att);
            text("none", &mut att);
            text("attStmt", &mut att);
            cbor_head(5, 0, &mut att);
            text("authData", &mut att);
            bytes(&self.auth_data(self.flags, true), &mut att);
            (cd, att)
        }

        pub fn get(&mut self, challenge: &str, origin: &str) -> Assertion {
            if self.count != 0 {
                self.count += 1;
            }
            let cd = Self::client_data("webauthn.get", challenge, origin);
            self.sign_assertion(cd)
        }

        pub fn sign_assertion(&self, cd: Vec<u8>) -> Assertion {
            let ad = self.auth_data(self.flags, false);
            let mut msg = ad.clone();
            msg.extend_from_slice(&Sha256::digest(&cd));
            let sig: Signature = self.key.sign(&msg);
            Assertion {
                client_data_json: cd,
                authenticator_data: ad,
                signature: sig.to_der().as_bytes().to_vec(),
                user_handle: Some(USER_ID.to_vec()),
            }
        }

        pub fn app_sign(&self, msg: &str) -> Vec<u8> {
            let sig: Signature = self.key.sign(msg.as_bytes());
            sig.to_der().as_bytes().to_vec()
        }
    }

    pub fn high_s(der: &[u8]) -> Vec<u8> {
        use std::ops::Neg as _;
        let s = Signature::from_der(der).unwrap();
        let (r, s_) = s.split_scalars();
        let hi = Signature::from_scalars(r, s_.as_ref().neg()).unwrap();
        hi.to_der().as_bytes().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::stand_in::*;
    use super::*;

    fn rp() -> Rp {
        Rp::from_address("https://terminal.example.ts.net").unwrap()
    }

    #[test]
    fn the_relying_party_is_the_configured_host_exactly() {
        let r = rp();
        assert_eq!(r.id, "terminal.example.ts.net");
        assert_eq!(r.origin, "https://terminal.example.ts.net");
        assert_eq!(Rp::from_address("https://terminal.example.ts.net/"), Some(r));
        for bad in [
            "http://terminal.example.ts.net",
            "https://terminal.example.ts.net:8443",
            "https://terminal.example.ts.net/x",
            "https://",
            "https://a@b",
        ] {
            assert_eq!(Rp::from_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn cbor_reads_what_keys_send_and_refuses_the_rest() {
        let a = Authenticator::new(3, "x");
        let c = a.cose();
        assert!(cbor_all(&c).is_ok());
        for cut in 0..c.len() {
            assert!(cbor_all(&c[..cut]).is_err(), "cut at {cut}");
        }
        let mut extra = c.clone();
        extra.push(0);
        assert!(cbor_all(&extra).is_err());
        assert!(cbor_all(&[0x5f]).is_err(), "indefinite bytes");
        assert!(cbor_all(&[0xc0, 0x00]).is_err(), "a tag");
        assert!(cbor_all(&[0xf9, 0, 0]).is_err(), "a float");
        let mut deep = vec![0x81; 20];
        deep.push(0);
        assert!(cbor_all(&deep).is_err(), "too deep");
        assert!(cbor_all(&[0x9b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]).is_err());
        assert!(
            cbor_all(&[0xa2, 0x01, 0x01, 0x01, 0x02]).is_err(),
            "a key twice"
        );
    }

    #[test]
    fn a_new_key_is_taken_with_right_data_and_refused_for_each_wrong_thing() {
        let r = rp();
        let ch = [5u8; 32];
        let a = Authenticator::new(1, &r.id);
        let (cd, att) = a.create(&b64(&ch), &r.origin);
        let k = check_new_key(&r, &ch, &cd, &att).unwrap();
        assert_eq!(k.cred_id, a.cred_id);
        assert_eq!(k.point, a.point());
        assert!(check_new_key(&r, &[6u8; 32], &cd, &att).is_err());
        let (cd2, att2) = a.create(&b64(&ch), "https://evil.example");
        assert!(check_new_key(&r, &ch, &cd2, &att2).is_err());
        let other = Authenticator::new(1, "evil.example");
        let (cd3, att3) = other.create(&b64(&ch), &r.origin);
        assert!(check_new_key(&r, &ch, &cd3, &att3).is_err());
        let cd4 = Authenticator::client_data("webauthn.get", &b64(&ch), &r.origin);
        assert!(check_new_key(&r, &ch, &cd4, &att).is_err());
        for flags in [UP, UV, 0] {
            let mut b = Authenticator::new(1, &r.id);
            b.flags = flags;
            let (cd, att) = b.create(&b64(&ch), &r.origin);
            assert!(check_new_key(&r, &ch, &cd, &att).is_err(), "{flags}");
        }
        for cut in 0..att.len() {
            assert!(check_new_key(&r, &ch, &cd, &att[..cut]).is_err());
        }
        let mut packed = att.clone();
        let at = packed.windows(4).position(|w| w == b"none").unwrap();
        packed.splice(at - 1..at + 4, [0x66, b'p', b'a', b'c', b'k', b'e', b'd']);
        assert!(check_new_key(&r, &ch, &cd, &packed).is_ok());
    }

    #[test]
    fn an_assertion_is_taken_with_right_data_and_refused_for_each_wrong_thing() {
        let r = rp();
        let ch = [9u8; 32];
        let mut a = Authenticator::new(2, &r.id);
        let p = a.point();
        let good = a.get(&b64(&ch), &r.origin);
        assert_eq!(
            check_assertion(&r, &ch, &p, 0, false, &good),
            Ok(Used {
                count: 0,
                verified: true
            })
        );
        assert!(check_assertion(&r, &[1u8; 32], &p, 0, false, &good).is_err());
        let bad = a.get(&b64(&ch), "https://terminal.example.ts.net.evil.example");
        assert!(check_assertion(&r, &ch, &p, 0, false, &bad).is_err());
        let mut o = Authenticator::new(2, "example.ts.net");
        let bad = o.get(&b64(&ch), &r.origin);
        assert!(check_assertion(&r, &ch, &p, 0, false, &bad).is_err());
        let cd = serde_json::json!({"type": "webauthn.get", "challenge": b64(&ch), "origin": r.origin, "crossOrigin": true}).to_string().into_bytes();
        assert!(check_assertion(&r, &ch, &p, 0, false, &a.sign_assertion(cd)).is_err());
        let cd = Authenticator::client_data("webauthn.create", &b64(&ch), &r.origin);
        assert!(check_assertion(&r, &ch, &p, 0, false, &a.sign_assertion(cd)).is_err());
        a.flags = UP;
        let touch = a.get(&b64(&ch), &r.origin);
        assert!(check_assertion(&r, &ch, &p, 0, false, &touch).is_err());
        assert_eq!(
            check_assertion(&r, &ch, &p, 0, true, &touch),
            Ok(Used {
                count: 0,
                verified: false
            })
        );
        a.flags = UV;
        let none = a.get(&b64(&ch), &r.origin);
        assert!(check_assertion(&r, &ch, &p, 0, true, &none).is_err());
        a.flags = UP | UV;
        let mut forged = a.get(&b64(&ch), &r.origin);
        let n = forged.signature.len();
        forged.signature[n - 1] ^= 1;
        assert!(check_assertion(&r, &ch, &p, 0, false, &forged).is_err());
        let other = Authenticator::new(3, &r.id).point();
        assert!(check_assertion(&r, &ch, &other, 0, false, &good).is_err());
        let mut changed = good.clone();
        changed.client_data_json.push(b' ');
        assert!(check_assertion(&r, &ch, &p, 0, false, &changed).is_err());
        let mut who = good.clone();
        who.user_handle = Some(b"someone".to_vec());
        assert!(check_assertion(&r, &ch, &p, 0, false, &who).is_err());
        let mut hi = good.clone();
        hi.signature = high_s(&good.signature);
        assert_ne!(hi.signature, good.signature);
        assert!(check_assertion(&r, &ch, &p, 0, false, &hi).is_ok());
    }

    #[test]
    fn the_counter_never_goes_back() {
        let r = rp();
        let ch = [4u8; 32];
        let mut a = Authenticator::new(5, &r.id);
        let p = a.point();
        a.count = 10;
        let s = a.get(&b64(&ch), &r.origin);
        assert_eq!(
            check_assertion(&r, &ch, &p, 10, false, &s).unwrap().count,
            11
        );
        assert!(
            check_assertion(&r, &ch, &p, 11, false, &s).is_err(),
            "the same"
        );
        assert!(check_assertion(&r, &ch, &p, 30, false, &s).is_err(), "back");
        a.count = 0;
        let z = a.get(&b64(&ch), &r.origin);
        assert!(check_assertion(&r, &ch, &p, 0, false, &z).is_ok());
        assert!(check_assertion(&r, &ch, &p, 3, false, &z).is_err());
    }

    #[test]
    fn the_mac_apps_message_and_key() {
        let a = Authenticator::new(8, "x");
        let (p, id) = app_key(&b64(&a.point())).unwrap();
        assert_eq!(p, a.point());
        assert_eq!(id, b64(&Sha256::digest(&p)));
        assert!(app_key(&b64(&p[..64])).is_none());
        assert!(app_key(&b64(&[4u8; 65])).is_none(), "not on the curve");
        let m = app_message("https://h", "approve", "kalshi_live_on", "c", "s").unwrap();
        assert_eq!(m, "JZT-SIGN-1\nhttps://h\napprove\nkalshi_live_on\nc\ns");
        assert!(app_message("https://h", "approve", "a\nb", "c", "s").is_none());
        let sig = a.app_sign(&m);
        assert!(es256_ok(&p, m.as_bytes(), &sig));
        let other = app_message("https://h", "approve", "schwab_limits", "c", "s").unwrap();
        assert!(!es256_ok(&p, other.as_bytes(), &sig));
        assert!(es256_ok(&p, m.as_bytes(), &high_s(&sig)));
    }
}
