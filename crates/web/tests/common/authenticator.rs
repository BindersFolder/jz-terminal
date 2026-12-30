use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

pub const UP: u8 = 0x01;
pub const UV: u8 = 0x04;
const AT: u8 = 0x40;

pub fn b64(b: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(b)
}

fn head(major: u8, n: u64, out: &mut Vec<u8>) {
    let m = major << 5;
    match n {
        0..=23 => out.push(m | n as u8),
        24..=0xff => out.extend([m | 24, n as u8]),
        _ => {
            out.push(m | 25);
            out.extend((n as u16).to_be_bytes());
        }
    }
}

fn int(n: i64, out: &mut Vec<u8>) {
    if n >= 0 {
        head(0, n as u64, out)
    } else {
        head(1, (-1 - n) as u64, out)
    }
}

fn bytes(b: &[u8], out: &mut Vec<u8>) {
    head(2, b.len() as u64, out);
    out.extend_from_slice(b);
}

fn text(t: &str, out: &mut Vec<u8>) {
    head(3, t.len() as u64, out);
    out.extend_from_slice(t.as_bytes());
}

pub struct Authenticator {
    key: SigningKey,
    pub cred_id: Vec<u8>,
    pub count: u32,
    pub flags: u8,
    pub rp_id: String,
    pub origin: String,
}

impl Authenticator {
    pub fn new(seed: u8) -> Self {
        Self {
            key: SigningKey::from_bytes(&[seed; 32].into()).unwrap(),
            cred_id: vec![seed; 24],
            count: 0,
            flags: UP | UV,
            rp_id: "terminal.example.ts.net".into(),
            origin: "https://terminal.example.ts.net".into(),
        }
    }

    pub fn id(&self) -> String {
        b64(&self.cred_id)
    }

    pub fn point(&self) -> Vec<u8> {
        self.key
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes()
            .to_vec()
    }

    fn auth_data(&self, attested: bool) -> Vec<u8> {
        let mut a = Sha256::digest(self.rp_id.as_bytes()).to_vec();
        a.push(self.flags | if attested { AT } else { 0 });
        a.extend(self.count.to_be_bytes());
        if attested {
            a.extend([0u8; 16]);
            a.extend((self.cred_id.len() as u16).to_be_bytes());
            a.extend(&self.cred_id);
            let p = self.point();
            head(5, 5, &mut a);
            int(1, &mut a);
            int(2, &mut a);
            int(3, &mut a);
            int(-7, &mut a);
            int(-1, &mut a);
            int(1, &mut a);
            int(-2, &mut a);
            bytes(&p[1..33], &mut a);
            int(-3, &mut a);
            bytes(&p[33..], &mut a);
        }
        a
    }

    fn client_data(&self, kind: &str, challenge: &str) -> Vec<u8> {
        json!({"type": kind, "challenge": challenge, "origin": self.origin, "crossOrigin": false})
            .to_string()
            .into_bytes()
    }

    pub fn create(&self, challenge: &str) -> Value {
        let mut att = vec![];
        head(5, 3, &mut att);
        text("fmt", &mut att);
        text("none", &mut att);
        text("attStmt", &mut att);
        head(5, 0, &mut att);
        text("authData", &mut att);
        bytes(&self.auth_data(true), &mut att);
        json!({
            "client_data": b64(&self.client_data("webauthn.create", challenge)),
            "attestation": b64(&att),
            "transports": ["internal", "hybrid"],
            "attachment": "platform",
        })
    }

    pub fn get(&mut self, challenge: &str) -> Value {
        if self.count != 0 {
            self.count += 1;
        }
        let cd = self.client_data("webauthn.get", challenge);
        let ad = self.auth_data(false);
        let mut msg = ad.clone();
        msg.extend_from_slice(&Sha256::digest(&cd));
        let sig: Signature = self.key.sign(&msg);
        json!({
            "id": self.id(),
            "client_data": b64(&cd),
            "auth_data": b64(&ad),
            "signature": b64(sig.to_der().as_bytes()),
            "user_handle": b64(b"jz-terminal-user"),
        })
    }

    pub fn app_sign(
        &self,
        origin: &str,
        purpose: &str,
        action: &str,
        challenge: &str,
        handle: &str,
    ) -> String {
        let m = format!("JZT-SIGN-1\n{origin}\n{purpose}\n{action}\n{challenge}\n{handle}");
        let sig: Signature = self.key.sign(m.as_bytes());
        b64(sig.to_der().as_bytes())
    }

    pub fn app_id(&self) -> String {
        b64(&Sha256::digest(self.point()))
    }
}
