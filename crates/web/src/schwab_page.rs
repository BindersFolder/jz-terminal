use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use engine::{OrderPort, calendar};
use schwab::auth::{self, Back};
use schwab::keep;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Answer, ApiError, App, Inner};

const LOOK_EVERY: Duration = Duration::from_secs(60);
const READER_WAIT: Duration = Duration::from_secs(10);

pub struct SState {
    pending: auth::Pending,
    client: Mutex<schwab::Client>,
    last: Mutex<Option<Value>>,
    tested: Mutex<Option<Instant>>,
    busy: tokio::sync::Mutex<()>,
    pub helper: std::sync::Arc<crate::schwab_tools::Helper>,
    pub(crate) market: crate::schwab_market::MState,
    pub(crate) ticket: crate::schwab_ticket::TState,
    renew_wait: Mutex<Duration>,
    pub(crate) kick: tokio::sync::Notify,
}

impl Default for SState {
    fn default() -> Self {
        Self {
            pending: Default::default(),
            client: Mutex::new(schwab::Client::new()),
            last: Mutex::new(None),
            tested: Mutex::new(None),
            busy: tokio::sync::Mutex::new(()),
            helper: Default::default(),
            market: Default::default(),
            ticket: Default::default(),
            renew_wait: Mutex::new(auth::HELPER_WAIT),
            kick: tokio::sync::Notify::new(),
        }
    }
}

impl SState {
    pub fn use_client(&self, c: schwab::Client) {
        *self.client.lock().expect("schwab") = c;
    }
    pub(crate) fn client(&self) -> schwab::Client {
        self.client.lock().expect("schwab").clone()
    }
    pub fn use_renew_wait(&self, d: Duration) {
        *self.renew_wait.lock().expect("schwab") = d;
    }
    fn renew_wait(&self) -> Duration {
        *self.renew_wait.lock().expect("schwab")
    }
}

pub fn ny_words(t: DateTime<Utc>) -> String {
    let (d, tm) = calendar::ny(t);
    format!("{}, {}", d.format("%a %b %-d"), tm.format("%-I:%M %P"))
}

pub fn status<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    now: DateTime<Utc>,
) -> Value {
    let root = &app.root;
    let saved = keep::app_saved(root);
    let unreadable = saved && keep::app(root).is_none();
    let tokens = keep::tokens(root);
    let marks = keep::marks(root);
    let helper_in_use = marks.helper_seen.is_some();
    let (state, words, until) = match &tokens {
        _ if !saved => ("not_set", "not set up".to_string(), None),
        _ if unreadable => (
            "not_set",
            "key saved but not readable by the service (its owner or mode): save it again here"
                .to_string(),
            None,
        ),
        Some(t) if t.refresh_until > now && helper_in_use => (
            "signed_in",
            format!(
                "signed in until {} · for ASKJ, sign in again by {}: after 5 days the helper does not start again once it stops (a restart or a reboot)",
                ny_words(t.refresh_until),
                ny_words(t.signed_in_at + schwab::helper::MAX_AGE)
            ),
            Some(t.refresh_until),
        ),
        Some(t) if t.refresh_until > now => (
            "signed_in",
            format!("signed in until {}", ny_words(t.refresh_until)),
            Some(t.refresh_until),
        ),
        _ if tokens.is_some() || marks.ended_why.is_some() || marks.told_ended.is_some() => {
            ("ended", "sign-in ended, sign in again".to_string(), None)
        }
        _ => ("key_saved", "key saved, not signed in".to_string(), None),
    };
    json!({
        "state": state,
        "words": words,
        "until": until.map(|u| u.to_rfc3339()),
        "client": if unreadable { "saved but not readable" } else if saved { "saved" } else { "not saved" },
        "renew_failed": if state == "signed_in" { marks.renew_failed.clone() } else { None },
        "ended_why": if state == "ended" { marks.ended_why.clone() } else { None },
        "callback": keep::callback(root),
        "callbacks": keep::CALLBACKS,
        "last": app.schwab.last.lock().expect("schwab").clone(),
        "helper": app.schwab.helper.status(root, now),
        "askj_on": crate::chat::ChatSettings::from_store(app.store()).schwab_on,
        "login": app.login_state("schwab"),
        "src": "schwab/ on this machine: the saved sign-in's ends (tokens.key), never shown",
    })
}

fn body<T: serde::de::DeserializeOwned>(b: &Bytes, shape: &str) -> Result<T, ApiError> {
    serde_json::from_slice(b).map_err(|_| ApiError::bad(format!("the body is not {shape}")))
}

pub async fn get_status<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let mut v = status(&app, Utc::now());
    v["may_send_secrets"] = json!(crate::loopback(peer.ip()));
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyBody {
    client_id: String,
    client_secret: String,
    #[serde(default)]
    confirm: bool,
}

pub const ENDS_SIGN_IN: &str = "This is a different Client ID or Client Secret: saving it ends the Schwab sign-in, and you sign in again after.";

pub async fn save_key<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw: Bytes,
) -> Answer {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    let b: KeyBody = body(&raw, "{client_id, client_secret}")?;
    drop(raw);
    app.locked("schwab")?;
    let _job = app.schwab.busy.lock().await;
    let r = keep::save_pair(&app.root, &b.client_id, &b.client_secret, b.confirm);
    drop(b);
    let saved = match r {
        Err(e) => {
            app.log("/api/setup/schwab/key", peer, "refused: not saved");
            return Err(ApiError::bad(e));
        }
        Ok(s) => s,
    };
    if saved == keep::Saved::WouldEnd {
        app.log(
            "/api/setup/schwab/key",
            peer,
            "a different Schwab pair: not saved until confirmed",
        );
        return Ok(Json(json!({
            "saved": false,
            "ends_sign_in": ENDS_SIGN_IN,
            "schwab": status(&app, Utc::now()),
        })));
    }
    if saved == keep::Saved::Same {
        app.log(
            "/api/setup/schwab/key",
            peer,
            "the Schwab pair already saved: nothing changed",
        );
        return Ok(Json(json!({
            "saved": true,
            "same": true,
            "schwab": status(&app, Utc::now()),
        })));
    }
    *app.schwab.last.lock().expect("schwab") = None;
    app.change(
        "schwab_key",
        "",
        "Schwab Client ID and Client Secret saved (kept in schwab/ only); sign in again",
    )?;
    app.log(
        "/api/setup/schwab/key",
        peer,
        "Schwab Client ID and Client Secret saved",
    );
    Ok(Json(
        json!({"saved": true, "schwab": status(&app, Utc::now())}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AskjBody {
    on: bool,
}

pub async fn set_askj<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw: Bytes,
) -> Answer {
    app.require(&headers)?;
    let b: AskjBody = body(&raw, "{on}")?;
    let word = |on: bool| if on { "on" } else { "off" }.to_string();
    let old = crate::chat::ChatSettings::from_store(app.store()).schwab_on;
    if old != b.on {
        app.store().set_chat_settings(
            &[("schwab_on".to_string(), word(old), word(b.on))],
            crate::BY,
        )?;
        app.stop_warm();
    }
    app.log(
        "/api/setup/schwab/askj",
        peer,
        if b.on {
            "ASKJ's Schwab tools on"
        } else {
            "ASKJ's Schwab tools off"
        },
    );
    Ok(Json(
        json!({"saved": true, "schwab": status(&app, Utc::now())}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CallbackBody {
    callback: String,
}

pub async fn save_callback<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw: Bytes,
) -> Answer {
    app.require(&headers)?;
    let b: CallbackBody = body(&raw, "{callback}")?;
    let before = keep::callback(&app.root);
    keep::save_callback(&app.root, &b.callback).map_err(ApiError::bad)?;
    let after = keep::callback(&app.root);
    if before != after {
        app.change("schwab_callback", &before, &after)?;
    }
    app.log(
        "/api/setup/schwab/callback",
        peer,
        "Schwab callback address saved",
    );
    Ok(Json(
        json!({"saved": true, "schwab": status(&app, Utc::now())}),
    ))
}

fn page(code: StatusCode, text: &str) -> Response {
    let mut r = (
        code,
        format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Schwab sign-in</title></head><body><p>{text}</p><p><a href=\"/setup\">Setup</a></p></body></html>"
        ),
    )
        .into_response();
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub async fn sign_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    if app.require(&headers).is_err() {
        return page(
            StatusCode::UNAUTHORIZED,
            "Log in to the terminal in this browser first, then press Sign in to Schwab on Setup.",
        );
    }
    let Some(a) = keep::app(&app.root) else {
        return page(
            StatusCode::BAD_REQUEST,
            if keep::app_saved(&app.root) {
                "The saved Client ID and Client Secret cannot be read by the terminal (the file's owner or mode): save them again on Setup."
            } else {
                "Save the Client ID and Client Secret on Setup first."
            },
        );
    };
    let callback = keep::callback(&app.root);
    let screen = app.token(&headers).unwrap_or_default();
    let Ok(state) = app.schwab.pending.mint(&callback, &screen, Instant::now()) else {
        return page(
            StatusCode::INTERNAL_SERVER_ERROR,
            "No state value could be made; nothing was sent.",
        );
    };
    let to = auth::sign_in_address(&a, &callback, &state);
    drop(a);
    app.log("/schwab/signin", peer, "sent to Schwab's sign-in page");
    let mut r = StatusCode::FOUND.into_response();
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&to) {
        h.insert(header::LOCATION, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

const CALLBACK_PAGE: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"referrer\" content=\"no-referrer\"><title>Schwab sign-in</title><script src=\"/schwab/callback.js\" defer></script></head><body><p id=\"m\">Finishing the Schwab sign-in…</p><p><a href=\"/setup\">Setup</a></p></body></html>";

const CALLBACK_JS: &str = r#"(function () {
  var q = location.search;
  history.replaceState(null, "", "/schwab/callback");
  var m = document.getElementById("m");
  if (!q) { m.textContent = "Nothing came back from Schwab here."; return; }
  fetch("/api/setup/schwab/return", {
    method: "POST",
    credentials: "same-origin",
    cache: "no-store",
    headers: { "X-Station": "1", "Content-Type": "application/json" },
    body: JSON.stringify({ address: q })
  }).then(function (r) {
    q = "";
    if (r.status === 401) {
      m.textContent = "Log in to the terminal in this browser first, then press Sign in to Schwab on Setup again.";
      return;
    }
    location.replace("/setup");
  }).catch(function () {
    q = "";
    m.textContent = "The terminal did not answer. Open Setup.";
  });
})();
"#;

pub async fn callback_page() -> Response {
    let mut r = CALLBACK_PAGE.into_response();
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub async fn callback_js() -> Response {
    let mut r = CALLBACK_JS.into_response();
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/javascript; charset=utf-8"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReturnBody {
    address: String,
}

pub async fn come_back<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw: Bytes,
) -> Answer {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    let b: ReturnBody = body(&raw, "{address}")?;
    drop(raw);
    let screen = app.token(&headers).unwrap_or_default();
    let said = |ok: bool, text: String| {
        let v = json!({"ok": ok, "text": text, "at": Utc::now().to_rfc3339()});
        *app.schwab.last.lock().expect("schwab") = Some(v);
        (ok, text)
    };
    let (ok, text) = match auth::read_back(&b.address) {
        Err(e) => said(false, e),
        Ok(Back::Refused { words, state }) => {
            match state.and_then(|s| app.schwab.pending.take(&s, &screen, Instant::now())) {
                Some(_) => said(false, format!("Schwab said: {words}")),
                None => said(
                    false,
                    "An answer came back that is not from a sign-in this terminal started; nothing was done. Press Sign in to Schwab again.".into(),
                ),
            }
        }
        Ok(Back::Code { code, state, session }) => match app.schwab.pending.take(&state, &screen, Instant::now()) {
            None => said(
                false,
                "That answer is not from a sign-in this terminal started, was used already, or is older than ten minutes: press Sign in to Schwab again.".into(),
            ),
            Some(cb) if !auth::from_callback(&b.address, &cb) => said(
                false,
                format!("That address is not the callback the sign-in used ({cb}): sign in again."),
            ),
            Some(cb) => {
                let _job = app.schwab.busy.lock().await;
                let root = app.root.clone();
                let client = app.schwab.client();
                let extra: Vec<String> = [Some(state.to_string()), session.map(|s| s.to_string())]
                    .into_iter()
                    .flatten()
                    .collect();
                let r = tokio::task::spawn_blocking(move || {
                    let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
                    auth::sign_in(&root, &client, &code, &cb, &extra, Utc::now())
                })
                .await;
                match r {
                    Ok(Ok(t)) => {
                        let until = ny_words(t.refresh_until);
                        app.change("schwab_signin", "", &format!("signed in to Schwab until {until}"))?;
                        said(true, format!("Signed in to Schwab until {until}."))
                    }
                    Ok(Err(e)) => said(false, e.words()),
                    Err(_) => said(false, "the sign-in did not finish".into()),
                }
            }
        },
    };
    drop(b);
    app.log(
        "/api/setup/schwab/return",
        peer,
        if ok {
            "signed in to Schwab"
        } else {
            "Schwab sign-in not finished"
        },
    );
    Ok(Json(
        json!({"ok": ok, "text": text, "schwab": status(&app, Utc::now())}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoBody {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignOutBody {
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn sign_out<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw: Bytes,
) -> Answer {
    const PATH: &str = "/api/setup/schwab/signout";
    app.require(&headers)?;
    let b: SignOutBody = body(&raw, "{password}")?;
    drop(raw);
    if let Some(why) = app.disconnect_refused("schwab")? {
        app.log(PATH, peer, &format!("refused: {why}"));
        return Err(ApiError::new(axum::http::StatusCode::CONFLICT, why));
    }
    let trading = app.schwab_trading_on();
    if trading {
        if b.password.is_none() && b.key.is_none() {
            return Ok(Json(json!({
                "password": true,
                "confirm": "SCHWAB TRADING is on: it is turned off first, then the sign-in is forgotten. Type the screen password.",
            })));
        }
        app.secret_peer(peer)?;
        crate::proof::prove(
            &app,
            peer,
            &headers,
            crate::proof::action::SCHWAB_SIGNOUT,
            crate::proof::Proof::new(b.password, b.key),
            PATH,
        )
        .await?;
    }
    let _step = crate::schwab_ticket::turn(&app).await?;
    let _job = app.schwab.busy.lock().await;
    if let Some(why) = app.disconnect_refused("schwab")? {
        return Err(ApiError::new(axum::http::StatusCode::CONFLICT, why));
    }
    if trading {
        crate::schwab_ticket::write_trading(&app, false, peer).await?;
    }
    let held = keep::hold(&app.root).map_err(ApiError::bad)?;
    keep::forget_tokens(&app.root).map_err(ApiError::bad)?;
    drop(held);
    let _ = keep::save_marks(&app.root, &keep::Marks::fresh(&app.root));
    app.schwab.helper.signed_out(Utc::now());
    *app.schwab.last.lock().expect("schwab") = None;
    app.change(
        "schwab_signin",
        "",
        "signed out of Schwab (tokens forgotten)",
    )?;
    app.log(PATH, peer, "signed out of Schwab");
    Ok(Json(
        json!({"saved": true, "schwab": status(&app, Utc::now())}),
    ))
}

pub(crate) async fn forget<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    trading: bool,
    peer: SocketAddr,
    row: crate::logins::Row,
) -> Result<(), ApiError> {
    let _step = crate::schwab_ticket::turn(app).await?;
    let _job = app.schwab.busy.lock().await;
    if let Some(why) = app.disconnect_refused("schwab")? {
        return Err(ApiError::new(axum::http::StatusCode::CONFLICT, why));
    }
    if trading {
        crate::schwab_ticket::write_trading(app, false, peer).await?;
    }
    row.write(app.store()).map_err(ApiError::bad)?;
    keep::forget_app(&app.root).map_err(|e| ApiError::bad(row.half(app.store(), &e)))?;
    let _ = keep::save_marks(&app.root, &keep::Marks::fresh(&app.root));
    app.schwab.helper.signed_out(Utc::now());
    *app.schwab.last.lock().expect("schwab") = None;
    Ok(())
}

pub async fn test<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw: Bytes,
) -> Answer {
    app.require(&headers)?;
    let _: NoBody = body(&raw, "{}")?;
    {
        let mut last = app.schwab.tested.lock().expect("schwab");
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return Ok(Json(
                json!({"ok": false, "wait": true, "lines": [{"ok": false, "text": "one test every 30 seconds; wait a moment"}]}),
            ));
        }
        *last = Some(Instant::now());
    }
    let began = app.test_begins("schwab");
    let now = Utc::now();
    let kept = keep_fresh(&app, now, true).await;
    let job = app.schwab.busy.lock().await;
    let root = app.root.clone();
    let client = app.schwab.client();
    let rep = tokio::task::spawn_blocking(move || schwab::reads::test(&root, &client, now))
        .await
        .map_err(|_| ApiError::bad("the test did not finish"))?;
    drop(job);
    let mut lines: Vec<Value> = Vec::new();
    let mut line = |ok: bool, text: String| lines.push(json!({"ok": ok, "text": text}));
    if let auth::Kept::Ended(why) = &kept {
        line(false, format!("the sign-in has ended: {why}"));
    } else if let Some(p) = &rep.problem {
        line(false, p.clone());
    }
    match &rep.accounts {
        Some(Ok(list)) => line(
            !list.is_empty(),
            format!(
                "Linked accounts: {}{}",
                list.len(),
                if list.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", list.join(", "))
                }
            ),
        ),
        Some(Err(e)) => line(false, format!("Linked accounts: {e}")),
        None => {}
    }
    match &rep.account {
        Some(Ok((balances, n))) => line(
            *balances,
            format!(
                "Balances: {} · positions: {n}",
                if *balances { "yes" } else { "no" }
            ),
        ),
        Some(Err(e)) => line(false, format!("Balances and positions: {e}")),
        None if matches!(rep.accounts, Some(Ok(_))) => {
            line(false, "Balances and positions: no account to read".into())
        }
        None => {}
    }
    match &rep.quote {
        Some(Ok((last, at))) => line(
            last.is_some(),
            format!(
                "{} {} at {}",
                schwab::reads::SYMBOL,
                last.map_or("no price".to_string(), |p| format!("{p:.2}")),
                at.map_or("no time".to_string(), ny_words)
            ),
        ),
        Some(Err(e)) => line(false, format!("Quote: {e}")),
        None => {}
    }
    match &rep.bars {
        Some(Ok(n)) => line(*n > 0, format!("Price history: {n} bars (a month of days)")),
        Some(Err(e)) => line(false, format!("Price history: {e}")),
        None => {}
    }
    let ok = !lines.is_empty() && lines.iter().all(|l| l["ok"] == true);
    if ok {
        app.keep_test("schwab", began, crate::logins::Check::Ok);
    } else if !matches!(kept, auth::Kept::Ended(_)) {
        let why = lines
            .iter()
            .find(|l| l["ok"] != true)
            .and_then(|l| l["text"].as_str())
            .unwrap_or("not every read worked")
            .to_string();
        app.keep_test("schwab", began, crate::logins::Check::Blip(why));
    }
    let mut file = None;
    if !rep.shapes.is_empty() {
        let day = calendar::ny(now).0.format("%Y-%m-%d").to_string();
        let dir = app.root.join("logs").join("schwab");
        let name = format!("shapes-{day}.json");
        if std::fs::create_dir_all(&dir).is_ok()
            && std::fs::write(dir.join(&name), schwab::reads::shapes_file(&rep, now)).is_ok()
        {
            file = Some(format!("logs/schwab/{name}"));
        }
    }
    app.log(
        "/api/setup/schwab/test",
        peer,
        if ok {
            "Schwab: works"
        } else {
            "Schwab: not every read worked"
        },
    );
    Ok(Json(json!({
        "ok": ok,
        "lines": lines,
        "shapes_file": file,
        "schwab": status(&app, Utc::now()),
    })))
}

async fn tell<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    text: String,
) {
    let h = app.host.clone();
    let _ = tokio::task::spawn_blocking(move || h.notify(&text)).await;
}

async fn end_sign_in_held<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    why: &str,
    job: tokio::sync::MutexGuard<'_, ()>,
) {
    let until = keep::tokens(&app.root).map(|t| t.refresh_until);
    {
        let _held = keep::hold(&app.root);
        let _ = keep::forget_tokens(&app.root);
    }
    app.schwab.helper.signed_out(Utc::now());
    let mut m = keep::marks(&app.root);
    m.ended_why = Some(why.to_string());
    m.renew_failed = None;
    m.renew_failed_at = None;
    m.renew_refused_since = None;
    m.renew_told = false;
    let key = until.unwrap_or_else(Utc::now);
    let told = m.told_ended.is_some();
    m.told_ended = Some(key);
    let _ = keep::save_marks(&app.root, &m);
    drop(job);
    if !told {
        tell(
            app,
            format!("Schwab: the sign-in has ended ({why}). Sign in again on Setup. Until then the scanner takes its prices from Webull and Alpaca instead."),
        )
        .await;
    }
}

pub(crate) async fn keep_fresh<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    now: DateTime<Utc>,
    retry: bool,
) -> auth::Kept {
    let job = app.schwab.busy.lock().await;
    let helper_refused = app.schwab.helper.take_refused();
    let running = app.schwab.helper.running(now);
    let root = app.root.clone();
    let client = app.schwab.client();
    let helper = app.schwab.helper.clone();
    let wait = app.schwab.renew_wait();
    let kept = tokio::task::spawn_blocking(move || {
        let nudge = || helper.nudge(&root, now);
        let f = auth::Fresh {
            nudge: running.then_some(&nudge as &dyn Fn() -> bool),
            wait,
            helper_refused,
            retry,
        };
        auth::keep_fresh(&root, &client, now, &f)
    })
    .await
    .unwrap_or_else(|_| auth::Kept::Failed("the renewal did not finish".into()));
    match &kept {
        auth::Kept::Ended(why) => end_sign_in_held(app, why, job).await,
        _ => drop(job),
    }
    let mut m = keep::marks(&app.root);
    if let Some(w) = m.renew_failed.clone()
        && !m.renew_told
        && keep::tokens(&app.root).is_some()
    {
        m.renew_told = true;
        let _ = keep::save_marks(&app.root, &m);
        tell(
            app,
            format!(
                "Schwab: the access token could not be renewed ({}). The sign-in stands; the terminal tries again every 5 minutes, and Schwab reads may fail until then.",
                w.chars().take(200).collect::<String>()
            ),
        )
        .await;
    }
    kept
}

pub async fn tick<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    now: DateTime<Utc>,
) {
    let me = app.clone();
    let _ = tokio::task::spawn_blocking(move || me.schwab.helper.probe(&me.root, now)).await;
    if let Some(why) = app.schwab.helper.dark_news() {
        tell(
            app,
            format!(
                "Schwab: the Schwab helper and its gate are stopped and ASKJ's Schwab tools are off: {why}"
            ),
        )
        .await;
    }
    {
        let job = app.schwab.busy.lock().await;
        let Some(t) = keep::tokens(&app.root) else {
            return;
        };
        let mut m = keep::marks(&app.root);
        if now >= t.refresh_until {
            end_sign_in_held(app, "the weekly sign-in ended", job).await;
            return;
        }
        if t.refresh_until - now <= chrono::Duration::hours(24)
            && m.told_soon != Some(t.refresh_until)
        {
            m.told_soon = Some(t.refresh_until);
            let _ = keep::save_marks(&app.root, &m);
            tell(
                app,
                format!(
                    "Schwab: the weekly sign-in ends tomorrow, {}. Sign in again on Setup before then. Without it the scanner takes its prices from Webull and Alpaca instead of Schwab.",
                    ny_words(t.refresh_until)
                ),
            )
            .await;
        }
        drop(job);
    }
    keep_fresh(app, now, false).await;
}

pub(crate) async fn before_read<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) {
    let now = Utc::now();
    let Some(left) = keep::tokens(&app.root).map(|t| t.access_until - now) else {
        return;
    };
    if left >= auth::DUE {
        return;
    }
    if left > chrono::Duration::seconds(60) {
        app.schwab.kick.notify_one();
        return;
    }
    let _ = tokio::time::timeout(READER_WAIT, keep_fresh(app, now, false)).await;
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    if !cfg!(debug_assertions) {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| app.root.parent().map(std::path::Path::to_path_buf));
        if let Some(h) = home {
            app.schwab.helper.use_home(h);
        }
        app.schwab.helper.use_stopper(std::sync::Arc::new(
            crate::schwab_tools::stop_with_systemctl,
        ));
    }
    let app = app.clone();
    tokio::spawn(async move {
        let root = app.root.clone();
        let made = tokio::task::spawn_blocking(move || schwab::helper::ensure_credentials(&root))
            .await
            .unwrap_or_else(|_| Err("the helper's files were not looked at".into()));
        if let Err(e) = made {
            let mut m = keep::marks(&app.root);
            m.helper = Some(e);
            let _ = keep::save_marks(&app.root, &m);
        }
        let mut every = tokio::time::interval(LOOK_EVERY);
        every.tick().await;
        loop {
            tokio::select! {
                _ = every.tick() => tick(&app, Utc::now()).await,
                _ = app.schwab.kick.notified() => {
                    keep_fresh(&app, Utc::now(), false).await;
                }
            }
        }
    });
}
