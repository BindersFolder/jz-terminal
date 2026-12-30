//! Setup's Moomoo card: the trade key (the live key present or missing, its age, and Test: one
//! read of the live accounts list), MOOMOO LIVE TRADING and the LIVE BUY limit, and the
//! read-only reader of the Moomoo LIVE money card. Nothing here can reach an order.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use alerts::Messenger;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, NaiveDate, Utc};
use engine::{OrderPort, calendar};
use moomoo_trade::keys::{self, Fence, KEY_DAYS, KEY_WARN_DAY};
use moomoo_trade::shapes::AccId;
use moomoo_trade::{Fail, Lane, LiveKey, Mode, live};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::accounts::{Acct, MONEY_READ_EVERY, MoomooMoney, PAGE_READ_EVERY};
use crate::{Answer, ApiError, App, Inner};

pub type Maker = Arc<dyn Fn(Arc<LiveKey>) -> live::Client + Send + Sync>;

/// The most LIVE accounts the money reader reads in one turn (a builder default).
pub const MOST_ACCOUNTS: usize = 4;

/// The store's mark of the day the key's last-days Telegram line went, so it goes once a day.
pub const WARN_DAY_MARK: &str = "moomoo_trade_live_warn_day";

/// One account of a money read: its card key, its id's last four digits, Moomoo's account type
/// with its markets, and its money or why not.
type Read = (String, String, String, Result<MoomooMoney, String>);
/// The key files' stamp a read was made with.
type Stamp = Option<[(u64, u64, u32, u64); 2]>;
/// A money read, timed from when it was asked.
type MoneyRead = (DateTime<Utc>, Result<Vec<Read>, String>, Stamp);

fn stamp_hex(s: [(u64, u64, u32, u64); 2]) -> String {
    format!(
        "k:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}",
        s[0].0, s[0].1, s[0].2, s[0].3, s[1].0, s[1].1, s[1].2, s[1].3
    )
}

fn test_mark_usable(raw: Option<&str>, want: Stamp) -> bool {
    let Some(cur) = want else {
        return false;
    };
    let Some(t) = raw.and_then(|s| serde_json::from_str::<Value>(s).ok()) else {
        return false;
    };
    t["ok"] == true
        && t["key_stamp"].as_str() == Some(stamp_hex(cur).as_str())
        && t["accounts"]
            .as_array()
            .is_some_and(|l| l.iter().any(|a| a["usable"] == true))
}

#[derive(Default)]
pub struct TState {
    make: Mutex<Option<Maker>>,
    dirs: Mutex<Option<(PathBuf, PathBuf)>>,
    money: Mutex<Option<MoneyRead>>,
    money_tried: Mutex<Option<DateTime<Utc>>>,
    money_reading: Arc<tokio::sync::Mutex<()>>,
    test_seq: AtomicU64,
    test_commit: Mutex<()>,
    money_gen: AtomicU64,
}

impl TState {
    /// Tests: live clients made by this, not on the network.
    pub fn use_client(&self, m: Maker) {
        *self.make.lock().expect("moomoo trade") = Some(m);
    }

    /// Tests: the trade key folder and the market-data key folder, in place of the settings'.
    pub fn use_dirs(&self, base: PathBuf, data_key: PathBuf) {
        *self.dirs.lock().expect("moomoo trade") = Some((base, data_key));
    }

    fn forget_money(&self) {
        let mut slot = self.money.lock().expect("moomoo trade");
        self.money_gen.fetch_add(1, Ordering::SeqCst);
        *slot = None;
        *self.money_tried.lock().expect("moomoo trade") = None;
    }
}

/// The key's age in days from the day its id was entered, and what that means.
pub fn age_json(entered: Option<&str>, today: NaiveDate) -> Value {
    let Some(day) = entered.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else {
        return json!({"entered": Value::Null, "age_days": Value::Null, "days_left": Value::Null, "state": "unknown"});
    };
    let age = (today - day).num_days();
    let state = if age >= KEY_DAYS {
        "expired"
    } else if age >= KEY_WARN_DAY {
        "renew"
    } else {
        "ok"
    };
    json!({
        "entered": day.to_string(),
        "age_days": age,
        "days_left": (KEY_DAYS - age).max(0),
        "state": state,
    })
}

/// The Telegram line for a key in its last days or past them; none before.
pub fn warn_line(entered: Option<&str>, today: NaiveDate) -> Option<String> {
    let age = age_json(entered, today);
    match age["state"].as_str() {
        Some("renew") => Some(format!(
            "Moomoo trade key: {} days left of its 30. Make a new one: station moomoo-trade-key new live",
            age["days_left"]
        )),
        Some("expired") => Some(
            "Moomoo trade key: past its 30 days, so Moomoo no longer takes it. Make a new one: station moomoo-trade-key new live"
                .into(),
        ),
        _ => None,
    }
}

fn account_json(a: &live::Account) -> Value {
    json!({
        "id": a.id.short(),
        "kind": a.acc_type,
        "markets": a.market_words(),
        "group": a.group,
        "usable": a.usable(),
    })
}

/// "…8572 and …1059 are parts of one Moomoo account.", once for each group of rows.
fn group_lines(list: &[live::Account]) -> Vec<String> {
    let mut groups: Vec<u32> = list.iter().filter_map(|a| a.group).collect();
    groups.sort();
    groups.dedup();
    groups
        .into_iter()
        .map(|g| {
            let ids: Vec<String> = list
                .iter()
                .filter(|a| a.group == Some(g))
                .map(|a| a.id.short())
                .collect();
            let names = match ids.split_last() {
                Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
                _ => ids.join(""),
            };
            format!("{names} are parts of one Moomoo account.")
        })
        .collect()
}

fn money_of(f: &live::Funds) -> MoomooMoney {
    MoomooMoney {
        cash_power: f.cash_power,
        cash: f.cash,
        available: f.available,
        total_assets: f.total_assets,
        frozen_cash: f.frozen_cash,
    }
}

/// An account's pick: the first 16 hex of the sha256 of the kept salt and the full id. It is what
/// the screen and the store name an account by; the full id never leaves the program.
pub fn pick(salt: &str, id: &AccId) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(salt.as_bytes());
    h.update(id.path().as_bytes());
    h.finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The money reader's one turn: the accounts the key lists, then each US account's funds, every
/// call in the read lane, which gives way to sales and orders.
fn read_money(c: &live::Client, salt: Option<&str>) -> Result<Vec<Read>, String> {
    let list = c
        .accounts(Lane::Read)
        .map_err(|e| format!("not read: {e}"))?;
    Ok(list
        .accounts
        .iter()
        .filter(|a| a.usable())
        .take(MOST_ACCOUNTS)
        .enumerate()
        .map(|(n, a)| {
            let money = c
                .funds(&a.id, Lane::Read)
                .map(|f| money_of(&f))
                .map_err(|e| format!("not read: {e}"));
            let key = match salt {
                Some(s) => format!("moomoo:live:{}", pick(s, &a.id)),
                None => format!("moomoo:live:n{}", n + 1),
            };
            let kind = format!("{} · {}", a.acc_type, a.market_words());
            (key, a.id.short(), kind, money)
        })
        .collect())
}

/// What MOOMOO LIVE TRADING's signature covers: Moomoo's own text, so another ticket's
/// signature never passes.
fn trading_text(on: bool, by: &str, at: &str) -> String {
    format!("moomoo_live_trading:{on}|{by}|{at}")
}

/// What the LIVE BUY limit's signature covers.
fn cap_text(dollars: i64, at: &str) -> String {
    format!("moomoo_live_cap:{dollars}|{at}")
}

const BY: &str = "screen";

const SRC_SWITCH: &str =
    "table moomoo_live_trading, row 1 (signed with the seal key; no row or a bad signature is off)";
const SRC_CAP: &str = "table moomoo_live_trading, row 1";

/// The words a buy is refused with while the LIVE BUY limit is empty.
pub const NO_LIMIT: &str =
    "No Moomoo LIVE buy limit is set: set it in Setup → MOOMOO. Sales are not affected.";

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn trade_dirs(&self) -> Result<(PathBuf, Option<PathBuf>), String> {
        if let Some((b, d)) = self.moomoo_trade.dirs.lock().expect("moomoo trade").clone() {
            return Ok((b, Some(d)));
        }
        let base = self
            .host
            .moomoo_trade_key_dir()
            .or_else(keys::default_dir)
            .ok_or_else(|| {
                "no home folder: name the trade key folder in config/system.yaml (moomoo_trade: key_dir)"
                    .to_string()
            })?;
        let data_key = self.host.moomoo_key_dir().or_else(moomoo::default_dir);
        Ok((base, data_key))
    }

    fn trade_mark(&self, key: &str) -> Option<String> {
        self.host.engine.store.mark(key).ok().flatten()
    }

    fn live_client(&self) -> Result<live::Client, Fail> {
        let (base, data_key) = self.trade_dirs().map_err(Fail::Said)?;
        let fence = Fence {
            repo: self.host.root(),
            data_key: data_key.as_deref(),
        };
        let key = Arc::new(LiveKey::load_from(&base, &fence).map_err(Fail::Said)?);
        Ok(
            match self
                .moomoo_trade
                .make
                .lock()
                .expect("moomoo trade")
                .as_ref()
            {
                Some(m) => m(key),
                None => live::Client::new(key),
            },
        )
    }

    fn live_stamp(&self) -> Stamp {
        let (base, _) = self.trade_dirs().ok()?;
        keys::stamp(&base, Mode::Live)
    }

    /// The salt account picks are made with; none while the store cannot give it.
    fn moomoo_salt(&self) -> Option<String> {
        self.store()
            .moomoo_scope_salt(&crate::broker::random_hex(16))
            .ok()
    }

    fn moomoo_live_on_row(&self, r: store::moomoo::TradingRow) -> bool {
        let Some((on, by, at, sig)) = r else {
            return false;
        };
        on && engine::seal::row_signed(&self.root, &trading_text(on, &by, &at), &sig)
    }

    /// MOOMOO LIVE TRADING: on only with a row whose signature is the seal key's.
    pub(crate) fn moomoo_live_on(&self) -> bool {
        self.store()
            .mlive_trading()
            .is_ok_and(|r| self.moomoo_live_on_row(r))
    }

    /// The LIVE BUY limit, or none while it is empty (no row, NULL or a bad signature).
    pub(crate) fn moomoo_live_cap(&self) -> anyhow::Result<Option<i64>> {
        self.store()
            .mlive_cap(&|d, at, sig| engine::seal::row_signed(&self.root, &cap_text(d, at), sig))
    }

    fn tested_usable_for(&self, want: Stamp) -> bool {
        test_mark_usable(self.trade_mark(keys::LIVE_TEST_MARK).as_deref(), want)
    }

    /// The live key's last Test, when it read with this key and listed at least one US-stock account.
    fn tested_usable(&self) -> bool {
        self.tested_usable_for(self.live_stamp())
    }

    /// Setup's TRADE KEY lines: from the folders' file names, the day marks and the test mark.
    /// The paper line shows only while the paper folder holds a key file.
    pub(crate) fn moomoo_trade_json(&self) -> Value {
        let (day_mark, test_mark) = keys::marks(Mode::Live);
        let today = calendar::ny(self.host.now()).0;
        let tested = self
            .trade_mark(test_mark)
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null);
        let (live, paper) = match self.trade_dirs() {
            Ok((b, _)) => {
                let present = keys::present(&b, Mode::Live);
                let paper = keys::any_file(&b, Mode::Paper).then(|| {
                    json!({
                        "present": keys::present(&b, Mode::Paper),
                        "dir": keys::mode_dir(&b, Mode::Paper).display().to_string(),
                    })
                });
                (
                    json!({
                        "present": present,
                        "pem_only": !present && keys::pem_present(&b, Mode::Live),
                        "dir": keys::mode_dir(&b, Mode::Live).display().to_string(),
                        "files": [keys::ID_FILE, keys::PEM_FILE],
                        "age": age_json(self.trade_mark(day_mark).as_deref(), today),
                        "tested": tested,
                    }),
                    paper,
                )
            }
            Err(e) => (
                json!({"present": false, "pem_only": false, "dir": e, "files": [keys::ID_FILE, keys::PEM_FILE],
                       "age": age_json(None, today), "tested": tested}),
                None,
            ),
        };
        json!({
            "live": live,
            "paper": paper,
            "src": format!("the key folders' file names, and the store's {day_mark} and {test_mark} marks"),
        })
    }

    /// Once a day while the live key is in its last days (or past them): one Telegram line,
    /// kept by the store's WARN_DAY_MARK. Blocking: run off the request.
    fn key_warn(&self) {
        let Ok((base, _)) = self.trade_dirs() else {
            return;
        };
        if !keys::present(&base, Mode::Live) {
            return;
        }
        let today = calendar::ny(self.host.now()).0.to_string();
        if self.trade_mark(WARN_DAY_MARK).as_deref() == Some(today.as_str()) {
            return;
        }
        let entered = self.trade_mark(keys::LIVE_DAY_MARK);
        let Some(line) = warn_line(entered.as_deref(), calendar::ny(self.host.now()).0) else {
            return;
        };
        if self
            .host
            .engine
            .store
            .set_mark(WARN_DAY_MARK, Some(&today))
            .is_ok()
        {
            self.host.notify(&line);
        }
    }

    /// The Moomoo LIVE money reader: with the live key there, a signed-in GET of the accounts
    /// reads Moomoo's live accounts and their funds, at most once a MONEY_READ_EVERY (the page's
    /// open and Refresh: once a PAGE_READ_EVERY), one read at a time, after the answer. It runs
    /// off the request in the read lane of the LIVE pace, which gives way to sales and orders,
    /// takes no lock a ticket takes, and writes nothing a check reads. A read it cannot make is
    /// dropped and tried at its next turn.
    pub(crate) fn moomoo_money_reads(&self, page: bool) {
        let now = self.host.now();
        let Ok((base, _)) = self.trade_dirs() else {
            return;
        };
        if !keys::present(&base, Mode::Live) {
            return;
        }
        let Ok(one) = self.moomoo_trade.money_reading.clone().try_lock_owned() else {
            return;
        };
        {
            let every = if page {
                PAGE_READ_EVERY
            } else {
                MONEY_READ_EVERY
            };
            let mut tried = self.moomoo_trade.money_tried.lock().expect("moomoo trade");
            if tried.is_some_and(|t| now >= t && now - t < every) {
                return;
            }
            *tried = Some(now);
        }
        let epoch = self.moomoo_trade.money_gen.load(Ordering::SeqCst);
        let a = self.app();
        tokio::spawn(async move {
            let _one = one;
            let b = a.clone();
            let read = tokio::task::spawn_blocking(move || {
                b.key_warn();
                let stamp = b.live_stamp();
                let read = match b.live_client() {
                    Ok(c) => read_money(&c, b.moomoo_salt().as_deref()),
                    Err(e) => Err(format!("not read: {e}")),
                };
                (now, read, stamp)
            })
            .await
            .unwrap_or_else(|_| {
                (
                    now,
                    Err("not read: the Moomoo read did not finish".into()),
                    None,
                )
            });
            let mut slot = a.moomoo_trade.money.lock().expect("moomoo trade");
            if a.moomoo_trade.money_gen.load(Ordering::SeqCst) == epoch && a.live_stamp() == read.2
            {
                *slot = Some(read);
            }
        });
    }

    /// Waits for the money read under way.
    pub(crate) async fn moomoo_money_read_done(&self) {
        drop(self.moomoo_trade.money_reading.lock().await);
    }

    /// The Moomoo LIVE cards: each US account of the money reader's last read, or one card that
    /// says why there is none. A read made with key files since made again is not shown.
    pub(crate) fn moomoo_money_cards(&self) -> Vec<Acct> {
        use crate::accounts::{moomoo_acct, moomoo_keyless, moomoo_unread};
        let reading = self.moomoo_trade.money_reading.try_lock().is_err();
        let mut out = match self.trade_dirs() {
            Err(e) => vec![moomoo_unread(&e)],
            Ok((b, _)) if !keys::present(&b, Mode::Live) => {
                vec![moomoo_keyless(if keys::pem_present(&b, Mode::Live) {
                    "the live key has no AppKey id yet: station moomoo-trade-key id live"
                } else {
                    "no live trade key: station moomoo-trade-key new live"
                })]
            }
            Ok(_) => {
                let kept = self
                    .moomoo_trade
                    .money
                    .lock()
                    .expect("moomoo trade")
                    .clone();
                let kept = match kept {
                    Some(k) if k.2 != self.live_stamp() => {
                        self.moomoo_trade.forget_money();
                        None
                    }
                    k => k,
                };
                match kept {
                    None => vec![moomoo_unread("not read yet")],
                    Some((_, Err(e), _)) => vec![moomoo_unread(&e)],
                    Some((_, Ok(list), _)) if list.is_empty() => {
                        vec![moomoo_unread("Moomoo lists no US account for this key")]
                    }
                    Some((at, Ok(list), _)) => list
                        .iter()
                        .map(|(key, short, kind, money)| {
                            moomoo_acct(
                                key,
                                short,
                                kind,
                                money.as_ref().map_err(String::as_str),
                                at,
                            )
                        })
                        .collect(),
                }
            }
        };
        for a in &mut out {
            a.reading = reading;
        }
        out
    }
}

pub async fn status<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(app.moomoo_trade_json()))
}

/// One read of the live accounts list, kept as a mark with each id shortened to its last four
/// digits, its type, its markets in words and which rows are parts of one account.
pub async fn test<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let at = Utc::now().to_rfc3339();
    let (seq, pending_id, stamp_before) = {
        let _guard = app.moomoo_trade.test_commit.lock().expect("moomoo trade");
        let seq = app.moomoo_trade.test_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let pending_id = format!("{seq}-{}", crate::broker::random_hex(8));
        let stamp_before = app.live_stamp();
        app.moomoo_trade.forget_money();
        let pending = json!({
            "ok": false,
            "pending": pending_id,
            "at": at,
            "words": "Test in progress",
        });
        app.host
            .engine
            .store
            .set_mark(keys::LIVE_TEST_MARK, Some(&pending.to_string()))
            .map_err(|e| ApiError::bad(format!("the Test state could not be saved: {e:#}")))?;
        (seq, pending_id, stamp_before)
    };
    let a = app.clone();
    let r =
        tokio::task::spawn_blocking(move || a.live_client().and_then(|c| c.accounts(Lane::Read)))
            .await
            .unwrap_or_else(|_| Err(Fail::Said("the Moomoo read did not finish".into())));
    let stale_msg = || {
        json!({
            "ok": false,
            "at": at,
            "words": "The live trade key changed or a newer Test started while this Test ran: run Test again.",
        })
    };
    let v = {
        let _guard = app.moomoo_trade.test_commit.lock().expect("moomoo trade");
        let v = match r {
            Ok(list) => {
                let Some(stamp) = stamp_before else {
                    return Ok(Json(stale_msg()));
                };
                let usable = list.accounts.iter().filter(|a| a.usable()).count();
                json!({
                    "ok": usable > 0,
                    "at": at,
                    "key_stamp": stamp_hex(stamp),
                    "words": if usable > 0 {
                        "Moomoo answered: the live key reads its accounts"
                    } else {
                        "Moomoo answered, but lists no US account for this key"
                    },
                    "accounts": list.accounts.iter().map(account_json).collect::<Vec<_>>(),
                    "groups": group_lines(&list.accounts),
                    "src": format!("Moomoo's live accounts list, read at {at}"),
                })
            }
            Err(e) => json!({"ok": false, "at": at, "words": e.words()}),
        };
        let saved = app
            .host
            .engine
            .store
            .set_mark_if(keys::LIVE_TEST_MARK, Some(&v.to_string()), |cur| {
                app.moomoo_trade.test_seq.load(Ordering::SeqCst) == seq
                    && app.live_stamp() == stamp_before
                    && cur
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .is_some_and(|m| m["pending"].as_str() == Some(pending_id.as_str()))
            })
            .map_err(|e| ApiError::bad(format!("the Test result could not be saved: {e:#}")))?;
        if !saved {
            return Ok(Json(stale_msg()));
        }
        v
    };
    Ok(Json(v))
}

/// At start: the key's last-days line, off the request.
pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let app = app.clone();
    tokio::task::spawn_blocking(move || app.key_warn());
}

fn body<T>(b: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    b.map(|Json(x)| x).map_err(|_| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Reload this page: the program was updated",
        )
    })
}

fn tell<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>, text: String) {
    let h = app.host.clone();
    tokio::task::spawn_blocking(move || h.notify(&text));
}

/// MOOMOO LIVE TRADING and the LIVE BUY limit, as Setup shows them.
pub async fn live_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let set_at = app.store().mlive_trading().ok().flatten().map(|r| r.2);
    let present = app
        .trade_dirs()
        .is_ok_and(|(b, _)| keys::present(&b, Mode::Live));
    Ok(Json(json!({
        "on": app.moomoo_live_on(),
        "set_at": set_at,
        "key": present,
        "tested": app.tested_usable(),
        "cap": app.moomoo_live_cap().ok().flatten(),
        "cap_src": SRC_CAP,
        "src": SRC_SWITCH,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TradingBody {
    on: bool,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

/// On: the live key there, its last Test good with a US-stock account, the screen password (or a
/// key) and the confirm. Off: one tap, saved even when the seal key cannot be read.
pub async fn set_live_trading<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<TradingBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let path = "/api/moomoo/live/trading";
    let stamp_before = if b.on {
        if !b.confirm {
            return Err(ApiError::bad(
                "Turning Moomoo LIVE trading on (real money) needs its confirm: nothing was changed.",
            ));
        }
        let stamp = app
            .trade_dirs()
            .ok()
            .filter(|(d, _)| keys::present(d, Mode::Live))
            .and_then(|_| app.live_stamp())
            .ok_or_else(|| {
                ApiError::bad(
                    "No Moomoo live trade key: station moomoo-trade-key new live. Nothing was changed.",
                )
            })?;
        if !app.tested_usable_for(Some(stamp)) {
            return Err(ApiError::bad(
                "Test the live key first: its last Test must list a US-stock account. Nothing was changed.",
            ));
        }
        crate::proof::prove(
            &app,
            peer,
            &headers,
            crate::proof::action::MOOMOO_LIVE_TRADING_ON,
            crate::proof::Proof::new(b.password, b.key),
            path,
        )
        .await?;
        Some(stamp)
    } else {
        None
    };
    let at = store::stamp(Utc::now());
    let text = trading_text(b.on, BY, &at);
    if b.on {
        let _guard = app.moomoo_trade.test_commit.lock().expect("moomoo trade");
        let sig = engine::seal::sign_row(&app.root, &text).ok_or_else(|| {
            ApiError::bad("the seal key is missing or unreadable: nothing was changed.")
        })?;
        let committed = app.store().set_mlive_trading_if(
            true,
            BY,
            &at,
            &sig,
            keys::LIVE_TEST_MARK,
            |mark| {
                let stamp_now = app
                    .trade_dirs()
                    .ok()
                    .filter(|(d, _)| keys::present(d, Mode::Live))
                    .and_then(|_| app.live_stamp());
                stamp_now.is_some()
                    && stamp_now == stamp_before
                    && test_mark_usable(mark, stamp_now)
            },
        )?;
        if !committed {
            return Err(ApiError::bad(
                "The live trade key or its last Test changed: run Test again. Nothing was changed.",
            ));
        }
    } else {
        let sig = engine::seal::sign_row(&app.root, &text).unwrap_or_default();
        app.store().set_mlive_trading(false, BY, &at, &sig)?;
    }
    let w = if b.on { "on" } else { "off" };
    app.log(path, peer, &format!("Moomoo LIVE trading {w}"));
    tell(&app, format!("Moomoo LIVE trading {w}"));
    Ok(Json(json!({"saved": true, "on": app.moomoo_live_on()})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapBody {
    dollars: i64,
    #[serde(default)]
    from: Option<i64>,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

fn limit_words(cap: Option<i64>) -> String {
    match cap {
        Some(d) => format!("${d}"),
        None => "no limit".into(),
    }
}

/// The LIVE BUY limit, whole dollars, 1 or more. The first set and a raise need the confirm
/// naming both amounts (`from` is what the store holds now, none for empty) and the screen
/// password or a key; a lower is one tap, refused while it is empty. Nothing empties it.
pub async fn set_live_cap<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<CapBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    if b.dollars < 1 {
        return Err(ApiError::bad(
            "The Moomoo LIVE buy limit is a whole number of dollars, 1 or more: nothing was changed.",
        ));
    }
    let now = app.moomoo_live_cap()?;
    let path = "/api/moomoo/live/cap";
    let raise = now.is_none_or(|n| b.dollars > n);
    if raise {
        if !b.confirm || b.from != now {
            return Err(ApiError::bad(format!(
                "Setting the Moomoo LIVE buy limit from {} to ${} (real money) needs its confirm, naming {}, and your screen password or a key: nothing was changed.",
                limit_words(now),
                b.dollars,
                limit_words(now)
            )));
        }
        crate::proof::prove(
            &app,
            peer,
            &headers,
            crate::proof::action::MOOMOO_LIVE_CAP_RAISE,
            crate::proof::Proof::new(b.password, b.key),
            path,
        )
        .await?;
    }
    let at = store::stamp(Utc::now());
    let sig = engine::seal::sign_row(&app.root, &cap_text(b.dollars, &at)).ok_or_else(|| {
        ApiError::bad("the seal key is missing or unreadable: nothing was changed.")
    })?;
    let genuine =
        |d: i64, a: &str, s: &str| engine::seal::row_signed(&app.root, &cap_text(d, a), s);
    let done = if raise {
        app.store()
            .mlive_raise_cap(b.dollars, now, (BY, &at, &sig), &genuine)?
    } else {
        app.store()
            .mlive_lower_cap(b.dollars, (BY, &at, &sig), &genuine)?
    };
    if !done {
        return Err(ApiError::bad(format!(
            "The Moomoo LIVE buy limit was not changed: it is {} now, not the {} this asked from. Nothing was changed.",
            limit_words(app.moomoo_live_cap()?),
            limit_words(now)
        )));
    }
    app.log(
        path,
        peer,
        &format!(
            "Moomoo LIVE buy limit {} to ${}",
            if raise { "raised" } else { "lowered" },
            b.dollars
        ),
    );
    Ok(Json(
        json!({"saved": true, "cap": app.moomoo_live_cap()?, "cap_src": SRC_CAP}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_warns_five_days_before_its_thirty() {
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        let at = |entered: &str, today: &str| age_json(Some(entered), d(today));
        assert_eq!(at("2026-12-01", "2026-12-25")["state"], "ok");
        assert_eq!(at("2026-12-01", "2026-12-26")["state"], "renew");
        assert_eq!(at("2026-12-01", "2026-12-26")["days_left"], 5);
        assert_eq!(at("2026-12-01", "2026-12-31")["state"], "expired");
        assert_eq!(at("2026-12-01", "2027-01-05")["days_left"], 0);
        assert_eq!(age_json(None, d("2026-12-01"))["state"], "unknown");
        assert_eq!(age_json(Some("junk"), d("2026-12-01"))["state"], "unknown");
        assert_eq!(warn_line(Some("2026-12-01"), d("2026-12-25")), None);
        assert_eq!(
            warn_line(Some("2026-12-01"), d("2026-12-27")).unwrap(),
            "Moomoo trade key: 4 days left of its 30. Make a new one: station moomoo-trade-key new live"
        );
        assert!(
            warn_line(Some("2026-12-01"), d("2027-01-02"))
                .unwrap()
                .contains("past its 30 days")
        );
        assert_eq!(warn_line(None, d("2026-12-01")), None);
    }

    #[test]
    fn another_ticket_s_signature_never_reads_as_moomoo_s() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let key = engine::seal::key(root).unwrap().0;
        let at = "2026-12-15T15:00:00.000Z";
        let ours = engine::seal::hmac_hex(&key, trading_text(true, BY, at).as_bytes());
        assert!(engine::seal::row_signed(
            root,
            &trading_text(true, BY, at),
            &ours
        ));
        let webull = ["web", "ull_live_trading"].concat();
        for other in [format!("{webull}|true|{BY}|{at}"), cap_text(500, at)] {
            let sig = engine::seal::hmac_hex(&key, other.as_bytes());
            assert!(!engine::seal::row_signed(
                root,
                &trading_text(true, BY, at),
                &sig
            ));
        }
        let webull_cap =
            engine::seal::hmac_hex(&key, format!("webull_live_cap|500|{at}").as_bytes());
        assert!(!engine::seal::row_signed(
            root,
            &cap_text(500, at),
            &webull_cap
        ));
        let s = store::Store::open_in_memory().unwrap();
        let genuine =
            |d: i64, a: &str, sig: &str| engine::seal::row_signed(root, &cap_text(d, a), sig);
        assert!(
            s.mlive_raise_cap(500, None, (BY, at, &webull_cap), &|_, _, _| true)
                .unwrap()
        );
        assert_eq!(
            s.mlive_cap(&genuine).unwrap(),
            None,
            "a Webull-signed limit reads empty"
        );
    }

    #[test]
    fn a_pick_is_salted_and_never_holds_the_id() {
        let id = AccId::parse("281756476993718572").unwrap();
        let a = pick("salt-a", &id);
        assert_eq!(a.len(), 16);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, pick("salt-b", &id));
        let twin = AccId::parse("999756476993718572").unwrap();
        assert_ne!(a, pick("salt-a", &twin), "the same last four, two picks");
    }

    #[test]
    fn rows_of_one_account_are_named_together() {
        let acct = |id: &str, group: Option<u32>| live::Account {
            id: AccId::parse(id).unwrap(),
            firm: "FUTUINC".into(),
            markets: vec![2],
            acc_type: "margin".into(),
            name: String::new(),
            group,
        };
        let list = [
            acct("281756476993718572", Some(1)),
            acct("281756476993711059", Some(1)),
            acct("281756476993710003", None),
        ];
        assert_eq!(
            group_lines(&list),
            ["…8572 and …1059 are parts of one Moomoo account."]
        );
        assert!(group_lines(&list[2..]).is_empty());
    }

    #[test]
    fn stamp_hex_segments_stay_within_bounded_width() {
        let s = stamp_hex([(u64::MAX, u64::MAX, u32::MAX, u64::MAX); 2]);
        let parts: Vec<&str> = s.split(':').collect();
        assert_eq!(parts[0], "k");
        assert_eq!(parts.len(), 9);
        assert!(parts[1..].iter().all(|p| !p.is_empty() && p.len() <= 16));
    }
}
