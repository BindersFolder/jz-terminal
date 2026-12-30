use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use engine::OrderPort;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use store::SigninKey;

use crate::proof::{Proof, action, prove};
use crate::webauthn::{self, Assertion, Rp, b64, unb64};
use crate::{Answer, ApiError, App, BY, auth};

pub const MAX_KEYS: usize = 10;
pub const CHALLENGE_FOR: Duration = Duration::from_secs(60);
const MAX_PENDING: usize = 32;
pub const PENDING_COOKIE: &str = "station_signin";
pub const LOGIN: &str = "login";
pub const ENROLL: &str = "keys_add";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    SignIn,
    Approve,
    Enroll,
}

impl Purpose {
    pub fn word(self) -> &'static str {
        match self {
            Purpose::SignIn => "signin",
            Purpose::Approve => "approve",
            Purpose::Enroll => "enroll",
        }
    }
}

#[derive(Debug, Clone)]
struct Pending {
    purpose: Purpose,
    bound: String,
    action: String,
    made: Instant,
    name: String,
    app: bool,
}

#[derive(Debug, Default)]
pub struct Challenges(Mutex<HashMap<String, Pending>>);

impl Challenges {
    fn make(&self, purpose: Purpose, bound: &str, action: &str, name: &str, app: bool) -> String {
        let mut raw = [0u8; 32];
        getrandom::getrandom(&mut raw).expect("system random source");
        let c = b64(&raw);
        let mut m = self.0.lock().unwrap_or_else(|p| p.into_inner());
        m.retain(|_, p| p.made.elapsed() < CHALLENGE_FOR);
        while m.len() >= MAX_PENDING {
            let oldest = m
                .iter()
                .min_by_key(|(_, p)| p.made)
                .map(|(k, _)| k.clone())
                .expect("not empty");
            m.remove(&oldest);
        }
        m.insert(
            c.clone(),
            Pending {
                purpose,
                bound: bound.into(),
                action: action.into(),
                made: Instant::now(),
                name: name.into(),
                app,
            },
        );
        c
    }

    fn take(&self, c: &str) -> Option<Pending> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(c)
    }

    #[cfg(test)]
    fn age(&self, c: &str, by: Duration) {
        if let Some(p) = self.0.lock().unwrap().get_mut(c) {
            p.made -= by;
        }
    }

    pub(crate) fn age_all(&self, by: Duration) {
        for p in self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values_mut()
        {
            p.made = p.made.checked_sub(by).unwrap_or(p.made);
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tap {
    id: String,
    #[serde(default)]
    client_data: Option<String>,
    #[serde(default)]
    auth_data: Option<String>,
    signature: String,
    #[serde(default)]
    user_handle: Option<String>,
    #[serde(default)]
    challenge: Option<String>,
}

pub fn handle(bound: &str) -> String {
    let h = Sha256::digest(format!("jzt-session\n{bound}").as_bytes());
    b64(&h[..16])
}

fn sha_hex(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

fn row_text(k: &SigninKey) -> String {
    format!(
        "signin_key\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        k.cred_id,
        k.kind,
        k.name,
        k.public_key,
        k.alg,
        k.verified_at_add as u8,
        k.touch_ok_signin as u8,
        k.touch_ok_approve as u8,
        k.added_at
    )
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> crate::Inner<P, M> {
    pub(crate) fn rp(&self) -> Option<Rp> {
        Rp::from_address(&self.https_address)
    }

    #[doc(hidden)]
    pub fn add_made_up_key(
        &self,
        name: &str,
        kind: &str,
        seed: u8,
        used: bool,
    ) -> anyhow::Result<()> {
        use p256::elliptic_curve::sec1::ToEncodedPoint as _;
        let point = p256::SecretKey::from_bytes(&[seed; 32].into())?
            .public_key()
            .to_encoded_point(false)
            .as_bytes()
            .to_vec();
        let mut k = SigninKey {
            id: 0,
            cred_id: b64(&Sha256::digest(&point)),
            kind: kind.into(),
            name: name.into(),
            public_key: b64(&point),
            alg: webauthn::ES256,
            sign_count: 0,
            transports: String::new(),
            verified_at_add: true,
            touch_ok_signin: false,
            touch_ok_approve: false,
            added_at: store::now(),
            last_used_at: None,
            sig: String::new(),
        };
        k.sig = self.sign_row(&k).map_err(|e| anyhow::anyhow!(e.1))?;
        let id = self.store().signin_key_add(&k, MAX_KEYS, "sandbox")?;
        if used {
            self.store().signin_key_used(id, 0, 0)?;
        }
        Ok(())
    }

    fn sign_row(&self, k: &SigninKey) -> Result<String, ApiError> {
        let (key, _) = engine::seal::key(&self.root)?;
        Ok(engine::seal::hmac_hex(&key, row_text(k).as_bytes()))
    }

    fn row_signed(&self, k: &SigninKey) -> bool {
        engine::seal::key_if_present(&self.root)
            .is_some_and(|key| engine::seal::hmac_hex(&key, row_text(k).as_bytes()) == k.sig)
    }

    fn session_bond(&self, headers: &HeaderMap) -> Option<String> {
        self.token(headers).map(|t| auth::token_key(&t))
    }

    pub(crate) fn check_tap(
        &self,
        purpose: Purpose,
        bound: &str,
        action: &str,
        tap: &Tap,
    ) -> Result<SigninKey, String> {
        let rp = self
            .rp()
            .ok_or("keys work only at the terminal's HTTPS address")?;
        let row = self
            .store()
            .signin_key(&tap.id)
            .map_err(|_| "the store could not be read")?
            .ok_or("not a key kept here (removed, or never added)")?;
        if !self.row_signed(&row) {
            return Err("this key's row is not signed by the program: remove it".into());
        }
        let app = row.kind == "mac_app";
        let assertion = if app {
            None
        } else {
            let (Some(cd), Some(ad)) = (&tap.client_data, &tap.auth_data) else {
                return Err("not a key's answer".into());
            };
            Some(Assertion {
                client_data_json: unb64(cd).ok_or("not a key's answer")?,
                authenticator_data: unb64(ad).ok_or("not a key's answer")?,
                signature: unb64(&tap.signature).ok_or("not a key's answer")?,
                user_handle: match &tap.user_handle {
                    Some(u) if !u.is_empty() => Some(unb64(u).ok_or("not a key's answer")?),
                    _ => None,
                },
            })
        };
        let challenge = match &assertion {
            Some(a) => webauthn::challenge_of(&a.client_data_json),
            None => tap.challenge.clone(),
        }
        .ok_or("no challenge in the answer")?;
        let pending = self
            .keys
            .take(&challenge)
            .ok_or("a challenge not made here, used already, or ended")?;
        if pending.made.elapsed() >= CHALLENGE_FOR {
            return Err("the tap came after its 60 seconds".into());
        }
        if pending.purpose != purpose {
            return Err(format!(
                "a tap made to {}, not to {}",
                pending.purpose.word(),
                purpose.word()
            ));
        }
        if pending.bound != bound {
            return Err("a tap asked for by another login".into());
        }
        if pending.action != action {
            return Err("a tap made for another action".into());
        }
        let point = unb64(&row.public_key).ok_or("the key's row is not readable")?;
        let count = match assertion {
            None => {
                let msg = webauthn::app_message(
                    &rp.origin,
                    purpose.word(),
                    action,
                    &challenge,
                    &handle(bound),
                )
                .ok_or("not the app's answer")?;
                let sig = unb64(&tap.signature).ok_or("not the app's answer")?;
                if !webauthn::es256_ok(&point, msg.as_bytes(), &sig) {
                    return Err("the signature does not check".into());
                }
                row.sign_count
            }
            Some(a) => {
                let raw = unb64(&challenge).ok_or("not a challenge made here")?;
                let touch_ok = match purpose {
                    Purpose::SignIn => row.touch_ok_signin,
                    Purpose::Approve => row.touch_ok_approve,
                    Purpose::Enroll => false,
                };
                let used = webauthn::check_assertion(
                    &rp,
                    &raw,
                    &point,
                    u32::try_from(row.sign_count).unwrap_or(u32::MAX),
                    touch_ok,
                    &a,
                )?;
                used.count as i64
            }
        };
        if !self
            .store()
            .signin_key_used(row.id, row.sign_count, count)
            .map_err(|_| "the store could not take the key's use")?
        {
            return Err("the key was used at the same time: tap again".into());
        }
        Ok(row)
    }

    fn uv_hint(&self, purpose: Purpose) -> &'static str {
        let some = self
            .store()
            .signin_keys()
            .unwrap_or_default()
            .iter()
            .any(|k| match purpose {
                Purpose::SignIn => k.touch_ok_signin,
                Purpose::Approve => k.touch_ok_approve,
                Purpose::Enroll => false,
            });
        if some { "preferred" } else { "required" }
    }

    fn passkey_ids(&self) -> Vec<String> {
        self.store()
            .signin_keys()
            .unwrap_or_default()
            .into_iter()
            .filter(|k| k.kind != "mac_app")
            .map(|k| k.cred_id)
            .collect()
    }
}

pub(crate) fn approve<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    headers: &HeaderMap,
    action: &str,
    tap: &Tap,
) -> Result<SigninKey, String> {
    let bound = app.session_bond(headers).ok_or("log in first")?;
    app.check_tap(Purpose::Approve, &bound, action, tap)
}

fn kind_words(kind: &str) -> &'static str {
    match kind {
        "device" => "this device",
        "security_key" => "a security key",
        _ => "Mac app",
    }
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let rows = app.store().signin_keys()?;
    let keys: Vec<Value> = rows
        .iter()
        .map(|k| {
            json!({
                "id": k.id,
                "name": k.name,
                "kind": k.kind,
                "kind_words": kind_words(&k.kind),
                "added": k.added_at,
                "last_used": k.last_used_at,
                "touch_ok_signin": k.touch_ok_signin,
                "touch_ok_approve": k.touch_ok_approve,
                "signed": app.row_signed(k),
                "src": format!("table signin_keys, row id={}", k.id),
            })
        })
        .collect();
    Ok(Json(json!({
        "keys": keys,
        "max": MAX_KEYS,
        "here": app.rp().map(|r| r.origin),
        "src": "table signin_keys (public keys only)",
    })))
}

fn name_ok(name: &str) -> Result<String, ApiError> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 40 || n.chars().any(char::is_control) {
        return Err(ApiError::bad("a name of 1 to 40 characters"));
    }
    Ok(n.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddBeginBody {
    name: String,
    kind: String,
    #[serde(default)]
    password: Option<String>,
}

pub async fn add_begin<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<AddBeginBody>,
) -> Answer {
    const PATH: &str = "/api/keys/add/begin";
    app.require(&headers)?;
    let name = name_ok(&b.name)?;
    let is_app = match b.kind.as_str() {
        "passkey" => false,
        "mac_app" => true,
        _ => return Err(ApiError::bad("kind: passkey or mac_app")),
    };
    let rp = app.rp().ok_or_else(|| {
        ApiError::bad("keys work only at the terminal's HTTPS address; nothing changed")
    })?;
    if app.store().signin_keys()?.len() >= MAX_KEYS {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("{MAX_KEYS} keys are kept already: remove one first"),
        ));
    }
    prove(
        &app,
        peer,
        &headers,
        action::KEYS_ADD,
        Proof::password(b.password),
        PATH,
    )
    .await?;
    let bound = app
        .session_bond(&headers)
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))?;
    let c = app
        .keys
        .make(Purpose::Enroll, &bound, ENROLL, &name, is_app);
    app.log(PATH, peer, "a new key asked for");
    Ok(Json(json!({
        "challenge": c,
        "rp_id": rp.id,
        "origin": rp.origin,
        "user_id": b64(webauthn::USER_ID),
        "exclude": app.passkey_ids(),
        "handle": handle(&bound),
        "action": ENROLL,
        "timeout_ms": CHALLENGE_FOR.as_millis() as u64,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddFinishBody {
    #[serde(default)]
    client_data: Option<String>,
    #[serde(default)]
    attestation: Option<String>,
    #[serde(default)]
    transports: Vec<String>,
    #[serde(default)]
    attachment: Option<String>,
    #[serde(default)]
    public_key: Option<String>,
    #[serde(default)]
    signature: Option<String>,
    #[serde(default)]
    challenge: Option<String>,
}

fn kind_of(attachment: Option<&str>, transports: &[String]) -> &'static str {
    let has = |t: &str| transports.iter().any(|x| x == t);
    if attachment == Some("platform") || has("internal") || has("hybrid") {
        "device"
    } else {
        "security_key"
    }
}

pub async fn add_finish<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<AddFinishBody>,
) -> Answer {
    const PATH: &str = "/api/keys/add/finish";
    app.require(&headers)?;
    app.secret_peer(peer)?;
    let rp = app
        .rp()
        .ok_or_else(|| ApiError::bad("keys work only at the terminal's HTTPS address"))?;
    let bound = app
        .session_bond(&headers)
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))?;
    let refuse = |why: &str| {
        app.log(PATH, peer, &format!("refused: {why}"));
        ApiError::bad(format!("{why}; no key was added"))
    };
    let cd = b.client_data.as_deref().and_then(unb64);
    let challenge = match (&cd, &b.challenge) {
        (Some(cd), None) => webauthn::challenge_of(cd),
        (None, Some(c)) => Some(c.clone()),
        _ => None,
    }
    .ok_or_else(|| refuse("not a new key's answer"))?;
    let pending = app
        .keys
        .take(&challenge)
        .ok_or_else(|| refuse("a challenge not made here, used already, or ended"))?;
    if pending.made.elapsed() >= CHALLENGE_FOR {
        return Err(refuse("the answer came after its 60 seconds"));
    }
    if pending.purpose != Purpose::Enroll || pending.action != ENROLL {
        return Err(refuse("a tap made for something else"));
    }
    if pending.bound != bound {
        return Err(refuse("a challenge asked for by another login"));
    }
    let added_at = store::now();
    let mut k = if pending.app {
        let (Some(pk), Some(sig)) = (&b.public_key, &b.signature) else {
            return Err(refuse("not the app's answer"));
        };
        let (point, id) = webauthn::app_key(pk).ok_or_else(|| refuse("not a P-256 public key"))?;
        let msg = webauthn::app_message(
            &rp.origin,
            Purpose::Enroll.word(),
            ENROLL,
            &challenge,
            &handle(&bound),
        )
        .ok_or_else(|| refuse("not the app's answer"))?;
        let sig = unb64(sig).ok_or_else(|| refuse("not the app's answer"))?;
        if !webauthn::es256_ok(&point, msg.as_bytes(), &sig) {
            return Err(refuse("the new key did not sign its challenge"));
        }
        SigninKey {
            id: 0,
            cred_id: id,
            kind: "mac_app".into(),
            name: pending.name.clone(),
            public_key: b64(&point),
            alg: webauthn::ES256,
            sign_count: 0,
            transports: String::new(),
            verified_at_add: true,
            touch_ok_signin: false,
            touch_ok_approve: false,
            added_at,
            last_used_at: None,
            sig: String::new(),
        }
    } else {
        let (Some(cd), Some(att)) = (cd, b.attestation.as_deref().and_then(unb64)) else {
            return Err(refuse("not a new key's answer"));
        };
        let raw = unb64(&challenge).ok_or_else(|| refuse("not a challenge made here"))?;
        let nk = webauthn::check_new_key(&rp, &raw, &cd, &att).map_err(refuse)?;
        let transports: Vec<String> = b
            .transports
            .iter()
            .filter(|t| t.len() <= 16 && t.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'))
            .take(8)
            .cloned()
            .collect();
        SigninKey {
            id: 0,
            cred_id: b64(&nk.cred_id),
            kind: kind_of(b.attachment.as_deref(), &transports).into(),
            name: pending.name.clone(),
            public_key: b64(&nk.point),
            alg: webauthn::ES256,
            sign_count: nk.count as i64,
            transports: transports.join(","),
            verified_at_add: nk.verified,
            touch_ok_signin: false,
            touch_ok_approve: false,
            added_at,
            last_used_at: None,
            sig: String::new(),
        }
    };
    k.sig = app.sign_row(&k)?;
    let id = app
        .store()
        .signin_key_add(&k, MAX_KEYS, BY)
        .map_err(|e| refuse(&format!("{e:#}")))?;
    app.log(PATH, peer, &format!("key added ({})", k.kind));
    Ok(Json(json!({
        "saved": true,
        "id": id,
        "name": k.name,
        "kind_words": kind_words(&k.kind),
        "cred_id": k.cred_id,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveBody {
    id: i64,
    #[serde(default)]
    password: Option<String>,
}

pub async fn remove<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<RemoveBody>,
) -> Answer {
    const PATH: &str = "/api/keys/remove";
    app.require(&headers)?;
    prove(
        &app,
        peer,
        &headers,
        &action::keys_remove(b.id),
        Proof::password(b.password),
        PATH,
    )
    .await?;
    match app.store().signin_key_remove(b.id, BY)? {
        Some(name) => {
            app.log(PATH, peer, "key removed");
            Ok(Json(
                json!({"saved": true, "words": format!("{name} removed")}),
            ))
        }
        None => Err(ApiError::bad("no such key")),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwitchBody {
    id: i64,
    signin: bool,
    approve: bool,
    #[serde(default)]
    password: Option<String>,
}

pub async fn switch<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SwitchBody>,
) -> Answer {
    const PATH: &str = "/api/keys/switch";
    app.require(&headers)?;
    prove(
        &app,
        peer,
        &headers,
        &action::keys_switch(b.id),
        Proof::password(b.password),
        PATH,
    )
    .await?;
    let Some(mut k) = app
        .store()
        .signin_keys()?
        .into_iter()
        .find(|k| k.id == b.id)
    else {
        return Err(ApiError::bad("no such key"));
    };
    if k.kind == "mac_app" {
        return Err(ApiError::bad(
            "the Mac app always asks for Touch ID: it has no switch",
        ));
    }
    if !app.row_signed(&k) {
        return Err(ApiError::bad(
            "this key's row is not signed by the program: remove it",
        ));
    }
    k.touch_ok_signin = b.signin;
    k.touch_ok_approve = b.approve;
    let sig = app.sign_row(&k)?;
    app.store()
        .signin_key_switches(k.id, b.signin, b.approve, &sig, BY)?;
    app.log(PATH, peer, "key switches changed");
    Ok(Json(json!({"saved": true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TapBeginBody {
    action: String,
}

pub async fn tap_begin<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(b): Json<TapBeginBody>,
) -> Answer {
    app.require(&headers)?;
    if !action::well_formed(&b.action) || action::password_only(&b.action) {
        return Err(ApiError::bad("not an action a tap approves"));
    }
    let rp = app
        .rp()
        .ok_or_else(|| ApiError::bad("keys work only at the terminal's HTTPS address"))?;
    let bound = app
        .session_bond(&headers)
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))?;
    let c = app
        .keys
        .make(Purpose::Approve, &bound, &b.action, "", false);
    Ok(Json(json!({
        "challenge": c,
        "rp_id": rp.id,
        "origin": rp.origin,
        "allow": app.passkey_ids(),
        "user_verification": app.uv_hint(Purpose::Approve),
        "handle": handle(&bound),
        "action": b.action,
        "timeout_ms": CHALLENGE_FOR.as_millis() as u64,
    })))
}

fn pending_cookie(value: &str, age: u64) -> String {
    format!(
        "{PENDING_COOKIE}={value}; Path=/api/login; HttpOnly; Secure; SameSite=Strict; Max-Age={age}"
    )
}

fn pending_of(headers: &HeaderMap) -> Option<String> {
    let h = headers.get(header::COOKIE)?.to_str().ok()?;
    h.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == PENDING_COOKIE && !v.is_empty()).then(|| v.to_string())
    })
}

pub async fn login_begin<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(_): Json<crate::chat::Empty>,
) -> Result<Response, ApiError> {
    app.secret_peer(peer)?;
    let rp = app
        .rp()
        .ok_or_else(|| ApiError::bad("keys work only at the terminal's HTTPS address"))?;
    if app.store().screen_hash()?.is_none() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "no password is set yet; use the first-run setup",
        ));
    }
    if app.store().signin_keys()?.is_empty() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "no key is kept: log in with the password and add one on Setup",
        ));
    }
    let pending = auth::random_hex(32);
    let bound = sha_hex(&pending);
    let c = app.keys.make(Purpose::SignIn, &bound, LOGIN, "", false);
    let mut r = Json(json!({
        "challenge": c,
        "rp_id": rp.id,
        "origin": rp.origin,
        "user_verification": app.uv_hint(Purpose::SignIn),
        "handle": handle(&bound),
        "action": LOGIN,
        "timeout_ms": CHALLENGE_FOR.as_millis() as u64,
    }))
    .into_response();
    if let Ok(v) = HeaderValue::from_str(&pending_cookie(&pending, CHALLENGE_FOR.as_secs())) {
        r.headers_mut().append(header::SET_COOKIE, v);
    }
    Ok(r)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginTapBody {
    key: Tap,
}

pub async fn login<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<LoginTapBody>,
) -> Result<Response, ApiError> {
    const PATH: &str = "/api/login/key";
    app.secret_peer(peer)?;
    let _one = app
        .hashing
        .acquire()
        .await
        .map_err(|_| ApiError::bad("closing"))?;
    if let Err(wait) = app.tries.lock().expect("tries").may_try(Instant::now()) {
        app.log(PATH, peer, "refused: too many wrong tries");
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!(
                "too many wrong tries; the login opens again in {} seconds",
                wait.as_secs().max(1)
            ),
        ));
    }
    if app.store().screen_hash()?.is_none() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "no password is set yet; use the first-run setup",
        ));
    }
    let bound = pending_of(&headers)
        .map(|p| sha_hex(&p))
        .unwrap_or_default();
    match app.check_tap(Purpose::SignIn, &bound, LOGIN, &b.key) {
        Ok(k) => {
            app.tries.lock().expect("tries").right();
            app.log(PATH, peer, &format!("logged in with a key ({})", k.kind));
            let token = app.start_session()?;
            let mut r = Json(json!({"ok": true})).into_response();
            for c in [auth::session_cookie(&token), pending_cookie("", 0)] {
                if let Ok(v) = HeaderValue::from_str(&c) {
                    r.headers_mut().append(header::SET_COOKIE, v);
                }
            }
            Ok(r)
        }
        Err(why) => {
            let n = {
                let mut t = app.tries.lock().expect("tries");
                t.wrong(Instant::now());
                t.count()
            };
            app.log(PATH, peer, &format!("wrong key (wrong try {n}): {why}"));
            Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                format!("the key was not taken: {why}"),
            ))
        }
    }
}

pub fn forget_all(st: &store::Store, by: &str) -> anyhow::Result<usize> {
    st.signin_keys_forget_all(
        "at the server's own terminal (station forget-signin-keys)",
        by,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_challenge_is_used_once_ends_and_keeps_what_it_was_for() {
        let c = Challenges::default();
        let a = c.make(Purpose::Approve, "s", "kalshi_live_on", "", false);
        let b = c.make(Purpose::SignIn, "p", LOGIN, "", false);
        assert_ne!(a, b);
        assert_eq!(webauthn::unb64(&a).unwrap().len(), 32);
        let p = c.take(&a).unwrap();
        assert_eq!(
            (p.purpose, p.bound.as_str(), p.action.as_str()),
            (Purpose::Approve, "s", "kalshi_live_on")
        );
        assert!(c.take(&a).is_none(), "once");
        c.age(&b, CHALLENGE_FOR);
        assert!(c.take(&b).unwrap().made.elapsed() >= CHALLENGE_FOR);
        for i in 0..MAX_PENDING + 5 {
            c.make(Purpose::Approve, &i.to_string(), "x", "", false);
        }
        assert_eq!(c.0.lock().unwrap().len(), MAX_PENDING);
    }

    #[test]
    fn a_key_kind_is_read_from_what_the_browser_says() {
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(kind_of(Some("platform"), &t(&["internal"])), "device");
        assert_eq!(kind_of(None, &t(&["hybrid", "internal"])), "device");
        assert_eq!(
            kind_of(Some("cross-platform"), &t(&["usb", "nfc"])),
            "security_key"
        );
        assert_eq!(kind_of(None, &[]), "security_key");
    }
}
