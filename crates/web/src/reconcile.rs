use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use engine::OrderPort;
use host::Host;
use serde::Deserialize;
use serde_json::{Value, json};
use station_core::{Mode, Side};
use store::{CashHow, CashReason, CashRule};

use crate::proof::{Proof, action, prove};
use crate::{Answer, ApiError, App, BY};

const PREVIEW_FOR: Duration = Duration::from_secs(600);

fn side_of(account: &str) -> Result<Mode, ApiError> {
    match account {
        "paper" => Ok(Mode::Paper),
        "live" => Ok(Mode::Live),
        _ => Err(ApiError::bad("account: paper or live")),
    }
}

fn host_for<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
) -> Result<Arc<Host<P, M>>, ApiError> {
    if app.host.engine.mode() == mode {
        return Ok(app.host.clone());
    }
    match (mode, app.live.host()) {
        (Mode::Live, Some((h, _))) => Ok(h),
        (Mode::Live, None) => Err(ApiError::bad(
            "the live Gateway is not logged in: LOG IN LIVE first (Missed fill), approve on your phone, then try again; nothing was read or changed",
        )),
        _ => Err(ApiError::bad("no paper engine runs here")),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn allowed<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    peer: SocketAddr,
    headers: &HeaderMap,
    action: &str,
    mode: Mode,
    confirm: bool,
    proof: Proof,
    path: &str,
) -> Result<(), ApiError> {
    match mode {
        Mode::Live => match prove(app, peer, headers, action, proof, path).await {
            Err(e) if e.0 == StatusCode::FORBIDDEN && e.1 == "wrong password" => {
                let wrong = app.tries.lock().expect("tries").count();
                let left = crate::auth::FREE_TRIES.saturating_sub(wrong);
                Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    match left {
                        0 => "wrong password; no tries left: the password is locked for a while; nothing changed".to_string(),
                        1 => "wrong password, 1 try left; nothing changed".to_string(),
                        n => format!("wrong password, {n} tries left; nothing changed"),
                    },
                ))
            }
            Err(e) if e.0 == StatusCode::FORBIDDEN && e.1.starts_with("the key was not taken") => {
                Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    format!("{}; nothing changed", e.1),
                ))
            }
            r => r,
        },
        Mode::Paper if confirm => Ok(()),
        Mode::Paper => Err(ApiError::bad("confirm it first; nothing changed")),
    }
}

fn live_order_closed(mode: Mode) -> Result<(), ApiError> {
    match mode {
        Mode::Live => Err(ApiError::bad(engine::reconcile::LIVE_ORDER_CLOSED)),
        Mode::Paper => Ok(()),
    }
}

fn engine_err(e: anyhow::Error) -> ApiError {
    ApiError::bad(format!("{e:#}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookBody {
    account: String,
    symbol: String,
}

pub async fn look<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(b): Json<LookBody>,
) -> Answer {
    app.require(&headers)?;
    let mode = side_of(&b.account)?;
    let h = host_for(&app, mode)?;
    let l = h
        .engine
        .reconcile_look(&b.symbol)
        .await
        .map_err(engine_err)?;
    let m = mode.as_str();
    let books: Vec<Value> = l
        .books
        .iter()
        .map(|(s, n, a)| {
            json!({
                "strategy": s, "shares": n, "avg_price": a,
                "src": format!("table positions, row strategy={s} mode={m} symbol={}", l.symbol),
            })
        })
        .collect();
    let proposal: BTreeMap<String, f64> = l.proposal.iter().cloned().collect();
    Ok(Json(json!({
        "account": m,
        "symbol": l.symbol,
        "read_at": l.read_at,
        "account_holds": l.account,
        "own": l.own,
        "own_src": "table live_baseline (your own shares, kept apart since the first live read-back)",
        "broker": l.broker,
        "broker_src": format!("the broker's {m} account, positions read at {}", l.read_at),
        "books": books,
        "books_total": l.books_total,
        "difference": l.books_total - l.broker,
        "proposal": proposal,
        "blocked": l.blocked,
        "last_close": l.last_close.as_ref().map(|(d, c)| json!({"date": d, "close": c, "src": format!("table bars, row symbol={} date={d}", l.symbol)})),
        "halted": l.halted,
        "other_kinds": l.other_kinds,
        "real_money": mode == Mode::Live,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BooksBody {
    account: String,
    symbol: String,
    shares: BTreeMap<String, f64>,
    #[serde(default)]
    price: Option<f64>,
    #[serde(default)]
    cash: Option<String>,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn books<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<BooksBody>,
) -> Answer {
    app.require(&headers)?;
    let mode = side_of(&b.account)?;
    let cash = match b.cash.as_deref().unwrap_or("none") {
        "none" => CashRule::Unchanged,
        "value" => CashRule::ByValue,
        "money" => CashRule::ToMoney,
        _ => return Err(ApiError::bad("cash: none, value or money")),
    };
    if b.price.is_some_and(|p| !p.is_finite() || p <= 0.0) {
        return Err(ApiError::bad("price: above $0"));
    }
    let h = host_for(&app, mode)?;
    h.engine
        .reconcile_match_open(&b.symbol)
        .await
        .map_err(engine_err)?;
    allowed(
        &app,
        peer,
        &headers,
        &action::reconcile("books", &b.symbol.to_ascii_uppercase()),
        mode,
        b.confirm,
        Proof::new(b.password, b.key),
        "/api/reconcile/books",
    )
    .await?;
    let words = h
        .engine
        .books_follow_broker(&b.symbol, &b.shares, b.price, cash, BY)
        .await
        .map_err(engine_err)?;
    app.log("/api/reconcile/books", peer, &words);
    Ok(Json(json!({"saved": true, "words": words})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UndoBody {
    account: String,
    strategy: String,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn undo<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<UndoBody>,
) -> Answer {
    app.require(&headers)?;
    let mode = side_of(&b.account)?;
    let h = host_for(&app, mode)?;
    allowed(
        &app,
        peer,
        &headers,
        &action::reconcile("undo", &b.strategy),
        mode,
        b.confirm,
        Proof::new(b.password, b.key),
        "/api/reconcile/undo",
    )
    .await?;
    let words = h
        .engine
        .undo_adjustment(&b.strategy, BY)
        .await
        .map_err(engine_err)?;
    app.log("/api/reconcile/undo", peer, &words);
    Ok(Json(json!({"saved": true, "words": words})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderPreviewBody {
    account: String,
    symbol: String,
}

fn preview_key(mode: Mode, preview_id: &str) -> String {
    format!("reconcile|{}|{preview_id}", mode.as_str())
}

pub async fn order_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(b): Json<OrderPreviewBody>,
) -> Answer {
    app.require(&headers)?;
    let mode = side_of(&b.account)?;
    live_order_closed(mode)?;
    let h = host_for(&app, mode)?;
    let p = h
        .engine
        .reconcile_order_preview(&b.symbol)
        .await
        .map_err(engine_err)?;
    app.previews
        .lock()
        .expect("previews")
        .insert(preview_key(mode, &p.preview_id), Instant::now());
    let side = p.side.as_str();
    let words = format!(
        "{side} {} {} at about ${:.2} ({}), a limit of ${:.2} for the day: about ${:.2} {}, costs about ${:.2}{}. The books do not change: the broker's account moves to what they hold ({}).",
        p.shares,
        p.symbol,
        p.est_price,
        p.price_src,
        p.limit,
        p.value,
        if p.side == Side::Buy {
            "spent"
        } else {
            "brought in"
        },
        p.cost,
        p.commission
            .map(|c| format!(", IBKR's commission ${c:.2}"))
            .unwrap_or_default(),
        p.books
    );
    Ok(Json(json!({
        "account": mode.as_str(),
        "symbol": p.symbol,
        "side": side,
        "shares": p.shares,
        "est_price": p.est_price,
        "price_src": p.price_src,
        "limit": p.limit,
        "value": p.value,
        "cost": p.cost,
        "commission": p.commission,
        "books": p.books,
        "broker": p.broker,
        "notices": p.notices,
        "words": words,
        "preview_id": p.preview_id,
        "real_money": mode == Mode::Live,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderSendBody {
    account: String,
    symbol: String,
    side: String,
    shares: u32,
    #[serde(default)]
    preview_id: Option<String>,
    #[serde(default)]
    limit: Option<f64>,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn order_send<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<OrderSendBody>,
) -> Answer {
    app.require(&headers)?;
    let mode = side_of(&b.account)?;
    live_order_closed(mode)?;
    let side = match b.side.as_str() {
        "BUY" => Side::Buy,
        "SELL" => Side::Sell,
        _ => return Err(ApiError::bad("side: BUY or SELL")),
    };
    let (Some(id), Some(limit)) = (b.preview_id.as_deref(), b.limit) else {
        return Err(ApiError::bad(
            "Preview this order first (Send names the preview it was shown); nothing sent",
        ));
    };
    let key = preview_key(mode, id);
    let fresh = app
        .previews
        .lock()
        .expect("previews")
        .get(&key)
        .is_some_and(|t| t.elapsed() < PREVIEW_FOR);
    if !fresh {
        return Err(ApiError::bad(
            "Preview this order first (a preview counts for ten minutes); nothing sent",
        ));
    }
    let h = host_for(&app, mode)?;
    allowed(
        &app,
        peer,
        &headers,
        &action::reconcile("order", &b.symbol.to_ascii_uppercase()),
        mode,
        b.confirm,
        Proof::new(b.password, b.key),
        "/api/reconcile/order/send",
    )
    .await?;
    app.previews.lock().expect("previews").remove(&key);
    let words = h
        .engine
        .reconcile_order_send(&b.symbol, id, side, b.shares, limit, BY)
        .await
        .map_err(engine_err)?;
    app.log("/api/reconcile/order/send", peer, &words);
    let warn = words.starts_with("AN ORDER");
    Ok(Json(json!({"saved": true, "words": words, "warn": warn})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CashBody {
    account: String,
    strategy: String,
    how: String,
    amount: f64,
    reason: String,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn cash<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<CashBody>,
) -> Answer {
    app.require(&headers)?;
    let mode = side_of(&b.account)?;
    let how = match b.how.as_str() {
        "add" => CashHow::Add,
        "take" => CashHow::Take,
        "set" => CashHow::Set,
        _ => return Err(ApiError::bad("how: add, take or set")),
    };
    let reason = CashReason::parse(&b.reason)
        .ok_or_else(|| ApiError::bad("reason: deposit, withdrawal, correction or reset"))?;
    let h = host_for(&app, mode)?;
    allowed(
        &app,
        peer,
        &headers,
        &action::reconcile("cash", &b.strategy),
        mode,
        b.confirm,
        Proof::new(b.password, b.key),
        "/api/reconcile/cash",
    )
    .await?;
    let words = h
        .engine
        .set_cash(&b.strategy, how, b.amount, reason, BY)
        .await
        .map_err(engine_err)?;
    app.log("/api/reconcile/cash", peer, &words);
    Ok(Json(json!({
        "saved": true,
        "words": words,
        "broker": if mode == Mode::Live { "This changes the terminal's books only: no money moved at the broker." } else { "" },
    })))
}

pub(crate) fn desk_part<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &crate::Inner<P, M>,
) -> Result<Value, ApiError> {
    let store = app.store();
    let live_up = app.live.host();
    let mut funds: Vec<Value> = vec![];
    let mut others: Vec<Value> = vec![];
    for mode in [Mode::Paper, Mode::Live] {
        let engine = if app.host.engine.mode() == mode {
            Some(app.host.engine.clone())
        } else {
            live_up.as_ref().map(|(lh, _)| lh.engine.clone())
        };
        let last: Vec<String> = engine
            .as_ref()
            .map(|e| e.last_reconcile())
            .unwrap_or_default();
        for (sym, words) in engine.as_ref().map(|e| e.last_others()).unwrap_or_default() {
            others.push(json!({
                "account": mode.as_str(),
                "symbol": sym,
                "words": words,
                "src": format!(
                    "the {} broker's positions at the last read-back{}",
                    mode.as_str(),
                    engine
                        .as_ref()
                        .and_then(|e| e.read_back_at())
                        .map(|t| format!(", {t}"))
                        .unwrap_or_default()
                ),
            }));
        }
        let mut seen: BTreeMap<String, (Vec<String>, String)> = BTreeMap::new();
        for h in store.halts(None, mode)? {
            if h.reason != "books_mismatch" {
                continue;
            }
            let Some(sym) = h.detail.split_once(':').map(|x| x.0.to_string()) else {
                continue;
            };
            if sym.is_empty() || sym.len() > 8 || sym.contains(' ') {
                continue;
            }
            let e = seen.entry(sym).or_insert((vec![], h.detail.clone()));
            e.0.push(h.strategy.clone());
        }
        for m in last {
            if let Some((sym, _)) = m.split_once(':')
                && !sym.is_empty()
                && sym.len() <= 8
                && !sym.contains(' ')
            {
                seen.entry(sym.to_string()).or_insert((vec![], m.clone()));
            }
        }
        for (sym, (halted, text)) in seen {
            if store.strategies_in(mode, &sym)?.is_empty() {
                continue;
            }
            let books: Vec<Value> = store
                .books(mode)?
                .into_iter()
                .filter_map(|b| {
                    let n = store.position(&b.strategy, mode, &sym).unwrap_or(0.0);
                    (n.abs() > 1e-9 || halted.contains(&b.strategy)).then(|| {
                        json!({"strategy": b.strategy, "shares": n,
                               "src": format!("table positions, row strategy={} mode={} symbol={sym}", b.strategy, mode.as_str())})
                    })
                })
                .collect();
            funds.push(json!({
                "account": mode.as_str(),
                "symbol": sym,
                "text": text,
                "halted": halted,
                "books": books,
                "src": format!("table halts (mode={}), and the last comparison of the read-back", mode.as_str()),
                "can_act": mode == app.host.engine.mode() || live_up.is_some(),
                "my_trade": mode == Mode::Live,
                "order_closed": (mode == Mode::Live).then_some(engine::reconcile::LIVE_ORDER_CLOSED),
            }));
        }
    }
    let mut orders = vec![];
    for mode in [Mode::Paper, Mode::Live] {
        for o in store
            .reconcile_orders(mode, &[])?
            .into_iter()
            .rev()
            .take(10)
        {
            let commission = if o.commission_unknown > 0 {
                json!("not known yet")
            } else if o.filled <= 1e-9 {
                Value::Null
            } else if o.commission.abs() < 1e-9 {
                json!("none")
            } else {
                json!(o.commission)
            };
            orders.push(json!({
                "account": mode.as_str(),
                "order_ref": o.order_ref,
                "side": o.side.as_str(),
                "shares": o.shares,
                "symbol": o.symbol,
                "limit": o.limit_price,
                "status": o.status,
                "filled": o.filled,
                "commission": commission,
                "created_at": o.created_at,
                "src": format!("table reconcile_orders, row order_ref={}; its fills and their commission: table reconcile_fills, rows order_ref={}", o.order_ref, o.order_ref),
            }));
        }
    }
    let mut adjustments = vec![];
    for mode in [Mode::Paper, Mode::Live] {
        for mut r in store.adjustments(mode)?.into_iter().take(20) {
            r.insert("account".into(), json!(mode.as_str()));
            r.insert(
                "src".into(),
                json!(format!("table book_adjustments, row id={}", r["id"])),
            );
            adjustments.push(Value::Object(r));
        }
    }
    Ok(json!({"funds": funds, "others": others, "orders": orders, "adjustments": adjustments}))
}
