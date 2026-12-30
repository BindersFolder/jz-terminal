use std::net::SocketAddr;
use std::path::Path;

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::Utc;
use engine::OrderPort;
use serde::Deserialize;
use serde_json::{Value, json};
use station_core::{Mode, envfile, live_login};

use super::{Answer, ApiError, App, Inner};
use alerts::Messenger;

pub const NAMES: &[&str] = &[
    "telegram",
    "bigdata",
    "finnhub",
    "wirealpha",
    "marketnews",
    "alpaca",
    "webull",
    "browserbase",
    "kalshi_demo",
    "kalshi_live",
    "schwab",
    "paper_pin",
    "live_login",
];

const LIVE_FILES: [&str; 2] = ["user.env", "password"];

pub fn title(name: &str) -> &'static str {
    match name {
        "telegram" => "Telegram",
        "bigdata" => "Bigdata.com",
        "finnhub" => "Finnhub",
        "wirealpha" => "WireAlpha",
        "marketnews" => "MarketNewsAPI",
        "alpaca" => "Alpaca",
        "webull" => "Webull",
        "browserbase" => "Browserbase",
        "kalshi_demo" => "Kalshi Demo key",
        "kalshi_live" => "Kalshi Live key",
        "schwab" => "Schwab",
        "paper_pin" => "IBKR paper account pin",
        "live_login" => "IBKR live login",
        _ => "that login",
    }
}

pub enum Check {
    Ok,
    Wrong(String),
    Blip(String),
}

pub fn telegram_check(e: &str) -> Check {
    if ["HTTP 400", "HTTP 401", "HTTP 403", "HTTP 404"]
        .iter()
        .any(|c| e.contains(c))
    {
        Check::Wrong(e.to_string())
    } else {
        Check::Blip(e.to_string())
    }
}

pub fn vendor_check(e: &str) -> Check {
    if e.starts_with("HTTP 401") || e.starts_with("HTTP 403") {
        Check::Wrong(e.to_string())
    } else {
        Check::Blip(e.to_string())
    }
}

fn kalshi_clock(words: &str) -> bool {
    words.contains("request's time")
}

pub fn kalshi_check(detail: &str) -> Check {
    let refused = [
        "Kalshi refused",
        "Kalshi does not know this key ID",
        "Kalshi knows this key ID",
        "not a valid key ID",
        "this key may not trade",
    ]
    .iter()
    .any(|w| detail.contains(w));
    if refused && !kalshi_clock(detail) {
        Check::Wrong(detail.to_string())
    } else {
        Check::Blip(detail.to_string())
    }
}

fn file_stamp(paths: &[std::path::PathBuf]) -> Option<String> {
    use std::os::unix::fs::MetadataExt as _;
    let mut out = Vec::new();
    for p in paths {
        let m = std::fs::metadata(p).ok()?;
        let t = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        out.push(format!("{}:{t}", m.ino()));
    }
    Some(out.join("/"))
}

fn newest(paths: &[std::path::PathBuf]) -> Option<chrono::DateTime<Utc>> {
    paths
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok()?.modified().ok())
        .max()
        .map(chrono::DateTime::<Utc>::from)
}

fn live_paths(root: &Path) -> Vec<std::path::PathBuf> {
    LIVE_FILES
        .iter()
        .map(|f| live_login::dir(root).join(f))
        .collect()
}

fn kalshi_site(name: &str) -> Option<kalshi::Site> {
    match name {
        "kalshi_demo" => Some(kalshi::Site::Demo),
        "kalshi_live" => Some(kalshi::Site::Live),
        _ => None,
    }
}

fn env_fields(name: &str) -> &'static [&'static str] {
    match name {
        "telegram" => &["TELEGRAM_BOT_TOKEN", "TELEGRAM_CHAT_ID"],
        "bigdata" => &["BIGDATA_API_KEY"],
        "finnhub" => &["FINNHUB_API_KEY"],
        "wirealpha" => &["WIREALPHA_API_KEY"],
        "marketnews" => &["MARKETNEWSAPI_KEY"],
        "alpaca" => &["ALPACA_KEY_ID", "ALPACA_SECRET_KEY"],
        "webull" => &["WEBULL_APP_KEY", "WEBULL_APP_SECRET"],
        "browserbase" => &["BROWSERBASE_API_KEY", "BROWSERBASE_PROJECT_ID"],
        "paper_pin" => &["IBKR_PAPER_ACCOUNT"],
        _ => &[],
    }
}

fn parse_at(v: &Value) -> Option<chrono::DateTime<Utc>> {
    chrono::DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

pub fn env_stamp(root: &Path, name: &str) -> Option<String> {
    let env = station_core::Env::load(root).ok()?;
    let fields = env_fields(name);
    let needed = if name == "browserbase" {
        &fields[..1]
    } else {
        fields
    };
    if !needed.iter().all(|k| env.is_set(k)) {
        return None;
    }
    let vals: Vec<Value> = fields
        .iter()
        .map(|k| json!(env.secret(k).map(|x| x.expose().to_string())))
        .collect();
    Some(station_core::version::version_id(&json!(vals)))
}

pub fn mark_for(st: &store::Store, name: &str, stamp: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(&st.setup_test(name).ok().flatten()?).ok()?;
    (v["stamp"].as_str() == Some(stamp)).then_some(v)
}

pub fn env_login_connected(root: &Path, st: &store::Store, name: &str) -> bool {
    env_stamp(root, name)
        .and_then(|s| mark_for(st, name, &s))
        .is_some_and(|m| m["state"] == "ok")
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn key_stamp_of(&self, name: &str) -> Option<String> {
        let root = &self.root;
        match name {
            "telegram" | "bigdata" | "browserbase" | "finnhub" | "wirealpha" | "marketnews"
            | "alpaca" | "webull" => env_stamp(root, name),
            "paper_pin" => {
                let env = station_core::Env::load(root).ok()?;
                env.plain("IBKR_PAPER_ACCOUNT")
                    .map(|a| station_core::live::mask(&a))
            }
            "kalshi_demo" | "kalshi_live" => {
                let site = kalshi_site(name)?;
                kalshi::is_set(root, site).then(|| kalshi::key_stamp(root, site))
            }
            "schwab" => file_stamp(&[root.join(schwab::keep::DIR).join("app.key")]),
            "live_login" => {
                if !live_login::is_set(root) {
                    return None;
                }
                file_stamp(&live_paths(root))
            }
            _ => None,
        }
    }

    fn left(&self, name: &str) -> bool {
        let root = &self.root;
        let any = |ps: Vec<std::path::PathBuf>| ps.iter().any(|p| p.symlink_metadata().is_ok());
        match name {
            "telegram" | "bigdata" | "browserbase" | "paper_pin" | "finnhub" | "wirealpha"
            | "marketnews" | "alpaca" | "webull" => {
                let Ok(env) = station_core::Env::load(root) else {
                    return false;
                };
                env_fields(name)
                    .iter()
                    .any(|k| env.is_set(k) || env.plain(k).is_some())
            }
            "kalshi_demo" | "kalshi_live" => {
                let d = root
                    .join(kalshi::DIR)
                    .join(kalshi_site(name).expect("kalshi").dir());
                any(["key_id", "private_key.pem"]
                    .iter()
                    .flat_map(|f| {
                        let p = d.join(f);
                        [p.with_extension("new"), p.with_extension("old"), p]
                    })
                    .collect())
            }
            "schwab" => {
                let d = root.join(schwab::keep::DIR);
                let h = schwab::helper::dir(root);
                any(vec![
                    d.join("app.key"),
                    d.join("tokens.key"),
                    h.join(schwab::helper::CREDENTIALS),
                    h.join(schwab::helper::TOKEN),
                ])
            }
            "live_login" => any(live_paths(root)),
            _ => false,
        }
    }

    pub(crate) fn login_mark(&self, name: &str) -> Option<Value> {
        let stamp = self.key_stamp_of(name)?;
        mark_for(self.store(), name, &stamp)
    }

    pub(crate) fn checked(&self, name: &str, c: Check) {
        self.checked_at(name, c, Utc::now());
    }

    pub(crate) fn test_begins(&self, name: &str) -> Option<String> {
        self.key_stamp_of(name)
    }

    pub(crate) fn keep_test(&self, name: &str, began: Option<String>, c: Check) {
        let Some(began) = began else {
            return;
        };
        if self.key_stamp_of(name).as_deref() == Some(began.as_str()) {
            self.keep_check(name, c, Utc::now(), began);
        }
    }

    fn checked_at(&self, name: &str, c: Check, at: chrono::DateTime<Utc>) {
        let Some(stamp) = self.key_stamp_of(name) else {
            return;
        };
        self.keep_check(name, c, at, stamp);
    }

    fn keep_check(&self, name: &str, c: Check, at: chrono::DateTime<Utc>, stamp: String) {
        let prev = self.login_mark(name);
        let was_ok = prev.as_ref().is_some_and(|p| p["state"] == "ok");
        let at_s = at.to_rfc3339();
        let v = match c {
            Check::Ok => {
                let since = prev
                    .as_ref()
                    .filter(|_| was_ok)
                    .and_then(|p| {
                        p.get("since")
                            .filter(|s| s.is_string())
                            .or(p.get("at"))
                            .cloned()
                    })
                    .unwrap_or_else(|| json!(at_s));
                json!({"state": "ok", "at": at_s, "since": since, "why": "", "stamp": stamp})
            }
            Check::Blip(why) if was_ok => {
                let mut p = prev.unwrap_or_default();
                p["blip"] = json!({"at": at_s, "why": why});
                p
            }
            Check::Wrong(why) | Check::Blip(why) => {
                json!({"state": "failed", "at": at_s, "why": why, "stamp": stamp})
            }
        };
        let _ = self.store().set_setup_test(name, Some(&v.to_string()));
    }

    pub(crate) fn forget_login(&self, name: &str) {
        let _ = self.store().set_setup_test(name, None);
    }

    fn observe_live(&self) {
        let Some(saved) = newest(&live_paths(&self.root)) else {
            return;
        };
        let Some((word, rest)) = engine::live_gateway::state(&self.root) else {
            return;
        };
        let (when, detail) = rest.split_once(' ').unwrap_or((rest.as_str(), ""));
        let Some(when) = chrono::DateTime::parse_from_rfc3339(when)
            .ok()
            .map(|t| t.with_timezone(&Utc))
        else {
            return;
        };
        if when + chrono::Duration::seconds(1) < saved {
            return;
        }
        let mark = self.login_mark("live_login");
        let last = mark.as_ref().and_then(|m| parse_at(&m["at"]));
        if last.is_some_and(|l| l >= when) {
            return;
        }
        match word.as_str() {
            "ok" => self.checked_at("live_login", Check::Ok, when),
            "failed" => self.checked_at(
                "live_login",
                Check::Wrong(format!("the last live login did not succeed ({detail})")),
                when,
            ),
            _ => {}
        }
    }

    fn observe_kalshi(&self) {
        let site = kalshi::site_in_use(self.store());
        let name = match site {
            kalshi::Site::Demo => "kalshi_demo",
            kalshi::Site::Live => "kalshi_live",
        };
        let k = kalshi::status(&self.root, self.store());
        if k["state"] != "failed" {
            return;
        }
        let Some(failed_at) = parse_at(&k["tested_at"]) else {
            return;
        };
        let Some(mark) = self.login_mark(name) else {
            return;
        };
        let seen = [parse_at(&mark["at"]), parse_at(&mark["blip"]["at"])]
            .into_iter()
            .flatten()
            .max();
        if seen.is_some_and(|s| s >= failed_at) {
            return;
        }
        let why = k["reason"].as_str().unwrap_or("Kalshi refused the key");
        if kalshi_clock(why) {
            self.checked_at(name, Check::Blip(why.to_string()), failed_at);
        } else {
            self.checked_at(name, Check::Wrong(why.to_string()), failed_at);
        }
    }

    pub(crate) fn login_state(&self, name: &str) -> Value {
        if name == "live_login" {
            self.observe_live();
        }
        if kalshi_site(name).is_some() {
            self.observe_kalshi();
        }
        let src = format!(
            "screen mark setup_test:{name} (no part of the login; a stamp of what was saved)"
        );
        if self.key_stamp_of(name).is_none() {
            if self.left(name) {
                return json!({"name": name, "title": title(name), "state": "saved", "partial": true,
                              "why": "only part of it is there (a removal that stopped half way, or a part saved alone): Disconnect removes what is left", "src": src});
            }
            return json!({"name": name, "title": title(name), "state": "not_set", "src": src});
        }
        let mark = self.login_mark(name);
        if name == "schwab" {
            let tokens = schwab::keep::tokens(&self.root);
            let signed_in = tokens
                .as_ref()
                .is_some_and(|t| t.refresh_until > Utc::now());
            if !signed_in {
                if mark.is_some() {
                    self.forget_login(name);
                }
                return json!({"name": name, "title": title(name), "state": "saved",
                              "why": "not signed in: sign in, then Test", "src": src});
            }
        }
        match mark {
            Some(m) if m["state"] == "ok" => json!({
                "name": name, "title": title(name), "state": "connected",
                "since": m.get("since").filter(|s| s.is_string()).unwrap_or(&m["at"]),
                "checked": m["at"],
                "blip": m.get("blip"),
                "src": src,
            }),
            Some(m) => json!({
                "name": name, "title": title(name), "state": "saved",
                "why": m["why"], "at": m["at"], "src": src,
            }),
            None => json!({
                "name": name, "title": title(name), "state": "saved",
                "why": if name == "live_login" { "no completed live login since it was saved" } else { "Test has not been run since it was saved" },
                "src": src,
            }),
        }
    }

    pub(crate) fn is_connected(&self, name: &str) -> bool {
        self.login_state(name)["state"] == "connected"
    }

    pub(crate) fn locked(&self, name: &str) -> Result<(), ApiError> {
        if self.is_connected(name) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                format!(
                    "{} is connected: disconnect first; nothing was written",
                    title(name)
                ),
            ));
        }
        Ok(())
    }

    pub(crate) fn disconnect_refused(&self, name: &str) -> Result<Option<String>, ApiError> {
        let st = self.store();
        match name {
            "kalshi_demo" | "kalshi_live" => {
                let site = kalshi_site(name).expect("kalshi");
                Ok(crate::kalshi_page::held_on(st, site).map_err(ApiError::bad)?)
            }
            "schwab" => {
                let since = store::stamp(Utc::now() - chrono::Duration::days(185));
                let rows = st.query_json(
                    "SELECT COUNT(*) AS n FROM schwab_orders WHERE kind IN ('place', 'cancel') AND created_at >= ?1 \
                     AND (status = 'trying' OR (status = 'unclear' AND released_at IS NULL) \
                     OR (kind = 'place' AND status = 'ok' AND (state IS NULL OR state NOT IN ('FILLED', 'CANCELED', 'REJECTED', 'EXPIRED', 'REPLACED'))))",
                    &[&since],
                )?;
                let n = rows.first().and_then(|r| r["n"].as_i64()).unwrap_or(0);
                Ok((n > 0).then(|| format!(
                    "{n} Schwab order{} of the ticket {} working, unclear or not read back: cancel {} or let {} settle on the Schwab ticket first",
                    if n == 1 { "" } else { "s" },
                    if n == 1 { "is" } else { "are" },
                    if n == 1 { "it" } else { "them" },
                    if n == 1 { "it" } else { "them" },
                )))
            }
            "paper_pin" => {
                let n = st
                    .orders_with_status(Mode::Paper, &["sending", "unknown"])?
                    .len();
                Ok((n > 0).then(|| format!(
                    "{n} paper order{} not settled (sent with no answer yet): wait until the broker's answer is read",
                    if n == 1 { " is" } else { "s are" }
                )))
            }
            "live_login" => {
                let (rows, _) = engine::modes::read(&self.root, st).unwrap_or_default();
                let live: Vec<String> = rows
                    .iter()
                    .filter(|(_, r)| r.mode == Mode::Live)
                    .map(|(n, _)| n.clone())
                    .collect();
                if !live.is_empty() {
                    return Ok(Some(format!(
                        "{} {} LIVE: switch {} to paper on Strategies first",
                        live.join(", "),
                        if live.len() == 1 { "is" } else { "are" },
                        if live.len() == 1 { "it" } else { "them" },
                    )));
                }
                let waiting = self.host.engine.waiting_switches()?;
                if let Some(n) = waiting.keys().next() {
                    return Ok(Some(format!(
                        "{n} is switching: let the switch finish or cancel it on Strategies first"
                    )));
                }
                let held: Vec<String> = st
                    .all_positions(Mode::Live)?
                    .into_iter()
                    .filter(|p| p.2.abs() > 1e-9)
                    .map(|p| format!("{} {} {}", p.0, p.2, p.1))
                    .collect();
                if !held.is_empty() {
                    return Ok(Some(format!(
                        "the live books hold {}: they are sold or matched first",
                        held.join(", ")
                    )));
                }
                let options: Vec<String> = st
                    .option_positions("me", Mode::Live)?
                    .into_iter()
                    .filter(|p| p.contracts.abs() > 1e-9)
                    .map(|p| format!("{} {} me", p.contract.local_symbol, p.contracts))
                    .collect();
                if !options.is_empty() {
                    return Ok(Some(format!(
                        "the live me book holds options ({}): they are sold first",
                        options.join(", ")
                    )));
                }
                let n = st
                    .orders_with_status(Mode::Live, &["sending", "working", "unknown"])?
                    .len()
                    + st.option_orders_with_status(Mode::Live, &["sending", "working", "unknown"])?
                        .len();
                Ok((n > 0).then(|| {
                    format!(
                        "{n} live order{} not settled: wait for it to end or cancel it first",
                        if n == 1 { " is" } else { "s are" }
                    )
                }))
            }
            _ => Ok(None),
        }
    }

    fn needs_password(&self, name: &str) -> bool {
        match name {
            "kalshi_live" | "live_login" => true,
            "schwab" => self.schwab_trading_on(),
            _ => false,
        }
    }
}

pub fn words(name: &str, trading_on: bool) -> (String, String) {
    match name {
        "telegram" => (
            "TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID, from .env".into(),
            "Alerts, fills and your Telegram replies stop reaching your phone, from the service's next run (it reads .env again before each run). The top bar says NO TELEGRAM until you set it again.".into(),
        ),
        "bigdata" => (
            "BIGDATA_API_KEY, from .env".into(),
            "ASKJ's Bigdata.com search and research, and Bigdata.com's news round, stop.".into(),
        ),
        "finnhub" => (
            "FINNHUB_API_KEY, from .env".into(),
            "Finnhub's news round stops: nothing is asked of Finnhub.".into(),
        ),
        "alpaca" => (
            "ALPACA_KEY_ID and ALPACA_SECRET_KEY, from .env".into(),
            "Alpaca paper trading stops: no paper order can be sent or cancelled, and no paper stop or target can sell. The scanner's Alpaca lists (movers, most active, overnight) and Alpaca's news round stop too. Alpaca trading with real money goes on with its own keys. With the news switch off, its stored headlines are deleted now; with it on, when you switch it off.".into(),
        ),
        "webull" => (
            "WEBULL_APP_KEY and WEBULL_APP_SECRET, from .env".into(),
            "Webull sandbox paper trading stops: nothing is asked of Webull. The orders kept here stay.".into(),
        ),
        "wirealpha" => (
            "WIREALPHA_API_KEY, from .env".into(),
            "WireAlpha's news round stops: nothing is asked of WireAlpha. Its kept headlines stay until they are 30 days old, as Finnhub's do.".into(),
        ),
        "marketnews" => (
            "MARKETNEWSAPI_KEY, from .env".into(),
            "MarketNewsAPI's news round stops: nothing is asked of MarketNewsAPI. Its kept headlines stay until they are 30 days old, as Finnhub's do.".into(),
        ),
        "browserbase" => (
            "BROWSERBASE_API_KEY and BROWSERBASE_PROJECT_ID, from .env".into(),
            "ASKJ's Browserbase browser stops.".into(),
        ),
        "kalshi_demo" | "kalshi_live" => {
            let site = if name == "kalshi_live" { "live" } else { "demo" };
            (
                format!("kalshi/{site}/key_id and kalshi/{site}/private_key.pem"),
                format!(
                    "{}Nothing is read from or sent to Kalshi's {} site: the Kalshi page there and its prices stop. The site in use stays as it is; the orders and fills kept here stay.",
                    if site == "live" {
                        "Live trading will be turned off and the Live key removed. A key saved later trades Live only after you turn Live trading on again with the screen password. "
                    } else {
                        ""
                    },
                    if site == "live" { "Live" } else { "Demo" }
                ),
            )
        }
        "schwab" => (
            "the Schwab sign-in (schwab/tokens.key), the Client ID and Client Secret (schwab/app.key) and the helper's copies of both".into(),
            format!(
                "{}Schwab's market data, the Schwab ticket and ASKJ's Schwab stop; the helper stops. The callback address stays.",
                if trading_on { "SCHWAB TRADING is turned off first. " } else { "" }
            ),
        ),
        "paper_pin" => (
            "IBKR_PAPER_ACCOUNT, from .env".into(),
            "The paper account is no longer checked against a pinned one at the 8:00 start and the next restart.".into(),
        ),
        "live_login" => (
            "the live login, gateway/live/user.env and gateway/live/password".into(),
            "The live Gateway cannot log in until you set a login again; if it holds your IBKR login now it stops within a minute and its container goes. The live account kept, the live modes and gateway/live/tws_settings stay.".into(),
        ),
        _ => (String::new(), String::new()),
    }
}

#[derive(Clone)]
pub(crate) struct Row {
    title: &'static str,
    before: String,
    gone: String,
    fault: bool,
}

impl Row {
    pub(crate) fn write(&self, st: &store::Store) -> Result<(), String> {
        const NOT: &str = "the store could not take the row in Changes; nothing was removed";
        if self.fault {
            return Err(NOT.into());
        }
        st.insert_change(
            "disconnect",
            &format!("{}: {}", self.title, self.before),
            &format!("disconnected; removed {}", self.gone),
            crate::BY,
        )
        .map(|_| ())
        .map_err(|_| NOT.into())
    }

    pub(crate) fn half(&self, st: &store::Store, why: &str) -> String {
        let words =
            format!("{why}: the removal did not finish; Disconnect again removes what is left");
        let _ = st.insert_change(
            "disconnect",
            &format!("{}: removing", self.title),
            &format!("not finished: {why}"),
            crate::BY,
        );
        words
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisconnectBody {
    login: String,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

async fn tell<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    text: String,
) {
    let h = app.host.clone();
    let _ = tokio::task::spawn_blocking(move || h.notify(&text)).await;
}

pub async fn disconnect<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<DisconnectBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    let Ok(Json(b)) = body else {
        return Err(ApiError::bad("the body is {login, confirm, password}"));
    };
    const PATH: &str = "/api/setup/disconnect";
    let name = NAMES
        .iter()
        .find(|n| **n == b.login)
        .copied()
        .ok_or_else(|| ApiError::bad("not a login this page knows"))?;
    let state = app.login_state(name);
    if state["state"] == "not_set" {
        return Err(ApiError::bad(format!(
            "{} is not set; nothing to disconnect",
            title(name)
        )));
    }
    if let Some(why) = app.disconnect_refused(name)? {
        app.log(PATH, peer, &format!("{name}: refused: {why}"));
        return Err(ApiError::new(StatusCode::CONFLICT, why));
    }
    let trading = name == "schwab" && app.schwab_trading_on();
    let (gone, mut stops) = words(name, trading);
    let left = match name {
        "webull" => app.left_without_paper_keys(),
        "alpaca" => app.left_without_alpaca_paper_keys(),
        _ => None,
    };
    if let Some(w) = left {
        stops = format!("{stops} {w}");
    }
    let password = app.needs_password(name);
    if !b.confirm {
        return Ok(Json(json!({
            "confirm": format!("Disconnect {}? Removed: {gone}. {stops}", title(name)),
            "password": password,
        })));
    }
    if password {
        crate::proof::prove(
            &app,
            peer,
            &headers,
            &crate::proof::action::disconnect(name),
            crate::proof::Proof::new(b.password, b.key),
            PATH,
        )
        .await?;
    }
    let row = Row {
        title: title(name),
        before: state["state"].as_str().unwrap_or("").to_string(),
        gone: gone.clone(),
        fault: app.fault("disconnect row").is_err(),
    };
    let st = app.store();
    let mut delete_failed: Option<String> = None;
    match name {
        "telegram" | "bigdata" | "browserbase" | "paper_pin" | "finnhub" | "wirealpha"
        | "marketnews" | "alpaca" | "webull" => {
            row.write(st).map_err(ApiError::bad)?;
            envfile::remove_fields(&app.root, env_fields(name)).map_err(|_| {
                ApiError::bad(row.half(st, ".env could not be saved; it is as it was"))
            })?;
            if name == "alpaca"
                && let Err(w) = app.alpaca_rows_go_if_unused()
            {
                app.log(PATH, peer, &format!("Alpaca: {w}"));
                delete_failed = Some(w);
            }
        }
        "kalshi_demo" | "kalshi_live" => {
            crate::kalshi_page::forget_site(&app, kalshi_site(name).expect("kalshi"), peer, row)
                .await?;
        }
        "schwab" => {
            crate::schwab_page::forget(&app, trading, peer, row).await?;
        }
        "live_login" => {
            if let Some(why) = app.disconnect_refused(name)? {
                return Err(ApiError::new(StatusCode::CONFLICT, why));
            }
            row.write(st).map_err(ApiError::bad)?;
            app.live
                .release
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = engine::live_gateway::set_released(&app.root);
            *app.live.wanted_until.lock().expect("live") = None;
            for p in live_paths(&app.root) {
                match std::fs::remove_file(&p) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => {
                        return Err(ApiError::bad(
                            row.half(st, "gateway/live/ could not be changed"),
                        ));
                    }
                }
            }
        }
        _ => {}
    }
    app.forget_login(name);
    app.log(PATH, peer, &format!("{name}: disconnected"));
    tell(
        &app,
        if name == "telegram" {
            "Telegram disconnected on the screen: alerts stop reaching this chat.".into()
        } else {
            format!("{} disconnected on the screen.", title(name))
        },
    )
    .await;
    let mut out = json!({
        "done": true,
        "words": match &delete_failed {
            Some(w) => format!("Disconnected. Removed: {gone}; {w}."),
            None => format!("Disconnected. Removed: {gone}."),
        },
        "login": app.login_state(name),
    });
    if let Some(w) = delete_failed {
        out["delete_failed"] = json!(w);
    }
    Ok(Json(out))
}
