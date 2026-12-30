use std::collections::{BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use engine::options::{Need, OptionGo, OptionIntent, OptionPreviewed};
use engine::{BookKey, OrderPort, Outcome};
use host::Host;
use serde::Deserialize;
use serde_json::{Value, json};
use station_core::{Mode, Side};

use crate::proof::{Proof, action, prove};
use crate::{Answer, ApiError, App, BY, ticket_side};

pub const PREVIEW: &str = "/api/ticket/option/preview";
pub const SEND: &str = "/api/ticket/option/send";
pub const CANCEL: &str = "/api/ticket/option/cancel";

const KEPT_FOR: Duration = Duration::from_secs(600);

const PROOF_WITHIN: Duration = Duration::from_secs(120);

pub const AGAIN: &str = "The terminal no longer knows this Preview (each is sent once, within ten minutes, and a restart forgets them): preview again.";

pub const MARGIN_ALLOWANCE_WORDS: &str = "At the Send IBKR is asked again: a rise up to 5% above this (at least $10) still sends on your margin tick; more, or a number that comes or goes, sends nothing and asks for a new Preview.";

#[derive(Clone)]
pub(crate) struct Held {
    intent: OptionIntent,
    words: String,
    mode: Mode,
    bond: String,
    needs: BTreeSet<Need>,
    excluded: Option<String>,
    at: Instant,
}

#[derive(Default)]
pub(crate) struct OptState {
    previews: Mutex<HashMap<String, Held>>,
}

impl OptState {
    pub(crate) fn age(&self, by: Duration) {
        for h in self.previews.lock().expect("option previews").values_mut() {
            h.at = h.at.checked_sub(by).unwrap_or(h.at);
        }
    }
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewBody {
    underlying: String,
    expiry: String,
    strike: f64,
    right: String,
    root: String,
    side: String,
    contracts: u32,
    limit: f64,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct SendBody {
    preview_id: String,
    #[serde(default)]
    tick: bool,
    #[serde(default)]
    margin_tick: bool,
    #[serde(default)]
    go_ahead: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct CancelBody {
    order_ref: String,
}

pub(crate) fn proof_action(preview_id: &str) -> String {
    action::reconcile("order", &format!("option-{preview_id}"))
}

pub fn expiry_words(expiry: &str) -> String {
    chrono::NaiveDate::parse_from_str(expiry, "%Y-%m-%d")
        .map(|d| d.format("%-d %b %y").to_string())
        .unwrap_or_else(|_| expiry.to_string())
}

fn strike_words(s: f64) -> String {
    if s.fract() == 0.0 {
        format!("{s:.0}")
    } else {
        let t = format!("{s:.3}");
        t.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub fn contract_words(underlying: &str, expiry: &str, strike: f64, right: &str) -> String {
    format!(
        "{} {} {} {}",
        underlying.to_ascii_uppercase(),
        expiry_words(expiry),
        strike_words(strike),
        if right == "P" { "PUT" } else { "CALL" }
    )
}

pub fn dollars(v: f64) -> String {
    let neg = v < 0.0;
    let cents = (v.abs() * 100.0).round() as u64;
    let whole = (cents / 100).to_string();
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}${out}.{:02}", if neg { "-" } else { "" }, cents % 100)
}

pub fn premium_words(limit: f64, contracts: u32) -> String {
    format!(
        "{limit:.2} x 100 x {contracts} = {}",
        dollars(limit * 100.0 * contracts as f64)
    )
}

fn side_words(s: Side) -> &'static str {
    match s {
        Side::Buy => "BUY TO OPEN",
        Side::Sell => "SELL TO CLOSE",
    }
}

pub fn where_words(mode: Mode) -> &'static str {
    match mode {
        Mode::Live => "Interactive Brokers · LIVE (REAL MONEY) (your own book)",
        Mode::Paper => "Interactive Brokers · PAPER (your own book)",
    }
}

pub fn order_words(i: &OptionIntent, mode: Mode) -> String {
    format!(
        "{} {} {} · LIMIT {:.2} · day · {}",
        side_words(i.side),
        i.contracts,
        contract_words(&i.underlying, &i.expiry, i.strike, &i.right),
        i.limit,
        where_words(mode)
    )
}

fn need_kind(n: Need) -> &'static str {
    match n {
        Need::OverFirstLine => "over_first_line",
        Need::OverSecondLine => "over_second_line",
        Need::HeldOutside => "held_outside",
        Need::HeldOrWorking => "held_or_working",
        Need::Unclear => "unclear",
        Need::Margin => "margin",
    }
}

type LiveSide<P, M> = Option<(Arc<Host<P, M>>, Arc<BookKey>)>;

const AT_WORK: &[&str] = &["sending", "working", "unknown"];

pub fn renewed_hold(
    held: Option<chrono::DateTime<chrono::Utc>>,
    at_work: bool,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::Timelike;
    let until = held.filter(|t| *t > now)?;
    if !at_work {
        return None;
    }
    let (d, _) = engine::calendar::ny(now);
    let close = engine::calendar::close_time(d);
    let end =
        engine::calendar::ny_time(d, close.hour(), close.minute()) + chrono::Duration::minutes(15);
    let want = (now + crate::live::TICKET_HOLD).min(end);
    (want > until).then_some(want)
}

pub(crate) fn renew_hold<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &crate::Inner<P, M>,
) {
    if app.live.release.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let at_work = app
        .store()
        .option_orders_with_status(Mode::Live, AT_WORK)
        .is_ok_and(|v| v.iter().any(|o| o.strategy == "me"));
    let mut held = app.live.wanted_until.lock().expect("live");
    if let Some(t) = renewed_hold(*held, at_work, chrono::Utc::now()) {
        *held = Some(t);
    }
}

pub(crate) fn start_hold<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let app = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            renew_hold(&app);
        }
    });
}

pub const LIVE_STARTING: &str = "LIVE: the live connection is starting; nothing can be sent yet";

fn starting(mut v: Value) -> Value {
    if v["reason"] == "live_gateway_starting" {
        v["mode"] = json!("live");
        v["words"] = json!(LIVE_STARTING);
    }
    v
}

fn side_of<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    live: &LiveSide<P, M>,
) -> (Arc<Host<P, M>>, Option<Arc<BookKey>>) {
    match live {
        Some((h, k)) => (h.clone(), Some(k.clone())),
        None => (app.host.clone(), None),
    }
}

fn bond<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    headers: &HeaderMap,
) -> Result<String, ApiError> {
    app.token(headers)
        .map(|t| crate::auth::token_key(&t))
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))
}

async fn contract_for<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    host: &Host<P, M>,
    b: &PreviewBody,
) -> Result<Result<(OptionIntent, String), String>, ApiError> {
    let under = b.underlying.trim().to_ascii_uppercase();
    if under.is_empty()
        || under.len() > 6
        || !under.chars().all(|c| c.is_ascii_alphabetic() || c == '.')
    {
        return Ok(Err(format!(
            "{under} is not a stock or fund symbol this ticket takes"
        )));
    }
    if b.root.trim().to_ascii_uppercase() != under {
        return Ok(Err(format!(
            "{} is an adjusted or non-standard option (its root {} is not {under}): one contract may not be 100 shares. Not built on this ticket.",
            under,
            b.root.trim()
        )));
    }
    let right = b.right.trim().to_ascii_uppercase();
    if right != "C" && right != "P" {
        return Ok(Err("the option is a CALL or a PUT".into()));
    }
    if chrono::NaiveDate::parse_from_str(&b.expiry, "%Y-%m-%d").is_err() || b.expiry.len() != 10 {
        return Ok(Err("the expiry is a date (YYYY-MM-DD)".into()));
    }
    if !(b.strike.is_finite() && b.strike > 0.0) {
        return Ok(Err("the strike is a price above 0".into()));
    }
    let stocks = match app
        .read("the underlying at IBKR", host.engine.details(&under, "STK"))
        .await
    {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let stocks: Vec<&broker::ContractInfo> = stocks
        .iter()
        .filter(|c| c.sec_type == "STK" && c.currency == "USD")
        .collect();
    let [stock] = stocks.as_slice() else {
        return Ok(Err(format!(
            "IBKR lists {} US stocks or funds named {under}, not one: options on an index or anything but one US stock or fund are not built on this ticket",
            stocks.len()
        )));
    };
    let ymd = b.expiry.replace('-', "");
    let infos = match app
        .read(
            "the option contract at IBKR",
            host.engine.option_contracts(&under, &ymd, b.strike, &right),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => return Ok(Err(e)),
    };
    let words = contract_words(&under, &b.expiry, b.strike, &right);
    let [info] = infos.as_slice() else {
        return Ok(Err(format!(
            "IBKR lists {} contracts for {words}, not one: nothing to trade here",
            infos.len()
        )));
    };
    let k = &info.contract;
    let mut differs = vec![];
    if k.multiplier != "100" {
        differs.push(format!("its multiplier is {}, not 100", k.multiplier));
    }
    if k.trading_class.to_ascii_uppercase() != under {
        differs.push(format!(
            "its trading class is {}, not {under}",
            k.trading_class
        ));
    }
    if k.expiry != ymd {
        differs.push(format!("its expiry is {}, not {ymd}", k.expiry));
    }
    if (k.strike - b.strike).abs() > 1e-9 {
        differs.push(format!("its strike is {}, not {}", k.strike, b.strike));
    }
    if k.right != right {
        differs.push(format!("its right is {}, not {right}", k.right));
    }
    if k.currency != "USD" {
        differs.push(format!("it is in {}, not US dollars", k.currency));
    }
    if !differs.is_empty() {
        return Ok(Err(format!(
            "IBKR's contract for {words} differs from the chain's row: {}",
            differs.join("; ")
        )));
    }
    let side = match b.side.as_str() {
        "BUY_TO_OPEN" => Side::Buy,
        "SELL_TO_CLOSE" => Side::Sell,
        _ => return Ok(Err("BUY TO OPEN or SELL TO CLOSE".into())),
    };
    let version = app.system()?.version_of("me")?;
    let what = format!(
        "{words}: an option (100 shares of {under} each) on {} ({}, listed on {}), sent through IBKR's SMART routing to the US option exchanges",
        under,
        if stock.long_name.is_empty() {
            "a US stock or fund"
        } else {
            stock.long_name.as_str()
        },
        if stock.primary_exchange.is_empty() {
            "a US exchange"
        } else {
            stock.primary_exchange.as_str()
        }
    );
    Ok(Ok((
        OptionIntent {
            strategy: "me".into(),
            version,
            underlying: under,
            expiry: b.expiry.clone(),
            strike: b.strike,
            right,
            con_id: k.con_id,
            side,
            contracts: b.contracts,
            limit: b.limit,
        },
        what,
    )))
}

fn lines_words<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    host: &Host<P, M>,
    i: &OptionIntent,
) -> Value {
    let e = &host.engine;
    let now = e.now();
    let value = e.fix_option_day_value(now).ok();
    let lines = e.option_lines().ok().and_then(|r| r.ok());
    let day = calendar_day(now);
    let so_far = day.and_then(|d| e.store.option_day_line_value("me", e.mode(), &d).ok());
    let set_at = e
        .store
        .host_state("me", e.mode(), "option_day_value")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v["set_at"].as_str().map(str::to_string));
    match (value, lines, so_far) {
        (Some(v), Some(l), Some(f)) if v > 0.0 && i.side == Side::Buy => {
            let pct = |x: f64| (x / v * 1000.0 - 1e-9).ceil() / 10.0;
            let bp = |b: i64| b as f64 / 100.0;
            json!({
                "value": v,
                "set_at": set_at,
                "order_pct": pct(i.premium()),
                "day_pct": pct(f),
                "words": format!(
                    "This order is {}% of your book's value for today ({}). Today's option buys so far: {}%. Your lines: {}% an order, {}% a day; above {}% or {}% a proof as well.",
                    pct(i.premium()), dollars(v), pct(f), bp(l.order_pct_bp), bp(l.day_pct_bp), bp(l.order_second_bp), bp(l.day_second_bp)
                ),
                "src": "the book's value for today: table host_state, row strategy=me key=option_day_value; buys so far: tables option_orders and option_fills; the lines: table option_settings",
            })
        }
        _ if i.side == Side::Sell => {
            json!({"words": "A sale to close is never held by your lines."})
        }
        _ => {
            json!({"words": "Your book's value for today is not set yet: the lines are checked at the Send."})
        }
    }
}

fn calendar_day(now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    engine::calendar::session_day(now).map(|d| d.to_string())
}

fn book_words<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    host: &Host<P, M>,
    i: &OptionIntent,
) -> Result<Value, ApiError> {
    let e = &host.engine;
    let s = &e.store;
    let mode = e.mode();
    let con = i.con_id as i64;
    let held = s
        .option_positions("me", mode)?
        .iter()
        .find(|p| p.contract.con_id == con)
        .map(|p| p.contracts)
        .unwrap_or(0.0);
    let selling = s.option_working_sell_contracts("me", mode, con)?;
    let cash = s.book("me", mode)?.map(|b| b.cash);
    Ok(json!({
        "held": held,
        "selling": selling,
        "cash": cash,
        "words": format!(
            "Your book holds {held} of this contract; {selling} already working to sell."
        ),
        "src": format!("tables option_positions and option_orders, rows strategy=me mode={mode} con_id={con}; table books, row strategy=me mode={mode}"),
    }))
}

pub(crate) async fn preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<PreviewBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let bond = bond(&app, &headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not an option ticket: {}", e.body_text())))?;
    if b.contracts == 0 || b.contracts > 1000 {
        return Err(ApiError::bad("contracts: a whole number from 1 to 1,000"));
    }
    if !(b.limit.is_finite() && b.limit > 0.0 && b.limit < 100_000.0) {
        return Err(ApiError::bad("a limit price above 0"));
    }
    let (mode, live) = match ticket_side(&app)? {
        Ok(x) => x,
        Err(v) => return Ok(Json(starting(v))),
    };
    if live.is_none() {
        app.me_read_back().await;
    }
    let (host, k) = side_of(&app, &live);
    let key: &BookKey = k.as_deref().unwrap_or(&app.me);
    let (i, what) = match contract_for(&app, &host, &b).await? {
        Ok(x) => x,
        Err(why) => {
            app.log(PREVIEW, peer, "refused: the contract");
            return Ok(Json(json!({
                "passed": false, "reason": "contract", "detail": why, "mode": mode.as_str(),
                "where": where_words(mode),
            })));
        }
    };
    let words = order_words(&i, mode);
    let p = host.engine.preview_option(key, &i).await?;
    let mut v = json!({
        "mode": mode.as_str(),
        "words": words,
        "what": what,
        "where": where_words(mode),
        "contract": {
            "underlying": i.underlying, "expiry": i.expiry, "strike": i.strike,
            "right": i.right, "con_id": i.con_id, "multiplier": 100,
            "words": contract_words(&i.underlying, &i.expiry, i.strike, &i.right),
            "src": "IBKR's contract details (one match, multiplier 100)",
        },
        "premium": {
            "limit": i.limit, "contracts": i.contracts, "dollars": i.premium(),
            "words": premium_words(i.limit, i.contracts),
            "src": "the terminal's own sum: limit x 100 x contracts",
        },
        "book": book_words(&host, &i)?,
    });
    match p {
        OptionPreviewed::Passed {
            preview_id,
            order_ref,
            preview,
            premium,
            needs,
            notices,
        } => {
            let excluded = host
                .engine
                .exclusions()
                .ok()
                .and_then(|(x, _)| x.blocking(&i.underlying).map(|it| it.name.clone()))
                .filter(|_| {
                    i.side == Side::Buy
                        && notices.iter().any(|n| n.contains("You may still go ahead"))
                });
            let cash = v["book"]["cash"].as_f64();
            let commission = preview.commission.unwrap_or(0.0);
            let after = cash.map(|c| match i.side {
                Side::Buy => c - premium - commission,
                Side::Sell => c + premium - commission,
            });
            let margin_need = needs.get(&Need::Margin).cloned();
            {
                let mut kept = app.options.previews.lock().expect("option previews");
                kept.retain(|_, h| h.at.elapsed() < KEPT_FOR);
                kept.insert(
                    preview_id.clone(),
                    Held {
                        intent: i.clone(),
                        words: words.clone(),
                        mode,
                        bond,
                        needs: needs.keys().copied().collect(),
                        excluded: excluded.clone(),
                        at: Instant::now(),
                    },
                );
            }
            v["passed"] = json!(true);
            v["preview_id"] = json!(preview_id);
            v["order_ref"] = json!(order_ref);
            v["broker"] = json!({
                "status": preview.status, "commission": preview.commission,
                "initial_margin_change": preview.initial_margin_change,
                "warning": preview.warning, "notices": preview.notices,
                "src": "IBKR what-if (nothing placed)",
            });
            v["cash_after"] = json!(after);
            v["lines"] = lines_words(&host, &i);
            v["needs"] = json!(
                needs
                    .iter()
                    .map(|(n, w)| json!({
                        "kind": need_kind(*n), "words": w,
                        "tick": !n.margin(), "proof": n.proof(), "margin": n.margin(),
                        "plain": plain_need(*n, &host),
                    }))
                    .collect::<Vec<_>>()
            );
            v["need_tick"] = json!(needs.keys().any(|n| !n.margin()));
            v["need_proof"] = json!(needs.keys().any(|n| n.proof()));
            v["need_margin_tick"] = json!(margin_need.is_some());
            if margin_need.is_some() {
                v["margin_words"] = json!(MARGIN_ALLOWANCE_WORDS);
            }
            v["notices"] = json!(notices);
            v["excluded"] = json!(excluded);
            v["proof_action"] = json!(proof_action(&preview_id));
            app.log(PREVIEW, peer, &format!("{words}: passed"));
        }
        OptionPreviewed::Refused { reason, detail } => {
            v["passed"] = json!(false);
            v["reason"] = json!(reason.as_str());
            v["detail"] = json!(detail);
            app.log(
                PREVIEW,
                peer,
                &format!("{words}: refused ({})", reason.as_str()),
            );
        }
    }
    Ok(Json(v))
}

fn plain_need<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    n: Need,
    host: &Host<P, M>,
) -> String {
    let l = host.engine.option_lines().ok().and_then(|r| r.ok());
    let pct = |b: i64| b as f64 / 100.0;
    match (n, l) {
        (Need::OverFirstLine, Some(l)) => format!(
            "This order is over your {}% line (or {}% a day). Tick to go on.",
            pct(l.order_pct_bp),
            pct(l.day_pct_bp)
        ),
        (Need::OverSecondLine, Some(l)) => format!(
            "Over your {}% line (or {}% a day): after the tick, Touch ID, a key or the password.",
            pct(l.order_second_bp),
            pct(l.day_second_bp)
        ),
        (Need::OverFirstLine, None) => "Over your first line. Tick to go on.".into(),
        (Need::OverSecondLine, None) => {
            "Over your second line: after the tick, Touch ID, a key or the password.".into()
        }
        (Need::HeldOutside, _) => {
            "You hold this contract outside the terminal (in IBKR's app): it stays yours, not the book's. Tick to buy more here.".into()
        }
        (Need::HeldOrWorking, _) => {
            "Your book already holds this contract or has an order of it working: this buys more. Tick to go on.".into()
        }
        (Need::Unclear, _) => {
            "An earlier order of this contract has no clear answer from IBKR: look at Orders and IBKR's app first. Tick to go on.".into()
        }
        (Need::Margin, _) => {
            "IBKR says this sale would raise your margin, or gives no margin number. Tick the margin box to go on.".into()
        }
    }
}

fn again(detail: &str) -> Answer {
    Ok(Json(json!({
        "sent": false, "preview_again": true, "detail": detail,
    })))
}

pub(crate) async fn send<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<SendBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let bond = bond(&app, &headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not an option send: {}", e.body_text())))?;
    let id = b.preview_id.trim().to_string();
    let seen = {
        let kept = app.options.previews.lock().expect("option previews");
        kept.get(&id).cloned()
    };
    let Some(Held {
        intent: i,
        words,
        mode,
        bond: made_by,
        needs,
        excluded,
        at,
    }) = seen
    else {
        app.log(SEND, peer, "refused: no such preview");
        return again(AGAIN);
    };
    let spend = || {
        app.options
            .previews
            .lock()
            .expect("option previews")
            .remove(&id)
    };
    if made_by != bond {
        spend();
        app.log(SEND, peer, "refused: another session's preview");
        return again("This Preview was made in another sign-in: nothing is sent; preview again.");
    }
    if at.elapsed() >= KEPT_FOR {
        spend();
        return again(AGAIN);
    }
    if needs.iter().any(|n| n.proof()) && at.elapsed() >= PROOF_WITHIN {
        spend();
        return again(
            "Over your second line the proof is given within two minutes of the Preview: nothing is sent; preview again.",
        );
    }
    let before = app.host.engine.strategy_mode("me")?;
    if before != mode {
        spend();
        return again(&format!(
            "Your book is {} now; the Preview was for {}: nothing is sent; preview again.",
            before.as_str(),
            mode.as_str()
        ));
    }
    let (now_mode, live) = match ticket_side(&app)? {
        Ok(x) => x,
        Err(v) => return Ok(Json(starting(v))),
    };
    if now_mode != mode {
        spend();
        return again(&format!(
            "Your book is {} now; the Preview was for {}: nothing is sent; preview again.",
            now_mode.as_str(),
            mode.as_str()
        ));
    }
    let asks_tick = needs.iter().any(|n| !n.margin());
    let asks_margin = needs.contains(&Need::Margin);
    let asks_proof = needs.iter().any(|n| n.proof());
    let gave_proof = !Proof::none_given(&b.password, &b.key);
    let unearned = [
        (b.tick && !asks_tick, "a tick"),
        (b.margin_tick && !asks_margin, "a margin tick"),
        (b.go_ahead && excluded.is_none(), "a Go ahead"),
        (gave_proof && !asks_proof, "a proof"),
    ];
    if let Some((_, what)) = unearned.iter().find(|(x, _)| *x) {
        spend();
        app.log(
            SEND,
            peer,
            &format!("refused: {what} this Preview did not ask for"),
        );
        return Ok(Json(json!({
            "sent": false, "preview_again": true,
            "detail": format!("This Preview did not ask for {what}: nothing is sent; preview again."),
        })));
    }
    if asks_tick && !b.tick {
        return Ok(Json(json!({
            "sent": false, "need_tick": true,
            "detail": "Tick the box under the Preview to go on: nothing is sent yet.",
        })));
    }
    if asks_margin && !b.margin_tick {
        return Ok(Json(json!({
            "sent": false, "need_margin_tick": true,
            "detail": "Tick the margin box under the Preview to go on: nothing is sent yet.",
        })));
    }
    if excluded.is_some() && !b.go_ahead {
        return Ok(Json(json!({
            "sent": false, "need_go_ahead": true,
            "detail": format!("{} is on your exclusion list \"{}\". Press Go ahead to trade it once.", i.underlying, excluded.clone().unwrap_or_default()),
        })));
    }
    let mut proved = false;
    if asks_proof {
        if !gave_proof {
            return Ok(Json(json!({
                "sent": false, "need_proof": true,
                "detail": "Over your second line: Touch ID, a sign-in key or the password, then Send.",
            })));
        }
        prove(
            &app,
            peer,
            &headers,
            &proof_action(&id),
            Proof::new(b.password, b.key),
            SEND,
        )
        .await?;
        proved = true;
    }
    if spend().is_none() {
        return again(AGAIN);
    }
    let go = OptionGo::from_jeszie_with_margin(&id, b.tick, proved, b.margin_tick);
    let app2 = app.clone();
    let task = tokio::spawn(async move {
        let app = app2;
        let (h, k) = side_of(&app, &live);
        let key: &BookKey = k.as_deref().unwrap_or(&app.me);
        let mut given = None;
        if let Some(list) = &excluded {
            let (aid, _, _) = h.engine.add_allowance(
                "me",
                &i.underlying,
                &format!("Go ahead on the option ticket (\"{list}\")"),
                BY,
            )?;
            given = Some(aid);
        }
        let out = h.engine.submit_option(key, &i, &go).await;
        let refused = !matches!(out, Ok(Outcome::Sent { .. } | Outcome::Unknown { .. }));
        if let (Some(aid), true) = (given, refused) {
            let _ = h.engine.revoke_allowance(
                aid,
                &format!("allowance id {aid} taken back: the option send it was for did not go"),
                BY,
            );
        }
        let out = out?;
        let mut v = answer(&out, &words, mode);
        v["words"] = json!(words);
        v["mode"] = json!(mode.as_str());
        app.log(
            SEND,
            peer,
            &format!("{words}: {}", v["said"].as_str().unwrap_or_default()),
        );
        Ok::<Value, anyhow::Error>(v)
    });
    let v = task
        .await
        .map_err(|_| ApiError::bad("the send did not finish"))??;
    Ok(Json(v))
}

fn answer(out: &Outcome, words: &str, mode: Mode) -> Value {
    match out {
        Outcome::Sent {
            order_ref,
            broker_order_id,
            status,
        } => {
            let said = if status == "filled" {
                format!("Filled at IBKR: {words}. Reference {order_ref}.")
            } else {
                format!(
                    "Sent and working at IBKR: {words}. Reference {order_ref} (IBKR's app shows it)."
                )
            };
            json!({
                "sent": true, "order_ref": order_ref, "broker_order_id": broker_order_id,
                "status": status, "said": said,
                "src": format!("table option_orders, row order_ref={order_ref} mode={mode}"),
            })
        }
        Outcome::Skipped {
            order_ref,
            reason,
            detail,
            ..
        } => json!({
            "sent": false, "order_ref": order_ref, "reason": reason.as_str(), "detail": detail,
            "preview_again": detail.contains("preview again"),
            "said": format!("Not sent: {detail}"),
            "src": format!("table skips, rows order_ref={order_ref}"),
        }),
        Outcome::Unknown { order_ref, detail } => json!({
            "sent": true, "unknown": true, "order_ref": order_ref, "detail": detail,
            "said": format!("Sent, but IBKR gave no clear answer ({detail}). Look at Orders and at IBKR's own app before anything else: {order_ref} is never sent again."),
            "src": format!("table option_orders, row order_ref={order_ref} mode={mode}"),
        }),
    }
}

fn option_ref_ok(r: &str) -> bool {
    r.starts_with("meopt-")
        && r.len() <= 64
        && r.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

pub(crate) async fn cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<CancelBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not an option cancel: {}", e.body_text())))?;
    let r = b.order_ref.trim().to_string();
    if !option_ref_ok(&r) {
        return Err(ApiError::bad(
            "not an option order of your book: only your book's option orders are cancelled here",
        ));
    }
    let (mode, live) = match ticket_side(&app)? {
        Ok(x) => x,
        Err(v) => return Ok(Json(starting(v))),
    };
    let (h, k) = side_of(&app, &live);
    let key: &BookKey = k.as_deref().unwrap_or(&app.me);
    match h.engine.cancel_option(key, &r).await {
        Ok(words) => {
            app.log(CANCEL, peer, &format!("{r}: asked"));
            Ok(Json(json!({
                "cancelled": true, "order_ref": r, "said": words, "mode": mode.as_str(),
                "src": format!("table option_orders, row order_ref={r} mode={mode}"),
            })))
        }
        Err(e) => {
            app.log(CANCEL, peer, &format!("{r}: refused"));
            Ok(Json(json!({
                "cancelled": false, "order_ref": r, "said": format!("Not cancelled: {e}"),
            })))
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::proof::action;

    #[test]
    fn the_option_proofs_can_be_tapped() {
        for a in [
            super::proof_action("3f2a9c4e5b6d7081a2b3c4d5e6f70812"),
            crate::optionlimits::proof_action(),
        ] {
            assert!(action::well_formed(&a), "{a}");
            assert!(!action::password_only(&a), "{a}");
        }
    }
}
