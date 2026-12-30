pub mod calls;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod market;
pub mod shapes;
pub mod sign;
pub mod spec;

#[cfg(all(feature = "fake", not(debug_assertions)))]
compile_error!(
    "the fake feature is for tests: a release build reaches Webull only through the network"
);

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

const BASE: &str = "https://api.sandbox.webull.com";
const LIVE_BASE: &str = "https://api.webull.com";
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

    pub(crate) fn host(self) -> &'static str {
        &self.base()["https://".len()..]
    }

    pub fn word(self) -> &'static str {
        match self {
            Mode::Paper => "paper",
            Mode::Live => "live",
        }
    }
}

#[cfg(test)]
pub(crate) fn host() -> &'static str {
    Mode::Paper.host()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Call {
    Accounts,
    Balance,
    Positions,
    OpenOrders,
    Order,
    Place,
    Cancel,
    TokenCreate,
    TokenCheck,
    StockSnapshots,
    StockBars,
    StockTicks,
    StockDepths,
    GainersLosers,
    CryptoSnapshots,
    CryptoBars,
    FuturesSnapshots,
    FuturesBars,
    Watchlists,
    WatchlistCreate,
    WatchlistAdd,
    WatchlistDelete,
    CryptoCoins,
}

impl Call {
    pub const ALL: [Call; 23] = [
        Call::Accounts,
        Call::Balance,
        Call::Positions,
        Call::OpenOrders,
        Call::Order,
        Call::Place,
        Call::Cancel,
        Call::TokenCreate,
        Call::TokenCheck,
        Call::StockSnapshots,
        Call::StockBars,
        Call::StockTicks,
        Call::StockDepths,
        Call::GainersLosers,
        Call::CryptoSnapshots,
        Call::CryptoBars,
        Call::FuturesSnapshots,
        Call::FuturesBars,
        Call::Watchlists,
        Call::WatchlistCreate,
        Call::WatchlistAdd,
        Call::WatchlistDelete,
        Call::CryptoCoins,
    ];

    pub fn method(self) -> &'static str {
        match self {
            Call::Place
            | Call::Cancel
            | Call::TokenCreate
            | Call::TokenCheck
            | Call::StockBars
            | Call::WatchlistCreate
            | Call::WatchlistAdd
            | Call::WatchlistDelete => "POST",
            _ => "GET",
        }
    }

    pub fn takes_body(self) -> bool {
        matches!(
            self,
            Call::Place
                | Call::Cancel
                | Call::TokenCheck
                | Call::StockBars
                | Call::WatchlistCreate
                | Call::WatchlistAdd
                | Call::WatchlistDelete
        )
    }

    pub fn is_order(self) -> bool {
        matches!(self, Call::Place | Call::Cancel)
    }

    pub fn is_data(self) -> bool {
        !self.is_order() && !self.is_trading_read() && !self.is_token()
    }

    pub fn is_token(self) -> bool {
        matches!(self, Call::TokenCreate | Call::TokenCheck)
    }

    fn is_trading_read(self) -> bool {
        matches!(
            self,
            Call::Accounts
                | Call::Balance
                | Call::Positions
                | Call::OpenOrders
                | Call::Order
                | Call::CryptoCoins
        )
    }

    pub fn path(self) -> &'static str {
        match self {
            Call::Accounts => "/trading/accounts/list",
            Call::Balance => "/trading/assets/balances/get",
            Call::Positions => "/trading/assets/positions/list",
            Call::OpenOrders => "/trading/orders/open-orders/list",
            Call::Order => "/trading/orders/get",
            Call::Place => "/trading/orders/place",
            Call::Cancel => "/trading/orders/cancel",
            Call::TokenCreate => "/auth/tokens/create",
            Call::TokenCheck => "/auth/tokens/check",
            Call::StockSnapshots => "/market-data/stocks/snapshots/list",
            Call::StockBars => "/market-data/stocks/bars/list",
            Call::StockTicks => "/market-data/stocks/ticks/list",
            Call::StockDepths => "/market-data/stocks/depths/list",
            Call::GainersLosers => "/market-data/screeners/gainers-losers/list",
            Call::CryptoSnapshots => "/market-data/crypto/snapshots/list",
            Call::CryptoBars => "/market-data/crypto/bars/list",
            Call::FuturesSnapshots => "/market-data/futures/snapshots/list",
            Call::FuturesBars => "/market-data/futures/bars/list",
            Call::Watchlists => "/market-data/watchlists/list",
            Call::WatchlistCreate => "/market-data/watchlists/create",
            Call::WatchlistAdd => "/market-data/watchlists/instruments/add",
            Call::WatchlistDelete => "/market-data/watchlists/delete",
            Call::CryptoCoins => "/trading/instruments/crypto/profiles/list",
        }
    }

    pub fn made_in(self, mode: Mode) -> bool {
        match mode {
            Mode::Paper => self.is_order() || self.is_trading_read(),
            Mode::Live => true,
        }
    }

    pub fn x_version(self) -> &'static str {
        "v3"
    }

    fn matching_query_names(self, given: &[&str]) -> Option<&'static [&'static str]> {
        const EMPTY: &[&str] = &[];
        const ACCT: &[&str] = &["account_id"];
        const OPEN_FIRST: &[&str] = &["account_id", "page_size"];
        const OPEN_NEXT: &[&str] = &["account_id", "page_size", "last_client_order_id"];
        const ORDER: &[&str] = &["account_id", "client_order_id"];
        const SNAP: &[&str] = &[
            "symbols",
            "category",
            "extend_hour_required",
            "overnight_required",
        ];
        const TICKS: &[&str] = &["symbol", "category", "count", "trading_sessions"];
        const DEPTHS: &[&str] = &["symbol", "category", "depth", "overnight_required"];
        const RANKS: &[&str] = &["rank_type", "category", "sort_by", "direction"];
        const LIST: &[&str] = &["symbols", "category"];
        const BARS: &[&str] = &["symbols", "category", "timespan", "count"];
        const COINS_NEXT: &[&str] = &["symbols", "category", "pagination_key"];
        let allowed: &[&[&str]] = match self {
            Call::Accounts
            | Call::Place
            | Call::Cancel
            | Call::TokenCreate
            | Call::TokenCheck
            | Call::StockBars
            | Call::Watchlists
            | Call::WatchlistCreate
            | Call::WatchlistAdd
            | Call::WatchlistDelete => &[EMPTY],
            Call::Balance | Call::Positions => &[ACCT],
            Call::OpenOrders => &[OPEN_FIRST, OPEN_NEXT],
            Call::Order => &[ORDER],
            Call::StockSnapshots => &[SNAP],
            Call::StockTicks => &[TICKS],
            Call::StockDepths => &[DEPTHS],
            Call::GainersLosers => &[RANKS],
            Call::CryptoSnapshots | Call::FuturesSnapshots => &[LIST],
            Call::CryptoBars | Call::FuturesBars => &[BARS],
            Call::CryptoCoins => &[LIST, COINS_NEXT],
        };
        allowed.iter().copied().find(|q| *q == given)
    }

    fn pace(self, mode: Mode) -> &'static [(Duration, usize)] {
        const S1: Duration = Duration::from_secs(1);
        const S2: Duration = Duration::from_secs(2);
        const S10: Duration = Duration::from_secs(10);
        const S30: Duration = Duration::from_secs(30);
        const S60: Duration = Duration::from_secs(60);
        match self {
            Call::Accounts => &[(S2, 1), (S30, 5)],
            Call::TokenCreate => &[(S10, 2)],
            Call::TokenCheck => &[(S10, 5)],
            Call::CryptoBars | Call::FuturesBars => &[(S1, 1)],
            Call::CryptoCoins => &[(S60, 60)],
            c if c.is_data() => &[],
            Call::Balance => &[(S2, 1), (S60, 15)],
            c if mode == Mode::Live && c.is_order() => &[(S60, 60)],
            _ if mode == Mode::Live => &[(S1, 1)],
            _ => &[(S2, 1), (S60, 18)],
        }
    }

    /// The pace in a lane. The coin lane is its own: with the main lane it stays inside Webull's
    /// limits (LIVE 2 reads every 2 seconds and 600 orders or cancels a minute, 10 account lists
    /// every 30 seconds, 30 of each a minute in the sandbox), at most 12 a minute and 4 lists
    /// every 30 seconds (builder defaults).
    fn pace_in(self, mode: Mode, lane: Lane) -> &'static [(Duration, usize)] {
        const S2: Duration = Duration::from_secs(2);
        const S30: Duration = Duration::from_secs(30);
        const S60: Duration = Duration::from_secs(60);
        match (self.lane(lane), self) {
            (Lane::Main, c) => c.pace(mode),
            (Lane::Coin, Call::Accounts) => &[(S2, 1), (S30, 4)],
            (Lane::Coin, _) => &[(S2, 1), (S60, COIN_LANE_A_MINUTE)],
        }
    }

    /// The one limit both lanes share: a LIVE read's, which the main lane alone can fill. The
    /// main lane still has its read every 2 seconds, since the coin lane makes one in as many.
    fn pace_of_both(self, mode: Mode) -> Option<(Duration, usize)> {
        let own = mode == Mode::Live && self.is_trading_read();
        let read = own && !matches!(self, Call::Accounts | Call::Balance | Call::CryptoCoins);
        read.then_some((Duration::from_secs(2), 2))
    }

    /// The lane a call is paced in: only trading calls have a coin lane.
    fn lane(self, lane: Lane) -> Lane {
        let own = (self.is_order() || self.is_trading_read()) && self != Call::CryptoCoins;
        if own { lane } else { Lane::Main }
    }
}

/// Whose share of Webull's trading allowance a call takes: the main lane, or the coin lane, kept
/// apart so a coin read never takes room a stock read waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Lane {
    #[default]
    Main,
    Coin,
}

/// Of Webull's coin-details allowance, the reads only a sale's check may use (a builder default).
pub const COINS_KEPT_FOR_SALES: usize = 10;

/// Each trading call in the coin lane, a minute (a builder default).
pub const COIN_LANE_A_MINUTE: usize = 12;

/// Of each trading call's minute in the sandbox, what the stops' looks leave for the rest (a
/// builder default).
pub const KEPT_FROM_LOOKS: usize = 6;

/// The longest a stop's sale waits for one request's turn (a builder default).
pub const TURN_WITHIN: Duration = Duration::from_secs(8);

const PACED: &str = "of this request to Webull within";
const TURN_TAKEN: &str = "a stop's sale is waiting to make this request to Webull";

/// Whether these words are this program's own pace refusing: nothing was sent.
pub fn is_paced(words: &str) -> bool {
    words.contains(PACED) || words.contains(TURN_TAKEN)
}

/// After a refusal by a pace of a second or two, how long to wait before asking once more.
/// None: the words are another failure's, or a longer window is full.
pub fn paced_wait(words: &str) -> Option<Duration> {
    const OVER: Duration = Duration::from_millis(50);
    if words.contains(TURN_TAKEN) {
        return Some(Duration::from_secs(1) + OVER);
    }
    let (_, after) = words.split_once(PACED)?;
    let (n, after) = after.trim_start().split_once(' ')?;
    let secs: u64 = n.parse().ok()?;
    let short = secs <= 2
        && after
            .trim_start_matches("seconds")
            .trim_start_matches("second")
            .starts_with(" already");
    short.then_some(Duration::from_secs(secs) + OVER)
}

fn seconds(n: u64) -> String {
    if n == 1 {
        "1 second".into()
    } else {
        format!("{n} seconds")
    }
}

pub const DATA_PER_MINUTE: usize = 150;
pub const DATA_COOL_FOR: Duration = Duration::from_secs(60);

pub struct Keys {
    mode: Mode,
    app_key: Zeroizing<String>,
    app_secret: Zeroizing<String>,
    token: Option<Zeroizing<String>>,
}

fn header_word(v: &str) -> bool {
    !v.is_empty() && v.len() <= 512 && v.bytes().all(|b| b.is_ascii_graphic())
}

impl Keys {
    pub fn new(app_key: &str, app_secret: &str) -> Result<Self, String> {
        Self::of(Mode::Paper, app_key, app_secret)
    }

    pub fn live(app_key: &str, app_secret: &str) -> Result<Self, String> {
        Self::of(Mode::Live, app_key, app_secret)
    }

    fn of(mode: Mode, app_key: &str, app_secret: &str) -> Result<Self, String> {
        if !header_word(app_key) || !header_word(app_secret) {
            return Err(
                "the Webull App Key and App Secret must both be given, each one word".into(),
            );
        }
        Ok(Self {
            mode,
            app_key: Zeroizing::new(app_key.to_string()),
            app_secret: Zeroizing::new(app_secret.to_string()),
            token: None,
        })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    pub fn with_token(mut self, token: &str) -> Result<Self, String> {
        if !header_word(token) {
            return Err("the Webull access token must be one word".into());
        }
        self.token = Some(Zeroizing::new(token.to_string()));
        Ok(self)
    }

    pub(crate) fn said(&self, body: &str) -> String {
        shapes::clip(&self.scrub(&shapes::words_full(body)))
    }

    pub fn scrub(&self, text: &str) -> String {
        let mut vals: Vec<(&str, &str)> = vec![
            (self.app_secret.as_str(), "[secret]"),
            (self.app_key.as_str(), "[key]"),
        ];
        if let Some(tok) = &self.token {
            vals.push((tok.as_str(), "[token]"));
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

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys([hidden])")
    }
}

impl std::fmt::Display for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Webull {} keys [hidden]", self.mode.word())
    }
}

pub struct Req {
    pub mode: Mode,
    pub call: Call,
    pub query: Vec<(&'static str, String)>,
    pub body: Option<String>,
}

impl Req {
    pub fn method(&self) -> &'static str {
        self.call.method()
    }

    pub fn url(&self) -> String {
        let mut u = format!("{}{}", self.mode.base(), self.call.path());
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

fn plain_value(v: &str) -> bool {
    (1..=64).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

pub fn gate(method: &str, url: &str) -> Result<Call, String> {
    gate_for(Mode::Paper, method, url)
}

pub fn gate_for(mode: Mode, method: &str, url: &str) -> Result<Call, String> {
    let Some(rest) = url.strip_prefix(mode.base()).filter(|r| r.starts_with('/')) else {
        return Err(match mode {
            Mode::Paper => "only Webull's sandbox host".into(),
            Mode::Live => "only Webull's production host".into(),
        });
    };
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    let Some(call) = Call::ALL.into_iter().find(|c| c.path() == path) else {
        return Err("not a path this crate asks".into());
    };
    if !call.made_in(mode) {
        return Err(format!("a {} client does not ask {path}", mode.word()));
    }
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
                let list =
                    (call.is_data() || call == Call::CryptoCoins) && v.split(',').count() <= 100;
                if !(plain_value(v) || list && v.split(',').all(plain_value)) {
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
    state: Mutex<PaceState>,
}

#[derive(Default)]
struct PaceState {
    seen: HashMap<(Mode, Call, Lane), VecDeque<Instant>>,
    data: VecDeque<Instant>,
    cool_until: Option<Instant>,
    /// Stops' sales, and presses (true), waiting for a request's room: nobody else takes it
    /// meanwhile, and no press takes a sale's.
    waiting: HashMap<(Mode, Call, bool), usize>,
}

/// Why a request may not go now, and how long until it may.
struct Full {
    words: String,
    frees: Duration,
}

/// A stop's sale or a press waiting for its turn, until dropped.
struct Waiting<'a>(&'a Pace, (Mode, Call, bool));

impl<'a> Waiting<'a> {
    fn new(pace: &'a Pace, mode: Mode, call: Call, asks: Asks) -> Self {
        let who = (mode, call, matches!(asks, Asks::Press));
        *pace.lock().waiting.entry(who).or_default() += 1;
        Self(pace, who)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        if let Some(n) = s.waiting.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                s.waiting.remove(&self.1);
            }
        }
    }
}

fn age(now: Instant, t: Instant) -> Duration {
    now.saturating_duration_since(t)
}

fn prune(q: &mut VecDeque<Instant>, now: Instant) {
    q.retain(|t| age(now, *t) < Duration::from_secs(60));
}

impl PaceState {
    fn cooling(&self, now: Instant) -> Option<Duration> {
        self.cool_until
            .filter(|t| *t > now)
            .map(|t| t.saturating_duration_since(now))
    }
}

impl Pace {
    fn new(on: bool) -> Self {
        Self {
            on,
            state: Mutex::new(PaceState::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PaceState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn data_used(&self, now: Instant) -> usize {
        let mut s = self.lock();
        prune(&mut s.data, now);
        s.data.len()
    }

    fn cooling(&self, now: Instant) -> Option<Duration> {
        self.lock().cooling(now)
    }

    fn cool(&self, now: Instant) {
        let until = now + DATA_COOL_FOR;
        let mut s = self.lock();
        if s.cool_until.is_none_or(|t| t < until) {
            s.cool_until = Some(until);
        }
    }

    #[cfg(test)]
    fn take(&self, mode: Mode, call: Call, now: Instant) -> Result<(), String> {
        self.take_leaving(mode, call, Lane::Main, now, 0)
    }

    /// As take, leaving `keep` of this call's minute for the calls that may use them.
    fn take_leaving(
        &self,
        mode: Mode,
        call: Call,
        lane: Lane,
        now: Instant,
        keep: usize,
    ) -> Result<(), String> {
        self.pass(mode, call, lane, now, Asks::Plain(keep), true)
            .map_err(|f| f.words)
    }

    /// Waits for this request's room and takes it. One that would wait longer than `within` is
    /// refused at once.
    fn wait(
        &self,
        mode: Mode,
        call: Call,
        lane: Lane,
        asks: Asks,
        within: Duration,
        still: Option<&Still>,
    ) -> Result<(), String> {
        const LOOKS_EVERY: Duration = Duration::from_millis(20);
        let started = Instant::now();
        let mut waiting = None;
        loop {
            let now = Instant::now();
            let Err(full) = self.pass(mode, call, lane, now, asks, true) else {
                return Ok(());
            };
            if age(now, started) + full.frees > within {
                return Err(full.words);
            }
            if !matches!(asks, Asks::Plain(_)) {
                waiting.get_or_insert_with(|| Waiting::new(self, mode, call, asks));
            }
            let frees = full.frees + Duration::from_millis(1);
            match (asks, still) {
                // What a press waits to read can come from elsewhere meanwhile.
                (Asks::Press, Some(still)) => {
                    std::thread::sleep(frees.min(LOOKS_EVERY));
                    still()?;
                }
                _ => std::thread::sleep(frees),
            }
        }
    }

    /// While some coin-lane call has used its minute in this mode: the seconds until every such
    /// call has room again.
    fn coin_minute_full(&self, mode: Mode, now: Instant) -> Option<u64> {
        if !self.on {
            return None;
        }
        let mut s = self.lock();
        let mut wait: Option<Duration> = None;
        for ((m, call, lane), q) in s.seen.iter_mut() {
            if *m != mode || *lane != Lane::Coin || *call == Call::Accounts {
                continue;
            }
            prune(q, now);
            if q.len() < COIN_LANE_A_MINUTE {
                continue;
            }
            let frees = q[q.len() - COIN_LANE_A_MINUTE];
            let left = Duration::from_secs(60).saturating_sub(age(now, frees));
            wait = Some(wait.map_or(left, |w| w.max(left)));
        }
        wait.map(|w| w.as_secs() + u64::from(w.subsec_nanos() > 0))
    }

    fn minute_used(&self, mode: Mode, call: Call, lane: Lane, now: Instant) -> usize {
        let mut s = self.lock();
        let q = s.seen.entry((mode, call, call.lane(lane))).or_default();
        prune(q, now);
        q.len()
    }

    /// Whether the call would pass now, taking nothing.
    fn room(&self, mode: Mode, call: Call, lane: Lane, now: Instant) -> Result<(), String> {
        self.pass(mode, call, lane, now, Asks::Plain(0), false)
            .map_err(|f| f.words)
    }

    fn press_room(&self, mode: Mode, call: Call, lane: Lane, now: Instant, times: usize) -> bool {
        if self
            .pass(mode, call, lane, now, Asks::Press, false)
            .is_err()
        {
            return false;
        }
        let Some((window, most)) = call.pace_of_both(mode).filter(|_| self.on) else {
            return true;
        };
        let s = self.lock();
        let lanes = [Lane::Main, Lane::Coin];
        let seen = lanes.iter().filter_map(|l| s.seen.get(&(mode, call, *l)));
        let lately = seen.flatten().filter(|t| age(now, **t) < window).count();
        lately + times <= most
    }

    fn pass(
        &self,
        mode: Mode,
        call: Call,
        lane: Lane,
        now: Instant,
        asks: Asks,
        take: bool,
    ) -> Result<(), Full> {
        if !self.on {
            return Ok(());
        }
        const MINUTE: Duration = Duration::from_secs(60);
        let mut s = self.lock();
        let data = call.is_data();
        if data {
            if let Some(left) = s.cooling(now) {
                return Err(Full {
                    words: format!(
                        "Webull said too many requests: no market data is asked for {} more seconds",
                        left.as_secs().max(1)
                    ),
                    frees: left,
                });
            }
            prune(&mut s.data, now);
            if s.data.len() >= DATA_PER_MINUTE {
                return Err(Full {
                    words: format!(
                        "{DATA_PER_MINUTE} market-data requests to Webull within 60 seconds already; nothing more was asked, try again shortly"
                    ),
                    frees: MINUTE.saturating_sub(age(now, s.data[0])),
                });
            }
        }
        let lane = call.lane(lane);
        let both = call.pace_of_both(mode);
        let keep = match asks {
            Asks::Plain(keep) => keep,
            Asks::Turn | Asks::Press => 0,
        };
        let ahead = |press| s.waiting.contains_key(&(mode, call, press));
        let ahead = match asks {
            Asks::Plain(_) => ahead(false) || ahead(true),
            Asks::Press => ahead(false),
            Asks::Turn => false,
        };
        if ahead && (lane == Lane::Main || both.is_some()) {
            return Err(Full {
                words: format!("{TURN_TAKEN}; nothing more was sent, try again shortly"),
                frees: Duration::from_secs(1),
            });
        }
        let mut own = vec![];
        let mut all = vec![];
        for l in [Lane::Main, Lane::Coin] {
            let Some(q) = s.seen.get_mut(&(mode, call, l)) else {
                continue;
            };
            prune(q, now);
            if l == lane {
                own.extend(q.iter().copied());
            }
            all.extend(q.iter().copied());
        }
        all.sort();
        // A press goes by Webull's own limit alone, where that is kept as well: two reads one after
        // the other, and the next waits.
        let ours = match asks {
            Asks::Press if both.is_some() => &[][..],
            _ => call.pace_in(mode, lane),
        };
        let windows = ours.iter().map(|w| (*w, &own));
        let mut full: Option<Full> = None;
        for ((window, most), times) in windows.chain(both.map(|w| (w, &all))) {
            let recent: Vec<Instant> = times
                .iter()
                .copied()
                .filter(|t| age(now, *t) < window)
                .collect();
            let n = recent.len();
            let keep = if window == MINUTE { keep } else { 0 };
            if n + keep < most {
                continue;
            }
            // Room again once enough of them have left the window.
            let gone = (n + keep - most).min(n.saturating_sub(1));
            let frees = recent
                .get(gone)
                .map_or(window, |t| window.saturating_sub(age(now, *t)));
            let within = seconds(window.as_secs());
            let words = if n >= most {
                format!("{most} {PACED} {within} already; nothing more was sent, try again shortly")
            } else {
                format!(
                    "{n} {PACED} {within} already, the rest kept for sales; nothing more was sent, try again shortly"
                )
            };
            // The words are those of the limit that has room last.
            if full.as_ref().is_none_or(|f| frees > f.frees) {
                full = Some(Full { words, frees });
            }
        }
        if let Some(full) = full {
            return Err(full);
        }
        if !take {
            return Ok(());
        }
        s.seen.entry((mode, call, lane)).or_default().push_back(now);
        if data {
            s.data.push_back(now);
        }
        Ok(())
    }
}

/// How a request asks for its room.
#[derive(Debug, Clone, Copy)]
enum Asks {
    /// Leaving this many of its minute.
    Plain(usize),
    /// All of the room, and ahead of the rest while it waits.
    Turn,
    /// As Turn, for a press of a pad key: its LIVE reads are held only by Webull's own limit.
    Press,
}

#[cfg(any(test, feature = "fake"))]
#[derive(Clone)]
pub struct TestPace(Arc<Pace>);

#[cfg(any(test, feature = "fake"))]
impl Default for TestPace {
    fn default() -> Self {
        Self(Arc::new(Pace::new(true)))
    }
}

#[cfg(any(test, feature = "fake"))]
impl TestPace {
    /// Takes the coin lane's room to place an order now, as a placement just made would.
    pub fn coin_placed(&self, mode: Mode) {
        let _ = self
            .0
            .take_leaving(mode, Call::Place, Lane::Coin, Instant::now(), 0);
    }

    /// Uses the coin lane's minute of placements, `ago` back, as that many placements would.
    pub fn coin_minute_used(&self, mode: Mode, ago: Duration) {
        let at = Instant::now() - ago;
        let mut s = self.0.lock();
        let q = s.seen.entry((mode, Call::Place, Lane::Coin)).or_default();
        for _ in 0..COIN_LANE_A_MINUTE {
            q.push_back(at);
        }
    }

    /// Uses `n` of this call's minute in the main lane, `ago` back, as that many calls would.
    pub fn main_used(&self, mode: Mode, call: Call, n: usize, ago: Duration) {
        let at = Instant::now() - ago;
        let mut s = self.0.lock();
        let q = s.seen.entry((mode, call, Lane::Main)).or_default();
        for _ in 0..n {
            q.push_back(at);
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
    P.get_or_init(|| Arc::new(Pace::new(true))).clone()
}

pub fn data_budget() -> (usize, usize, Option<u64>) {
    let p = shared_pace();
    let now = Instant::now();
    (
        p.data_used(now),
        DATA_PER_MINUTE,
        p.cooling(now).map(|d| d.as_secs().max(1)),
    )
}

/// Asked just before each request of a client that waits for its room; its words stop it.
pub type Still = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// Told the status of each answer Webull gives a client.
pub type Heard = Arc<dyn Fn(u16) + Send + Sync>;

pub struct Client {
    mode: Mode,
    keys: Keys,
    transport: Arc<dyn Transport>,
    pace: Arc<Pace>,
    lane: Lane,
    spent: Spent,
    waits: Option<(Asks, Still)>,
    heard: Option<Heard>,
}

/// Room to place one order, taken already.
pub struct PlaceTurn(());

/// How a request finds its room.
enum Room {
    Take(usize),
    Taken,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "webull::Client({})", self.mode.word())
    }
}

impl Client {
    pub fn new(keys: Keys) -> Self {
        Self::for_mode(Mode::Paper, keys)
    }

    pub fn for_mode(mode: Mode, keys: Keys) -> Self {
        Self {
            mode,
            keys,
            transport: Arc::new(Net(mode)),
            pace: shared_pace(),
            lane: Lane::Main,
            spent: shared_spent(),
            waits: None,
            heard: None,
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// This client in the coin lane: its trading calls are paced apart from the main lane's.
    pub fn coin_lane(mut self) -> Self {
        self.lane = Lane::Coin;
        self
    }

    pub fn lane(&self) -> Lane {
        self.lane
    }

    /// This client for a stop's sale: each request waits up to TURN_WITHIN for its room, ahead
    /// of the clients that do not wait, and `still` is asked when it is about to go.
    pub fn in_turn(mut self, still: Still) -> Self {
        self.waits = Some((Asks::Turn, still));
        self
    }

    /// This client for a press of a pad key: in turn as a stop's sale is, and a LIVE read of it
    /// is held only by Webull's own limit. `still` is asked all through a wait, and ends it.
    pub fn pressed(mut self, still: Still) -> Self {
        self.waits = Some((Asks::Press, still));
        self
    }

    /// The same behind every other client: each request also leaves `keep` of its minute.
    pub fn patient(mut self, keep: usize, still: Still) -> Self {
        self.waits = Some((Asks::Plain(keep), still));
        self
    }

    pub fn heard_by(mut self, heard: Heard) -> Self {
        self.heard = Some(heard);
        self
    }

    /// Takes the room to place one order, waiting for it if this client waits, so that what must
    /// be true when the order goes is checked after the wait.
    pub fn place_turn(&self) -> Result<PlaceTurn, String> {
        self.room_for(Call::Place, 0)?;
        Ok(PlaceTurn(()))
    }

    fn room_for(&self, call: Call, keep: usize) -> Result<(), String> {
        let (mode, lane) = (self.mode, self.lane);
        match &self.waits {
            Some((asks, still)) => {
                let still = Some(still);
                self.pace.wait(mode, call, lane, *asks, TURN_WITHIN, still)
            }
            None => {
                let now = Instant::now();
                self.pace.take_leaving(mode, call, lane, now, keep)
            }
        }
    }

    /// While the coin lane's minute is used up for some call in this mode: seconds until it frees.
    pub fn coin_minute_full(&self) -> Option<u64> {
        self.pace.coin_minute_full(self.mode, Instant::now())
    }

    /// How many of this call this program made in this client's mode and lane within the last
    /// minute, every caller's counted; nothing is taken.
    pub fn minute_used(&self, call: Call) -> usize {
        self.pace
            .minute_used(self.mode, call, self.lane, Instant::now())
    }

    /// Whether a place would pass this program's pace now; nothing is taken.
    pub fn place_room(&self) -> Result<(), String> {
        self.pace
            .room(self.mode, Call::Place, self.lane, Instant::now())
    }

    /// Whether a press could read the balance now; nothing is taken.
    pub fn balance_room(&self) -> bool {
        let (p, now) = (&self.pace, Instant::now());
        p.press_room(self.mode, Call::Balance, self.lane, now, 1)
    }

    /// Whether a press could read the working orders and the positions now, this many times over;
    /// nothing is taken.
    pub fn press_room(&self, times: usize) -> bool {
        let now = Instant::now();
        [Call::OpenOrders, Call::Positions]
            .into_iter()
            .all(|c| self.pace.press_room(self.mode, c, self.lane, now, times))
    }

    /// A tag of this client's App Key, held in memory only: what is kept from one key's reads is
    /// never used for another's.
    pub fn key_tag(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.keys.app_key.as_str().hash(&mut h);
        h.finish()
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(keys: Keys, transport: Arc<dyn Transport>) -> Self {
        Self::with_mode(Mode::Paper, keys, transport)
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with_mode(mode: Mode, keys: Keys, transport: Arc<dyn Transport>) -> Self {
        Self {
            mode,
            keys,
            transport,
            pace: Arc::new(Pace::new(false)),
            lane: Lane::Main,
            spent: Arc::new(Mutex::new(HashSet::new())),
            waits: None,
            heard: None,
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
            mode,
            keys,
            transport,
            pace: pace.0.clone(),
            lane: Lane::Main,
            spent: Arc::new(Mutex::new(HashSet::new())),
            waits: None,
            heard: None,
        }
    }

    fn headers(&self, req: &Req) -> Headers {
        let ts = sign::timestamp(chrono::Utc::now());
        let nonce = sign::nonce();
        let query: Vec<(&str, &str)> = req.query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let signature = sign::signature(
            &self.keys.app_secret,
            &sign::Signing {
                path: req.call.path(),
                query: &query,
                body: req.body.as_deref().map(str::as_bytes),
                host: self.mode.host(),
                app_key: &self.keys.app_key,
                timestamp: &ts,
                nonce: &nonce,
            },
        );
        let z = |s: &str| Zeroizing::new(s.to_string());
        let mut h = vec![
            ("x-app-key", z(&self.keys.app_key)),
            ("x-timestamp", z(&ts)),
            ("x-signature", Zeroizing::new(signature)),
            ("x-signature-algorithm", z(sign::ALGORITHM)),
            ("x-signature-version", z(sign::VERSION)),
            ("x-signature-nonce", z(&nonce)),
            ("x-version", z(req.call.x_version())),
        ];
        if let Some(t) = self.keys.token.as_ref().filter(|_| !req.call.is_token()) {
            h.push(("x-access-token", z(t)));
        }
        if req.body.is_some() {
            h.push(("Content-Type", z("application/json")));
        }
        h.push(("Accept", z("application/json")));
        Headers(h)
    }

    fn send(&self, call: Call, query: &[(&str, &str)], body: Option<String>) -> Result<Resp, Fail> {
        self.send_in(call, query, body, Room::Take(0))
    }

    fn send_in(
        &self,
        call: Call,
        query: &[(&str, &str)],
        body: Option<String>,
        room: Room,
    ) -> Result<Resp, Fail> {
        let names: Vec<&str> = query.iter().map(|(k, _)| *k).collect();
        let Some(canonical) = call.matching_query_names(&names) else {
            return Err(Fail::NotSent("not this call's query".into()));
        };
        if body.is_some() != call.takes_body() {
            return Err(Fail::NotSent("not this call's body".into()));
        }
        if self.keys.mode != self.mode {
            return Err(Fail::NotSent(format!(
                "{} keys on a {} client: nothing was asked",
                self.keys.mode.word(),
                self.mode.word()
            )));
        }
        let req = Req {
            mode: self.mode,
            call,
            query: canonical
                .iter()
                .zip(query)
                .map(|(n, (_, v))| (*n, v.to_string()))
                .collect(),
            body,
        };
        gate_for(self.mode, req.method(), &req.url()).map_err(Fail::NotSent)?;
        if let Room::Take(keep) = room {
            self.room_for(call, keep).map_err(Fail::NotSent)?;
        }
        if let Some((_, still)) = &self.waits {
            still().map_err(Fail::NotSent)?;
        }
        let headers = self.headers(&req);
        let r = self.transport.call(&req, &headers);
        if let (Ok(r), Some(heard)) = (&r, &self.heard) {
            heard(r.status);
        }
        r.map_err(|f| match f {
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
    fn call(&self, req: &Req, headers: &Headers) -> Result<Resp, Fail> {
        let url = req.url();
        if req.mode != self.0 {
            return Err(Fail::NotSent(format!(
                "a {} request on the {} connection",
                req.mode.word(),
                self.0.word()
            )));
        }
        gate_for(self.0, req.method(), &url).map_err(Fail::NotSent)?;
        if !this_build_may_reach() {
            return Err(Fail::NotSent("this build does not reach Webull".into()));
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
            Some(b) => r.send_string(b),
            None => r.call(),
        };
        let resp = match out {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(match t.kind() {
                    ureq::ErrorKind::Dns => {
                        Fail::NotSent("Webull's address could not be looked up".into())
                    }
                    ureq::ErrorKind::ConnectionFailed => {
                        Fail::NotSent("no connection to Webull".into())
                    }
                    ureq::ErrorKind::Io => {
                        Fail::Lost("the connection to Webull broke or timed out".into())
                    }
                    _ => Fail::Lost("the request to Webull failed".into()),
                });
            }
        };
        let status = resp.status();
        let body = resp
            .into_string()
            .map_err(|_| Fail::Lost("Webull's answer could not be read".into()))?;
        Ok(Resp { status, body })
    }
}

#[cfg(any(test, feature = "fake"))]
pub(crate) fn signed_with(req: &Req, headers: &Headers, secret: &str) -> bool {
    let query: Vec<(&str, &str)> = req.query.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let s = sign::Signing {
        path: req.call.path(),
        query: &query,
        body: req.body.as_deref().map(str::as_bytes),
        host: req.mode.host(),
        app_key: headers.get("x-app-key").unwrap_or(""),
        timestamp: headers.get("x-timestamp").unwrap_or(""),
        nonce: headers.get("x-signature-nonce").unwrap_or(""),
    };
    headers.get("x-signature") == Some(sign::signature(secret, &s).as_str())
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    type Answers = HashMap<String, Result<(u16, String), Fail>>;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Seen {
        pub method: String,
        pub url: String,
        pub body: Option<String>,
    }

    #[derive(Default)]
    pub struct Canned {
        answers: Mutex<Answers>,
        pub sent: Mutex<Vec<Seen>>,
        pub bad_signatures: Mutex<usize>,
    }

    impl Canned {
        pub fn answer(&self, call: Call, status: u16, body: &str) {
            self.answers
                .lock()
                .unwrap()
                .insert(call.path().into(), Ok((status, body.to_string())));
        }

        pub fn fail(&self, call: Call, f: Fail) {
            self.answers
                .lock()
                .unwrap()
                .insert(call.path().into(), Err(f));
        }

        pub fn posts(&self) -> usize {
            self.sent
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.method == "POST")
                .count()
        }
    }

    pub fn signed_right(req: &Req, headers: &Headers) -> bool {
        signed_with(req, headers, SECRET)
    }

    impl Transport for Canned {
        fn call(&self, req: &Req, headers: &Headers) -> Result<Resp, Fail> {
            self.sent.lock().unwrap().push(Seen {
                method: req.method().into(),
                url: req.url(),
                body: req.body.clone(),
            });
            if !signed_right(req, headers) {
                *self.bad_signatures.lock().unwrap() += 1;
            }
            let a = self.answers.lock().unwrap();
            match a.get(req.call.path()) {
                Some(Ok((s, b))) => Ok(Resp {
                    status: *s,
                    body: b.clone(),
                }),
                Some(Err(f)) => Err(f.clone()),
                None => Ok(Resp {
                    status: 404,
                    body: r#"{"error_code":"NOT_FOUND","message":"not found"}"#.into(),
                }),
            }
        }
    }

    pub const KEY: &str = "TESTAPPKEY0001";
    pub const SECRET: &str = "SECRETVALUE-abcdef-0001";

    pub fn keys() -> Keys {
        Keys::new(KEY, SECRET).unwrap()
    }

    pub fn client() -> (Client, Arc<Canned>) {
        let c = Arc::new(Canned::default());
        (Client::with(keys(), c.clone()), c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prod() -> String {
        BASE.replace("api.sandbox.", "api.")
    }

    #[test]
    fn the_coin_list_is_a_trading_read_on_both_hosts_with_its_own_query() {
        for mode in [Mode::Paper, Mode::Live] {
            let b = mode.base();
            let p = "/trading/instruments/crypto/profiles/list";
            for q in [
                "?symbols=BTCUSD&category=US_CRYPTO",
                "?symbols=BTCUSD,ETHUSD&category=US_CRYPTO",
                "?symbols=BTCUSD&category=US_CRYPTO&pagination_key=p2",
            ] {
                assert_eq!(
                    gate_for(mode, "GET", &format!("{b}{p}{q}")),
                    Ok(Call::CryptoCoins),
                    "{q}"
                );
            }
            for q in [
                "",
                "?category=US_CRYPTO",
                "?symbols=BTC/USD&category=US_CRYPTO",
            ] {
                assert!(gate_for(mode, "GET", &format!("{b}{p}{q}")).is_err(), "{q}");
            }
            assert!(
                gate_for(
                    mode,
                    "POST",
                    &format!("{b}{p}?symbols=BTCUSD&category=US_CRYPTO")
                )
                .is_err()
            );
        }
        assert!(!Call::CryptoCoins.is_data() && !Call::CryptoCoins.is_order());
        assert_eq!(
            Call::ALL
                .iter()
                .filter(|c| **c == Call::CryptoCoins)
                .count(),
            1
        );
    }

    #[test]
    fn only_this_crate_s_calls_on_the_sandbox_host_pass_the_gate() {
        let ok = [
            ("GET", format!("{BASE}/trading/accounts/list")),
            (
                "GET",
                format!("{BASE}/trading/assets/balances/get?account_id=A1"),
            ),
            (
                "GET",
                format!("{BASE}/trading/assets/positions/list?account_id=A1"),
            ),
            (
                "GET",
                format!("{BASE}/trading/orders/open-orders/list?account_id=A1&page_size=50"),
            ),
            (
                "GET",
                format!(
                    "{BASE}/trading/orders/open-orders/list?account_id=A1&page_size=50&last_client_order_id=me-1"
                ),
            ),
            (
                "GET",
                format!("{BASE}/trading/orders/get?account_id=A1&client_order_id=me-1"),
            ),
            ("POST", format!("{BASE}/trading/orders/place")),
            ("POST", format!("{BASE}/trading/orders/cancel")),
        ];
        for (m, u) in &ok {
            assert!(gate(m, u).is_ok(), "{m} {u}");
        }
        let bad = [
            ("GET", format!("{}/trading/accounts/list", prod())),
            ("POST", format!("{}/trading/orders/place", prod())),
            ("GET", format!("{BASE}.example.com/trading/accounts/list")),
            ("GET", format!("{BASE}:443/trading/accounts/list")),
            ("GET", format!("{BASE}@x.example/trading/accounts/list")),
            (
                "GET",
                format!(
                    "{}/trading/accounts/list",
                    BASE.replacen("https", "http", 1)
                ),
            ),
            (
                "GET",
                format!(
                    "{}/trading/accounts/list",
                    BASE.replace("api.sandbox", "quotes.sandbox")
                ),
            ),
            ("GET", format!("{BASE}/trading/accounts/list/")),
            ("GET", format!("{BASE}/trading/accounts/list?x=1")),
            ("GET", format!("{BASE}/trading/accounts/../orders/place")),
            ("GET", format!("{BASE}/trading/assets/balances/get")),
            (
                "GET",
                format!("{BASE}/trading/assets/balances/get?account_id=A1&account_id=A2"),
            ),
            (
                "GET",
                format!("{BASE}/trading/assets/balances/get?account_id=A/../1"),
            ),
            (
                "GET",
                format!("{BASE}/trading/assets/balances/get?account_id="),
            ),
            ("GET", format!("{BASE}/trading/orders/place")),
            ("POST", format!("{BASE}/trading/accounts/list")),
            ("POST", format!("{BASE}/trading/orders/replace")),
            ("POST", format!("{BASE}/trading/orders/place?account_id=A1")),
            ("DELETE", format!("{BASE}/trading/orders/cancel")),
            ("PUT", format!("{BASE}/trading/orders/place")),
            ("GET", format!("{BASE}/market-data/snapshot")),
        ];
        for (m, u) in &bad {
            assert!(gate(m, u).is_err(), "{m} {u}");
        }
    }

    #[test]
    fn the_crate_names_only_the_sandbox_and_production_api_hosts() {
        assert!(BASE.starts_with("https://api.sandbox."));
        assert_eq!(Some(host()), BASE.strip_prefix("https://"));
        let domain = BASE.strip_prefix("https://api.sandbox.").unwrap();
        assert_eq!(LIVE_BASE, format!("https://api.{domain}"));
        let (name, tld) = domain.split_once('.').unwrap();
        let domains = [format!("{name}.{tld}"), format!("{name}solutions.{tld}")];
        let allowed = [BASE.to_lowercase(), LIVE_BASE.to_lowercase()];
        let stream = [["wss", ":"].concat(), ["mqtt", ":"].concat()];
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
                for s in &stream {
                    assert!(!text.contains(s.as_str()), "{} names a stream", f.display());
                }
                for d in &domains {
                    for (i, _) in text.match_indices(d.as_str()) {
                        let upto = &text[..i + d.len()];
                        assert!(
                            allowed.iter().any(|a| upto.ends_with(a.as_str())),
                            "{} names a Webull host that is neither API host",
                            f.display()
                        );
                    }
                }
            }
        }
        assert!(seen >= 7, "{seen}");
    }

    #[test]
    fn each_mode_s_gate_takes_its_own_host_and_calls_and_never_the_other() {
        let trading = [
            ("GET", "/trading/accounts/list".to_string()),
            ("GET", "/trading/assets/balances/get?account_id=A1".into()),
            ("POST", "/trading/orders/place".into()),
            ("POST", "/trading/orders/cancel".into()),
        ];
        let live_only = [
            ("POST", "/auth/tokens/create".to_string()),
            ("POST", "/auth/tokens/check".into()),
            (
                "GET",
                "/market-data/stocks/snapshots/list?symbols=AAPL,MSFT&category=US_STOCK&extend_hour_required=true&overnight_required=true".into(),
            ),
            ("POST", "/market-data/stocks/bars/list".into()),
            (
                "GET",
                "/market-data/screeners/gainers-losers/list?rank_type=DAY_1&category=US_STOCK&sort_by=VOLUME&direction=DESC".into(),
            ),
            (
                "GET",
                "/market-data/crypto/bars/list?symbols=BTCUSD&category=US_CRYPTO&timespan=D&count=10".into(),
            ),
        ];
        for (mode, host, other) in [
            (Mode::Paper, BASE, LIVE_BASE),
            (Mode::Live, LIVE_BASE, BASE),
        ] {
            for (m, p) in &trading {
                assert!(gate_for(mode, m, &format!("{host}{p}")).is_ok(), "{p}");
                assert!(gate_for(mode, m, &format!("{other}{p}")).is_err(), "{p}");
            }
            for (m, p) in &live_only {
                assert_eq!(
                    gate_for(mode, m, &format!("{host}{p}")).is_ok(),
                    mode == Mode::Live,
                    "{p}"
                );
                assert!(gate_for(mode, m, &format!("{other}{p}")).is_err(), "{p}");
            }
            for bad in [
                format!("{host}.example.com/trading/accounts/list"),
                format!("{host}:443/trading/accounts/list"),
                format!(
                    "{}/trading/accounts/list",
                    host.replacen("https", "http", 1)
                ),
                format!("{host}/market-data/event-contracts/snapshots/list"),
                format!(
                    "{host}/market-data/stocks/snapshots/list?symbols=A&B&category=US_STOCK&extend_hour_required=true&overnight_required=true"
                ),
                format!("{host}/trading/accounts/list?x=a,b"),
            ] {
                assert!(gate_for(mode, "GET", &bad).is_err(), "{bad}");
            }
        }
        assert!(
            gate(
                "GET",
                &format!("{BASE}/trading/assets/balances/get?account_id=A1,A2")
            )
            .is_err()
        );
    }

    #[test]
    fn a_client_asks_only_its_own_host_and_takes_only_its_own_mode_s_keys() {
        for (mode, host) in [(Mode::Paper, BASE), (Mode::Live, LIVE_BASE)] {
            let t = Arc::new(testing::Canned::default());
            let k = match mode {
                Mode::Paper => Keys::new(testing::KEY, testing::SECRET).unwrap(),
                Mode::Live => Keys::live(testing::KEY, testing::SECRET).unwrap(),
            };
            let c = Client::with_mode(mode, k, t.clone());
            assert_eq!(c.mode(), mode);
            assert!(format!("{c:?}").contains(mode.word()));
            let _ = c.send(Call::Accounts, &[], None);
            let _ = c.send(Call::Cancel, &[], Some("{}".into()));
            let sent = t.sent.lock().unwrap();
            assert_eq!(sent.len(), 2);
            assert!(sent.iter().all(|s| s.url.starts_with(&format!("{host}/"))));
        }
        for (mode, k) in [
            (
                Mode::Live,
                Keys::new(testing::KEY, testing::SECRET).unwrap(),
            ),
            (
                Mode::Paper,
                Keys::live(testing::KEY, testing::SECRET).unwrap(),
            ),
        ] {
            let t = Arc::new(testing::Canned::default());
            let c = Client::with_mode(mode, k, t.clone());
            let e = c.send(Call::Accounts, &[], None).err().unwrap();
            assert!(e.words().contains("keys on a"), "{e:?}");
            assert_eq!(t.sent.lock().unwrap().len(), 0);
        }
        assert_eq!(Client::new(testing::keys()).mode(), Mode::Paper);
        assert_eq!(
            Client::for_mode(Mode::Live, Keys::live("a", "b").unwrap()).mode(),
            Mode::Live
        );
    }

    #[test]
    fn the_network_transport_is_bound_to_its_mode_and_a_test_build_reaches_neither() {
        let (c, _) = testing::client();
        for (req_mode, net) in [(Mode::Paper, Mode::Live), (Mode::Live, Mode::Paper)] {
            let r = Req {
                mode: req_mode,
                call: Call::Accounts,
                query: vec![],
                body: None,
            };
            let h = c.headers(&r);
            assert!(
                Net(net)
                    .call(&r, &h)
                    .err()
                    .unwrap()
                    .words()
                    .contains("connection")
            );
            assert_eq!(
                Net(req_mode).call(&r, &h).err(),
                Some(Fail::NotSent("this build does not reach Webull".into()))
            );
        }
    }

    #[test]
    fn the_data_lane_holds_every_market_data_read_together() {
        let p = Pace::new(true);
        let t = Instant::now();
        for i in 0..DATA_PER_MINUTE {
            let call = if i % 2 == 0 {
                Call::StockSnapshots
            } else {
                Call::GainersLosers
            };
            p.take(Mode::Live, call, t).unwrap();
        }
        assert!(p.take(Mode::Live, Call::StockDepths, t).is_err());
        p.take(Mode::Live, Call::Place, t).unwrap();
        p.take(Mode::Live, Call::TokenCheck, t).unwrap();
        assert!(
            p.take(Mode::Live, Call::StockDepths, t + Duration::from_secs(61))
                .is_ok()
        );
        p.cool(t + Duration::from_secs(61));
        let e = p
            .take(Mode::Live, Call::StockTicks, t + Duration::from_secs(62))
            .unwrap_err();
        assert!(e.contains("too many requests"), "{e}");
        assert!(
            p.take(Mode::Live, Call::StockTicks, t + Duration::from_secs(122))
                .is_ok()
        );
        const { assert!(DATA_PER_MINUTE * 2 <= 300) };
    }

    #[test]
    fn many_threads_at_the_edge_of_the_data_lane_never_pass_it() {
        let p = Arc::new(Pace::new(true));
        let t = Instant::now();
        for _ in 0..DATA_PER_MINUTE - 1 {
            p.take(Mode::Live, Call::StockSnapshots, t).unwrap();
        }
        let start = Arc::new(std::sync::Barrier::new(16));
        let passed: usize = (0..16)
            .map(|_| {
                let (p, start) = (p.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    p.take(Mode::Live, Call::StockSnapshots, t).is_ok() as usize
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .sum();
        assert_eq!(passed, 1);
        assert_eq!(p.data_used(t), DATA_PER_MINUTE);
    }

    #[test]
    fn an_earlier_instant_after_a_later_one_neither_panics_nor_frees_room() {
        let p = Pace::new(true);
        let t = Instant::now() + Duration::from_secs(120);
        p.take(Mode::Live, Call::Balance, t).unwrap();
        let before = t - Duration::from_secs(90);
        assert!(p.take(Mode::Live, Call::Balance, before).is_err());
        p.cool(t);
        assert!(p.cooling(before).is_some());
        assert!(p.take(Mode::Live, Call::StockBars, before).is_err());
        assert_eq!(p.data_used(before), 0);
    }

    #[test]
    fn a_bars_read_the_one_second_pace_refuses_costs_the_data_lane_nothing() {
        let p = Pace::new(true);
        let t = Instant::now();
        p.take(Mode::Live, Call::CryptoBars, t).unwrap();
        for _ in 0..50 {
            assert!(p.take(Mode::Live, Call::CryptoBars, t).is_err());
        }
        assert_eq!(p.data_used(t), 1);
    }

    #[test]
    fn coin_detail_reads_other_than_a_sale_s_leave_room_for_a_sale_s() {
        let p = Pace::new(true);
        let t = Instant::now();
        let most = 60;
        for _ in 0..most - COINS_KEPT_FOR_SALES {
            p.take_leaving(
                Mode::Live,
                Call::CryptoCoins,
                Lane::Coin,
                t,
                COINS_KEPT_FOR_SALES,
            )
            .unwrap();
        }
        let e = p
            .take_leaving(
                Mode::Live,
                Call::CryptoCoins,
                Lane::Coin,
                t,
                COINS_KEPT_FOR_SALES,
            )
            .unwrap_err();
        assert!(e.contains("kept for sales"), "{e}");
        for _ in 0..COINS_KEPT_FOR_SALES {
            p.take(Mode::Live, Call::CryptoCoins, t).unwrap();
        }
        assert!(p.take(Mode::Live, Call::CryptoCoins, t).is_err());
        assert!(
            p.take_leaving(
                Mode::Paper,
                Call::CryptoCoins,
                Lane::Coin,
                t,
                COINS_KEPT_FOR_SALES
            )
            .is_ok()
        );
        assert!(
            p.take_leaving(
                Mode::Live,
                Call::CryptoCoins,
                Lane::Main,
                t + Duration::from_secs(61),
                59
            )
            .is_ok()
        );
    }

    #[test]
    fn the_coin_lane_is_paced_apart_and_never_takes_the_main_lane_s_room() {
        let p = Pace::new(true);
        let t = Instant::now();
        for call in [Call::Order, Call::Positions, Call::OpenOrders, Call::Place] {
            p.take_leaving(Mode::Paper, call, Lane::Coin, t, 0).unwrap();
            assert!(p.room(Mode::Paper, call, Lane::Coin, t).is_err());
            assert!(p.take_leaving(Mode::Paper, call, Lane::Coin, t, 0).is_err());
            assert!(p.room(Mode::Paper, call, Lane::Main, t).is_ok());
            p.take(Mode::Paper, call, t).unwrap();
            assert!(p.room(Mode::Paper, call, Lane::Main, t).is_err());
        }
        // Coins' details have one allowance, whichever lane asks.
        for _ in 0..60 {
            p.take_leaving(Mode::Live, Call::CryptoCoins, Lane::Coin, t, 0)
                .unwrap();
        }
        assert!(p.take(Mode::Live, Call::CryptoCoins, t).is_err());
        // The coin lane's minute, two seconds apart.
        let mut at = t;
        for _ in 0..COIN_LANE_A_MINUTE {
            at += Duration::from_millis(2100);
            p.take_leaving(Mode::Live, Call::Order, Lane::Coin, at, 0)
                .unwrap();
        }
        at += Duration::from_millis(2100);
        assert!(p.room(Mode::Live, Call::Order, Lane::Coin, at).is_err());
        assert!(p.room(Mode::Live, Call::Order, Lane::Main, at).is_ok());
        // A room check takes nothing.
        let q = Pace::new(true);
        for _ in 0..5 {
            q.room(Mode::Paper, Call::Place, Lane::Coin, t).unwrap();
        }
        q.take_leaving(Mode::Paper, Call::Place, Lane::Coin, t, 0)
            .unwrap();
    }

    #[test]
    fn the_coin_lane_s_used_minute_is_said_with_when_it_frees() {
        let p = Pace::new(true);
        let t = Instant::now();
        assert_eq!(p.coin_minute_full(Mode::Live, t), None);
        let mut at = t;
        for _ in 0..COIN_LANE_A_MINUTE {
            p.take_leaving(Mode::Live, Call::Order, Lane::Coin, at, 0)
                .unwrap();
            at += Duration::from_millis(2100);
        }
        // The first of the twelve leaves the minute 60 seconds after it was taken.
        let now = t + Duration::from_secs(30);
        assert_eq!(p.coin_minute_full(Mode::Live, now), Some(30));
        assert_eq!(p.coin_minute_full(Mode::Paper, now), None);
        // The main lane's calls never count.
        p.take(Mode::Paper, Call::Order, t).unwrap();
        assert_eq!(p.coin_minute_full(Mode::Paper, now), None);
        assert_eq!(
            p.coin_minute_full(Mode::Live, t + Duration::from_secs(60)),
            None
        );
    }

    #[test]
    fn the_token_header_goes_on_data_and_trading_but_never_on_the_token_calls() {
        let c = Client::with_mode(
            Mode::Live,
            Keys::live(testing::KEY, testing::SECRET)
                .unwrap()
                .with_token("TOKENVALUE-0001")
                .unwrap(),
            Arc::new(testing::Canned::default()),
        );
        for (call, has) in [
            (Call::TokenCreate, false),
            (Call::TokenCheck, false),
            (Call::StockSnapshots, true),
            (Call::Place, true),
        ] {
            let r = Req {
                mode: Mode::Live,
                call,
                query: vec![],
                body: None,
            };
            assert_eq!(
                c.headers(&r).get("x-access-token").is_some(),
                has,
                "{call:?}"
            );
            assert!(c.headers(&r).get("x-app-secret").is_none());
        }
    }

    #[test]
    fn the_keys_never_show() {
        let k = testing::keys().with_token("TOKENVALUE-0001").unwrap();
        let (c, _) = testing::client();
        let r = Req {
            mode: Mode::Paper,
            call: Call::Accounts,
            query: vec![],
            body: None,
        };
        let h = c.headers(&r);
        for text in [
            format!("{k:?}"),
            format!("{c:?}"),
            format!("{r:?}"),
            format!("{h:?}"),
        ] {
            assert!(!text.contains(testing::KEY), "{text}");
            assert!(!text.contains("SECRETVALUE"), "{text}");
            assert!(!text.contains("TOKENVALUE"), "{text}");
        }
        assert_eq!(
            k.scrub("bad TESTAPPKEY0001 / SECRETVALUE-abcdef-0001 / TOKENVALUE-0001"),
            "bad [key] / [secret] / [token]"
        );
        assert!(Keys::new("", "x").is_err());
        assert!(Keys::new("a", "").is_err());
        assert!(Keys::new("a b", "c").is_err());
        assert!(Keys::new("a", "c\n").is_err());
        assert!(testing::keys().with_token("").is_err());
        assert!(testing::keys().with_token("a\r\nb").is_err());
    }

    #[test]
    fn each_request_carries_the_signed_headers_and_a_token_only_when_given() {
        let (c, _) = testing::client();
        let get = Req {
            mode: Mode::Paper,
            call: Call::Balance,
            query: vec![("account_id", "A1".into())],
            body: None,
        };
        let h = c.headers(&get);
        assert_eq!(
            h.names(),
            [
                "x-app-key",
                "x-timestamp",
                "x-signature",
                "x-signature-algorithm",
                "x-signature-version",
                "x-signature-nonce",
                "x-version",
                "Accept"
            ]
        );
        assert_eq!(h.get("x-app-key"), Some(testing::KEY));
        assert_eq!(h.get("x-signature-algorithm"), Some("HMAC-SHA256"));
        assert_eq!(h.get("x-signature-version"), Some("1.0"));
        assert_eq!(h.get("x-version"), Some("v3"));
        let ts = h.get("x-timestamp").unwrap();
        assert!(
            ts.len() == 20 && ts.ends_with('Z') && ts.as_bytes()[10] == b'T',
            "{ts}"
        );
        assert!(testing::signed_right(&get, &h));

        let c = Client::with(
            testing::keys().with_token("TOKENVALUE-0001").unwrap(),
            Arc::new(testing::Canned::default()),
        );
        let post = Req {
            mode: Mode::Paper,
            call: Call::Cancel,
            query: vec![],
            body: Some(r#"{"account_id":"A1","client_order_id":"me-1"}"#.into()),
        };
        let h = c.headers(&post);
        assert_eq!(h.get("x-access-token"), Some("TOKENVALUE-0001"));
        assert_eq!(h.get("Content-Type"), Some("application/json"));
        assert!(testing::signed_right(&post, &h));
        let h2 = c.headers(&post);
        assert_ne!(h.get("x-signature-nonce"), h2.get("x-signature-nonce"));
    }

    #[test]
    fn a_failure_s_words_lose_the_key_values() {
        let (c, t) = testing::client();
        t.fail(
            Call::Accounts,
            Fail::Lost("echo TESTAPPKEY0001 SECRETVALUE-abcdef-0001".into()),
        );
        let e = c.send(Call::Accounts, &[], None).err().unwrap();
        assert_eq!(e, Fail::Lost("echo [key] [secret]".into()));
    }

    #[test]
    fn the_door_refuses_before_sending() {
        let (c, t) = testing::client();
        for (call, q, body) in [
            (Call::Accounts, vec![("account_id", "A1")], None),
            (Call::Balance, vec![], None),
            (Call::Balance, vec![("account_id", "A/1")], None),
            (
                Call::Balance,
                vec![("account_id", "A1")],
                Some("{}".to_string()),
            ),
            (Call::Place, vec![], None),
            (
                Call::Order,
                vec![("client_order_id", "x"), ("account_id", "A1")],
                None,
            ),
        ] {
            assert!(
                matches!(c.send(call, &q, body), Err(Fail::NotSent(_))),
                "{call:?} {q:?}"
            );
        }
        assert_eq!(t.sent.lock().unwrap().len(), 0);
    }

    #[test]
    fn the_minute_used_counts_every_caller_s_calls_of_one_mode_and_lane() {
        let p = Pace::new(true);
        let t = Instant::now();
        for i in 0..3 {
            p.take(Mode::Live, Call::Balance, t + Duration::from_secs(2 * i))
                .unwrap();
        }
        p.take(Mode::Paper, Call::Balance, t).unwrap();
        p.take_leaving(Mode::Live, Call::Balance, Lane::Coin, t, 0)
            .unwrap();
        p.take(Mode::Live, Call::Positions, t).unwrap();
        let at = t + Duration::from_secs(10);
        assert_eq!(p.minute_used(Mode::Live, Call::Balance, Lane::Main, at), 3);
        assert_eq!(p.minute_used(Mode::Live, Call::Balance, Lane::Coin, at), 1);
        assert_eq!(p.minute_used(Mode::Paper, Call::Balance, Lane::Main, at), 1);
        let later = t + Duration::from_secs(61);
        assert_eq!(
            p.minute_used(Mode::Live, Call::Balance, Lane::Main, later),
            2
        );
        let off = Pace::new(false);
        assert_eq!(off.minute_used(Mode::Live, Call::Balance, Lane::Main, t), 0);
    }

    #[test]
    fn the_pace_refuses_past_each_window() {
        let p = Pace::new(true);
        let t = Instant::now();
        p.take(Mode::Paper, Call::Balance, t).unwrap();
        assert!(
            p.take(Mode::Paper, Call::Balance, t + Duration::from_secs(1))
                .is_err()
        );
        p.take(Mode::Paper, Call::Positions, t).unwrap();
        for i in 1..15 {
            p.take(Mode::Paper, Call::Balance, t + Duration::from_secs(2 * i))
                .unwrap();
        }
        assert!(
            p.take(Mode::Paper, Call::Balance, t + Duration::from_secs(40))
                .is_err()
        );
        assert!(
            p.take(Mode::Paper, Call::Balance, t + Duration::from_secs(61))
                .is_ok()
        );

        let p = Pace::new(true);
        for i in 0..5 {
            p.take(Mode::Paper, Call::Accounts, t + Duration::from_secs(2 * i))
                .unwrap();
        }
        assert!(
            p.take(Mode::Paper, Call::Accounts, t + Duration::from_secs(12))
                .is_err()
        );
        assert!(
            p.take(Mode::Paper, Call::Accounts, t + Duration::from_secs(31))
                .is_ok()
        );

        let p = Pace::new(true);
        for i in 0..18 {
            p.take(Mode::Paper, Call::Place, t + Duration::from_secs(3 * i))
                .unwrap();
        }
        assert!(
            p.take(Mode::Paper, Call::Place, t + Duration::from_secs(55))
                .is_err()
        );
        p.take(Mode::Paper, Call::Cancel, t + Duration::from_secs(55))
            .unwrap();
        assert!(Pace::new(false).take(Mode::Paper, Call::Place, t).is_ok());
    }

    #[test]
    fn live_reads_go_once_a_second_and_orders_sixty_a_minute() {
        let p = Pace::new(true);
        let t = Instant::now();
        let ms = Duration::from_millis;
        for call in [Call::Order, Call::OpenOrders, Call::Positions] {
            for i in 0..90 {
                p.take(Mode::Live, call, t + ms(1000 * i)).unwrap();
            }
            let e = p.take(Mode::Live, call, t + ms(89_500)).unwrap_err();
            assert!(e.starts_with("1 of this request to Webull within 1 second already"));
        }
        for call in [Call::Place, Call::Cancel] {
            for _ in 0..60 {
                p.take(Mode::Live, call, t).unwrap();
            }
            assert!(p.take(Mode::Live, call, t + ms(59_000)).is_err());
            p.take(Mode::Live, call, t + ms(60_000)).unwrap();
        }
    }

    /// The most of these times inside any two seconds.
    fn most_in_two_seconds(times: &[Instant]) -> usize {
        let inside = |t: &Instant| {
            let in_it = |u: &&Instant| **u >= *t && age(**u, *t) < Duration::from_secs(2);
            times.iter().filter(in_it).count()
        };
        times.iter().map(inside).max().unwrap_or(0)
    }

    #[test]
    fn both_lanes_together_stay_inside_webull_s_two_live_reads_in_two_seconds() {
        let p = Pace::new(true);
        let t = Instant::now();
        let mut went = vec![];
        let mut main = vec![];
        for i in 0..600 {
            let at = t + Duration::from_millis(100 * i);
            if i % 7 == 0
                && p.take_leaving(Mode::Live, Call::Order, Lane::Coin, at, 0)
                    .is_ok()
            {
                went.push(at);
            }
            if p.take(Mode::Live, Call::Order, at).is_ok() {
                went.push(at);
                main.push(at);
            }
        }
        assert!(most_in_two_seconds(&went) <= 2);
        assert!(went.len() > main.len(), "the coin lane has its turns too");
        // The main lane is never slower than one in two seconds, whatever the coin lane does.
        for w in main.windows(2) {
            assert!(age(w[1], w[0]) <= Duration::from_secs(2));
        }
    }

    #[test]
    fn a_look_leaves_part_of_the_minute_and_is_not_held_by_the_short_window() {
        let p = Pace::new(true);
        let t = Instant::now();
        let look = |at| p.take_leaving(Mode::Paper, Call::Order, Lane::Main, at, KEPT_FROM_LOOKS);
        for i in 0..12 {
            look(t + Duration::from_secs(2 * i)).unwrap();
        }
        let at = t + Duration::from_secs(24);
        let e = look(at).unwrap_err();
        assert!(e.contains("the rest kept for sales"), "{e}");
        assert!(is_paced(&e) && paced_wait(&e).is_none(), "{e}");
        for i in 0..KEPT_FROM_LOOKS as u64 {
            p.take(Mode::Paper, Call::Order, at + Duration::from_secs(2 * i))
                .unwrap();
        }
    }

    #[test]
    fn a_turn_waits_for_room_ahead_of_those_who_do_not_wait() {
        let p = Arc::new(Pace::new(true));
        let ask = |p: &Pace| p.take(Mode::Live, Call::Positions, Instant::now());
        ask(&p).unwrap();
        let q = p.clone();
        let started = Instant::now();
        let sale = std::thread::spawn(move || {
            q.wait(
                Mode::Live,
                Call::Positions,
                Lane::Main,
                Asks::Turn,
                TURN_WITHIN,
                None,
            )
        });
        // Asked all the while, a look never takes the room the sale waits for.
        let mut refused = vec![];
        while !sale.is_finished() {
            match ask(&p) {
                Ok(()) => panic!("a look went before the sale"),
                Err(e) => refused.push(e),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        sale.join().unwrap().unwrap();
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(900) && waited < Duration::from_secs(3));
        assert!(refused.iter().any(|e| e.contains(TURN_TAKEN)));
        assert!(
            refused
                .iter()
                .all(|e| is_paced(e) && paced_wait(e).is_some())
        );
        // Nothing waits any more: the look has its own turn again.
        assert!(p.lock().waiting.is_empty());
        std::thread::sleep(Duration::from_millis(1050));
        ask(&p).unwrap();
    }

    #[test]
    fn a_press_reads_twice_in_a_row_live_and_stays_inside_webulls_limit() {
        let p = Pace::new(true);
        let ask = |asks| {
            p.wait(
                Mode::Live,
                Call::Positions,
                Lane::Main,
                asks,
                TURN_WITHIN,
                None,
            )
        };
        let t = Instant::now();
        ask(Asks::Plain(0)).unwrap();
        ask(Asks::Press).unwrap();
        assert!(
            t.elapsed() < Duration::from_millis(200),
            "{:?}",
            t.elapsed()
        );
        // Webull takes two in two seconds: neither a look nor a press is a third.
        let e = p
            .take(Mode::Live, Call::Positions, Instant::now())
            .unwrap_err();
        assert!(is_paced(&e), "{e}");
        ask(Asks::Press).unwrap();
        assert!(
            t.elapsed() >= Duration::from_millis(1950),
            "{:?}",
            t.elapsed()
        );
    }

    #[test]
    fn a_stops_sale_goes_ahead_of_a_press() {
        let p = Arc::new(Pace::new(true));
        let ask = |p: &Pace, asks| {
            let (call, lane) = (Call::Positions, Lane::Main);
            p.wait(Mode::Live, call, lane, asks, TURN_WITHIN, None)
        };
        ask(&p, Asks::Press).unwrap();
        ask(&p, Asks::Press).unwrap();
        let went = Arc::new(Mutex::new(vec![]));
        let run = |who: &'static str, asks| {
            let (p, went) = (p.clone(), went.clone());
            std::thread::spawn(move || {
                ask(&p, asks).unwrap();
                went.lock().unwrap().push(who);
            })
        };
        let press = run("press", Asks::Press);
        std::thread::sleep(Duration::from_millis(100));
        let sale = run("sale", Asks::Turn);
        sale.join().unwrap();
        press.join().unwrap();
        assert_eq!(*went.lock().unwrap(), ["sale", "press"]);
        assert!(p.lock().waiting.is_empty());
    }

    #[test]
    fn a_press_waits_no_longer_once_told_to_stop() {
        let p = Pace::new(true);
        let ask = |still: Option<&Still>| {
            let (call, lane) = (Call::Positions, Lane::Main);
            p.wait(Mode::Live, call, lane, Asks::Press, TURN_WITHIN, still)
        };
        ask(None).unwrap();
        ask(None).unwrap();
        let t = Instant::now();
        let still: Still = Arc::new(move || match t.elapsed() {
            e if e > Duration::from_millis(100) => Err("it came".into()),
            _ => Ok(()),
        });
        assert_eq!(ask(Some(&still)).unwrap_err(), "it came");
        assert!(
            t.elapsed() < Duration::from_millis(600),
            "{:?}",
            t.elapsed()
        );
        // Nobody is held back by a press that left.
        assert!(p.lock().waiting.is_empty());
    }

    #[test]
    fn a_turn_too_far_off_is_refused_at_once() {
        let p = Pace::new(true);
        let t = Instant::now();
        for i in 0..18 {
            let at = t - Duration::from_secs(2 * i + 2);
            p.lock()
                .seen
                .entry((Mode::Paper, Call::Place, Lane::Main))
                .or_default()
                .push_front(at);
        }
        let e = p
            .wait(
                Mode::Paper,
                Call::Place,
                Lane::Main,
                Asks::Turn,
                TURN_WITHIN,
                None,
            )
            .unwrap_err();
        assert!(e.contains("within 60 seconds already"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(1));
        assert!(p.lock().waiting.is_empty());
    }

    #[test]
    fn a_client_that_waits_its_turn_asks_whether_it_still_may_just_before_it_sends() {
        let t = Arc::new(testing::Canned::default());
        let pace = TestPace::default();
        let client = || Client::with_mode_paced(Mode::Paper, testing::keys(), t.clone(), &pace);
        let q = [("account_id", "A1")];
        let _ = client().send(Call::Positions, &q, None);
        assert_eq!(t.sent.lock().unwrap().len(), 1);
        // Taken back while it waits: nothing is sent.
        let started = Instant::now();
        let off = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let o = off.clone();
        let still: Still = Arc::new(move || match o.load(std::sync::atomic::Ordering::SeqCst) {
            true => Err("switched off".into()),
            false => Ok(()),
        });
        let o = off.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            o.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        let e = client()
            .in_turn(still)
            .send(Call::Positions, &q, None)
            .err()
            .unwrap();
        assert_eq!(e, Fail::NotSent("switched off".into()));
        assert!(started.elapsed() >= Duration::from_millis(1500));
        assert_eq!(t.sent.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_patient_client_waits_behind_the_rest_and_leaves_its_part_of_the_minute() {
        let t = Arc::new(testing::Canned::default());
        let pace = TestPace::default();
        let client = || Client::with_mode_paced(Mode::Paper, testing::keys(), t.clone(), &pace);
        let look = || client().patient(KEPT_FROM_LOOKS, Arc::new(|| Ok(())));
        let q = [("account_id", "A1")];
        let started = Instant::now();
        for _ in 0..2 {
            let _ = look().send(Call::Positions, &q, None);
        }
        assert_eq!(t.sent.lock().unwrap().len(), 2);
        assert!(started.elapsed() >= Duration::from_secs(2));
        // Twelve of the eighteen used: a look is refused at once, a sale has its turn.
        pace.main_used(Mode::Paper, Call::Positions, 10, Duration::from_secs(20));
        let e = look().send(Call::Positions, &q, None).err().unwrap();
        assert!(e.words().contains("the rest kept for sales"), "{e:?}");
        assert!(paced_wait(e.words()).is_none(), "{e:?}");
        let sale = client().in_turn(Arc::new(|| Ok(())));
        let _ = sale.send(Call::Positions, &q, None);
        assert_eq!(t.sent.lock().unwrap().len(), 3);
    }

    #[test]
    fn the_wait_a_refusal_asks_for_is_read_from_its_own_words() {
        for mode in [Mode::Paper, Mode::Live] {
            for call in [Call::Order, Call::Accounts, Call::Balance] {
                let p = Pace::new(true);
                let t = Instant::now();
                p.take(mode, call, t).unwrap();
                let e = p.take(mode, call, t).unwrap_err();
                let wait = paced_wait(&format!("not asked: {e}")).unwrap();
                assert!(is_paced(&e), "{e}");
                p.take(mode, call, t + wait).unwrap();
            }
        }
        for other in [
            "no answer from Webull: timed out",
            "Webull is busy, try again",
        ] {
            assert!(!is_paced(other) && paced_wait(other).is_none());
        }
        let minute = "18 of this request to Webull within 60 seconds already; nothing more";
        assert!(is_paced(minute) && paced_wait(minute).is_none());
    }

    #[test]
    fn only_the_service_s_release_build_reaches_webull() {
        assert!(may_reach(false, Some("station")));
        assert!(!may_reach(true, Some("station")));
        assert!(!may_reach(false, Some("webull-1234")));
        assert!(!may_reach(false, None));
        let (c, _) = testing::client();
        let r = Req {
            mode: Mode::Paper,
            call: Call::Accounts,
            query: vec![],
            body: None,
        };
        let h = c.headers(&r);
        assert_eq!(
            Net(Mode::Paper).call(&r, &h).err(),
            Some(Fail::NotSent("this build does not reach Webull".into()))
        );
    }

    #[test]
    fn overlapping_values_leave_no_fragment() {
        let cases = [
            ("ABCDEF", "CD", Some("XYZ")),
            ("CD", "ABCDEF", Some("XYZ")),
            ("ABCDEF", "UVWXYZ", Some("DEFGHI")),
            ("ABCDEF", "QRSTUV", Some("CDE")),
        ];
        for (key, secret, token) in cases {
            let mut k = Keys::new(key, secret).unwrap();
            if let Some(t) = token {
                k = k.with_token(t).unwrap();
            }
            let text = format!("a {key} b {secret} c {} d ABCDEFGHI", token.unwrap());
            let out = k.scrub(&text);
            for v in [Some(key), Some(secret), token].into_iter().flatten() {
                for n in 2..=v.len() {
                    for w in 0..=v.len() - n {
                        let frag = &v[w..w + n];
                        assert!(!out.contains(frag), "{frag} in {out} ({key}/{secret})");
                    }
                }
            }
        }
    }
}
