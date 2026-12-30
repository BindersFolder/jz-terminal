//! A stand-in for Moomoo in tests: it answers each call from raw replies it was given, in turn,
//! and keeps every request it saw. Nothing here fills in a reply.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::{Call, LiveKey, Pace, PaperKey, Req, Resp, Transport};

#[derive(Debug, Clone)]
pub struct Seen {
    pub call: Call,
    pub path: String,
    pub query: String,
    pub header_names: Vec<&'static str>,
}

struct Pause {
    entered: std::sync::mpsc::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

#[derive(Default)]
struct Inner {
    answers: HashMap<Call, Vec<Resp>>,
    seen: Vec<Seen>,
    pause: Option<Pause>,
}

/// Answers are used in the order given; the last one given repeats.
#[derive(Clone, Default)]
pub struct Fake(Arc<Mutex<Inner>>);

impl Fake {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A raw reply: the status, a Retry-After, and the body exactly as given.
    pub fn raw(&self, call: Call, status: u16, retry_after: Option<u64>, body: &str) {
        self.lock().answers.entry(call).or_default().push(Resp {
            status,
            retry_after,
            body: body.to_string(),
        });
    }

    pub fn paper_ok(&self, call: Call, data: Value) {
        let body = json!({"ret_code": 0, "ret_msg": "success", "data": data});
        self.raw(call, 200, None, &body.to_string());
    }

    pub fn paper_page(&self, call: Call, data: Value, pagination: Value) {
        let body =
            json!({"ret_code": 0, "ret_msg": "success", "data": data, "pagination": pagination});
        self.raw(call, 200, None, &body.to_string());
    }

    pub fn live_ok(&self, call: Call, d: Value) {
        self.raw(call, 200, None, &json!({"s": "ok", "d": d}).to_string());
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.lock().seen.clone()
    }

    pub fn pause_next(&self) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (entered, enter_rx) = std::sync::mpsc::channel();
        let (rel_tx, release) = std::sync::mpsc::channel();
        self.lock().pause = Some(Pause { entered, release });
        (enter_rx, rel_tx)
    }

    pub fn paper(&self, key: Arc<PaperKey>) -> crate::paper::Client {
        crate::paper::Client::with(key, Arc::new(self.clone()), Arc::new(Pace::new()))
    }

    pub fn paper_paced(&self, key: Arc<PaperKey>, pace: Arc<Pace>) -> crate::paper::Client {
        crate::paper::Client::with(key, Arc::new(self.clone()), pace)
    }

    pub fn live(&self, key: Arc<LiveKey>) -> crate::live::Client {
        crate::live::Client::with(key, Arc::new(self.clone()), Arc::new(Pace::new()))
    }
}

impl Transport for Fake {
    fn get(
        &self,
        req: &Req,
        headers: &[(&'static str, zeroize::Zeroizing<String>)],
    ) -> Result<Resp, String> {
        let (pause, resp) = {
            let mut s = self.lock();
            let pause = s.pause.take();
            s.seen.push(Seen {
                call: req.call,
                path: req.path.clone(),
                query: req.query.clone(),
                header_names: headers.iter().map(|(n, _)| *n).collect(),
            });
            let q = s.answers.entry(req.call).or_default();
            let resp = match q.len() {
                0 => Err("the fake has no answer for this call".into()),
                1 => Ok(Resp {
                    status: q[0].status,
                    retry_after: q[0].retry_after,
                    body: q[0].body.clone(),
                }),
                _ => Ok(q.remove(0)),
            };
            (pause, resp)
        };
        if let Some(p) = pause {
            let _ = p.entered.send(());
            let _ = p.release.recv();
        }
        resp
    }
}

fn pem(seed: u8) -> String {
    use ed25519_dalek::pkcs8::EncodePrivateKey as _;
    ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
        .to_pkcs8_pem(Default::default())
        .expect("a test key")
        .to_string()
}

/// Test keys made from fixed seeds; never Jeszie's.
pub fn paper_key() -> Arc<PaperKey> {
    Arc::new(PaperKey::of("fake-paper-app-key", &pem(21)).expect("a test key"))
}

pub fn live_key() -> Arc<LiveKey> {
    live_key_with_id("fake-live-app-key")
}

pub fn live_key_with_id(id: &str) -> Arc<LiveKey> {
    Arc::new(LiveKey::of(id, &pem(22)).expect("a test key"))
}
