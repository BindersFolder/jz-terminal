use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use engine::live_gateway::{self, Control};
use engine::{BookKey, OrderPort};
use host::Host;
use serde::Deserialize;
use serde_json::{Value, json};
use station_core::{Autonomy, Mode, Side, live_login};

use super::{Answer, ApiError, App, BY};
use alerts::Messenger;

pub const TICKET_HOLD: chrono::Duration = chrono::Duration::minutes(30);

pub type LiveUp<P, M> = (Arc<Host<P, M>>, Arc<BookKey>);

pub struct LiveSlot<P: OrderPort, M: Messenger + Clone> {
    pub up: Mutex<Option<LiveUp<P, M>>>,
    pub wanted_until: Mutex<Option<DateTime<Utc>>>,
    pub release: AtomicBool,
    pub control: Mutex<Option<Arc<dyn Control>>>,
    pub words: Mutex<String>,
    pub logging_in: AtomicBool,
    pub holds: AtomicBool,
    pub restart: AtomicBool,
    pub quiet_looks: AtomicU32,
    pub unasked: AtomicBool,
    pub ask_limit: Mutex<std::time::Duration>,
    pub stopping: AtomicBool,
    pub start_wait: Mutex<std::time::Duration>,
    pub stop_wait: Mutex<std::time::Duration>,
    pub blocked_said: Mutex<Option<String>>,
}

impl<P: OrderPort, M: Messenger + Clone> Default for LiveSlot<P, M> {
    fn default() -> Self {
        Self {
            up: Mutex::new(None),
            wanted_until: Mutex::new(None),
            release: AtomicBool::new(false),
            control: Mutex::new(None),
            words: Mutex::new(String::new()),
            logging_in: AtomicBool::new(false),
            holds: AtomicBool::new(false),
            restart: AtomicBool::new(false),
            quiet_looks: AtomicU32::new(0),
            unasked: AtomicBool::new(false),
            ask_limit: Mutex::new(live_gateway::ASK_LIMIT + std::time::Duration::from_secs(2)),
            stopping: AtomicBool::new(false),
            start_wait: Mutex::new(live_gateway::START_LIMIT + std::time::Duration::from_secs(5)),
            stop_wait: Mutex::new(live_gateway::STOP_LIMIT + std::time::Duration::from_secs(20)),
            blocked_said: Mutex::new(None),
        }
    }
}

impl<P: OrderPort, M: Messenger + Clone> LiveSlot<P, M> {
    pub fn set_control(&self, c: Arc<dyn Control>) {
        *self.control.lock().expect("live") = Some(c);
    }
    pub fn host(&self) -> Option<LiveUp<P, M>> {
        self.up.lock().expect("live").clone()
    }
    pub fn say(&self, w: &str) {
        *self.words.lock().expect("live") = w.to_string();
    }
}

fn fund_of(detail: &str) -> Option<&str> {
    detail.split_once(':').map(|x| x.0).filter(|x| {
        !x.is_empty()
            && x.len() <= 8
            && x.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.')
    })
}

fn live_differs<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &super::Inner<P, M>,
    rows: &std::collections::BTreeMap<String, engine::modes::ModeRow>,
) -> Vec<(String, String, String)> {
    let Some((lh, _)) = app.live.host() else {
        return vec![];
    };
    let mut out = vec![];
    for m in lh.engine.last_reconcile() {
        let Some(sym) = fund_of(&m) else { continue };
        for s in app
            .store()
            .strategies_in(Mode::Live, sym)
            .unwrap_or_default()
        {
            let halted = !app
                .store()
                .halts(Some(&s), Mode::Live)
                .unwrap_or_default()
                .is_empty();
            if !halted && engine::modes::live_autonomy_of(rows, &s) == Autonomy::Alerts {
                out.push((s, sym.to_string(), m.clone()));
            }
        }
    }
    out
}

pub fn state_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &super::Inner<P, M>,
) -> Value {
    let (rows, refused) = engine::modes::read(&app.root, app.store()).unwrap_or_default();
    let waiting = app.host.engine.waiting_switches().unwrap_or_default();
    let untaken: Vec<(String, String)> = app
        .store()
        .mode_switch_rows()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| !waiting.contains_key(&r.0))
        .map(|r| (r.0, r.1))
        .collect();
    let modes: Value = app
        .host
        .strategies()
        .iter()
        .map(|s| s.name().to_string())
        .chain(["me".to_string()])
        .map(|n| {
            let r = rows.get(&n);
            (
                n.clone(),
                json!({
                    "mode": engine::modes::mode_of(&rows, &n).as_str(),
                    "live_autonomy": engine::modes::live_autonomy_of(&rows, &n).as_str(),
                    "src": match (r, refused.iter().find(|b| b.0 == n)) {
                        (Some(r), _) => format!("table strategy_modes, row strategy={n} (set by {} at {})", r.set_by, r.set_at),
                        (None, Some((_, engine::modes::Why::Older))) => format!("table strategy_modes, row strategy={n} not taken: not the one last set (gateway/live_modes; an older store put back?): paper, live autonomy alerts until set again"),
                        (None, Some((_, engine::modes::Why::Unsigned))) => format!("table strategy_modes, row strategy={n} not taken: no program signature: paper, live autonomy alerts until set again"),
                        (None, None) => format!("No mode saved yet: paper, live autonomy alerts (no row for {n} in table strategy_modes)"),
                    },
                    "switching": waiting.get(&n).map(|w| switch_json(app, &n, w)).or_else(|| {
                        untaken.iter().find(|u| u.0 == n).map(|u| json!({
                            "to": u.1,
                            "not_taken": true,
                            "words": format!("A waiting switch to {} is in the store, but not as the program saved it (an older store put back, or written around it): it is not acted on", u.1),
                            "src": format!("table mode_switches, row strategy={n}: not taken (its signature or its mark in gateway/live_modes does not check)"),
                        }))
                    }),
                    "not_taken": refused.iter().any(|b| b.0 == n),
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    let gw = live_gateway::state(&app.root);
    let running = app.live.holds.load(Ordering::SeqCst);
    let up = app.live.host().is_some();
    let st = app.store();
    let books: Vec<Value> = st
        .books(Mode::Live)
        .unwrap_or_default()
        .into_iter()
        .map(|b| {
            let mine: Vec<(String, String, f64)> = st
                .all_positions(Mode::Live)
                .unwrap_or_default()
                .into_iter()
                .filter(|p| p.0 == b.strategy)
                .collect();
            let mut held: Vec<String> = mine.iter().map(|p| format!("{} {}", p.2, p.1)).collect();
            let options: Vec<String> = st
                .option_positions(&b.strategy, Mode::Live)
                .unwrap_or_default()
                .into_iter()
                .filter(|p| p.contracts.abs() > 1e-9)
                .map(|p| format!("{} {}", p.contracts, p.contract.local_symbol))
                .collect();
            let src = if options.is_empty() {
                format!(
                    "table books, row strategy={} mode=live; table positions",
                    b.strategy
                )
            } else {
                format!(
                    "table books, row strategy={} mode=live; tables positions and option_positions",
                    b.strategy
                )
            };
            held.extend(options);
            json!({"strategy": b.strategy, "money": b.money, "cash": b.cash, "positions": held,
                   "src": src})
        })
        .collect();
    let halts: Vec<Value> = st
        .halts(None, Mode::Live)
        .unwrap_or_default()
        .into_iter()
        .map(|h| {
            let symbol = fund_of(&h.detail).filter(|_| h.reason == "books_mismatch");
            json!({"strategy": h.strategy, "reason": h.reason, "detail": h.detail, "since": h.since, "symbol": symbol})
        })
        .collect();
    let differs: Vec<Value> = live_differs(app, &rows)
        .into_iter()
        .map(|(s, sym, m)| json!({"strategy": s, "symbol": sym, "detail": m, "alerts": true}))
        .collect();
    json!({
        "login_set": live_login::is_set(&app.root),
        "login": app.login_state("live_login"),
        "login_src": "gateway/live/ (owner only; shown only as set or not set)",
        "gateway": gw.as_ref().map(|g| g.0.clone()),
        "gateway_detail": gw.as_ref().map(|g| g.1.clone()),
        "gateway_src": "logs/live/gateway_state",
        "holds_login": running,
        "books": books,
        "halts": halts,
        "differs": differs,
        "logged_in": up,
        "words": app.live.words.lock().expect("live").clone(),
        "account": app.store().live_account().ok().flatten().map(|a| station_core::live::mask(&a.0)),
        "account_src": "table live_account (the live account first seen after login)",
        "modes": modes,
        "any_live": rows.values().any(|r| r.mode == Mode::Live),
        "marks_problem": engine::modes::marks_problem(&app.root, app.store()),
        "marks_src": "gateway/live_modes and gateway/live_modes.copy (each ends with its own sha256)",
        "preflight": live_login::preflight(&app.root).into_iter().map(|(ok, w)| json!({"ok": ok, "words": w})).collect::<Vec<_>>(),
        "preflight_src": "gateway/docker-compose.live.yml and gateway/live/ (names, owners and modes only; no docker call)",
        "unproven": live_login::UNPROVEN,
    })
}

pub async fn state<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(state_json(&app)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginBody {
    username: String,
    password: String,
}

pub async fn login<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<LoginBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    let Ok(Json(b)) = body else {
        return Err(ApiError::bad("the form takes a username and a password"));
    };
    app.locked("live_login")?;
    let user = b.username.trim();
    if !live_login::username_ok(user) || !live_login::password_ok(&b.password) {
        app.log("/api/live/login", peer, "refused: not a login's shape");
        return Err(ApiError::bad(
            "that is not an IBKR username and password's shape; nothing was kept",
        ));
    }
    let was = live_login::is_set(&app.root);
    if was {
        app.live.restart.store(true, Ordering::SeqCst);
    }
    app.change(
        "live_login",
        if was { "set" } else { "not set" },
        "set (kept in gateway/live/ for the live Gateway only)",
    )?;
    if live_login::set(&app.root, user, &b.password).is_err() {
        let _ = app.change(
            "live_login",
            "",
            "not kept: gateway/live/ could not be written",
        );
        return Err(ApiError::bad(
            "the login could not be kept (gateway/live/ could not be written); nothing changed",
        ));
    }
    if was {
        let _ =
            live_gateway::write_state(&app.root, "cleared", "a new login was typed on the screen");
    }
    app.log(
        "/api/live/login",
        peer,
        if was {
            "live login changed"
        } else {
            "live login set"
        },
    );
    Ok(Json(json!({"saved": true, "login_set": true})))
}

pub async fn release<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(_): Json<super::chat::Empty>,
) -> Answer {
    app.require(&headers)?;
    app.live.release.store(true, Ordering::SeqCst);
    let _ = live_gateway::set_released(&app.root);
    *app.live.wanted_until.lock().expect("live") = None;
    app.change("live_gateway", "", "release login now (you)")?;
    app.log("/api/live/release", peer, "release login now");
    Ok(Json(json!({"saved": true})))
}

pub async fn retry<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(_): Json<super::chat::Empty>,
) -> Answer {
    app.require(&headers)?;
    live_gateway::write_state(
        &app.root,
        "cleared",
        "Allow live login (you, on the screen)",
    )
    .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    app.change("live_gateway", "failed", "cleared: Allow live login (you)")?;
    app.log("/api/live/retry", peer, "Allow live login");
    Ok(Json(json!({"saved": true})))
}

pub async fn connect<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(_): Json<super::chat::Empty>,
) -> Answer {
    app.require(&headers)?;
    if !live_login::is_set(&app.root) {
        return Err(ApiError::bad("no live login is kept: set it on Strategies"));
    }
    *app.live.wanted_until.lock().expect("live") = Some(chrono::Utc::now() + TICKET_HOLD);
    app.live.release.store(false, Ordering::SeqCst);
    live_gateway::clear_released(&app.root);
    if live_gateway::may_start(&app.root).is_err() {
        live_gateway::write_state(&app.root, "cleared", "log in live (you, on the screen)")
            .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    }
    app.change("live_gateway", "", "log in live for 30 minutes (you)")?;
    app.log("/api/live/connect", peer, "log in live for 30 minutes");
    Ok(Json(json!({
        "saved": true,
        "words": "The live Gateway logs in within a minute: approve on your phone. It holds your IBKR login for 30 minutes or until you release it.",
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeBody {
    strategy: String,
    mode: String,
    #[serde(default)]
    confirm: Option<String>,
}

pub fn switch_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &super::Inner<P, M>,
    strategy: &str,
    w: &engine::modes::Waiting,
) -> Value {
    let from = engine::other(w.to);
    let h = app.host.engine.holding(strategy, from).unwrap_or_default();
    let selling = h.working.iter().any(|o| o.starts_with("MOO SELL"));
    let words = match (strategy == "me", h.positions.is_empty()) {
        (false, false) if selling => format!(
            "Switching to {} once its sale of {} fills and is read",
            w.to,
            h.shares()
        ),
        (false, false) => format!(
            "Switching to {} after it sells {} at the next open",
            w.to,
            h.shares()
        ),
        (true, false) => format!(
            "Switching to {} once you sell {} on the ticket ({} until then)",
            w.to,
            h.shares(),
            from
        ),
        (_, true) if !h.working.is_empty() => {
            format!("Switching to {} once its working order is done", w.to)
        }
        (_, true) => format!("Switching to {} at the next read-back", w.to),
    };
    let detail = (!w.why.is_empty() && w.why != h.words(from)).then(|| w.why.clone());
    json!({
        "to": w.to.as_str(),
        "words": words,
        "detail": detail,
        "set_at": w.set_at,
        "src": format!("table mode_switches, row strategy={strategy} (set by {} at {}); tables positions and orders, rows strategy={strategy} mode={from}", w.set_by, w.set_at),
    })
}

pub fn switch_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &super::Inner<P, M>,
    strategy: &str,
    to: Mode,
) -> Result<Vec<String>, ApiError> {
    let from = engine::other(to);
    let bot = strategy != "me";
    if let Some(w) = app
        .host
        .engine
        .waiting_switches()
        .unwrap_or_default()
        .remove(strategy)
    {
        if w.to == to {
            return Ok(vec![format!("{strategy} is already switching to {to}.")]);
        }
        let mut out = vec![format!(
            "This cancels its waiting switch to {}: {strategy} stays {to}.",
            w.to
        )];
        let selling: Vec<String> = app
            .store()
            .orders_with_status(to, store::WORKING)?
            .into_iter()
            .filter(|o| o.strategy == strategy && o.side == Side::Sell && o.order_type != "STP")
            .map(|o| format!("{} {}", o.shares, o.symbol))
            .collect();
        if !selling.is_empty() {
            out.push(format!(
                "Its sale of {} is already at IBKR and still goes at the open; its rules buy back at their next signal.",
                selling.join(", ")
            ));
        }
        return Ok(out);
    }
    let rows = app.host.engine.mode_rows().unwrap_or_default();
    let (_, refused) = engine::modes::read(&app.root, app.store()).unwrap_or_default();
    if engine::modes::mode_of(&rows, strategy) == to && refused.iter().any(|b| b.0 == strategy) {
        let h = app.host.engine.holding(strategy, from)?;
        let mut out = vec![format!(
            "{strategy} reads {to} already: its mode row was not taken (an older store put back, gateway/live_modes lost, or a new seal key). This writes it as {to} again, signed; nothing is sold."
        )];
        if !h.positions.is_empty() {
            out.push(format!(
                "Its {from} book still holds {}: only its exits run there (on alerts they are told), and the {from} logins go on until that book is empty. Set it {from} again instead to run it there, then switch it back to sell.",
                h.shares()
            ));
        }
        return Ok(out);
    }
    let h = app.host.engine.holding(strategy, from)?;
    let mut out = vec![];
    let start = match (to, bot) {
        (Mode::Live, true) => format!(
            "{strategy} goes live on alerts: it sends nothing until you set its live autonomy on Limits. Its live book starts at $0 (Limits)."
        ),
        (Mode::Live, false) => {
            "Your me book goes live on auto: your ticket's Send sends live orders, into its live book (it starts at $0; Limits).".to_string()
        }
        (Mode::Paper, _) => format!("{strategy} goes back to paper."),
    };
    if h.is_empty() && !app.host.engine.asks_broker_first(strategy, from)? {
        out.push(format!("Nothing held in its {from} book: at once. {start}"));
    } else if h.is_empty() {
        out.push(format!(
            "Its {from} book reads empty: it switches once a {from} read-back finds the broker agrees{}. {start}",
            if from == Mode::Live {
                " (now if the live Gateway is logged in, else at the next live login)"
            } else {
                " (now if the Gateway answers)"
            }
        ));
    } else if bot {
        let aut = match from {
            Mode::Paper => app
                .host
                .engine
                .settings_now()
                .autonomy_for(strategy, Mode::Paper),
            Mode::Live => engine::modes::live_autonomy_of(&rows, strategy),
        };
        out.push(format!(
            "It waits: its {from} book {}.",
            h.words(from).replacen(
                &format!("holds {} in {from}", h.shares()),
                &format!("holds {}", h.shares()),
                1
            )
        ));
        if !h.positions.is_empty() {
            out.push(format!(
                "At the next pre-open run (8:35 am) it sells all of it, market on open, in {}. Once that fill is read and the book is empty: {start}",
                if from == Mode::Live {
                    "your live account (a real sale)"
                } else {
                    "paper"
                }
            ));
        } else {
            out.push(format!("Once its working order is done and read: {start}"));
        }
        if aut != Autonomy::Auto {
            out.push(format!(
                "Your CONFIRM is that sale's YES: it goes although {from} autonomy is {}.",
                aut.as_str()
            ));
        }
        out.push("While it waits nothing else of its rules or instructions is sent, and hold the core does not hold this sale. Cancel stops the switch; a sale already sent still goes at the open.".to_string());
        if from == Mode::Live {
            out.push("That sale needs the 8:20 am live login (your phone). A missed fill keeps it waiting until you book it on Missed fill (LIVE).".to_string());
            out.push("Do not trade that fund in your IBKR app until the switch is done: a sale and a buy of your own that cancel out cannot be told from the book's shares.".to_string());
        }
    } else {
        out.push(format!(
            "It waits: your {from} me book {}. It stays {from} until you sell them yourself on the ticket; the program never sells them for you. Then: {start}",
            h.words(from).replacen(&format!("holds {} in {from}", h.shares()), &format!("holds {}", h.shares()), 1)
        ));
    }
    if to == Mode::Live {
        if bot {
            out.push("Live needs your IBKR phone approval each trading day at about 8:20 am and 15 minutes after the close (4:15 pm, 1:15 pm on an early close); stay out of your IBKR app then.".to_string());
            out.push("A missed morning tap: no live orders that day, exits included (stops at IBKR stay); Allow live login works until noon, and until you press it no later live login starts (you get a message when one is held back). A missed evening tap: Allow live login works until 11:30 pm; after that a fill of that day is not read: a book on auto is halted (one on alerts reported) until you book it on Missed fill (live).".to_string());
        } else {
            out.push("Your live ticket logs the live Gateway in when you use it (approve on your phone) and keeps it 30 minutes after your last use. A live order of yours still working after that is read only when you use the ticket or LOG IN LIVE again (a fill must be read on its day, or booked on Missed fill).".to_string());
        }
        out.push("Your own trades in your IBKR app in a fund this live book holds or orders halt it, exits too, until the books agree. What the account holds at the first live read-back is kept apart.".to_string());
    }
    Ok(out)
}

pub async fn set_mode<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<ModeBody>,
) -> Answer {
    app.require(&headers)?;
    let known = b.strategy == "me" || app.host.strategies().iter().any(|s| s.name() == b.strategy);
    if !known {
        return Err(ApiError::bad("a strategy: bot1, bot1_ai or me"));
    }
    let mode = match b.mode.as_str() {
        "paper" => Mode::Paper,
        "live" => Mode::Live,
        _ => return Err(ApiError::bad("mode: paper or live")),
    };
    if mode == Mode::Live && !live_login::is_set(&app.root) {
        return Ok(Json(json!({"saved": false, "need_login": true})));
    }
    let lines = switch_preview(&app, &b.strategy, mode)?;
    let token = station_core::version_id(&json!([b.strategy, mode.as_str(), lines]));
    let src = format!(
        "tables positions, orders and targets, rows strategy={}; table strategy_modes",
        b.strategy
    );
    match b.confirm.as_deref() {
        None => {
            return Ok(Json(json!({
                "saved": false, "preview": lines, "confirm": token, "src": src,
            })));
        }
        Some(t) if t != token => {
            return Ok(Json(json!({
                "saved": false, "changed": true, "preview": lines, "confirm": token, "src": src,
            })));
        }
        Some(_) => {}
    }
    let words = app
        .host
        .engine
        .request_mode(&b.strategy, mode, BY)
        .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    app.log("/api/strategies/mode", peer, &words);
    let waits = app
        .host
        .engine
        .waiting_switches()
        .unwrap_or_default()
        .contains_key(&b.strategy);
    let from = engine::other(mode);
    if waits && app.host.engine.holding(&b.strategy, from)?.is_empty() {
        let wait = std::time::Duration::from_secs(20);
        if from == app.host.engine.mode() {
            app.host
                .engine
                .read_back_for_screen(std::time::Duration::ZERO, wait)
                .await;
        } else if let Some((lh, _)) = app.live.host() {
            lh.engine
                .read_back_for_screen(std::time::Duration::ZERO, wait)
                .await;
        }
    }
    let words = match app.host.engine.waiting_switches() {
        Ok(w) if waits && !w.contains_key(&b.strategy) => format!(
            "{}: the broker agrees its {from} book is empty; it is {mode} now",
            b.strategy
        ),
        _ => words,
    };
    let switching = app
        .host
        .engine
        .waiting_switches()
        .unwrap_or_default()
        .get(&b.strategy)
        .map(|w| switch_json(&app, &b.strategy, w));
    Ok(Json(json!({
        "saved": true,
        "words": words,
        "preview": lines,
        "switching": switching,
        "src": src,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveSettingsBody {
    strategy: String,
    #[serde(default)]
    autonomy: Option<String>,
    #[serde(default)]
    money: Option<f64>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn set_live_settings<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<LiveSettingsBody>,
) -> Answer {
    app.require(&headers)?;
    let known = b.strategy == "me" || app.host.strategies().iter().any(|s| s.name() == b.strategy);
    if !known {
        return Err(ApiError::bad("a strategy: bot1, bot1_ai or me"));
    }
    if let Some(m) = b.money
        && let Some(book) = app.store().book(&b.strategy, Mode::Live)?
        && (!m.is_finite() || (book.money - m).abs() > 1e-9)
    {
        if crate::proof::Proof::none_given(&b.password, &b.key) {
            return Err(ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                "a live book's money: type your screen password again; nothing changed",
            ));
        }
        crate::reconcile::allowed(
            &app,
            peer,
            &headers,
            &crate::proof::action::limits_live_money(&b.strategy),
            Mode::Live,
            false,
            crate::proof::Proof::new(b.password.clone(), b.key.clone()),
            "/api/limits/live",
        )
        .await?;
    }
    let mut said = vec![];
    if let Some(a) = &b.autonomy {
        let a = match a.as_str() {
            "alerts" => Autonomy::Alerts,
            "auto" => Autonomy::Auto,
            "approve" => return Err(ApiError::bad("approve is coming: nothing reads a YES yet")),
            _ => return Err(ApiError::bad("autonomy: alerts or auto")),
        };
        let w = app
            .host
            .engine
            .set_live_autonomy(&b.strategy, a, BY)
            .map_err(|e| ApiError::bad(format!("{e:#}")))?;
        if !w.is_empty() {
            said.push(w);
        }
    }
    if let Some(m) = b.money {
        if app.store().book(&b.strategy, Mode::Live)?.is_none() {
            return Err(ApiError::bad(format!(
                "{} has no live book yet: it is made when it first goes live",
                b.strategy
            )));
        }
        let (old, new) = app
            .host
            .engine
            .set_live_book_money(&b.strategy, m, BY)
            .map_err(|e| ApiError::bad(format!("{e:#}")))?;
        said.push(format!("{} live money ${old:.2} to ${new:.2}", b.strategy));
    }
    app.log("/api/limits/live", peer, &said.join("; "));
    Ok(Json(json!({"saved": true, "changed": said})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelBody {
    strategy: String,
}

pub async fn cancel_switch<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<CancelBody>,
) -> Answer {
    app.require(&headers)?;
    let words = app
        .host
        .engine
        .cancel_switch(&b.strategy, BY)
        .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    app.log("/api/strategies/switch-cancel", peer, &words);
    Ok(Json(json!({"saved": true, "words": words})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnTradeBody {
    strategy: String,
    symbol: String,
}

pub async fn own_trade<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<OwnTradeBody>,
) -> Answer {
    app.require(&headers)?;
    let known = b.strategy == "me" || app.host.strategies().iter().any(|s| s.name() == b.strategy);
    if !known {
        return Err(ApiError::bad("a strategy: bot1, bot1_ai or me"));
    }
    let halts = app.store().halts(Some(&b.strategy), Mode::Live)?;
    let sym = b.symbol.trim().to_ascii_uppercase();
    let halted = halts
        .iter()
        .any(|h| h.reason == "books_mismatch" && fund_of(&h.detail) == Some(sym.as_str()));
    let (rows, _) = engine::modes::read(&app.root, app.store())?;
    let differs = live_differs(&app, &rows)
        .iter()
        .any(|d| d.0 == b.strategy && d.1 == sym);
    if !halted && !differs {
        return Err(ApiError::bad(format!(
            "{}'s live book is not halted or reported in {sym}: nothing to clear",
            b.strategy
        )));
    }
    let Some((h, _)) = app.live.host() else {
        return Err(ApiError::bad(
            "the live Gateway is not logged in: LOG IN LIVE first (Missed fill), approve on your phone, then tap again",
        ));
    };
    let words = h
        .engine
        .own_trade(&b.strategy, &b.symbol, BY)
        .await
        .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    app.log("/api/live/own-trade", peer, &words);
    Ok(Json(json!({"saved": true, "words": words})))
}
