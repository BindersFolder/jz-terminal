pub mod calls;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod shapes;
pub mod spec;

#[cfg(all(feature = "fake", not(debug_assertions)))]
compile_error!(
    "the fake feature is for tests: a release build reaches NinjaTrader only through the network"
);

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use zeroize::Zeroizing;

const BASE: &str = "https://demo.tradovateapi.com/v1";
const TIMEOUT: Duration = Duration::from_secs(15);
const RENEW_BEFORE_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Call {
    AuthToken,
    RenewToken,
    Accounts,
    CashBalance,
    ContractFind,
    ContractSuggest,
    ProductFind,
    Positions,
    Orders,
    OrderItem,
    Fills,
    Place,
    Cancel,
}

impl Call {
    pub const ALL: [Call; 13] = [
        Call::AuthToken,
        Call::RenewToken,
        Call::Accounts,
        Call::CashBalance,
        Call::ContractFind,
        Call::ContractSuggest,
        Call::ProductFind,
        Call::Positions,
        Call::Orders,
        Call::OrderItem,
        Call::Fills,
        Call::Place,
        Call::Cancel,
    ];

    pub fn method(self) -> &'static str {
        match self {
            Call::AuthToken | Call::RenewToken | Call::CashBalance | Call::Place | Call::Cancel => {
                "POST"
            }
            _ => "GET",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Call::AuthToken => "/auth/accesstokenrequest",
            Call::RenewToken => "/auth/renewaccesstoken",
            Call::Accounts => "/account/list",
            Call::CashBalance => "/cashBalance/getcashbalancesnapshot",
            Call::ContractFind => "/contract/find",
            Call::ContractSuggest => "/contract/suggest",
            Call::ProductFind => "/product/find",
            Call::Positions => "/position/list",
            Call::Orders => "/order/list",
            Call::OrderItem => "/order/item",
            Call::Fills => "/fill/list",
            Call::Place => "/order/placeorder",
            Call::Cancel => "/order/cancelorder",
        }
    }

    fn matching_query_names(self, given: &[&str]) -> Option<&'static [&'static str]> {
        const EMPTY: &[&str] = &[];
        const NAME: &[&str] = &["name"];
        const SUGGEST: &[&str] = &["t"];
        const ID: &[&str] = &["id"];
        let allowed: &[&[&str]] = match self {
            Call::AuthToken
            | Call::RenewToken
            | Call::Accounts
            | Call::CashBalance
            | Call::Positions
            | Call::Orders
            | Call::Fills
            | Call::Place
            | Call::Cancel => &[EMPTY],
            Call::ContractFind | Call::ProductFind => &[NAME],
            Call::ContractSuggest => &[SUGGEST],
            Call::OrderItem => &[ID],
        };
        allowed.iter().copied().find(|q| *q == given)
    }

    /// Conservative per-call windows staying well under NinjaTrader's limits
    /// (5 auth/hr with 15 s back-off, 15 renew/hr, general REST throttling).
    fn pace(self) -> &'static [(Duration, usize)] {
        const S1: Duration = Duration::from_secs(1);
        const S15: Duration = Duration::from_secs(15);
        const M1: Duration = Duration::from_secs(60);
        const H1: Duration = Duration::from_secs(3600);
        match self {
            Call::AuthToken => &[(S15, 1), (H1, 4)],
            Call::RenewToken => &[(S15, 1), (H1, 12)],
            _ => &[(S1, 1), (M1, 30)],
        }
    }
}

fn plain_word(v: &str, max_len: usize) -> bool {
    !v.is_empty() && v.len() <= max_len && v.bytes().all(|b| b.is_ascii_graphic())
}

fn safe_text(v: &str, max_len: usize) -> bool {
    !v.is_empty()
        && v.len() <= max_len
        && v.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        && !v.trim().is_empty()
}

pub struct Credentials {
    name: Zeroizing<String>,
    password: Zeroizing<String>,
    cid: u64,
    sec: Zeroizing<String>,
    app_id: String,
    app_version: String,
    device_id: Zeroizing<String>,
    custom_tag50: Option<String>,
}

impl Credentials {
    pub fn new(
        name: &str,
        password: &str,
        cid: u64,
        sec: &str,
        device_id: &str,
    ) -> Result<Self, String> {
        if !plain_word(name, 128) || !plain_word(password, 256) {
            return Err("NinjaTrader username and password must both be given".into());
        }
        if cid == 0 || !plain_word(sec, 256) {
            return Err("NinjaTrader client id (cid) and secret (sec) must both be given".into());
        }
        if !plain_word(device_id, 64) {
            return Err("NinjaTrader device_id must be 1 to 64 printable ASCII characters".into());
        }
        Ok(Self {
            name: Zeroizing::new(name.to_string()),
            password: Zeroizing::new(password.to_string()),
            cid,
            sec: Zeroizing::new(sec.to_string()),
            app_id: "JZTerminal".into(),
            app_version: "1.0".into(),
            device_id: Zeroizing::new(device_id.to_string()),
            custom_tag50: None,
        })
    }

    pub fn with_app(mut self, app_id: &str, app_version: &str) -> Result<Self, String> {
        if !safe_text(app_id, 64) || !plain_word(app_version, 32) {
            return Err("NinjaTrader app_id and app_version must be short ASCII strings".into());
        }
        self.app_id = app_id.trim().to_string();
        self.app_version = app_version.to_string();
        Ok(self)
    }

    pub fn with_custom_tag50(mut self, tag: &str) -> Result<Self, String> {
        if !plain_word(tag, 64) {
            return Err("customTag50 must be 1 to 64 printable ASCII characters".into());
        }
        self.custom_tag50 = Some(tag.to_string());
        Ok(self)
    }

    pub fn custom_tag50(&self) -> Option<&str> {
        self.custom_tag50.as_deref()
    }

    fn auth_body(&self) -> Zeroizing<String> {
        Zeroizing::new(
            json!({
                "name": self.name.as_str(),
                "password": self.password.as_str(),
                "appId": self.app_id,
                "appVersion": self.app_version,
                "cid": self.cid,
                "sec": self.sec.as_str(),
                "deviceId": self.device_id.as_str(),
            })
            .to_string(),
        )
    }

    pub fn scrub(&self, text: &str, extra_secrets: &[&str]) -> String {
        let mut vals: Vec<(&str, &str)> = vec![
            (self.password.as_str(), "[password]"),
            (self.sec.as_str(), "[secret]"),
            (self.name.as_str(), "[user]"),
            (self.device_id.as_str(), "[device]"),
        ];
        for s in extra_secrets {
            if !s.is_empty() {
                vals.push((*s, "[token]"));
            }
        }
        vals.retain(|(v, _)| !v.is_empty());
        vals.sort_by_key(|(v, _)| std::cmp::Reverse(v.len()));
        let mut spans: Vec<(usize, usize, &str)> = Vec::new();
        for (v, label) in &vals {
            for (i, _) in text.match_indices(v) {
                spans.push((i, i + v.len(), label));
            }
        }
        spans.sort_by_key(|&(s, e, _)| (s, std::cmp::Reverse(e)));
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        let mut k = 0;
        while k < spans.len() {
            let (s, mut e, label) = spans[k];
            k += 1;
            while k < spans.len() && spans[k].0 < e {
                e = e.max(spans[k].1);
                k += 1;
            }
            out.push_str(&text[at..s]);
            out.push_str(label);
            at = e;
        }
        out.push_str(&text[at..]);
        out
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credentials([hidden])")
    }
}

pub struct Req {
    pub call: Call,
    pub query: Vec<(&'static str, String)>,
    pub body: Option<Zeroizing<String>>,
}

impl Req {
    pub fn method(&self) -> &'static str {
        self.call.method()
    }

    pub fn url(&self) -> String {
        let mut u = format!("{BASE}{}", self.call.path());
        for (i, (k, v)) in self.query.iter().enumerate() {
            u.push(if i == 0 { '?' } else { '&' });
            u.push_str(k);
            u.push('=');
            u.push_str(v);
        }
        u
    }
}

impl std::fmt::Debug for Req {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Req({} {})", self.method(), self.url())
    }
}

pub struct Headers(Vec<(&'static str, Zeroizing<String>)>);

impl Headers {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|(n, _)| *n).collect()
    }
}

impl std::fmt::Debug for Headers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Headers({})", self.names().join(", "))
    }
}

pub struct Resp {
    pub status: u16,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    NotSent(String),
    Lost(String),
}

impl Fail {
    pub fn words(&self) -> &str {
        match self {
            Fail::NotSent(w) | Fail::Lost(w) => w,
        }
    }
}

pub trait Transport: Send + Sync {
    fn call(&self, req: &Req, headers: &Headers) -> Result<Resp, Fail>;
}

fn plain_query_value(v: &str) -> bool {
    (1..=64).contains(&v.len())
        && !v.contains("..")
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b))
}

pub fn gate(method: &str, url: &str) -> Result<Call, String> {
    let Some(rest) = url.strip_prefix(BASE).filter(|r| r.starts_with('/')) else {
        return Err("only NinjaTrader's demo host".into());
    };
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    let Some(call) = Call::ALL.into_iter().find(|c| c.path() == path) else {
        return Err("not a path this crate asks".into());
    };
    if call.method() != method {
        return Err(format!("{method} {path} is not a call this crate makes"));
    }
    let names: Vec<&str> = match query {
        None => vec![],
        Some(q) => {
            let mut names = vec![];
            for kv in q.split('&') {
                let Some((k, v)) = kv.split_once('=') else {
                    return Err("not a plain query".into());
                };
                if !plain_query_value(v) {
                    return Err("not a plain query".into());
                }
                names.push(k);
            }
            names
        }
    };
    if call.matching_query_names(&names).is_none() {
        return Err("not this call's query".into());
    }
    Ok(call)
}

struct Pace {
    on: bool,
    seen: Mutex<HashMap<Call, VecDeque<Instant>>>,
}

impl Pace {
    fn new(on: bool) -> Self {
        Self {
            on,
            seen: Mutex::new(HashMap::new()),
        }
    }

    fn take(&self, call: Call, now: Instant) -> Result<(), String> {
        if !self.on {
            return Ok(());
        }
        let mut seen = self.seen.lock().expect("pace");
        let q = seen.entry(call).or_default();
        let max_win = call
            .pace()
            .iter()
            .map(|(w, _)| *w)
            .max()
            .unwrap_or(Duration::from_secs(60));
        while q.front().is_some_and(|t| now.duration_since(*t) >= max_win) {
            q.pop_front();
        }
        for (window, most) in call.pace() {
            let n = q
                .iter()
                .filter(|t| now.duration_since(**t) < *window)
                .count();
            if n >= *most {
                return Err(format!(
                    "{most} of this request to NinjaTrader within {} seconds already; nothing more was sent",
                    window.as_secs()
                ));
            }
        }
        q.push_back(now);
        Ok(())
    }
}

#[derive(Default)]
struct PenaltyState {
    captcha_locked: bool,
    cooldown_until: Option<Instant>,
    last_message: Option<String>,
}

const CAPTCHA_MSG: &str = "NinjaTrader requested CAPTCHA verification: automated requests stopped; wait ~1 hour or sign in via Web Trader";

impl PenaltyState {
    fn check(&self, now: Instant) -> Result<(), String> {
        if self.captcha_locked {
            return Err(CAPTCHA_MSG.into());
        }
        if let Some(until) = self.cooldown_until
            && now < until
        {
            let rem = until.duration_since(now).as_secs().max(1);
            return Err(match &self.last_message {
                Some(m) => format!("NinjaTrader rate-limit cooldown ({rem}s left): {m}"),
                None => format!("NinjaTrader rate-limit cooldown ({rem}s left)"),
            });
        }
        Ok(())
    }

    fn record(
        &mut self,
        p: &shapes::Penalty,
        scrubbed_message: Option<String>,
        now: Instant,
    ) -> String {
        self.last_message = scrubbed_message;
        if p.captcha {
            self.captcha_locked = true;
            return CAPTCHA_MSG.into();
        }
        self.cooldown_until = Some(now + Duration::from_secs(p.wait_secs));
        match &self.last_message {
            Some(m) => format!(
                "NinjaTrader rate limit (p-ticket): wait {}s before trying again: {m}",
                p.wait_secs
            ),
            None => format!(
                "NinjaTrader rate limit (p-ticket): wait {}s before trying again",
                p.wait_secs
            ),
        }
    }
}

struct Session {
    access_token: Zeroizing<String>,
    md_access_token: Option<Zeroizing<String>>,
    expires_at: DateTime<Utc>,
}

pub trait Clock: Send + Sync {
    fn now_instant(&self) -> Instant;
    fn now_utc(&self) -> DateTime<Utc>;
}

struct SystemClock;

impl Clock for SystemClock {
    fn now_instant(&self) -> Instant {
        Instant::now()
    }
    fn now_utc(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

type Spent = Arc<Mutex<HashSet<String>>>;

fn shared_spent() -> Spent {
    static S: OnceLock<Spent> = OnceLock::new();
    S.get_or_init(Default::default).clone()
}

fn shared_pace() -> Arc<Pace> {
    static P: OnceLock<Arc<Pace>> = OnceLock::new();
    P.get_or_init(|| Arc::new(Pace::new(true))).clone()
}

/// The single door every NinjaTrader Demo request passes through.
/// Holds at most one active session token (NinjaTrader caps users at 2).
pub struct Client {
    creds: Credentials,
    transport: Arc<dyn Transport>,
    pace: Arc<Pace>,
    clock: Arc<dyn Clock>,
    auth_lock: Mutex<()>,
    session: Mutex<Option<Session>>,
    penalty: Mutex<PenaltyState>,
    spent: Spent,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ninjatrader::Client(demo)")
    }
}

impl Client {
    pub fn new(creds: Credentials) -> Self {
        Self {
            creds,
            transport: Arc::new(Net),
            pace: shared_pace(),
            clock: Arc::new(SystemClock),
            auth_lock: Mutex::new(()),
            session: Mutex::new(None),
            penalty: Mutex::new(PenaltyState::default()),
            spent: shared_spent(),
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(creds: Credentials, transport: Arc<dyn Transport>) -> Self {
        Self {
            creds,
            transport,
            pace: Arc::new(Pace::new(false)),
            clock: Arc::new(SystemClock),
            auth_lock: Mutex::new(()),
            session: Mutex::new(None),
            penalty: Mutex::new(PenaltyState::default()),
            spent: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with_clock(
        creds: Credentials,
        transport: Arc<dyn Transport>,
        clock: Arc<dyn Clock>,
        paced: bool,
    ) -> Self {
        Self {
            creds,
            transport,
            pace: Arc::new(Pace::new(paced)),
            clock,
            auth_lock: Mutex::new(()),
            session: Mutex::new(None),
            penalty: Mutex::new(PenaltyState::default()),
            spent: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn captcha_locked(&self) -> bool {
        self.penalty.lock().expect("penalty").captcha_locked
    }

    pub fn clear_captcha_lock(&self) {
        let mut p = self.penalty.lock().expect("penalty");
        p.captcha_locked = false;
        p.cooldown_until = None;
    }

    pub(crate) fn creds(&self) -> &Credentials {
        &self.creds
    }

    pub(crate) fn spend_cl_ord_id(&self, cid: &str) -> bool {
        self.spent.lock().expect("spent").insert(cid.to_string())
    }

    pub(crate) fn scrub(&self, text: &str) -> String {
        let guard = self.session.lock().expect("session");
        let mut extra: Vec<&str> = Vec::new();
        if let Some(s) = guard.as_ref() {
            extra.push(s.access_token.as_str());
            if let Some(md) = &s.md_access_token {
                extra.push(md.as_str());
            }
        }
        self.creds.scrub(text, &extra)
    }

    pub(crate) fn said(&self, body: &str) -> String {
        shapes::clip(&self.scrub(&shapes::words_full(body)))
    }

    fn headers(bearer: Option<&str>, has_body: bool) -> Headers {
        let z = |s: &str| Zeroizing::new(s.to_string());
        let mut h = vec![("Accept", z("application/json"))];
        if has_body {
            h.push(("Content-Type", z("application/json")));
        }
        if let Some(tok) = bearer {
            h.push(("Authorization", Zeroizing::new(format!("Bearer {tok}"))));
        }
        Headers(h)
    }

    fn send_raw(
        &self,
        call: Call,
        query: &[(&str, &str)],
        body: Option<Zeroizing<String>>,
        bearer: Option<&str>,
    ) -> Result<Resp, Fail> {
        let now = self.clock.now_instant();
        self.penalty
            .lock()
            .expect("penalty")
            .check(now)
            .map_err(|w| Fail::NotSent(self.scrub(&w)))?;

        let names: Vec<&str> = query.iter().map(|(k, _)| *k).collect();
        let Some(canonical) = call.matching_query_names(&names) else {
            return Err(Fail::NotSent("not this call's query".into()));
        };
        let needs_body = matches!(
            call,
            Call::AuthToken | Call::CashBalance | Call::Place | Call::Cancel
        );
        if needs_body && body.is_none() {
            return Err(Fail::NotSent("this POST call requires a JSON body".into()));
        }
        if !needs_body && body.is_some() && call != Call::RenewToken {
            return Err(Fail::NotSent("a body goes with a POST only".into()));
        }

        let req = Req {
            call,
            query: canonical
                .iter()
                .zip(query)
                .map(|(n, (_, v))| (*n, v.to_string()))
                .collect(),
            body,
        };
        gate(req.method(), &req.url()).map_err(Fail::NotSent)?;
        self.pace.take(call, now).map_err(Fail::NotSent)?;

        let headers = Self::headers(bearer, req.body.is_some());
        let resp = self.transport.call(&req, &headers).map_err(|f| match f {
            Fail::NotSent(w) => Fail::NotSent(self.scrub(&w)),
            Fail::Lost(w) => Fail::Lost(self.scrub(&w)),
        })?;

        if (resp.status == 200 || resp.status == 429)
            && let Ok(v) = serde_json::from_str::<Value>(&resp.body)
            && let Some(p) = shapes::penalty(&v)
        {
            let scrubbed_msg = p.message.as_deref().map(|m| self.scrub(m));
            let msg = self.penalty.lock().expect("penalty").record(
                &p,
                scrubbed_msg,
                self.clock.now_instant(),
            );
            // For order placement, a 200/429 penalty means NinjaTrader
            // refused to process the request; return NotSent so callers know
            // the penalty tripped cleanly.
            return Err(Fail::NotSent(self.scrub(&msg)));
        }

        Ok(resp)
    }

    fn session_token_state(&self) -> Option<(Zeroizing<String>, bool)> {
        let now_utc = self.clock.now_utc();
        let g = self.session.lock().expect("session");
        g.as_ref().map(|s| {
            let secs_left = (s.expires_at - now_utc).num_seconds();
            if secs_left > RENEW_BEFORE_SECS {
                (s.access_token.clone(), false)
            } else if secs_left > 0 {
                (s.access_token.clone(), true)
            } else {
                (Zeroizing::new(String::new()), false)
            }
        })
    }

    fn clear_session_if_matches(&self, failed_token: &str) {
        let mut g = self.session.lock().expect("session");
        if g.as_ref()
            .is_some_and(|s| s.access_token.as_str() == failed_token)
        {
            *g = None;
        }
    }

    pub(crate) fn ensure_token(&self) -> Result<Zeroizing<String>, Fail> {
        if let Some((tok, false)) = self.session_token_state()
            && !tok.is_empty()
        {
            return Ok(tok);
        }

        let _auth_guard = self.auth_lock.lock().expect("auth_lock");
        let existing = self.session_token_state();

        if let Some((tok, needs_renew)) = existing
            && !tok.is_empty()
        {
            if !needs_renew {
                return Ok(tok);
            }
            match self.send_raw(Call::RenewToken, &[], None, Some(tok.as_str())) {
                Ok(r) if (200..300).contains(&r.status) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&r.body)
                        && let Ok(tr) = shapes::token(&v)
                    {
                        let out = tr.access_token.clone();
                        *self.session.lock().expect("session") = Some(Session {
                            access_token: tr.access_token,
                            md_access_token: tr.md_access_token,
                            expires_at: tr.expires_at,
                        });
                        return Ok(out);
                    }
                    return Ok(tok);
                }
                Ok(r) if r.status == 401 => {
                    self.clear_session_if_matches(tok.as_str());
                }
                Err(Fail::NotSent(w)) if w.contains("CAPTCHA") || w.contains("p-ticket") => {
                    return Err(Fail::NotSent(w));
                }
                _ => {
                    return Ok(tok);
                }
            }
        }

        let resp = self.send_raw(Call::AuthToken, &[], Some(self.creds.auth_body()), None)?;
        if !(200..300).contains(&resp.status) {
            return Err(Fail::NotSent(format!(
                "NinjaTrader login answered {}: {}",
                resp.status,
                self.said(&resp.body)
            )));
        }
        let v: Value = serde_json::from_str(&resp.body)
            .map_err(|_| Fail::NotSent("NinjaTrader login answer was not JSON".into()))?;
        let tr = shapes::token(&v).map_err(|e| Fail::NotSent(self.scrub(&e)))?;
        let out = tr.access_token.clone();
        *self.session.lock().expect("session") = Some(Session {
            access_token: tr.access_token,
            md_access_token: tr.md_access_token,
            expires_at: tr.expires_at,
        });
        Ok(out)
    }

    pub(crate) fn send(
        &self,
        call: Call,
        query: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<Resp, Fail> {
        let tok = self.ensure_token()?;
        self.send_raw(call, query, body.map(Zeroizing::new), Some(tok.as_str()))
    }
}

pub fn may_reach(test_build: bool, exe: Option<&str>) -> bool {
    !test_build && exe == Some("station")
}

fn this_build_may_reach() -> bool {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    let name = NAME.get_or_init(|| {
        std::env::current_exe()
            .ok()?
            .file_stem()?
            .to_str()
            .map(str::to_string)
    });
    may_reach(cfg!(any(test, debug_assertions)), name.as_deref())
}

struct Net;

impl Transport for Net {
    fn call(&self, req: &Req, headers: &Headers) -> Result<Resp, Fail> {
        let url = req.url();
        gate(req.method(), &url).map_err(Fail::NotSent)?;
        if !this_build_may_reach() {
            return Err(Fail::NotSent(
                "this build does not reach NinjaTrader".into(),
            ));
        }
        let agent = ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build();
        let mut r = agent.request(req.method(), &url);
        for (n, v) in &headers.0 {
            r = r.set(n, v.as_str());
        }
        let out = match &req.body {
            Some(b) => r.send_string(b.as_str()),
            None => r.call(),
        };
        let resp = match out {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(match t.kind() {
                    ureq::ErrorKind::Dns => {
                        Fail::NotSent("NinjaTrader's address could not be looked up".into())
                    }
                    ureq::ErrorKind::ConnectionFailed => {
                        Fail::NotSent("no connection to NinjaTrader".into())
                    }
                    ureq::ErrorKind::Io => {
                        Fail::Lost("the connection to NinjaTrader broke or timed out".into())
                    }
                    _ => Fail::Lost("the request to NinjaTrader failed".into()),
                });
            }
        };
        let status = resp.status();
        let body = resp
            .into_string()
            .map_err(|_| Fail::Lost("NinjaTrader's answer could not be read".into()))?;
        Ok(Resp { status, body })
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub struct FakeClock {
        pub inst: Mutex<Instant>,
        pub utc: Mutex<DateTime<Utc>>,
    }

    impl FakeClock {
        pub fn new() -> Self {
            Self {
                inst: Mutex::new(Instant::now()),
                utc: Mutex::new(
                    DateTime::parse_from_rfc3339("2026-12-06T14:00:00Z")
                        .unwrap()
                        .with_timezone(&Utc),
                ),
            }
        }

        pub fn advance(&self, d: Duration) {
            *self.inst.lock().unwrap() += d;
            *self.utc.lock().unwrap() += chrono::Duration::from_std(d).unwrap();
        }
    }

    impl Clock for FakeClock {
        fn now_instant(&self) -> Instant {
            *self.inst.lock().unwrap()
        }
        fn now_utc(&self) -> DateTime<Utc> {
            *self.utc.lock().unwrap()
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Seen {
        pub method: String,
        pub url: String,
        pub body: Option<String>,
        pub had_bearer: bool,
    }

    type AnswerQueue = HashMap<String, VecDeque<Result<(u16, String), Fail>>>;

    #[derive(Default)]
    pub struct Canned {
        answers: Mutex<AnswerQueue>,
        pub sent: Mutex<Vec<Seen>>,
    }

    impl Canned {
        pub fn push(&self, call: Call, status: u16, body: &str) {
            self.answers
                .lock()
                .unwrap()
                .entry(call.path().into())
                .or_default()
                .push_back(Ok((status, body.to_string())));
        }

        pub fn push_fail(&self, call: Call, f: Fail) {
            self.answers
                .lock()
                .unwrap()
                .entry(call.path().into())
                .or_default()
                .push_back(Err(f));
        }

        pub fn count(&self, call: Call) -> usize {
            self.sent
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.url.contains(call.path()))
                .count()
        }
    }

    impl Transport for Canned {
        fn call(&self, req: &Req, headers: &Headers) -> Result<Resp, Fail> {
            let body = if req.call == Call::AuthToken {
                Some("[auth redacted]".into())
            } else {
                req.body.as_ref().map(|b| b.as_str().to_string())
            };
            self.sent.lock().unwrap().push(Seen {
                method: req.method().into(),
                url: req.url(),
                body,
                had_bearer: headers.get("Authorization").is_some(),
            });
            let mut map = self.answers.lock().unwrap();
            let q = map.get_mut(req.call.path());
            match q.and_then(VecDeque::pop_front) {
                Some(Ok((status, body))) => Ok(Resp { status, body }),
                Some(Err(f)) => Err(f),
                None => Ok(Resp {
                    status: 404,
                    body: r#"{"errorText":"not found"}"#.into(),
                }),
            }
        }
    }

    pub const USER: &str = "DEMOUSER01";
    pub const PASS: &str = "SUPERPASS-9999";
    pub const SEC: &str = "SECRETKEY-abcdef-0001";
    pub const DEVICE: &str = "dev-uuid-0001";

    pub fn creds() -> Credentials {
        Credentials::new(USER, PASS, 1234, SEC, DEVICE).unwrap()
    }

    pub fn token_json(exp: &str, tok: &str) -> String {
        json!({
            "accessToken": tok,
            "mdAccessToken": format!("MD-{tok}"),
            "expirationTime": exp,
            "userId": 77,
            "userStatus": "Active"
        })
        .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testing::{Canned, DEVICE, FakeClock, PASS, SEC, USER, creds, token_json};

    fn live_host() -> String {
        BASE.replace("demo.", "live.")
    }

    fn md_demo_host() -> String {
        BASE.replace("demo.", "md-demo.")
    }

    #[test]
    fn only_demo_rest_calls_pass_the_gate() {
        let ok = [
            ("POST", format!("{BASE}/auth/accesstokenrequest")),
            ("POST", format!("{BASE}/auth/renewaccesstoken")),
            ("GET", format!("{BASE}/account/list")),
            ("POST", format!("{BASE}/cashBalance/getcashbalancesnapshot")),
            ("GET", format!("{BASE}/contract/find?name=NESZ6")),
            ("GET", format!("{BASE}/contract/suggest?t=NES")),
            ("GET", format!("{BASE}/product/find?name=NES")),
            ("GET", format!("{BASE}/position/list")),
            ("GET", format!("{BASE}/order/list")),
            ("GET", format!("{BASE}/order/item?id=501")),
            ("GET", format!("{BASE}/fill/list")),
            ("POST", format!("{BASE}/order/placeorder")),
            ("POST", format!("{BASE}/order/cancelorder")),
        ];
        for (m, u) in &ok {
            assert!(gate(m, u).is_ok(), "{m} {u}");
        }

        let bad = [
            ("GET", format!("{}/account/list", live_host())),
            ("POST", format!("{}/order/placeorder", live_host())),
            ("GET", format!("{}/account/list", md_demo_host())),
            (
                "GET",
                format!("{}/account/list", BASE.replacen("https", "http", 1)),
            ),
            ("GET", format!("{BASE}.example.com/account/list")),
            ("POST", format!("{BASE}/order/liquidateposition")),
            ("GET", format!("{BASE}/order/placeorder")),
            ("POST", format!("{BASE}/account/list")),
            ("GET", format!("{BASE}/contract/find")),
            ("GET", format!("{BASE}/contract/find?name=../x")),
            ("GET", format!("{BASE}/account/list?extra=1")),
        ];
        for (m, u) in &bad {
            assert!(gate(m, u).is_err(), "{m} {u}");
        }
    }

    #[test]
    fn crate_names_only_the_demo_rest_host() {
        assert!(BASE.starts_with("https://demo."));
        let domain = BASE
            .strip_prefix("https://demo.")
            .unwrap()
            .strip_suffix("/v1")
            .unwrap();
        let allowed = BASE.strip_suffix("/v1").unwrap().to_lowercase();
        let ws = ["ws", "s:"].concat();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut seen = 0;
        for f in ["Cargo.toml", "src"] {
            let p = dir.join(f);
            let files: Vec<_> = if p.is_dir() {
                std::fs::read_dir(&p)
                    .unwrap()
                    .flatten()
                    .map(|e| e.path())
                    .collect()
            } else {
                vec![p]
            };
            for f in files {
                let text = std::fs::read_to_string(&f).unwrap().to_lowercase();
                seen += 1;
                assert!(!text.contains(&ws), "{} names a websocket", f.display());
                for (i, _) in text.match_indices(domain) {
                    assert!(
                        text[..i + domain.len()].ends_with(&allowed),
                        "{} names a non-demo NinjaTrader/Tradovate host",
                        f.display()
                    );
                }
            }
        }
        assert!(seen >= 4, "{seen}");
    }

    #[test]
    fn credentials_and_tokens_never_leak() {
        let k = creds();
        let dbg = format!("{k:?}");
        assert!(!dbg.contains(USER));
        assert!(!dbg.contains(PASS));
        assert!(!dbg.contains(SEC));
        assert!(!dbg.contains(DEVICE));

        let scrubbed = k.scrub(
            &format!("err {USER} {PASS} {SEC} {DEVICE} TOK-123"),
            &["TOK-123"],
        );
        assert_eq!(scrubbed, "err [user] [password] [secret] [device] [token]");
        assert!(Credentials::new("", "p", 1, "s", "d").is_err());
        assert!(Credentials::new("u", "p", 0, "s", "d").is_err());
        assert!(Credentials::new("u", "p", 1, "s", "bad id").is_err());
    }

    #[test]
    fn error_echoing_device_id_is_scrubbed() {
        let clock = Arc::new(FakeClock::new());
        let canned = Arc::new(Canned::default());
        canned.push(
            Call::AuthToken,
            403,
            &format!(r#"{{"errorText":"unknown deviceId {DEVICE} for {USER}"}}"#),
        );
        let c = Client::with_clock(creds(), canned, clock, false);
        let err = c.accounts().unwrap_err();
        assert!(!err.contains(DEVICE), "{err}");
        assert!(!err.contains(USER), "{err}");
        assert!(err.contains("[device]"), "{err}");
    }

    #[test]
    fn token_reuses_then_renews_before_expiry() {
        let clock = Arc::new(FakeClock::new());
        let canned = Arc::new(Canned::default());
        canned.push(
            Call::AuthToken,
            200,
            &token_json("2026-12-06T15:20:00Z", "TOK-1"),
        );
        canned.push(
            Call::RenewToken,
            200,
            &token_json("2026-12-06T16:30:00Z", "TOK-2"),
        );
        let c = Client::with_clock(creds(), canned.clone(), clock.clone(), true);

        assert_eq!(c.ensure_token().unwrap().as_str(), "TOK-1");
        assert_eq!(canned.count(Call::AuthToken), 1);

        clock.advance(Duration::from_secs(30 * 60));
        assert_eq!(c.ensure_token().unwrap().as_str(), "TOK-1");
        assert_eq!(canned.count(Call::AuthToken), 1);
        assert_eq!(canned.count(Call::RenewToken), 0);

        clock.advance(Duration::from_secs(40 * 60));
        assert_eq!(c.ensure_token().unwrap().as_str(), "TOK-2");
        assert_eq!(canned.count(Call::AuthToken), 1);
        assert_eq!(canned.count(Call::RenewToken), 1);
    }

    #[test]
    fn overlapping_token_renewals_are_serialized_and_stale_clear_preserves_newer_session() {
        use std::sync::Barrier;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct DelayedRenew {
            auth_calls: AtomicUsize,
            renew_calls: AtomicUsize,
        }

        impl Transport for DelayedRenew {
            fn call(&self, req: &Req, headers: &Headers) -> Result<Resp, Fail> {
                match req.call {
                    Call::AuthToken => {
                        self.auth_calls.fetch_add(1, Ordering::SeqCst);
                        Ok(Resp {
                            status: 200,
                            body: token_json("2026-12-06T15:20:00Z", "TOK-OLD"),
                        })
                    }
                    Call::RenewToken => {
                        let n = self.renew_calls.fetch_add(1, Ordering::SeqCst);
                        assert_eq!(headers.get("Authorization"), Some("Bearer TOK-OLD"));
                        std::thread::sleep(Duration::from_millis(60));
                        if n == 0 {
                            Ok(Resp {
                                status: 200,
                                body: token_json("2026-12-06T16:40:00Z", "TOK-NEW"),
                            })
                        } else {
                            Ok(Resp {
                                status: 401,
                                body: r#"{"errorText":"token superseded"}"#.into(),
                            })
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }

        let clock = Arc::new(FakeClock::new());
        let transport = Arc::new(DelayedRenew {
            auth_calls: AtomicUsize::new(0),
            renew_calls: AtomicUsize::new(0),
        });
        let client = Arc::new(Client::with_clock(
            creds(),
            transport.clone(),
            clock.clone(),
            false,
        ));

        assert_eq!(client.ensure_token().unwrap().as_str(), "TOK-OLD");
        clock.advance(Duration::from_secs(70 * 60));

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let c = client.clone();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                c.ensure_token().unwrap().as_str().to_string()
            }));
        }
        let mut results: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        results.sort();
        assert_eq!(results, vec!["TOK-NEW", "TOK-NEW"]);
        assert_eq!(transport.auth_calls.load(Ordering::SeqCst), 1);
        assert_eq!(transport.renew_calls.load(Ordering::SeqCst), 1);

        client.clear_session_if_matches("TOK-OLD");
        assert_eq!(client.ensure_token().unwrap().as_str(), "TOK-NEW");
        assert_eq!(transport.auth_calls.load(Ordering::SeqCst), 1);

        client.clear_session_if_matches("TOK-NEW");
        assert!(client.session.lock().unwrap().is_none());
    }

    #[test]
    fn penalty_ticket_enforces_cooldown_and_captcha_halts_all_calls() {
        let clock = Arc::new(FakeClock::new());
        let canned = Arc::new(Canned::default());
        canned.push(
            Call::AuthToken,
            200,
            r#"{"p-ticket":"t1","p-time":30,"p-message":"slow down"}"#,
        );
        canned.push(
            Call::AuthToken,
            200,
            r#"{"p-ticket":"t2","p-time":60,"p-captcha":true}"#,
        );
        let c = Client::with_clock(creds(), canned.clone(), clock.clone(), false);

        let err = c.ensure_token().unwrap_err();
        assert!(err.words().contains("wait 30s"), "{err:?}");
        assert_eq!(canned.count(Call::AuthToken), 1);

        clock.advance(Duration::from_secs(10));
        let err2 = c.ensure_token().unwrap_err();
        assert!(err2.words().contains("cooldown"), "{err2:?}");
        assert_eq!(canned.count(Call::AuthToken), 1);

        clock.advance(Duration::from_secs(25));
        let err3 = c.ensure_token().unwrap_err();
        assert!(err3.words().contains("CAPTCHA"), "{err3:?}");
        assert!(c.captcha_locked());
        assert_eq!(canned.count(Call::AuthToken), 2);

        clock.advance(Duration::from_secs(7200));
        let err4 = c.ensure_token().unwrap_err();
        assert!(err4.words().contains("CAPTCHA"), "{err4:?}");
        assert_eq!(canned.count(Call::AuthToken), 2);

        c.clear_captcha_lock();
        assert!(!c.captcha_locked());
    }

    #[test]
    fn penalty_cooldown_scrubs_secrets_on_both_first_and_second_errors() {
        let clock = Arc::new(FakeClock::new());
        let canned = Arc::new(Canned::default());
        let tok = "TOK-PENALTY-SECRET-99";
        canned.push(
            Call::AuthToken,
            200,
            &token_json("2026-12-06T16:00:00Z", tok),
        );
        let leaky = json!({
            "p-ticket": "t-leak",
            "p-time": 45,
            "p-message": format!("rate limit for {USER} {PASS} {SEC} {tok}")
        })
        .to_string();
        canned.push(Call::Accounts, 200, &leaky);
        let c = Client::with_clock(creds(), canned.clone(), clock.clone(), false);

        let err1 = c.accounts().unwrap_err();
        clock.advance(Duration::from_secs(5));
        let err2 = c.accounts().unwrap_err();
        assert_eq!(canned.count(Call::Accounts), 1);

        for err in [&err1, &err2] {
            assert!(!err.contains(USER), "{err}");
            assert!(!err.contains(PASS), "{err}");
            assert!(!err.contains(SEC), "{err}");
            assert!(!err.contains(tok), "{err}");
            assert!(err.contains("[user]"), "{err}");
            assert!(err.contains("[password]"), "{err}");
            assert!(err.contains("[secret]"), "{err}");
            assert!(err.contains("[token]"), "{err}");
        }
        assert!(err2.contains("cooldown"), "{err2}");
    }

    #[test]
    fn http_429_penalty_and_captcha_halt_calls_and_scrub_secrets() {
        let clock = Arc::new(FakeClock::new());
        let canned = Arc::new(Canned::default());
        let tok = "TOK-429-SECRET";
        canned.push(
            Call::AuthToken,
            200,
            &token_json("2026-12-06T16:00:00Z", tok),
        );
        canned.push(
            Call::Accounts,
            429,
            &json!({
                "p-ticket": "t-429",
                "p-time": 20,
                "p-message": format!("429 limit hit for {USER} {DEVICE} {tok}")
            })
            .to_string(),
        );
        canned.push(
            Call::Accounts,
            429,
            r#"{"p-ticket":"t-429-cap","p-time":60,"p-captcha":true,"p-message":"captcha required"}"#,
        );
        let c = Client::with_clock(creds(), canned.clone(), clock.clone(), false);

        let err1 = c.accounts().unwrap_err();
        assert!(err1.contains("wait 20s"), "{err1}");
        assert!(!err1.contains(USER), "{err1}");
        assert!(!err1.contains(DEVICE), "{err1}");
        assert!(!err1.contains(tok), "{err1}");
        assert_eq!(canned.count(Call::Accounts), 1);

        clock.advance(Duration::from_secs(5));
        let err2 = c.accounts().unwrap_err();
        assert!(err2.contains("cooldown"), "{err2}");
        assert!(!err2.contains(USER), "{err2}");
        assert!(!err2.contains(DEVICE), "{err2}");
        assert!(!err2.contains(tok), "{err2}");
        assert_eq!(canned.count(Call::Accounts), 1);

        clock.advance(Duration::from_secs(20));
        let err3 = c.accounts().unwrap_err();
        assert!(err3.contains("CAPTCHA"), "{err3}");
        assert!(c.captcha_locked());
        assert_eq!(canned.count(Call::Accounts), 2);

        let err4 = c.positions().unwrap_err();
        assert!(err4.contains("CAPTCHA"), "{err4}");
        assert_eq!(canned.count(Call::Positions), 0);
    }

    #[test]
    fn pacer_enforces_auth_and_general_windows() {
        let p = Pace::new(true);
        let t = Instant::now();
        for i in 0..4 {
            p.take(Call::AuthToken, t + Duration::from_secs(20 * i))
                .unwrap();
        }
        assert!(
            p.take(Call::AuthToken, t + Duration::from_secs(100))
                .is_err()
        );
        assert!(
            p.take(Call::AuthToken, t + Duration::from_secs(3605))
                .is_ok()
        );
    }

    #[test]
    fn only_service_release_build_reaches_ninjatrader() {
        assert!(may_reach(false, Some("station")));
        assert!(!may_reach(true, Some("station")));
        assert!(!may_reach(false, Some("ninjatrader-1234")));
        assert!(!may_reach(false, None));
        let r = Req {
            call: Call::Accounts,
            query: vec![],
            body: None,
        };
        let h = Client::headers(None, false);
        assert_eq!(
            Net.call(&r, &h).err(),
            Some(Fail::NotSent(
                "this build does not reach NinjaTrader".into()
            ))
        );
    }
}
