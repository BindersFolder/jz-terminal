pub mod auth;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod helper;
pub mod keep;
pub mod market;
pub mod reads;
pub mod shapes;
pub mod streamer;
pub mod trade;
pub mod words;

#[cfg(all(feature = "fake", not(debug_assertions)))]
compile_error!(
    "the fake feature is for tests: a release build reaches Schwab only through the network"
);

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const HOST: &str = "api.schwabapi.com";
pub const BASE: &str = "https://api.schwabapi.com";
pub const AUTHORIZE_PATH: &str = "/v1/oauth/authorize";
pub const TOKEN_PATH: &str = "/v1/oauth/token";
pub const ACCOUNT_NUMBERS_PATH: &str = "/trader/v1/accounts/accountNumbers";
pub const ACCOUNT_PATH: &str = "/trader/v1/accounts/";
pub const USER_PREFERENCE_PATH: &str = "/trader/v1/userPreference";
pub const QUOTES_PATH: &str = "/marketdata/v1/quotes";
pub const PRICE_HISTORY_PATH: &str = "/marketdata/v1/pricehistory";

/// Requests in any minute, under Schwab's 120.
pub const PACE_PER_MINUTE: usize = 100;
const TIMEOUT: Duration = Duration::from_secs(20);

pub struct Req {
    pub method: &'static str,
    pub url: String,
    pub authorization: String,
    pub form: Option<Vec<(&'static str, String)>>,
    pub json: Option<String>,
    pub trade: Option<trade::Pass>,
}

impl std::fmt::Debug for Req {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Req")
    }
}

pub struct Resp {
    pub status: u16,
    pub body: String,
    pub location: Option<String>,
}

pub trait Transport: Send + Sync {
    fn call(&self, req: &Req) -> Result<Resp, String>;
}

pub fn gate(method: &str, url: &str) -> Result<(), String> {
    let Some(rest) = url.strip_prefix("https://") else {
        return Err("only https to Schwab's API host".into());
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    if host != HOST {
        return Err("only Schwab's API host".into());
    }
    let bare = path.split('?').next().unwrap_or("");
    let decoded = words::decode(bare).ok_or("not a plain path")?;
    for p in [bare, decoded.as_str()] {
        if p.contains("..") || p.contains('#') || p.contains('\\') {
            return Err("not a plain path".into());
        }
        if p.to_ascii_lowercase().contains(&["ord", "er"].concat()) {
            return Err("no such address in this program".into());
        }
    }
    match method {
        "GET" if bare != TOKEN_PATH => Ok(()),
        "POST" if path == TOKEN_PATH => Ok(()),
        "GET" | "POST" => Err("POST goes only to the token address".into()),
        _ => Err("only GET, and POST to the token address".into()),
    }
}

#[derive(Default)]
pub struct Pace(Mutex<VecDeque<Instant>>);

impl Pace {
    /// `always` is counted and never refused.
    fn take(&self, now: Instant, always: bool) -> Result<(), String> {
        let mut q = self.0.lock().expect("pace");
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            q.pop_front();
        }
        if q.len() >= PACE_PER_MINUTE && !always {
            return Err(format!(
                "{PACE_PER_MINUTE} requests to Schwab in the last minute; nothing more was sent, try again in a minute"
            ));
        }
        q.push_back(now);
        Ok(())
    }
}

fn shared_pace() -> Arc<Pace> {
    static P: std::sync::OnceLock<Arc<Pace>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default).clone()
}

#[derive(Clone)]
pub struct Client {
    transport: Arc<dyn Transport>,
    pace: Arc<Pace>,
    exits: bool,
}

impl Client {
    pub fn new() -> Self {
        Self {
            transport: Arc::new(Net),
            pace: shared_pace(),
            exits: false,
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(transport: Arc<dyn Transport>) -> Self {
        Self {
            transport,
            pace: Arc::new(Pace::default()),
            exits: false,
        }
    }

    /// The same client for a sale of what is held or a cancel: its requests count in the
    /// minute like every other, and are never held back by it.
    pub fn for_exits(&self) -> Self {
        Self {
            exits: true,
            ..self.clone()
        }
    }

    pub fn send(&self, req: Req) -> Result<Resp, String> {
        if req.trade.is_some() || req.json.is_some() {
            return Err("only the ticket's door sends this".into());
        }
        gate(req.method, &req.url)?;
        // The only POST here renews the sign-in: without it no sale or cancel goes either.
        let always = self.exits || req.method == "POST";
        self.pace.take(Instant::now(), always)?;
        self.transport.call(&req)
    }

    pub(crate) fn send_trade(&self, req: Req) -> Result<Resp, String> {
        if req.trade.is_none() {
            return Err("not the ticket's request".into());
        }
        trade::gate(req.method, &req.url)?;
        self.pace.take(Instant::now(), self.exits)?;
        self.transport.call(&req)
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

pub fn may_reach(test_build: bool, exe: Option<&str>) -> bool {
    !test_build && exe == Some("station")
}

fn this_build_may_reach() -> bool {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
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
    fn call(&self, req: &Req) -> Result<Resp, String> {
        match (&req.trade, &req.json, &req.form) {
            (None, None, _) => gate(req.method, &req.url)?,
            (Some(_), _, None) => trade::gate(req.method, &req.url)?,
            _ => return Err("not a request this program sends".into()),
        }
        if !this_build_may_reach() {
            return Err("this build does not reach Schwab".into());
        }
        let agent = ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build();
        let r = agent
            .request(req.method, &req.url)
            .set("Authorization", &req.authorization)
            .set("Accept", "application/json");
        let out = match (&req.form, &req.json) {
            (Some(f), _) => {
                let pairs: Vec<(&str, &str)> = f.iter().map(|(k, v)| (*k, v.as_str())).collect();
                r.send_form(&pairs)
            }
            (None, Some(j)) => r.set("Content-Type", "application/json").send_string(j),
            (None, None) => r.call(),
        };
        let resp = match out {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(match t.kind() {
                    ureq::ErrorKind::Dns => "Schwab's address could not be looked up",
                    ureq::ErrorKind::ConnectionFailed => "no connection to Schwab",
                    ureq::ErrorKind::Io => "the connection to Schwab broke or timed out",
                    ureq::ErrorKind::TooManyRedirects => "Schwab answered with a redirect",
                    _ => "the request to Schwab failed",
                }
                .into());
            }
        };
        let status = resp.status();
        let location = resp.header("Location").map(str::to_string);
        let body = resp
            .into_string()
            .map_err(|_| "Schwab's answer could not be read".to_string())?;
        Ok(Resp {
            status,
            body,
            location,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Count(Mutex<usize>);
    impl Transport for Count {
        fn call(&self, _: &Req) -> Result<Resp, String> {
            *self.0.lock().unwrap() += 1;
            Ok(Resp {
                status: 200,
                body: "{}".into(),
                location: None,
            })
        }
    }

    fn req(method: &'static str, url: &str) -> Req {
        Req {
            method,
            url: url.into(),
            authorization: "Bearer x".into(),
            form: None,
            json: None,
            trade: None,
        }
    }

    #[test]
    fn only_get_and_the_token_post_to_schwabs_host_are_sent() {
        let t = Arc::new(Count(Mutex::new(0)));
        let c = Client::with(t.clone());
        let refused = [
            ("PUT", format!("{BASE}{ACCOUNT_NUMBERS_PATH}")),
            ("DELETE", format!("{BASE}{ACCOUNT_NUMBERS_PATH}")),
            ("PATCH", format!("{BASE}{QUOTES_PATH}")),
            ("POST", format!("{BASE}{QUOTES_PATH}")),
            ("POST", format!("{BASE}{TOKEN_PATH}?x=1")),
            ("GET", format!("{BASE}{TOKEN_PATH}")),
            ("GET", "https://example.com/marketdata/v1/quotes".into()),
            (
                "GET",
                "http://api.schwabapi.com/marketdata/v1/quotes".into(),
            ),
            ("GET", "https://api.schwabapi.com.evil.example/x".into()),
            ("GET", "https://api.schwabapi.com:444/x".into()),
            ("GET", "https://user@api.schwabapi.com/x".into()),
            (
                "GET",
                format!("{BASE}/trader/v1/accounts/h/{}", ["ord", "ers"].concat()),
            ),
            (
                "GET",
                format!("{BASE}/trader/v1/{}", ["Ord", "ers"].concat()),
            ),
            ("GET", format!("{BASE}/trader/v1/accounts/../x")),
            ("GET", format!("{BASE}/trader/v1/accounts/h/%6Frders")),
            ("GET", format!("{BASE}/trader/v1/accounts/h/%4F%52DERS")),
            ("GET", format!("{BASE}/trader/v1/accounts/%2E%2E/x")),
            ("GET", format!("{BASE}/trader/v1/accounts/%zz")),
        ];
        for (m, u) in refused {
            let m: &'static str = Box::leak(m.to_string().into_boxed_str());
            assert!(c.send(req(m, &u)).is_err(), "{m} {u}");
        }
        assert_eq!(*t.0.lock().unwrap(), 0, "nothing refused was sent");
        assert!(
            c.send(req("GET", &format!("{BASE}{QUOTES_PATH}?symbols=SPY")))
                .is_ok()
        );
        assert!(c.send(req("POST", &format!("{BASE}{TOKEN_PATH}"))).is_ok());
        assert_eq!(*t.0.lock().unwrap(), 2);
    }

    #[test]
    fn only_the_ticket_s_door_names_a_trading_address() {
        let needle = ["ord", "er"].concat();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut seen = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let text = std::fs::read_to_string(&p).unwrap().to_ascii_lowercase();
            if p.ends_with("trade.rs") {
                seen += 1;
                continue;
            }
            assert!(!text.contains(&needle), "{} names it", p.display());
            let pass = ["pa", "ss("].concat();
            let send = ["send_", "trade("].concat();
            assert_eq!(
                text.matches(&pass).count(),
                0,
                "{} makes a pass",
                p.display()
            );
            let allowed = usize::from(p.ends_with("lib.rs"));
            assert!(
                text.matches(&send).count() <= allowed,
                "{} calls the ticket's send",
                p.display()
            );
        }
        assert_eq!(seen, 1);
    }

    #[test]
    fn plain_send_refuses_the_ticket_s_requests() {
        let t = Arc::new(Count(Mutex::new(0)));
        let c = Client::with(t.clone());
        let mut r = req("POST", &format!("{BASE}{TOKEN_PATH}"));
        r.json = Some("{}".into());
        assert!(c.send(r).is_err());
        for (m, u) in trade::tests_addresses() {
            assert!(c.send(req(m, &u)).is_err(), "{m} {u}");
            assert!(Net.call(&req(m, &u)).is_err(), "{m} {u}");
        }
        assert_eq!(*t.0.lock().unwrap(), 0);
    }

    #[test]
    fn the_network_is_reached_in_one_place_and_that_place_checks_itself() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let text = std::fs::read_to_string(&p).unwrap();
            if !p.ends_with("lib.rs") {
                assert!(!text.contains("ureq"), "{} uses ureq", p.display());
            }
        }
        let r = Net.call(&req("DELETE", &format!("{BASE}{QUOTES_PATH}")));
        assert_eq!(
            r.err().as_deref(),
            Some("only GET, and POST to the token address")
        );
    }

    #[test]
    fn the_pace_refuses_past_the_minute_s_limit() {
        let t = Arc::new(Count(Mutex::new(0)));
        let c = Client::with(t.clone());
        for _ in 0..PACE_PER_MINUTE {
            c.send(req("GET", &format!("{BASE}{QUOTES_PATH}"))).unwrap();
        }
        assert!(c.send(req("GET", &format!("{BASE}{QUOTES_PATH}"))).is_err());
        assert_eq!(*t.0.lock().unwrap(), PACE_PER_MINUTE);
        let get = || req("GET", &format!("{BASE}{QUOTES_PATH}"));
        c.for_exits().send(get()).expect("an exit is never held");
        c.send(req("POST", &format!("{BASE}{TOKEN_PATH}")))
            .expect("nor the renewal");
        assert_eq!(*t.0.lock().unwrap(), PACE_PER_MINUTE + 2);
        assert!(c.send(get()).is_err());
    }

    #[test]
    fn only_the_service_s_release_build_reaches_schwab() {
        assert!(may_reach(false, Some("station")));
        assert!(!may_reach(true, Some("station")));
        assert!(!may_reach(false, Some("schwab-1234")));
        assert!(!may_reach(false, None));
        let r = Net.call(&req("GET", &format!("{BASE}{QUOTES_PATH}")));
        assert_eq!(r.err().as_deref(), Some("this build does not reach Schwab"));
    }
}
