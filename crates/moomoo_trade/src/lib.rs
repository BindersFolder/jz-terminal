//! Moomoo's trading Web API, reads only for now: a paper client and a LIVE client, each with its
//! own codec, its own path prefix and a trade key of its own mode. No request here can place,
//! change or end an order.

#[cfg(test)]
mod client_tests;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod keys;
pub mod live;
pub mod pace;
pub mod paper;
pub mod shapes;

#[cfg(all(feature = "fake", not(debug_assertions)))]
compile_error!(
    "the fake feature is for tests: a release build reaches Moomoo only through the network"
);

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::Value;
use zeroize::Zeroizing;

pub use keys::{LiveKey, PaperKey};
pub use pace::{Lane, Pace};

pub const PAPER_PREFIX: &str = "/api/v1.0/sim-trade";
pub const LIVE_PREFIX: &str = "/api/v1.0/accounts";
const TIMEOUT: Duration = Duration::from_secs(15);
const MOST_BYTES: u64 = 8_000_000;

#[cfg(not(any(test, feature = "fake")))]
pub(crate) fn rest_base() -> &'static str {
    "https://webapi.moomoo.com"
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn rest_base() -> &'static str {
    "http://127.0.0.1:9"
}

/// Paper or LIVE: two APIs at Moomoo, never one built from the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Paper,
    Live,
}

impl Mode {
    pub fn word(self) -> &'static str {
        match self {
            Mode::Paper => "paper",
            Mode::Live => "live",
        }
    }

    pub fn prefix(self) -> &'static str {
        match self {
            Mode::Paper => PAPER_PREFIX,
            Mode::Live => LIVE_PREFIX,
        }
    }
}

/// Every request this crate can make. Each is a GET.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Call {
    PaperAccounts,
    PaperCash,
    PaperPositions,
    PaperOrders,
    PaperHistory,
    LiveAccounts,
    LiveFunds,
    LivePositions,
    LiveMaxQty,
    LiveOrders,
    LiveHistory,
    LiveFills,
    LiveFees,
}

impl Call {
    pub const ALL: [Call; 13] = [
        Call::PaperAccounts,
        Call::PaperCash,
        Call::PaperPositions,
        Call::PaperOrders,
        Call::PaperHistory,
        Call::LiveAccounts,
        Call::LiveFunds,
        Call::LivePositions,
        Call::LiveMaxQty,
        Call::LiveOrders,
        Call::LiveHistory,
        Call::LiveFills,
        Call::LiveFees,
    ];

    pub fn mode(self) -> Mode {
        match self {
            Call::PaperAccounts
            | Call::PaperCash
            | Call::PaperPositions
            | Call::PaperOrders
            | Call::PaperHistory => Mode::Paper,
            _ => Mode::Live,
        }
    }

    pub fn method(self) -> &'static str {
        "GET"
    }

    /// The path after the mode's prefix; `{acc}` and `{id}` stand for an account and an order id.
    pub fn tail(self) -> &'static str {
        match self {
            Call::PaperAccounts => "/accounts",
            Call::PaperCash => "/{acc}/cash-info",
            Call::PaperPositions => "/{acc}/positions",
            Call::PaperOrders => "/{acc}/orders",
            Call::PaperHistory => "/{acc}/history-orders",
            Call::LiveAccounts => "/authorized_trd_accs",
            Call::LiveFunds => "/{acc}/funds",
            Call::LivePositions => "/{acc}/positions",
            Call::LiveMaxQty => "/{acc}/acctradinginfo",
            Call::LiveOrders => "/{acc}/orders",
            Call::LiveHistory => "/{acc}/orders_history",
            Call::LiveFills => "/{acc}/order_fills",
            Call::LiveFees => "/{acc}/orders/{id}/fees",
        }
    }

    /// The query names this call may carry, in the order this crate writes them.
    pub fn query_names(self) -> &'static [&'static str] {
        match self {
            Call::PaperAccounts | Call::PaperCash | Call::LiveAccounts | Call::LiveFees => &[],
            Call::PaperPositions | Call::PaperOrders => &["market"],
            Call::PaperHistory => &["market", "time_begin", "time_end", "page_size", "next_key"],
            Call::LiveFunds => &["currency"],
            Call::LivePositions => &["code"],
            Call::LiveMaxQty => &["code", "order_type", "price"],
            Call::LiveOrders | Call::LiveFills => &["trd_market", "page_size", "page_flag"],
            Call::LiveHistory => &[
                "trd_market",
                "code",
                "start",
                "end",
                "page_size",
                "page_flag",
            ],
        }
    }

    /// A query name whose value is fixed for the whole crate: US stocks in USD, the US margin
    /// paper account.
    fn fixed(name: &str) -> Option<&'static str> {
        match name {
            "market" => Some("100"),
            "currency" => Some("USD"),
            "trd_market" => Some("US"),
            _ => None,
        }
    }
}

/// An account or order id: digits only.
pub fn id_ok(v: &str) -> bool {
    (1..=24).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit())
}

/// An order id: 1 to 64 ASCII letters and digits (Moomoo's LIVE ids may hold letters).
pub fn order_id_ok(v: &str) -> bool {
    (1..=64).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// A plain query value: what Moomoo hands back as a page cursor must be one of these, or the
/// read is not whole.
pub fn plain_value(v: &str) -> bool {
    (1..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

fn matches_tail(pattern: &str, tail: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let t: Vec<&str> = tail.split('/').collect();
    p.len() == t.len()
        && p.iter().zip(&t).all(|(a, b)| match *a {
            "{acc}" => id_ok(b),
            "{id}" => order_id_ok(b),
            _ => a == b,
        })
}

/// The wall every request passes before it is signed: a GET of one of this crate's own paths,
/// under the given mode's prefix only, with only that call's query names, each once, in order.
pub fn gate(mode: Mode, method: &str, path: &str, query: &str) -> Result<Call, String> {
    if method != "GET" {
        return Err(format!("{method} is not a request this crate makes"));
    }
    let Some(tail) = path.strip_prefix(mode.prefix()) else {
        return Err(format!("not a Moomoo {} path", mode.word()));
    };
    let call = Call::ALL
        .into_iter()
        .filter(|c| c.mode() == mode)
        .find(|c| matches_tail(c.tail(), tail))
        .ok_or("not a path this crate asks")?;
    if !query.is_empty() {
        let names = call.query_names();
        let mut last: Option<usize> = None;
        for kv in query.split('&') {
            let Some((k, v)) = kv.split_once('=') else {
                return Err("not a plain query".into());
            };
            let Some(at) = names.iter().position(|n| *n == k) else {
                return Err("not this call's query".into());
            };
            if last.is_some_and(|l| at <= l) {
                return Err("a query name out of order or twice".into());
            }
            last = Some(at);
            if !plain_value(v) {
                return Err("not a plain query value".into());
            }
            if Call::fixed(k).is_some_and(|f| f != v) {
                return Err(format!("{k} is fixed for this program"));
            }
        }
    }
    Ok(call)
}

/// Whether a link Moomoo hands back may be shown: https, a moomoo host, no user part, no port
/// but 443, nothing odd in it.
pub fn jump_link_ok(url: &str) -> bool {
    if url.len() > 2048
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.contains('@') {
        return false;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if port.is_some_and(|p| p != "443") {
        return false;
    }
    let host = host.to_ascii_lowercase();
    let labels_ok = !host.is_empty()
        && host.split('.').all(|l| {
            !l.is_empty()
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    let suffix = [".moomoo", ".com"].concat();
    labels_ok && (host == suffix[1..] || host.ends_with(&suffix))
}

pub struct Req {
    pub call: Call,
    pub path: String,
    pub query: String,
}

impl Req {
    pub fn url(&self) -> String {
        if self.query.is_empty() {
            format!("{}{}", rest_base(), self.path)
        } else {
            format!("{}{}?{}", rest_base(), self.path, self.query)
        }
    }
}

impl std::fmt::Debug for Req {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Req(GET {:?})", self.call)
    }
}

pub struct Resp {
    pub status: u16,
    pub retry_after: Option<u64>,
    pub body: String,
}

pub trait Transport: Send + Sync {
    fn get(&self, req: &Req, headers: &[(&'static str, Zeroizing<String>)])
    -> Result<Resp, String>;
}

struct Net;

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build()
    })
}

fn read_resp(r: ureq::Response) -> Result<Resp, String> {
    use std::io::Read as _;
    let status = r.status();
    let retry_after = r.header("Retry-After").and_then(|v| v.trim().parse().ok());
    let mut buf = Vec::new();
    r.into_reader()
        .take(MOST_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Moomoo's answer could not be read ({:?})", e.kind()))?;
    if buf.len() as u64 > MOST_BYTES {
        return Err("Moomoo's answer was larger than it should be".into());
    }
    Ok(Resp {
        status,
        retry_after,
        body: String::from_utf8_lossy(&buf).to_string(),
    })
}

impl Transport for Net {
    fn get(
        &self,
        req: &Req,
        headers: &[(&'static str, Zeroizing<String>)],
    ) -> Result<Resp, String> {
        let mut r = agent().get(&req.url());
        for (k, v) in headers {
            r = r.set(k, v);
        }
        match r.call() {
            Ok(resp) | Err(ureq::Error::Status(_, resp)) => read_resp(resp),
            Err(ureq::Error::Transport(t)) => {
                Err(format!("Moomoo could not be reached ({})", t.kind()))
            }
        }
    }
}

/// What a failed read was, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// Not asked: this program's pace or Moomoo's last back-off held it.
    Held(String),
    /// The gateway did not take the trade key (401 with -12006 or -12102).
    Key(String),
    /// The key has no trade scope for this (439 with -12009), or is refused here (403 with
    /// -12006).
    Scope(String),
    /// Moomoo said too many requests, or its limiter is down.
    Busy(String),
    /// A reply that is not exactly a shape this crate knows, or a list not read in full.
    Unknown(String),
    /// Anything else Moomoo said, in its words.
    Said(String),
}

impl Fail {
    pub fn words(&self) -> &str {
        match self {
            Fail::Held(w)
            | Fail::Key(w)
            | Fail::Scope(w)
            | Fail::Busy(w)
            | Fail::Unknown(w)
            | Fail::Said(w) => w,
        }
    }

    /// The same failure with the key id taken out of its words.
    pub(crate) fn scrubbed(self, key: &keys::TradeKey) -> Self {
        match self {
            Fail::Held(w) => Fail::Held(key.scrub(&w)),
            Fail::Key(w) => Fail::Key(key.scrub(&w)),
            Fail::Scope(w) => Fail::Scope(key.scrub(&w)),
            Fail::Busy(w) => Fail::Busy(key.scrub(&w)),
            Fail::Unknown(w) => Fail::Unknown(key.scrub(&w)),
            Fail::Said(w) => Fail::Said(key.scrub(&w)),
        }
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.words())
    }
}

pub type Got<T> = Result<T, Fail>;

pub const KEY_REFUSED: &str = "the Moomoo trade key was not accepted (made again, turned off at Moomoo, past its 30 days, or this machine's clock is more than 5 seconds off)";
pub const NO_SCOPE: &str =
    "Moomoo's gateway refused it: the trade key does not have the trade read scope for this";
pub const REFUSED_HERE: &str =
    "Moomoo refused this key here (403): check the key's authorized account and permissions";
/// After HTTP 429 or -12011, sends and reads wait this long (a builder default).
pub const BUSY_COOL_S: u64 = 60;
/// After -13 (Moomoo's limiter down), sends and reads wait this long (a builder default).
pub const DOWN_COOL_S: u64 = 10;
/// A Retry-After longer than this is taken as this (a builder default).
pub const MOST_COOL_S: u64 = 300;

pub(crate) fn cool_s(retry_after: Option<u64>, default: u64) -> u64 {
    retry_after.unwrap_or(default).clamp(1, MOST_COOL_S)
}

pub(crate) fn clip(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).take(200).collect();
    s.trim().to_string()
}

/// Moomoo's own words (messages, titles): clipped, and every run of 6 or more digits shortened
/// to its last 4, so no account or card number is kept or shown whole.
pub(crate) fn words(s: &str) -> String {
    let s = clip(s);
    let mut out = String::with_capacity(s.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= 6 {
            out.push('…');
            out.push_str(&run[run.len() - 4..]);
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in s.chars() {
        if c.is_ascii_digit() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The gateway's own answers, the same in both modes: `{code, trace_id}` and nothing else.
pub(crate) fn gateway(resp: &Resp, v: Option<&Value>, pace: &Pace) -> Option<Fail> {
    let code = v.and_then(|v| {
        let o = v.as_object()?;
        let only = o.keys().all(|k| k == "code" || k == "trace_id");
        if only { o.get("code")?.as_i64() } else { None }
    });
    match (resp.status, code) {
        (401, Some(-12006 | -12102)) => Some(Fail::Key(KEY_REFUSED.into())),
        (403, Some(-12006)) => Some(Fail::Scope(REFUSED_HERE.into())),
        (439, Some(-12009)) => Some(Fail::Scope(NO_SCOPE.into())),
        (429, _) | (_, Some(-12011)) => {
            let wait = cool_s(resp.retry_after, BUSY_COOL_S);
            pace.cool_for(Duration::from_secs(wait));
            Some(Fail::Busy(format!(
                "Moomoo said too many requests from this address: reads wait {wait} seconds"
            )))
        }
        (_, Some(-12301)) | (504, _) => Some(Fail::Said(
            "Moomoo's gateway timed out; nothing is known of the answer".into(),
        )),
        (s, _) if s >= 500 => Some(Fail::Said(format!("Moomoo answered HTTP {s}"))),
        (_, Some(c)) => Some(Fail::Unknown(format!(
            "Moomoo's gateway answered {c} (HTTP {}), not a shape this program knows",
            resp.status
        ))),
        _ => None,
    }
}

pub(crate) const NOT_KNOWN: &str = "Moomoo's answer was not a shape this program knows";

/// The pace each mode shares in this process: one address, one limit per API.
pub fn shared_pace(mode: Mode) -> Arc<Pace> {
    static PAPER: OnceLock<Arc<Pace>> = OnceLock::new();
    static LIVE: OnceLock<Arc<Pace>> = OnceLock::new();
    match mode {
        Mode::Paper => &PAPER,
        Mode::Live => &LIVE,
    }
    .get_or_init(|| Arc::new(Pace::new()))
    .clone()
}

/// What both clients share: the transport, the pace, and asking one gated, signed GET.
pub(crate) struct Core {
    pub(crate) mode: Mode,
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) pace: Arc<Pace>,
}

impl Core {
    pub(crate) fn ask(
        &self,
        key: &keys::TradeKey,
        call: Call,
        lane: Lane,
        acc: Option<&str>,
        order: Option<&str>,
        query: String,
    ) -> Got<Resp> {
        if call.mode() != self.mode {
            return Err(Fail::Said("a request of the other mode".into()));
        }
        let path = format!(
            "{}{}",
            self.mode.prefix(),
            call.tail()
                .replace("{acc}", acc.unwrap_or(""))
                .replace("{id}", order.unwrap_or(""))
        );
        let gated = gate(self.mode, call.method(), &path, &query).map_err(Fail::Said)?;
        if gated != call {
            return Err(Fail::Said(
                "the request did not pass this crate's wall".into(),
            ));
        }
        self.pace.take_room(lane).map_err(Fail::Held)?;
        let req = Req { call, path, query };
        let ts = chrono::Utc::now().timestamp_millis();
        let headers = key.headers(ts, &req.path, &req.query);
        let mut resp = self
            .transport
            .get(&req, &headers)
            .map_err(|e| Fail::Said(key.scrub(&e)))?;
        resp.body = key.scrub(&resp.body);
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_s_gate_takes_only_its_own_paths() {
        assert_eq!(
            gate(Mode::Paper, "GET", "/api/v1.0/sim-trade/accounts", ""),
            Ok(Call::PaperAccounts)
        );
        assert_eq!(
            gate(
                Mode::Paper,
                "GET",
                "/api/v1.0/sim-trade/10000001/positions",
                "market=100"
            ),
            Ok(Call::PaperPositions)
        );
        assert_eq!(
            gate(
                Mode::Live,
                "GET",
                "/api/v1.0/accounts/authorized_trd_accs",
                ""
            ),
            Ok(Call::LiveAccounts)
        );
        assert_eq!(
            gate(
                Mode::Live,
                "GET",
                "/api/v1.0/accounts/281756476993717634/orders",
                "trd_market=US&page_size=100&page_flag=abc_1"
            ),
            Ok(Call::LiveOrders)
        );
        assert_eq!(
            gate(Mode::Live, "GET", "/api/v1.0/accounts/1/orders/2/fees", ""),
            Ok(Call::LiveFees)
        );
        assert_eq!(
            gate(
                Mode::Live,
                "GET",
                "/api/v1.0/accounts/1/orders/FH1D5B797DAC864000/fees",
                ""
            ),
            Ok(Call::LiveFees)
        );
        assert!(order_id_ok("FH1D5B797DAC864000"));
        assert!(!order_id_ok(&"A".repeat(65)) && !order_id_ok("") && !order_id_ok("a-b"));
        assert!(
            gate(
                Mode::Live,
                "GET",
                "/api/v1.0/accounts/FH1/funds",
                "currency=USD"
            )
            .is_err(),
            "an account id stays digits only"
        );
        for (m, p, q) in [
            (Mode::Live, "/api/v1.0/sim-trade/accounts", ""),
            (Mode::Paper, "/api/v1.0/accounts/authorized_trd_accs", ""),
            (
                Mode::Paper,
                "/api/v1.0/sim-trade/abc/positions",
                "market=100",
            ),
            (Mode::Paper, "/api/v1.0/sim-trade/1/positions", "market=1"),
            (
                Mode::Paper,
                "/api/v1.0/sim-trade/1/positions",
                "market=100&market=100",
            ),
            (Mode::Live, "/api/v1.0/accounts/1/funds", "currency=HKD"),
            (
                Mode::Live,
                "/api/v1.0/accounts/1/orders",
                "page_size=100&trd_market=US",
            ),
            (
                Mode::Live,
                "/api/v1.0/accounts/1/orders",
                "trd_market=US&page_flag=a%2Fb",
            ),
            (Mode::Live, "/api/v1.0/accounts/1/orders", "trd_market=HK"),
            (Mode::Live, "/api/v1.0/accounts/1/orders/x_1/fees", ""),
            (Mode::Live, "/api/v1.0/accounts/1/orders/a.b/fees", ""),
            (
                Mode::Live,
                "/api/v1.0/accounts/1/acctradinginfo",
                "code=US.AAPL&order_type=MARKET&session=RTH",
            ),
            (
                Mode::Live,
                "/api/v1.0/accounts/1/../2/funds",
                "currency=USD",
            ),
            (Mode::Live, "/api/v1.0/accounts/1/funds/", "currency=USD"),
        ] {
            assert!(gate(m, "GET", p, q).is_err(), "{m:?} {p}?{q}");
        }
    }

    #[test]
    fn a_jump_link_is_shown_only_for_a_plain_moomoo_https_address() {
        let host = ["moomoo", ".com"].concat();
        for ok in [
            format!("https://{host}/x?y=1"),
            format!("https://www.{host}/a/b"),
            format!("https://m.{host}:443/c"),
            format!("https://WWW.{}", host.to_uppercase()),
        ] {
            assert!(jump_link_ok(&ok), "{ok}");
        }
        for bad in [
            format!("http://{host}/x"),
            format!("https://{host}.evil.example/x"),
            format!("https://evil{host}/x"),
            format!("https://user@{host}/x"),
            format!("https://a:b@{host}/x"),
            format!("https://{host}:8443/x"),
            format!("https://{host}\\@evil.example/"),
            format!("https://{host} /x"),
            format!("https://.{host}/x"),
            format!("https://-a.{host}/x"),
            "javascript:alert(1)".to_string(),
            String::new(),
        ] {
            assert!(!jump_link_ok(&bad), "{bad}");
        }
    }

    #[test]
    fn moomoo_s_words_keep_no_long_number_whole() {
        assert_eq!(
            words("account 281756476993717634 card 1001283068381087 ok"),
            "account …7634 card …1087 ok"
        );
        assert_eq!(words("Margin Account (1087)"), "Margin Account (1087)");
        assert_eq!(words("code 12345 and 123456"), "code 12345 and …3456");
        assert_eq!(words("x\u{7}y 9999999"), "xy …9999");
    }

    #[test]
    fn a_403_with_12006_says_the_key_is_refused_here_and_a_huge_retry_after_is_capped() {
        let pace = Pace::new();
        let r = |status: u16, retry_after: Option<u64>, body: &str| Resp {
            status,
            retry_after,
            body: body.into(),
        };
        let body = r#"{"code":-12006,"trace_id":"t"}"#;
        let v: Value = serde_json::from_str(body).unwrap();
        let f = gateway(&r(403, None, body), Some(&v), &pace).unwrap();
        assert_eq!(f, Fail::Scope(REFUSED_HERE.into()));
        assert!(!f.words().contains("not a shape"));
        let f = gateway(&r(429, Some(u64::MAX), "{}"), None, &pace).unwrap();
        assert!(
            f.words().contains(&format!("wait {MOST_COOL_S} seconds")),
            "{f:?}"
        );
        assert_eq!(cool_s(Some(0), BUSY_COOL_S), 1);
        assert_eq!(cool_s(None, BUSY_COOL_S), BUSY_COOL_S);
    }

    #[test]
    fn a_test_build_reaches_no_moomoo_address() {
        assert!(rest_base().starts_with("http://127.0.0.1:9"));
        let src = include_str!("lib.rs");
        let real = src.matches(["moomoo", ".com"].concat().as_str()).count();
        assert_eq!(real, 1, "the one real host, once, behind cfg(not(test))");
    }
}
