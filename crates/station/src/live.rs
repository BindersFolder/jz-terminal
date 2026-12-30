use std::collections::BTreeSet;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::{DateTime, Utc};
use engine::OrderPort;
use engine::live_gateway::{self, Container, Control, stretch};
use host::Host;
use station_core::{Mode, Settings, live_login};
use store::Store;

use super::{LiveHost, Notifier, root};
use alerts::Messenger;

pub type Login<P, M> = Arc<
    dyn Fn(Arc<Host<P, M>>, M) -> Pin<Box<dyn Future<Output = Result<Host<P, M>, String>> + Send>>
        + Send
        + Sync,
>;

pub fn service_login() -> Login<engine::StartedPort, Notifier> {
    Arc::new(|paper, notifier| Box::pin(async move { log_in(&paper, &notifier).await }))
}

const LOGIN_WAIT: Duration = Duration::from_secs(420);

const QUIET_LOOKS: u32 = 3;

pub fn live_bots(
    rows: &std::collections::BTreeMap<String, engine::modes::ModeRow>,
    store: &Store,
) -> BTreeSet<String> {
    let mut v: BTreeSet<String> = rows
        .iter()
        .filter(|(n, r)| r.mode == Mode::Live && n.as_str() != "me")
        .map(|(n, _)| n.clone())
        .collect();
    for (s, _, _) in store.all_positions(Mode::Live).unwrap_or_default() {
        if s != "me" {
            v.insert(s);
        }
    }
    for o in store
        .orders_with_status(Mode::Live, &["working", "unknown"])
        .unwrap_or_default()
    {
        if o.strategy != "me" {
            v.insert(o.strategy);
        }
    }
    v
}

pub fn needs_stretch(
    bot: &str,
    rows: &std::collections::BTreeMap<String, engine::modes::ModeRow>,
    store: &Store,
    since: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    let held = store
        .positions(bot, Mode::Live)
        .is_ok_and(|p| !p.is_empty())
        || store
            .orders_with_status(Mode::Live, &["working", "unknown"])
            .unwrap_or_default()
            .iter()
            .any(|o| o.strategy == bot);
    if held {
        return true;
    }
    let set_at = rows
        .get(bot)
        .filter(|r| r.set_by.starts_with(engine::SWITCH_DONE_BY))
        .and_then(|r| DateTime::parse_from_rfc3339(&r.set_at).ok())
        .map(|t| t.with_timezone(&Utc));
    !matches!((since, set_at), (Some(since), Some(at)) if at >= since && at <= now)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Look {
    Wait(String),
    Done { first: bool },
    Fail(String),
}

pub fn login_look(r: &Result<String, String>, first_seen: Option<&str>) -> Look {
    use station_core::live::{is_live_id, mask};
    match r {
        Ok(a) if !is_live_id(a) => Fail(format!(
            "the live Gateway reports {}, not a live account",
            mask(a)
        )),
        Ok(a) => match first_seen {
            Some(f) if f != a => Fail(format!(
                "the login is for {}, not {} (the live account first seen)",
                mask(a),
                mask(f)
            )),
            Some(_) => Look::Done { first: false },
            None => Look::Done { first: true },
        },
        Err(e) if e.starts_with("account mismatch") && !e.contains("reports no account") => {
            Fail(e.chars().take(160).collect())
        }
        Err(e) => Look::Wait(e.chars().take(120).collect()),
    }
}
use Look::Fail;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Nothing,
    Start,
    Stop,
}

pub fn decide(needed: bool, released: bool, up: bool, running: Option<bool>) -> Act {
    if released || !needed {
        return if up || running == Some(true) {
            Act::Stop
        } else {
            Act::Nothing
        };
    }
    if up { Act::Nothing } else { Act::Start }
}

pub fn lost(up: bool, running: Option<bool>) -> bool {
    up && running == Some(false)
}

async fn ask_state<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &web::App<P, M>,
    control: &Arc<dyn Control>,
) -> anyhow::Result<Container> {
    let limit = *app.live.ask_limit.lock().expect("live");
    let c = control.clone();
    match tokio::time::timeout(limit, tokio::task::spawn_blocking(move || c.state())).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => Err(anyhow::anyhow!("the question to docker ended: {e}")),
        Err(_) => Err(anyhow::anyhow!(
            "docker gave no answer in {} s",
            limit.as_secs_f64()
        )),
    }
}

pub async fn minute<S>(
    first: &mut bool,
    s: &mut S,
    paper_runs: impl AsyncFnOnce(&mut S),
    look: impl AsyncFnOnce(bool),
    live_runs: impl AsyncFnOnce(&mut S),
) {
    paper_runs(s).await;
    look(*first).await;
    live_runs(s).await;
    *first = false;
}

pub async fn tick<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &web::App<P, M>,
    paper: &Arc<Host<P, M>>,
    notifier: &M,
    now: DateTime<Utc>,
    rt: &Path,
    first: bool,
    login: &Login<P, M>,
) {
    let rt = rt.to_path_buf();
    let store = paper.engine.store.clone();
    let _ = paper.engine.strategy_mode("me");
    let rows = paper.engine.mode_rows().unwrap_or_default();
    let bots = live_bots(&rows, &store);
    let since = live_gateway::stretch_start(now);
    let scheduled = bots
        .iter()
        .any(|b| needs_stretch(b, &rows, &store, since, now))
        && stretch(now).is_some_and(|key| {
            let done = |k: &str| {
                store
                    .host_state("host", Mode::Live, k)
                    .ok()
                    .flatten()
                    .is_some()
            };
            let read = key
                .strip_prefix("evening:")
                .is_some_and(|d| done(&format!("{}{d}", host::EVENING_READ)));
            !done(&format!("live:{key}")) && !read
        });
    let ticket = app
        .live
        .wanted_until
        .lock()
        .expect("live")
        .is_some_and(|t| t > now);
    if !scheduled && !ticket {
        app.live.release.store(false, Ordering::SeqCst);
        live_gateway::clear_released(&rt);
    } else if live_gateway::released(&rt) {
        app.live.release.store(true, Ordering::SeqCst);
    }
    let released = app.live.release.load(Ordering::SeqCst);
    let restart = app.live.restart.swap(false, Ordering::SeqCst);
    let up = app.live.host().is_some();
    let control = app.live.control.lock().expect("live").clone();
    let Some(control) = control else { return };
    let logging_in = app.live.logging_in.load(Ordering::SeqCst);
    if app.live.stopping.load(Ordering::SeqCst) {
        return;
    }
    let unasked = app.live.unasked.load(Ordering::SeqCst);
    let startup_look = (first || unasked)
        && !up
        && live_login::is_set(&rt)
        && live_gateway::state(&rt).is_some_and(|(w, _)| w == "ok");
    let stale_start =
        !logging_in && !up && live_gateway::state(&rt).is_some_and(|(w, _)| w == "started");
    let removing = live_gateway::removal_pending(&rt);
    let ask = startup_look
        || removing
        || !bots.is_empty()
        || ticket
        || up
        || released
        || restart
        || stale_start
        || unasked
        || app.live.holds.load(Ordering::SeqCst);
    let state = if ask {
        Some(ask_state(app, &control).await)
    } else {
        None
    };
    let wipe = !logging_in && matches!(state, Some(Ok(Container::Stopped)));
    if matches!(state, Some(Ok(Container::Absent))) {
        live_gateway::set_removal_pending(&rt, false);
    }
    let answer = state.map(|r| r.map(|c| c == Container::Running));
    if startup_look && let Some(answer) = &answer {
        if answer.is_ok() {
            app.live.unasked.store(false, Ordering::SeqCst);
        }
        match answer {
            Ok(true) => {
                app.live.holds.store(true, Ordering::SeqCst);
                let text = "The live Gateway was found running when the service started: it holds your IBKR login. It is stopped now unless a live run or your live ticket needs it.";
                app.live.say(text);
                let _ = notifier.send(text);
            }
            Ok(false) => {
                let _ = live_gateway::write_state(
                    &rt,
                    "released",
                    "not running when the service started",
                );
            }
            Err(e) => {
                if !app.live.unasked.swap(true, Ordering::SeqCst) {
                    let text = format!(
                        "The live Gateway could not be asked about when the service started ({e:#}): it may still hold your IBKR login. Asked again every minute until docker answers."
                    );
                    app.live.say(&text);
                    let _ = notifier.send(&text);
                }
            }
        }
    }
    let unasked = app.live.unasked.load(Ordering::SeqCst);
    let running = answer.and_then(|r| r.ok());
    app.live.holds.store(
        running == Some(true) || (running.is_none() && unasked),
        Ordering::SeqCst,
    );
    if stale_start {
        let text = "The service restarted while a live login was being waited for: the live Gateway is stopped and your IBKR login released. It is not tried again by itself: press \"Allow live login\" on Strategies.";
        let _ = live_gateway::write_state(&rt, "failed", "the service restarted during the login");
        app.live.say(text);
        let _ = notifier.send(text);
        if running == Some(true) || wipe {
            stop_off_loop(app, notifier, &rt, &control, None);
        }
        return;
    }
    if lost(up, running) {
        *app.live.up.lock().expect("live") = None;
        let text = "The live Gateway stopped while it was logged in: your own IBKR app or website may have taken the login. It is not started again by itself: press \"Allow live login\" on Strategies when you are done.";
        let _ = live_gateway::write_state(
            &rt,
            "failed",
            "pushed off: the live Gateway stopped while logged in",
        );
        app.live.say(text);
        let _ = notifier.send(text);
        if wipe {
            stop_off_loop(app, notifier, &rt, &control, None);
        }
        return;
    }
    if wipe {
        stop_off_loop(app, notifier, &rt, &control, None);
        return;
    }
    if removing
        && !up
        && running == Some(true)
        && !(scheduled || ticket)
        && live_gateway::may_start(&rt).is_err()
    {
        stop_off_loop(app, notifier, &rt, &control, None);
        return;
    }
    if let Some((lh, _)) = app.live.host() {
        let ping = match tokio::time::timeout(Duration::from_secs(30), lh.engine.link_ok()).await {
            Ok(p) => p,
            Err(_) => Err("no answer in 30 s".to_string()),
        };
        match ping {
            Ok(_) => app.live.quiet_looks.store(0, Ordering::SeqCst),
            Err(e) => {
                if app.live.quiet_looks.fetch_add(1, Ordering::SeqCst) + 1 == QUIET_LOOKS {
                    let text = format!(
                        "The live Gateway runs but has not answered for {QUIET_LOOKS} minutes ({e}). Your IBKR app may hold the login; live runs fail until it answers."
                    );
                    app.live.say(&text);
                    let _ = notifier.send(&text);
                }
            }
        }
    }
    let needed = scheduled || ticket;
    match decide(needed, released || restart, up, running) {
        Act::Nothing => {}
        Act::Stop => {
            *app.live.up.lock().expect("live") = None;
            let why = if restart {
                "a new login was typed"
            } else if released {
                "release login now"
            } else {
                "not needed now"
            };
            stop_off_loop(app, notifier, &rt, &control, Some((why, restart)));
        }
        Act::Start => {
            if logging_in {
                return;
            }
            if !live_login::is_set(&rt) {
                app.live
                    .say("no live login kept: type it on the live setup form");
                return;
            }
            if let Err(why) = live_gateway::may_start(&rt) {
                app.live.say(&why);
                let what = match stretch(now) {
                    Some(k) if scheduled => k,
                    _ => "your live ticket".to_string(),
                };
                let fresh = app.live.blocked_said.lock().expect("live").as_deref() != Some(&what);
                if fresh {
                    *app.live.blocked_said.lock().expect("live") = Some(what.clone());
                    let _ = notifier.send(&format!(
                        "The live login for {what} did not start: an earlier one did not succeed. Nothing runs live until you press Allow live login on Strategies. ({why})"
                    ));
                }
                if running == Some(true) {
                    stop_off_loop(app, notifier, &rt, &control, None);
                }
                return;
            }
            let attach =
                running == Some(true) && live_gateway::state(&rt).is_some_and(|(w, _)| w == "ok");
            if attach {
                app.live
                    .say("attaching to the live Gateway that is running");
            } else {
                let _ = live_gateway::write_state(&rt, "started", "");
                app.live.say("starting: approve on your phone if IBKR asks");
            }
            app.live.holds.store(true, Ordering::SeqCst);
            app.live.logging_in.store(true, Ordering::SeqCst);
            app.live.quiet_looks.store(0, Ordering::SeqCst);
            let app = app.clone();
            let paper = paper.clone();
            let notifier = notifier.clone();
            let control = control.clone();
            let login = login.clone();
            tokio::spawn(async move {
                let app2 = app.clone();
                async move {
                if !attach {
                    let wait = *app.live.start_wait.lock().expect("live");
                    let c = control.clone();
                    if let Err(e) = off_loop(wait, move || c.start()).await {
                        let text = format!(
                            "Live Gateway not started: {e:#}. It is not tried again by itself."
                        );
                        let _ = live_gateway::write_state(&rt, "failed", &format!("{e:#}"));
                        app.live.say(&text);
                        let _ = notifier.send(&text);
                        if stop_now(&app, &rt, &control).await.is_ok() {
                            app.live.holds.store(false, Ordering::SeqCst);
                        }
                        return;
                    }
                }
                let r = login(paper, notifier.clone()).await;
                match r {
                    Ok(h) => {
                        let me = match h.engine.claim("me") {
                            Ok(k) => Arc::new(k),
                            Err(e) => {
                                app.live.say(&format!("live side not ready: {e:#}"));
                                return;
                            }
                        };
                        let acct = h
                            .engine
                            .link_ok()
                            .await
                            .map(|a| station_core::live::mask(&a))
                            .unwrap_or_default();
                        let _ = live_gateway::write_state(&rt, "ok", &acct);
                        app.live
                            .say(&format!("logged in ({acct}): holds your IBKR login"));
                        *app.live.up.lock().expect("live") = Some((Arc::new(h), me));
                    }
                    Err(_) if app.live.release.load(Ordering::SeqCst) => {
                        if stop_now(&app, &rt, &control).await.is_ok() {
                            app.live.holds.store(false, Ordering::SeqCst);
                        }
                        let _ = live_gateway::write_state(
                            &rt,
                            "released",
                            "release login now (during the login)",
                        );
                        app.live.say("released: the IBKR login is yours again");
                    }
                    Err(why) => {
                        if stop_now(&app, &rt, &control).await.is_ok() {
                            app.live.holds.store(false, Ordering::SeqCst);
                        }
                        let _ = live_gateway::write_state(&rt, "failed", &why);
                        let text = format!(
                            "Live Gateway login did not succeed ({why}). It is not tried again by itself: press \"Allow live login\" on Strategies when ready."
                        );
                        app.live.say(&text);
                        let _ = notifier.send(&text);
                    }
                }
                }
                .await;
                app2.live.logging_in.store(false, Ordering::SeqCst);
            });
        }
    }
}

async fn off_loop<T: Send + 'static>(
    limit: Duration,
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    match tokio::time::timeout(limit, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => Err(anyhow::anyhow!("the docker command ended: {e}")),
        Err(_) => Err(anyhow::anyhow!(
            "docker gave no answer in {} s",
            limit.as_secs_f64()
        )),
    }
}

async fn stop_now<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &web::App<P, M>,
    rt: &Path,
    control: &Arc<dyn Control>,
) -> anyhow::Result<()> {
    let wait = *app.live.stop_wait.lock().expect("live");
    let c = control.clone();
    let r = off_loop(wait, move || c.stop()).await;
    live_gateway::set_removal_pending(rt, r.is_err());
    r
}

fn stop_off_loop<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &web::App<P, M>,
    notifier: &M,
    rt: &Path,
    control: &Arc<dyn Control>,
    why: Option<(&'static str, bool)>,
) {
    app.live.stopping.store(true, Ordering::SeqCst);
    let (app, notifier, rt, control) = (
        app.clone(),
        notifier.clone(),
        rt.to_path_buf(),
        control.clone(),
    );
    tokio::spawn(async move {
        match stop_now(&app, &rt, &control).await {
            Ok(()) => {
                app.live.holds.store(false, Ordering::SeqCst);
                if let Some((why, restart)) = why {
                    let _ = live_gateway::write_state(&rt, "released", why);
                    app.live.say(if restart {
                        "released for the new login: it logs in with it when a live run or your live ticket needs it"
                    } else {
                        "released: the IBKR login is yours again"
                    });
                }
            }
            Err(e) => {
                let text = format!(
                    "Could not stop the live Gateway ({e:#}): it may still hold your IBKR login. Tried again at the next look."
                );
                let again = *app.live.words.lock().expect("live") == text;
                app.live.say(&text);
                if !again {
                    let _ = notifier.send(&text);
                }
            }
        }
        app.live.stopping.store(false, Ordering::SeqCst);
    });
}

async fn log_in(paper: &Arc<LiveHost>, notifier: &Notifier) -> Result<LiveHost, String> {
    let rt = root();
    let settings = Settings::load(&rt).map_err(|e| format!("settings: {e:#}"))?;
    let engine = engine::start_live(
        &settings,
        paper.engine.store.clone(),
        notifier.clone(),
        engine::Client::Service,
    )
    .map_err(|e| format!("live engine: {e:#}"))?;
    let deadline = tokio::time::Instant::now() + LOGIN_WAIT;
    let mut last = String::from("no answer");
    loop {
        if tokio::time::Instant::now() >= deadline {
            return Err(format!("no login within 7 minutes ({last})"));
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
        let r = engine.link_ok().await;
        let first = paper
            .engine
            .store
            .live_account()
            .ok()
            .flatten()
            .map(|f| f.0);
        match login_look(&r, first.as_deref()) {
            Look::Wait(why) => last = why,
            Look::Fail(why) => return Err(why),
            Look::Done { first } => {
                if first && let Ok(a) = &r {
                    let _ = paper.engine.store.first_live_account(a);
                }
                break;
            }
        }
    }
    let strategies = host::bot1_strategies(&settings).map_err(|e| format!("{e:#}"))?;
    host::Host::new(
        settings,
        Arc::new(engine),
        strategies,
        notifier.clone(),
        Arc::new(Utc::now),
    )
    .map_err(|e| format!("live host: {e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_paper_never_starts_the_live_gateway() {
        for rel in [false, true] {
            assert_eq!(decide(false, rel, false, None), Act::Nothing);
        }
    }

    #[test]
    fn live_needs_its_stretch_or_a_ticket_and_a_release_wins() {
        assert_eq!(decide(true, false, false, Some(false)), Act::Start);
        assert_eq!(decide(false, false, false, Some(false)), Act::Nothing);
        assert_eq!(decide(false, false, true, Some(true)), Act::Stop);
        assert_eq!(decide(true, true, true, Some(true)), Act::Stop);
        assert_eq!(decide(true, true, false, Some(false)), Act::Nothing);
        assert_eq!(decide(true, false, true, Some(true)), Act::Nothing);
    }

    #[test]
    fn a_wrong_account_ends_the_login_at_once() {
        assert_eq!(
            login_look(&Ok("U1234567".into()), None),
            Look::Done { first: true }
        );
        assert_eq!(
            login_look(&Ok("U1234567".into()), Some("U1234567")),
            Look::Done { first: false }
        );
        assert!(matches!(
            login_look(&Ok("U7654321".into()), Some("U1234567")),
            Look::Fail(_)
        ));
        assert!(matches!(
            login_look(&Ok("DU1234567".into()), None),
            Look::Fail(_)
        ));
        assert!(matches!(
            login_look(
                &Err("account mismatch: connected account U1…567 is not U7…321".into()),
                None
            ),
            Look::Fail(_)
        ));
        assert!(matches!(
            login_look(&Err("not connected: reconnecting".into()), None),
            Look::Wait(_)
        ));
        assert!(matches!(
            login_look(
                &Err("account mismatch: the Gateway reports no account".into()),
                None
            ),
            Look::Wait(_)
        ));
        if let Look::Fail(w) = login_look(&Ok("U7654321".into()), Some("U1234567")) {
            assert!(!w.contains("U7654321") && !w.contains("U1234567"), "{w}");
        }
    }

    #[test]
    fn only_bots_need_the_scheduled_login_and_a_left_behind_live_position_counts() {
        use station_core::Autonomy;
        let store = Store::open_in_memory().unwrap();
        let row = |m: Mode| engine::modes::ModeRow {
            mode: m,
            live_autonomy: Autonomy::Alerts,
            set_by: "t".into(),
            set_at: "t".into(),
        };
        let mut rows = std::collections::BTreeMap::new();
        rows.insert("me".to_string(), row(Mode::Live));
        assert!(live_bots(&rows, &store).is_empty());
        rows.insert("bot1".to_string(), row(Mode::Live));
        assert_eq!(live_bots(&rows, &store).len(), 1);
        rows.insert("bot1".to_string(), row(Mode::Paper));
        assert!(live_bots(&rows, &store).is_empty());
        let mut m = std::collections::BTreeMap::new();
        m.insert("bot1_ai".to_string(), 1000.0);
        store.seed_books(Mode::Live, &m).unwrap();
        store
            .insert_order(&store::NewOrder {
                strategy: "bot1_ai".into(),
                mode: Mode::Live,
                version: "v".into(),
                order_ref: "seed".into(),
                parent_ref: None,
                session_day: "2026-11-25".into(),
                symbol: "GLDM".into(),
                side: station_core::Side::Buy,
                shares: 3.0,
                order_type: "MOO".into(),
                limit_price: None,
                stop_price: None,
                est_price: 72.0,
            })
            .unwrap();
        store
            .record_fill(&store::Fill {
                mode: Mode::Live,
                order_ref: "seed".into(),
                exec_id: "e1".into(),
                symbol: "GLDM".into(),
                side: station_core::Side::Buy,
                shares: 3.0,
                price: 72.0,
                commission: 1.0,
                filled_at: "2026-11-25T14:30:00Z".into(),
            })
            .unwrap();
        assert_eq!(
            live_bots(&rows, &store).into_iter().collect::<Vec<_>>(),
            vec!["bot1_ai".to_string()]
        );
    }

    #[test]
    fn only_a_switch_that_took_effect_inside_a_stretch_skips_it() {
        let store = Store::open_in_memory().unwrap();
        let since = ny(30, 8, 20);
        let now = ny(30, 9, 50);
        let row = |by: &str, at: DateTime<Utc>| engine::modes::ModeRow {
            mode: Mode::Live,
            live_autonomy: station_core::Autonomy::Alerts,
            set_by: by.into(),
            set_at: at.to_rfc3339(),
        };
        let mut rows = std::collections::BTreeMap::new();
        rows.insert(
            "bot1".to_string(),
            row("the switch Jeszie (screen) confirmed at x", ny(30, 9, 46)),
        );
        assert!(!needs_stretch("bot1", &rows, &store, Some(since), now));
        assert!(needs_stretch(
            "bot1",
            &rows,
            &store,
            Some(ny(30, 16, 15)),
            ny(30, 16, 20)
        ));
        rows.insert("bot1".to_string(), row("Jeszie (screen)", ny(30, 9, 46)));
        assert!(needs_stretch("bot1", &rows, &store, Some(since), now));
        rows.insert(
            "bot1".to_string(),
            row("the switch Jeszie (screen) confirmed at x", ny(27, 9, 46)),
        );
        assert!(needs_stretch("bot1", &rows, &store, Some(since), now));
    }

    #[tokio::test]
    async fn the_evening_stretch_lets_go_once_its_fills_are_read() {
        let w = world("evening");
        w.set_login();
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Live, "test")
            .unwrap();
        let t = ny(30, 16, 20);
        *w.live_now.lock().unwrap() = Some(t);
        w.tick(t, true).await;
        assert!(w.app.live.host().is_some());
        w.tick(t + chrono::Duration::minutes(5), false).await;
        assert!(w.app.live.host().is_some());
        assert_eq!(w.docker.count("stop"), 0);
        let (lh, _) = w.app.live.host().unwrap();
        let r = lh
            .evening(chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap())
            .await;
        let read = format!("{}2026-11-30", host::EVENING_READ);
        assert!(
            w.paper
                .engine
                .store
                .host_state("host", Mode::Live, &read)
                .unwrap()
                .is_some(),
            "written by the run: {r:?}"
        );
        assert!(
            w.paper
                .engine
                .store
                .host_state("host", Mode::Live, "live:evening:2026-11-30")
                .unwrap()
                .is_none(),
            "the run itself is not done"
        );
        drop(lh);
        w.tick(t + chrono::Duration::minutes(10), false).await;
        assert!(w.app.live.host().is_none());
        assert_eq!(w.docker.count("stop"), 1);
        assert_eq!(w.state(), "released");
        w.tick(t + chrono::Duration::minutes(15), false).await;
        assert_eq!(w.docker.count("start"), 1);
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Paper, "test")
            .unwrap();
    }

    #[test]
    fn lost_means_up_and_the_container_gone() {
        assert!(lost(true, Some(false)));
        assert!(!lost(true, Some(true)));
        assert!(!lost(false, Some(false)));
        assert!(!lost(true, None));
    }

    use alerts::FakeMessenger;
    use broker::{
        BrokerError, BrokerExecution, BrokerPosition, BrokerResult, Change, OpenOrder, OrderSpec,
        Placed, Preview,
    };
    use engine::live_gateway::Control;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct FakeDocker {
        running: Mutex<bool>,
        calls: Mutex<Vec<&'static str>>,
        slow: Mutex<Option<Duration>>,
        fail: Mutex<Option<String>>,
        stopped: Mutex<bool>,
        slow_start: Mutex<Option<Duration>>,
        slow_stop: Mutex<Option<Duration>>,
        stop_fails: Mutex<bool>,
    }
    impl FakeDocker {
        fn count(&self, what: &str) -> usize {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|c| **c == what)
                .count()
        }
    }
    impl Control for FakeDocker {
        fn state(&self) -> anyhow::Result<Container> {
            self.calls.lock().unwrap().push("running");
            let slow = *self.slow.lock().unwrap();
            if let Some(d) = slow {
                std::thread::sleep(d);
            }
            if let Some(e) = self.fail.lock().unwrap().clone() {
                anyhow::bail!("docker ps failed: {e}");
            }
            Ok(if *self.running.lock().unwrap() {
                Container::Running
            } else if *self.stopped.lock().unwrap() {
                Container::Stopped
            } else {
                Container::Absent
            })
        }
        fn start(&self) -> anyhow::Result<()> {
            self.calls.lock().unwrap().push("start");
            let slow = *self.slow_start.lock().unwrap();
            if let Some(d) = slow {
                std::thread::sleep(d);
            }
            *self.running.lock().unwrap() = true;
            Ok(())
        }
        fn stop(&self) -> anyhow::Result<()> {
            self.calls.lock().unwrap().push("stop");
            let slow = *self.slow_stop.lock().unwrap();
            if let Some(d) = slow {
                std::thread::sleep(d);
            }
            if *self.stop_fails.lock().unwrap() {
                anyhow::bail!("docker rm failed: daemon busy");
            }
            *self.running.lock().unwrap() = false;
            *self.stopped.lock().unwrap() = false;
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakePort {
        account: Mutex<Option<String>>,
        silent: std::sync::atomic::AtomicBool,
        placed: Mutex<Vec<OrderSpec>>,
    }
    impl OrderPort for FakePort {
        async fn account(&self) -> BrokerResult<String> {
            if self.silent.load(Ordering::SeqCst) {
                return Err(BrokerError::Timeout("no answer".into()));
            }
            Ok(self
                .account
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| "DU0000001".into()))
        }
        async fn preview_order(&self, _: &OrderSpec) -> BrokerResult<Preview> {
            Err(BrokerError::Broker("no preview here".into()))
        }
        async fn place_order(&self, spec: &OrderSpec) -> BrokerResult<Placed> {
            self.placed.lock().unwrap().push(spec.clone());
            Err(BrokerError::Broker("no orders here".into()))
        }
        async fn cancel_order(&self, _: i32) -> BrokerResult<String> {
            Err(BrokerError::Broker("no orders here".into()))
        }
        async fn modify_order(&self, _: &Change) -> BrokerResult<Placed> {
            Err(BrokerError::Broker("no orders here".into()))
        }
        async fn open_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
            Ok(vec![])
        }
        async fn completed_orders(&self) -> BrokerResult<Vec<OpenOrder>> {
            Ok(vec![])
        }
        async fn executions(&self) -> BrokerResult<Vec<BrokerExecution>> {
            Ok(vec![])
        }
        async fn positions(&self) -> BrokerResult<Vec<BrokerPosition>> {
            Ok(vec![])
        }
        async fn daily_bars(&self, _: &str, d: u32) -> BrokerResult<Vec<station_core::Bar>> {
            match broker::days_refusal(d) {
                Some(e) => Err(e),
                None => Ok(vec![]),
            }
        }
        async fn adjusted_daily_bars(
            &self,
            _: &str,
            span: broker::BarSpan,
        ) -> BrokerResult<Vec<station_core::Bar>> {
            match broker::span_refusal(span) {
                Some(e) => Err(e),
                None => Ok(vec![]),
            }
        }
    }

    type P = Arc<FakePort>;
    type M = Arc<FakeMessenger>;

    struct Loop {
        dir: std::path::PathBuf,
        app: web::App<P, M>,
        paper: Arc<Host<P, M>>,
        msgs: M,
        docker: Arc<FakeDocker>,
        live_port: P,
        logins: Arc<AtomicUsize>,
        login: Login<P, M>,
        live_now: Arc<Mutex<Option<DateTime<Utc>>>>,
    }

    impl Drop for Loop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn start_service(dir: &std::path::Path, store: Arc<Store>, docker: Arc<FakeDocker>) -> Loop {
        let settings = Settings::load(dir).unwrap();
        let msgs: M = Arc::new(FakeMessenger::new(1));
        let port: P = Arc::new(FakePort::default());
        let clock: engine::Clock = Arc::new(Utc::now);
        let engine = engine::Engine::new(
            &settings,
            &settings.live_switch(),
            store.clone(),
            port,
            msgs.clone(),
            clock.clone(),
        )
        .unwrap();
        let strategies = host::bot1_strategies(&settings).unwrap();
        let paper = Arc::new(
            Host::new(settings, Arc::new(engine), strategies, msgs.clone(), clock).unwrap(),
        );
        let me = paper.engine.claim("me").unwrap();
        let app = web::app(paper.clone(), me, "https://terminal.example.ts.net").unwrap();
        app.live.set_control(docker.clone());
        let live_port: P = Arc::new(FakePort::default());
        *live_port.account.lock().unwrap() = Some("U7654321".into());
        let logins = Arc::new(AtomicUsize::new(0));
        let live_now: Arc<Mutex<Option<DateTime<Utc>>>> = Arc::default();
        let (lp, n, root, ln) = (
            live_port.clone(),
            logins.clone(),
            dir.to_path_buf(),
            live_now.clone(),
        );
        let login: Login<P, M> = Arc::new(move |paper: Arc<Host<P, M>>, m: M| {
            let (lp, n, root, ln) = (lp.clone(), n.clone(), root.clone(), ln.clone());
            Box::pin(async move {
                n.fetch_add(1, Ordering::SeqCst);
                let settings = Settings::load(&root).map_err(|e| format!("{e:#}"))?;
                let clock: engine::Clock =
                    Arc::new(move || ln.lock().unwrap().unwrap_or_else(Utc::now));
                let e = engine::Engine::new(
                    &settings,
                    &station_core::LiveSwitch {
                        mode: Mode::Live,
                        mismatch: None,
                    },
                    paper.engine.store.clone(),
                    lp,
                    m.clone(),
                    clock.clone(),
                )
                .map_err(|e| format!("{e:#}"))?;
                let strategies = host::bot1_strategies(&settings).map_err(|e| format!("{e:#}"))?;
                Host::new(settings, Arc::new(e), strategies, m, clock).map_err(|e| format!("{e:#}"))
            }) as Pin<Box<dyn Future<Output = Result<Host<P, M>, String>> + Send>>
        });
        Loop {
            dir: dir.to_path_buf(),
            app,
            paper,
            msgs,
            docker,
            live_port,
            logins,
            login,
            live_now,
        }
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ts-live-loop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("config")).unwrap();
        let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for f in ["system.yaml", "research.yaml", "tested.yaml"] {
            std::fs::copy(project.join("config").join(f), dir.join("config").join(f)).unwrap();
        }
        std::fs::write(
            dir.join("config/exclusions.yaml"),
            "items:\n  - {name: \"Companies I keep out\", tickers: [MSFT], \"on\": true}\n",
        )
        .unwrap();
        dir
    }

    fn world(name: &str) -> Loop {
        let dir = folder(name);
        start_service(
            &dir,
            Arc::new(Store::open_in_memory().unwrap()),
            Arc::default(),
        )
    }

    fn ny(day: u32, h: u32, m: u32) -> DateTime<Utc> {
        engine::calendar::ny_time(
            chrono::NaiveDate::from_ymd_opt(2026, 11, day).unwrap(),
            h,
            m,
        )
    }

    impl Loop {
        async fn tick(&self, now: DateTime<Utc>, first: bool) {
            let asked = self.docker.count("running");
            self.look(now, first).await;
            assert!(
                self.docker.count("running") <= asked + 1,
                "a look asked docker more than once: {:?}",
                self.docker.calls
            );
            self.settle().await;
        }
        async fn look(&self, now: DateTime<Utc>, first: bool) {
            tick(
                &self.app,
                &self.paper,
                &self.msgs,
                now,
                &self.dir,
                first,
                &self.login,
            )
            .await;
        }
        async fn settle(&self) {
            for _ in 0..500 {
                if !self.app.live.logging_in.load(Ordering::SeqCst)
                    && !self.app.live.stopping.load(Ordering::SeqCst)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        fn state(&self) -> String {
            live_gateway::state(&self.dir)
                .map(|s| s.0)
                .unwrap_or_default()
        }
        fn said(&self, what: &str) -> bool {
            self.msgs.sent().iter().any(|m| m.contains(what))
        }
        fn set_login(&self) {
            live_login::set(&self.dir, "someone_x", "a pass word 1").unwrap();
        }
    }

    #[tokio::test]
    async fn all_paper_never_asks_docker_or_logs_in() {
        let w = world("paper");
        for (i, t) in [
            ny(30, 8, 20),
            ny(30, 8, 40),
            ny(30, 9, 30),
            ny(30, 16, 20),
            ny(28, 12, 0),
        ]
        .into_iter()
        .enumerate()
        {
            w.tick(t, i == 0).await;
        }
        assert!(
            w.docker.calls.lock().unwrap().is_empty(),
            "{:?}",
            w.docker.calls
        );
        assert_eq!(w.logins.load(Ordering::SeqCst), 0);
        assert!(w.app.live.host().is_none());
    }

    #[tokio::test]
    async fn a_live_bot_logs_in_once_in_its_stretch_and_is_released_when_its_run_is_done() {
        let w = world("stretch");
        w.set_login();
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Live, "test")
            .unwrap();
        let t = ny(30, 8, 25);
        w.tick(t, true).await;
        assert_eq!(w.docker.count("start"), 1);
        assert_eq!(w.logins.load(Ordering::SeqCst), 1);
        assert_eq!(w.state(), "ok");
        let (lh, _) = w.app.live.host().expect("the live host is up");
        assert_eq!(lh.engine.mode(), Mode::Live);
        assert!(w.app.live.holds.load(Ordering::SeqCst));
        w.tick(t + chrono::Duration::minutes(1), false).await;
        w.tick(t + chrono::Duration::minutes(2), false).await;
        assert_eq!(w.docker.count("start"), 1, "never a second start while up");
        let key = stretch(t).unwrap();
        w.paper
            .engine
            .store
            .set_host_state("host", Mode::Live, &format!("live:{key}"), "done")
            .unwrap();
        w.tick(t + chrono::Duration::minutes(3), false).await;
        assert_eq!(w.docker.count("stop"), 1);
        assert!(w.app.live.host().is_none());
        assert_eq!(w.state(), "released");
        assert!(
            !w.app.live.holds.load(Ordering::SeqCst),
            "the top bar says login free"
        );
        assert!(w.live_port.placed.lock().unwrap().is_empty());
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Paper, "test")
            .unwrap();
    }

    #[tokio::test]
    async fn a_gateway_pushed_off_is_noticed_and_not_started_again_by_itself() {
        let w = world("pushed");
        w.set_login();
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Live, "test")
            .unwrap();
        let t = ny(30, 8, 25);
        w.tick(t, true).await;
        assert!(w.app.live.host().is_some());
        *w.docker.running.lock().unwrap() = false;
        *w.docker.stopped.lock().unwrap() = true;
        w.tick(t + chrono::Duration::minutes(1), false).await;
        assert!(w.app.live.host().is_none());
        assert_eq!(w.state(), "failed");
        assert_eq!(w.docker.count("stop"), 1, "{:?}", w.docker.calls);
        assert!(!*w.docker.stopped.lock().unwrap());
        assert!(
            w.said("stopped while it was logged in"),
            "{:?}",
            w.msgs.sent()
        );
        for m in 2..6 {
            w.tick(t + chrono::Duration::minutes(m), false).await;
        }
        assert_eq!(w.docker.count("start"), 1, "never started again by itself");
        assert_eq!(w.logins.load(Ordering::SeqCst), 1);
        let held = |w: &Loop| {
            w.msgs
                .sent()
                .iter()
                .filter(|m| m.contains("did not start: an earlier one did not succeed"))
                .count()
        };
        assert_eq!(held(&w), 1, "{:?}", w.msgs.sent());
        w.tick(ny(30, 16, 20), false).await;
        w.tick(ny(30, 16, 21), false).await;
        assert_eq!(held(&w), 2);
        assert_eq!(w.docker.count("start"), 1);
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Paper, "test")
            .unwrap();
    }

    #[tokio::test]
    async fn a_failed_removal_is_tried_again_after_a_restart() {
        let dir = folder("removal");
        let store = Arc::new(Store::open_in_memory().unwrap());
        let docker: Arc<FakeDocker> = Arc::default();
        {
            let w = start_service(&dir, store.clone(), docker.clone());
            w.set_login();
            w.paper
                .engine
                .set_strategy_mode("bot1", Mode::Live, "test")
                .unwrap();
            let t = ny(30, 8, 25);
            w.tick(t, true).await;
            *docker.running.lock().unwrap() = false;
            *docker.stopped.lock().unwrap() = true;
            *docker.stop_fails.lock().unwrap() = true;
            w.tick(t + chrono::Duration::minutes(1), false).await;
            assert_eq!(w.state(), "failed");
            assert!(live_gateway::removal_pending(&dir));
            w.tick(t + chrono::Duration::minutes(2), false).await;
            assert_eq!(docker.count("stop"), 2, "tried again at the next look");
            w.paper
                .engine
                .set_strategy_mode("bot1", Mode::Paper, "test")
                .unwrap();
            std::mem::forget(w);
        }
        *docker.stop_fails.lock().unwrap() = false;
        let w = start_service(&dir, store, docker.clone());
        w.tick(ny(30, 13, 0), true).await;
        assert_eq!(docker.count("stop"), 3, "{:?}", docker.calls);
        assert!(!*docker.stopped.lock().unwrap(), "removed");
        assert!(!live_gateway::removal_pending(&dir));
        assert_eq!(w.state(), "failed", "the block stays");
        let asked = docker.count("running");
        w.tick(ny(30, 13, 1), false).await;
        assert_eq!(docker.count("running"), asked);
    }

    #[tokio::test]
    async fn a_silent_live_gateway_is_said_once_after_three_looks() {
        let w = world("quiet");
        w.set_login();
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Live, "test")
            .unwrap();
        let t = ny(30, 8, 25);
        w.tick(t, true).await;
        w.live_port.silent.store(true, Ordering::SeqCst);
        for m in 1..7 {
            w.tick(t + chrono::Duration::minutes(m), false).await;
        }
        let n = w
            .msgs
            .sent()
            .iter()
            .filter(|m| m.contains("has not answered"))
            .count();
        assert_eq!(n, 1, "{:?}", w.msgs.sent());
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Paper, "test")
            .unwrap();
    }

    #[tokio::test]
    async fn a_release_survives_a_restart_until_cleared() {
        let dir = folder("release");
        let store = Arc::new(Store::open_in_memory().unwrap());
        let docker: Arc<FakeDocker> = Arc::default();
        {
            let w = start_service(&dir, store.clone(), docker.clone());
            w.set_login();
            w.paper
                .engine
                .set_strategy_mode("bot1", Mode::Live, "test")
                .unwrap();
            live_gateway::set_released(&dir).unwrap();
            std::mem::forget(w);
        }
        let w = start_service(&dir, store, docker);
        let t = ny(30, 8, 25);
        for m in 0..3 {
            w.tick(t + chrono::Duration::minutes(m), m == 0).await;
        }
        assert_eq!(
            w.docker.count("start"),
            0,
            "released: not started in this stretch"
        );
        assert!(live_gateway::released(&dir));
        w.tick(ny(30, 12, 5), false).await;
        assert!(!live_gateway::released(&dir));
        w.tick(ny(30, 16, 20), false).await;
        assert_eq!(w.docker.count("start"), 1);
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Paper, "test")
            .unwrap();
    }

    #[tokio::test]
    async fn a_live_gateway_left_running_by_a_restart_is_found_said_and_released() {
        let dir = folder("found");
        let store = Arc::new(Store::open_in_memory().unwrap());
        let docker: Arc<FakeDocker> = Arc::default();
        {
            let w = start_service(&dir, store.clone(), docker.clone());
            w.set_login();
            w.paper
                .engine
                .set_strategy_mode("me", Mode::Live, "test")
                .unwrap();
            live_gateway::write_state(&dir, "ok", "U7…321").unwrap();
            *docker.running.lock().unwrap() = true;
            std::mem::forget(w);
        }
        let w = start_service(&dir, store, docker);
        w.tick(ny(28, 12, 0), true).await;
        assert!(
            w.said("found running when the service started"),
            "{:?}",
            w.msgs.sent()
        );
        assert_eq!(w.docker.count("stop"), 1, "{:?}", w.docker.calls);
        assert!(!*w.docker.running.lock().unwrap());
        assert_eq!(w.state(), "released");
        assert!(!w.app.live.holds.load(Ordering::SeqCst));
        assert_eq!(w.docker.count("start"), 0);
        let asked = w.docker.calls.lock().unwrap().len();
        w.tick(ny(28, 12, 1), false).await;
        assert_eq!(w.docker.calls.lock().unwrap().len(), asked);
        w.paper
            .engine
            .set_strategy_mode("me", Mode::Paper, "test")
            .unwrap();
    }

    #[tokio::test]
    async fn a_slow_or_broken_docker_at_start_never_holds_the_paper_runs() {
        let dir = folder("slow-docker");
        let docker: Arc<FakeDocker> = Arc::default();
        let w = start_service(
            &dir,
            Arc::new(Store::open_in_memory().unwrap()),
            docker.clone(),
        );
        w.set_login();
        w.paper
            .engine
            .set_strategy_mode("me", Mode::Live, "test")
            .unwrap();
        live_gateway::write_state(&dir, "ok", "U7…321").unwrap();
        *docker.running.lock().unwrap() = true;
        *docker.slow.lock().unwrap() = Some(Duration::from_secs(1));
        *w.app.live.ask_limit.lock().unwrap() = Duration::from_millis(200);
        let unasked = "could not be asked about when the service started";
        let said_unasked = || w.msgs.sent().iter().filter(|m| m.contains(unasked)).count();
        let mut first = true;
        let mut done: Vec<String> = vec![];
        let firsts = Mutex::new(vec![]);
        let t = std::time::Instant::now();
        minute(
            &mut first,
            &mut done,
            async |d| d.push("paper runs".into()),
            async |f| {
                firsts.lock().unwrap().push(f);
                w.tick(ny(28, 12, 0), f).await;
            },
            async |d| d.push("live runs".into()),
        )
        .await;
        assert!(
            t.elapsed() < Duration::from_millis(900),
            "{:?}",
            t.elapsed()
        );
        assert_eq!(done, ["paper runs", "live runs"]);
        assert_eq!(said_unasked(), 1, "{:?}", w.msgs.sent());
        assert!(
            w.app.live.holds.load(Ordering::SeqCst),
            "not called free while docker has not answered"
        );
        assert_eq!(docker.count("stop"), 0);
        *docker.slow.lock().unwrap() = None;
        *docker.fail.lock().unwrap() = Some("Cannot connect to the Docker daemon".into());
        let asked = docker.count("running");
        minute(
            &mut first,
            &mut done,
            async |d| d.push("paper runs".into()),
            async |f| {
                firsts.lock().unwrap().push(f);
                w.tick(ny(28, 12, 1), f).await;
            },
            async |_| {},
        )
        .await;
        assert!(docker.count("running") > asked);
        assert_eq!(said_unasked(), 1);
        *docker.fail.lock().unwrap() = None;
        minute(
            &mut first,
            &mut done,
            async |_| {},
            async |f| {
                firsts.lock().unwrap().push(f);
                w.tick(ny(28, 12, 2), f).await;
            },
            async |_| {},
        )
        .await;
        assert!(w.said("found running when the service started"));
        assert_eq!(docker.count("stop"), 1);
        assert!(!w.app.live.holds.load(Ordering::SeqCst));
        assert_eq!(*firsts.lock().unwrap(), [true, false, false]);
        w.paper
            .engine
            .set_strategy_mode("me", Mode::Paper, "test")
            .unwrap();
    }

    #[tokio::test]
    async fn a_left_behind_live_book_keeps_its_logins_until_it_is_empty() {
        let w = world("left");
        w.set_login();
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Live, "test")
            .unwrap();
        let st = &w.paper.engine.store;
        {
            let (r, side) = ("seed-l", station_core::Side::Buy);
            st.insert_order(&store::NewOrder {
                strategy: "bot1".into(),
                mode: Mode::Live,
                version: "v".into(),
                order_ref: r.into(),
                parent_ref: None,
                session_day: "2026-11-25".into(),
                symbol: "GLDM".into(),
                side,
                shares: 69.0,
                order_type: "MOO".into(),
                limit_price: None,
                stop_price: None,
                est_price: 72.0,
            })
            .unwrap();
            st.record_fill(&store::Fill {
                mode: Mode::Live,
                order_ref: r.into(),
                exec_id: format!("{r}-x"),
                symbol: "GLDM".into(),
                side,
                shares: 69.0,
                price: 72.0,
                commission: 1.0,
                filled_at: "2026-11-25T14:30:00Z".into(),
            })
            .unwrap();
        }
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Paper, "test")
            .unwrap();
        w.tick(ny(30, 8, 25), true).await;
        assert_eq!(
            w.docker.count("start"),
            1,
            "the left-behind book needs its stretch"
        );
        assert!(w.live_port.placed.lock().unwrap().is_empty());
        st.insert_order(&store::NewOrder {
            strategy: "bot1".into(),
            mode: Mode::Live,
            version: "v".into(),
            order_ref: "sold".into(),
            parent_ref: None,
            session_day: "2026-11-30".into(),
            symbol: "GLDM".into(),
            side: station_core::Side::Sell,
            shares: 69.0,
            order_type: "MOO".into(),
            limit_price: None,
            stop_price: None,
            est_price: 72.0,
        })
        .unwrap();
        st.record_fill(&store::Fill {
            mode: Mode::Live,
            order_ref: "sold".into(),
            exec_id: "sold-x".into(),
            symbol: "GLDM".into(),
            side: station_core::Side::Sell,
            shares: 69.0,
            price: 72.5,
            commission: 1.0,
            filled_at: "2026-11-30T14:30:00Z".into(),
        })
        .unwrap();
        w.tick(ny(30, 9, 50), false).await;
        assert_eq!(w.docker.count("stop"), 1, "not needed any more: released");
        w.tick(ny(30, 16, 20), false).await;
        let tuesday =
            engine::calendar::ny_time(chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 8, 25);
        w.tick(tuesday, false).await;
        assert_eq!(w.docker.count("start"), 1, "no login for an empty book");
        assert!(w.live_port.placed.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_slow_docker_start_or_stop_never_holds_the_loop() {
        let w = world("slow-start");
        w.set_login();
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Live, "test")
            .unwrap();
        *w.docker.slow_start.lock().unwrap() = Some(Duration::from_millis(600));
        *w.app.live.start_wait.lock().unwrap() = Duration::from_millis(200);
        let t = ny(30, 8, 25);
        let clock = std::time::Instant::now();
        w.look(t, true).await;
        assert!(
            clock.elapsed() < Duration::from_millis(150),
            "{:?}",
            clock.elapsed()
        );
        assert!(
            w.app.live.holds.load(Ordering::SeqCst),
            "not called free while it starts"
        );
        w.settle().await;
        assert_eq!(w.state(), "failed");
        assert!(
            w.said("Live Gateway not started: docker gave no answer"),
            "{:?}",
            w.msgs.sent()
        );
        assert_eq!(
            w.docker.count("stop"),
            1,
            "a start cut off is stopped: {:?}",
            w.docker.calls
        );
        assert!(!w.app.live.holds.load(Ordering::SeqCst));
        assert_eq!(w.logins.load(Ordering::SeqCst), 0);
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(*w.docker.running.lock().unwrap());
        w.tick(t + chrono::Duration::minutes(1), false).await;
        assert_eq!(w.docker.count("start"), 1, "never tried again by itself");
        assert_eq!(w.docker.count("stop"), 2);
        assert!(!*w.docker.running.lock().unwrap());
        *w.docker.slow_start.lock().unwrap() = None;
        live_gateway::write_state(&w.dir, "cleared", "test").unwrap();
        w.tick(t + chrono::Duration::minutes(2), false).await;
        assert!(w.app.live.host().is_some());
        *w.docker.slow_stop.lock().unwrap() = Some(Duration::from_millis(600));
        let key = stretch(t).unwrap();
        w.paper
            .engine
            .store
            .set_host_state("host", Mode::Live, &format!("live:{key}"), "done")
            .unwrap();
        let clock = std::time::Instant::now();
        w.look(t + chrono::Duration::minutes(3), false).await;
        assert!(
            clock.elapsed() < Duration::from_millis(150),
            "{:?}",
            clock.elapsed()
        );
        assert!(w.app.live.stopping.load(Ordering::SeqCst));
        let asked = w.docker.count("running");
        w.look(t + chrono::Duration::minutes(4), false).await;
        assert_eq!(
            w.docker.count("running"),
            asked,
            "no question while a stop runs"
        );
        w.settle().await;
        assert_eq!(w.docker.count("stop"), 3);
        assert_eq!(w.state(), "released");
        assert!(!w.app.live.holds.load(Ordering::SeqCst));
        w.paper
            .engine
            .set_strategy_mode("bot1", Mode::Paper, "test")
            .unwrap();
    }
}
