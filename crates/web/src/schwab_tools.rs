use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use mcp_client::{Client, Error, ServerInfo, Tool};
use schwab::keep;
use serde_json::{Map, Value, json};

pub const PREFIX: &str = "schwab_";

pub const ALLOWED: &[&str] = &[
    "get_quotes",
    "get_market_hours",
    "get_movers",
    "get_option_expiration_chain",
    "get_option_chain",
    "get_advanced_price_history",
    "get_accounts",
    "get_account",
    "get_transactions",
    "get_transaction",
    "get_orders",
    "get_order",
];

pub const PINNED: &str = "95ab0d45907a12b93ba0008a2072ec282a0644c2";
pub const PER_ANSWER: usize = 8;
pub const PER_MINUTE: usize = 40;
pub const STATUSES_MAX: usize = 3;

pub fn requests(name: &str, input: &Value) -> usize {
    match name {
        "get_accounts" | "get_account" => 3,
        "get_orders" => input["status"].as_array().map_or(1, |a| a.len().max(1)),
        _ => 1,
    }
}

const SYMBOL: &str = r"^[A-Za-z0-9$./^_-]{1,24}$";
const SYMBOLS: &str = r"^[A-Za-z0-9$./^_, -]{1,400}$";
const ID: &str = r"^[A-Za-z0-9_-]{1,128}$";
const DATE: &str = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$";
const DATETIME: &str = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}(T[0-9]{2}:[0-9]{2}(:[0-9]{2})?)?$";
const ORDER_STATUSES: &[&str] = &[
    "AWAITING_PARENT_ORDER",
    "AWAITING_CONDITION",
    "AWAITING_STOP_CONDITION",
    "AWAITING_MANUAL_REVIEW",
    "ACCEPTED",
    "AWAITING_UR_OUT",
    "PENDING_ACTIVATION",
    "QUEUED",
    "WORKING",
    "REJECTED",
    "PENDING_CANCEL",
    "CANCELED",
    "PENDING_REPLACE",
    "REPLACED",
    "FILLED",
    "EXPIRED",
    "NEW",
    "AWAITING_RELEASE_TIME",
    "PENDING_ACKNOWLEDGEMENT",
    "PENDING_RECALL",
];

fn s(pattern: &str, what: &str) -> Value {
    json!({"type": "string", "pattern": pattern, "description": what})
}
fn one_of(values: &[&str], what: &str) -> Value {
    json!({"type": "string", "enum": values, "description": what})
}
fn flag(what: &str) -> Value {
    json!({"type": "boolean", "description": what})
}
fn hash() -> Value {
    s(ID, "The account's hash, from schwab_get_accounts.")
}
const VERBOSE: &str = "The full raw answer instead of the compact one (default false).";

pub fn spec(name: &str) -> Option<(&'static str, Value)> {
    let obj = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required, "additionalProperties": false});
    Some(match name {
        "get_quotes" => (
            "Schwab's current quotes for stocks, ETFs, indices or options (read only). Compact fields by default: last, bid, ask, mark, change, high, low, volume.",
            obj(
                json!({
                    "symbols": s(SYMBOLS, "Comma-separated symbols, such as SPY,QQQ or $SPX."),
                    "fields": {"type": "array", "maxItems": 5, "items": {"type": "string", "enum": ["QUOTE", "FUNDAMENTAL", "EXTENDED", "REFERENCE", "REGULAR"]}, "description": "Which blocks (default QUOTE)."},
                    "indicative": flag("Indicative quotes (extended hours, futures)."),
                    "verbose": flag(VERBOSE),
                }),
                &["symbols"],
            ),
        ),
        "get_market_hours" => (
            "Schwab's exchange market hours for a day (read only): pre-market (4:00 am ET), regular (9:30 am-4:00 pm ET), and after-hours (4:00-8:00 pm ET). Does not list overnight 23/5 sessions (exchange night trading opens 9:00 pm ET after the 8:00-9:00 pm ET pause; select ATS venues 8:00 pm ET).",
            obj(
                json!({
                    "markets": {"type": "array", "minItems": 1, "maxItems": 5, "items": {"type": "string", "enum": ["EQUITY", "OPTION", "BOND", "FUTURE", "FOREX"]}},
                    "date": s(DATE, "YYYY-MM-DD; default today, at most a year ahead."),
                }),
                &["markets"],
            ),
        ),
        "get_movers" => (
            "Schwab's top ten movers for an index or market (read only).",
            obj(
                json!({
                    "index": one_of(&["DJI", "COMPX", "SPX", "NYSE", "NASDAQ", "OTCBB", "INDEX_ALL", "EQUITY_ALL", "OPTION_ALL", "OPTION_PUT", "OPTION_CALL"], "The index or market."),
                    "sort": one_of(&["VOLUME", "TRADES", "PERCENT_CHANGE_UP", "PERCENT_CHANGE_DOWN"], "How to sort."),
                    "frequency": one_of(&["ZERO", "ONE", "FIVE", "TEN", "THIRTY", "SIXTY"], "The least percent change."),
                }),
                &["index"],
            ),
        ),
        "get_option_expiration_chain" => (
            "The option expiration dates Schwab lists for an underlying (read only, no contracts). Use it before schwab_get_option_chain.",
            obj(
                json!({"symbol": s(SYMBOL, "The underlying, such as AAPL.")}),
                &["symbol"],
            ),
        ),
        "get_option_chain" => (
            "Schwab's option chain for an underlying (read only): calls and puts near the money for expirations in a date window (default the next 60 days). Compact contract fields by default.",
            obj(
                json!({
                    "symbol": s(SYMBOL, "The underlying, such as AAPL."),
                    "contract_type": one_of(&["CALL", "PUT", "ALL"], "Default ALL."),
                    "strike_count": {"type": "integer", "minimum": 1, "maximum": 50, "description": "Strikes above and below the money (default 25)."},
                    "include_underlying_quote": flag("Add the underlying's quote."),
                    "from_date": s(DATE, "First expiration, YYYY-MM-DD."),
                    "to_date": s(DATE, "Last expiration, YYYY-MM-DD."),
                    "verbose": flag(VERBOSE),
                }),
                &["symbol"],
            ),
        ),
        "get_advanced_price_history" => (
            "Schwab's price history candles for a symbol (read only), by period and frequency or by start and end. Intraday: period_type DAY with frequency_type MINUTE.",
            obj(
                json!({
                    "symbol": s(SYMBOL, "The symbol."),
                    "period_type": one_of(&["DAY", "MONTH", "YEAR", "YEAR_TO_DATE"], "The period's unit."),
                    "period": s(r"^[A-Z_]{1,20}$", "Such as TEN_DAYS, ONE_MONTH, FIVE_YEARS, YEAR_TO_DATE."),
                    "frequency_type": one_of(&["MINUTE", "DAILY", "WEEKLY", "MONTHLY"], "The candle's unit."),
                    "frequency": {"type": "integer", "minimum": 1, "maximum": 30, "description": "Units per candle (1, 5, 10, 15, 30 for MINUTE)."},
                    "start_datetime": s(DATETIME, "Start, such as 2026-01-02T09:30:00."),
                    "end_datetime": s(DATETIME, "End, such as 2026-01-31T16:00:00."),
                    "extended_hours": flag("Include extended hours."),
                    "previous_close": flag("Include the previous close."),
                }),
                &["symbol"],
            ),
        ),
        "get_accounts" => (
            "The user's linked Schwab accounts (read only): balances, and holdings when asked; each account's hash, which the other account tools take. Account numbers show as their last three characters.",
            obj(
                json!({"include_positions": flag("Add each account's holdings."), "verbose": flag(VERBOSE)}),
                &[],
            ),
        ),
        "get_account" => (
            "One Schwab account's balances, and its holdings when asked (read only).",
            obj(
                json!({"account_hash": hash(), "include_positions": flag("Add the holdings."), "verbose": flag(VERBOSE)}),
                &["account_hash"],
            ),
        ),
        "get_transactions" => (
            "One Schwab account's transactions (read only): trades, dividends, transfers; at most 60 days back. For today, use tomorrow as end_date.",
            obj(
                json!({
                    "account_hash": hash(),
                    "start_date": s(DATE, "YYYY-MM-DD, at most 60 days back."),
                    "end_date": s(DATE, "YYYY-MM-DD."),
                    "transaction_type": {"type": "array", "maxItems": 15, "items": {"type": "string", "pattern": r"^[A-Z_]{1,40}$"}, "description": "Such as TRADE, DIVIDEND_OR_INTEREST, ACH_RECEIPT; default all."},
                    "symbol": s(SYMBOL, "Only this symbol's."),
                }),
                &["account_hash"],
            ),
        ),
        "get_transaction" => (
            "One Schwab transaction in detail (read only).",
            obj(
                json!({"account_hash": hash(), "transaction_id": s(ID, "From schwab_get_transactions.")}),
                &["account_hash", "transaction_id"],
            ),
        ),
        "get_orders" => (
            "One Schwab account's order history (read only; nothing here places, changes or cancels an order): at most 60 days back, filtered by status. For today, use tomorrow as to_date; open orders are WORKING and PENDING_ACTIVATION.",
            obj(
                json!({
                    "account_hash": hash(),
                    "max_results": {"type": "integer", "minimum": 1, "maximum": 500},
                    "from_date": s(DATE, "YYYY-MM-DD, at most 60 days back."),
                    "to_date": s(DATE, "YYYY-MM-DD."),
                    "status": {"type": "array", "minItems": 1, "maxItems": STATUSES_MAX, "items": {"type": "string", "enum": ORDER_STATUSES}, "description": "At most three statuses."},
                    "verbose": flag(VERBOSE),
                }),
                &["account_hash"],
            ),
        ),
        "get_order" => (
            "One Schwab order in detail (read only).",
            obj(
                json!({"account_hash": hash(), "order_id": s(ID, "From schwab_get_orders."), "verbose": flag(VERBOSE)}),
                &["account_hash", "order_id"],
            ),
        ),
        _ => return None,
    })
}

pub fn check_input(schema: &Value, input: &Value) -> Result<(), String> {
    let Some(o) = input.as_object() else {
        return Err("the input must be an object".into());
    };
    let props = &schema["properties"];
    for (k, v) in o {
        let Some(p) = props.get(k) else {
            return Err(format!(
                "{} is not one of its arguments",
                k.chars().take(40).collect::<String>()
            ));
        };
        check_value(p, v).map_err(|w| format!("{k}: {w}"))?;
    }
    for r in schema["required"].as_array().into_iter().flatten() {
        if let Some(r) = r.as_str()
            && !o.contains_key(r)
        {
            return Err(format!("{r} is needed"));
        }
    }
    Ok(())
}

fn check_value(p: &Value, v: &Value) -> Result<(), String> {
    match p["type"].as_str() {
        Some("string") => {
            let Some(t) = v.as_str() else {
                return Err("not text".into());
            };
            if let Some(e) = p["enum"].as_array()
                && !e.iter().any(|x| x == v)
            {
                return Err("not one of the values it takes".into());
            }
            if let Some(pat) = p["pattern"].as_str() {
                let ok = regex::Regex::new(pat).is_ok_and(|r| r.is_match(t));
                if !ok {
                    return Err("not in the form it takes".into());
                }
            }
            Ok(())
        }
        Some("integer") => {
            let Some(n) = v.as_i64() else {
                return Err("not a whole number".into());
            };
            if p["minimum"].as_i64().is_some_and(|m| n < m)
                || p["maximum"].as_i64().is_some_and(|m| n > m)
            {
                return Err("out of range".into());
            }
            Ok(())
        }
        Some("boolean") => v
            .is_boolean()
            .then_some(())
            .ok_or("not true or false".into()),
        Some("array") => {
            let Some(a) = v.as_array() else {
                return Err("not a list".into());
            };
            if p["maxItems"].as_u64().is_some_and(|m| a.len() as u64 > m)
                || p["minItems"].as_u64().is_some_and(|m| (a.len() as u64) < m)
            {
                return Err("too many or too few items".into());
            }
            a.iter().try_for_each(|x| check_value(&p["items"], x))
        }
        _ => Err("an argument of a kind this terminal does not send".into()),
    }
}
const FRESH_FOR: chrono::Duration = chrono::Duration::minutes(3);
const HELPER_MAX_AGE: chrono::Duration = schwab::helper::MAX_AGE;

pub const DARK: &str = "Schwab is switched off for ASKJ: the Schwab helper offers tools that place, replace or cancel orders, so it was started with write access. Setup's Schwab box says what to do.";
pub const DOWN: &str =
    "The Schwab helper is not running, so Schwab cannot be read now. Setup's Schwab box says why.";
pub const OFF: &str = "Schwab is switched off for ASKJ on Setup's Schwab box; nothing was sent. The user can switch it on there.";
pub const REFUSED: &str =
    "Schwab refused the sign-in the helper holds. Sign in to Schwab again on Setup's Schwab box.";

fn words_of(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() {
            out.push(String::new());
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower {
            out.push(String::new());
        }
        prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        if let Some(w) = out.last_mut() {
            w.push(c.to_ascii_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

pub fn is_write(t: &Tool) -> bool {
    words_of(&t.name).iter().any(|w| {
        ["place", "replace", "cancel", "submit", "modify", "execute"].contains(&w.as_str())
    }) || t.destructive == Some(true)
        || t.read_only == Some(false)
}

#[derive(Clone, Default)]
pub struct Seen {
    pub answered_at: Option<DateTime<Utc>>,
    pub looked_at: Option<DateTime<Utc>>,
    pub server: ServerInfo,
    pub offered: usize,
    pub tools: Vec<Tool>,
    pub fault: Option<String>,
    pub drift: Option<String>,
    pub last_error: Option<(String, DateTime<Utc>)>,
    pub stopped: Option<(DateTime<Utc>, Option<String>)>,
}

pub type Stopper = std::sync::Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

pub fn stop_with_systemctl() -> Result<(), String> {
    let mut c = std::process::Command::new("systemctl")
        .args([
            "--user",
            "--no-block",
            "stop",
            "trading-schwab-mcp.service",
            "trading-schwab-gate.service",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| "systemctl could not be started".to_string())?;
    for _ in 0..100 {
        match c.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(format!("systemctl answered {s}")),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => break,
        }
    }
    let _ = c.kill();
    let _ = c.wait();
    Err("systemctl did not answer in 10 seconds".into())
}

impl Seen {
    pub fn dark(&self) -> Option<String> {
        self.fault.clone().or_else(|| self.drift.clone())
    }
}

const FILE_MAX: u64 = 64 * 1024;

pub const UNITS: [&str; 4] = [
    "trading-schwab-gate.service",
    "trading-schwab-mcp.service",
    "trading-schwab-mcp-restart.path",
    "trading-schwab-mcp-restart.service",
];

const UNIT_FILES: [&[u8]; 4] = [
    include_bytes!("../../../sidecar/schwab-mcp/trading-schwab-gate.service"),
    include_bytes!("../../../sidecar/schwab-mcp/trading-schwab-mcp.service"),
    include_bytes!("../../../sidecar/schwab-mcp/trading-schwab-mcp-restart.path"),
    include_bytes!("../../../sidecar/schwab-mcp/trading-schwab-mcp-restart.service"),
];
const GATE_PY: &[u8] = include_bytes!("../../../sidecar/schwab-mcp/gate.py");

fn sha256_hex(parts: &[&[u8]]) -> String {
    use sha2::Digest as _;
    let mut h = sha2::Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn units_sha() -> String {
    sha256_hex(&UNIT_FILES)
}

pub fn gate_sha() -> String {
    sha256_hex(&[GATE_PY])
}

pub const STAMP: &str = ".config/trading-schwab-mcp/proven";

fn unit_dirs(home: &Path, sys: &Path) -> Vec<std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt as _;
    let run = std::fs::metadata(home)
        .ok()
        .map(|m| sys.join(format!("run/user/{}", m.uid())));
    let mut d = vec![
        home.join(".config/systemd/user.control"),
        home.join(".local/share/systemd/user"),
        sys.join("etc/systemd/user"),
        sys.join("etc/xdg/systemd/user"),
        sys.join("run/systemd/user"),
        sys.join("usr/local/lib/systemd/user"),
        sys.join("usr/lib/systemd/user"),
    ];
    if let Some(r) = run {
        for s in [
            "user.control",
            "transient",
            "generator.early",
            "user",
            "generator",
            "generator.late",
        ] {
            d.push(r.join("systemd").join(s));
        }
    }
    d
}

fn drop_in_names(unit: &str) -> Vec<String> {
    let (stem, kind) = unit.rsplit_once('.').unwrap_or((unit, ""));
    let mut n = vec![format!("{unit}.d"), format!("{kind}.d")];
    for (i, _) in stem.match_indices('-') {
        n.push(format!("{}-.{kind}.d", &stem[..i]));
    }
    n
}

fn overridden(home: &Path, sys: &Path) -> Option<std::path::PathBuf> {
    let own = home.join(".config/systemd/user");
    let others = unit_dirs(home, sys);
    for u in UNITS {
        for d in std::iter::once(&own).chain(others.iter()) {
            if *d != own && d.join(u).exists() {
                return Some(d.join(u));
            }
            for n in drop_in_names(u) {
                if d.join(&n).exists() {
                    return Some(d.join(n));
                }
            }
        }
    }
    None
}

fn key_line(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix(&format!("{key}=")))
        .map(|v| v.trim().chars().take(100).collect())
}

pub fn drift(root: &Path, home: &Path, sys: &Path) -> Option<String> {
    let units = home.join(".config/systemd/user");
    if !UNITS.iter().any(|u| units.join(u).exists()) {
        return None;
    }
    for (u, mine) in UNITS.iter().zip(UNIT_FILES) {
        if std::fs::read(units.join(u)).ok().as_deref() != Some(mine) {
            return Some(format!(
                "the installed {u} is not the one this terminal was built with (tools/schwab-mcp-install-check.sh units puts it back)"
            ));
        }
    }
    if let Some(p) = overridden(home, sys) {
        return Some(format!(
            "{} can change how the helper runs (a drop-in or another copy of its unit); remove it",
            p.display()
                .to_string()
                .chars()
                .take(120)
                .collect::<String>()
        ));
    }
    if std::fs::read(root.join("sidecar/schwab-mcp/gate.py"))
        .ok()
        .as_deref()
        != Some(GATE_PY)
    {
        return Some(
            "sidecar/schwab-mcp/gate.py, the helper's lock, is not the one this terminal was built with".into(),
        );
    }
    if let Ok(d) = std::fs::read_dir(schwab::helper::dir(root)) {
        for e in d.flatten() {
            if e.metadata().is_ok_and(|m| m.len() > FILE_MAX) {
                return Some(format!(
                    "schwab/mcp/{} is over 64 KB, not the token the helper should hold",
                    e.file_name()
                        .to_string_lossy()
                        .chars()
                        .take(40)
                        .collect::<String>()
                ));
            }
        }
    }
    let rev = image_line(home, "HELPER_REVISION");
    if rev.as_deref().is_some_and(|r| r != PINNED) {
        return Some(format!(
            "the helper's image was built from {}, not {} (tools/schwab-mcp-install-check.sh build)",
            rev.unwrap_or_default().chars().take(12).collect::<String>(),
            &PINNED[..7]
        ));
    }
    let Ok(stamp) = std::fs::read_to_string(home.join(STAMP)) else {
        return Some(
            "the helper's lock was not proven on this machine with the stand-in (tools/schwab-mcp-lock-check.sh --stand-in)".into(),
        );
    };
    let same = |k: &str, want: Option<String>| {
        let got = key_line(&stamp, k);
        got.as_ref().is_some_and(|g| !g.is_empty()) && got == want
    };
    if !(same("HELPER_IMAGE", image_line(home, "HELPER_IMAGE"))
        && same("PYTHON_IMAGE", image_line(home, "PYTHON_IMAGE"))
        && same("GATE", Some(gate_sha()))
        && same("UNITS", Some(units_sha())))
    {
        return Some(
            "the helper's images, gate.py or units are not the ones its lock was proven with (tools/schwab-mcp-lock-check.sh --stand-in again)".into(),
        );
    }
    None
}

fn image_line(home: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(home.join(".config/trading-schwab-mcp/images.env")).ok()?;
    key_line(&text, key)
}

pub struct Helper {
    client: Mutex<Client>,
    seen: Mutex<Seen>,
    pace: Mutex<VecDeque<Instant>>,
    known: Mutex<HashSet<String>>,
    hashes: Mutex<HashSet<String>>,
    signed_out_at: Mutex<Option<DateTime<Utc>>>,
    refused: Mutex<bool>,
    home: Mutex<Option<std::path::PathBuf>>,
    sys: Mutex<std::path::PathBuf>,
    told_dark: Mutex<Option<String>>,
    stopper: Mutex<Option<Stopper>>,
    stopped_for: Mutex<Option<String>>,
}

const STOP_WITHIN: chrono::Duration = chrono::Duration::seconds(60);
pub const STILL_RUNNING: &str = "Signed out, but the Schwab helper still answers and still holds the sign-in in its memory: its restart unit did not stop it. Stop it now: systemctl --user stop trading-schwab-mcp";

impl Default for Helper {
    fn default() -> Self {
        Self {
            client: Mutex::new(Client::new()),
            seen: Mutex::new(Seen::default()),
            pace: Mutex::new(VecDeque::new()),
            known: Mutex::new(HashSet::new()),
            hashes: Mutex::new(HashSet::new()),
            signed_out_at: Mutex::new(None),
            refused: Mutex::new(false),
            home: Mutex::new(None),
            sys: Mutex::new("/".into()),
            told_dark: Mutex::new(None),
            stopper: Mutex::new(None),
            stopped_for: Mutex::new(None),
        }
    }
}

fn scrubbed(w: &str) -> String {
    let w: String = w.chars().take(400).collect();
    schwab::words::Scrub::new().text(&w)
}

fn dark_words(why: &str) -> String {
    if why.starts_with("the helper offers") {
        DARK.into()
    } else {
        "Schwab is switched off for ASKJ: the Schwab helper is not installed as this terminal was built for it. Setup's Schwab box says what differs.".into()
    }
}

fn mark_seen(root: &Path, now: DateTime<Utc>) {
    let mut m = keep::marks(root);
    if m.helper_seen.is_none() {
        m.helper_seen = Some(now);
        let _ = keep::save_marks(root, &m);
    }
}

pub fn sign_in_words(root: &Path, now: DateTime<Utc>) -> Option<&'static str> {
    const ENDED: &str = "The weekly Schwab sign-in has ended. Sign in again on Setup's Schwab box.";
    if !keep::app_saved(root) {
        return Some(
            "Schwab is not set up. Save the Client ID and Client Secret on Setup's Schwab box, then sign in.",
        );
    }
    match keep::tokens(root) {
        Some(t) if t.refresh_until > now => None,
        Some(_) => Some(ENDED),
        None => {
            let m = keep::marks(root);
            if m.ended_why.is_some() || m.told_ended.is_some() {
                Some(ENDED)
            } else {
                Some("Schwab is not signed in. Sign in on Setup's Schwab box.")
            }
        }
    }
}

impl Helper {
    pub fn use_client(&self, c: Client) {
        *self.client.lock().expect("helper") = c;
    }

    fn client(&self, root: &Path) -> Client {
        self.client
            .lock()
            .expect("helper")
            .clone()
            .keyed(schwab::helper::gate_key(root))
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().expect("helper").clone()
    }

    pub fn running(&self, now: DateTime<Utc>) -> bool {
        self.seen().answered_at.is_some_and(|t| now - t < FRESH_FOR)
    }

    pub fn use_system_root(&self, sys: std::path::PathBuf) {
        *self.sys.lock().expect("helper") = sys;
    }

    pub fn use_stopper(&self, f: Stopper) {
        *self.stopper.lock().expect("helper") = Some(f);
    }

    pub fn use_home(&self, home: std::path::PathBuf) {
        *self.home.lock().expect("helper") = Some(home);
    }

    pub fn dark_news(&self) -> Option<String> {
        let dark = self.seen().dark();
        let mut told = self.told_dark.lock().expect("helper");
        if dark == *told {
            return None;
        }
        told.clone_from(&dark);
        dark
    }

    pub fn take_refused(&self) -> bool {
        std::mem::take(&mut *self.refused.lock().expect("helper"))
    }

    pub fn signed_out(&self, now: DateTime<Utc>) {
        *self.signed_out_at.lock().expect("helper") = Some(now);
    }

    pub fn up_while_signed_out(&self, root: &Path, now: DateTime<Utc>) -> bool {
        if keep::tokens(root).is_some() || !self.running(now) {
            return false;
        }
        let answered = self.seen().answered_at;
        match *self.signed_out_at.lock().expect("helper") {
            Some(out) => answered.is_some_and(|a| a > out + STOP_WITHIN),
            None => true,
        }
    }

    fn failed(&self, e: &Error, now: DateTime<Utc>) {
        let mut s = self.seen.lock().expect("helper");
        if matches!(e, Error::Down(_)) {
            s.answered_at = None;
        }
        s.last_error = Some((scrubbed(&e.to_string()), now));
    }

    fn look_at(&self, tools: &[Tool], server: &ServerInfo, now: DateTime<Utc>) {
        let writes: Vec<&str> = tools
            .iter()
            .filter(|t| is_write(t))
            .map(|t| t.name.as_str())
            .collect();
        let mut s = self.seen.lock().expect("helper");
        s.answered_at = Some(now);
        s.server = server.clone();
        s.offered = tools.len();
        if writes.is_empty() {
            s.fault = None;
            s.tools = ALLOWED
                .iter()
                .filter_map(|a| tools.iter().find(|t| t.name == *a).cloned())
                .collect();
        } else {
            let names: Vec<String> = writes.iter().take(5).map(|w| scrubbed(w)).collect();
            s.fault = Some(format!(
                "the helper offers {} ({}): it was started with write access (an approval backend or the danger flag). Every Schwab tool is off for ASKJ until it runs read only again (sidecar/schwab-mcp/README.md).",
                if writes.len() == 1 {
                    "a write tool"
                } else {
                    "write tools"
                },
                names.join(", ")
            ));
            s.tools.clear();
        }
    }

    pub fn probe(&self, root: &Path, now: DateTime<Utc>) {
        let r = self.client(root).open().and_then(|mut s| {
            let tools = s.list_tools()?;
            Ok((tools, s.server().clone()))
        });
        let home = self.home.lock().expect("helper").clone();
        {
            let mut s = self.seen.lock().expect("helper");
            s.looked_at = Some(now);
            let sys = self.sys.lock().expect("helper").clone();
            s.drift = home.and_then(|h| drift(root, &h, &sys));
        }
        let answered = r.is_ok();
        match r {
            Ok((tools, server)) => {
                self.look_at(&tools, &server, now);
                mark_seen(root, now);
            }
            Err(e) => self.failed(&e, now),
        }
        self.stop_when_dark(answered, now);
    }

    fn stop_when_dark(&self, answered: bool, now: DateTime<Utc>) {
        let dark = self.seen().dark();
        let mut last = self.stopped_for.lock().expect("helper");
        let Some(why) = dark else {
            *last = None;
            return;
        };
        if last.as_deref() == Some(why.as_str()) && !answered {
            return;
        }
        *last = Some(why);
        drop(last);
        let stop = self.stopper.lock().expect("helper").clone();
        let r = match stop {
            Some(f) => f(),
            None => Err("this build sends no stop".into()),
        };
        self.seen.lock().expect("helper").stopped = Some((now, r.err()));
    }

    pub fn definitions(&self, root: &Path) -> Vec<Value> {
        let s = self.seen();
        if s.dark().is_some() {
            return vec![];
        }
        if s.answered_at.is_none() && keep::marks(root).helper_seen.is_none() {
            return vec![];
        }
        ALLOWED
            .iter()
            .filter_map(|a| {
                let (description, schema) = spec(a)?;
                Some(json!({
                    "name": format!("{PREFIX}{a}"),
                    "description": description,
                    "input_schema": schema,
                }))
            })
            .collect()
    }

    pub fn recent(&self) -> usize {
        let now = Instant::now();
        let mut q = self.pace.lock().expect("helper");
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            q.pop_front();
        }
        q.len()
    }

    fn take_pace(&self, n: usize, now: Instant) -> bool {
        let mut q = self.pace.lock().expect("helper");
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            q.pop_front();
        }
        if q.len() + n > PER_MINUTE {
            return false;
        }
        q.extend(std::iter::repeat_n(now, n));
        true
    }

    pub fn call(
        &self,
        root: &Path,
        full: &str,
        input: &Value,
        now: DateTime<Utc>,
    ) -> Result<Value, String> {
        let Some(name) = full.strip_prefix(PREFIX).filter(|n| ALLOWED.contains(n)) else {
            return Err(format!(
                "{} is not a Schwab tool ASKJ may use; nothing was sent. The Schwab tools are: {}",
                full.chars().take(60).collect::<String>(),
                ALLOWED
                    .iter()
                    .map(|a| format!("{PREFIX}{a}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        };
        if let Some(d) = self.seen().dark() {
            return Err(dark_words(&d));
        }
        if let Some(w) = sign_in_words(root, now) {
            return Err(w.into());
        }
        let (_, schema) = spec(name).ok_or("not a Schwab tool ASKJ may use; nothing was sent")?;
        check_input(&schema, input)
            .map_err(|w| format!("{PREFIX}{name}: {w}; nothing was sent"))?;
        let n = requests(name, input);
        if !self.take_pace(n, Instant::now()) {
            return Err(format!(
                "at most {PER_MINUTE} Schwab requests a minute (this call makes {n}); nothing was sent, ask again in a minute"
            ));
        }
        let mut s = match self.client(root).open() {
            Ok(s) => s,
            Err(e) => return Err(self.said(&e, now)),
        };
        let tools = match s.list_tools() {
            Ok(t) => t,
            Err(e) => return Err(self.said(&e, now)),
        };
        let server = s.server().clone();
        self.look_at(&tools, &server, now);
        mark_seen(root, now);
        if let Some(d) = self.seen().dark() {
            return Err(dark_words(&d));
        }
        let Some(theirs) = tools.iter().find(|t| t.name == name) else {
            return Err(format!(
                "the Schwab helper does not offer {name}; nothing was sent"
            ));
        };
        if let Some(p) = theirs.input_schema["properties"].as_object()
            && !p.is_empty()
            && let Some(k) = input
                .as_object()
                .and_then(|o| o.keys().find(|k| !p.contains_key(*k)))
        {
            return Err(format!(
                "the Schwab helper's {name} no longer takes {k}: it is not the version this terminal was built for; nothing was sent"
            ));
        }
        let a = match s.call(name, input) {
            Ok(a) => a,
            Err(e) => return Err(self.said(&e, now)),
        };
        drop(s);
        if a.is_error {
            return Err(self.tool_error(&a.text, now));
        }
        let Some(mut v) = serde_json::from_str::<Value>(&a.text)
            .ok()
            .filter(|v| v.is_object() || v.is_array())
            .or(a.structured)
        else {
            return Err("the Schwab helper answered in a form other than JSON (it must run with --json); nothing of it was used".into());
        };
        strip_empty(&mut v);
        self.mask(&mut v);
        Ok(v)
    }

    pub fn nudge(&self, root: &Path, now: DateTime<Utc>) -> bool {
        if !self.take_pace(1, Instant::now()) {
            return false;
        }
        let r = self.client(root).open().and_then(|mut s| {
            s.call("get_market_hours", &json!({"markets": ["EQUITY"]}))
                .map(|_| ())
        });
        match r {
            Ok(()) => true,
            Err(e) => {
                self.failed(&e, now);
                false
            }
        }
    }

    fn said(&self, e: &Error, now: DateTime<Utc>) -> String {
        self.failed(e, now);
        match e {
            Error::Down(_) => DOWN.into(),
            other => format!("the Schwab helper: {}", self.error_text(&other.to_string())),
        }
    }

    fn error_text(&self, t: &str) -> String {
        scrubbed(&self.masked_text(t))
    }

    fn tool_error(&self, text: &str, now: DateTime<Utc>) -> String {
        {
            let mut s = self.seen.lock().expect("helper");
            s.last_error = Some((scrubbed(text), now));
        }
        let t = text.to_ascii_lowercase();
        if t.contains("status=401")
            || t.contains("invalid_client")
            || t.contains("refresh token")
            || t.contains("unauthorized")
        {
            *self.refused.lock().expect("helper") = true;
            return REFUSED.into();
        }
        format!("the Schwab helper answered: {}", self.error_text(text))
    }

    fn masked_text(&self, t: &str) -> String {
        let known = self.known.lock().expect("helper");
        mask_known(t, &known)
    }

    fn mask(&self, v: &mut Value) {
        {
            let mut hashes = self.hashes.lock().expect("helper");
            learn_hashes(v, &mut hashes);
        }
        let mut known = self.known.lock().expect("helper");
        learn(v, &mut known);
        apply(v, &known);
    }

    pub fn cut_input(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.cut_from_reply(s)),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.cut_input(x)).collect()),
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, x)| (self.cut_from_reply(k), self.cut_input(x)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    pub fn cut_from_reply(&self, text: &str) -> String {
        let mut all: HashSet<String> = self.hashes.lock().expect("helper").clone();
        all.extend(self.known.lock().expect("helper").iter().cloned());
        mask_known(text, &all)
    }

    pub fn status(&self, root: &Path, now: DateTime<Utc>) -> Value {
        let s = self.seen();
        let running = s.answered_at.is_some_and(|t| now - t < FRESH_FOR);
        let built_for = format!("built for {}", &PINNED[..7]);
        let says = format!("{} {}", s.server.name, s.server.version)
            .trim()
            .to_string();
        let mut words = if let Some(f) = s.dark() {
            match &s.stopped {
                Some((_, Some(e))) => format!(
                    "Helper: OFF for ASKJ: {f} · the terminal could not stop it ({e}): systemctl --user stop trading-schwab-mcp trading-schwab-gate"
                ),
                _ => format!("Helper: stopped by the terminal and OFF for ASKJ: {f}"),
            }
        } else if running {
            format!(
                "Helper: running · {says} · {built_for} · {} tools offered, {} allowed",
                s.offered,
                s.tools.len()
            )
        } else {
            format!("Helper: not running · {built_for}")
        };
        if !running && s.dark().is_none() {
            let old = keep::tokens(root).is_some_and(|t| now - t.signed_in_at >= HELPER_MAX_AGE);
            if old {
                words.push_str(" · it does not start on a sign-in older than 5 days (its own rule): sign in again");
            } else if keep::tokens(root).is_none() {
                words.push_str(" · it starts after a sign-in");
            }
        }
        if let Some(w) = keep::marks(root).helper {
            words.push_str(&format!(" · its files: {w}"));
        }
        let home = self.home.lock().expect("helper").clone();
        let image = home.as_deref().and_then(|h| {
            let id = image_line(h, "HELPER_IMAGE")?;
            let rev = image_line(h, "HELPER_REVISION").unwrap_or_default();
            Some(format!(
                "image {} from {} (recorded at install)",
                id.trim_start_matches("sha256:")
                    .chars()
                    .take(12)
                    .collect::<String>(),
                rev.chars().take(7).collect::<String>()
            ))
        });
        if let Some(i) = &image {
            words.push_str(&format!(" · {i}"));
        }
        json!({
            "running": running,
            "pinned": PINNED,
            "image": image,
            "server": if s.server.name.is_empty() { Value::Null } else { json!(format!("{} {}", s.server.name, s.server.version).trim().to_string()) },
            "offered": s.offered,
            "allowed": s.tools.len(),
            "fault": s.dark(),
            "stopped_at": s.stopped.as_ref().map(|(t, _)| t.to_rfc3339()),
            "last_error": s.last_error.as_ref().map(|(w, _)| w.clone()),
            "last_error_at": s.last_error.as_ref().map(|(_, t)| t.to_rfc3339()),
            "looked_at": s.looked_at.map(|t| t.to_rfc3339()),
            "up_while_signed_out": self.up_while_signed_out(root, now).then_some(STILL_RUNNING),
            "words": words,
            "src": "the helper at 127.0.0.1:8781 (MCP initialize and tools/list, no Schwab request), looked at each minute; \"built for\" is this terminal's own pin (crates/web/src/schwab_tools.rs PINNED)",
        })
    }
}

pub fn strip_empty(v: &mut Value) {
    fn empty(v: &Value) -> bool {
        match v {
            Value::Null => true,
            Value::String(s) => s.is_empty(),
            Value::Object(o) => o.is_empty(),
            _ => false,
        }
    }
    match v {
        Value::Object(o) => {
            for x in o.values_mut() {
                strip_empty(x);
            }
            o.retain(|_, x| !empty(x));
        }
        Value::Array(a) => {
            for x in a.iter_mut() {
                strip_empty(x);
            }
            a.retain(|x| !empty(x));
        }
        _ => {}
    }
}

fn squashed(k: &str) -> String {
    k.chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}

fn account_key(k: &str) -> bool {
    let n = squashed(k);
    if n.contains("hash") {
        return false;
    }
    let acct = n.contains("account") || n.contains("acct");
    acct && (matches!(n.as_str(), "account" | "acct" | "accounts")
        || ["number", "num", "no", "id"].iter().any(|w| n.contains(w)))
}

fn text_exempt(k: &str) -> bool {
    let n = squashed(k);
    !account_key(k)
        && (n.ends_with("id")
            || ["symbol", "cusip", "hash", "time", "date"]
                .iter()
                .any(|w| n.contains(w)))
}

fn number_exempt(k: &str) -> bool {
    let n = squashed(k);
    if n.contains("account") || n.contains("acct") {
        return false;
    }
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let r = R.get_or_init(|| {
        regex::Regex::new(r"id$|price|qty|quantity|volume|amount|value|balance|cash|equity|power|time|date|interest|cost|size|count|cap|shares|strike|fee|commission|margin|pl$|gain|loss|net|total|bid|ask|last|open|close|high|low|mark|yield|rate|limit|change|percent|delta|gamma|theta|vega|rho|vol|day|year|month|expiration|multiplier|position|long|short|market|requirement|liquidation|outstanding|float|dividend|eps|ratio|range|week|avg|average")
            .expect("regex")
    });
    !account_key(k) && r.is_match(&squashed(k))
}

pub fn mask_long_numbers(t: &str) -> String {
    static RUN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static HEX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static DATE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let run = RUN.get_or_init(|| regex::Regex::new(r"[0-9](?:-?[0-9])+").expect("regex"));
    let hex = HEX.get_or_init(|| regex::Regex::new(r"[0-9A-Fa-f]{32,}").expect("regex"));
    let date =
        DATE.get_or_init(|| regex::Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$").expect("regex"));
    let hashes: Vec<(usize, usize)> = hex.find_iter(t).map(|m| (m.start(), m.end())).collect();
    run.replace_all(t, |c: &regex::Captures| {
        let m = c.get(0).expect("match");
        let digits = m.as_str().bytes().filter(u8::is_ascii_digit).count();
        let in_hash = hashes.iter().any(|(s, e)| m.start() >= *s && m.end() <= *e);
        if digits < 8 || in_hash || date.is_match(m.as_str()) {
            m.as_str().to_string()
        } else {
            mask_account(m.as_str())
        }
    })
    .into_owned()
}

fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub fn mask_account(s: &str) -> String {
    let alnum: String = s.chars().filter(char::is_ascii_alphanumeric).collect();
    schwab::words::mask(&alnum)
}

fn learn(v: &Value, known: &mut HashSet<String>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                if account_key(k) {
                    let mut each = |x: &Value| {
                        if let Some(s) = scalar_text(x) {
                            let s = s.trim().to_string();
                            let whole = !s.starts_with('.') && !s.starts_with('…');
                            if whole && s.chars().filter(char::is_ascii_alphanumeric).count() >= 5 {
                                known.insert(s);
                            }
                        }
                    };
                    match x {
                        Value::Array(a) => a.iter().for_each(&mut each),
                        x => each(x),
                    }
                }
                learn(x, known);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| learn(x, known)),
        _ => {}
    }
}

fn learn_hashes(v: &Value, hashes: &mut HashSet<String>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                if k.to_ascii_lowercase().contains("hash")
                    && let Some(s) = x.as_str().map(str::trim)
                    && s.len() >= 8
                {
                    hashes.insert(s.to_string());
                }
                learn_hashes(x, hashes);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| learn_hashes(x, hashes)),
        _ => {}
    }
}

fn mask_known(t: &str, known: &HashSet<String>) -> String {
    let mut ks: Vec<&String> = known.iter().collect();
    ks.sort_by_key(|k| std::cmp::Reverse(k.len()));
    let mut out = t.to_string();
    for k in ks {
        let mut done = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(k.as_str()) {
            let before = if i == 0 {
                done.chars().last()
            } else {
                rest[..i].chars().last()
            };
            let after = rest[i + k.len()..].chars().next();
            let alone = !before.is_some_and(|c| c.is_ascii_alphanumeric())
                && !after.is_some_and(|c| c.is_ascii_alphanumeric());
            done.push_str(&rest[..i]);
            done.push_str(&if alone {
                mask_account(k)
            } else {
                k.to_string()
            });
            rest = &rest[i + k.len()..];
        }
        done.push_str(rest);
        out = done;
    }
    out
}

fn apply(v: &mut Value, known: &HashSet<String>) {
    apply_under(v, known, None);
}

fn apply_under(v: &mut Value, known: &HashSet<String>, key: Option<&str>) {
    match v {
        Value::Object(o) => {
            let keys: Vec<String> = o.keys().cloned().collect();
            let mut m = Map::new();
            for k in keys {
                let mut x = o.remove(&k).unwrap_or(Value::Null);
                if account_key(&k) {
                    x = match x {
                        Value::Array(a) => Value::Array(
                            a.into_iter()
                                .map(|y| match scalar_text(&y) {
                                    Some(s) => Value::String(mask_account(&s)),
                                    None => y,
                                })
                                .collect(),
                        ),
                        y => match scalar_text(&y) {
                            Some(s) => Value::String(mask_account(&s)),
                            None => {
                                let mut y = y;
                                apply_under(&mut y, known, Some(&k));
                                y
                            }
                        },
                    };
                } else {
                    apply_under(&mut x, known, Some(&k));
                }
                m.insert(mask_long_numbers(&mask_known(&k, known)), x);
            }
            *o = m;
        }
        Value::Array(a) => a.iter_mut().for_each(|x| apply_under(x, known, key)),
        Value::String(s) => {
            let t = mask_known(s, known);
            *s = if key.is_some_and(text_exempt) {
                t
            } else {
                mask_long_numbers(&t)
            };
        }
        Value::Number(n) => {
            let t = n.to_string();
            let long = n.is_u64() && t.len() >= 8;
            if known.contains(&t) || (long && !key.is_some_and(number_exempt)) {
                *v = Value::String(mask_account(&t));
            }
        }
        _ => {}
    }
}

pub fn shown_input(input: &Value) -> Value {
    let mut v = input.clone();
    if let Some(o) = v.as_object_mut() {
        for (k, x) in o.iter_mut() {
            if (k.to_ascii_lowercase().contains("hash") || account_key(k))
                && let Some(s) = scalar_text(x)
            {
                *x = Value::String(mask_account(&s));
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, ro: Option<bool>, d: Option<bool>) -> Tool {
        Tool {
            name: name.into(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            read_only: ro,
            destructive: d,
        }
    }

    #[test]
    fn the_fixed_list_holds_reads_only() {
        for a in ALLOWED {
            assert!(a.starts_with("get_"), "{a}");
            assert!(!is_write(&tool(a, Some(true), None)), "{a}");
            for w in ["preview", "place", "replace", "cancel"] {
                assert!(!a.contains(w), "{a}");
            }
        }
    }

    #[test]
    fn a_write_tool_is_known_by_its_name_or_its_marks() {
        for n in [
            "cancel_order",
            "place_previewed_order",
            "replace_previewed_order",
            "Place_Order",
            "cancelOrder",
            "orders.replace",
        ] {
            assert!(is_write(&tool(n, Some(true), None)), "{n}");
        }
        assert!(is_write(&tool("get_quotes", Some(false), None)));
        assert!(is_write(&tool("get_quotes", None, Some(true))));
        for n in [
            "preview_equity_order",
            "preview_replacement_order",
            "get_market_hours",
        ] {
            assert!(!is_write(&tool(n, Some(true), None)), "{n}");
        }
    }

    #[test]
    fn account_numbers_are_cut_to_three_wherever_they_are() {
        let mut known = HashSet::new();
        let mut v = json!({
            "securitiesAccount": {"accountNumber": "...5678", "accountHash": "HASHFEDCBA9876"},
            "orders": [{"accountNumber": 12345678, "orderId": 99887766, "symbol": "AAPL  240119C00150000"}],
            "transactions": [{"accountNumber": "87654321", "description": "TRANSFER TO 87654321 FROM 12345678"}],
            "accountNumbers": ["11112222"],
            "empty": {"a": null, "b": ""},
            "positions": [],
        });
        strip_empty(&mut v);
        learn(&v, &mut known);
        apply(&mut v, &known);
        let t = v.to_string();
        for whole in ["12345678", "87654321", "11112222", "5678\""] {
            assert!(!t.contains(whole), "{whole} in {t}");
        }
        assert_eq!(v["securitiesAccount"]["accountNumber"], "…678");
        assert_eq!(v["orders"][0]["accountNumber"], "…678");
        assert_eq!(
            v["orders"][0]["orderId"], 99887766,
            "an id is not an account"
        );
        assert_eq!(v["orders"][0]["symbol"], "AAPL  240119C00150000");
        assert_eq!(
            v["transactions"][0]["description"],
            "TRANSFER TO …321 FROM …678"
        );
        assert_eq!(v["accountNumbers"][0], "…222");
        assert_eq!(
            v["securitiesAccount"]["accountHash"], "HASHFEDCBA9876",
            "the hash passes to ASKJ"
        );
        assert_eq!(mask_known("x12345678 12345678.", &known), "x12345678 …678.");
        assert!(v.get("empty").is_none(), "{v}");
        assert_eq!(v["positions"], json!([]));
    }

    #[test]
    fn the_masking_holds_where_check_37_found_it_did_not() {
        let hash = "8E3F9081726354ABCDEF8E3F9081726354ABCDEF8E3F9081726354ABCDEF0918";
        let known = HashSet::new();
        let mut v = json!({
            "transactions": [{"description": "JOURNAL TO 55556666 FROM ACCT 7777-8888", "netAmount": 5}],
            "account": "12345678", "acct": 23456789, "accountNum": "34567890",
            "mainAccountNumber": "45678901", "transferredTo": 56789012,
            "memo": "ACCT12345678 and 1234-5678",
            "orderId": 1003141592653_u64, "transactionId": "98765432101",
            "quoteTime": 1764500000000_u64, "totalVolume": 31415926,
            "symbol": "AAPL  261218C00200000", "cusip": "037833100",
            "tradeDate": "2026-11-30T14:30:00+0000", "accountHash": hash,
            "note": format!("hash {hash} on 2026-11-30"),
            "callExpDateMap": {"2026-12-18:18": {"200.0": []}},
        });
        apply(&mut v, &known);
        let t = v.to_string();
        for whole in [
            "55556666",
            "7777-8888",
            "12345678",
            "23456789",
            "34567890",
            "45678901",
            "56789012",
            "1234-5678",
        ] {
            assert!(!t.contains(whole), "{whole} in {t}");
        }
        assert_eq!(
            v["transactions"][0]["description"],
            "JOURNAL TO …666 FROM ACCT …888"
        );
        assert_eq!(v["memo"], "ACCT…678 and …678");
        assert_eq!(v["transferredTo"], "…012");
        assert_eq!(v["orderId"], 1003141592653_u64);
        assert_eq!(v["transactionId"], "98765432101");
        assert_eq!(v["quoteTime"], 1764500000000_u64);
        assert_eq!(v["totalVolume"], 31415926);
        assert_eq!(v["symbol"], "AAPL  261218C00200000");
        assert_eq!(v["cusip"], "037833100");
        assert_eq!(v["tradeDate"], "2026-11-30T14:30:00+0000");
        assert_eq!(v["accountHash"], hash);
        assert_eq!(v["note"], format!("hash {hash} on 2026-11-30"));
        assert!(v["callExpDateMap"]["2026-12-18:18"].is_object());
        assert_eq!(mask_long_numbers("to 87654321."), "to …321.");
    }

    #[test]
    fn a_number_under_a_key_that_names_an_account_is_cut_whatever_else_the_key_says() {
        let mut v = json!({
            "fromAccount": 12345678, "linkedAccount": 23456789,
            "toAcctCount": 34567890, "AccountValue": 45678901,
            "transfer": {"fromAccount": "56789012"},
            "count": 12345678, "itemCount": 23456789, "discount": 34567890,
            "accountType": "MARGIN",
        });
        apply(&mut v, &HashSet::new());
        assert_eq!(v["fromAccount"], "…678");
        assert_eq!(v["linkedAccount"], "…789");
        assert_eq!(v["toAcctCount"], "…890");
        assert_eq!(v["AccountValue"], "…901");
        assert_eq!(v["transfer"]["fromAccount"], "…012");
        assert_eq!(v["count"], 12345678);
        assert_eq!(v["itemCount"], 23456789);
        assert_eq!(v["discount"], 34567890);
        assert_eq!(v["accountType"], "MARGIN");
    }

    #[test]
    fn the_screen_shows_a_hash_cut_short() {
        let v = shown_input(&json!({"account_hash": "ABCDEF0123456789", "symbols": "SPY"}));
        assert_eq!(v, json!({"account_hash": "…789", "symbols": "SPY"}));
    }
}
