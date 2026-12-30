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
use engine::OrderPort;
use kalshi::door::{Door, Sent, expects, new_coid};
use kalshi::limits::{self, Ticket};
use kalshi::{Site, dollars};
use serde::Deserialize;
use serde_json::{Value, json};
use store::{KalshiEventCap, KalshiLimits, Store};

use super::{Answer, ApiError, App, BY};

const JOB_FOR: Duration = Duration::from_secs(120);
const GRACE: Duration = Duration::from_secs(10);
const TURN_FOR: Duration = Duration::from_secs(20);
const VIEW_EVERY: Duration = Duration::from_secs(5);
const PREVIEW_FOR: Duration = Duration::from_secs(600);
const STOPS_EVERY: Duration = Duration::from_secs(10);
const FILLS_EVERY: Duration = Duration::from_secs(30);
const FILLS_LATEST: Duration = Duration::from_secs(120);
const PRICE_FOR_SECS: i64 = 600;
const PRICE_TURN_FOR: Duration = Duration::from_secs(1);
const PRICE_READ_FOR: Duration = Duration::from_secs(5);

const FIRST: [&str; 6] = [
    LOOK,
    "Send",
    "Close",
    "Sell everything",
    "Cancel",
    "Cancel all",
];
const LOOK: &str = "a look at the stops";
const TRY: &str = "another try of a hit stop";
const GIVE_WAY: [&str; 5] = [
    "a read of the page",
    "Preview",
    LIVE_FILLS,
    "the money history",
    "a read of perps",
];
const LIVE_FILLS: &str = "a read of Live's fills";

type Busy = Arc<Mutex<Option<(String, Instant)>>>;

pub struct Turn {
    _guard: tokio::sync::OwnedMutexGuard<()>,
    busy: Busy,
}

impl Drop for Turn {
    fn drop(&mut self) {
        *self.busy.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

#[derive(Default)]
pub struct KState {
    one: Arc<tokio::sync::Mutex<()>>,
    busy: Busy,
    waiting: Arc<Mutex<Vec<String>>>,
    times: Mutex<Option<(Duration, Duration)>>,
    last_view: Mutex<Option<(Instant, Value)>>,
    perps_prices: Mutex<Option<(Instant, Value)>>,
    previews: Mutex<HashMap<String, (Instant, String)>>,
    pub(crate) feed: kalshi::feed::Feed,
    watch: Mutex<kalshi::stops::Watch>,
    pace: Arc<kalshi::pace::Pace>,
    readings: Arc<Mutex<kalshi::stops::Readings>>,
    forget_readings: Arc<std::sync::atomic::AtomicBool>,
    /// When a site's hit stops go again, and whether one has something to send then.
    again: Mutex<HashMap<Site, (Instant, bool)>>,
    stops_unread: std::sync::atomic::AtomicBool,
    free_for_tests: Mutex<Option<Option<u64>>>,
    event_titles: Mutex<HashMap<(Site, String), String>>,
}

fn instrument_words<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    site: Site,
    m: &kalshi::market::Market,
) -> String {
    let outcome = m.outcome();
    let event = app
        .kalshi
        .event_titles
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&(site, m.event_ticker.clone()))
        .cloned();
    match event {
        Some(e) if e != outcome => format!("{e} · {outcome}"),
        _ => outcome,
    }
}

fn site_of(s: &str) -> Result<Site, ApiError> {
    Site::parse(s).ok_or_else(|| ApiError::bad("site: demo or live"))
}

fn ny_day() -> (String, chrono::DateTime<chrono::Utc>) {
    let (d, _) = engine::calendar::ny(chrono::Utc::now());
    (d.to_string(), engine::calendar::ny_time(d, 0, 0))
}

#[doc(hidden)]
pub fn set_times_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    times: Option<(Duration, Duration)>,
) {
    *app.kalshi.times.lock().unwrap_or_else(|p| p.into_inner()) = times;
}

#[doc(hidden)]
pub fn feed_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> kalshi::feed::Feed {
    app.kalshi.feed.clone()
}

#[doc(hidden)]
pub fn poison_locks_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) {
    let k = &app.kalshi;
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _a = k.event_titles.lock();
        let _b = k.times.lock();
        let _c = k.waiting.lock();
        let _d = k.previews.lock();
        let _e = k.watch.lock();
        panic!("a test's panic while holding the page's locks");
    }));
}

fn times<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> (Duration, Duration) {
    app.kalshi
        .times
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .unwrap_or((JOB_FOR, TURN_FOR))
}

struct Waiting(Arc<Mutex<Vec<String>>>, String);

impl Drop for Waiting {
    fn drop(&mut self) {
        let mut w = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(i) = w.iter().position(|x| *x == self.1) {
            w.remove(i);
        }
    }
}

async fn turn<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    what: &str,
) -> Result<Turn, ApiError> {
    let (job, short) = times(app);
    let wait = if matches!(what, "Cancel all" | "Sell everything") {
        job + GRACE.min(job) + short
    } else {
        short
    };
    turn_within(app, what, wait).await
}

async fn turn_within<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    what: &str,
    wait: Duration,
) -> Result<Turn, ApiError> {
    app.kalshi
        .waiting
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(what.to_string());
    let _waiting = Waiting(app.kalshi.waiting.clone(), what.to_string());
    match tokio::time::timeout(wait, app.kalshi.one.clone().lock_owned()).await {
        Ok(guard) => {
            *app.kalshi.busy.lock().unwrap_or_else(|p| p.into_inner()) =
                Some((what.to_string(), Instant::now()));
            Ok(Turn {
                _guard: guard,
                busy: app.kalshi.busy.clone(),
            })
        }
        Err(_) => {
            let now = app
                .kalshi
                .busy
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                match now {
                    Some((job, since)) => format!(
                        "Kalshi is still busy with {job} (started {} seconds ago); nothing else is sent until it ends. Try again in a moment.",
                        since.elapsed().as_secs()
                    ),
                    None => "Kalshi is busy; try again in a moment.".to_string(),
                },
            ))
        }
    }
}

async fn job_one<P, M, T>(
    app: &App<P, M>,
    what: &str,
    f: impl FnOnce(&Path, &Store) -> T + Send + 'static,
) -> Result<T, ApiError>
where
    P: OrderPort + 'static,
    M: Messenger + Clone + 'static,
    T: Send + 'static,
{
    let t = turn(app, what).await?;
    job_in(app, what, t, f).await
}

async fn job_in<P, M, T>(
    app: &App<P, M>,
    what: &str,
    turn: Turn,
    f: impl FnOnce(&Path, &Store) -> T + Send + 'static,
) -> Result<T, ApiError>
where
    P: OrderPort + 'static,
    M: Messenger + Clone + 'static,
    T: Send + 'static,
{
    job_within(app, what, turn, times(app).0, f).await
}

async fn job_within<P, M, T>(
    app: &App<P, M>,
    what: &str,
    turn: Turn,
    time: Duration,
    f: impl FnOnce(&Path, &Store) -> T + Send + 'static,
) -> Result<T, ApiError>
where
    P: OrderPort + 'static,
    M: Messenger + Clone + 'static,
    T: Send + 'static,
{
    let late = format!(
        "Kalshi did not finish {what} in time. It is still running: nothing else is sent until it ends, and anything it sent is read back."
    );
    let first = FIRST.contains(&what);
    let gives = GIVE_WAY.contains(&what);
    let a = app.clone();
    let task = tokio::task::spawn_blocking(move || {
        let _turn = turn;
        let _first = first.then(|| a.kalshi.pace.first());
        let root: PathBuf = a.root.clone();
        let out = kalshi::pace::unpaced(|| {
            let run = || kalshi::until(Instant::now() + time, || f(&root, a.store()));
            if gives {
                kalshi::pace::giving_way(&a.kalshi.pace, run)
            } else {
                (run(), false)
            }
        });
        kalshi::mark_refusals(&root, a.store());
        out
    });
    match tokio::time::timeout(time + GRACE.min(time), task).await {
        Ok(Ok((v, gave))) if !gave || what == LIVE_FILLS => Ok(v),
        Ok(Ok(_)) => Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Kalshi's reads gave way to a look at the stops; ask again in a moment.",
        )),
        Ok(Err(_)) => Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the Kalshi job stopped",
        )),
        Err(_) => Err(ApiError::new(StatusCode::GATEWAY_TIMEOUT, late)),
    }
}

async fn job<P, M, T>(
    app: &App<P, M>,
    f: impl FnOnce(&Path, &Store) -> T + Send + 'static,
) -> Result<T, ApiError>
where
    P: OrderPort + 'static,
    M: Messenger + Clone + 'static,
    T: Send + 'static,
{
    let a = app.clone();
    let task = tokio::task::spawn_blocking(move || {
        let root: PathBuf = a.root.clone();
        let out = kalshi::pace::paced(&a.kalshi.pace, || {
            kalshi::until(Instant::now() + JOB_FOR, || f(&root, a.store()))
        });
        kalshi::mark_refusals(&root, a.store());
        out
    });
    match tokio::time::timeout(JOB_FOR + GRACE, task).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(_)) => Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the Kalshi job stopped",
        )),
        Err(_) => Err(ApiError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "Kalshi did not finish in time; anything sent is read back",
        )),
    }
}

/// The site in use's cash, positions (with the best bid now) and this program's own orders, for
/// the Accounts page. Reads only, never through the door.
pub(crate) struct KalshiSeen {
    pub site: Site,
    pub balance: kalshi::Balance,
    /// Ticker, side, count held, what it cost, the best bid now in cents.
    pub positions: Vec<(String, &'static str, f64, f64, Option<f64>)>,
    pub orders: Vec<store::KalshiOrderRow>,
}

pub(crate) async fn accounts_seen<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Result<KalshiSeen, String> {
    job(app, |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::Client::open(root, site)?;
        let balance = c.balance()?;
        let held = c.open_positions()?;
        let tickers: Vec<String> = held.iter().map(|p| p.ticker.clone()).collect();
        let markets = c.markets(&tickers).unwrap_or_default();
        let positions = held
            .iter()
            .map(|p| {
                let yes = p.yes > 0.0;
                let bid = markets
                    .iter()
                    .find(|m| m.ticker == p.ticker)
                    .and_then(|m| m.bid(yes));
                (
                    p.ticker.clone(),
                    if yes { "YES" } else { "NO" },
                    p.held(yes),
                    p.exposure_cents,
                    bid,
                )
            })
            .collect();
        let orders = kalshi::account(root, st, site)
            .ok()
            .and_then(|a| st.kalshi_orders_that_count(site.dir(), &a, 500).ok())
            .unwrap_or_default();
        Ok(KalshiSeen {
            site,
            balance,
            positions,
            orders,
        })
    })
    .await
    .map_err(|e| e.1)?
}

fn tell<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    lines: Vec<String>,
) {
    if lines.is_empty() {
        return;
    }
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        for l in lines {
            a.host.notify(&l);
        }
    });
}

fn ready(root: &Path, st: &Store) -> Result<Site, String> {
    kalshi::site_ready(root, st)
}

fn stale(shown: Site, now: Site) -> String {
    format!(
        "This page shows {}; the site in use is now {}. Reload.",
        shown.word(),
        now.word()
    )
}

fn shown<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    said: &str,
) -> Result<Site, ApiError> {
    let shown = site_of(said)?;
    let now = kalshi::site_in_use(app.store());
    if shown != now {
        return Err(ApiError::new(StatusCode::CONFLICT, stale(shown, now)));
    }
    Ok(shown)
}

fn ready_as(root: &Path, st: &Store, shown: Site) -> Result<Site, String> {
    let now = kalshi::site_in_use(st);
    if shown != now {
        return Err(stale(shown, now));
    }
    ready(root, st)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyBody {
    site: String,
    key_id: String,
    private_key: String,
}

pub async fn save<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<KeyBody>,
) -> Answer {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    let site = site_of(&b.site)?;
    app.locked(login_of(site))?;
    if site == Site::Live && live_on_anywhere(app.store())? {
        if let Err(e) = live_off(&app) {
            app.log("/api/setup/kalshi", peer, "refused: not saved");
            return Err(ApiError::bad(format!("{e}; the key was not saved")));
        }
        live_off_said(&app, peer);
    }
    let r = kalshi::save_key(&app.root, site, &b.key_id, &b.private_key);
    drop(b);
    kalshi::forget_test(app.store());
    if let Err(e) = r {
        app.log("/api/setup/kalshi", peer, "refused: not saved");
        return Err(ApiError::bad(e));
    }
    app.change(
        "kalshi_key",
        "",
        &format!("Kalshi key set ({})", site.word()),
    )?;
    app.log(
        "/api/setup/kalshi",
        peer,
        &format!("Kalshi key set ({})", site.word()),
    );
    Ok(Json(
        json!({"saved": true, "kalshi": kalshi::status(&app.root, app.store())}),
    ))
}

pub(crate) fn login_of(site: Site) -> &'static str {
    match site {
        Site::Demo => "kalshi_demo",
        Site::Live => "kalshi_live",
    }
}

pub(crate) fn held_on(st: &Store, site: Site) -> kalshi::Result<Option<String>> {
    let count = |sql: &str| -> kalshi::Result<i64> {
        st.query_json(sql, &[&site.dir()])
            .map_err(|_| "the store could not be read".to_string())
            .map(|r| r.first().and_then(|x| x["n"].as_i64()).unwrap_or(0))
    };
    let orders = count(
        "SELECT COUNT(*) AS n FROM kalshi_orders WHERE site = ?1 AND status IN ('sending', 'resting', 'unknown')",
    )?;
    let stops = count(
        "SELECT COUNT(*) AS n FROM kalshi_stops WHERE site = ?1 AND status IN ('armed', 'firing')",
    )?;
    let word = site.word();
    Ok(if stops > 0 {
        Some(format!(
            "{stops} watched stop{} on Kalshi {word}: cancel {} on the Kalshi page first",
            if stops == 1 { " is" } else { "s are" },
            if stops == 1 { "it" } else { "them" },
        ))
    } else if orders > 0 {
        Some(format!(
            "{orders} order{} on Kalshi {word} resting or not yet answered: cancel {} or wait for Kalshi's answer on the Kalshi page first",
            if orders == 1 { " is" } else { "s are" },
            if orders == 1 { "it" } else { "them" },
        ))
    } else {
        None
    })
}

fn live_on_anywhere(st: &Store) -> Result<bool, ApiError> {
    let n = st.query_json(
        "SELECT COUNT(*) AS n FROM kalshi_live_trading WHERE on_ = 1",
        &[],
    )?;
    Ok(n.first().and_then(|r| r["n"].as_i64()).unwrap_or(0) > 0)
}

fn live_off_in(st: &Store, fault: bool) -> Result<(), String> {
    if fault {
        return Err("Live trading could not be turned off (a test's)".into());
    }
    st.kalshi_live_off_all(BY)
        .map_err(|_| "Live trading could not be turned off: the store did not take it".into())
}

fn live_off<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Result<(), String> {
    live_off_in(app.store(), app.fault("kalshi live off").is_err())
}

fn live_off_said<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    peer: SocketAddr,
) -> Vec<String> {
    forget_view(app);
    app.log("/api/kalshi/live", peer, "Kalshi Live trading off");
    let armed = kalshi::stops::live_armed_off(app.store());
    tell(
        app,
        vec![if armed.is_empty() {
            "Kalshi Live trading turned off on the screen.".into()
        } else {
            format!(
                "Kalshi Live trading turned off on the screen. These Live stops are still armed and sell if hit: {}. Disarm all on the Kalshi page takes them away.",
                armed.join("; ")
            )
        }],
    );
    armed
}

pub(crate) async fn forget_site<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    site: Site,
    peer: SocketAddr,
    row: crate::logins::Row,
) -> Result<(), ApiError> {
    let off_fault = app.fault("kalshi live off").is_err();
    let r = job_one(
        app,
        "Disconnect",
        move |root, st| -> (bool, kalshi::Result<()>) {
            if let Err(why) = held_on(st, site).and_then(|h| h.map_or(Ok(()), Err)) {
                return (false, Err(why));
            }
            if site == Site::Live
                && let Err(e) = live_off_in(st, off_fault)
            {
                return (false, Err(format!("{e}; nothing was removed")));
            }
            let off = site == Site::Live;
            if let Err(e) = row.write(st) {
                return (off, Err(e));
            }
            let r = kalshi::forget_key(root, site);
            if r.is_ok() && kalshi::site_in_use(st) == site {
                kalshi::forget_test(st);
            }
            (off, r.map_err(|e| row.half(st, &e)))
        },
    )
    .await?;
    let (off, r) = r;
    if off {
        live_off_said(app, peer);
    }
    r.map_err(|e| ApiError::new(StatusCode::CONFLICT, e))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteOnly {
    site: String,
}

pub async fn site_now<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(kalshi::status(&app.root, app.store())))
}

pub async fn test<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(_): Json<Nothing>,
) -> Answer {
    app.require(&headers)?;
    {
        let mut last = app.kalshi_tested.lock().unwrap_or_else(|p| p.into_inner());
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return Ok(Json(
                json!({"ok": false, "wait": true, "detail": "one test every 30 seconds; wait a moment"}),
            ));
        }
        *last = Some(Instant::now());
    }
    let site = kalshi::site_in_use(app.store());
    let began = app.test_begins(login_of(site));
    let t = job(&app, move |root, _| kalshi::test(root, site))
        .await
        .unwrap_or_else(|_| kalshi::Tested {
            ok: false,
            site,
            detail: format!(
                "It did not work ({}): the test did not finish.",
                site.word()
            ),
            stamp: String::new(),
        });
    kalshi::keep(&app.root, app.store(), &t);
    if began.as_deref() == Some(t.stamp.as_str()) {
        app.keep_test(
            login_of(site),
            began,
            if t.ok {
                crate::logins::Check::Ok
            } else {
                crate::logins::kalshi_check(&t.detail)
            },
        );
    }
    app.log(
        "/api/setup/kalshi/test",
        peer,
        &format!(
            "Kalshi {}: {}",
            site.word(),
            if t.ok { "works" } else { "refused" }
        ),
    );
    Ok(Json(json!({
        "ok": t.ok,
        "detail": t.detail,
        "kalshi": kalshi::status(&app.root, app.store()),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteBody {
    site: String,
}

pub async fn site<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SiteBody>,
) -> Answer {
    app.require(&headers)?;
    let site = site_of(&b.site)?;
    let before = kalshi::site_in_use(app.store());
    if before != site {
        kalshi::choose_site(app.store(), site).map_err(ApiError::bad)?;
        app.change(
            "Kalshi site",
            before.word(),
            &format!("{} to {}", before.word(), site.word()),
        )?;
        *app.kalshi
            .last_view
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;
    }
    app.log(
        "/api/setup/kalshi/site",
        peer,
        &format!("Kalshi site {}", site.word()),
    );
    Ok(Json(
        json!({"kalshi": kalshi::status(&app.root, app.store())}),
    ))
}

fn src(site: Site, what: &str) -> String {
    format!("Kalshi {} site, {what}", site.word())
}

fn read_view(root: &Path, st: &Store) -> Result<(Value, Vec<String>), String> {
    let site = ready(root, st)?;
    let door = Door::open(root, st, site)?;
    let (day, start) = ny_day();
    let mut tell = vec![];
    let c = door.client();
    let bal = c.balance()?;
    let (settled, ended_unseen) = door.settle_all();
    tell.extend(ended_unseen);
    let mut unread_fills = None;
    if let Ok((t, note)) = door.take_fills_noted(start) {
        tell.extend(t);
        unread_fills = note;
    }
    tell.extend(kalshi::stops::prices_later(
        &door,
        st,
        chrono::Utc::now(),
        24 * 3600,
    ));
    kalshi::stops::forget_old_sales(st, chrono::Utc::now());
    let positions = c.open_positions()?;
    let (resting, mut notes) = door.resting_noted(chrono::Utc::now())?;
    notes.extend(unread_fills);
    let tickers: Vec<String> = positions.iter().map(|p| p.ticker.clone()).collect();
    let markets = c.markets(&tickers).unwrap_or_default();
    let realised = door.realised_today(start, &day);
    let limits = door.limits();
    let at_risk = limits::at_risk(
        &positions,
        &resting,
        door.unclear_cents() + door.unlisted_cents(&resting),
    ) + door.unshown_cents(&positions, chrono::Utc::now());
    let pos: Vec<Value> = positions
        .iter()
        .map(|p| {
            let m = markets.iter().find(|m| m.ticker == p.ticker);
            let yes = p.yes > 0.0;
            let held = p.held(yes);
            let now = m.and_then(|m| m.bid(yes));
            let wait = door.sale_wait(p, chrono::Utc::now()).ok().flatten();
            json!({
                "close_at": wait.as_ref().map(|w| w.0.to_rfc3339()),
                "close_why": wait.as_ref().map(|w| w.1.clone()),
                "ticker": p.ticker,
                "name": m.map(|m| m.name()).unwrap_or_default(),
                "side": if yes { "YES" } else { "NO" },
                "count": held,
                "avg_cents": if held > 0.0 { Some((p.exposure_cents / held * 100.0).round() / 100.0) } else { None },
                "now_cents": now,
                "pl_cents": now.map(|n| (held * n - p.exposure_cents).round()),
                "exposure_cents": p.exposure_cents,
            })
        })
        .collect();
    let orders: Vec<Value> = resting
        .iter()
        .map(|o| {
            json!({
                "order_id": o.order_id,
                "ticker": o.ticker,
                "words": o.words_for(positions.iter().find(|p| p.ticker == o.ticker)),
                "left": o.remaining,
                "ours": o.client_order_id.starts_with("jzk-"),
                "created": o.created,
            })
        })
        .collect();
    let mine = st
        .kalshi_orders_that_count(site.dir(), door.account(), 20)
        .unwrap_or_default();
    let stops = st
        .kalshi_stops(&[])
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.site == site.dir() && s.account == door.account())
        .rev()
        .take(20)
        .collect::<Vec<_>>();
    let day_ago = chrono::Utc::now() - chrono::Duration::hours(24);
    let recent = |t: &str| chrono::DateTime::parse_from_rfc3339(t).is_ok_and(|t| t > day_ago);
    let mut ended: Vec<String> = mine
        .iter()
        .filter(|r| r.answered_at.as_deref().is_some_and(recent))
        .filter_map(kalshi::door::ended_line)
        .collect();
    ended.extend(
        stops
            .iter()
            .filter(|s| s.status == "cancelled" && recent(&s.updated_at))
            .filter(|s| s.detail.starts_with(kalshi::stops::NOTHING_HELD))
            .map(|s| {
                format!(
                    "stop on {} {} {} at {}: ended, {}",
                    s.ticker,
                    s.side.to_uppercase(),
                    s.count,
                    kalshi::stops::named(s),
                    s.detail
                )
            }),
    );
    let stops: Vec<Value> = stops
        .iter()
        .map(|s| {
            let mut v = json!(s);
            v["how"] = json!(kalshi::stops::sale_of(s).words());
            v["sold"] = json!(kalshi::stops::sold_kept(st, s.id));
            v["cancelled"] = json!(kalshi::stops::cancels_kept(st, s.id));
            v["recent"] = json!(recent(&s.updated_at));
            v["needs_you"] = json!(s.status == "armed" && kalshi::stops::needs_you(st, s.id));
            v["trying"] = json!(kalshi::stops::trying(s));
            v
        })
        .collect();
    let v = json!({
        "set": true,
        "site": site.dir(),
        "live_on": door.live_on(),
        "balance": dollars(bal.cents),
        "balance_cents": bal.cents,
        "balance_src": src(site, "GET /portfolio/balance"),
        "cash_by_index": bal.by_index_json(),
        "cash_by_index_src": src(site, "GET /portfolio/balance (balance_breakdown)"),
        "at_risk": dollars(at_risk),
        "at_risk_src": src(site, "GET /portfolio/positions (market_exposure_dollars) and /portfolio/orders?status=resting, with this program's unclear orders, its resting orders Kalshi's list does not show yet and what its orders filled in the last two minutes, counted again until the positions must show it (table kalshi_orders)"),
        "today": realised.as_ref().ok().map(|x| dollars(x.round() as i64)),
        "today_cents": realised.as_ref().ok(),
        "today_error": realised.as_ref().err(),
        "today_src": src(site, &format!("GET /portfolio/fills and /portfolio/settlements since the New York day began; table kalshi_day_loss, row day={day}")),
        "positions": pos,
        "positions_src": src(site, "GET /portfolio/positions; NOW is the best bid from GET /markets"),
        "orders": orders,
        "orders_src": src(site, "GET /portfolio/orders?status=resting"),
        "limits": limits,
        "limits_src": format!("table kalshi_limits, row site={} account={} (none: the starting $10, $50, $20)", site.dir(), door.account()),
        "mine": mine,
        "mine_src": "table kalshi_orders",
        "stops": stops,
        "stops_src": "table kalshi_stops; what a stop sold: Kalshi's GET /portfolio/fills for its market, kept in table screen_marks, row key=kalshi_stop_sales.<the stop's id>; the buys it cancelled before its sale: row key=kalshi_stop_cancels.<the stop's id>",
        "stops_trouble": Value::Null,
        "live_armed_off": kalshi::stops::live_armed_off(st),
        "notes": notes,
        "ended": ended,
        "ended_src": "tables kalshi_orders (answer) and kalshi_stops (detail), the last day",
        "settled": settled,
        "read_at": chrono::Utc::now().to_rfc3339(),
    });
    Ok((v, tell))
}

pub async fn view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let site = kalshi::site_in_use(app.store());
    if !kalshi::is_set(&app.root, site) {
        return Ok(Json(json!({"set": false, "site": site.dir(),
            "error": kalshi::site_ready(&app.root, app.store()).err()})));
    }
    app.kalshi.feed.viewed();
    if let Some(v) = recent(&app, site) {
        return Ok(Json(v));
    }
    let t = turn(&app, "a read of the page").await?;
    if let Some(v) = recent(&app, site) {
        return Ok(Json(v));
    }
    let (v, lines) = job_in(&app, "a read of the page", t, read_view)
        .await?
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    tell(&app, lines);
    let mut v = v;
    if let Some(t) = app
        .kalshi
        .watch
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .trouble(site)
    {
        v["stops_trouble"] = json!({"since": t.since, "why": t.why});
    }
    *app.kalshi
        .last_view
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), v.clone()));
    Ok(Json(v))
}

fn recent<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    site: Site,
) -> Option<Value> {
    // While a hit stop sells, fewer reads of the page.
    let every = if all_again(app).get(&site).is_some_and(|x| x.1) {
        STOPS_EVERY
    } else {
        VIEW_EVERY
    };
    let g = app
        .kalshi
        .last_view
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (at, v) = g.as_ref()?;
    (at.elapsed() < every && v["site"] == site.dir()).then(|| {
        let mut v = v.clone();
        v["cached"] = json!(true);
        v
    })
}

fn forget_view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    *app.kalshi
        .last_view
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = None;
}

#[derive(Deserialize)]
pub struct SearchQuery {
    q: String,
}

const FOUND_SERIES: usize = 30;

pub async fn search<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> Answer {
    app.require(&headers)?;
    let words: String = q.q.chars().take(80).collect();
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        let markets = kalshi::market::search_markets(&c, &words);
        let series = kalshi::market::all_series(root, &c);
        if let (Err(e), Err(_)) = (&markets, &series) {
            return Err(e.clone());
        }
        Ok::<_, String>((site, words, markets, series, cash_now(root, site)))
    })
    .await?;
    let (site, words, markets, series, cash) =
        r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    let mut v = json!({
        "site": site.dir(),
        "markets": [],
        "src": src(site, "GET /markets (open markets, newest first, matched by words here)"),
        "read_at": chrono::Utc::now().to_rfc3339(),
        "series": [],
        "series_count": 0,
    });
    match markets {
        Ok((found, looked)) => {
            v["markets"] = json!(
                found
                    .iter()
                    .map(|m| kalshi::names::row(site, m.to_json_with(cash.as_ref())))
                    .collect::<Vec<_>>()
            );
            v["looked"] = json!(looked.map(kalshi::market::looked_words));
        }
        Err(e) => {
            v["markets_error"] = json!(format!("Kalshi's open markets could not be read: {e}"))
        }
    }
    match series {
        Ok(all) => {
            let found = kalshi::market::series_matching(&all.series, &words);
            v["series_count"] = json!(found.len());
            if !all.edges.is_empty() {
                v["series_edges"] = json!(all.edges.join(" "));
            }
            v["series"] = json!(
                found
                    .iter()
                    .take(FOUND_SERIES)
                    .map(|s| s.to_json())
                    .collect::<Vec<_>>()
            );
            if !all.missed.is_empty() {
                let names: Vec<&str> = all.missed.iter().map(|(n, _)| n.as_str()).collect();
                v["series_note"] = json!(format!(
                    "Series of {} could not be read ({}).",
                    names.join(", "),
                    all.missed[0].1
                ));
            }
            let tags = if all.by_tags.is_empty() {
                String::new()
            } else {
                format!(
                    "; {} read by its tags (Kalshi's answer for the whole category is too big to read), so a series there with no tag is not looked at",
                    all.by_tags.join(", ")
                )
            };
            v["series_src"] = json!(src(
                site,
                &format!(
                    "GET /series?category=… for each category of GET /search/tags_by_categories, kept an hour, read {}{tags}",
                    all.read_at.map_or("now".into(), |t| t.to_rfc3339())
                )
            ));
        }
        Err(e) => v["series_note"] = json!(format!("Kalshi's series list could not be read: {e}")),
    }
    Ok(Json(v))
}

pub async fn finder_categories<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let r = job(&app, |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        kalshi::market::categories(&c).map(|k| (site, k))
    })
    .await?;
    let (site, k) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!({
        "site": site.dir(),
        "categories": k.value,
        "src": src(site, &format!("GET /search/tags_by_categories, in Kalshi's order, kept an hour, read {}", k.read_at.to_rfc3339())),
        "read_at": k.read_at.to_rfc3339(),
    })))
}

#[derive(Deserialize)]
pub struct CategoryQuery {
    category: String,
}

pub async fn finder_series<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<CategoryQuery>,
) -> Answer {
    app.require(&headers)?;
    let name: String = q.category.chars().take(80).collect();
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        kalshi::market::series_of(&c, &name).map(|k| (site, name, k))
    })
    .await?;
    let (site, name, k) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    let mut list = k.value.series.clone();
    kalshi::market::by_often(&mut list);
    Ok(Json(json!({
        "site": site.dir(),
        "category": name,
        "series": list.iter().map(|s| s.to_json()).collect::<Vec<_>>(),
        "by_tags": k.value.by_tags,
        "edge": k.value.edge_words(&name),
        "src": src(site, &format!(
            "GET /series?category={name}&include_volume=true{}, kept an hour, read {}",
            if k.value.by_tags {
                " (read by its tags: Kalshi's answer for the whole category is too big to read, so a series with no tag is not listed)"
            } else {
                ""
            },
            k.read_at.to_rfc3339()
        )),
        "read_at": k.read_at.to_rfc3339(),
    })))
}

#[derive(Deserialize)]
pub struct SeriesQuery {
    series: String,
    #[serde(default)]
    cursor: String,
}

pub async fn finder_markets<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<SeriesQuery>,
) -> Answer {
    app.require(&headers)?;
    let t = q.series.trim().to_ascii_uppercase();
    let cursor = q.cursor.trim().to_string();
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        let (events, next) = kalshi::market::series_events(&c, &t, &cursor)?;
        let info = kalshi::market::one_series(&c, &t).ok();
        Ok::<_, String>((site, t, events, next, info, cash_now(root, site)))
    })
    .await?;
    let (site, t, events, next, info, cash) =
        r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!({
        "site": site.dir(),
        "series_ticker": t,
        "series": info.map(|s| s.to_json()),
        "events": events.iter().map(|e| json!({
            "event_ticker": e.event_ticker,
            "title": e.title,
            "sub_title": e.sub_title,
            "more": e.more,
            "markets": e.markets.iter().map(|m| kalshi::names::row(site, m.to_json_with(cash.as_ref()))).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "cursor": next,
        "src": src(site, &format!("GET /events?status=open&series_ticker={t}&with_nested_markets=true")),
        "read_at": chrono::Utc::now().to_rfc3339(),
    })))
}

#[derive(Deserialize)]
pub struct TickerQuery {
    ticker: String,
}

pub async fn market<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TickerQuery>,
) -> Answer {
    app.require(&headers)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        let (m, more) = c.instrument(&t)?;
        Ok::<_, String>((site, m, more, cash_now(root, site)))
    })
    .await?;
    let (site, m, more, cash) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    app.kalshi.feed.want_ticket(&m.ticker);
    Ok(Json(market_json(site, &m, &more, cash.as_ref())))
}

fn cash_now(root: &Path, site: Site) -> Option<kalshi::Balance> {
    kalshi::Client::open(root, site)
        .and_then(|c| c.balance_recent())
        .ok()
}

fn market_json(
    site: Site,
    m: &kalshi::market::Market,
    more: &Value,
    cash: Option<&kalshi::Balance>,
) -> Value {
    let mut v = kalshi::names::row(site, m.to_json_with(cash));
    for k in [
        "no_outcome",
        "rules",
        "open_ts",
        "result",
        "early_close",
        "floor_strike",
        "cap_strike",
        "strike_type",
    ] {
        v[k] = more[k].clone();
    }
    v["site"] = json!(site.dir());
    v["src"] = json!(src(site, &format!("GET /markets/{}", m.ticker)));
    v["day_src"] = json!(src(
        site,
        &format!(
            "GET /markets/{} (the change: last trade, or the mid, less previous_price_dollars, Kalshi's price a day ago)",
            m.ticker
        )
    ));
    v["read_at"] = json!(chrono::Utc::now().to_rfc3339());
    v
}

fn keep_title<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    site: Site,
    event: &str,
    title: &str,
) {
    let mut kept = app
        .kalshi
        .event_titles
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if kept.len() >= 1000 {
        kept.clear();
    }
    kept.insert((site, event.to_string()), title.to_string());
}

fn history_json(site: Site, mut v: Value) -> Value {
    v["site"] = json!(site.dir());
    v["src"] = json!(src(
        site,
        &format!(
            "GET /markets/candlesticks?market_tickers={} ({})",
            v["ticker"].as_str().unwrap_or(""),
            v["basis"].as_str().unwrap_or("no price")
        )
    ));
    v
}

fn book_json(site: Site, mut v: Value) -> Value {
    v["site"] = json!(site.dir());
    v["src"] = json!(src(
        site,
        &format!(
            "GET /markets/{}/orderbook",
            v["ticker"].as_str().unwrap_or("")
        )
    ));
    v["read_at"] = json!(chrono::Utc::now().to_rfc3339());
    v
}

fn failed(e: String) -> Value {
    json!({ "error": e })
}

#[derive(Deserialize)]
pub struct PickQuery {
    ticker: String,
    #[serde(default)]
    ahead: String,
}

/// One pick: the market, its event's title, a day of one-minute history and
/// the book, read together on the server and answered once. The market is
/// asked of the live feed as the request arrives. A read ahead of a roll
/// leaves the live book where it is: the market shown keeps it.
pub async fn pick<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<PickQuery>,
) -> Answer {
    app.require(&headers)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    if !kalshi::market::ticker_ok(&t) {
        return Err(ApiError::bad("that is not a Kalshi ticker"));
    }
    let feed = &app.kalshi.feed;
    feed.viewed();
    let in_use = kalshi::site_in_use(app.store());
    if kalshi::is_set(&app.root, in_use) {
        feed.ensure(&app.root, in_use, false);
    }
    if q.ahead.is_empty() {
        feed.want_ticket(&t);
        feed.want_book(&t);
    } else {
        feed.want(std::slice::from_ref(&t));
    }
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        Ok::<_, String>((site, kalshi::reader::pick(root, site, &t)))
    })
    .await?;
    let (site, p) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    let (m, more) = p
        .market
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    let event = match p.event {
        Some((e, Ok(title))) => {
            keep_title(&app, site, &e, &title);
            json!({"event_ticker": e, "title": title,
                "src": src(site, &format!("GET /events/{e}?exclude_markets=true"))})
        }
        Some((e, Err(err))) => json!({"event_ticker": e, "error": err}),
        None => Value::Null,
    };
    let mut event = event;
    if let Some(e) = event["event_ticker"].as_str().map(str::to_string)
        && let Some(known) = kalshi::names::event_of(site, &e)
    {
        event["sub_title"] = known["sub_title"].clone();
        event["series_ticker"] = known["series_ticker"].clone();
    }
    let day = match &p.history {
        Ok(h) => {
            let mut d = kalshi::chart::day_of_answer(h, chrono::Utc::now().timestamp());
            d["src"] = json!(src(
                site,
                &format!(
                    "GET /markets/candlesticks?market_tickers={} (one-minute trade candles of the last 24 hours)",
                    m.ticker
                )
            ));
            d
        }
        Err(_) => Value::Null,
    };
    Ok(Json(json!({
        "site": site.dir(),
        "ticker": m.ticker,
        "market": market_json(site, &m, &more, p.cash.as_ref()),
        "day": day,
        "event": event,
        "history": p.history.map_or_else(failed, |v| history_json(site, v)),
        "book": p.book.map_or_else(failed, |v| book_json(site, v)),
        "read_at": chrono::Utc::now().to_rfc3339(),
    })))
}

/// The market now shown follows the live book and tape: used when a roll
/// shows a market read ahead. Reads nothing from Kalshi.
pub async fn follow<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TickerQuery>,
) -> Answer {
    app.require(&headers)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    if !kalshi::market::ticker_ok(&t) {
        return Err(ApiError::bad("that is not a Kalshi ticker"));
    }
    let feed = &app.kalshi.feed;
    feed.viewed();
    let site = kalshi::site_in_use(app.store());
    if kalshi::is_set(&app.root, site) {
        feed.ensure(&app.root, site, false);
    }
    feed.want_ticket(&t);
    feed.want_book(&t);
    Ok(Json(json!({"site": site.dir(), "ticker": t})))
}

/// A crypto market's index as the feed heard it, for the Coin view: kept in
/// memory only, since the feed first followed it.
pub async fn index<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TickerQuery>,
) -> Answer {
    app.require(&headers)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    if !kalshi::market::ticker_ok(&t) {
        return Err(ApiError::bad("that is not a Kalshi ticker"));
    }
    let Some(id) = kalshi::feed::index_for(&t) else {
        return Err(ApiError::bad("this market follows no index"));
    };
    let feed = &app.kalshi.feed;
    feed.viewed();
    feed.want(std::slice::from_ref(&t));
    let site = kalshi::site_in_use(app.store());
    if kalshi::is_set(&app.root, site) {
        feed.ensure(&app.root, site, false);
    }
    let mut v = feed.index_history(id);
    v["ticker"] = json!(t);
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    ticker: String,
    range: String,
    #[serde(default)]
    from: Option<i64>,
}

fn range_of(s: &str) -> Result<kalshi::chart::Range, ApiError> {
    kalshi::chart::Range::parse(s)
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "range: 4h, 1d, 1w or 1m"))
}

pub async fn history<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<HistoryQuery>,
) -> Answer {
    app.require(&headers)?;
    let range = range_of(&q.range)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        c.market_history(&t, range, q.from).map(|v| (site, v))
    })
    .await?;
    let (site, v) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(history_json(site, v)))
}

pub async fn book<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TickerQuery>,
) -> Answer {
    app.require(&headers)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        c.book(&t).map(|v| (site, v))
    })
    .await?;
    let (site, v) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(book_json(site, v)))
}

/// The market's last trades from Kalshi's list, kept beside those the
/// socket hears for the market picked.
pub async fn trades<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TickerQuery>,
) -> Answer {
    app.require(&headers)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    if !kalshi::market::ticker_ok(&t) {
        return Err(ApiError::bad("that is not a Kalshi ticker"));
    }
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        c.trades(&t).map(|rows| (site, t, rows))
    })
    .await?;
    let (site, t, rows) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    app.kalshi.feed.seed_trades(site, &t, rows.clone());
    Ok(Json(json!({
        "site": site.dir(),
        "ticker": t,
        "rows": rows,
        "src": src(site, &format!("GET /markets/trades?ticker={t}")),
        "read_at": chrono::Utc::now().to_rfc3339(),
    })))
}

/// A series' own words behind the ?: its settlement sources and contract.
pub async fn terms<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TickerQuery>,
) -> Answer {
    app.require(&headers)?;
    let s = q.ticker.trim().to_ascii_uppercase();
    if !kalshi::market::ticker_ok(&s) {
        return Err(ApiError::bad("that is not a Kalshi series"));
    }
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::reader::open(root, site)?;
        c.series_terms(&s).map(|v| (site, s, v))
    })
    .await?;
    let (site, s, mut v) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    v["site"] = json!(site.dir());
    v["src"] = json!(src(site, &format!("GET /series/{s}")));
    Ok(Json(v))
}

/// How many tickers one names read asks for: a builder default.
const NAMES_MOST: usize = 100;

/// Names for rows that hold only a ticker: from the name book, and the
/// ones it does not hold read in one list read.
pub async fn names<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<PricesQuery>,
) -> Answer {
    app.require(&headers)?;
    let tickers: Vec<String> = tickers_of(&q.tickers)
        .into_iter()
        .take(NAMES_MOST)
        .collect();
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        let missing: Vec<String> = tickers
            .iter()
            .filter(|t| kalshi::names::of(site, t).is_none())
            .cloned()
            .collect();
        let said = if missing.is_empty() {
            None
        } else {
            kalshi::reader::open(root, site)
                .and_then(|c| c.markets(&missing))
                .err()
        };
        Ok::<_, String>((site, tickers, said))
    })
    .await?;
    let (site, tickers, said) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    let names: serde_json::Map<String, Value> = tickers
        .iter()
        .map(|t| {
            let v = match kalshi::names::of(site, t) {
                Some(f) => {
                    let outcome = f["outcome"].as_str().unwrap_or("");
                    let title = f["event_title"]
                        .as_str()
                        .or(f["title"].as_str())
                        .unwrap_or("");
                    let name = match (title.is_empty(), outcome.is_empty()) {
                        (false, false) if title != outcome => {
                            format!("{title} · {outcome}")
                        }
                        (false, _) => title.to_string(),
                        (true, false) => outcome.to_string(),
                        (true, true) => String::new(),
                    };
                    json!({"name": (!name.is_empty()).then_some(name), "yes_pays": f["yes_pays"],
                        "close_time": f["close_time"], "previous_price": f["previous_price"]})
                }
                None => json!({"name": null}),
            };
            (t.clone(), v)
        })
        .collect();
    Ok(Json(json!({
        "site": site.dir(),
        "names": names,
        "said": said,
        "src": src(site, "the names kept from this program's reads; one not kept read by GET /markets?tickers=…"),
    })))
}

fn preview_key(t: &Ticket, site: Site) -> String {
    format!(
        "{}|{}",
        site.dir(),
        serde_json::to_string(t).unwrap_or_default()
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketBody {
    site: String,
    #[serde(default)]
    page: Option<String>,
    ticket: Ticket,
}

const RELOAD: &str = "Reload this page: the program was updated";

fn old_page() -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, RELOAD)
}

fn this_build(b: Result<Json<TicketBody>, JsonRejection>) -> Result<TicketBody, ApiError> {
    match b {
        Ok(Json(b)) if b.page.as_deref() == Some(super::BUILD) => Ok(b),
        _ => Err(old_page()),
    }
}

const DISK_FLOOR: u64 = 1 << 30;

#[doc(hidden)]
pub fn set_free_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    bytes: Option<u64>,
) {
    *app.kalshi
        .free_for_tests
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = bytes.map(Some);
}

#[doc(hidden)]
pub fn set_free_unreadable_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) {
    *app.kalshi
        .free_for_tests
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(None);
}

/// What a buy's Preview says when the disk is short: a note, the order still goes. A store that
/// cannot write refuses at the Send, because the order is written down first.
fn disk_note<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    t: &Ticket,
) -> Option<String> {
    if t.action != limits::Action::Buy {
        return None;
    }
    let free = match *app
        .kalshi
        .free_for_tests
        .lock()
        .unwrap_or_else(|p| p.into_inner())
    {
        Some(b) => b,
        None => engine::free_bytes(&app.root).ok(),
    };
    let Some(free) = free else {
        return Some(
            "This machine's free disk could not be read: on a full disk a Kalshi stop cannot sell."
                .into(),
        );
    };
    (free < DISK_FLOOR).then(|| {
        format!(
            "This machine's disk has {} MB free, under 1 GB: on a full disk a Kalshi stop cannot sell.",
            free >> 20
        )
    })
}

pub async fn preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<TicketBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let b = this_build(body)?;
    let page = shown(&app, &b.site)?;
    let t = b.ticket;
    let tt = t.clone();
    let r = job_one(&app, "Preview", move |root, st| {
        let site = ready_as(root, st, page)?;
        let door = Door::open(root, st, site)?;
        let (day, start) = ny_day();
        let fresh = door.fresh_for(&tt.ticker, tt.action == limits::Action::Buy, start, &day)?;
        let (_, p) = limits::check(&tt, &fresh.room(site))?;
        Ok::<_, String>((site, p, fresh.market))
    })
    .await?;
    match r {
        Ok((site, p, m)) => {
            app.kalshi
                .previews
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(preview_key(&t, site), (Instant::now(), new_coid(site)));
            app.log("/api/kalshi/preview", peer, "passed");
            Ok(Json(json!({
                "ok": true,
                "site": site.dir(),
                "preview": p,
                "disk_note": disk_note(&app, &t),
                "instrument": instrument_words(&app, site, &m),
                "market": m.to_json(),
                "src": src(site, "GET /markets, /portfolio/positions, /portfolio/orders, /portfolio/fills and /portfolio/settlements, read for this Preview"),
            })))
        }
        Err(e) => {
            app.log("/api/kalshi/preview", peer, "refused");
            Ok(Json(json!({"ok": false, "refused": e})))
        }
    }
}

pub async fn send<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<TicketBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let b = this_build(body)?;
    let site = shown(&app, &b.site)?;
    let t = b.ticket;
    let coid = {
        let mut p = app
            .kalshi
            .previews
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        p.retain(|_, (at, _)| at.elapsed() < PREVIEW_FOR);
        p.remove(&preview_key(&t, site)).map(|x| x.1)
    };
    let Some(coid) = coid else {
        return Ok(Json(
            json!({"ok": false, "refused": "Preview this ticket first (a Preview is good for ten minutes, for one Send)"}),
        ));
    };
    let tt = t.clone();
    let r = job_one(&app, "Send", move |root, st| {
        let s = ready_as(root, st, site)?;
        let door = Door::open(root, st, s)?;
        let (day, start) = ny_day();
        let fresh = door.fresh_for(&tt.ticker, tt.action == limits::Action::Buy, start, &day)?;
        let (c, _) = limits::check(&tt, &fresh.room(s))?;
        let sent = door.place(&c, &coid, "ticket");
        let unseen = door.not_seen(&expects(std::slice::from_ref(&sent), &fresh.positions));
        Ok::<_, String>((sent, unseen, fresh.market))
    })
    .await?;
    forget_view(&app);
    match r {
        Ok((sent, unseen, market)) => {
            let instrument = instrument_words(&app, site, &market);
            app.log(
                "/api/kalshi/send",
                peer,
                &format!("{} {}", site.word(), sent.status),
            );
            tell(&app, sent.tell.clone());
            Ok(Json(
                json!({"ok": sent.ok && !sent.stop_failed, "sent": sent, "not_seen": unseen, "instrument": instrument}),
            ))
        }
        Err(e) => {
            app.log("/api/kalshi/send", peer, "refused");
            if limits::is_daily_loss(&e) {
                tell(
                    &app,
                    vec![format!("Kalshi {}: an order was refused: {e}", site.word())],
                );
            }
            Ok(Json(json!({"ok": false, "refused": e})))
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelBody {
    site: String,
    order_id: String,
}

pub async fn cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<CancelBody>,
) -> Answer {
    app.require(&headers)?;
    let page = shown(&app, &b.site)?;
    let r = job_one(&app, "Cancel", move |root, st| {
        let site = ready_as(root, st, page)?;
        let door = Door::open(root, st, site)?;
        let o = door
            .resting_known()?
            .into_iter()
            .find(|o| o.order_id == b.order_id)
            .ok_or("Kalshi's resting orders do not show that order now (filled, cancelled, or not seen yet): Refresh")?;
        let sent = door.cancel(&o, "cancel");
        let unseen = door.not_seen(&expects(std::slice::from_ref(&sent), &[]));
        Ok::<(Sent, Vec<String>), String>((sent, unseen))
    })
    .await?;
    forget_view(&app);
    app.log(
        "/api/kalshi/cancel",
        peer,
        if r.as_ref().is_ok_and(|s| s.0.ok) {
            "cancelled"
        } else {
            "not cancelled"
        },
    );
    Ok(Json(match r {
        Ok((s, unseen)) => json!({"ok": s.ok, "sent": s, "not_seen": unseen}),
        Err(e) => json!({"ok": false, "refused": e}),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloseBody {
    site: String,
    ticker: String,
    #[serde(default)]
    slippage_cents: Option<u32>,
    #[serde(default)]
    worst_cents: Option<u32>,
    #[serde(default)]
    confirm: bool,
}

pub async fn close<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<CloseBody>,
) -> Answer {
    app.require(&headers)?;
    let page = shown(&app, &b.site)?;
    let confirm = b.confirm;
    let r = job_one(&app, "Close", move |root, st| {
        let site = ready_as(root, st, page)?;
        let door = Door::open(root, st, site)?;
        let c = door.client();
        let p = c
            .open_positions()?
            .into_iter()
            .find(|p| p.ticker == b.ticker)
            .ok_or("Kalshi's positions show nothing held there now (a fill of the last moments may not be seen yet)")?;
        let now = chrono::Utc::now();
        if let Some((until, why)) = door.sale_wait(&p, now)? {
            return Err(format!(
                "not closed: {why}; Close sells in {} seconds",
                (until - now).num_seconds().max(1)
            ));
        }
        let p = door.sale_room(&p, now)?;
        if p.yes == 0.0 {
            return Err(format!("not closed: {}", kalshi::door::BEHIND));
        }
        let checked = if confirm {
            let worst = b
                .worst_cents
                .ok_or("tap Close again: the confirm names the price it is held to")?;
            limits::closing_at(&p, p.yes.abs(), worst)?
        } else {
            let m = c.market(&b.ticker)?;
            limits::closing(&m, &p, p.yes.abs(), b.slippage_cents.unwrap_or(0))?
        };
        let held_yes = p.yes > 0.0;
        let offers: Vec<String> = door
            .resting_known()?
            .iter()
            .filter(|o| o.ticker == p.ticker && o.is_bid() != held_yes)
            .map(|o| format!("cancel {}", o.words_for(Some(&p))))
            .collect();
        let words = checked.ticket().words();
        if !confirm {
            let all = if offers.is_empty() {
                words
            } else {
                format!("{}, then {words}", offers.join(", "))
            };
            return Ok(
                json!({"ok": true, "confirm": all, "worst_cents": checked.ticket().worst_cents()}),
            );
        }
        let mut cancelled = door.cancel_sales_of(&p.ticker, held_yes, "close")?;
        if let Some(bad) = cancelled.iter().find(|x| x.blocks) {
            return Err(format!(
                "not closed: an offer to sell there could not be cancelled first ({})",
                bad.words
            ));
        }
        let s = door.place(&checked, &new_coid(site), "close");
        cancelled.push(s.clone());
        let unseen = door.not_seen(&expects(&cancelled, std::slice::from_ref(&p)));
        Ok::<Value, String>(
            json!({"ok": s.ok && s.unfilled == 0.0, "sent": cancelled, "tell": s.tell, "not_seen": unseen}),
        )
    })
    .await?;
    if confirm {
        forget_view(&app);
        app.log("/api/kalshi/close", peer, "sent");
    }
    Ok(Json(match r {
        Ok(mut v) => {
            if let Some(lines) = v.get("tell").and_then(|x| x.as_array()).cloned() {
                tell(
                    &app,
                    lines
                        .iter()
                        .filter_map(|l| l.as_str().map(str::to_string))
                        .collect(),
                );
                v.as_object_mut().map(|o| o.remove("tell"));
            }
            v
        }
        Err(e) => json!({"ok": false, "refused": e}),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OffBody {
    site: String,
    #[serde(default)]
    slippage_cents: Option<u32>,
    #[serde(default)]
    hold: Option<Vec<Held>>,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    confirm: bool,
}

#[derive(Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Held {
    ticker: String,
    worst_cents: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveBody {
    site: String,
    from: i64,
    to: i64,
    amount: f64,
    #[serde(default)]
    confirm: bool,
}

pub async fn move_cash<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<MoveBody>,
) -> Answer {
    app.require(&headers)?;
    if !b.amount.is_finite() || !(0.01..=1_000_000.0).contains(&b.amount) {
        return Ok(Json(
            json!({"ok": false, "refused": "amount: $0.01 or more"}),
        ));
    }
    let page = shown(&app, &b.site)?;
    let cents = (b.amount * 100.0).round() as i64;
    let confirm = b.confirm;
    let r = job_one(&app, "Move cash", move |root, st| {
        let site = ready_as(root, st, page)?;
        let door = Door::open(root, st, site)?;
        let plan = door.move_plan(b.from, b.to, cents)?;
        if !confirm {
            return Ok((site, plan.words(), None));
        }
        Ok::<_, String>((site, plan.words(), Some(door.move_cash(&plan, "move"))))
    })
    .await?;
    Ok(Json(match r {
        Ok((_, words, None)) => json!({"ok": true, "confirm": words}),
        Ok((site, words, Some(sent))) => {
            forget_view(&app);
            if sent.status != "not_placed" {
                app.change(
                    &format!("Kalshi cash ({})", site.word()),
                    &words,
                    &sent.words,
                )?;
            }
            app.log(
                "/api/kalshi/move",
                peer,
                &format!("{} {}", site.word(), sent.status),
            );
            tell(&app, sent.tell.clone());
            json!({"ok": sent.ok, "sent": sent})
        }
        Err(e) => json!({"ok": false, "refused": e}),
    }))
}

fn off_plan(door: &Door<'_>, sell: Option<u32>) -> Result<(Vec<String>, Vec<Held>), String> {
    let c = door.client();
    let positions = c.open_positions()?;
    let mut out: Vec<String> = door
        .resting_known()?
        .iter()
        .map(|o| {
            format!(
                "cancel {} {}",
                o.ticker,
                o.words_for(positions.iter().find(|p| p.ticker == o.ticker))
            )
        })
        .collect();
    let mut hold = vec![];
    if let Some(slip) = sell {
        for (p, checked) in door.sale_prices(slip)? {
            match checked {
                Ok(x) => {
                    out.push(x.ticket().words());
                    hold.push(Held {
                        ticker: p.ticker,
                        worst_cents: x.ticket().worst_cents(),
                    });
                }
                Err(e) => out.push(format!("{}: cannot be sold: {e}", p.ticker)),
            }
        }
        for t in door.unseen_fills(&positions) {
            out.push(format!(
                "{t}: {}: your fill there is not among Kalshi's positions yet, so it cannot be sold now; ask again in a moment",
                kalshi::NOT_SEEN
            ));
        }
    }
    Ok((out, hold))
}

pub async fn cancel_all<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<OffBody>,
) -> Answer {
    app.require(&headers)?;
    off(app, peer, b, false).await
}

pub async fn sell_everything<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<OffBody>,
) -> Answer {
    app.require(&headers)?;
    off(app, peer, b, true).await
}

async fn off<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    peer: SocketAddr,
    b: OffBody,
    sell: bool,
) -> Answer {
    let slip = b.slippage_cents;
    if sell && slip.is_none() {
        return Ok(Json(
            json!({"ok": false, "refused": "type the slippage first: how far under the best bid each sale may go"}),
        ));
    }
    let page = shown(&app, &b.site)?;
    let confirm = b.confirm;
    let hold = b.hold;
    let listed_for = b.account;
    let r = job_one(
        &app,
        if sell {
            "Sell everything"
        } else {
            "Cancel all"
        },
        move |root, st| {
            let site = ready_as(root, st, page)?;
            let door = Door::open(root, st, site)?;
            let account = door.account().to_string();
            if !confirm {
                return off_plan(&door, if sell { slip } else { None })
                    .map(|p| (p.0, p.1, vec![], vec![], account));
            }
            if listed_for.as_deref() != Some(account.as_str()) {
                return Err(format!(
                    "This list was not read for the Kalshi account now in use on {}. Nothing was done: ask again.",
                    site.word()
                ));
            }
            let (sent, before) = if sell {
                let hold: Vec<(String, u32)> = hold
                    .ok_or("tap Sell everything again: the confirm names the prices it is held to")?
                    .into_iter()
                    .map(|h| (h.ticker, h.worst_cents))
                    .collect();
                door.sell_everything_from(&hold)?
            } else {
                (door.cancel_all("cancel_all")?, vec![])
            };
            let unseen = door.not_seen(&expects(&sent, &before));
            Ok((vec![], vec![], sent, unseen, account))
        },
    )
    .await?;
    let path = if sell {
        "/api/kalshi/sell-everything"
    } else {
        "/api/kalshi/cancel-all"
    };
    match r {
        Ok((plan, hold, _, _, account)) if !confirm => Ok(Json(
            json!({"ok": true, "plan": plan, "hold": hold, "site": page.dir(), "account": account}),
        )),
        Ok((_, _, sent, unseen, _)) => {
            forget_view(&app);
            let failed: Vec<&Sent> = sent.iter().filter(|s| !s.ok || s.unfilled > 0.0).collect();
            app.log(
                path,
                peer,
                &format!("{} done, {} not", sent.len() - failed.len(), failed.len()),
            );
            tell(&app, sent.iter().flat_map(|s| s.tell.clone()).collect());
            Ok(Json(
                json!({"ok": failed.is_empty(), "sent": sent, "not_seen": unseen}),
            ))
        }
        Err(e) => Ok(Json(json!({"ok": false, "refused": e}))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventCapBody {
    site: String,
    on: bool,
    max: f64,
}

fn event_cap_words(cap: &KalshiEventCap) -> String {
    format!(
        "event cap {}, {} per event",
        if cap.on { "on" } else { "off" },
        dollars(cap.max_cents)
    )
}

pub async fn get_event_cap<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<SiteOnly>,
) -> Answer {
    app.require(&headers)?;
    let site = site_of(&q.site)?;
    let account = kalshi::account(&app.root, app.store(), site).map_err(ApiError::bad)?;
    let (cap, saved) = app.store().kalshi_event_cap(site.dir(), &account)?;
    Ok(Json(json!({
        "site": site.dir(),
        "on": cap.on,
        "max_cents": cap.max_cents,
        "src": if saved {
            format!("table kalshi_event_caps, row site={} account={account}", site.dir())
        } else {
            "defaults (table kalshi_event_caps is unset)".into()
        },
    })))
}

pub async fn set_event_cap<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<EventCapBody>,
) -> Answer {
    app.require(&headers)?;
    if !b.max.is_finite() || !(0.0..=1_000_000.0).contains(&b.max) {
        return Err(ApiError::bad("max per event: $0 to $1,000,000"));
    }
    let site = site_of(&b.site)?;
    let account = kalshi::account(&app.root, app.store(), site).map_err(ApiError::bad)?;
    let new = KalshiEventCap {
        on: b.on,
        max_cents: (b.max * 100.0).round() as i64,
    };
    let (old, _) = app.store().kalshi_event_cap(site.dir(), &account)?;
    app.store().set_kalshi_event_cap(
        site.dir(),
        &account,
        new,
        &event_cap_words(&old),
        &event_cap_words(&new),
        BY,
    )?;
    forget_view(&app);
    app.log(
        "/api/setup/kalshi/event-cap",
        peer,
        &format!("Kalshi {} event cap saved", site.word()),
    );
    Ok(Json(
        json!({"saved": true, "site": site.dir(), "on": new.on, "max_cents": new.max_cents}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitsBody {
    site: String,
    per_order: f64,
    total: f64,
    daily_loss: f64,
}

fn words(l: &KalshiLimits) -> String {
    format!(
        "{} per order, {} in total, {} daily loss",
        dollars(l.per_order_cents),
        dollars(l.total_cents),
        dollars(l.daily_loss_cents)
    )
}

pub async fn set_limits<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<LimitsBody>,
) -> Answer {
    app.require(&headers)?;
    let cents = |d: f64, what: &str| -> Result<i64, ApiError> {
        if !d.is_finite() || !(0.0..=1_000_000.0).contains(&d) {
            return Err(ApiError::bad(format!("{what}: $0 to $1,000,000")));
        }
        Ok((d * 100.0).round() as i64)
    };
    let new = KalshiLimits {
        per_order_cents: cents(b.per_order, "per order")?,
        total_cents: cents(b.total, "total at risk")?,
        daily_loss_cents: cents(b.daily_loss, "daily loss")?,
    };
    let site = shown(&app, &b.site)?;
    kalshi::site_ready(&app.root, app.store()).map_err(ApiError::bad)?;
    let account = kalshi::account(&app.root, app.store(), site).map_err(ApiError::bad)?;
    let (old, _) = app.store().kalshi_limits(site.dir(), &account)?;
    app.store()
        .set_kalshi_limits(site.dir(), &account, new, &words(&old), &words(&new), BY)?;
    forget_view(&app);
    app.log(
        "/api/kalshi/limits",
        peer,
        &format!("Kalshi {} limits saved", site.word()),
    );
    Ok(Json(json!({"saved": true, "limits": new})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveBody {
    #[serde(default)]
    site: Option<String>,
    on: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn live<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<LiveBody>,
) -> Answer {
    app.require(&headers)?;
    if !b.on {
        app.store().kalshi_live_off_all(BY)?;
        let armed = live_off_said(&app, peer);
        return Ok(Json(
            json!({"saved": true, "live_on": false, "armed": armed}),
        ));
    }
    if !kalshi::is_set(&app.root, Site::Live) {
        return Err(ApiError::bad(
            "no Kalshi key for the Live site: set it on Setup first",
        ));
    }
    let account = kalshi::account(&app.root, app.store(), Site::Live).map_err(ApiError::bad)?;
    if b.on {
        if shown(&app, b.site.as_deref().unwrap_or(""))? != Site::Live {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "This page shows Demo; Live trading is turned on from a page that shows Live.",
            ));
        }
        crate::proof::prove(
            &app,
            peer,
            &headers,
            crate::proof::action::KALSHI_LIVE_ON,
            crate::proof::Proof::new(b.password, b.key),
            "/api/kalshi/live",
        )
        .await?;
    }
    app.store().set_kalshi_live(&account, b.on, BY)?;
    forget_view(&app);
    let w = if b.on { "on" } else { "off" };
    app.log(
        "/api/kalshi/live",
        peer,
        &format!("Kalshi Live trading {w}"),
    );
    tell(
        &app,
        vec![format!("Kalshi Live trading turned {w} on the screen.")],
    );
    Ok(Json(json!({"saved": true, "live_on": b.on})))
}

pub async fn stop_cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(b): Json<SiteOnly>,
) -> Answer {
    app.require(&headers)?;
    let site = shown(&app, &b.site)?;
    if !app
        .store()
        .kalshi_stops(&["armed", "firing"])?
        .iter()
        .any(|s| s.id == id && s.site == site.dir())
    {
        return Ok(Json(json!({"ok": false})));
    }
    let take = || {
        app.store()
            .kalshi_stop_move(id, "armed", "cancelled", None, "taken away on the screen")
    };
    let mut done = take()?;
    if !done {
        // It is at a try this moment: right after it.
        let _turn = turn(&app, "a stop's Cancel").await?;
        done = take()?;
    }
    forget_view(&app);
    app.log(
        "/api/kalshi/stops/{id}/cancel",
        peer,
        if done { "cancelled" } else { "not armed" },
    );
    Ok(Json(json!({"ok": done})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisarmBody {
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    ids: Vec<i64>,
}

pub async fn stops_disarm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<DisarmBody>,
) -> Answer {
    app.require(&headers)?;
    if !b.confirm {
        let list = kalshi::stops::live_to_disarm(app.store()).map_err(ApiError::bad)?;
        let n = list.len();
        return Ok(Json(json!({
            "confirm": (n > 0).then(|| format!("Disarm {n} Live stop{}?", if n == 1 { "" } else { "s" })),
            "ids": list.iter().map(|x| x.0).collect::<Vec<_>>(),
            "stops": list.iter().map(|x| x.1.clone()).collect::<Vec<_>>(),
        })));
    }
    let trying = app
        .store()
        .kalshi_stops(&["armed", "firing"])?
        .iter()
        .any(|s| b.ids.contains(&s.id) && (s.status == "firing" || kalshi::stops::trying(s)));
    let _turn = if trying {
        turn(&app, "Disarm all").await.ok()
    } else {
        None
    };
    let d = kalshi::stops::disarm_live(app.store(), &b.ids, BY).map_err(ApiError::bad)?;
    forget_view(&app);
    app.log(
        "/api/kalshi/stops/disarm",
        peer,
        &format!(
            "{} Live stop(s) taken away, {} left",
            d.taken.len(),
            d.left.len()
        ),
    );
    let mut said = vec![];
    if !d.taken.is_empty() {
        said.push(format!(
            "taken away: {}; nothing watches those markets now",
            d.taken.join("; ")
        ));
    }
    if !d.left.is_empty() {
        said.push(format!("left armed: {}", d.left.join("; ")));
    }
    if !said.is_empty() {
        tell(
            &app,
            vec![format!(
                "Kalshi Live stops, Disarm all on the screen: {}.",
                said.join(". ")
            )],
        );
    }
    Ok(Json(
        json!({"disarmed": d.taken.len(), "taken": d.taken, "left": d.left}),
    ))
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let a: Arc<super::Inner<P, M>> = app.clone();
    tokio::spawn(async move {
        tell(
            &a,
            kalshi::stops::gap_after_restart(a.store(), chrono::Utc::now()),
        );
        let mut restarts = kalshi::stops::Restarts::default();
        loop {
            let b = a.clone();
            let ended = tokio::spawn(async move { watch(b).await }).await;
            eprintln!("kalshi: the stop watcher stopped ({ended:?}); starting it again");
            tell(&a, restarts.note(chrono::Utc::now()).into_iter().collect());
            tokio::time::sleep(STOPS_EVERY).await;
        }
    });
}

/// Builder defaults: the series lists are read again this often, inside the
/// hour they are kept for, each pass given this long.
const RENEW_EVERY: Duration = Duration::from_secs(50 * 60);
const RENEW_FOR: Duration = Duration::from_secs(300);

/// Reads Kalshi's series lists when the program starts and again before the
/// hour they are kept for runs out, so a search never waits for them.
pub fn warm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let a: Arc<super::Inner<P, M>> = app.clone();
    tokio::spawn(async move {
        loop {
            let b = a.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let root = b.root.clone();
                let site = kalshi::site_in_use(b.store());
                if !kalshi::is_set(&root, site) {
                    return;
                }
                let r = kalshi::pace::paced(&b.kalshi.pace, || {
                    kalshi::until(Instant::now() + RENEW_FOR, || {
                        kalshi::reader::open(&root, site)
                            .and_then(|c| kalshi::market::renew_series(&c))
                    })
                });
                kalshi::mark_refusals(&root, b.store());
                match r {
                    Ok(0) => {}
                    Ok(n) => eprintln!("kalshi: {n} categories' series not read again"),
                    Err(e) => eprintln!("kalshi: the series lists were not read again: {e}"),
                }
            })
            .await;
            tokio::time::sleep(RENEW_EVERY).await;
        }
    });
}

#[doc(hidden)]
pub async fn look_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
    site: Site,
) {
    look_at(a, site).await
}

async fn look_at<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
    site: Site,
) {
    use std::sync::atomic::Ordering;
    let now = chrono::Utc::now;
    let readings = a.kalshi.readings.clone();
    let forget = a.kalshi.forget_readings.clone();
    let failed;
    let _first = a.kalshi.pace.first();
    let trouble = match job_one(a, LOOK, move |root, st| {
        let mut r = readings.lock().unwrap_or_else(|p| p.into_inner());
        if forget.swap(false, Ordering::SeqCst) {
            r.forget();
        }
        let began = Instant::now();
        let l = kalshi::stops::look(root, st, site, &mut r, chrono::Utc::now());
        (began, l)
    })
    .await
    {
        Ok((began, l)) => {
            keep_again(a, site, began, &l);
            for s in &l.said {
                eprintln!("kalshi: {s}");
            }
            tell(a, l.tell);
            failed = l.failed;
            l.trouble
        }
        Err(e) => {
            a.kalshi.forget_readings.store(true, Ordering::SeqCst);
            all_again(a).remove(&site);
            failed = true;
            vec![e.1]
        }
    };
    if trouble.is_empty() {
        kalshi::stops::keep_looked(a.store(), site, now());
    }
    let lines = {
        let mut w = a.kalshi.watch.lock().unwrap_or_else(|p| p.into_inner());
        for t in w.unsaid(site, &trouble) {
            eprintln!("kalshi: stops not checked: {t}");
        }
        if failed {
            w.note_failed(site, &trouble, now())
        } else {
            w.note(site, &trouble, now())
        }
    };
    tell(a, lines);
}

fn all_again<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
) -> std::sync::MutexGuard<'_, HashMap<Site, (Instant, bool)>> {
    a.kalshi.again.lock().unwrap_or_else(|p| p.into_inner())
}

fn keep_again<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
    site: Site,
    began: Instant,
    l: &kalshi::stops::Looked,
) {
    let mut all = all_again(a);
    match l.again {
        Some(d) => all.insert(site, (began + d, l.selling)),
        None => all.remove(&site),
    };
}

/// One more try of a site's hit stops, in turn: a Preview, a Send or a Cancel that waits goes
/// before the next one.
async fn try_at<P: OrderPort + 'static, M: Messenger + Clone + 'static>(a: &App<P, M>, site: Site) {
    let readings = a.kalshi.readings.clone();
    let done = match turn(a, TRY).await {
        Ok(t) => {
            let pace = a.kalshi.pace.clone();
            job_in(a, TRY, t, move |root, st| {
                // Ends before the turn does, or the Preview that has it next would give way.
                let _first = pace.first_no_rest();
                let mut r = readings.lock().unwrap_or_else(|p| p.into_inner());
                let began = Instant::now();
                let l = kalshi::stops::try_again(root, st, site, &mut r, chrono::Utc::now());
                (began, l)
            })
            .await
        }
        Err(e) => Err(e),
    };
    match done {
        Ok((began, l)) => {
            keep_again(a, site, began, &l);
            if !l.tell.is_empty() {
                forget_view(a);
            }
            tell(a, l.tell);
        }
        // The regular look says why.
        Err(_) => {
            all_again(a).remove(&site);
        }
    }
}

/// The hit stops go on trying until the next regular look.
async fn try_until<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
    until: Instant,
) {
    loop {
        let next = all_again(a)
            .iter()
            .map(|(site, x)| (x.0, *site))
            .min_by_key(|x| x.0);
        let Some((at, site)) = next.filter(|x| x.0 < until) else {
            break;
        };
        tokio::time::sleep_until(at.into()).await;
        try_at(a, site).await;
    }
    tokio::time::sleep_until(until.into()).await;
}

#[doc(hidden)]
pub async fn try_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
    time: Duration,
) {
    try_until(a, Instant::now() + time).await
}

#[doc(hidden)]
pub async fn prices_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
    site: Site,
) {
    prices_at(a, site).await
}

async fn prices_at<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
    site: Site,
) {
    let waiting = kalshi::stops::prices_waiting(a.store(), chrono::Utc::now(), PRICE_FOR_SECS)
        .iter()
        .any(|s| s.site == site.dir());
    if !waiting || !kalshi::is_set(&a.root, site) {
        return;
    }
    let between = match a.kalshi.readings.try_lock() {
        Ok(r) => r.between(a.store()),
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().between(a.store()),
        Err(std::sync::TryLockError::WouldBlock) => true,
    };
    if between {
        return;
    }
    let (job, short) = times(a);
    let what = "a read of a stop's fills";
    let Ok(t) = turn_within(a, what, PRICE_TURN_FOR.min(short)).await else {
        return;
    };
    let read = move |root: &Path, st: &Store| {
        let now = chrono::Utc::now();
        Door::open(root, st, site)
            .map(|door| kalshi::stops::prices_later(&door, st, now, PRICE_FOR_SECS))
            .unwrap_or_default()
    };
    if let Ok(lines) = job_within(a, what, t, PRICE_READ_FOR.min(job), read).await {
        tell(a, lines);
    }
}

fn armed_sites<P: OrderPort + 'static, M: Messenger + Clone + 'static>(a: &App<P, M>) -> Vec<Site> {
    use std::sync::atomic::Ordering;
    let read = a
        .fault("kalshi stops read")
        .and_then(|_| a.store().kalshi_stops(&["armed", "firing"]));
    match read {
        Ok(s) => {
            a.kalshi.stops_unread.store(false, Ordering::SeqCst);
            [Site::Demo, Site::Live]
                .into_iter()
                .filter(|site| s.iter().any(|x| x.site == site.dir()))
                .collect()
        }
        Err(e) => {
            if !a.kalshi.stops_unread.swap(true, Ordering::SeqCst) {
                tell(
                    a,
                    vec![format!(
                        "Kalshi: the stops kept in this program's store could not be read ({e:#}); they are looked at again every ten seconds, and nothing is taken as no stop armed."
                    )],
                );
            }
            vec![Site::Demo, Site::Live]
        }
    }
}

async fn look_round<P: OrderPort + 'static, M: Messenger + Clone + 'static>(a: &App<P, M>) {
    let armed = armed_sites(a);
    for site in [Site::Demo, Site::Live] {
        if armed.contains(&site) {
            look_at(a, site).await;
        } else {
            let lines = a
                .kalshi
                .watch
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .note(site, &[], chrono::Utc::now());
            tell(a, lines);
        }
    }
}

#[doc(hidden)]
pub async fn look_round_for_tests<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    a: &App<P, M>,
) {
    look_round(a).await
}

async fn watch<P: OrderPort + 'static, M: Messenger + Clone + 'static>(a: App<P, M>) {
    let mut last_fills = Instant::now();
    // One that was hit when the program ended goes on at once.
    let hit = a.store().kalshi_stops(&["armed", "firing"]).is_ok_and(|s| {
        s.iter()
            .any(|s| s.status == "firing" || kalshi::stops::trying(s))
    });
    if hit {
        look_round(&a).await;
    }
    loop {
        let any = a
            .store()
            .kalshi_stops(&["armed", "firing"])
            .map_or(true, |s| !s.is_empty());
        let due = Instant::now() + STOPS_EVERY;
        a.kalshi.pace.look_due(any.then_some(due));
        try_until(&a, due).await;
        look_round(&a).await;
        // A hit stop's tries go before these reads, which wait two minutes for them at most.
        if all_again(&a).values().any(|x| x.1) && last_fills.elapsed() < FILLS_LATEST {
            continue;
        }
        for site in [Site::Demo, Site::Live] {
            prices_at(&a, site).await;
        }
        if last_fills.elapsed() >= FILLS_EVERY {
            last_fills = Instant::now();
            let working = a
                .store()
                .query_json(
                    "SELECT id FROM kalshi_orders WHERE site = 'live' AND kind = 'place' AND status IN ('resting', 'unknown', 'sending') LIMIT 1",
                    &[],
                )
                .map(|v| !v.is_empty())
                .unwrap_or(false);
            if working
                && kalshi::is_set(&a.root, Site::Live)
                && let Ok(lines) = job_one(&a, LIVE_FILLS, |root, st| {
                    let Ok(door) = Door::open(root, st, Site::Live) else {
                        return vec![];
                    };
                    let mut lines = door.settle_all().1;
                    if let Ok(r) = door.client().resting() {
                        door.refresh_rows(&r, chrono::Utc::now());
                    }
                    lines.extend(door.take_fills(ny_day().1).unwrap_or_default());
                    lines
                })
                .await
            {
                tell(&a, lines);
            }
        }
    }
}

#[derive(Deserialize)]
pub struct PricesQuery {
    #[serde(default)]
    tickers: String,
    #[serde(default)]
    perps: String,
}

fn tickers_of(s: &str) -> Vec<String> {
    s.split(',')
        .map(|t| t.trim().to_ascii_uppercase())
        .filter(|t| kalshi::market::ticker_ok(t))
        .take(200)
        .collect()
}

/// How often the stream looks for a price the feed heard: a builder default.
const PUSH_EVERY: Duration = Duration::from_millis(100);
const LOGIN_EVERY: Duration = Duration::from_secs(15);

/// Prices pushed as the feed hears them, for the markets named. The page's
/// two-second ask goes on beside it: it keeps the markets wanted and says
/// the site in use.
pub async fn stream<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<PricesQuery>,
) -> Result<axum::response::Response, ApiError> {
    use axum::http::HeaderValue;
    use axum::response::IntoResponse as _;
    use axum::response::sse::{Event, KeepAlive, Sse};

    app.require(&headers)?;
    let tickers = tickers_of(&q.tickers);
    let perps = tickers_of(&q.perps);
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let req_headers = headers.clone();
    tokio::spawn(async move {
        let mut login = tokio::time::interval(LOGIN_EVERY);
        login.tick().await;
        if !perps.is_empty() {
            app.kalshi.feed.want_perps(&perps);
        }
        let mut look = tokio::time::interval(PUSH_EVERY);
        let mut last = None;
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = login.tick() => {
                    if !app.logged_in(&req_headers) {
                        break;
                    }
                    if !perps.is_empty() {
                        app.kalshi.feed.want_perps(&perps);
                    }
                }
                _ = look.tick() => {
                    let seq = app.kalshi.feed.seq();
                    if last == Some(seq) {
                        continue;
                    }
                    last = Some(seq);
                    let mut v = app.kalshi.feed.snapshot(&tickers);
                    v["read_at"] = json!(chrono::Utc::now().to_rfc3339());
                    let ev = Event::default().event("prices").data(v.to_string());
                    if tx.send(Ok(ev)).await.is_err() {
                        break;
                    }
                    if !perps.is_empty() {
                        let mut p = app.kalshi.feed.perp_snapshot(&perps);
                        p["read_at"] = json!(chrono::Utc::now().to_rfc3339());
                        let ev = Event::default().event("perps").data(p.to_string());
                        if tx.send(Ok(ev)).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    });
    let mut res = Sse::new(super::newsfeed::SseRx(rx))
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(20))
                .text("keepalive"),
        )
        .into_response();
    res.headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(res)
}

pub async fn prices<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<PricesQuery>,
) -> Answer {
    app.require(&headers)?;
    let site = kalshi::site_in_use(app.store());
    let tickers = tickers_of(&q.tickers);
    let feed = &app.kalshi.feed;
    feed.viewed();
    feed.want(&tickers);
    if kalshi::is_set(&app.root, site) {
        feed.ensure(&app.root, site, false);
    }
    kalshi::mark_refusals(&app.root, app.store());
    let mut v = feed.snapshot(&tickers);
    v["site_in_use"] = json!(site.dir());
    v["read_at"] = json!(chrono::Utc::now().to_rfc3339());
    v["build"] = json!(super::BUILD);
    if let Some((job, since)) = app
        .kalshi
        .busy
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
    {
        v["busy"] = json!({"job": job, "secs": since.elapsed().as_secs()});
    }
    v["waiting"] = json!(*app.kalshi.waiting.lock().unwrap_or_else(|p| p.into_inner()));
    Ok(Json(v))
}

pub async fn money<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let r = job_one(&app, "the money history", |root, st| {
        let site = ready(root, st)?;
        let c = kalshi::Client::open(root, site)?;
        c.money_history().map(|h| (site, h))
    })
    .await?;
    let (site, rows) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!({
        "site": site.dir(),
        "rows": rows,
        "src": src(site, "GET /portfolio/deposits and /portfolio/withdrawals"),
    })))
}

pub async fn perps<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let r = job_one(&app, "a read of perps", |root, st| {
        let site = ready(root, st)?;
        kalshi::perps::view(&kalshi::Client::open(root, site)?)
    })
    .await?;
    Ok(Json(
        r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?,
    ))
}

pub async fn perps_market<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TickerQuery>,
) -> Answer {
    app.require(&headers)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    if !kalshi::market::ticker_ok(&t) {
        return Err(ApiError::bad("that is not a Kalshi ticker"));
    }
    let feed = &app.kalshi.feed;
    feed.perps_viewed();
    let in_use = kalshi::site_in_use(app.store());
    if kalshi::is_set(&app.root, in_use) {
        feed.ensure_perps(&app.root, in_use);
    }
    feed.want_perps(std::slice::from_ref(&t));
    feed.want_perp_book(&t);
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        Ok::<_, String>((site, kalshi::reader::perp_pick(root, site, &t)))
    })
    .await?;
    let (site, p) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    let mut v = p
        .market
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    let t = v["ticker"].as_str().unwrap_or("").to_string();
    v["site"] = json!(site.dir());
    v["src"] = json!(src(
        site,
        &format!("GET /margin/markets/{t} (funding from /margin/funding_rates/estimate)")
    ));
    v["read_at"] = json!(chrono::Utc::now().to_rfc3339());
    v["book"] = match p.book {
        Ok(mut b) => {
            b["src"] = json!(src(site, &format!("GET /margin/markets/{t}/orderbook")));
            b["read_at"] = v["read_at"].clone();
            b
        }
        Err(e) => failed(e),
    };
    v["trades"] = match p.trades {
        Ok(rows) => {
            app.kalshi.feed.seed_perp_trades(site, &t, rows.clone());
            json!({"rows": rows, "src": src(site, &format!("GET /margin/trades?ticker={t}"))})
        }
        Err(e) => failed(e),
    };
    v["funding_history"] = match p.funding {
        Ok(rows) => json!({"rows": rows,
            "src": src(site, &format!("GET /margin/funding_rates/historical?ticker={t} (the last week)"))}),
        Err(e) => failed(e),
    };
    v["day"] = match p.day {
        Ok(h) => {
            let candles: Vec<kalshi::chart::Candle> = h["candles"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|c| serde_json::from_value(c.clone()).ok())
                        .collect()
                })
                .unwrap_or_default();
            let now = chrono::Utc::now().timestamp();
            let mut d = kalshi::chart::day_of(&candles, Some(kalshi::chart::TRADES), now);
            let first = candles.iter().find(|c| c.t > now - 86_400).map(|c| c.open);
            if let (Some(f), Some(n)) = (first, v["price"].as_f64()) {
                d["change"] = json!(n - f);
                d["change_pct"] = json!(if f != 0.0 { (n - f) / f * 100.0 } else { 0.0 });
            }
            d["src"] = json!(src(
                site,
                &format!(
                    "GET /margin/markets/{t}/candlesticks (one-minute candles of the last 24 hours; the change is the price less the first candle's open)"
                )
            ));
            d
        }
        Err(e) => failed(e),
    };
    Ok(Json(v))
}

pub async fn perps_history<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<HistoryQuery>,
) -> Answer {
    app.require(&headers)?;
    let range = range_of(&q.range)?;
    let t = q.ticker.trim().to_ascii_uppercase();
    let r = job(&app, move |root, st| {
        let site = ready(root, st)?;
        kalshi::reader::open(root, site)?
            .perp_history(&t, range)
            .map(|v| (site, v))
    })
    .await?;
    let (site, mut v) = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    v["site"] = json!(site.dir());
    v["src"] = json!(src(
        site,
        &format!(
            "GET /margin/markets/{}/candlesticks",
            v["ticker"].as_str().unwrap_or("")
        )
    ));
    Ok(Json(v))
}

pub async fn perps_prices<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let site = kalshi::site_in_use(app.store());
    let feed = &app.kalshi.feed;
    feed.perps_viewed();
    if kalshi::is_set(&app.root, site) {
        feed.ensure_perps(&app.root, site);
    }
    if let Some((at, v)) = app
        .kalshi
        .perps_prices
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        && at.elapsed() < VIEW_EVERY
        && v["site"] == site.dir()
    {
        return Ok(Json(v.clone()));
    }
    let r = job(&app, |root, st| {
        let site = ready(root, st)?;
        kalshi::perps::prices(&kalshi::reader::open(root, site)?)
    })
    .await?;
    let v = r.map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, e))?;
    *app.kalshi
        .perps_prices
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), v.clone()));
    Ok(Json(v))
}
