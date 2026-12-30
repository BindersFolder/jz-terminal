pub mod calls;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod shapes;
pub mod spec;

#[cfg(all(feature = "fake", not(debug_assertions)))]
compile_error!(
    "the fake feature is for tests: a release build reaches Alpaca only through the network"
);

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

const BASE: &str = "https://paper-api.alpaca.markets";
const LIVE_BASE: &str = "https://api.alpaca.markets";
const PREFIX: &str = "/v2/";

pub(crate) const ACCOUNT_PATH: &str = "/v2/account";
pub(crate) const ACTIVITIES_PATH: &str = "/v2/account/activities";
pub(crate) const POSITIONS_PATH: &str = "/v2/positions";
pub(crate) const ORDERS_PATH: &str = "/v2/orders";
pub(crate) const BY_CLIENT_ID_PATH: &str = "/v2/orders:by_client_order_id";
pub(crate) const CRYPTO_ASSETS_PATH: &str = "/v2/assets?asset_class=crypto";

/// Requests in any minute, under Alpaca's 200.
pub const PACE_PER_MINUTE: usize = 150;
/// How far past PACE_PER_MINUTE an order's placement may go, above the room kept for stock Sends'
/// reads: one for each Send that can be under way at once (paper and LIVE, stock and coin), so a
/// Send whose own reads took the minute's last room still places (a builder default).
pub const PLACE_ABOVE: usize = 4;
/// How far past PACE_PER_MINUTE a stock Send's own reads may go: no other request takes this
/// room, so a Send's reads fit whatever else filled the minute (a builder default: four reads for
/// each of four stock Sends in a minute).
pub const SEND_READS_ABOVE: usize = 16;
/// How far under PACE_PER_MINUTE coin rows read back after a view stop: the room kept for the
/// reads of Previews and Sends (a builder default).
pub const SEND_ROOM: usize = 16;
const PACE_WORDS: &str =
    " requests to Alpaca in the last minute; nothing more was sent, try again in a minute";

/// The pace's own refusal: made before any connection to Alpaca.
pub(crate) fn pace_refused(words: &str) -> bool {
    words.ends_with(PACE_WORDS)
}
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    Paper,
    Live,
}

impl Mode {
    fn base(self) -> &'static str {
        match self {
            Mode::Paper => BASE,
            Mode::Live => LIVE_BASE,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Mode::Paper => "paper",
            Mode::Live => "live",
        }
    }
}

pub struct Keys {
    id: Zeroizing<String>,
    secret: Zeroizing<String>,
}

impl Keys {
    pub fn new(id: &str, secret: &str) -> Result<Self, String> {
        let ok =
            |v: &str| !v.is_empty() && v.len() <= 256 && v.bytes().all(|b| b.is_ascii_graphic());
        if !ok(id) || !ok(secret) {
            return Err("the Alpaca key id and secret must both be given, each one word".into());
        }
        Ok(Self {
            id: Zeroizing::new(id.to_string()),
            secret: Zeroizing::new(secret.to_string()),
        })
    }

    pub(crate) fn scrub(&self, text: &str) -> String {
        text.replace(self.secret.as_str(), "[secret]")
            .replace(self.id.as_str(), "[key]")
    }
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys([hidden])")
    }
}

pub struct Req {
    pub method: &'static str,
    pub url: String,
    pub json: Option<String>,
}

impl std::fmt::Debug for Req {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Req({} {})", self.method, self.url)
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
    fn call(&self, req: &Req, keys: &Keys) -> Result<Resp, Fail>;
}

pub fn gate(method: &str, url: &str) -> Result<(), String> {
    gate_for(Mode::Paper, method, url)
}

pub fn gate_for(mode: Mode, method: &str, url: &str) -> Result<(), String> {
    let Some(path) = url
        .strip_prefix(mode.base())
        .filter(|p| p.starts_with(PREFIX))
    else {
        return Err(format!("only Alpaca's {} host", mode.word()));
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || "/_-.:?=&".contains(c);
    if !path.chars().all(plain) || path.contains("..") || path.contains("//") {
        return Err("not a plain path".into());
    }
    let bare = path.split('?').next().unwrap_or("");
    let one_order = bare
        .strip_prefix(ORDERS_PATH)
        .and_then(|r| r.strip_prefix('/'))
        .is_some_and(|id| !id.is_empty() && !id.contains('/'));
    match method {
        "GET" => Ok(()),
        "POST" if path == ORDERS_PATH => Ok(()),
        "DELETE" if one_order && bare == path => Ok(()),
        "POST" => Err("POST goes only to the orders path".into()),
        "DELETE" => Err("DELETE goes only to one order".into()),
        _ => Err("only GET, POST and DELETE".into()),
    }
}

#[derive(Default)]
struct Pace(Mutex<VecDeque<Instant>>);

/// What a request is to the pace: a read, an order's placement, a coin row read back after a
/// view, which takes only room the others leave, or a stock Send's own read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Room {
    Read,
    Place,
    Spare,
    SendRead,
}

impl Pace {
    fn take(&self, now: Instant, room: Room) -> Result<(), String> {
        let mut q = self.0.lock().expect("pace");
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            q.pop_front();
        }
        let most = match room {
            Room::Read => PACE_PER_MINUTE,
            Room::Place => PACE_PER_MINUTE + SEND_READS_ABOVE + PLACE_ABOVE,
            Room::Spare => PACE_PER_MINUTE - SEND_ROOM,
            Room::SendRead => PACE_PER_MINUTE + SEND_READS_ABOVE,
        };
        if q.len() >= most {
            let said = if room == Room::Spare {
                most
            } else {
                PACE_PER_MINUTE
            };
            return Err(format!("{said}{PACE_WORDS}"));
        }
        q.push_back(now);
        Ok(())
    }
}

/// A pace shared by the clients a test makes, as the one pace is shared outside tests.
#[cfg(any(test, feature = "fake"))]
#[derive(Clone, Default)]
pub struct TestPace(Arc<Pace>);

#[cfg(any(test, feature = "fake"))]
impl TestPace {
    /// Requests counted in the last minute.
    pub fn used(&self) -> usize {
        let now = Instant::now();
        let mut q = self.0.0.lock().expect("pace");
        q.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        q.len()
    }

    /// Counts requests made now until `n` are counted in the last minute.
    pub fn fill_to(&self, n: usize) {
        let now = Instant::now();
        let mut q = self.0.0.lock().expect("pace");
        while q.len() < n {
            q.push_back(now);
        }
    }
}

type Spent = Arc<Mutex<HashSet<String>>>;

fn shared_spent() -> Spent {
    static S: OnceLock<Spent> = OnceLock::new();
    S.get_or_init(Default::default).clone()
}

fn shared_pace() -> Arc<Pace> {
    static P: OnceLock<Arc<Pace>> = OnceLock::new();
    P.get_or_init(Default::default).clone()
}

pub struct Client {
    mode: Mode,
    keys: Arc<Keys>,
    transport: Arc<dyn Transport>,
    pace: Arc<Pace>,
    spent: Spent,
    reads: Room,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "alpaca::Client({})", self.mode.word())
    }
}

impl Client {
    pub fn new(keys: Keys) -> Self {
        Self::for_mode(Mode::Paper, keys)
    }

    pub fn for_mode(mode: Mode, keys: Keys) -> Self {
        Self {
            mode,
            keys: Arc::new(keys),
            transport: Arc::new(Net(mode)),
            pace: shared_pace(),
            spent: shared_spent(),
            reads: Room::Read,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// This client's requests take only the room under PACE_PER_MINUTE less SEND_ROOM: for coin
    /// rows read back after a view.
    pub fn spare(mut self) -> Self {
        self.reads = Room::Spare;
        self
    }

    /// The same client, its reads taking the room kept above PACE_PER_MINUTE for the reads of a
    /// stock Send under its turn.
    pub fn for_send(&self) -> Self {
        Self {
            mode: self.mode,
            keys: self.keys.clone(),
            transport: self.transport.clone(),
            pace: self.pace.clone(),
            spent: self.spent.clone(),
            reads: Room::SendRead,
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(keys: Keys, transport: Arc<dyn Transport>) -> Self {
        Self::with_mode(Mode::Paper, keys, transport)
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with_mode(mode: Mode, keys: Keys, transport: Arc<dyn Transport>) -> Self {
        Self {
            mode,
            keys: Arc::new(keys),
            transport,
            pace: Arc::new(Pace::default()),
            spent: Arc::new(Mutex::new(HashSet::new())),
            reads: Room::Read,
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with_mode_paced(
        mode: Mode,
        keys: Keys,
        transport: Arc<dyn Transport>,
        pace: &TestPace,
    ) -> Self {
        Self {
            pace: pace.0.clone(),
            ..Self::with_mode(mode, keys, transport)
        }
    }

    fn send(&self, method: &'static str, path: &str, json: Option<String>) -> Result<Resp, Fail> {
        let req = Req {
            method,
            url: format!("{}{path}", self.mode.base()),
            json,
        };
        gate_for(self.mode, req.method, &req.url).map_err(Fail::NotSent)?;
        let room = if method == "POST" {
            Room::Place
        } else {
            self.reads
        };
        self.pace
            .take(Instant::now(), room)
            .map_err(Fail::NotSent)?;
        self.transport.call(&req, &self.keys).map_err(|f| match f {
            Fail::NotSent(w) => Fail::NotSent(self.keys.scrub(&w)),
            Fail::Lost(w) => Fail::Lost(self.keys.scrub(&w)),
        })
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

struct Net(Mode);

impl Transport for Net {
    fn call(&self, req: &Req, keys: &Keys) -> Result<Resp, Fail> {
        gate_for(self.0, req.method, &req.url).map_err(Fail::NotSent)?;
        if !this_build_may_reach() {
            return Err(Fail::NotSent("this build does not reach Alpaca".into()));
        }
        let agent = ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build();
        let r = agent
            .request(req.method, &req.url)
            .set("APCA-API-KEY-ID", keys.id.as_str())
            .set("APCA-API-SECRET-KEY", keys.secret.as_str())
            .set("Accept", "application/json");
        let out = match &req.json {
            Some(j) => r.set("Content-Type", "application/json").send_string(j),
            None => r.call(),
        };
        let resp = match out {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(match t.kind() {
                    ureq::ErrorKind::Dns => {
                        Fail::NotSent("Alpaca's address could not be looked up".into())
                    }
                    ureq::ErrorKind::ConnectionFailed => {
                        Fail::NotSent("no connection to Alpaca".into())
                    }
                    ureq::ErrorKind::Io => {
                        Fail::Lost("the connection to Alpaca broke or timed out".into())
                    }
                    _ => Fail::Lost("the request to Alpaca failed".into()),
                });
            }
        };
        let status = resp.status();
        let body = resp
            .into_string()
            .map_err(|_| Fail::Lost("Alpaca's answer could not be read".into()))?;
        Ok(Resp { status, body })
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::collections::HashMap;

    type Answers = HashMap<String, Result<(u16, String), Fail>>;

    #[derive(Default)]
    pub struct Canned {
        answers: Mutex<Answers>,
        pub sent: Mutex<Vec<(String, String, Option<String>)>>,
    }

    impl Canned {
        pub fn answer(&self, method: &str, path: &str, status: u16, body: &str) {
            self.answers
                .lock()
                .unwrap()
                .insert(format!("{method} {path}"), Ok((status, body.to_string())));
        }

        pub fn fail(&self, method: &str, path: &str, f: Fail) {
            self.answers
                .lock()
                .unwrap()
                .insert(format!("{method} {path}"), Err(f));
        }
    }

    impl Transport for Canned {
        fn call(&self, req: &Req, _: &Keys) -> Result<Resp, Fail> {
            self.sent
                .lock()
                .unwrap()
                .push((req.method.into(), req.url.clone(), req.json.clone()));
            let path = req
                .url
                .strip_prefix(BASE)
                .or_else(|| req.url.strip_prefix(LIVE_BASE))
                .unwrap_or("");
            let key = format!("{} {path}", req.method);
            let bare = format!("{} {}", req.method, path.split('?').next().unwrap_or(""));
            let a = self.answers.lock().unwrap();
            match a.get(&key).or_else(|| a.get(&bare)) {
                Some(Ok((s, b))) => Ok(Resp {
                    status: *s,
                    body: b.clone(),
                }),
                Some(Err(f)) => Err(f.clone()),
                None => Ok(Resp {
                    status: 404,
                    body: r#"{"code":40410000,"message":"not found"}"#.into(),
                }),
            }
        }
    }

    pub fn keys() -> Keys {
        Keys::new("PKTESTKEYID0001", "SECRETVALUE-abcdef-0001").unwrap()
    }

    pub fn client() -> (Client, Arc<Canned>) {
        let c = Arc::new(Canned::default());
        (Client::with(keys(), c.clone()), c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_paper_host_s_v2_paths_pass_the_gate() {
        let ok = [
            ("GET", format!("{BASE}/v2/account")),
            ("GET", format!("{BASE}/v2/orders?status=open&limit=50")),
            ("POST", format!("{BASE}/v2/orders")),
            (
                "DELETE",
                format!("{BASE}/v2/orders/61e69015-8549-4bfd-b9c3-01e75843f47d"),
            ),
        ];
        for (m, u) in &ok {
            assert_eq!(gate(m, u), Ok(()), "{m} {u}");
        }
        let live = ["https://", "api.", "alpaca", ".markets"].concat();
        let bad = [
            ("GET", format!("{live}/v2/account")),
            ("GET", format!("{BASE}.example.com/v2/account")),
            ("GET", format!("{BASE}:443/v2/account")),
            ("GET", format!("{BASE}/v1/account")),
            ("GET", format!("{BASE}/v2/../v1/x")),
            ("GET", format!("{BASE}/v2/account#x")),
            (
                "GET",
                ["http://paper-api.", "alpaca", ".markets/v2/account"].concat(),
            ),
            (
                "GET",
                ["https://data.", "alpaca", ".markets/v2/stocks/bars"].concat(),
            ),
            ("POST", format!("{BASE}/v2/orders/x")),
            ("POST", format!("{BASE}/v2/account")),
            ("DELETE", format!("{BASE}/v2/orders")),
            ("DELETE", format!("{BASE}/v2/positions/SPY")),
            ("DELETE", format!("{BASE}/v2/orders/a/b")),
            ("PATCH", format!("{BASE}/v2/orders/abc")),
        ];
        for (m, u) in &bad {
            assert!(gate(m, u).is_err(), "{m} {u}");
        }
    }

    #[test]
    fn the_crate_names_no_other_alpaca_host() {
        let host = ["alpaca", ".markets"].concat();
        let stream = ["wss", ":"].concat();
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
                let text = std::fs::read_to_string(&f).unwrap();
                seen += 1;
                assert!(!text.contains(&stream), "{} names a stream", f.display());
                for (i, _) in text.match_indices(&host) {
                    let before = &text[..i];
                    assert!(
                        before.ends_with("https://paper-api.") || before.ends_with("https://api."),
                        "{} names an Alpaca host that is neither paper nor live",
                        f.display()
                    );
                }
            }
        }
        assert!(seen >= 3);
        assert_eq!(BASE, "https://paper-api.alpaca.markets");
        assert_eq!(LIVE_BASE, "https://api.alpaca.markets");
    }

    #[test]
    fn each_mode_s_gate_takes_its_own_host_and_never_the_other() {
        let ok = [
            ("GET", "/v2/account"),
            ("GET", "/v2/orders?status=open&limit=50"),
            ("POST", "/v2/orders"),
            ("DELETE", "/v2/orders/61e69015-8549-4bfd-b9c3-01e75843f47d"),
        ];
        for (mode, host, other) in [
            (Mode::Paper, BASE, LIVE_BASE),
            (Mode::Live, LIVE_BASE, BASE),
        ] {
            for (m, p) in &ok {
                assert_eq!(gate_for(mode, m, &format!("{host}{p}")), Ok(()), "{p}");
                assert!(gate_for(mode, m, &format!("{other}{p}")).is_err(), "{p}");
            }
            let bad = [
                ("GET", format!("{host}.example.com/v2/account")),
                ("GET", format!("{host}:443/v2/account")),
                ("GET", format!("{host}/v1/account")),
                ("GET", format!("{host}/v2/../v1/x")),
                (
                    "GET",
                    format!("{}/v2/account", host.replace("https", "http")),
                ),
                ("GET", format!("x.{host}/v2/account")),
                ("POST", format!("{host}/v2/orders/x")),
                ("POST", format!("{host}/v2/account")),
                ("DELETE", format!("{host}/v2/orders")),
                ("DELETE", format!("{host}/v2/positions/SPY")),
                ("PATCH", format!("{host}/v2/orders/abc")),
            ];
            for (m, u) in &bad {
                assert!(gate_for(mode, m, u).is_err(), "{m} {u}");
            }
        }
        assert!(gate("GET", &format!("{LIVE_BASE}/v2/account")).is_err());
        assert_eq!(gate("GET", &format!("{BASE}/v2/account")), Ok(()));
    }

    #[test]
    fn a_client_asks_only_its_own_mode_s_host() {
        for (mode, host) in [(Mode::Paper, BASE), (Mode::Live, LIVE_BASE)] {
            let t = Arc::new(testing::Canned::default());
            let c = Client::with_mode(mode, testing::keys(), t.clone());
            assert_eq!(c.mode(), mode);
            assert!(format!("{c:?}").contains(mode.word()));
            let _ = c.send("GET", ACCOUNT_PATH, None);
            let _ = c.send("GET", POSITIONS_PATH, None);
            let _ = c.send("POST", ORDERS_PATH, Some("{}".into()));
            let _ = c.send("DELETE", "/v2/orders/abc-1", None);
            let sent = t.sent.lock().unwrap();
            assert_eq!(sent.len(), 4);
            for (_, url, _) in sent.iter() {
                assert!(url.starts_with(&format!("{host}/v2/")), "{url}");
            }
        }
        let t = Arc::new(testing::Canned::default());
        let c = Client::with(testing::keys(), t.clone());
        assert_eq!(c.mode(), Mode::Paper);
        assert_eq!(Client::new(testing::keys()).mode(), Mode::Paper);
        assert_eq!(
            Client::for_mode(Mode::Live, testing::keys()).mode(),
            Mode::Live
        );
    }

    #[test]
    fn the_network_transport_is_bound_to_its_mode_and_a_test_build_reaches_neither() {
        let live = Req {
            method: "GET",
            url: format!("{LIVE_BASE}{ACCOUNT_PATH}"),
            json: None,
        };
        let paper = Req {
            method: "GET",
            url: format!("{BASE}{ACCOUNT_PATH}"),
            json: None,
        };
        assert_eq!(
            Net(Mode::Live).call(&paper, &testing::keys()).err(),
            Some(Fail::NotSent("only Alpaca's live host".into()))
        );
        assert_eq!(
            Net(Mode::Paper).call(&live, &testing::keys()).err(),
            Some(Fail::NotSent("only Alpaca's paper host".into()))
        );
        for (m, r) in [(Mode::Live, &live), (Mode::Paper, &paper)] {
            assert_eq!(
                Net(m).call(r, &testing::keys()).err(),
                Some(Fail::NotSent("this build does not reach Alpaca".into()))
            );
        }
    }

    #[test]
    fn the_keys_never_show() {
        let k = testing::keys();
        let c = Client::with(testing::keys(), Arc::new(testing::Canned::default()));
        let r = Req {
            method: "GET",
            url: format!("{BASE}{ACCOUNT_PATH}"),
            json: None,
        };
        for text in [format!("{k:?}"), format!("{c:?}"), format!("{r:?}")] {
            assert!(!text.contains("PKTESTKEYID0001"), "{text}");
            assert!(!text.contains("SECRETVALUE"), "{text}");
        }
        assert_eq!(
            k.scrub("bad key PKTESTKEYID0001 / SECRETVALUE-abcdef-0001"),
            "bad key [key] / [secret]"
        );
        assert!(Keys::new("", "x").is_err());
        assert!(Keys::new("a", "").is_err());
        assert!(Keys::new("a b", "c").is_err());
        assert!(Keys::new("a", "c\n").is_err());
    }

    #[test]
    fn a_failure_s_words_lose_the_key_values() {
        let (c, t) = testing::client();
        t.fail(
            "GET",
            ACCOUNT_PATH,
            Fail::Lost("echo PKTESTKEYID0001 SECRETVALUE-abcdef-0001".into()),
        );
        let e = c.send("GET", ACCOUNT_PATH, None).err().unwrap();
        assert_eq!(e, Fail::Lost("echo [key] [secret]".into()));
    }

    #[test]
    fn the_door_refuses_before_sending() {
        let (c, t) = testing::client();
        assert!(matches!(
            c.send("POST", ACCOUNT_PATH, None),
            Err(Fail::NotSent(_))
        ));
        assert!(matches!(
            c.send("GET", "/v1/x", None),
            Err(Fail::NotSent(_))
        ));
        assert_eq!(t.sent.lock().unwrap().len(), 0);
    }

    #[test]
    fn the_pace_refuses_past_the_minute_s_limit() {
        let p = Pace::default();
        let t = Instant::now();
        for _ in 0..PACE_PER_MINUTE {
            p.take(t, Room::Read).unwrap();
        }
        assert!(p.take(t, Room::Read).is_err());
        assert!(p.take(t + Duration::from_secs(61), Room::Read).is_ok());
    }

    #[test]
    fn a_placement_goes_past_a_minute_full_of_reads_and_reads_never_do() {
        let p = Pace::default();
        let t = Instant::now();
        for _ in 0..PACE_PER_MINUTE {
            p.take(t, Room::Read).unwrap();
        }
        assert!(p.take(t, Room::Read).is_err());
        for _ in 0..SEND_READS_ABOVE + PLACE_ABOVE {
            p.take(t, Room::Place).unwrap();
        }
        assert!(p.take(t, Room::Place).is_err());
        assert!(p.take(t, Room::Read).is_err());
    }

    #[test]
    fn a_stock_send_s_reads_fit_a_minute_others_filled_and_its_placement_fits_after() {
        let p = Pace::default();
        let t = Instant::now();
        for _ in 0..PACE_PER_MINUTE {
            p.take(t, Room::Read).unwrap();
        }
        assert!(p.take(t, Room::Read).is_err());
        assert!(p.take(t, Room::Spare).is_err());
        for _ in 0..SEND_READS_ABOVE {
            p.take(t, Room::SendRead).unwrap();
        }
        let w = p.take(t, Room::SendRead).unwrap_err();
        assert!(pace_refused(&w), "{w}");
        assert!(p.take(t, Room::Read).is_err());
        for _ in 0..PLACE_ABOVE {
            p.take(t, Room::Place).unwrap();
        }
        assert!(p.take(t, Room::Place).is_err());
        const { assert!(PACE_PER_MINUTE + SEND_READS_ABOVE + PLACE_ABOVE < 200) };
    }

    #[test]
    fn coin_read_backs_stop_where_the_room_kept_for_sends_begins() {
        let p = Pace::default();
        let t = Instant::now();
        for _ in 0..PACE_PER_MINUTE - SEND_ROOM {
            p.take(t, Room::Spare).unwrap();
        }
        let w = p.take(t, Room::Spare).unwrap_err();
        assert!(pace_refused(&w), "{w}");
        for _ in 0..SEND_ROOM {
            p.take(t, Room::Read).unwrap();
        }
        assert!(p.take(t, Room::Read).is_err());
        assert!(p.take(t, Room::Place).is_ok());
    }

    #[test]
    fn only_the_service_s_release_build_reaches_alpaca() {
        assert!(may_reach(false, Some("station")));
        assert!(!may_reach(true, Some("station")));
        assert!(!may_reach(false, Some("alpaca-1234")));
        assert!(!may_reach(false, None));
        let r = Net(Mode::Paper).call(
            &Req {
                method: "GET",
                url: format!("{BASE}{ACCOUNT_PATH}"),
                json: None,
            },
            &testing::keys(),
        );
        assert_eq!(
            r.err(),
            Some(Fail::NotSent("this build does not reach Alpaca".into()))
        );
        let r = Net(Mode::Paper).call(
            &Req {
                method: "GET",
                url: "https://example.com/v2/account".into(),
                json: None,
            },
            &testing::keys(),
        );
        assert!(matches!(r, Err(Fail::NotSent(_))));
    }
}
