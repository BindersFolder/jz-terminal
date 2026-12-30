use std::collections::HashMap;
use std::sync::Mutex;

use crate::{Req, Resp, Transport};

pub type Sent = (String, String, String, Vec<(String, String)>);

#[derive(Clone)]
enum Answer {
    Got(u16, String, Option<String>),
    Lost(String),
}

#[derive(Default)]
pub struct Fake {
    answers: Mutex<HashMap<String, Answer>>,
    pub sent: Mutex<Vec<Sent>>,
    pub bodies: Mutex<Vec<(String, String, String)>>,
    slow: Mutex<HashMap<String, std::time::Duration>>,
    once: Mutex<HashMap<String, std::collections::VecDeque<Answer>>>,
    meanwhile: Mutex<HashMap<String, Box<dyn FnOnce() + Send>>>,
}

impl Fake {
    pub fn answer(&self, path: &str, status: u16, body: &str) {
        self.answers.lock().unwrap().insert(
            path.to_string(),
            Answer::Got(status, body.to_string(), None),
        );
    }

    pub fn answer_to(
        &self,
        method: &str,
        path: &str,
        status: u16,
        body: &str,
        location: Option<&str>,
    ) {
        self.answers.lock().unwrap().insert(
            format!("{method} {path}"),
            Answer::Got(status, body.to_string(), location.map(str::to_string)),
        );
    }

    pub fn answer_once(&self, method: &str, path: &str, status: u16, body: &str) {
        self.once
            .lock()
            .unwrap()
            .entry(format!("{method} {path}"))
            .or_default()
            .push_back(Answer::Got(status, body.to_string(), None));
    }

    pub fn lose(&self, method: &str, path: &str, why: &str) {
        self.answers
            .lock()
            .unwrap()
            .insert(format!("{method} {path}"), Answer::Lost(why.to_string()));
    }

    pub fn slow(&self, method: &str, path: &str, after: std::time::Duration) {
        self.slow
            .lock()
            .unwrap()
            .insert(format!("{method} {path}"), after);
    }

    pub fn meanwhile(&self, method: &str, path: &str, f: impl FnOnce() + Send + 'static) {
        self.meanwhile
            .lock()
            .unwrap()
            .insert(format!("{method} {path}"), Box::new(f));
    }

    pub fn count(&self) -> usize {
        self.sent.lock().unwrap().len()
    }

    pub fn count_of(&self, method: &str, part: &str) -> usize {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, u, ..)| m == method && u.contains(part))
            .count()
    }

    pub fn full() -> Self {
        let f = Self::default();
        f.answer(
            crate::TOKEN_PATH,
            200,
            r#"{"expires_in":1800,"token_type":"Bearer","scope":"api","refresh_token":"REFRESH-TOKEN-VALUE-0001","access_token":"ACCESS-TOKEN-VALUE-0001","id_token":"ID-TOKEN-VALUE-0001"}"#,
        );
        f.answer(
            crate::ACCOUNT_NUMBERS_PATH,
            200,
            r#"[{"accountNumber":"11112222","hashValue":"HASHVALUE0123456789ABCDEF0123456789ABCDEF"},{"accountNumber":"33334444","hashValue":"HASHVALUE2"}]"#,
        );
        f.answer(
            "/trader/v1/accounts/HASHVALUE0123456789ABCDEF0123456789ABCDEF",
            200,
            r#"{"securitiesAccount":{"type":"MARGIN","accountNumber":"11112222","currentBalances":{"liquidationValue":98765.43,"cashBalance":1234.5},"positions":[{"longQuantity":10.0,"instrument":{"symbol":"GLDM","cusip":"98149E303"},"marketValue":715.0},{"longQuantity":3.0,"instrument":{"symbol":"SPY"},"marketValue":1800.0}]}}"#,
        );
        f.answer(
            crate::QUOTES_PATH,
            200,
            r#"{"SPY":{"assetMainType":"EQUITY","symbol":"SPY","realtime":true,"quote":{"lastPrice":601.25,"quoteTime":1764612345678,"bidPrice":601.2}}}"#,
        );
        f.answer(
            crate::PRICE_HISTORY_PATH,
            200,
            r#"{"symbol":"SPY","empty":false,"candles":[{"open":1.0,"high":2.0,"low":0.5,"close":1.5,"volume":100,"datetime":1764612345000},{"open":1.0,"high":2.0,"low":0.5,"close":1.5,"volume":100,"datetime":1764698745000}]}"#,
        );
        f.answer(
            crate::USER_PREFERENCE_PATH,
            200,
            r#"{"streamerInfo":[{"streamerSocketUrl":"wss://streamer-api.schwab.com/ws","schwabClientCustomerId":"CUST-ID-0001","schwabClientCorrelId":"CORREL-ID-0001","schwabClientChannel":"N9","schwabClientFunctionId":"APIAPP"}]}"#,
        );
        f
    }
}

impl Transport for Fake {
    fn call(&self, req: &Req) -> Result<Resp, String> {
        let form = req
            .form
            .as_ref()
            .map(|f| f.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
            .unwrap_or_default();
        self.sent.lock().unwrap().push((
            req.method.to_string(),
            req.url.clone(),
            req.authorization.clone(),
            form,
        ));
        if let Some(j) = &req.json {
            self.bodies
                .lock()
                .unwrap()
                .push((req.method.to_string(), req.url.clone(), j.clone()));
        }
        let path = req
            .url
            .strip_prefix(crate::BASE)
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("");
        let late = self
            .slow
            .lock()
            .unwrap()
            .get(&format!("{} {path}", req.method))
            .copied();
        if let Some(d) = late {
            std::thread::sleep(d);
        }
        let meanwhile = self
            .meanwhile
            .lock()
            .unwrap()
            .remove(&format!("{} {path}", req.method));
        if let Some(f) = meanwhile {
            f();
        }
        let first = self
            .once
            .lock()
            .unwrap()
            .get_mut(&format!("{} {path}", req.method))
            .and_then(|q| q.pop_front());
        let answers = self.answers.lock().unwrap();
        let got = first.or_else(|| {
            answers
                .get(&format!("{} {path}", req.method))
                .or_else(|| answers.get(path))
                .cloned()
        });
        match got {
            Some(Answer::Got(s, b, location)) => Ok(Resp {
                status: s,
                body: b,
                location,
            }),
            Some(Answer::Lost(why)) => Err(why),
            None => Ok(Resp {
                status: 404,
                body: r#"{"errors":[{"status":"404","title":"Not Found"}]}"#.into(),
                location: None,
            }),
        }
    }
}
