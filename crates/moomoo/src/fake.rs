//! A stand-in for Moomoo in tests: it answers each call from what it was given and keeps
//! every request it saw.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::{Call, Keys, Pace, Req, Resp, Transport};

#[derive(Debug, Clone)]
pub struct Seen {
    pub call: Call,
    pub path: String,
    pub query: String,
    pub body: Option<String>,
    pub header_names: Vec<&'static str>,
    pub timestamp: String,
}

#[derive(Default)]
struct Inner {
    answers: HashMap<Call, Vec<Resp>>,
    repeating: std::collections::HashSet<Call>,
    seen: Vec<Seen>,
}

impl Inner {
    /// An answer given after the last one was already used takes its place.
    fn give(&mut self, call: Call, r: Resp) {
        let q = self.answers.entry(call).or_default();
        if self.repeating.remove(&call) {
            q.clear();
        }
        q.push(r);
    }
}

#[derive(Clone, Default)]
pub struct Fake(Arc<Mutex<Inner>>);

fn ok(data: Value) -> Resp {
    Resp {
        status: 200,
        retry_after: None,
        body: json!({"ret_code": 0, "ret_msg": "success", "data": data}).to_string(),
    }
}

impl Fake {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The next answer to `call`; the last one given is repeated.
    pub fn answer(&self, call: Call, status: u16, retry_after: Option<u64>, body: Value) {
        self.lock().give(
            call,
            Resp {
                status,
                retry_after,
                body: body.to_string(),
            },
        );
    }

    pub fn ok(&self, call: Call, data: Value) {
        self.lock().give(call, ok(data));
    }

    pub fn whole(&self, call: Call, body: Value) {
        self.answer(call, 200, None, body);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.lock().seen.clone()
    }

    pub fn client(&self, keys: Arc<Keys>) -> crate::Client {
        crate::Client::with(
            keys,
            Arc::new(self.clone()),
            Arc::new(Pace::new(crate::pace::REST_PER_MINUTE)),
        )
    }

    pub fn client_paced(&self, keys: Arc<Keys>, pace: Arc<Pace>) -> crate::Client {
        crate::Client::with(keys, Arc::new(self.clone()), pace)
    }
}

impl Transport for Fake {
    fn call(
        &self,
        req: &Req,
        headers: &[(&'static str, zeroize::Zeroizing<String>)],
    ) -> Result<Resp, String> {
        let mut s = self.lock();
        s.seen.push(Seen {
            call: req.call,
            path: req.path.clone(),
            query: req.query.clone(),
            body: req.body.clone(),
            header_names: headers.iter().map(|(n, _)| *n).collect(),
            timestamp: headers
                .iter()
                .find(|(n, _)| *n == "X-Timestamp")
                .map(|(_, v)| v.to_string())
                .unwrap_or_default(),
        });
        let q = s.answers.entry(req.call).or_default();
        match q.len() {
            0 => Err("the fake has no answer for this call".into()),
            1 => {
                let r = Resp {
                    status: q[0].status,
                    retry_after: q[0].retry_after,
                    body: q[0].body.clone(),
                };
                s.repeating.insert(req.call);
                Ok(r)
            }
            _ => Ok(q.remove(0)),
        }
    }
}

/// Test keys made from a fixed seed; never Jeszie's.
pub fn keys() -> Arc<Keys> {
    use ed25519_dalek::pkcs8::EncodePrivateKey as _;
    let pem = ed25519_dalek::SigningKey::from_bytes(&[11; 32])
        .to_pkcs8_pem(Default::default())
        .expect("a test key");
    Arc::new(Keys::of("fake-app-key", &pem).expect("a test key"))
}
