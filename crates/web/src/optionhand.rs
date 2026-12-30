use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use engine::options::{HeldBack, OptionCounts, OptionMissedFill, option_commission_cap};
use engine::{BookKey, OrderPort, calendar};
use host::Host;
use serde::Deserialize;
use serde_json::{Value, json};
use station_core::{Mode, Side};
use store::{OptionContract, OptionFill, OptionOrderRow};

use crate::optionticket::{contract_words, dollars};
use crate::proof::{Proof, action};
use crate::{Answer, ApiError, App, BY};

pub const READ: &str = "/api/options/hand";

const KEPT_FOR: Duration = Duration::from_secs(600);

const PROOF_WITHIN: Duration = Duration::from_secs(120);

pub const AGAIN: &str = "The terminal no longer knows this confirm (each is used once, within ten minutes, and a restart forgets them): nothing changed; start again.";

const MISMATCH: &str = "option_mismatch";
const HAND: &str = "option_hand_and_real";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    MyTrade,
    Undo,
    MissedFill,
    TakeBack,
    Checked,
    Swap,
    BookBeside,
    TakeOut,
    DidNotFill,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::MyTrade => "my-trade",
            Kind::Undo => "undo",
            Kind::MissedFill => "missed-fill",
            Kind::TakeBack => "take-back",
            Kind::Checked => "checked",
            Kind::Swap => "swap",
            Kind::BookBeside => "book-beside",
            Kind::TakeOut => "take-out",
            Kind::DidNotFill => "did-not-fill",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::MyTrade => "My trade (option)",
            Kind::Undo => "Undo My trade (option)",
            Kind::MissedFill => "Missed fill (option)",
            Kind::TakeBack => "Take back the missed fill",
            Kind::Checked => "Checked",
            Kind::Swap => "Swap",
            Kind::BookBeside => "Book beside",
            Kind::TakeOut => "Take out",
            Kind::DidNotFill => "This order did not fill",
        }
    }

    fn confirm_path(self) -> &'static str {
        match self {
            Kind::MyTrade => "/api/options/hand/my-trade/confirm",
            Kind::Undo => "/api/options/hand/undo/confirm",
            Kind::MissedFill => "/api/options/hand/missed-fill/confirm",
            Kind::TakeBack => "/api/options/hand/take-back/confirm",
            Kind::Checked => "/api/options/hand/checked/confirm",
            Kind::Swap => "/api/options/hand/swap/confirm",
            Kind::BookBeside => "/api/options/hand/book-beside/confirm",
            Kind::TakeOut => "/api/options/hand/take-out/confirm",
            Kind::DidNotFill => "/api/options/hand/did-not-fill/confirm",
        }
    }

    fn preview_path(self) -> &'static str {
        match self {
            Kind::MyTrade => "/api/options/hand/my-trade/preview",
            Kind::Undo => "/api/options/hand/undo/preview",
            Kind::MissedFill => "/api/options/hand/missed-fill/preview",
            Kind::TakeBack => "/api/options/hand/take-back/preview",
            Kind::Checked => "/api/options/hand/checked/preview",
            Kind::Swap => "/api/options/hand/swap/preview",
            Kind::BookBeside => "/api/options/hand/book-beside/preview",
            Kind::TakeOut => "/api/options/hand/take-out/preview",
            Kind::DidNotFill => "/api/options/hand/did-not-fill/preview",
        }
    }
}

#[derive(Clone, Debug)]
enum Act {
    MyTrade {
        con_id: i64,
    },
    Undo {
        batch: i64,
    },
    MissedFill(OptionMissedFill),
    TakeBack {
        exec_id: String,
    },
    Checked {
        con_id: i64,
        exec_id: Option<String>,
    },
    Swap {
        hand_id: String,
        exec_id: String,
    },
    BookBeside {
        exec_id: String,
    },
    TakeOut {
        hand_id: String,
        exec_id: String,
    },
    DidNotFill {
        order_ref: String,
    },
}

impl Act {
    fn kind(&self) -> Kind {
        match self {
            Act::MyTrade { .. } => Kind::MyTrade,
            Act::Undo { .. } => Kind::Undo,
            Act::MissedFill(_) => Kind::MissedFill,
            Act::TakeBack { .. } => Kind::TakeBack,
            Act::Checked { .. } => Kind::Checked,
            Act::Swap { .. } => Kind::Swap,
            Act::BookBeside { .. } => Kind::BookBeside,
            Act::TakeOut { .. } => Kind::TakeOut,
            Act::DidNotFill { .. } => Kind::DidNotFill,
        }
    }
}

#[derive(Clone)]
struct Held {
    act: Act,
    mode: Mode,
    bond: String,
    at: Instant,
}

#[derive(Default)]
pub(crate) struct HandState {
    kept: Mutex<HashMap<String, Held>>,
}

impl HandState {
    pub(crate) fn age(&self, by: Duration) {
        for h in self.kept.lock().expect("hand confirms").values_mut() {
            h.at = h.at.checked_sub(by).unwrap_or(h.at);
        }
    }
}

pub(crate) fn proof_action(confirm_id: &str) -> String {
    action::reconcile("books", &format!("option-{confirm_id}"))
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConBody {
    con_id: i64,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct NoBody {}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct MissedBody {
    order_ref: String,
    contracts: f64,
    price: f64,
    commission: f64,
    filled_at: String,
    #[serde(default)]
    exec_id: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExecBody {
    exec_id: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckedBody {
    con_id: i64,
    #[serde(default)]
    exec_id: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct PairBody {
    hand_id: String,
    exec_id: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct OrderBody {
    order_ref: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfirmBody {
    confirm_id: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

type Body<T> = Result<Json<T>, axum::extract::rejection::JsonRejection>;

fn body<T>(b: Body<T>) -> Result<T, ApiError> {
    b.map(|Json(x)| x)
        .map_err(|e| ApiError::bad(format!("{}; nothing changed", e.body_text())))
}

pub(crate) fn bots_run<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    now: DateTime<Utc>,
) -> Option<String> {
    let (d, t) = calendar::ny(now);
    if !calendar::is_trading_day(d) {
        return None;
    }
    let hm = |h, m| NaiveTime::from_hms_opt(h, m, 0).expect("time");
    if t >= hm(8, 0) && t < hm(9, 45) {
        return Some(
            "Not now: the bots' morning runs (8:00 to 9:45 am New York). Try again after 9:45; nothing changed."
                .into(),
        );
    }
    let (_, end) = host::schedule::evening_window(d);
    if t < calendar::close_time(d) || t >= end {
        return None;
    }
    let done = |mode: Mode, key: String| {
        app.store()
            .host_state("host", mode, &key)
            .ok()
            .flatten()
            .is_some()
    };
    let paper = done(Mode::Paper, format!("evening:{d}"));
    let live_bot = app.host.strategies().iter().any(|s| {
        app.host
            .engine
            .strategy_mode(s.name())
            .is_ok_and(|m| m == Mode::Live)
    });
    let live = !live_bot
        || done(Mode::Live, format!("live:evening:{d}"))
        || done(Mode::Live, format!("{}{d}", host::EVENING_READ));
    if paper && live {
        return None;
    }
    Some(
        "Not now: the bots' evening run is not done yet (it runs from the close). Try again once it is; nothing changed."
            .into(),
    )
}

type Side3<P, M> = (Mode, Arc<Host<P, M>>, Option<Arc<BookKey>>);

fn side<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Result<Result<Side3<P, M>, String>, ApiError> {
    let mode = app.host.engine.strategy_mode("me")?;
    if mode == Mode::Paper {
        return Ok(Ok((Mode::Paper, app.host.clone(), None)));
    }
    Ok(match app.live.host() {
        Some((h, k)) => Ok((Mode::Live, h, Some(k))),
        None => Err("Your book is live and the live Gateway is not logged in: open the option ticket, or LOG IN LIVE, approve on your phone, then try again; nothing was read or changed.".into()),
    })
}

fn bond<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    headers: &HeaderMap,
) -> Result<String, ApiError> {
    app.token(headers)
        .map(|t| crate::auth::token_key(&t))
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))
}

fn refused(said: impl Into<String>) -> Answer {
    Ok(Json(json!({ "ok": false, "said": said.into() })))
}

fn expired(c: &OptionContract, now: DateTime<Utc>) -> bool {
    let (today, t) = calendar::ny(now);
    NaiveDate::parse_from_str(&c.expiry, "%Y-%m-%d")
        .is_ok_and(|e| e < today || (e == today && t >= calendar::close_time(today)))
}

fn words_of(c: &OptionContract) -> String {
    contract_words(&c.underlying, &c.expiry, c.strike, &c.right)
}

fn me_orders(s: &store::Store, mode: Mode) -> anyhow::Result<Vec<OptionOrderRow>> {
    Ok(s.option_orders_with_status(mode, store::STATUSES)?
        .into_iter()
        .filter(|o| o.strategy == "me")
        .collect())
}

fn contract_of(s: &store::Store, mode: Mode, con: i64) -> anyhow::Result<Option<OptionContract>> {
    if let Some(p) = s
        .option_positions("me", mode)?
        .into_iter()
        .find(|p| p.contract.con_id == con)
    {
        return Ok(Some(p.contract));
    }
    Ok(me_orders(s, mode)?
        .into_iter()
        .find(|o| o.contract.con_id == con)
        .map(|o| o.contract))
}

fn fill_json(f: &OptionFill, time: bool) -> Value {
    let mut v = json!({
        "id": f.exec_id, "side": f.side.as_str(), "contracts": f.contracts,
        "price": f.price, "commission": f.commission,
        "words": format!("{} {} at {:.2}, commission {}", f.side.as_str(), f.contracts, f.price, dollars(f.commission)),
        "src": format!("table option_fills or IBKR's execution as the read-back kept it, exec_id={}", f.exec_id),
    });
    if time {
        v["time"] = json!(f.filled_at);
    }
    v
}

fn cash_of(f: &OptionFill, multiplier: f64) -> f64 {
    let premium = f.contracts * f.price * multiplier;
    match f.side {
        Side::Buy => -(premium + f.commission),
        Side::Sell => premium - f.commission,
    }
}

fn counts_json(c: &OptionCounts, mode: Mode, con: i64) -> Value {
    json!({
        "broker": c.broker, "book": c.held, "yours": c.own, "not_booked": c.pending,
        "words": format!(
            "IBKR's {} account holds {}; the book {}; yours {}{}",
            mode,
            c.broker,
            c.held,
            c.own,
            if c.pending.abs() > 1e-9 {
                format!("; fills IBKR lists and the books do not hold yet {}", c.pending)
            } else {
                String::new()
            }
        ),
        "src": format!("IBKR's positions read now (con id {con}); table option_positions, row strategy=me mode={mode} con_id={con}; table option_own, row mode={mode} con_id={con}; IBKR's fills read now"),
    })
}

fn missed_fills(s: &store::Store, mode: Mode) -> anyhow::Result<Vec<(String, Value)>> {
    Ok(s.option_adjustments(mode)?
        .into_iter()
        .filter(|r| r["undone_at"].is_null() && r["strategy"].as_str() == Some("me"))
        .filter_map(|r| {
            let id = r["reason"].as_str()?.strip_prefix(store::MISSED_FILL)?;
            Some((id.to_string(), Value::Object(r)))
        })
        .collect())
}

fn offer(kind: Kind, label: &str, args: Value) -> Value {
    json!({
        "act": kind.name(), "label": label, "title": kind.title(),
        "preview": kind.preview_path(), "confirm": kind.confirm_path(), "args": args,
    })
}

fn missed_offer(o: &OptionOrderRow) -> Value {
    let mut v = offer(
        Kind::MissedFill,
        "Missed fill",
        json!({"order_ref": o.order_ref}),
    );
    v["order"] = json!({
        "order_ref": o.order_ref, "side": o.side.as_str(), "limit": o.limit_price,
        "contracts": o.contracts, "day": o.session_day,
    });
    v
}

pub(crate) async fn read<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> anyhow::Result<Value> {
    let s = app.store();
    let mode = app.host.engine.strategy_mode("me")?;
    let now = app.host.now();
    let host = match side(app).map_err(|e| anyhow::anyhow!(e.1))? {
        Ok((_, h, _)) => Some(h),
        Err(_) => None,
    };
    let held_back: Vec<HeldBack> = match &host {
        Some(h) => h.engine.held_back()?,
        None => vec![],
    };
    let orders = me_orders(s, mode)?;
    let missed = missed_fills(s, mode)?;
    let mut halts = vec![];
    for x in s.option_halts(Some("me"), mode)? {
        let k = match x.con_id {
            Some(c) => contract_of(s, mode, c)?,
            None => None,
        };
        let what = k
            .as_ref()
            .map(words_of)
            .or_else(|| x.con_id.map(|c| format!("contract {c}")))
            .unwrap_or_else(|| "the option book".into());
        let mut offers = vec![];
        let mut instead = None;
        if host.is_none() {
            instead = Some(
                "Your book is live and the live Gateway is not logged in: LOG IN LIVE to see what puts this right."
                    .to_string(),
            );
        } else if let (Some(con), Some(k)) = (x.con_id, &k) {
            if expired(k, now) {
                instead = Some("This contract has expired: it waits for the expiry step, which is not built yet. Nothing here books an expiry.".into());
            } else {
                let of_con: Vec<&OptionOrderRow> =
                    orders.iter().filter(|o| o.contract.con_id == con).collect();
                match x.reason.as_str() {
                    MISMATCH => {
                        offers.push(offer(Kind::MyTrade, "My trade", json!({"con_id": con})));
                        for o in &of_con {
                            offers.push(missed_offer(o));
                            let fills = s.option_fills(mode, &o.order_ref)?;
                            for h in fills.iter().filter(|f| f.exec_id.starts_with("manual-")) {
                                for r in fills.iter().filter(|f| !f.exec_id.starts_with("manual-"))
                                {
                                    offers.push(offer(
                                        Kind::TakeOut,
                                        "Take out",
                                        json!({"hand_id": h.exec_id, "exec_id": r.exec_id}),
                                    ));
                                }
                            }
                        }
                    }
                    HAND => {
                        for hb in held_back.iter().filter(|h| h.real.con_id == con) {
                            for hand in &hb.hand {
                                offers.push(offer(
                                    Kind::Swap,
                                    "Swap",
                                    json!({"hand_id": hand.exec_id, "exec_id": hb.real.exec_id}),
                                ));
                            }
                            offers.push(offer(
                                Kind::BookBeside,
                                "Book beside",
                                json!({"exec_id": hb.real.exec_id}),
                            ));
                            offers.push(offer(
                                Kind::Checked,
                                "Checked",
                                json!({"con_id": con, "exec_id": hb.real.exec_id}),
                            ));
                            for hand in &hb.hand {
                                if missed.iter().any(|(id, _)| *id == hand.exec_id) {
                                    offers.push(offer(
                                        Kind::TakeBack,
                                        "Take back",
                                        json!({"exec_id": hand.exec_id}),
                                    ));
                                }
                            }
                        }
                    }
                    _ => {
                        offers.push(offer(Kind::Checked, "Checked", json!({"con_id": con})));
                        for o in &of_con {
                            offers.push(missed_offer(o));
                        }
                    }
                }
                if offers.is_empty() {
                    instead = Some(match x.reason.as_str() {
                        HAND => "IBKR's execution behind this halt is no longer kept by the program: if the counts agree, it clears at the next read-back; if not, My trade (option) or Missed fill (option) beside the difference of counts.".into(),
                        _ => "No button here fits this halt: look at the contract in IBKR's app and tell the guide what it shows before anything else.".into(),
                    });
                }
            }
        } else {
            instead = Some("This halt names no contract the book knows: look at IBKR's app and tell the guide what it shows before anything else.".into());
        }
        halts.push(json!({
            "id": x.id, "con_id": x.con_id, "reason": x.reason,
            "words": format!("Options halted: {what}: {}", x.detail),
            "offers": offers, "instead": instead,
            "src": format!("table option_halts, row id={}", x.id),
        }));
    }
    let undo = s
        .option_undoable("me", mode)?
        .map(|_| offer(Kind::Undo, "Undo My trade", json!({})));
    let take_backs: Vec<Value> = missed
        .iter()
        .map(|(id, r)| {
            let mut o = offer(Kind::TakeBack, "Take back", json!({"exec_id": id}));
            o["words"] = r["words"].clone();
            o
        })
        .collect();
    let (today, t) = calendar::ny(now);
    let mut gone = vec![];
    for o in orders
        .iter()
        .filter(|o| o.status == "gone" && o.side == Side::Buy)
    {
        let over = NaiveDate::parse_from_str(&o.session_day, "%Y-%m-%d")
            .is_ok_and(|d| d < today || (d == today && t >= calendar::close_time(d)));
        if !over {
            continue;
        }
        let words = format!(
            "{}: BUY TO OPEN {} {} · LIMIT {:.2} of {}, gone at IBKR",
            o.order_ref,
            o.contracts,
            words_of(&o.contract),
            o.limit_price,
            o.session_day
        );
        let (offers, instead) = if expired(&o.contract, now) {
            (vec![], Some(EXPIRED_TIED.to_string()))
        } else {
            (
                vec![offer(
                    Kind::DidNotFill,
                    "This order did not fill",
                    json!({"order_ref": o.order_ref}),
                )],
                None,
            )
        };
        gone.push(json!({
            "order_ref": o.order_ref, "words": words, "offers": offers, "instead": instead,
            "src": format!("table option_orders, row order_ref={} mode={mode}", o.order_ref),
        }));
    }
    Ok(json!({
        "mode": mode.as_str(),
        "halts": halts,
        "undo": undo,
        "take_backs": take_backs,
        "gone_buys": gone,
        "src": format!("tables option_halts, option_orders, option_fills and option_adjustments, rows strategy=me mode={mode}; executions held back as the read-back kept them (table notes)"),
    }))
}

pub const EXPIRED_TIED: &str = "This option has expired: \"This order did not fill\" is not offered for it. Its money stays tied until the expiry step books it (not built yet).";

pub(crate) async fn get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(read(&app).await?))
}

async fn build<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    host: &Host<P, M>,
    mode: Mode,
    act: &Act,
) -> anyhow::Result<Result<Value, String>> {
    let s = app.store();
    let e = &host.engine;
    let now = app.host.now();
    let halted = |con: i64, reason: Option<&str>| -> anyhow::Result<bool> {
        Ok(s.option_halts(Some("me"), mode)?
            .iter()
            .any(|h| h.con_id == Some(con) && reason.is_none_or(|r| h.reason == r)))
    };
    let counts = |con: i64| async move { e.option_counts(con).await };
    Ok(Ok(match act {
        Act::MyTrade { con_id } => {
            let con = *con_id;
            if !halted(con, Some(MISMATCH))? {
                return Ok(Err(format!(
                    "My trade (option) is offered only beside a halt for a difference of counts; con id {con} has none in {mode}."
                )));
            }
            let Some(k) = contract_of(s, mode, con)? else {
                return Ok(Err(format!(
                    "con id {con} is no contract of your book in {mode}."
                )));
            };
            let c = match counts(con).await {
                Ok(c) => c,
                Err(e) => return Ok(Err(format!("{e:#}; nothing changed"))),
            };
            if c.pending.abs() > 1e-9 {
                return Ok(Err(format!(
                    "IBKR lists fills of {} not booked yet ({}): they are booked at the next read-back; try after it.",
                    words_of(&k),
                    c.pending
                )));
            }
            let new_own = c.broker - c.held;
            if new_own < -1e-9 {
                return Ok(Err(format!(
                    "IBKR holds {} of {} and the book {}: fewer than the book, so it is not a trade of yours outside it. A sale of the book's is booked on Missed fill (option).",
                    c.broker,
                    words_of(&k),
                    c.held
                )));
            }
            if (new_own - c.own).abs() < 1e-9 {
                return Ok(Err(format!(
                    "Yours are {} already; nothing differs.",
                    c.own
                )));
            }
            json!({
                "title": Kind::MyTrade.title(),
                "lines": [
                    format!("{}: the difference is your own trade in IBKR's app, outside the book.", words_of(&k)),
                    format!("Yours {} -> {}. The book stays at {}. Undo puts it back while the book makes no order.", c.own, new_own, c.held),
                ],
                "counts": counts_json(&c, mode, con),
            })
        }
        Act::Undo { batch } => {
            if s.option_undoable("me", mode)? != Some(*batch) {
                return Ok(Err("The last My trade (option) can no longer be undone (the book made an order since, or it was undone): nothing changed.".into()));
            }
            let rows: Vec<Value> = s
                .option_adjustments(mode)?
                .into_iter()
                .filter(|r| r["batch"].as_i64() == Some(*batch) && r["undone_at"].is_null())
                .map(Value::Object)
                .collect();
            json!({
                "title": Kind::Undo.title(),
                "lines": rows.iter().map(|r| format!(
                    "Undo: {} (yours {} back to {})",
                    r["words"].as_str().unwrap_or_default(),
                    r["contracts_after"], r["contracts_before"]
                )).collect::<Vec<_>>(),
                "src": format!("table option_adjustments, rows batch={batch} mode={mode}"),
            })
        }
        Act::MissedFill(m) => {
            let Some(o) = s.option_order_by_ref(mode, &m.order_ref)? else {
                return Ok(Err(format!(
                    "No option order {} of your book in {mode}.",
                    m.order_ref
                )));
            };
            if o.strategy != "me" {
                return Ok(Err(format!("{} is not your book's.", o.order_ref)));
            }
            if !(m.contracts.is_finite() && m.contracts >= 1.0 && m.contracts.fract() == 0.0) {
                return Ok(Err("Contracts: a whole number of 1 or more.".into()));
            }
            let inside = m.price.is_finite()
                && m.price > 0.0
                && match o.side {
                    Side::Buy => m.price <= o.limit_price + 1e-9,
                    Side::Sell => m.price + 1e-9 >= o.limit_price,
                };
            if !inside {
                return Ok(Err(format!(
                    "A {} at {} is outside the order's limit of {:.2}.",
                    o.side.as_str(),
                    m.price,
                    o.limit_price
                )));
            }
            let cap = option_commission_cap(m.contracts);
            if !(m.commission.is_finite() && m.commission >= 0.0 && m.commission <= cap + 1e-9) {
                return Ok(Err(format!(
                    "The commission: from $0 to {} for {} contracts ($10 plus $10 a contract).",
                    dollars(cap),
                    m.contracts
                )));
            }
            let when = match DateTime::parse_from_rfc3339(m.filled_at.trim()) {
                Ok(t) => t.with_timezone(&Utc),
                Err(_) => {
                    return Ok(Err(
                        "When it filled: a date and time (as IBKR's app shows it).".into(),
                    ));
                }
            };
            let (d, t) = calendar::ny(when);
            if d.to_string() != o.session_day
                || t < calendar::open_time()
                || t > calendar::close_time(d)
                || when > now
            {
                return Ok(Err(format!(
                    "A fill of {} is at a time inside its session: {} from 9:30 am to the close, New York, and not later than now.",
                    o.order_ref, o.session_day
                )));
            }
            let c = match counts(o.contract.con_id).await {
                Ok(c) => c,
                Err(e) => return Ok(Err(format!("{e:#}; nothing changed"))),
            };
            let f = OptionFill {
                mode,
                order_ref: o.order_ref.clone(),
                exec_id: m.exec_id.clone().unwrap_or_else(|| "manual-".into()),
                con_id: o.contract.con_id,
                side: o.side,
                contracts: m.contracts,
                price: m.price,
                commission: m.commission,
                filled_at: m.filled_at.clone(),
            };
            json!({
                "title": Kind::MissedFill.title(),
                "lines": [
                    format!("{} {} of {} at {:.2}, commission {}, filled {} New York, booked under {} ({}).",
                        o.side.as_str(), m.contracts, words_of(&o.contract), m.price, dollars(m.commission),
                        t.format("%-I:%M %P"), o.order_ref,
                        m.exec_id.as_deref().map(|x| format!("IBKR's id {x}")).unwrap_or_else(|| "a manual id".into())),
                    format!("Cash {}.", signed(cash_of(&f, o.contract.multiplier))),
                    "Booked only when IBKR's count shows the gap; it can be taken back until that session's close.".to_string(),
                ],
                "counts": counts_json(&c, mode, o.contract.con_id),
                "src": format!("table option_orders, row order_ref={} mode={mode}", o.order_ref),
            })
        }
        Act::TakeBack { exec_id } => {
            let Some((_, r)) = missed_fills(s, mode)?
                .into_iter()
                .find(|(id, _)| id == exec_id)
            else {
                return Ok(Err(format!(
                    "No fill booked by hand as {exec_id} in {mode} that can be taken back."
                )));
            };
            json!({
                "title": Kind::TakeBack.title(),
                "lines": [
                    format!("Take back: {}", r["words"].as_str().unwrap_or_default()),
                    format!("Booked at {}; the book, its cash and yours go back as they were before it. Only until that session's close.", r["created_at"].as_str().unwrap_or_default()),
                ],
                "src": format!("table option_adjustments, row id={} mode={mode}", r["id"]),
            })
        }
        Act::Checked { con_id, exec_id } => {
            let con = *con_id;
            let Some(k) = contract_of(s, mode, con)? else {
                return Ok(Err(format!(
                    "con id {con} is no contract of your book in {mode}."
                )));
            };
            let c = match counts(con).await {
                Ok(c) => c,
                Err(e) => return Ok(Err(format!("{e:#}; nothing changed"))),
            };
            match exec_id {
                None => {
                    let halts: Vec<String> = s
                        .option_halts(Some("me"), mode)?
                        .into_iter()
                        .filter(|h| h.con_id == Some(con) && h.reason != MISMATCH)
                        .map(|h| h.detail)
                        .collect();
                    if halts.is_empty() {
                        return Ok(Err(format!(
                            "{} has no halt an execution set; a difference of counts clears itself once they agree.",
                            words_of(&k)
                        )));
                    }
                    if (c.broker - c.held - c.own).abs() > 1e-9 {
                        return Ok(Err(format!(
                            "Checked is offered once the counts agree or the fill is booked: IBKR holds {}, the book {}, yours {}. Book the fill on Missed fill (option) first.",
                            c.broker, c.held, c.own
                        )));
                    }
                    json!({
                        "title": Kind::Checked.title(),
                        "lines": halts.iter().map(|h| format!("Clears: {h}")).chain([
                            format!("What it leaves unbooked: {} contracts IBKR lists under your orders of {} that the books do not hold; those executions never halt it again.", c.pending, words_of(&k)),
                        ]).collect::<Vec<_>>(),
                        "counts": counts_json(&c, mode, con),
                    })
                }
                Some(x) => {
                    let Some(hb) = e
                        .held_back()?
                        .into_iter()
                        .find(|h| h.real.exec_id == *x && h.real.con_id == con)
                    else {
                        return Ok(Err(format!(
                            "Execution {x} is not held back beside a fill booked by hand for {}: nothing to keep out.",
                            words_of(&k)
                        )));
                    };
                    if (c.broker - c.held - c.own).abs() > 1e-9 {
                        return Ok(Err(format!(
                            "Checked is offered once the counts agree: IBKR holds {}, the book {}, yours {}.",
                            c.broker, c.held, c.own
                        )));
                    }
                    json!({
                        "title": Kind::Checked.title(),
                        "lines": [
                            format!("Kept out of the books: IBKR's execution {} ({}) under {}.", x, fill_json(&hb.real, false)["words"].as_str().unwrap_or_default(), hb.real.order_ref),
                            "The fill booked by hand stays as booked.".to_string(),
                            format!("What it leaves unbooked: execution {x}, {} contracts. Refused at the confirm if IBKR lists any other fill of this contract not booked.", hb.real.contracts),
                        ],
                        "versions": {"ibkr": fill_json(&hb.real, true), "hand": hb.hand.iter().map(|f| fill_json(f, false)).collect::<Vec<_>>()},
                        "counts": counts_json(&c, mode, con),
                    })
                }
            }
        }
        Act::Swap { hand_id, exec_id } => {
            let Some(hb) = e
                .held_back()?
                .into_iter()
                .find(|h| h.real.exec_id == *exec_id)
            else {
                return Ok(Err(format!(
                    "Execution {exec_id} is not one the program holds back beside a fill booked by hand: Swap is not offered."
                )));
            };
            let Some(hand) = hb.hand.iter().find(|f| f.exec_id == *hand_id) else {
                return Ok(Err(format!(
                    "{hand_id} is not a fill booked by hand (manual-) of {}: Swap takes only those.",
                    hb.real.order_ref
                )));
            };
            let mult = s
                .option_order_by_ref(mode, &hb.real.order_ref)?
                .map(|o| o.contract.multiplier)
                .unwrap_or(100.0);
            let moves = cash_of(&hb.real, mult) - cash_of(hand, mult);
            json!({
                "title": Kind::Swap.title(),
                "lines": [
                    format!("IBKR's execution {} goes in the place of {}, booked by hand, under {}.", exec_id, hand_id, hb.real.order_ref),
                    format!("Cash {}.", signed(moves)),
                ],
                "versions": {"hand": fill_json(hand, false), "ibkr": fill_json(&hb.real, true)},
                "cash": moves,
            })
        }
        Act::BookBeside { exec_id } => {
            let Some(hb) = e
                .held_back()?
                .into_iter()
                .find(|h| h.real.exec_id == *exec_id)
            else {
                return Ok(Err(format!(
                    "Execution {exec_id} is not one the program holds back beside a fill booked by hand: Book beside is not offered."
                )));
            };
            let c = match counts(hb.real.con_id).await {
                Ok(c) => c,
                Err(e) => return Ok(Err(format!("{e:#}; nothing changed"))),
            };
            let mult = s
                .option_order_by_ref(mode, &hb.real.order_ref)?
                .map(|o| o.contract.multiplier)
                .unwrap_or(100.0);
            json!({
                "title": Kind::BookBeside.title(),
                "lines": [
                    "Only if IBKR filled this as well as the fill you booked by hand.".to_string(),
                    format!("IBKR's execution {} is booked under {} beside the fill booked by hand.", exec_id, hb.real.order_ref),
                    format!("Cash {}.", signed(cash_of(&hb.real, mult))),
                ],
                "versions": {"hand": hb.hand.iter().map(|f| fill_json(f, false)).collect::<Vec<_>>(), "ibkr": fill_json(&hb.real, true)},
                "counts": counts_json(&c, mode, hb.real.con_id),
            })
        }
        Act::TakeOut { hand_id, exec_id } => {
            let mut pair = None;
            for o in me_orders(s, mode)? {
                let fills = s.option_fills(mode, &o.order_ref)?;
                let h = fills.iter().find(|f| f.exec_id == *hand_id).cloned();
                let r = fills.iter().find(|f| f.exec_id == *exec_id).cloned();
                if let (Some(h), Some(r)) = (h, r) {
                    pair = Some((o, h, r));
                }
            }
            let Some((o, h, r)) = pair.filter(|(_, h, r)| {
                h.exec_id.starts_with("manual-") && !r.exec_id.starts_with("manual-")
            }) else {
                return Ok(Err(format!(
                    "{hand_id} and {exec_id} are not a fill booked by hand and IBKR's execution booked under the same order: Take out is not offered."
                )));
            };
            let moves = -cash_of(&h, o.contract.multiplier);
            json!({
                "title": Kind::TakeOut.title(),
                "lines": [
                    format!("Only if {hand_id}, booked by hand, is IBKR's execution {exec_id}, booked beside it under {}.", o.order_ref),
                    "The fill booked by hand is taken out and what it moved goes back.".to_string(),
                    format!("Cash {}.", signed(moves)),
                ],
                "versions": {"hand": fill_json(&h, false), "ibkr": fill_json(&r, true)},
                "cash": moves,
            })
        }
        Act::DidNotFill { order_ref } => {
            let Some(o) = s.option_order_by_ref(mode, order_ref)? else {
                return Ok(Err(format!(
                    "No option order {order_ref} of your book in {mode}."
                )));
            };
            if o.strategy != "me" || o.side != Side::Buy || o.status != "gone" {
                return Ok(Err(format!(
                    "{order_ref} is a {} {}: only a gone buy of your book is ended this way.",
                    o.status,
                    o.side.as_str()
                )));
            }
            if expired(&o.contract, now) {
                return Ok(Err(EXPIRED_TIED.into()));
            }
            let booked: f64 = s
                .option_fills(mode, &o.order_ref)?
                .iter()
                .map(|f| f.contracts)
                .sum();
            let frees = (o.contracts - booked).max(0.0) * o.limit_price * o.contract.multiplier;
            let c = match counts(o.contract.con_id).await {
                Ok(c) => c,
                Err(e) => return Ok(Err(format!("{e:#}; nothing changed"))),
            };
            json!({
                "title": Kind::DidNotFill.title(),
                "lines": [
                    format!("{}: BUY TO OPEN {} {} · LIMIT {:.2} · day of {}; {} of {} booked; gone at IBKR.", o.order_ref, o.contracts, words_of(&o.contract), o.limit_price, o.session_day, booked, o.contracts),
                    format!("It frees {} of your book's cash.", dollars(frees)),
                    "Your word that it did not fill. The count cannot show a fill that was sold again in IBKR's app, or one hidden in the contracts marked yours. Look at IBKR's trades for that day first.".to_string(),
                ],
                "counts": counts_json(&c, mode, o.contract.con_id),
                "frees": frees,
                "src": format!("table option_orders, row order_ref={order_ref} mode={mode}; table option_fills"),
            })
        }
    }))
}

fn signed(v: f64) -> String {
    if v >= 0.0 {
        format!("+{}", dollars(v))
    } else {
        dollars(v)
    }
}

async fn preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    peer: SocketAddr,
    headers: &HeaderMap,
    act: Act,
) -> Answer {
    let kind = act.kind();
    let path = kind.preview_path();
    let bond = bond(app, headers)?;
    if let Some(why) = bots_run(app, app.host.now()) {
        app.log(path, peer, "refused: a bot's run");
        return refused(why);
    }
    let (mode, host, _) = match side(app)? {
        Ok(x) => x,
        Err(why) => return refused(why),
    };
    let shown = match build(app, &host, mode, &act).await? {
        Ok(v) => v,
        Err(why) => {
            app.log(path, peer, "not offered");
            return refused(why);
        }
    };
    let id = crate::auth::random_hex(16);
    {
        let mut kept = app.hand.kept.lock().expect("hand confirms");
        kept.retain(|_, h| h.at.elapsed() < KEPT_FOR);
        kept.insert(
            id.clone(),
            Held {
                act,
                mode,
                bond,
                at: Instant::now(),
            },
        );
    }
    app.log(path, peer, "shown");
    Ok(Json(json!({
        "ok": true,
        "confirm_id": id,
        "act": kind.name(),
        "mode": mode.as_str(),
        "live": mode == Mode::Live,
        "need_proof": mode == Mode::Live,
        "proof_action": proof_action(&id),
        "confirm_path": kind.confirm_path(),
        "shown": shown,
    })))
}

async fn confirm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    peer: SocketAddr,
    headers: &HeaderMap,
    kind: Kind,
    b: ConfirmBody,
) -> Answer {
    let path = kind.confirm_path();
    let bond = bond(app, headers)?;
    let id = b.confirm_id.trim().to_string();
    let seen = app
        .hand
        .kept
        .lock()
        .expect("hand confirms")
        .get(&id)
        .cloned();
    let again =
        |said: &str| -> Answer { Ok(Json(json!({ "ok": false, "again": true, "said": said }))) };
    let spend = || app.hand.kept.lock().expect("hand confirms").remove(&id);
    let Some(Held {
        act,
        mode,
        bond: made_by,
        at,
    }) = seen
    else {
        app.log(path, peer, "refused: no such confirm");
        return again(AGAIN);
    };
    if made_by != bond {
        spend();
        app.log(path, peer, "refused: another session's confirm");
        return again("This confirm was made in another sign-in: nothing changed; start again.");
    }
    if at.elapsed() >= KEPT_FOR {
        spend();
        return again(AGAIN);
    }
    if act.kind() != kind {
        spend();
        app.log(path, peer, "refused: another act's confirm");
        return again(&format!(
            "This confirm is for {}, not {}: nothing changed; start again.",
            act.kind().title(),
            kind.title()
        ));
    }
    if let Some(why) = bots_run(app, app.host.now()) {
        app.log(path, peer, "refused: a bot's run");
        return refused(why);
    }
    let (now_mode, host, key) = match side(app)? {
        Ok(x) => x,
        Err(why) => return refused(why),
    };
    if now_mode != mode {
        spend();
        return again(&format!(
            "Your book is {} now; this confirm was for {}: nothing changed; start again.",
            now_mode.as_str(),
            mode.as_str()
        ));
    }
    let gave = !Proof::none_given(&b.password, &b.key);
    match mode {
        Mode::Paper if gave => {
            spend();
            return again("On paper this confirm asks for no proof: nothing changed; start again.");
        }
        Mode::Paper => {}
        Mode::Live => {
            if !gave {
                return Ok(Json(json!({
                    "ok": false, "need_proof": true,
                    "said": "Your book is live: Touch ID, a sign-in key or the password, then Confirm. Nothing changed yet.",
                })));
            }
            if at.elapsed() >= PROOF_WITHIN {
                spend();
                return again(
                    "On live the proof is given within two minutes of the Preview: nothing changed; start again.",
                );
            }
            crate::reconcile::allowed(
                app,
                peer,
                headers,
                &proof_action(&id),
                mode,
                true,
                Proof::new(b.password, b.key),
                path,
            )
            .await?;
        }
    }
    if spend().is_none() {
        return again(AGAIN);
    }
    let app2 = app.clone();
    let task = tokio::spawn(async move {
        let app = app2;
        let k: &BookKey = key.as_deref().unwrap_or(&app.me);
        act_now(&app, &host, k, mode, &act).await
    });
    let out = task
        .await
        .map_err(|_| ApiError::bad("the confirm did not finish"))?;
    match out {
        Ok(said) => {
            app.log(path, peer, &format!("done: {said}"));
            Ok(Json(
                json!({ "ok": true, "said": said, "mode": mode.as_str() }),
            ))
        }
        Err(e) => {
            app.log(path, peer, "refused by the engine");
            Ok(Json(json!({
                "ok": false, "read_again": true,
                "said": format!("Not done: {e:#}"),
            })))
        }
    }
}

async fn act_now<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    host: &Host<P, M>,
    key: &BookKey,
    mode: Mode,
    act: &Act,
) -> anyhow::Result<String> {
    let e = &host.engine;
    match act {
        Act::MyTrade { con_id } => e.my_trade_option(key, *con_id, BY).await,
        Act::Undo { .. } => e.undo_option_adjustment(key, BY).await,
        Act::MissedFill(m) => e.book_missed_option_fill(key, m, BY).await,
        Act::TakeBack { exec_id } => e.take_back_missed_option_fill(key, exec_id, BY).await,
        Act::Checked { con_id, exec_id } => match exec_id {
            Some(x) => e.option_checked_keep_hand(key, *con_id, x, BY).await,
            None => {
                let c = e.option_counts(*con_id).await?;
                if (c.broker - c.held - c.own).abs() > 1e-9 {
                    anyhow::bail!(
                        "the counts no longer agree (IBKR {}, the book {}, yours {}): Checked waits until they do or the fill is booked",
                        c.broker,
                        c.held,
                        c.own
                    );
                }
                e.option_checked(key, *con_id, BY).await
            }
        },
        Act::Swap { hand_id, exec_id } => e.swap_hand_fill(key, hand_id, exec_id, BY).await,
        Act::BookBeside { exec_id } => e.book_beside_hand_fill(key, exec_id, BY).await,
        Act::TakeOut { hand_id, exec_id } => e.take_out_hand_fill(key, hand_id, exec_id, BY).await,
        Act::DidNotFill { order_ref } => {
            if let Some(o) = app.store().option_order_by_ref(mode, order_ref)?
                && expired(&o.contract, app.host.now())
            {
                anyhow::bail!("{EXPIRED_TIED}");
            }
            e.option_did_not_fill(key, order_ref, BY).await
        }
    }
}

pub(crate) async fn my_trade_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<ConBody>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    preview(&app, peer, &headers, Act::MyTrade { con_id: b.con_id }).await
}

pub(crate) async fn undo_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<NoBody>,
) -> Answer {
    app.require(&headers)?;
    body(b)?;
    let mode = app.host.engine.strategy_mode("me")?;
    let Some(batch) = app.store().option_undoable("me", mode)? else {
        return refused(format!(
            "Your book has no My trade (option) in {mode} that can be undone: nothing changed."
        ));
    };
    preview(&app, peer, &headers, Act::Undo { batch }).await
}

pub(crate) async fn missed_fill_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<MissedBody>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let m = OptionMissedFill {
        order_ref: b.order_ref.trim().to_string(),
        contracts: b.contracts,
        price: b.price,
        commission: b.commission,
        filled_at: b.filled_at.trim().to_string(),
        exec_id: b
            .exec_id
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty()),
    };
    preview(&app, peer, &headers, Act::MissedFill(m)).await
}

pub(crate) async fn take_back_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<ExecBody>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let exec_id = b.exec_id.trim().to_string();
    preview(&app, peer, &headers, Act::TakeBack { exec_id }).await
}

pub(crate) async fn checked_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<CheckedBody>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let act = Act::Checked {
        con_id: b.con_id,
        exec_id: b.exec_id.map(|x| x.trim().to_string()),
    };
    preview(&app, peer, &headers, act).await
}

pub(crate) async fn swap_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<PairBody>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let act = Act::Swap {
        hand_id: b.hand_id.trim().to_string(),
        exec_id: b.exec_id.trim().to_string(),
    };
    preview(&app, peer, &headers, act).await
}

pub(crate) async fn book_beside_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<ExecBody>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let exec_id = b.exec_id.trim().to_string();
    preview(&app, peer, &headers, Act::BookBeside { exec_id }).await
}

pub(crate) async fn take_out_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<PairBody>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let act = Act::TakeOut {
        hand_id: b.hand_id.trim().to_string(),
        exec_id: b.exec_id.trim().to_string(),
    };
    preview(&app, peer, &headers, act).await
}

pub(crate) async fn did_not_fill_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Body<OrderBody>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let order_ref = b.order_ref.trim().to_string();
    preview(&app, peer, &headers, Act::DidNotFill { order_ref }).await
}

macro_rules! confirm_handler {
    ($name:ident, $kind:expr, $path:literal) => {
        #[doc = concat!("POST ", $path)]
        pub(crate) async fn $name<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
            State(app): State<App<P, M>>,
            ConnectInfo(peer): ConnectInfo<SocketAddr>,
            headers: HeaderMap,
            b: Body<ConfirmBody>,
        ) -> Answer {
            app.require(&headers)?;
            let b = body(b)?;
            confirm(&app, peer, &headers, $kind, b).await
        }
    };
}

confirm_handler!(
    my_trade_confirm,
    Kind::MyTrade,
    "/api/options/hand/my-trade/confirm"
);
confirm_handler!(undo_confirm, Kind::Undo, "/api/options/hand/undo/confirm");
confirm_handler!(
    missed_fill_confirm,
    Kind::MissedFill,
    "/api/options/hand/missed-fill/confirm"
);
confirm_handler!(
    take_back_confirm,
    Kind::TakeBack,
    "/api/options/hand/take-back/confirm"
);
confirm_handler!(
    checked_confirm,
    Kind::Checked,
    "/api/options/hand/checked/confirm"
);
confirm_handler!(swap_confirm, Kind::Swap, "/api/options/hand/swap/confirm");
confirm_handler!(
    book_beside_confirm,
    Kind::BookBeside,
    "/api/options/hand/book-beside/confirm"
);
confirm_handler!(
    take_out_confirm,
    Kind::TakeOut,
    "/api/options/hand/take-out/confirm"
);
confirm_handler!(
    did_not_fill_confirm,
    Kind::DidNotFill,
    "/api/options/hand/did-not-fill/confirm"
);
