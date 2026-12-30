use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use engine::{OrderPort, calendar};
use schwab::keep;
use schwab::market::{self, Lane, Market};
use schwab::trade::{
    self, Account, Confirmations, Door, Facts, Limits, Order, Position, Stop, Ticket,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Answer, ApiError, App, BY, Inner};

const ACCOUNTS_KEEP: Duration = Duration::from_secs(600);
const WORKING_BACK: chrono::Duration = chrono::Duration::days(185);
const WATCH_FOR: chrono::Duration = chrono::Duration::days(60);
const SETTLE_FOR: chrono::Duration = chrono::Duration::days(1);
const WATCH_EVERY: Duration = Duration::from_secs(60);
const JOURNAL_SHOWN: i64 = 30;
const JOB_FOR: Duration = Duration::from_secs(90);

const TWIN_FOR: chrono::Duration = chrono::Duration::minutes(2);
const RELEASE_AFTER: chrono::Duration = chrono::Duration::minutes(5);

#[derive(Default)]
pub struct TState {
    pub(crate) confs: Confirmations,
    accounts: Mutex<Option<(Instant, Vec<Account>)>>,
    orders: Mutex<HashMap<String, trade::KeptOrders>>,
    job: std::sync::Arc<tokio::sync::Mutex<()>>,
    release_after: Mutex<Option<chrono::Duration>>,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn schwab_replay_executions(
        &self,
        symbol: &str,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
        include_live: bool,
    ) -> Result<(Vec<crate::replays::BrokerExecution>, usize), String> {
        if !include_live {
            return Ok((vec![], 0));
        }
        let widen = chrono::Duration::days(1);
        let q_from = crate::replays::stamp_utc(from - widen);
        let q_to = crate::replays::stamp_utc(to + widen);
        let rows = self
            .store()
            .schwab_places_between(&q_from, &q_to)
            .map_err(|e| format!("Schwab executions unavailable: {e}"))?;
        let mut out = Vec::new();
        let mut skipped = 0usize;
        for r in rows {
            let raw_at = r.answered_at.unwrap_or(r.created_at);
            let Some(dt) = crate::replays::parse_broker_time(&raw_at) else {
                skipped += 1;
                continue;
            };
            if dt < from || dt > to {
                continue;
            }
            let Ok(body) = serde_json::from_str::<Value>(&r.body) else {
                skipped += 1;
                continue;
            };
            let Some(legs) = body["orderLegCollection"].as_array() else {
                continue;
            };
            if legs.len() != 1 {
                continue;
            }
            let leg = &legs[0];
            if leg["instrument"]["assetType"]
                .as_str()
                .is_some_and(|t| !t.eq_ignore_ascii_case("EQUITY"))
            {
                continue;
            }
            let Some(sym) = leg["instrument"]["symbol"].as_str() else {
                continue;
            };
            if !sym.eq_ignore_ascii_case(symbol) {
                continue;
            }
            let side = match leg["instruction"].as_str() {
                Some("BUY" | "BUY_TO_COVER") => "BUY",
                Some("SELL" | "SELL_SHORT") => "SELL",
                _ => continue,
            };
            let number = |v: &Value| {
                v.as_f64()
                    .or_else(|| v.as_str()?.parse::<f64>().ok())
                    .filter(|n| n.is_finite() && *n > 0.)
            };
            let Some(order_type) = body["orderType"].as_str() else {
                continue;
            };
            let Some(qty) = number(&leg["quantity"]) else {
                continue;
            };
            let account = if r.account.starts_with('…') && r.account.chars().count() <= 5 {
                r.account
            } else {
                String::new()
            };
            let latest_state = r.state.filter(|s| !s.is_empty() && s != &r.status);
            out.push(crate::replays::BrokerExecution {
                broker: "Schwab".into(),
                mode: "LIVE".into(),
                account,
                symbol: sym.to_ascii_uppercase(),
                side: side.into(),
                order_type: order_type.into(),
                qty,
                filled_qty: None,
                price: None,
                limit_price: number(&body["price"]),
                latest_limit_price: None,
                session: body["session"].as_str().unwrap_or_default().into(),
                state: if r.status == "ok" {
                    "PLACED".into()
                } else {
                    r.status.to_ascii_uppercase()
                },
                latest_state,
                commission: None,
                strategy: None,
                at: crate::replays::stamp_utc(dt),
                src: format!("schwab row {}", r.id),
            });
        }
        Ok((out, skipped))
    }

    #[doc(hidden)]
    pub async fn hold_schwab_ticket_for_tests(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.schwab.ticket.job.clone().lock_owned().await
    }

    #[doc(hidden)]
    pub fn set_schwab_release_after_for_tests(&self, d: chrono::Duration) {
        *self.schwab.ticket.release_after.lock().expect("release") = Some(d);
    }

    fn release_after(&self) -> chrono::Duration {
        self.schwab
            .ticket
            .release_after
            .lock()
            .expect("release")
            .unwrap_or(RELEASE_AFTER)
    }
}

fn ny_clock(stamp: &str) -> String {
    DateTime::parse_from_rfc3339(stamp)
        .map(|t| {
            let (_, tm) = calendar::ny(t.with_timezone(&Utc));
            format!("{} New York", tm.format("%-I:%M:%S %P"))
        })
        .unwrap_or_else(|_| stamp.to_string())
}

struct StoreJournal {
    store: std::sync::Arc<store::Store>,
    broken: bool,
    deaf: bool,
    steps: Mutex<HashMap<i64, (&'static str, String, String)>>,
}

impl trade::Journal for StoreJournal {
    fn before(&self, s: &trade::Step) -> Result<i64, String> {
        if self.broken {
            return Err("the store cannot take this write (a test's)".into());
        }
        let id = self
            .store
            .schwab_step_known(
                s.kind,
                &s.account,
                &s.account_key,
                &s.what,
                &s.body,
                s.order_id.as_deref(),
                &s.known,
                s.watcher,
            )
            .map_err(|e| format!("{e:#}"))?;
        self.steps
            .lock()
            .expect("steps")
            .insert(id, (s.kind, s.account.clone(), s.what.clone()));
        Ok(id)
    }

    fn after(&self, id: i64, a: &trade::After) -> Result<(), String> {
        if self.deaf {
            return Err("the store cannot take this write (a test's)".into());
        }
        self.store
            .schwab_answer(
                id,
                a.status,
                a.http,
                a.order_id.as_deref(),
                a.state.as_deref(),
                &a.words,
            )
            .map_err(|e| format!("{e:#}"))?;
        let step = self.steps.lock().expect("steps").remove(&id);
        if let Some((kind, account, what)) = step
            && kind != "read"
        {
            let _ = self.store.insert_change(
                &format!("Schwab {kind} ({account})"),
                "",
                &format!(
                    "{what}: {}{}{}",
                    a.status,
                    a.order_id
                        .as_deref()
                        .map(|o| format!(", order {o}"))
                        .unwrap_or_default(),
                    if a.words.is_empty() {
                        String::new()
                    } else {
                        format!(". {}", a.words)
                    }
                ),
                BY,
            );
        }
        Ok(())
    }

    fn taken(&self, account_key: &str) -> Vec<String> {
        self.store.schwab_taken_ids(account_key).unwrap_or_default()
    }

    fn twin(&self, account_key: &str, body: &str) -> Result<Option<String>, String> {
        let now = Utc::now();
        let r = self
            .store
            .schwab_twin(
                account_key,
                body,
                &store::stamp(now - TWIN_FOR),
                &store::stamp(now - SETTLE_FOR),
            )
            .map_err(|e| format!("{e:#}"))?;
        Ok(r.map(|r| {
            let at = ny_clock(&r.created_at);
            if r.status == "unclear" && r.order_id.is_none() {
                format!("at {at} and its answer is still not clear")
            } else {
                format!("at {at}, less than two minutes ago")
            }
        }))
    }
}

fn trading_text(on: bool, s: &store::Signed) -> String {
    let base = format!("schwab_trading|{on}|{}|{}", s.by, s.at);
    match s.counter {
        Some(n) => format!("{base}|{n}"),
        None => base,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Current,
    Older,
    Forged,
    Unknown,
}

const OLDER: &str = "is older than the number kept beside the Schwab keys (a copy of the store put back, or a row from before this build): it reads as";

const TRADING_OFF: &str = "Schwab trading is off: turn it on on Setup (SCHWAB TRADING, with your screen password). Cancel of a working order always works.";

/// The highest numbers the Limits page keeps: past a number a buy is noted, not refused.
const MAX_ORDER_CENTS: i64 = 500_000;
const MAX_PER_DAY: i64 = 50;

fn limits_ok(l: &store::SchwabLimits) -> bool {
    (0..=MAX_ORDER_CENTS).contains(&l.per_order_cents)
        && (0..=MAX_PER_DAY).contains(&l.per_day)
        && l.far_pct.is_finite()
        && (0.5..=50.0).contains(&l.far_pct)
}

fn limits_text(l: &store::SchwabLimits, s: &store::Signed) -> String {
    let base = format!(
        "schwab_limits|{}|{}|{}|{}|{}",
        l.per_order_cents, l.per_day, l.far_pct, s.by, s.at
    );
    match s.counter {
        Some(n) => format!("{base}|{n}"),
        None => base,
    }
}

fn limits_of(l: store::SchwabLimits) -> Limits {
    Limits {
        per_order_cents: l.per_order_cents,
        per_day: u32::try_from(l.per_day).unwrap_or(0),
        far_pct: l.far_pct,
    }
}

struct Why {
    words: String,
    paced: bool,
}

impl Why {
    fn paced(words: String) -> Self {
        Self { words, paced: true }
    }

    fn of(what: &str, p: &market::Problem) -> Self {
        Self {
            words: format!("{what}: {}", p.words()),
            paced: trade::held_by_pace(p),
        }
    }
}

impl From<String> for Why {
    fn from(words: String) -> Self {
        Self {
            words,
            paced: false,
        }
    }
}

impl From<&str> for Why {
    fn from(w: &str) -> Self {
        w.to_string().into()
    }
}

impl From<Why> for String {
    fn from(w: Why) -> Self {
        w.words
    }
}

struct Read {
    accounts: Vec<Account>,
    account: Account,
    positions: Vec<Position>,
    orders: Vec<Order>,
    orders_cut: bool,
    quote: Option<market::Quote>,
    named: Option<Result<market::Named, Why>>,
    account_facts: trade::AccountFacts,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn journal(&self) -> StoreJournal {
        StoreJournal {
            store: self.host.engine.store.clone(),
            broken: self.fault("schwab step").is_err(),
            deaf: self.fault("schwab answer").is_err(),
            steps: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn schwab_trading_on(&self) -> bool {
        let Ok(Some((on, s))) = self.store().schwab_trading() else {
            return false;
        };
        on && self.standing(keep::Counted::Trading, &trading_text(on, &s), &s) == Standing::Current
    }

    fn standing(&self, which: keep::Counted, text: &str, s: &store::Signed) -> Standing {
        let (Some(k), Some(n)) = (
            engine::seal::key_if_present(&self.root),
            keep::count(&self.root, which),
        ) else {
            return Standing::Unknown;
        };
        if engine::seal::hmac_hex(&k, text.as_bytes()) != s.sig {
            Standing::Forged
        } else if s.counter == Some(n) {
            Standing::Current
        } else {
            Standing::Older
        }
    }

    fn older_words(&self) -> Vec<String> {
        let mut out = vec![];
        if let Ok(Some((true, s))) = self.store().schwab_trading()
            && self.standing(keep::Counted::Trading, &trading_text(true, &s), &s) == Standing::Older
        {
            out.push(format!(
                "SCHWAB TRADING's row {OLDER} off. Turn it on again with your screen password if you mean to trade."
            ));
        }
        if let Ok(Some((l, s))) = self.store().schwab_limits_row()
            && self.standing(keep::Counted::Limits, &limits_text(&l, &s), &s) == Standing::Older
        {
            out.push(format!(
                "Your Schwab limits' row {OLDER} the starting limits ($500 an order, 10 a day). Set them again on the Limits page if you want others."
            ));
        }
        out
    }

    fn next_count(&self, which: keep::Counted) -> Result<(i64, i64), ApiError> {
        let was = keep::count(&self.root, which).ok_or_else(|| {
            ApiError::bad(
                "the number kept beside the Schwab keys could not be read: nothing was changed",
            )
        })?;
        let n = was + 1;
        keep::set_count(&self.root, which, n)
            .map_err(|e| ApiError::bad(format!("{e}: nothing was changed")))?;
        Ok((n, was))
    }

    fn ny_day_start(&self) -> String {
        let (d, _) = calendar::ny(self.host.now());
        store::stamp(calendar::ny_time(d, 0, 0))
    }

    fn limit_day_start(&self) -> String {
        let now = self.host.now();
        calendar::limit_day_start(now).map_or_else(|| self.ny_day_start(), store::stamp)
    }

    fn sent_today(&self) -> u32 {
        self.store()
            .schwab_sent_since(&self.limit_day_start())
            .map_or(trade::NOT_COUNTED, |n| {
                u32::try_from(n).unwrap_or(trade::NOT_COUNTED)
            })
    }

    fn ticket_limits(&self) -> Result<Limits, String> {
        let row = self
            .fault("schwab limits read")
            .map_err(|e| format!("{e:#}"))
            .and_then(|_| self.store().schwab_limits_row().map_err(|e| format!("{e:#}")))
            .map_err(|e| {
                format!("your Schwab limits could not be read ({e}): nothing goes to Schwab until they can")
            })?;
        let Some((l, s)) = row else {
            return Ok(limits_of(store::SchwabLimits::default()));
        };
        match self.standing(keep::Counted::Limits, &limits_text(&l, &s), &s) {
            Standing::Current if limits_ok(&l) => Ok(limits_of(l)),
            Standing::Older => Ok(limits_of(store::SchwabLimits::default())),
            Standing::Unknown => Err("your Schwab limits could not be checked (the seal key or the number kept beside the Schwab keys could not be read): nothing goes to Schwab until they can".into()),
            _ => Err("your Schwab limits were changed around the program (their row is not as the Limits page wrote it): set them again on the Limits page; nothing goes to Schwab until then".into()),
        }
    }

    fn ticket_accounts(&self, door: &Door, for_cancel: bool) -> Result<Vec<Account>, Why> {
        let kept = self
            .schwab
            .ticket
            .accounts
            .lock()
            .expect("accounts")
            .clone()
            .filter(|(_, l)| !l.is_empty());
        if let Some((at, l)) = &kept
            && at.elapsed() < ACCOUNTS_KEEP
        {
            return Ok(l.clone());
        }
        let l = match door.accounts(Utc::now()) {
            Ok(l) => l,
            Err(p) if trade::held_by_pace(&p) => match kept {
                Some((_, l)) if for_cancel => return Ok(l),
                _ => return Err(Why::paced(p.words())),
            },
            Err(p) => return Err(Why::from(p.words())),
        };
        if l.is_empty() {
            return Err("Schwab lists no account for this sign-in".into());
        }
        *self.schwab.ticket.accounts.lock().expect("accounts") = Some((Instant::now(), l.clone()));
        Ok(l)
    }

    fn ticket_read(
        &self,
        door: &Door,
        key: Option<&str>,
        symbol: Option<&str>,
    ) -> Result<Read, Why> {
        let accounts = self.ticket_accounts(door, false)?;
        let Some(account) = key.and_then(|k| trade::pick(&accounts, k)).cloned() else {
            return Err("that account is not one Schwab lists now: pick it again".into());
        };
        let now = Utc::now();
        let (positions, account_facts) = door
            .holdings(&account, now)
            .map_err(|p| Why::of("positions not read", &p))?;
        let kept = &self.schwab.ticket.orders;
        let was = kept.lock().expect("orders").get(&account.key).cloned();
        let read = door
            .orders_again(
                &account,
                now - WORKING_BACK,
                now + chrono::Duration::days(1),
                now,
                was,
            )
            .map_err(|p| Why::of("orders not read", &p))?;
        kept.lock()
            .expect("orders")
            .insert(account.key.clone(), read.clone());
        let named = symbol.map(|s| self.ticket_named(door, s));
        Ok(Read {
            accounts,
            account,
            positions,
            orders_cut: read.cut(),
            orders: read.orders,
            quote: read_named(&named).and_then(|n| n.quote.clone()),
            named,
            account_facts,
        })
    }

    fn ticket_named(&self, door: &Door, symbol: &str) -> Result<market::Named, Why> {
        let m = Market {
            root: door.root,
            client: door.client,
            lanes: door.lanes.ok_or("no lanes")?,
        };
        m.named(symbol, door.lane, Utc::now())
            .map_err(|p| Why::of("Schwab's quote could not be read", &p))
    }

    fn quote_age(&self, at_ms: Option<i64>) -> Option<i64> {
        at_ms.map(|ms| crate::schwab_market::age_s(self.host.now(), ms).max(0))
    }

    fn facts(&self, r: &Read, symbol: &str) -> Result<Facts, String> {
        let (long, short) = trade::held(&r.positions, symbol);
        let limits = self.ticket_limits();
        let shown = shown(symbol);
        Ok(Facts {
            security: read_named(&r.named)
                .map(|n| n.words())
                .filter(|w| !w.is_empty())
                .map_or_else(|| shown.clone(), |w| format!("{shown} ({w})")),
            instrument: r
                .named
                .as_ref()
                .map(|g| g.as_ref().cloned().map_err(|w| w.words.clone())),
            long,
            short,
            working_sell: trade::working_sell(&r.orders, symbol),
            orders_cut: r.orders_cut,
            bid: r.quote.as_ref().and_then(|q| q.bid),
            ask: r.quote.as_ref().and_then(|q| q.ask),
            quote_age: r.quote.as_ref().and_then(|q| self.quote_age(q.quote_time)),
            realtime: r.quote.as_ref().and_then(|q| q.realtime),
            regular: calendar::is_open(self.host.now()),
            today: self.sent_today(),
            limits: limits.clone().unwrap_or_default(),
            limits_problem: limits.err(),
            date: calendar::ny(self.host.now()).0,
        })
    }
}

/// A sale here is always of what is held, so it is never held by the pace; a buy keeps it.
fn lane_of(side: trade::Side) -> Lane {
    match side {
        trade::Side::Sell => Lane::Exit,
        trade::Side::Buy => Lane::Ticket,
    }
}

async fn with_door<P, M, T>(
    app: &App<P, M>,
    lane: Lane,
    f: impl FnOnce(&Door, &Inner<P, M>) -> T + Send + 'static,
) -> Result<T, ApiError>
where
    P: OrderPort + 'static,
    M: Messenger + Clone + 'static,
    T: Send + 'static,
{
    crate::schwab_page::before_read(app).await;
    let a = app.clone();
    let job = tokio::task::spawn_blocking(move || {
        let journal = a.journal();
        let mut client = a.schwab.client();
        if lane == Lane::Exit {
            client = client.for_exits();
        }
        let lanes = a.schwab.market.lanes();
        lanes.set_others(a.schwab.helper.recent());
        let door = Door {
            root: &a.root,
            client: &client,
            journal: &journal,
            lanes: Some(&lanes),
            lane,
        };
        f(&door, &a)
    });
    job.await.map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the Schwab step did not finish: read the orders back before anything else",
        )
    })
}

/// One Schwab account's holdings and balances, read for the Accounts page through the ticket's
/// own door and its kept account list. Reads only.
pub(crate) struct SchwabSeen {
    pub key: String,
    pub masked: String,
    pub facts: Result<
        (
            Vec<crate::accounts::SchwabHolding>,
            crate::accounts::SchwabMoney,
        ),
        String,
    >,
}

/// The kinds of holding Schwab prices per share.
const PER_SHARE: [&str; 4] = ["EQUITY", "ETF", "MUTUAL_FUND", "COLLECTIVE_INVESTMENT"];

/// The shares one unit stands for. Schwab does not say whether an option's average is per share
/// or per contract, a bond's can be per 100 of face value, and a new word can be anything: none
/// of these gets a cost or a profit worked out.
fn shares_per(asset: &str) -> Option<f64> {
    PER_SHARE
        .iter()
        .any(|k| asset.eq_ignore_ascii_case(k))
        .then_some(1.0)
}

pub(crate) async fn accounts_seen<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Result<Vec<SchwabSeen>, String> {
    if !market::signed_in(&app.root, Utc::now()) {
        return Err("Schwab is signed out: sign in on Setup".into());
    }
    with_door(app, Lane::Rest, |door, a| {
        let accounts = a.ticket_accounts(door, false).map_err(String::from)?;
        Ok(accounts
            .iter()
            .map(|acct| SchwabSeen {
                key: acct.key.clone(),
                masked: acct.masked.clone(),
                facts: door
                    .holdings(acct, Utc::now())
                    .map(|(p, f)| {
                        (
                            p.iter()
                                .map(|x| crate::accounts::SchwabHolding {
                                    symbol: x.symbol.clone(),
                                    qty: x.long - x.short,
                                    per: shares_per(&x.asset),
                                    average: x.average,
                                    market_value: x.market_value,
                                    day_pl: x.day_pl,
                                })
                                .collect(),
                            crate::accounts::SchwabMoney {
                                kind: f.kind,
                                cash: f.cash,
                                buying_power: f.buying_power,
                            },
                        )
                    })
                    .map_err(|p| p.words()),
            })
            .collect())
    })
    .await
    .map_err(|e| e.1)?
}

async fn tell<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    text: String,
) {
    let h = app.host.clone();
    let _ = tokio::task::spawn_blocking(move || h.notify(&text)).await;
}

fn session<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    headers: &HeaderMap,
) -> Result<String, ApiError> {
    app.require(headers)?;
    app.token(headers)
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))
}

fn body<T>(b: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    b.map(|Json(x)| x).map_err(|_| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Reload this page: the program was updated",
        )
    })
}

pub(crate) async fn turn<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Result<tokio::sync::OwnedMutexGuard<()>, ApiError> {
    match tokio::time::timeout(JOB_FOR, app.schwab.ticket.job.clone().lock_owned()).await {
        Ok(g) => Ok(g),
        Err(_) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "an earlier Schwab ticket step is still running: wait, then Refresh",
        )),
    }
}

fn account_words(a: &Account, f: &trade::AccountFacts) -> String {
    match &f.kind {
        Some(k) => format!("{} ({k})", a.masked),
        None => a.masked.clone(),
    }
}

fn read_named(n: &Option<Result<market::Named, Why>>) -> Option<&market::Named> {
    n.as_ref().and_then(|r| r.as_ref().ok())
}

fn shown(symbol: &str) -> String {
    symbol.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn order_json(o: &Order, names: &[market::Named]) -> Value {
    let mut v = serde_json::to_value(o).unwrap_or_default();
    v["shown"] = json!(shown(&o.symbol));
    v["named"] = json!(named_words(&o.symbol, names));
    v
}

fn named_words(symbol: &str, names: &[market::Named]) -> Option<String> {
    if let (false, Some(o)) = (trade::stock_ok(symbol), trade::osi(symbol)) {
        let under = names
            .iter()
            .find(|n| n.symbol == o.underlying)
            .and_then(|n| n.name.clone());
        return Some(match under {
            Some(u) => format!("on {u} · Option"),
            None => "Option".to_string(),
        });
    }
    names
        .iter()
        .find(|n| n.symbol == symbol && n.known)
        .map(market::Named::words)
        .filter(|w| !w.is_empty())
}

fn instrument_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    symbol: &str,
    option: bool,
    got: Result<&market::Named, &str>,
) -> Value {
    let shown = shown(symbol);
    let mut v = json!({"symbol": symbol, "shown": shown});
    match got {
        Err(why) => {
            v["problem"] = json!(why);
        }
        Ok(n) => {
            v["known"] = json!(n.known);
            v["name"] = json!(n.name);
            v["kind"] = json!(market::kind_words(
                n.main_type.as_deref(),
                n.sub_type.as_deref()
            ));
            v["exchange"] = json!(n.exchange);
            v["underlying_name"] = json!(n.underlying_name);
            v["words"] = json!(n.words());
            match trade::verdict(&shown, n, option) {
                trade::Verdict::Fine => {}
                trade::Verdict::Refuse(w) => v["cannot"] = json!(w),
                trade::Verdict::Ask(w) => v["ask"] = json!(w),
            }
            v["quote"] = json!(n.quote.as_ref().map(|q| json!({
                "bid": q.bid, "ask": q.ask, "last": q.last,
                "quote_at": q.quote_time.and_then(DateTime::<Utc>::from_timestamp_millis).map(|t| t.to_rfc3339()),
                "quote_time": q.quote_time,
                "age_s": app.quote_age(q.quote_time),
                "realtime": q.realtime,
            })));
        }
    }
    v
}

fn src(what: &str) -> String {
    format!("Schwab's {what}, read for this page through the ticket's door; shown only, never kept")
}

#[derive(Deserialize)]
pub struct ViewQ {
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    option: Option<u8>,
}

pub async fn view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ViewQ>,
) -> Answer {
    app.require(&headers)?;
    let limits = app.ticket_limits();
    let drafts = app.store().schwab_drafts().unwrap_or_default();
    let unclear: Value = match app
        .store()
        .schwab_unclear(&store::stamp(Utc::now() - SETTLE_FOR))
    {
        Ok(rows) => json!(
            rows.iter()
                .map(|r| {
                    let took = r.kind == "place" && r.http.is_some_and(|h| (200..300).contains(&h));
                    let from = DateTime::parse_from_rfc3339(&r.created_at)
                        .ok()
                        .map(|t| t.with_timezone(&Utc) + app.release_after());
                    json!({
                        "id": r.id,
                        "kind": r.kind,
                        "account": r.account,
                        "what": r.what,
                        "at": ny_clock(&r.created_at),
                        "order_id": r.order_id,
                        "state": r.state,
                        "answer": r.answer,
                        "took": took,
                        "releasable": r.kind == "place" && r.order_id.is_none() && !took
                            && from.is_some_and(|f| Utc::now() >= f),
                        "release_from": from.map(|f| ny_clock(&store::stamp(f))),
                    })
                })
                .collect::<Vec<_>>()
        ),
        Err(e) => {
            json!([{"kind": "store", "what": format!("the store could not be read ({e:#})"), "at": ""}])
        }
    };
    let watched = match app
        .store()
        .schwab_watched_since(&store::stamp(Utc::now() - SETTLE_FOR))
    {
        Ok((n, Some(last))) if n > 0 => json!({"times": n, "last": ny_clock(&last)}),
        _ => Value::Null,
    };
    let journal: Vec<Value> = app
        .store()
        .schwab_steps(JOURNAL_SHOWN)
        .unwrap_or_default()
        .iter()
        .map(|r| {
            json!({
                "id": r.id,
                "at": ny_clock(&r.created_at),
                "kind": r.kind,
                "account": r.account,
                "what": r.what,
                "status": r.status,
                "answered": r.answered_at.is_some(),
                "http": r.http,
                "order_id": r.order_id,
                "state": r.state,
                "answer": r.answer,
            })
        })
        .collect();
    let base = json!({
        "trading_on": app.schwab_trading_on(),
        "journal": journal,
        "watched": watched,
        "limits": limits.as_ref().ok(),
        "limits_problem": limits.as_ref().err(),
        "today_count": app.sent_today(),
        "regular": calendar::is_open(app.host.now()),
        "phase": crate::schwab_market::phase(app.host.now()),
        "day": calendar::ny(app.host.now()).0.to_string(),
        "drafts": drafts,
        "unclear": unclear,
        "confirm_left": app.schwab.ticket.confs.live_for(Instant::now()),
    });
    if !market::signed_in(&app.root, Utc::now()) {
        let mut v = base;
        v["signed_in"] = json!(false);
        v["problem"] = json!("Schwab is signed out: sign in on Setup");
        return Ok(Json(v));
    }
    let option = q.option == Some(1);
    let symbol = match q.symbol.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(s) if option => Some(
            trade::osi(s)
                .ok_or_else(|| ApiError::bad("not an option symbol"))?
                .symbol(),
        ),
        Some(s) => {
            let s = s.to_ascii_uppercase();
            if !trade::stock_ok(&s) {
                return Err(ApiError::bad("not a stock or fund symbol"));
            }
            Some(s)
        }
    };
    let key = q.account.clone();
    let sym = symbol.clone();
    let r = with_door(&app, Lane::Rest, move |door, a| {
        let accounts = a.ticket_accounts(door, false)?;
        if key
            .as_deref()
            .and_then(|k| trade::pick(&accounts, k))
            .is_none()
        {
            return Ok(Err(accounts
                .iter()
                .map(|x| json!({"key": x.key, "masked": x.masked}))
                .collect::<Vec<_>>()));
        }
        let r = a.ticket_read(door, key.as_deref(), None)?;
        let named = sym
            .as_deref()
            .map(|s| a.ticket_named(door, s).map_err(|w| w.words));
        let mut wanted: Vec<String> = vec![];
        let syms = r
            .positions
            .iter()
            .map(|p| p.symbol.as_str())
            .chain(r.orders.iter().map(|o| o.symbol.as_str()));
        for s in syms {
            let s = match trade::osi(s) {
                Some(o) if !trade::stock_ok(s) => o.underlying,
                _ => s.to_string(),
            };
            if trade::stock_ok(&s) && !wanted.contains(&s) {
                wanted.push(s);
            }
        }
        wanted.truncate(market::QUOTES_MAX);
        let names = if wanted.is_empty() {
            vec![]
        } else {
            Market {
                root: door.root,
                client: door.client,
                lanes: door.lanes.ok_or("no lanes")?,
            }
            .named_list(&wanted, Lane::Rest, Utc::now())
            .unwrap_or_default()
        };
        Ok::<_, String>(Ok((r, names, named)))
    })
    .await?;
    let mut v = base;
    v["signed_in"] = json!(true);
    match r {
        Err(e) => {
            v["problem"] = json!(e);
        }
        Ok(Err(accounts)) => {
            v["accounts"] = json!(accounts);
            v["account"] = Value::Null;
            v["pick"] = json!(true);
        }
        Ok(Ok((r, names, named))) => {
            let now = app.host.now();
            let activity = app.store().ticket_guard_activity(
                store::TicketGuardBook::Schwab,
                &r.account.key,
                &crate::ticket_guard::day_start(now),
                &crate::ticket_guard::after_close(now),
                &Default::default(),
            )?;
            let risk = crate::ticket_guard::RiskFacts::at(now, activity);
            v["risk_status"] =
                json!(crate::ticket_guard::status(app.store(), &risk).map_err(ApiError::bad)?);
            let day = app.limit_day_start();
            let working: Vec<Value> = r
                .orders
                .iter()
                .filter(|o| !trade::is_final(&o.status))
                .map(|o| order_json(o, &names))
                .collect();
            let today: Vec<Value> = r
                .orders
                .iter()
                .filter(|o| {
                    o.entered
                        .as_deref()
                        .and_then(trade::entered_at)
                        .is_some_and(|t| store::stamp(t) >= day)
                })
                .map(|o| order_json(o, &names))
                .collect();
            let positions: Vec<Value> = r
                .positions
                .iter()
                .map(|p| {
                    let mut x = serde_json::to_value(p).unwrap_or_default();
                    x["shown"] = json!(p.symbol.split_whitespace().collect::<Vec<_>>().join(" "));
                    x["named"] = json!(named_words(&p.symbol, &names));
                    if let Some(qt) = names
                        .iter()
                        .find(|n| n.symbol == p.symbol)
                        .and_then(|n| n.quote.as_ref())
                    {
                        x["last"] = json!(qt.last);
                        x["quote_time"] = json!(qt.quote_time);
                        x["realtime"] = json!(qt.realtime);
                        x["age_s"] = json!(app.quote_age(qt.quote_time));
                        x["net_change"] = json!(qt.net_change);
                        x["net_pct"] = json!(qt.net_pct);
                    }
                    x
                })
                .collect();
            v["accounts"] = json!(
                r.accounts
                    .iter()
                    .map(|a| json!({"key": a.key, "masked": a.masked}))
                    .collect::<Vec<_>>()
            );
            v["account"] = json!({"key": r.account.key, "masked": r.account.masked, "type": r.account_facts.kind,
                "cash": r.account_facts.cash, "buying_power": r.account_facts.buying_power});
            v["positions"] = json!(positions);
            v["positions_fresh"] = json!(true);
            v["working"] = json!(working);
            v["today"] = json!(today);
            v["orders_cut"] = json!(r.orders_cut);
            v["src"] = json!({
                "positions": src("positions (GET accounts/{account}?fields=positions)"),
                "orders": "Schwab's orders of the last six months (GET accounts/{account}/orders), read for this page through the ticket's door; those that ended are kept in memory for a day and not asked again",
                "quote": src("quotes (GET marketdata/v1/quotes)"),
            });
            if let Some(s) = &symbol {
                let (long, short) = trade::held(&r.positions, s);
                let working_sell = trade::working_sell(&r.orders, s);
                let o = if option { trade::osi(s) } else { None };
                let mut i = instrument_json(
                    &app,
                    s,
                    option,
                    match &named {
                        Some(Ok(n)) => Ok(n),
                        Some(Err(w)) => Err(w.as_str()),
                        None => Err("not read"),
                    },
                );
                let more = json!({
                    "option": o.as_ref().map(|o| json!({
                        "underlying": o.underlying,
                        "expiration": o.expiration.format("%Y-%m-%d").to_string(),
                        "days": (o.expiration - calendar::ny(app.host.now()).0).num_days(),
                        "strike": o.strike(),
                        "put_call": if o.call { "CALL" } else { "PUT" },
                    })),
                    "held": {"long": long, "short": short, "working_sell": working_sell, "free": (long - working_sell).max(0.0)},
                });
                for k in ["option", "held"] {
                    i[k] = more[k].clone();
                }
                if let Some(w) = named
                    .as_ref()
                    .filter(|_| long > 0.0)
                    .and_then(|g| trade::sale_note(&shown(s), g, option, long))
                {
                    i["sale"] = json!(w);
                }
                v["instrument"] = i;
            }
        }
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct InstrumentQ {
    symbol: String,
    #[serde(default)]
    option: Option<u8>,
}

pub async fn instrument<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<InstrumentQ>,
) -> Answer {
    app.require(&headers)?;
    let option = q.option == Some(1);
    let typed = q.symbol.trim().to_string();
    if typed.is_empty() || typed.len() > 32 {
        return Err(ApiError::bad("a symbol"));
    }
    let symbol = if option {
        match trade::osi(&typed) {
            Some(o) => o.symbol(),
            None => {
                return Ok(Json(
                    json!({"symbol": typed, "shown": typed, "cannot": "not an option symbol"}),
                ));
            }
        }
    } else {
        let s = typed.to_ascii_uppercase();
        if !trade::stock_ok(&s) {
            return Ok(Json(
                json!({"symbol": s, "shown": shown(&s), "cannot": trade::shape_stop(&s)}),
            ));
        }
        s
    };
    if !market::signed_in(&app.root, Utc::now()) {
        return Ok(Json(
            json!({"symbol": symbol, "shown": shown(&symbol), "problem": "Schwab is signed out: sign in on Setup"}),
        ));
    }
    let sym = symbol.clone();
    let got = with_door(&app, Lane::Rest, move |door, a| {
        a.ticket_named(door, &sym).map_err(|w| w.words)
    })
    .await?;
    let mut v = match &got {
        Ok(n) => instrument_json(&app, &symbol, option, Ok(n)),
        Err(w) => instrument_json(&app, &symbol, option, Err(w.as_str())),
    };
    v["src"] = json!(src(
        "quotes with their reference part (GET marketdata/v1/quotes)"
    ));
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewBody {
    account: String,
    ticket: Ticket,
    #[serde(default)]
    sure: bool,
    #[serde(default)]
    stop_price: Option<String>,
}

fn schwab_entry(built: &trade::Built, quote: Option<&market::Quote>) -> Option<f64> {
    built.price.map(|p| p as f64 / 10_000.0).or_else(|| {
        quote
            .and_then(|q| q.ask)
            .filter(|p| p.is_finite() && *p > 0.0)
    })
}

/// Whether the order opens or adds to a position, by the shared exit test.
fn schwab_opening(built: &trade::Built, f: &Facts) -> bool {
    use crate::broker::{Effect, Side, Standing, effect};
    let u = |x: f64| (x * 1e9).round() as i128;
    let held = Standing {
        long: u(f.long),
        short: u(f.short),
        selling: u(f.working_sell),
        buying: None,
    };
    let side = match built.side {
        trade::Side::Buy => Side::Buy,
        trade::Side::Sell => Side::Sell,
    };
    let q = i128::from(built.quantity.units()) * 100_000;
    effect(side, Some(q), &held, false) == Effect::Opening
}

fn schwab_pos_guard(read: &Read, symbol: &str) -> crate::ticket_guard::PositionGuard {
    let bare = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let want = bare(symbol);
    let mut held_qty = 0.0f64;
    let mut cost_sum = 0.0f64;
    let mut cost_qty = 0.0f64;
    let mut mv_sum = 0.0f64;
    let mut mv_qty = 0.0f64;
    for p in read
        .positions
        .iter()
        .filter(|p| bare(&p.symbol) == want && p.long > 0.0)
    {
        held_qty += p.long;
        if let Some(a) = p.average.filter(|a| a.is_finite() && *a > 0.0) {
            cost_sum += a * p.long;
            cost_qty += p.long;
        }
        if let Some(mv) = p.market_value.filter(|m| m.is_finite() && *m > 0.0) {
            mv_sum += mv;
            mv_qty += p.long;
        }
    }
    let avg_cost = (cost_qty > 0.0).then_some(cost_sum / cost_qty);
    let quote_px = read
        .quote
        .as_ref()
        .and_then(|q| q.last.or(q.bid).or(q.ask))
        .filter(|p| p.is_finite() && *p > 0.0);
    let current_price = (mv_qty > 0.0)
        .then_some(mv_sum / mv_qty)
        .filter(|p| p.is_finite() && *p > 0.0)
        .or(quote_px);
    crate::ticket_guard::PositionGuard {
        held_qty,
        avg_cost,
        current_price,
        fresh: true,
    }
}

fn schwab_risk_facts<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    account_key: &str,
    built: &trade::Built,
    read: Option<&Read>,
    value_cents: Option<i64>,
) -> Result<crate::ticket_guard::RiskFacts, String> {
    let mut facts = crate::broker::risk_today(
        app.store(),
        store::TicketGuardBook::Schwab,
        account_key,
        &Default::default(),
        app.host.now(),
    )?;
    facts.buying_power = read.and_then(|r| r.account_facts.buying_power);
    facts.order_value = value_cents.map(|v| v as f64 / 100.0);
    facts.market = built.kind == trade::Kind::Market;
    facts.quote_age_s = read
        .and_then(|r| r.quote.as_ref())
        .and_then(|q| app.quote_age(q.quote_time));
    Ok(facts)
}

pub async fn preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<PreviewBody>, JsonRejection>,
) -> Answer {
    let session = session(&app, &headers)?;
    let b = body(b)?;
    app.schwab.ticket.confs.end();
    if !app.schwab_trading_on() {
        app.log("/api/schwab/ticket/preview", peer, "Schwab trading is off");
        return Ok(Json(json!({"ok": false, "refused": TRADING_OFF})));
    }
    let _turn = turn(&app).await?;
    let lane = lane_of(b.ticket.side);
    let r = with_door(&app, lane, move |door, a| {
        let built = trade::build(&b.ticket)?;
        let read = a.ticket_read(door, Some(&b.account), Some(&built.symbol))?;
        let facts = a.facts(&read, &built.symbol)?;
        match trade::check(&b.ticket, &facts, b.sure) {
            Err(Stop::AskSure(w)) => Ok(json!({"ok": false, "ask_sure": w})),
            Err(Stop::Refused(w)) => Ok(json!({"ok": false, "refused": w})),
            Ok(mut c) => {
                if !b.ticket.option && schwab_opening(&c.built, &facts) {
                    let pos = schwab_pos_guard(&read, &c.built.symbol);
                    let entry = schwab_entry(&c.built, read.quote.as_ref());
                    let risk = schwab_risk_facts(
                        a,
                        &read.account.key,
                        &c.built,
                        Some(&read),
                        c.value_cents,
                    )?;
                    if let Err(w) = crate::ticket_guard::check_buy_risk(
                        a.store(),
                        &c.built.symbol,
                        b.stop_price.as_deref(),
                        Some(&pos),
                        entry,
                        &risk,
                    ) {
                        return Ok(json!({"ok": false, "refused": w}));
                    }
                }
                if let Some(w) = read_named(&read.named).map(market::Named::words).filter(|w| !w.is_empty()) {
                    c.built.what = format!("{} · {w}", c.built.what);
                }
                let account_words = account_words(&read.account, &read.account_facts);
                let note_over = c.built.opening().then_some(facts.limits.per_order_cents);
                let p = door.preview(&read.account, &c, &session, note_over, &a.schwab.ticket.confs, Utc::now());
                let passed = p.preview_only.is_some() && p.problem.is_none() && p.rejects.is_empty();
                let qty = c.built.quantity.units() as f64 / 10_000.0;
                let fees_est = (p.commission.is_none() && p.fees.is_none()).then(|| {
                    crate::fees::schwab_estimate(
                        c.built.side == schwab::trade::Side::Sell,
                        qty,
                        c.built.option.as_ref().map(|_| qty),
                        c.value_cents.map(|v| v as f64 / 100.0),
                        read_named(&read.named).and_then(|n| n.exchange.as_deref()),
                        Utc::now(),
                    )
                    .json()
                });
                let mut v = json!({
                    "ok": p.confirm.is_some() || passed,
                    "account_words": account_words,
                    "preview": p,
                    "notes": c.notes,
                    "value_cents": c.value_cents,
                    "confirm_for": trade::CONFIRM_FOR.as_secs(),
                    "src": src("preview (POST accounts/{account}/previewOrder): its answer as given"),
                });
                if let Some(f) = fees_est {
                    v["fees_est"] = f;
                }
                if let Some(w) = c.over {
                    v["limit_note"] = json!(w);
                }
                Ok::<_, String>(v)
            }
        }
    })
    .await?;
    let v = r.unwrap_or_else(|e| json!({"ok": false, "refused": e}));
    app.log(
        "/api/schwab/ticket/preview",
        peer,
        if v["ok"] == true {
            "previewed"
        } else {
            "not previewed"
        },
    );
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmBody {
    account: String,
    ticket: Ticket,
    confirm: String,
    #[serde(default)]
    stop_price: Option<String>,
}

pub async fn confirm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<ConfirmBody>, JsonRejection>,
) -> Answer {
    let session = session(&app, &headers)?;
    let b = body(b)?;
    if !app.schwab_trading_on() {
        app.schwab.ticket.confs.end();
        app.log("/api/schwab/ticket/confirm", peer, "Schwab trading is off");
        return Ok(Json(json!({"ok": false, "refused": TRADING_OFF})));
    }
    let built = match trade::build(&b.ticket) {
        Ok(x) => x,
        Err(e) => {
            app.schwab.ticket.confs.end();
            return Ok(Json(json!({"ok": false, "refused": e})));
        }
    };
    if !built.quantity.is_whole() {
        app.schwab.ticket.confs.end();
        app.log("/api/schwab/ticket/confirm", peer, "refused");
        return Ok(Json(json!({"ok": false, "refused": trade::FRACTION_SEND})));
    }
    if !b.ticket.option && built.side == trade::Side::Buy {
        let risk =
            schwab_risk_facts(&app, &b.account, &built, None, None).map_err(ApiError::bad)?;
        if let Err(w) = crate::ticket_guard::check_buy_risk(
            app.store(),
            &built.symbol,
            b.stop_price.as_deref(),
            None,
            schwab_entry(&built, None),
            &risk,
        ) {
            app.log("/api/schwab/ticket/confirm", peer, "refused");
            return Ok(Json(json!({"ok": false, "refused": w})));
        }
    }
    let live = match app.schwab.ticket.confs.redeem(
        &b.confirm,
        &session,
        &b.account,
        &built,
        Instant::now(),
    ) {
        Ok(l) => l,
        Err(e) => {
            app.log("/api/schwab/ticket/confirm", peer, "refused");
            return Ok(Json(json!({"ok": false, "refused": format!(
                "{e}. If you tapped Confirm before, look at Working orders here and in Schwab's own app first: that order may be out."
            )})));
        }
    };
    let job = tokio::spawn(async move {
        let _turn = match turn(&app).await {
            Ok(t) => t,
            Err(e) => return Err(e),
        };
        let ticket = b.ticket.clone();
        let key = b.account.clone();
        let stop_price = b.stop_price.clone();
        let r = with_door(&app, lane_of(built.side), move |door, a| {
            let held = |live: trade::Live,
                        words: String|
             -> Result<trade::Placed, (String, Option<u64>)> {
                let left = a.schwab.ticket.confs.give_back(live);
                Err((
                    match left {
                        Some(s) => format!(
                            "not sent: {words}. Your Confirm still holds for {s} s: tap it again shortly."
                        ),
                        None => format!("not sent: {words}; Preview again"),
                    },
                    left,
                ))
            };
            let read = match a.ticket_read(door, Some(&key), Some(&built.symbol)) {
                Ok(r) => r,
                Err(w) if w.paced => return held(live, w.words),
                Err(w) => return Err((format!("not sent: {}; Preview again", w.words), None)),
            };
            if built.side == trade::Side::Buy
                && let Some(Err(w)) = &read.named
                && w.paced
            {
                return held(live, w.words.clone());
            }
            let facts = a
                .facts(&read, &built.symbol)
                .map_err(|e| (format!("not sent: {e}"), None))?;
            let checked = trade::check(&ticket, &facts, true).map_err(|s| match s {
                Stop::Refused(w) | Stop::AskSure(w) => (format!("not sent: {w}"), None),
            })?;
            if !ticket.option && schwab_opening(&built, &facts) {
                let pos = schwab_pos_guard(&read, &built.symbol);
                let entry = schwab_entry(&built, read.quote.as_ref());
                let risk = schwab_risk_facts(
                    a,
                    &read.account.key,
                    &built,
                    Some(&read),
                    checked.value_cents,
                )
                .map_err(|w| (format!("not sent: {w}"), None))?;
                crate::ticket_guard::check_buy_risk(
                    a.store(),
                    &built.symbol,
                    stop_price.as_deref(),
                    Some(&pos),
                    entry,
                    &risk,
                )
                .map_err(|w| (format!("not sent: {w}"), None))?;
            }
            let known: Vec<String> = read.orders.iter().map(|o| o.id.clone()).collect();
            if !a.schwab_trading_on() {
                return Err((format!("not sent: {TRADING_OFF}"), None));
            }
            if !door.room() {
                return held(
                    live,
                    "the ticket's own Schwab requests of this minute are used".into(),
                );
            }
            Ok(door.place(live, &known, Utc::now()))
        })
        .await?;
        Ok(match r {
            Err((e, kept)) => {
                app.log("/api/schwab/ticket/confirm", peer, "refused");
                json!({"ok": false, "refused": e, "confirm_left": kept})
            }
            Ok(p) => {
                app.log("/api/schwab/ticket/confirm", peer, p.status);
                let line = match p.status {
                    "placed" => Some(format!(
                        "Schwab {}: sent {} (order {}{}).",
                        p.account,
                        p.what,
                        p.order_id.as_deref().unwrap_or("?"),
                        p.read
                            .as_ref()
                            .map(|o| format!(", {}", o.status))
                            .unwrap_or_default()
                    )),
                    "unclear" => Some(format!(
                        "Schwab {}: {} — answer not clear: check before you try again.",
                        p.account, p.what
                    )),
                    _ => None,
                };
                if let Some(l) = line {
                    tell(&app, l).await;
                    if let Some(id) = p.row {
                        let _ = app.store().schwab_told(id);
                    }
                }
                if let Some(j) = &p.journal_failed {
                    tell(&app, format!("Schwab {}: {} — {j}.", p.account, p.what)).await;
                }
                json!({"ok": p.status == "placed", "placed": p})
            }
        })
    });
    match job.await {
        Ok(r) => r.map(Json),
        Err(_) => Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "answer not clear: the order may be out. Look at Working orders here and in Schwab's own app before you try again.",
        )),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

pub async fn end<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(_): Json<Nothing>,
) -> Answer {
    app.require(&headers)?;
    app.schwab.ticket.confs.end();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelBody {
    account: String,
    order_id: String,
    #[serde(default)]
    confirm: Option<String>,
}

pub async fn cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<CancelBody>, JsonRejection>,
) -> Answer {
    let session = session(&app, &headers)?;
    let b = body(b)?;
    if b.confirm.is_some() {
        return Err(ApiError::bad(
            "Yes goes to /api/schwab/ticket/cancel/confirm",
        ));
    }
    let _turn = turn(&app).await?;
    let r = with_door(&app, Lane::Exit, move |door, a| {
        let accounts = a.ticket_accounts(door, true)?;
        let acct = trade::pick(&accounts, &b.account).ok_or("pick the account again")?;
        door.ask_cancel(
            acct,
            &b.order_id,
            &session,
            &a.schwab.ticket.confs,
            Utc::now(),
        )
        .map(|(c, o)| (c, o, acct.masked.clone()))
    })
    .await?;
    app.log(
        "/api/schwab/ticket/cancel",
        peer,
        if r.is_ok() { "asked" } else { "refused" },
    );
    Ok(Json(match r {
        Ok((c, o, masked)) => json!({
            "ok": true,
            "confirm": c,
            "question": format!(
                "Cancel order {} ({} {} {}, {}) in account {masked}?",
                o.id, o.instruction.replace('_', " "), o.quantity,
                o.symbol.split_whitespace().collect::<Vec<_>>().join(" "), o.status
            ),
            "confirm_for": trade::CONFIRM_FOR.as_secs(),
        }),
        Err(e) => json!({"ok": false, "refused": e}),
    }))
}

pub async fn cancel_confirm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<CancelBody>, JsonRejection>,
) -> Answer {
    let session = session(&app, &headers)?;
    let b = body(b)?;
    let Some(c) = b.confirm.as_deref() else {
        return Err(ApiError::bad("confirm: the Cancel's confirmation"));
    };
    let live = match app
        .schwab
        .ticket
        .confs
        .redeem_cancel(c, &session, &b.order_id, Instant::now())
    {
        Ok(l) => l,
        Err(e) => return Ok(Json(json!({"ok": false, "refused": e}))),
    };
    let job = tokio::spawn(async move {
        let _turn = turn(&app).await?;
        let r = with_door(&app, Lane::Exit, move |door, _| {
            door.cancel(live, Utc::now())
        })
        .await?;
        app.log("/api/schwab/ticket/cancel/confirm", peer, r.status);
        let line = match r.status {
            "cancelled" => Some(format!(
                "Schwab {}: cancelled order {} (read back CANCELED{}).",
                r.account,
                r.order_id,
                with_filled(r.read.as_ref())
            )),
            "taken" => Some(format!(
                "Schwab {}: Schwab took the cancel of order {}, read back {}: not cancelled yet.",
                r.account,
                r.order_id,
                r.read
                    .as_ref()
                    .map_or("not yet".to_string(), |o| o.status.clone())
            )),
            "unclear" => Some(format!(
                "Schwab {}: the cancel of order {} — answer not clear: check before you try again.",
                r.account, r.order_id
            )),
            _ => None,
        };
        if let Some(l) = line {
            tell(&app, l).await;
        }
        if let Some(j) = &r.journal_failed {
            tell(&app, format!("Schwab {}: {} — {j}.", r.account, r.what)).await;
        }
        Ok::<_, ApiError>(json!({"ok": r.status == "cancelled", "cancelled": r}))
    });
    match job.await {
        Ok(r) => r.map(Json),
        Err(_) => Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the cancel's answer is not clear: look at Working orders here and in Schwab's own app",
        )),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseBody {
    id: i64,
}

pub async fn release<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<ReleaseBody>, JsonRejection>,
) -> Answer {
    session(&app, &headers)?;
    let b = body(b)?;
    let _turn = turn(&app).await?;
    let refused = |w: String| Ok(Json(json!({"ok": false, "refused": w})));
    let Some(r) = app.store().schwab_row(b.id)? else {
        return refused("no such send".into());
    };
    if r.kind != "place" || r.status != "unclear" || r.order_id.is_some() || r.released_at.is_some()
    {
        return refused(
            "only a send whose answer is not clear and for which no order was found can be released"
                .into(),
        );
    }
    if r.http.is_some_and(|h| (200..300).contains(&h)) {
        return refused(format!(
            "Schwab answered {} to this send: it said it took an order. Look for it in Schwab's own app; it is not released.",
            r.http.unwrap_or_default()
        ));
    }
    let Ok(at) = DateTime::parse_from_rfc3339(&r.created_at).map(|t| t.with_timezone(&Utc)) else {
        return refused("the send's time could not be read".into());
    };
    let wait = app.release_after();
    if Utc::now() - at < wait {
        return refused(format!(
            "wait until {}: Schwab's list of orders may be late to show it",
            ny_clock(&store::stamp(at + wait))
        ));
    }
    let (key, body_text, known) = (r.account_key.clone(), r.body.clone(), r.known.clone());
    let looked = with_door(&app, Lane::Ticket, move |door, a| {
        let accounts = a.ticket_accounts(door, false)?;
        let acct =
            trade::pick(&accounts, &key).ok_or("that account is not one Schwab lists now")?;
        let built =
            trade::ticket_of_body(&body_text).ok_or("the send's order could not be read")?;
        door.settle(acct, &built, at, &known, Utc::now())
            .map_err(|p| Why::from(p.words()))
    })
    .await?;
    let found = match looked {
        Err(e) => {
            return refused(format!(
                "Schwab's orders could not be read now ({}): not released",
                e.words
            ));
        }
        Ok(f) => f,
    };
    if !found.is_empty() {
        app.log("/api/schwab/ticket/release", peer, "refused: found");
        return Ok(Json(json!({
            "ok": false,
            "refused": "Schwab shows an order like it, entered after the send began: possibly this one. Not released: look at Working orders.",
            "found": found.iter().map(|o| order_json(o, &[])).collect::<Vec<_>>(),
        })));
    }
    if !app.store().schwab_release(r.id)? {
        return refused("it was released or settled meanwhile".into());
    }
    let words = format!(
        "{} (sent at {}, answer not clear): you looked and it is not at Schwab; nothing like it in the account's orders read now. The same order may be previewed again.",
        r.what,
        ny_clock(&r.created_at)
    );
    let _ = app.store().insert_change(
        &format!("Schwab release ({})", r.account),
        "unclear",
        &words,
        BY,
    );
    tell(&app, format!("Schwab {}: released {words}", r.account)).await;
    app.log("/api/schwab/ticket/release", peer, "released");
    Ok(Json(json!({"ok": true, "released": words})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradingBody {
    on: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

use crate::proof::{Proof, action, prove};

pub async fn get_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let row = app.store().schwab_trading().ok().flatten();
    Ok(Json(json!({
        "on": app.schwab_trading_on(),
        "set_at": row.map(|r| ny_clock(&r.1.at)),
        "older": app.older_words(),
        "src": "table schwab_trading, row 1 (signed with the seal key and the number in schwab/trading.count; no row, a bad signature or an older number is off)",
    })))
}

pub async fn set_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<TradingBody>,
) -> Answer {
    app.require(&headers)?;
    if b.on {
        prove(
            &app,
            peer,
            &headers,
            action::SCHWAB_TRADING_ON,
            Proof::new(b.password, b.key),
            "/api/schwab/ticket/trading",
        )
        .await?;
    }
    write_trading(&app, b.on, peer).await?;
    Ok(Json(json!({"saved": true, "on": app.schwab_trading_on()})))
}

pub(crate) async fn write_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    on: bool,
    peer: SocketAddr,
) -> Result<(), ApiError> {
    if !on {
        app.schwab.ticket.confs.end();
    }
    let key = engine::seal::key(&app.root)
        .map_err(|e| ApiError::bad(format!("the seal key could not be read: {e:#}")))?
        .0;
    let (n, was) = match app.next_count(keep::Counted::Trading) {
        Ok((n, was)) => (n, Some(was)),
        Err(_) if !on => (-1, None),
        Err(e) => return Err(e),
    };
    let s = store::Signed {
        by: BY.into(),
        at: store::stamp(Utc::now()),
        sig: String::new(),
        counter: Some(n),
    };
    let sig = engine::seal::hmac_hex(&key, trading_text(on, &s).as_bytes());
    if let Err(e) = app.store().set_schwab_trading(on, BY, &s.at, &sig, n) {
        if let Some(was) = was {
            let _ = keep::set_count(&app.root, keep::Counted::Trading, was);
        }
        return Err(e.into());
    }
    let w = if on { "on" } else { "off" };
    app.log(
        "/api/schwab/ticket/trading",
        peer,
        &format!("Schwab trading {w}"),
    );
    tell(app, format!("Schwab trading turned {w} on the screen.")).await;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitsBody {
    per_order_dollars: f64,
    per_day: i64,
    far_pct: f64,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn get_limits<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let saved = app.store().schwab_limits_row()?.is_some();
    let (l, problem) = match app.ticket_limits() {
        Ok(l) => (Some(l), None),
        Err(e) => (None, Some(e)),
    };
    let day = app.limit_day_start();
    Ok(Json(json!({
        "limits": l,
        "problem": problem,
        "saved": saved,
        "today_count": app.sent_today(),
        "today_sales": app.store().schwab_sales_since(&day).ok(),
        "max": {"per_order_dollars": MAX_ORDER_CENTS / 100, "per_day": MAX_PER_DAY},
        "older": app.older_words(),
        "src": if saved { "table schwab_limits, row 1 (signed with the seal key)" } else { "the starting limits (no row in schwab_limits yet)" },
    })))
}

pub async fn set_limits<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<LimitsBody>,
) -> Answer {
    app.require(&headers)?;
    let new = store::SchwabLimits {
        per_order_cents: if b.per_order_dollars.is_finite() {
            (b.per_order_dollars * 100.0).round() as i64
        } else {
            -1
        },
        per_day: b.per_day,
        far_pct: b.far_pct,
    };
    if !limits_ok(&new) {
        return Err(ApiError::bad(format!(
            "per order: $0 to ${}; orders a day: 0 to {MAX_PER_DAY}; through the market: 0.5% to 50%",
            MAX_ORDER_CENTS / 100
        )));
    }
    prove(
        &app,
        peer,
        &headers,
        action::SCHWAB_LIMITS,
        Proof::new(b.password, b.key),
        "/api/schwab/ticket/limits",
    )
    .await?;
    let words = |l: &store::SchwabLimits| {
        format!(
            "${:.2} an order, {} orders a day, ask past {}% through the market",
            l.per_order_cents as f64 / 100.0,
            l.per_day,
            l.far_pct
        )
    };
    let was = match app.store().schwab_limits_row()? {
        Some((l, _)) => words(&l),
        None => format!(
            "{} (the starting limits)",
            words(&store::SchwabLimits::default())
        ),
    };
    let key = engine::seal::key(&app.root)
        .map_err(|e| ApiError::bad(format!("the seal key could not be read: {e:#}")))?
        .0;
    let (n, before) = app.next_count(keep::Counted::Limits)?;
    let s = store::Signed {
        by: BY.into(),
        at: store::stamp(Utc::now()),
        sig: String::new(),
        counter: Some(n),
    };
    let sig = engine::seal::hmac_hex(&key, limits_text(&new, &s).as_bytes());
    if let Err(e) = app
        .store()
        .set_schwab_limits(new, &was, &words(&new), BY, &s.at, &sig, n)
    {
        let _ = keep::set_count(&app.root, keep::Counted::Limits, before);
        return Err(e.into());
    }
    app.log("/api/schwab/ticket/limits", peer, "saved");
    tell(
        &app,
        format!(
            "Schwab ticket limits changed on the screen: {} (were {was}).",
            words(&new)
        ),
    )
    .await;
    Ok(Json(json!({"ok": true, "limits": new})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftBody {
    id: i64,
}

pub async fn dismiss_draft<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(b): Json<DraftBody>,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(json!({"ok": app.store().dismiss_schwab_draft(b.id)?})))
}

fn with_filled(o: Option<&Order>) -> String {
    o.and_then(trade::filled_words)
        .map_or_else(String::new, |f| format!(", with {f}"))
}

pub async fn watch<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    if !market::signed_in(&app.root, Utc::now()) {
        return;
    }
    let since = store::stamp(Utc::now() - WATCH_FOR);
    let in_flight = store::stamp(Utc::now() - TWIN_FOR);
    let Ok(rows) = app.store().schwab_to_watch(&since, &in_flight) else {
        return;
    };
    let settle_from = store::stamp(Utc::now() - SETTLE_FOR);
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|r| r.order_id.is_some() || r.created_at >= settle_from)
        .collect();
    if rows.is_empty() {
        return;
    }
    let looked = with_door(app, Lane::Rest, move |door, a| {
        let Ok(accounts) = a.ticket_accounts(door, false) else {
            return vec![];
        };
        let mut lists: HashMap<String, Vec<Order>> = HashMap::new();
        for acct in &accounts {
            let Some(oldest) = rows
                .iter()
                .filter(|r| r.account_key == acct.key && r.order_id.is_some())
                .filter_map(|r| DateTime::parse_from_rfc3339(&r.created_at).ok())
                .min()
            else {
                continue;
            };
            let now = Utc::now();
            let from = oldest.with_timezone(&Utc) - chrono::Duration::minutes(5);
            if let Ok((l, _)) = door.orders_all(acct, from, now + chrono::Duration::days(1), now) {
                lists.insert(acct.key.clone(), l);
            }
        }
        let mut out = vec![];
        for r in rows {
            let Some(acct) = trade::pick(&accounts, &r.account_key) else {
                continue;
            };
            let got = match &r.order_id {
                Some(id) => lists
                    .get(&acct.key)
                    .and_then(|l| l.iter().find(|o| &o.id == id).cloned())
                    .or_else(|| door.order(acct, id, Utc::now()).ok()),
                None => {
                    let (Some(b), Ok(at)) = (
                        trade::ticket_of_body(&r.body),
                        DateTime::parse_from_rfc3339(&r.created_at),
                    ) else {
                        continue;
                    };
                    match door.settle(acct, &b, at.with_timezone(&Utc), &r.known, Utc::now()) {
                        Ok(f) if f.len() == 1 => Some(f[0].clone()),
                        _ => None,
                    }
                }
            };
            if let Some(o) = got {
                out.push((r, o));
            }
        }
        out
    })
    .await
    .unwrap_or_default();
    for (r, o) in looked {
        let Ok(before) = app.store().schwab_set_state(r.id, &o.id, &o.status) else {
            continue;
        };
        if before.as_deref() == Some(o.status.as_str()) {
            continue;
        }
        let _ = app.store().insert_change(
            &format!("Schwab order ({})", r.account),
            before.as_deref().unwrap_or(""),
            &format!("{}: order {} {}", r.what, o.id, o.status),
            "Schwab (read back)",
        );
        let line = match o.status.as_str() {
            "FILLED" => Some(format!(
                "Schwab {}: filled {} (order {}{}).",
                r.account,
                r.what,
                o.id,
                o.fill_price
                    .map(|p| format!(", at {p:.2}"))
                    .unwrap_or_default()
            )),
            "CANCELED" | "REJECTED" | "EXPIRED" => Some(format!(
                "Schwab {}: order {} {}{} ({}).",
                r.account,
                o.id,
                o.status.to_lowercase(),
                with_filled(Some(&o)),
                r.what
            )),
            _ if r.order_id.is_none() => Some(format!(
                "Schwab {}: the unclear send {} is possibly order {} ({}): the same order, entered after the send began. Check it in Working orders.",
                r.account, r.what, o.id, o.status
            )),
            _ => None,
        };
        if let Some(l) = line {
            tell(app, l).await;
        }
    }
}

pub async fn sweep<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let cut = match app.store().schwab_sweep() {
        Ok(c) => c,
        Err(e) => {
            tell(
                app,
                format!("Schwab ticket: the store could not be read at start ({e:#}): look at Working orders in Schwab's own app before any Schwab order."),
            )
            .await;
            return;
        }
    };
    for r in cut {
        let what = if r.kind == "cancel" {
            format!("the cancel {}", r.what)
        } else {
            r.what.clone()
        };
        let words = format!(
            "the program stopped before Schwab's answer to {what} (at {}) was read: answer not clear. Look at Working orders here and in Schwab's own app before you try again; it is never sent again by itself.",
            ny_clock(&r.created_at)
        );
        let _ = app.store().insert_change(
            &format!("Schwab {} ({})", r.kind, r.account),
            "",
            &words,
            BY,
        );
        tell(app, format!("Schwab {}: {words}", r.account)).await;
        if r.kind == "place" {
            let _ = app.store().schwab_told(r.id);
        }
    }
    for r in app.store().schwab_untold().unwrap_or_default() {
        let line = if r.status == "ok" {
            format!(
                "Schwab {}: sent {} (order {}{}) at {}; told only now, after a restart.",
                r.account,
                r.what,
                r.order_id.as_deref().unwrap_or("?"),
                r.state
                    .as_deref()
                    .map(|s| format!(", {s}"))
                    .unwrap_or_default(),
                ny_clock(&r.created_at)
            )
        } else {
            format!(
                "Schwab {}: {} (at {}) — answer not clear: check before you try again. Told only now, after a restart.",
                r.account,
                r.what,
                ny_clock(&r.created_at)
            )
        };
        tell(app, line).await;
        let _ = app.store().schwab_told(r.id);
    }
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let app = app.clone();
    tokio::spawn(async move {
        sweep(&app).await;
        loop {
            tokio::time::sleep(WATCH_EVERY).await;
            watch(&app).await;
        }
    });
}

#[cfg(test)]
mod holdings_tests {
    use super::shares_per;
    use crate::accounts::{SchwabHolding, SchwabMoney, schwab_acct};

    #[test]
    fn only_what_is_priced_per_share_counts_one_share_a_unit() {
        for share in [
            "EQUITY",
            "ETF",
            "MUTUAL_FUND",
            "COLLECTIVE_INVESTMENT",
            "equity",
            "Mutual_Fund",
        ] {
            assert_eq!(shares_per(share), Some(1.0), "{share}");
        }
        for not in [
            "OPTION",
            "option",
            "FIXED_INCOME",
            "CASH_EQUIVALENT",
            "CURRENCY",
            "INDEX",
            "FUTURE",
            "SOMETHING_NEW",
            "",
        ] {
            assert_eq!(shares_per(not), None, "{not}");
        }
    }

    #[test]
    fn a_bill_shows_its_value_and_no_made_up_loss() {
        let held = |symbol: &str, asset: &str, qty: f64, average: f64, value: f64| SchwabHolding {
            symbol: symbol.into(),
            qty,
            per: shares_per(asset),
            average: Some(average),
            market_value: Some(value),
            day_pl: Some(1.0),
        };
        let money = SchwabMoney {
            kind: None,
            cash: None,
            buying_power: None,
        };
        // $10,000 of face value, bought at 98.50 per 100.
        let a = schwab_acct(
            "k1",
            "…222",
            &[
                held("912ABCD12", "FIXED_INCOME", 10_000.0, 98.5, 9_900.0),
                held("LMNO", "EQUITY", 10.0, 20.0, 250.0),
            ],
            &money,
            chrono::Utc::now(),
        );
        let bill = &a.positions[0];
        assert_eq!((bill.value, bill.avg), (Some(9_900.0), Some(98.5)));
        assert_eq!((bill.price, bill.cost, bill.pl), (None, None, None));
        assert_eq!(a.positions[1].pl, Some(50.0));
        assert!(!a.pnls.iter().any(|p| p.key == "open"));
        assert!(a.pnls.iter().any(|p| p.key == "day" && p.dollars == 2.0));
    }
}

#[cfg(test)]
mod queued_words_tests {
    #[test]
    fn every_ticket_says_the_same_queued_words() {
        assert_eq!(engine::calendar::QUEUED_WORDS, schwab::trade::QUEUED_WORDS);
    }
}
