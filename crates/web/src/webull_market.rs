use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Timelike, Utc};
use engine::OrderPort;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use store::webull::TokenRecord;
use webull::Mode;
use webull::market::{Category, Hours, Ranking, TokenStatus};

use crate::kept::Kept;
use crate::{Answer, ApiError, App, BY, Inner};

const DIR: &str = "data/webull_live";
const FILE: &str = "token.key";
const ASK_EVERY: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(3);
const WARN_BEFORE: chrono::Duration = chrono::Duration::days(2);
const DAY_KEEP: Duration = Duration::from_secs(600);
const INTRADAY_KEEP: Duration = Duration::from_secs(10);
const QUOTE_KEEP: Duration = Duration::from_secs(2);
const QUOTE_STALE_KEEP: Duration = Duration::from_secs(30);
const QUOTE_PRUNE_AFTER: Duration = Duration::from_secs(120);
const QUOTE_RESERVE: usize = 30;
const TICKS_KEEP: Duration = Duration::from_secs(10);
const OVN_RETRY_AFTER: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct MState {
    asked: Mutex<Option<Instant>>,
    checked: Mutex<Option<Instant>>,
    ovn_denied: Mutex<Option<Instant>>,
    kept: Kept,
    quotes: Mutex<HashMap<(String, String), (Instant, Value)>>,
}

impl MState {
    fn try_overnight(&self) -> bool {
        let mut g = self.ovn_denied.lock().expect("webull market");
        match *g {
            Some(at) if at.elapsed() < OVN_RETRY_AFTER => false,
            _ => {
                *g = None;
                true
            }
        }
    }

    fn note_ovn_denied(&self) {
        *self.ovn_denied.lock().expect("webull market") = Some(Instant::now());
    }

    fn clear_ovn_denied(&self) {
        *self.ovn_denied.lock().expect("webull market") = None;
    }

    pub(crate) fn forget_last_ask(&self) {
        *self.asked.lock().expect("webull market") = None;
    }

    pub(crate) fn clear_quotes(&self) {
        self.quotes.lock().expect("webull market").clear();
    }

    fn keep(&self, key: String, v: Value) {
        self.kept.put(key, v, DAY_KEEP, None);
    }

    fn kept_quote(&self, category: Category, sym: &str, max_age: Duration) -> Option<Value> {
        let key = (category.word().to_string(), sym.to_ascii_uppercase());
        let q = self.quotes.lock().expect("webull market");
        q.get(&key)
            .filter(|(at, _)| at.elapsed() < max_age)
            .map(|(_, v)| v.clone())
    }

    fn keep_quotes(&self, category: Category, list: &[Value]) {
        if list.is_empty() {
            return;
        }
        let cat = category.word();
        let now = Instant::now();
        let mut q = self.quotes.lock().expect("webull market");
        q.retain(|_, (at, _)| at.elapsed() < QUOTE_PRUNE_AFTER);
        for v in list {
            if let Some(sym) = v.get("symbol").and_then(Value::as_str) {
                q.insert(
                    (cat.to_string(), sym.to_ascii_uppercase()),
                    (now, v.clone()),
                );
            }
        }
    }
}

fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

fn sha_hex(t: &str) -> String {
    Sha256::digest(t.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn record_text(r: &TokenRecord) -> String {
    format!(
        "webull_live_token|{}|{}|{}|{}|{}",
        r.token_sha, r.status, r.expires_at_ms, r.created_at, r.checked_at
    )
}

pub(crate) fn kept_token(root: &Path) -> Option<String> {
    read_token(root).ok()
}

fn read_token(root: &Path) -> Result<String, &'static str> {
    let p = dir(root).join(FILE);
    let meta = match std::fs::metadata(&p) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("the Webull access token file is missing");
        }
        Err(_) => return Err("the Webull access token file could not be read"),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("the Webull access token file can be read by others, so it is not used");
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    let t =
        std::fs::read_to_string(p).map_err(|_| "the Webull access token file could not be read")?;
    let t = t.trim();
    if webull::market::token_ok(t) {
        Ok(t.to_string())
    } else {
        Err("the Webull access token file does not hold a token")
    }
}

fn write_token(root: &Path, token: &str) -> Result<(), String> {
    use std::io::Write as _;
    let d = dir(root);
    std::fs::create_dir_all(&d).map_err(|_| format!("{DIR}/ could not be made"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| format!("{DIR}/ could not be locked"))?;
    }
    let tmp = d.join(tmp_name(
        std::process::id(),
        TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    ));
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let result = (|| {
        let mut f = o
            .open(&tmp)
            .map_err(|_| "the token file could not be written".to_string())?;
        f.write_all(token.as_bytes())
            .and_then(|()| f.sync_all())
            .map_err(|_| "the token file could not be written".to_string())?;
        drop(f);
        std::fs::rename(&tmp, d.join(FILE))
            .map_err(|_| "the token file could not be written".to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn tmp_name(pid: u32, seq: u64) -> String {
    format!(".{pid}-{seq}.{FILE}")
}

pub fn sweep_leftovers(root: &Path) {
    let Ok(list) = std::fs::read_dir(dir(root)) else {
        return;
    };
    for e in list.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let old = name.starts_with(&format!(".{FILE}."));
        let new = name.starts_with('.') && name.ends_with(&format!(".{FILE}"));
        if name != FILE && (old || new) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn forget_token_file(root: &Path) -> Result<(), String> {
    match std::fs::remove_file(dir(root).join(FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(format!(
            "The access record is forgotten, so live data and live orders are stopped, but the token file {DIR}/{FILE} could not be deleted: delete it by hand."
        )),
    }
}

fn genuine_record<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Option<TokenRecord> {
    let r = app.store().wlive_token().ok()??;
    engine::seal::row_signed(&app.root, &record_text(&r), &r.sig).then_some(r)
}

fn day_words(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|t| {
            let (d, _) = engine::calendar::ny(t);
            d.format("%b %-d, %Y").to_string()
        })
        .unwrap_or_else(|| "an unread date".into())
}

pub(crate) fn usable_token<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Result<String, String> {
    let Some(r) = genuine_record(app) else {
        return Err("no Webull access: press Request access on Setup (Webull card, LIVE)".into());
    };
    let t = read_token(&app.root).map_err(|w| format!("{w}: press Request access on Setup"))?;
    if sha_hex(&t) != r.token_sha {
        return Err(
            "the Webull access token file does not match its record: press Request access on Setup"
                .into(),
        );
    }
    let now_ms = app.host.now().timestamp_millis();
    if r.expires_at_ms <= now_ms {
        return Err(format!(
            "Webull access ended on {}: press Request access on Setup and approve it in the Webull app",
            day_words(r.expires_at_ms)
        ));
    }
    match r.status.as_str() {
        "NORMAL" => Ok(t),
        "PENDING" => Err("Webull access is waiting for your approval in the Webull app".into()),
        "EXPIRED" => Err(
            "Webull access was not approved within 5 minutes: press Request access again".into(),
        ),
        s => Err(format!(
            "Webull says the access token is {s}: press Request access on Setup"
        )),
    }
}

/// Which access LIVE asks with now: a name for it, never the token.
pub(crate) fn access_name<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Option<String> {
    let r = genuine_record(app)?;
    Some(format!("{} {}", r.token_sha, r.created_at))
}

/// When an access that can be used ends, once that is a day away or less.
pub(crate) fn ends_within_a_day<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Option<DateTime<Utc>> {
    let a = access_json(app);
    let until = a["until"].as_str().filter(|_| a["last_day"] == true)?;
    let until = DateTime::parse_from_rfc3339(until).ok()?;
    Some(until.with_timezone(&Utc))
}

pub(crate) fn access_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Value {
    let now = app.host.now();
    let src = "table webull_live_token, row 1 (signed with the seal key; the token itself only in data/webull_live/token.key)";
    let Some(r) = genuine_record(app) else {
        let unsigned = app.store().wlive_token().ok().flatten().is_some();
        return json!({
            "state": if unsigned { "unsigned" } else { "none" },
            "words": if unsigned {
                "The Webull access record is not signed by this program: press Request access."
            } else {
                "No Webull access yet: press Request access."
            },
            "usable": false,
            "src": src,
        });
    };
    let until = DateTime::<Utc>::from_timestamp_millis(r.expires_at_ms);
    let left = until.map(|u| u - now);
    let ended = left.is_none_or(|l| l <= chrono::Duration::zero());
    let usable = usable_token(app);
    let state = if ended {
        "ended"
    } else {
        match r.status.as_str() {
            "NORMAL" if usable.is_err() => "unusable",
            "NORMAL" => "normal",
            "PENDING" => "pending",
            "EXPIRED" => "not_approved",
            _ => "invalid",
        }
    };
    let until_words = day_words(r.expires_at_ms);
    let words = match state {
        "normal" => format!("Access until {until_words}."),
        "unusable" => format!(
            "Webull access cannot be used: {}. Live data and live orders are stopped.",
            usable.as_ref().err().map(String::as_str).unwrap_or("")
        ),
        "pending" => "Approve it in your Webull app (Webull asks you to confirm).".to_string(),
        "not_approved" => "Not approved within 5 minutes: press Request access again.".to_string(),
        "ended" => format!(
            "Webull access ended on {until_words}: live data and live orders are stopped. Press Request access."
        ),
        _ => format!(
            "Webull says this token is {}: press Request access.",
            r.status
        ),
    };
    let usable = usable.is_ok();
    let warn = usable && left.is_some_and(|l| l <= WARN_BEFORE);
    let last_day = usable && left.is_some_and(|l| l <= chrono::Duration::days(1));
    json!({
        "state": state,
        "words": words,
        "usable": usable,
        "until": until.map(store::stamp),
        "until_words": until_words,
        "warn": warn.then(|| format!("Webull access ends {until_words}: request access again before then.")),
        "last_day": last_day,
        "checked_at": r.checked_at,
        "src": src,
    })
}

pub fn last_day<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Option<String> {
    let a = access_json(app);
    (a["last_day"] == true).then(|| {
        format!(
            "WEBULL ACCESS ENDS {}",
            a["until_words"].as_str().unwrap_or("today")
        )
    })
}

fn keep_record<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    token: &str,
    status: &TokenStatus,
    expires_at_ms: i64,
    created_at: &str,
) -> Result<(), ApiError> {
    let mut r = TokenRecord {
        token_sha: sha_hex(token),
        status: status.word().to_string(),
        expires_at_ms,
        created_at: created_at.to_string(),
        checked_at: store::stamp(app.host.now()),
        sig: String::new(),
    };
    let key = engine::seal::key(&app.root)
        .map_err(|e| ApiError::bad(format!("the seal key could not be read: {e:#}")))?
        .0;
    r.sig = engine::seal::hmac_hex(&key, record_text(&r).as_bytes());
    app.store().set_wlive_token(&r, BY)?;
    Ok(())
}

async fn off_task<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err("the Webull step did not finish".into()))
}

fn session<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    app.require(headers)?;
    app.token(headers)
        .map(|_| ())
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AccessBody {
    #[serde(default)]
    confirm: bool,
}

pub const REPLACE_ASK: &str = "Webull access is approved now. A new request replaces it: Webull live data and live orders stop until you approve the new one in the Webull app. Until then no LIVE stop can sell. Nothing was asked; confirm to ask.";

pub async fn request<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<AccessBody>, JsonRejection>,
) -> Answer {
    session(&app, &headers)?;
    let Json(b) = b.map_err(|e| ApiError::bad(e.body_text()))?;
    if !b.confirm && usable_token(&app).is_ok() {
        return Err(ApiError::bad(REPLACE_ASK));
    }
    {
        let mut last = app.webull.market.asked.lock().expect("webull market");
        if last.is_some_and(|t| t.elapsed() < ASK_EVERY) {
            return Err(ApiError::bad(
                "Access was asked less than a minute ago: approve that one in the Webull app, or wait a minute.",
            ));
        }
        *last = Some(Instant::now());
    }
    let client = app
        .webull_client_any(Mode::Live, false)
        .map_err(ApiError::bad)?;
    let t = off_task(move || client.create_token()).await;
    let t = match t {
        Ok(t) => t,
        Err(e) => {
            let e = app.wpaper_scrub(&e);
            app.log("/api/webull/live/access", peer, "access not asked");
            return Err(ApiError::bad(format!("Webull did not make a token: {e}")));
        }
    };
    write_token(&app.root, t.value()).map_err(ApiError::bad)?;
    keep_record(
        &app,
        t.value(),
        &t.status,
        t.expires_at_ms,
        &store::stamp(app.host.now()),
    )?;
    app.webull.market.clear_ovn_denied();
    app.log(
        "/api/webull/live/access",
        peer,
        &format!("access asked: {}", t.status.word()),
    );
    Ok(Json(json!({"asked": true, "access": access_json(&app)})))
}

pub async fn check<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    session(&app, &headers)?;
    let Some(token) = kept_token(&app.root) else {
        return Ok(Json(json!({"access": access_json(&app)})));
    };
    let Some(rec) = genuine_record(&app).filter(|r| r.token_sha == sha_hex(&token)) else {
        return Ok(Json(json!({"access": access_json(&app)})));
    };
    {
        let mut last = app.webull.market.checked.lock().expect("webull market");
        if last.is_some_and(|t| t.elapsed() < CHECK_EVERY) {
            return Ok(Json(json!({"access": access_json(&app), "wait": true})));
        }
        *last = Some(Instant::now());
    }
    let client = app
        .webull_client_any(Mode::Live, false)
        .map_err(ApiError::bad)?;
    let tk = token.clone();
    let t = off_task(move || client.check_token(&tk)).await;
    match t {
        Ok(t) if t.value() == token => {
            keep_record(&app, &token, &t.status, t.expires_at_ms, &rec.created_at)?;
            app.webull.market.clear_ovn_denied();
            app.log(
                "/api/webull/live/access/check",
                peer,
                &format!("access {}", t.status.word()),
            );
            Ok(Json(json!({"access": access_json(&app)})))
        }
        Ok(_) => Err(ApiError::bad(
            "Webull answered about another token: nothing was kept.",
        )),
        Err(e) => {
            let e = app.wpaper_scrub(&e);
            Err(ApiError::bad(format!(
                "Webull's word on the token was not read: {e}"
            )))
        }
    }
}

pub async fn forget<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Answer {
    session(&app, &headers)?;
    let deleted = forget_token_file(&app.root);
    app.store().forget_wlive_token(BY)?;
    app.webull.market.clear_ovn_denied();
    let mut out = json!({"access": access_json(&app)});
    match deleted {
        Ok(()) => app.log("/api/webull/live/access/forget", peer, "access forgotten"),
        Err(w) => {
            app.log(
                "/api/webull/live/access/forget",
                peer,
                "access forgotten; the token file could not be deleted",
            );
            out["warning"] = json!(w);
        }
    }
    Ok(Json(out))
}

pub async fn status<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let keys = station_core::Env::load(&app.root)
        .ok()
        .and_then(|e| crate::vendors::WebullLive::from_env(&e))
        .is_some();
    let (used, ceiling, cooling) = webull::data_budget();
    Ok(Json(json!({
        "keys": keys,
        "access": access_json(&app),
        "data": {"used": used, "ceiling": ceiling, "cooling_s": cooling},
        "offers": offers(),
    })))
}

fn spares((used, ceiling, cooling): (usize, usize, Option<u64>), reserve: usize) -> bool {
    cooling.is_none() && used.saturating_add(reserve) < ceiling
}

pub fn offers() -> Vec<Value> {
    PAIRS
        .iter()
        .map(|(size, span)| json!({"size": size, "span": span}))
        .collect()
}

const PAIRS: [(&str, &str); 14] = [
    ("1m", "1 D"),
    ("5m", "1 D"),
    ("15m", "1 D"),
    ("30m", "1 D"),
    ("5m", "5 D"),
    ("15m", "5 D"),
    ("30m", "5 D"),
    ("15m", "1 M"),
    ("30m", "1 M"),
    ("1d", "1 M"),
    ("1d", "3 M"),
    ("1d", "6 M"),
    ("1d", "1 Y"),
    ("1d", "5 Y"),
];

fn timespan_count(size: &str, span: &str, ext: bool) -> Option<(&'static str, u32)> {
    if !PAIRS.contains(&(size, span)) {
        return None;
    }
    let days: u32 = match span {
        "1 D" => 1,
        "5 D" => 5,
        "1 M" => 22,
        "3 M" => 63,
        "6 M" => 126,
        "1 Y" => 252,
        "5 Y" => 1260,
        _ => return None,
    };
    let minutes = if ext { 1440 } else { 390 };
    let (ts, per_day) = match size {
        "1m" => ("M1", minutes),
        "5m" => ("M5", minutes / 5),
        "15m" => ("M15", minutes / 15),
        "30m" => ("M30", minutes / 30),
        "1d" => ("D", 1),
        _ => return None,
    };
    Some((ts, days * per_day))
}

fn session_hours(ext: bool, ovn: bool) -> Vec<Hours> {
    if !ext {
        vec![Hours::Rth]
    } else if ovn {
        Hours::ALL.to_vec()
    } else {
        Hours::EXTENDED.to_vec()
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn webull_data_client(&self) -> Result<Arc<webull::Client>, String> {
        Ok(Arc::new(self.webull_client_any(Mode::Live, true)?))
    }

    /// The scanner's read: Webull's gainers (or losers, with the flag) for one
    /// session, symbols in rank order.
    pub(crate) fn webull_rank_symbols(
        &self,
        rank_type: &'static str,
        losers: bool,
    ) -> Result<Vec<String>, String> {
        let c = self.webull_data_client()?;
        let which = if losers {
            Ranking::Losers
        } else {
            Ranking::Gainers
        };
        c.ranking(which, rank_type)
            .map(|v| v.into_iter().map(|r| r.symbol).collect())
            .map_err(|e| self.wpaper_scrub(&e))
    }

    fn scanner_budget_ok(reserve: usize) -> Result<(), String> {
        if !Self::webull_can_spare(reserve) {
            return Err("Webull data budget reserved".into());
        }
        Ok(())
    }

    /// Whether Webull has more than `reserve` requests left of its minute.
    pub(crate) fn webull_can_spare(reserve: usize) -> bool {
        spares(webull::data_budget(), reserve)
    }

    pub(crate) fn webull_scanner_prints(
        &self,
        symbols: &[String],
        now: DateTime<Utc>,
        reserve: usize,
    ) -> Result<Vec<crate::scanner::feed::Print>, String> {
        Self::scanner_budget_ok(reserve)?;
        let c = self.webull_data_client()?;
        let valid: Vec<String> = symbols
            .iter()
            .filter(|s| schwab::market::symbol_ok(s))
            .map(|s| s.to_ascii_uppercase())
            .collect();
        let mut out = Vec::new();
        for chunk in valid.chunks(50) {
            Self::scanner_budget_ok(reserve)?;
            let refs: Vec<&str> = chunk.iter().map(String::as_str).collect();
            let with_ovn = self.webull.market.try_overnight();
            let res = c.stock_snapshots_with_overnight(&refs, Category::UsStock, with_ovn);
            let list = match res {
                Err(ref e) if with_ovn && webull::market::needs_overnight_sub(e) => {
                    self.webull.market.note_ovn_denied();
                    c.stock_snapshots_with_overnight(&refs, Category::UsStock, false)
                        .map_err(|e2| self.wpaper_scrub(&e2))?
                }
                other => other.map_err(|e| self.wpaper_scrub(&e))?,
            };
            out.extend(list.iter().filter_map(|q| webull_quote_to_print(q, now)));
        }
        Ok(out)
    }

    pub(crate) fn webull_scanner_day_volumes(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
        reserve: usize,
    ) -> Result<crate::scanner::feed::DayVolumes, String> {
        Self::scanner_budget_ok(reserve)?;
        let c = self.webull_data_client()?;
        let bars = c
            .stock_bars(symbol, Category::UsStock, "D", 65, &[Hours::Rth])
            .map_err(|e| self.wpaper_scrub(&e))?;
        let mut days = Vec::with_capacity(bars.len());
        let mut candles = Vec::with_capacity(bars.len());
        for b in bars {
            let Some(t) = DateTime::from_timestamp_millis(b.time_ms + 12 * 3_600_000) else {
                continue;
            };
            let date = engine::calendar::ny(t).0;
            let vol = b.volume.unwrap_or(0.0);
            days.push((date, vol));
            if b.open.is_finite()
                && b.high.is_finite()
                && b.low.is_finite()
                && b.close.is_finite()
                && vol.is_finite()
                && b.low > 0.0
                && b.high >= b.low
                && b.close > 0.0
                && vol >= 0.0
            {
                candles.push(crate::scanner::feed::DailyBar {
                    date,
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                    volume: vol,
                });
            }
        }
        Ok(crate::scanner::feed::DayVolumes {
            days,
            candles,
            split_adjusted: None,
            source: crate::scanner::sources::WEBULL_SCANNER,
            tape: crate::scanner::feed::Tape::Whole,
            read_at: now,
        })
    }

    pub(crate) fn webull_scanner_bar_volumes(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
        reserve: usize,
    ) -> Result<crate::scanner::feed::BarVolumes, String> {
        Self::scanner_budget_ok(reserve)?;
        let c = self.webull_data_client()?;
        let raw = c
            .stock_bars(symbol, Category::UsStock, "M5", 450, &Hours::EXTENDED)
            .map_err(|e| self.wpaper_scrub(&e))?;
        let mut bars = Vec::with_capacity(raw.len());
        let mut candles = Vec::with_capacity(raw.len());
        for b in raw {
            let Some(at) = DateTime::from_timestamp_millis(b.time_ms) else {
                continue;
            };
            let vol = b.volume.unwrap_or(0.0);
            bars.push((at, vol));
            candles.push(crate::scanner::feed::CandleBar {
                at,
                open: b.open,
                high: b.high,
                low: b.low,
                close: b.close,
                volume: vol,
            });
        }
        Ok(crate::scanner::feed::BarVolumes {
            bars,
            candles,
            minutes: 5,
            source: crate::scanner::sources::WEBULL_SCANNER,
            tape: crate::scanner::feed::Tape::Whole,
            read_at: now,
        })
    }

    pub(crate) fn webull_scanner_minute_bars(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
        reserve: usize,
    ) -> Result<crate::scanner::feed::MinuteBars, String> {
        Self::scanner_budget_ok(reserve)?;
        let c = self.webull_data_client()?;
        let day_start = engine::calendar::scanner_day_start(now);
        let raw = c
            .stock_bars(symbol, Category::UsStock, "M1", 600, &Hours::EXTENDED)
            .map_err(|e| self.wpaper_scrub(&e))?;
        let bars = raw
            .into_iter()
            .filter_map(|b| {
                let at = DateTime::from_timestamp_millis(b.time_ms)?;
                (at >= day_start).then_some(crate::scanner::feed::MinuteBar {
                    at,
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                    volume: b.volume.unwrap_or(0.0),
                })
            })
            .collect();
        Ok(crate::scanner::feed::MinuteBars {
            bars,
            source: crate::scanner::sources::WEBULL_SCANNER,
            tape: crate::scanner::feed::Tape::Whole,
            read_at: now,
        })
    }

    pub(crate) async fn webull_bars_json(
        &self,
        sym: &str,
        size: &str,
        span: &str,
        ext: bool,
    ) -> Result<Value, ApiError> {
        let intra = size != "1d";
        if let Some(wb_sym) = crate::webull_crypto_of(sym) {
            let (ts, raw_count) = timespan_count(size, span, true).ok_or_else(|| {
                ApiError::bad(format!(
                    "{size} over {span}: not a pair the chart asks Webull"
                ))
            })?;
            let count = raw_count.min(1200);
            let key = format!("bars:crypto:{wb_sym}:{size}:{span}");
            if let Some(mut v) = self
                .webull
                .market
                .kept
                .get(&key, if intra { INTRADAY_KEEP } else { DAY_KEEP })
            {
                self.attach_volume_stats(sym, &mut v);
                return Ok(v);
            }
            let now = self.host.now();
            let read_at = Utc::now().to_rfc3339();
            let mut v = json!({
                "symbol": sym, "size": size, "span": span, "intraday": intra,
                "source": "webull", "ext": intra, "read_at_utc": now.to_rfc3339(),
            });
            let r = match self.webull_data_client() {
                Ok(c) => {
                    let s = wb_sym.clone();
                    off_task(move || c.other_bars(&s, Category::UsCrypto, ts, count)).await
                }
                Err(e) => Err(e),
            };
            match r {
                Ok(bars) => {
                    let list: Vec<Value> = bars
                        .iter()
                        .filter_map(|b| {
                            let secs = b.time_ms.div_euclid(1000);
                            let time = if intra {
                                json!(crate::ny_wall(secs))
                            } else {
                                let t = DateTime::<Utc>::from_timestamp(secs, 0)?;
                                json!(engine::calendar::ny(t).0.to_string())
                            };
                            let utc = if intra { json!(secs) } else { Value::Null };
                            Some(json!({"time": time, "utc": utc, "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume}))
                        })
                        .collect();
                    v["bars"] = json!(list);
                    v["src"] = json!(format!(
                        "Webull's crypto historical bars ({ts}, {count} bars, 24/7), read at {read_at}; shown only, never kept; times are New York's"
                    ));
                    self.webull.market.keep(key, v.clone());
                    self.attach_volume_stats(sym, &mut v);
                }
                Err(e) => {
                    v["bars"] = json!([]);
                    v["problem"] = json!(self.wpaper_scrub(&e));
                }
            }
            return Ok(v);
        }
        let ext = ext && intra;
        let (ts, count) = timespan_count(size, span, ext).ok_or_else(|| {
            ApiError::bad(format!(
                "{size} over {span}: not a pair the chart asks Webull"
            ))
        })?;
        let key = format!("bars:{sym}:{size}:{span}:{ext}");
        if let Some(mut v) = self
            .webull
            .market
            .kept
            .get(&key, if intra { INTRADAY_KEEP } else { DAY_KEEP })
        {
            self.attach_volume_stats(sym, &mut v);
            return Ok(v);
        }
        let now = self.host.now();
        let read_at = Utc::now().to_rfc3339();
        let mut v = json!({
            "symbol": sym, "size": size, "span": span, "intraday": intra,
            "source": "webull", "ext": ext, "read_at_utc": now.to_rfc3339(),
        });
        let mut with_ovn = ext && self.webull.market.try_overnight();
        let r = match self.webull_data_client() {
            Ok(c) => {
                let s = sym.to_string();
                let h = session_hours(ext, with_ovn);
                let c2 = Arc::clone(&c);
                let first =
                    off_task(move || c2.stock_bars(&s, Category::UsStock, ts, count, &h)).await;
                match first {
                    Err(ref e) if with_ovn && webull::market::needs_overnight_sub(e) => {
                        self.webull.market.note_ovn_denied();
                        with_ovn = false;
                        let s = sym.to_string();
                        let h = session_hours(ext, false);
                        off_task(move || c.stock_bars(&s, Category::UsStock, ts, count, &h)).await
                    }
                    other => other,
                }
            }
            Err(e) => Err(e),
        };
        match r {
            Ok(bars) => {
                let list: Vec<Value> = bars
                    .iter()
                    .filter_map(|b| {
                        let secs = b.time_ms.div_euclid(1000);
                        let time = if intra {
                            json!(crate::ny_wall(secs))
                        } else {
                            let t = DateTime::<Utc>::from_timestamp(secs, 0)?;
                            json!(engine::calendar::ny(t).0.to_string())
                        };
                        let utc = if intra { json!(secs) } else { Value::Null };
                        Some(json!({"time": time, "utc": utc, "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume}))
                    })
                    .collect();
                v["bars"] = json!(list);
                v["src"] = json!(format!(
                    "Webull's \"List Stock Historical Bars\" ({ts}, {count} bars{}), read at {read_at}; shown only, never kept; times are New York's; daily bars forward-adjusted, minute bars as traded (Webull's words)",
                    if !ext {
                        ", regular hours"
                    } else if with_ovn {
                        ", pre-market, regular, after hours and overnight"
                    } else {
                        ", pre-market, regular and after hours (overnight not subscribed on Webull API)"
                    }
                ));
                crate::scanner::view::add_session_marks(&mut v);
                if !intra {
                    self.record_day_vols(sym, crate::schwab_market::parse_daily_vols(&v));
                }
                self.webull.market.keep(key, v.clone());
                self.attach_volume_stats(sym, &mut v);
            }
            Err(e) => {
                v["bars"] = json!([]);
                v["problem"] = json!(self.wpaper_scrub(&e));
            }
        }
        Ok(v)
    }

    pub(crate) async fn webull_crypto_quotes_json(
        &self,
        symbols: &[String],
    ) -> Result<Vec<Value>, String> {
        self.webull_quotes_json(symbols, Category::UsCrypto).await
    }

    pub(crate) async fn webull_stock_quotes_json(
        &self,
        symbols: &[String],
    ) -> Result<Vec<Value>, String> {
        self.webull_quotes_json(symbols, Category::UsStock).await
    }

    /// The same for a look that is no stop's. What it reads is not kept: a stop that asks a moment
    /// later gets a price of its own, not this one.
    pub(crate) async fn webull_stock_quotes_apart(
        &self,
        symbols: &[String],
    ) -> Result<Vec<Value>, String> {
        self.webull_quotes_read(symbols, Category::UsStock, false)
            .await
    }

    pub(crate) async fn webull_quotes_json(
        &self,
        symbols: &[String],
        category: Category,
    ) -> Result<Vec<Value>, String> {
        self.webull_quotes_read(symbols, category, true).await
    }

    async fn webull_quotes_read(
        &self,
        symbols: &[String],
        category: Category,
        keep: bool,
    ) -> Result<Vec<Value>, String> {
        let mut ordered: Vec<String> = Vec::with_capacity(symbols.len());
        for raw in symbols {
            let sym = raw.to_ascii_uppercase();
            if !ordered.contains(&sym) {
                ordered.push(sym);
            }
        }
        let ordered_out = |hits: &HashMap<String, Value>| -> Vec<Value> {
            ordered
                .iter()
                .filter_map(|sym| hits.get(sym).cloned())
                .collect()
        };
        let mut hits: HashMap<String, Value> = HashMap::new();
        let mut missing: Vec<String> = Vec::new();
        for sym in &ordered {
            if let Some(v) = self.webull.market.kept_quote(category, sym, QUOTE_KEEP) {
                hits.insert(sym.clone(), v);
            } else {
                missing.push(sym.clone());
            }
        }
        if missing.is_empty() {
            return Ok(ordered_out(&hits));
        }
        let (used, ceiling, cooling) = webull::data_budget();
        if cooling.is_some() || used >= ceiling.saturating_sub(QUOTE_RESERVE) {
            let mut stale_hits: HashMap<String, Value> = hits.clone();
            let mut all_covered = true;
            for sym in &missing {
                if let Some(v) = self
                    .webull
                    .market
                    .kept_quote(category, sym, QUOTE_STALE_KEEP)
                {
                    stale_hits.insert(sym.clone(), v);
                } else {
                    all_covered = false;
                }
            }
            if all_covered || (cooling.is_some() && !stale_hits.is_empty()) {
                return Ok(ordered_out(&stale_hits));
            }
        }
        let c = self.webull_data_client()?;
        let syms = missing.clone();
        let read_at = Utc::now().to_rfc3339();
        let fetched_res = match category {
            Category::UsStock | Category::UsEtf => {
                let with_ovn = self.webull.market.try_overnight();
                let s1 = syms.clone();
                let c1 = Arc::clone(&c);
                let first = off_task(move || {
                    let r: Vec<&str> = s1.iter().map(String::as_str).collect();
                    c1.stock_snapshots_with_overnight(&r, category, with_ovn)
                })
                .await;
                match first {
                    Err(ref e) if with_ovn && webull::market::needs_overnight_sub(e) => {
                        self.webull.market.note_ovn_denied();
                        off_task(move || {
                            let r: Vec<&str> = syms.iter().map(String::as_str).collect();
                            c.stock_snapshots_with_overnight(&r, category, false)
                        })
                        .await
                    }
                    other => other,
                }
            }
            _ => {
                off_task(move || {
                    let s: Vec<&str> = syms.iter().map(String::as_str).collect();
                    c.other_snapshots(&s, category)
                })
                .await
            }
        };
        let list = match fetched_res {
            Ok(list) => list,
            Err(e) => {
                for sym in &missing {
                    if let Some(v) = self
                        .webull
                        .market
                        .kept_quote(category, sym, QUOTE_STALE_KEEP)
                    {
                        hits.insert(sym.clone(), v);
                    }
                }
                if !hits.is_empty() {
                    return Ok(ordered_out(&hits));
                }
                return Err(self.wpaper_scrub(&e));
            }
        };
        let fetched: Vec<Value> = list
            .iter()
            .map(|q| {
                json!({
                    "symbol": q.symbol, "last": q.price, "bid": q.bid, "ask": q.ask,
                    "bid_size": q.bid_size, "ask_size": q.ask_size, "close": q.pre_close,
                    "open": q.open, "high": q.high, "low": q.low, "volume": q.volume,
                    "change_ratio": q.change_ratio, "last_trade_ms": q.last_trade_ms,
                    "ext_trade_ms": q.ext_trade_ms, "overnight_trade_ms": q.ovn_trade_ms,
                    "quote_time_ms": q.quote_time_ms,
                    "ext_last": q.ext_price, "overnight_last": q.ovn_price,
                    "overnight_bid": q.ovn_bid, "overnight_ask": q.ovn_ask,
                    "open_interest": q.open_interest, "source": "webull", "read_at": read_at,
                    "src": format!("Webull's snapshot ({}), read at {read_at}", category.word()),
                })
            })
            .collect();
        if keep {
            self.webull.market.keep_quotes(category, &fetched);
        }
        for v in fetched {
            if let Some(sym) = v.get("symbol").and_then(Value::as_str) {
                hits.insert(sym.to_ascii_uppercase(), v);
            }
        }
        Ok(ordered_out(&hits))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteQuery {
    symbols: String,
    #[serde(default)]
    market: Option<String>,
}

fn category_of(market: Option<&str>) -> Result<Category, ApiError> {
    match market.unwrap_or("stock") {
        "stock" => Ok(Category::UsStock),
        "etf" => Ok(Category::UsEtf),
        "crypto" => Ok(Category::UsCrypto),
        "futures" => Ok(Category::UsFutures),
        _ => Err(ApiError::bad("market: stock, etf, crypto or futures")),
    }
}

pub async fn quotes<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<QuoteQuery>,
) -> Answer {
    app.require(&headers)?;
    let symbols: Vec<String> = q
        .symbols
        .split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    if symbols.is_empty()
        || symbols.len() > 20
        || !symbols
            .iter()
            .all(|s| crate::symbol_ok(s) || crate::crypto_pair_of(s).is_some())
    {
        return Err(ApiError::bad("1 to 20 symbols"));
    }
    let category =
        if q.market.is_none() && symbols.iter().all(|s| crate::crypto_pair_of(s).is_some()) {
            Category::UsCrypto
        } else {
            category_of(q.market.as_deref())?
        };
    if category == Category::UsCrypto {
        let mut back: HashMap<String, Vec<String>> = HashMap::new();
        let mut ask: Vec<String> = Vec::new();
        for s in &symbols {
            let wb = crate::webull_crypto_of(s).unwrap_or_else(|| s.clone());
            back.entry(wb.clone()).or_default().push(s.clone());
            if !ask.contains(&wb) {
                ask.push(wb);
            }
        }
        return Ok(Json(match app.webull_quotes_json(&ask, category).await {
            Ok(list) => {
                let mut out: Vec<Value> = Vec::new();
                for v in list {
                    let wb_sym = v
                        .get("symbol")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_uppercase();
                    if let Some(origs) = back.get(&wb_sym) {
                        for orig in origs {
                            let mut item = v.clone();
                            item["symbol"] = json!(orig);
                            out.push(item);
                        }
                    } else {
                        out.push(v);
                    }
                }
                json!({"quotes": out})
            }
            Err(e) => json!({"quotes": [], "problem": e}),
        }));
    }
    Ok(Json(
        match app.webull_quotes_json(&symbols, category).await {
            Ok(list) => json!({"quotes": list}),
            Err(e) => json!({"quotes": [], "problem": e}),
        },
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicksQuery {
    symbol: String,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    ext: Option<String>,
}

/// Recent stock trades from Webull OpenAPI for sub-minute historical backfill.
pub async fn ticks<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TicksQuery>,
) -> Answer {
    app.require(&headers)?;
    let sym = q.symbol.trim().to_ascii_uppercase();
    if !crate::symbol_ok(&sym) {
        return Err(ApiError::bad("not a symbol"));
    }
    let count = q.count.unwrap_or(500).clamp(1, 1000);
    let ext = q.ext.as_deref() != Some("0");
    let key = format!("ticks:{sym}:{count}:{ext}");
    if let Some(v) = app.webull.market.kept.get(&key, TICKS_KEEP) {
        return Ok(Json(v));
    }
    let read_at = Utc::now().to_rfc3339();
    let with_ovn = ext && app.webull.market.try_overnight();
    let r = match app.webull_data_client() {
        Ok(c) => {
            let s = sym.clone();
            let h = session_hours(ext, with_ovn);
            let c2 = Arc::clone(&c);
            let first = off_task(move || c2.stock_ticks(&s, count, &h)).await;
            match first {
                Err(ref e) if with_ovn && webull::market::needs_overnight_sub(e) => {
                    app.webull.market.note_ovn_denied();
                    let s = sym.clone();
                    let h = session_hours(ext, false);
                    off_task(move || c.stock_ticks(&s, count, &h)).await
                }
                other => other,
            }
        }
        Err(e) => Err(e),
    };
    let v = match r {
        Ok(mut rows) => {
            rows.reverse();
            rows.sort_by_key(|t| t.time_ms);
            let ticks: Vec<Value> = rows
                .into_iter()
                .map(|t| {
                    json!({
                        "time_ms": t.time_ms,
                        "price": t.price,
                        "volume": t.volume,
                        "side": t.side,
                        "session": t.session,
                    })
                })
                .collect();
            let v = json!({
                "symbol": sym,
                "ticks": ticks,
                "source": "webull",
                "read_at": read_at,
            });
            app.webull.market.keep(key, v.clone());
            v
        }
        Err(e) => json!({
            "symbol": sym,
            "ticks": [],
            "source": "webull",
            "read_at": read_at,
            "problem": app.wpaper_scrub(&e),
        }),
    };
    Ok(Json(v))
}

/// The scanner's daily list copied to a Webull watchlist: list, create, add
/// and delete watchlists, nothing else.
pub(crate) struct ListCopy<'a, P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    pub &'a Inner<P, M>,
);

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// The daily list's Webull copier, or why the token cannot be used.
    pub(crate) fn daily_list_copier(&self) -> Result<ListCopy<'_, P, M>, String> {
        usable_token(self).map(|_| ListCopy(self))
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> crate::scanner::daily::Copier
    for ListCopy<'_, P, M>
{
    fn lists(&self) -> Result<Vec<(String, String)>, String> {
        let c = self.0.webull_data_client()?;
        c.wl_lists()
            .map(|v| v.into_iter().map(|l| (l.id, l.name)).collect())
            .map_err(|e| self.0.wpaper_scrub(&e))
    }

    fn create(&self, name: &str) -> Result<Option<String>, crate::scanner::daily::CreateErr> {
        use crate::scanner::daily::CreateErr;
        let c = self
            .0
            .webull_data_client()
            .map_err(|e| CreateErr::Refused(format!("not asked: {e}")))?;
        c.wl_create(name)
            .map_err(|e| CreateErr::of(&e, self.0.wpaper_scrub(&e)))
    }

    fn add(&self, id: &str, symbols: &[String]) -> Result<(), String> {
        let c = self.0.webull_data_client()?;
        let s: Vec<&str> = symbols.iter().map(String::as_str).collect();
        c.wl_add(id, &s).map_err(|e| self.0.wpaper_scrub(&e))
    }

    fn delete(&self, id: &str) -> Result<(), String> {
        let c = self.0.webull_data_client()?;
        c.wl_delete(id).map_err(|e| self.0.wpaper_scrub(&e))
    }
}

pub(crate) fn webull_quote_to_print(
    q: &webull::market::Quote,
    now: DateTime<Utc>,
) -> Option<crate::scanner::feed::Print> {
    let pos = |v: Option<f64>| v.filter(|x| x.is_finite() && *x > 0.0);
    let (last, bid, ask, ts) = match engine::calendar::session_phase(now) {
        engine::calendar::Phase::Pre | engine::calendar::Phase::Post => (
            pos(q.ext_price).or_else(|| pos(q.price)),
            pos(q.bid),
            pos(q.ask),
            q.ext_trade_ms.or(q.last_trade_ms).or(q.quote_time_ms),
        ),
        engine::calendar::Phase::Night | engine::calendar::Phase::Closed => (
            pos(q.ovn_price)
                .or_else(|| pos(q.ext_price))
                .or_else(|| pos(q.price)),
            pos(q.ovn_bid).or_else(|| pos(q.bid)),
            pos(q.ovn_ask).or_else(|| pos(q.ask)),
            q.ovn_trade_ms
                .or(q.ext_trade_ms)
                .or(q.last_trade_ms)
                .or(q.quote_time_ms),
        ),
        engine::calendar::Phase::Regular => (
            pos(q.price).or_else(|| pos(q.ext_price)),
            pos(q.bid),
            pos(q.ask),
            q.last_trade_ms.or(q.quote_time_ms),
        ),
    };
    if last.is_none() && bid.is_none() && ask.is_none() {
        return None;
    }
    // Until the first regular trade the day's fields are still the last session's.
    let today = engine::calendar::scanner_day(now);
    let day_of = |ms: Option<i64>| {
        let at = ms.and_then(DateTime::from_timestamp_millis);
        at.map(engine::calendar::scanner_day)
    };
    let old = engine::calendar::is_trading_day(today)
        && day_of(q.last_trade_ms).is_some_and(|d| d < today);
    let volume = |v: Option<f64>| v.filter(|v| v.is_finite() && *v >= 0.0);
    let extended = |from: DateTime<Utc>| {
        let at = q.ext_trade_ms.and_then(DateTime::from_timestamp_millis);
        volume(q.ext_volume).filter(|v| *v > 0.0 && at.is_some_and(|t| t >= from))
    };
    let close = engine::calendar::close_time(today);
    let close = engine::calendar::ny_time(today, close.hour(), close.minute());
    // The day's volume has the trades before the open in it, but none after the close.
    let day_volume = if old {
        extended(engine::calendar::scanner_day_start(now))
    } else {
        volume(q.volume).map(|v| v + extended(close).unwrap_or(0.0))
    };
    let of_day = |v: Option<f64>| pos(v).filter(|_| !old);
    let prev_close = pos(if old { q.close } else { q.pre_close });
    let change_pct = match (last, prev_close) {
        (Some(l), Some(c)) => Some((l - c) / c * 100.0),
        _ if old => None,
        _ => q.change_ratio.filter(|r| r.is_finite()).map(|r| r * 100.0),
    };
    Some(crate::scanner::feed::Print {
        symbol: q.symbol.to_ascii_uppercase(),
        last,
        bid,
        ask,
        prev_close,
        change_pct,
        volume: day_volume,
        high: of_day(q.high),
        low: of_day(q.low),
        open: of_day(q.open),
        week52_high: None,
        week52_low: None,
        regular_last: pos(q.price),
        print_at: ts.and_then(DateTime::from_timestamp_millis),
        realtime: Some(true),
        exchange: None,
        asset_sub_type: None,
        source: crate::scanner::sources::WEBULL_SCANNER,
        tape: crate::scanner::feed::Tape::Whole,
        read_at: now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reserve_is_left_to_those_it_is_for() {
        assert!(spares((89, 150, None), 60));
        assert!(!spares((90, 150, None), 60));
        assert!(!spares((0, 150, Some(5)), 60));
    }

    #[test]
    fn each_chart_pair_maps_to_a_documented_timespan_within_its_count() {
        for (size, span) in PAIRS {
            for ext in [false, true] {
                let (ts, n) = timespan_count(size, span, ext).unwrap();
                assert!(webull::market::TIMESPANS.contains(&ts), "{ts}");
                assert!(n >= 1, "{size} {span}");
            }
        }
        assert_eq!(timespan_count("1m", "1 D", true), Some(("M1", 1440)));
        assert_eq!(timespan_count("1d", "1 Y", false), Some(("D", 252)));
        assert!(timespan_count("10m", "1 D", false).is_none());
        assert!(timespan_count("1d", "10 Y", false).is_none());
    }

    #[test]
    fn the_token_file_is_owner_only_and_read_back_only_so() {
        let d = tempfile::tempdir().unwrap();
        let t = "0123456789abcdef0123456789abcdef";
        assert_eq!(kept_token(d.path()), None);
        write_token(d.path(), t).unwrap();
        assert_eq!(kept_token(d.path()).as_deref(), Some(t));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let p = dir(d.path()).join(FILE);
            assert_eq!(
                std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(dir(d.path()))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(kept_token(d.path()), None);
        }
        assert!(DIR.starts_with("data/") && FILE.ends_with(".key"));
        assert!(tmp_name(4242, 7).ends_with(".key") && tmp_name(4242, 7).starts_with('.'));
        assert_ne!(tmp_name(4242, 7), tmp_name(4242, 8));
    }

    #[test]
    fn a_failed_token_write_removes_its_temporary_file() {
        let d = tempfile::tempdir().unwrap();
        let w = dir(d.path());
        std::fs::create_dir_all(w.join(FILE)).unwrap();
        let t = "0123456789abcdef0123456789abcdef";
        assert!(write_token(d.path(), t).is_err());
        let left: Vec<String> = std::fs::read_dir(&w)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(left, vec![FILE.to_string()]);
        assert!(w.join(FILE).is_dir());
    }

    #[test]
    fn a_start_deletes_left_temporary_token_files_and_keeps_the_token() {
        let d = tempfile::tempdir().unwrap();
        let t = "0123456789abcdef0123456789abcdef";
        sweep_leftovers(d.path());
        write_token(d.path(), t).unwrap();
        let w = dir(d.path());
        for left in [tmp_name(77, 3), ".token.key.88".to_string()] {
            std::fs::write(w.join(&left), t).unwrap();
        }
        std::fs::write(w.join("notes.txt"), "x").unwrap();
        sweep_leftovers(d.path());
        let mut names: Vec<String> = std::fs::read_dir(&w)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(names, vec!["notes.txt".to_string(), FILE.to_string()]);
        assert_eq!(kept_token(d.path()).as_deref(), Some(t));
    }

    #[test]
    fn this_module_has_no_way_to_an_order() {
        let src = include_str!("webull_market.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        for banned in [
            ".place(",
            ".cancel(",
            "Call::Place",
            "Call::Cancel",
            "wpaper_take",
            "wpaper_hold",
            "OrderSpec",
        ] {
            assert!(!code.contains(banned), "webull_market.rs mentions {banned}");
        }
    }

    #[test]
    fn session_hours_selects_rth_extended_or_all() {
        assert_eq!(session_hours(false, true), vec![Hours::Rth]);
        assert_eq!(session_hours(true, false), Hours::EXTENDED.to_vec());
        assert_eq!(session_hours(true, true), Hours::ALL.to_vec());
    }

    #[test]
    fn webull_quote_to_print_picks_session_price_and_change_pct() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let q = webull::market::Quote {
            symbol: "atpc".into(),
            price: Some(1.50),
            pre_close: Some(1.00),
            bid: Some(1.48),
            ask: Some(1.52),
            ext_price: Some(1.75),
            ovn_price: Some(1.90),
            ovn_bid: Some(1.88),
            ovn_ask: Some(1.92),
            volume: Some(123_456.0),
            ..Default::default()
        };
        let pre = webull_quote_to_print(&q, engine::calendar::ny_time(day, 8, 15)).unwrap();
        assert_eq!(pre.symbol, "ATPC");
        assert_eq!(pre.last, Some(1.75));
        assert_eq!(pre.change_pct, Some(75.0));
        assert_eq!(pre.source, crate::scanner::sources::WEBULL_SCANNER);

        let reg = webull_quote_to_print(&q, engine::calendar::ny_time(day, 10, 30)).unwrap();
        assert_eq!(reg.last, Some(1.50));
        assert_eq!(reg.change_pct, Some(50.0));

        let ovn = webull_quote_to_print(&q, engine::calendar::ny_time(day, 22, 0)).unwrap();
        assert_eq!(ovn.last, Some(1.90));
        assert_eq!((ovn.bid, ovn.ask), (Some(1.88), Some(1.92)));
    }

    #[test]
    fn webull_numbers_of_the_last_session_are_not_taken_for_todays() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let ny = |d: i64, h, m| engine::calendar::ny_time(day + chrono::Duration::days(d), h, m);
        let ms = |t: DateTime<Utc>| Some(t.timestamp_millis());
        let q = webull::market::Quote {
            symbol: "JUNS".into(),
            price: Some(2.06),
            close: Some(2.00),
            pre_close: Some(1.52),
            open: Some(1.60),
            high: Some(2.40),
            low: Some(1.50),
            volume: Some(9_000_000.0),
            last_trade_ms: ms(ny(-1, 15, 59)),
            ext_price: Some(2.06),
            ext_trade_ms: ms(ny(0, 8, 40)),
            ext_volume: Some(40_000.0),
            ..Default::default()
        };
        let pre = webull_quote_to_print(&q, ny(0, 8, 41)).unwrap();
        assert_eq!((pre.last, pre.prev_close), (Some(2.06), Some(2.00)));
        assert!((pre.change_pct.unwrap() - 3.0).abs() < 1e-9, "{pre:?}");
        assert_eq!(pre.volume, Some(40_000.0));
        assert_eq!((pre.open, pre.high, pre.low), (None, None, None));

        let quiet = webull::market::Quote {
            ext_trade_ms: ms(ny(-1, 18, 0)),
            ..q.clone()
        };
        let quiet = webull_quote_to_print(&quiet, ny(0, 8, 41)).unwrap();
        assert_eq!(quiet.volume, None, "yesterday's evening is not today");

        let traded = webull::market::Quote {
            last_trade_ms: ms(ny(0, 15, 59)),
            ext_trade_ms: ms(ny(0, 17, 0)),
            ext_volume: Some(12_400_000.0),
            volume: Some(7_945.0),
            ..q.clone()
        };
        let post = webull_quote_to_print(&traded, ny(0, 17, 1)).unwrap();
        assert_eq!(post.prev_close, Some(1.52));
        assert_eq!(
            post.volume,
            Some(12_407_945.0),
            "the day goes on after the close"
        );
        assert_eq!(post.high, Some(2.40));

        let early = webull::market::Quote {
            ext_trade_ms: ms(ny(0, 9, 29)),
            ..traded.clone()
        };
        for (h, m) in [(15, 59), (16, 1)] {
            let p = webull_quote_to_print(&early, ny(0, h, m)).unwrap();
            assert_eq!(p.volume, Some(7_945.0), "the early trades are in it");
        }

        // On a day without trading the last session stays on the page.
        let saturday = webull_quote_to_print(&traded, ny(4, 11, 0)).unwrap();
        assert_eq!(saturday.prev_close, Some(1.52));
    }
}
