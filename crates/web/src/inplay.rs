//! AskJ's list: up to three stocks the user put in play, watched until 8 PM.
//!
//! Only a signed-in tap changes the list. Nothing here sends, changes or cancels an order.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use alerts::Messenger;
use anyhow::Context as _;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Duration, Utc};
use engine::OrderPort;
use engine::calendar::{self, Phase};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::accounts::{Acct, Unread};
use crate::stock_look::StockLook;
use crate::{Answer, ApiError, App, Inner};

mod lines;
mod stock;
mod words;

pub use stock::inplay_stock;
pub use words::inplay_read;

/// The most stocks on the list: the user's own number.
const MOST: usize = 3;
/// The one row the list and what AskJ said of it are kept in.
const KEPT: &str = "inplay";
/// How long a headline AskJ was given is remembered. It outlives the list, so a stock put on it
/// again the next morning is not paid for twice.
const READ_FOR: Duration = Duration::days(3);
/// What was read of an account longer ago than this is told with its time.
const HELD_FOR: Duration = Duration::seconds(60);
/// The words kept for one day.
const WORDS_MOST: usize = 60;

#[derive(Default)]
pub struct InPlay {
    /// Held while the kept row is read, changed and written.
    edit: Mutex<()>,
    seen: Mutex<Seen>,
    /// One round of the order column's looks at a time.
    looking: Arc<tokio::sync::Mutex<()>>,
    /// The readings under way, by stock.
    reading: Mutex<HashMap<String, Arc<Reading>>>,
}

/// What one tap on Read it brings, for every tap that came meanwhile.
type Reading = tokio::sync::OnceCell<Result<Word, (StatusCode, String)>>;

/// What is only known while the program runs.
#[derive(Default)]
struct Seen {
    looks: HashMap<String, StockLook>,
    /// The asks of the last half minute's books, by stock.
    asks: HashMap<String, VecDeque<strategies::setups::Book>>,
    names: HashMap<String, String>,
    named: HashSet<String>,
    /// The state of the news table the headlines were last read at.
    news_rev: Option<u64>,
    /// The stocks AskJ could not be asked about when they were put on the list.
    due: HashSet<String>,
    rest_until: Option<DateTime<Utc>>,
}

impl InPlay {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn reading(&self) -> MutexGuard<'_, HashMap<String, Arc<Reading>>> {
        self.reading.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Listed {
    symbol: String,
    added_at: DateTime<Utc>,
}

/// What AskJ said, and what it was asked about: "added", "news" or "read".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Word {
    symbol: String,
    at: DateTime<Utc>,
    text: String,
    about: String,
}

impl Word {
    fn json(&self) -> Value {
        json!({"at": store::stamp(self.at), "text": self.text, "about": self.about})
    }
}

/// A headline AskJ was given, as `words::plain` spells it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Read {
    headline: String,
    at: DateTime<Utc>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    list: Vec<Listed>,
    words: Vec<Word>,
    read: Vec<Read>,
}

impl Kept {
    fn on(&self, symbol: &str) -> Option<&Listed> {
        self.list.iter().find(|l| l.symbol == symbol)
    }

    fn symbols(&self) -> Vec<String> {
        self.list.iter().map(|l| l.symbol.clone()).collect()
    }

    /// Lets go of what is over: the list ends at 8 PM New York of each trading day, and what was
    /// added after that is of the next one.
    fn tidy(&mut self, now: DateTime<Utc>) {
        let day = calendar::limit_day(now);
        self.list.retain(|l| calendar::limit_day(l.added_at) == day);
        self.words.retain(|w| calendar::limit_day(w.at) == day);
        self.read.retain(|r| now - r.at < READ_FOR);
    }
}

fn kept_of(row: Option<&str>) -> anyhow::Result<Kept> {
    row.map_or_else(
        || Ok(Kept::default()),
        |t| serde_json::from_str(t).context("the list in play could not be read"),
    )
}

/// "10:14", New York time, with its day when that is not today.
fn clock(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let (day, time) = calendar::ny(at);
    let time = time.format("%-I:%M");
    if day == calendar::ny(now).0 {
        time.to_string()
    } else {
        format!("{}, {time}", day.format("%b %-d"))
    }
}

/// Any US stock, as Alpaca writes it: "BRK.B".
fn symbol_of(text: &str) -> Result<String, ApiError> {
    let s = text.trim().to_ascii_uppercase();
    if crate::vendors::alpaca_symbol_ok(&s) && s.starts_with(|c: char| c.is_ascii_uppercase()) {
        Ok(s)
    } else {
        Err(ApiError::bad("That is not a stock symbol."))
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn inplay_kept(&self) -> anyhow::Result<Kept> {
        let mut k = kept_of(self.store().mark(KEPT)?.as_deref())?;
        k.tidy(self.host.now());
        Ok(k)
    }

    /// Every change of the kept row, one at a time. Each open window hears of a changed list, and
    /// the news is told each time which stocks to follow.
    fn inplay_change<T>(&self, change: impl FnOnce(&mut Kept) -> T) -> anyhow::Result<T> {
        let _one = self.inplay.edit.lock().unwrap_or_else(|e| e.into_inner());
        let was = kept_of(self.store().mark(KEPT)?.as_deref())?;
        let mut k = was.clone();
        k.tidy(self.host.now());
        let out = change(&mut k);
        if k != was {
            self.store()
                .set_mark(KEPT, Some(&serde_json::to_string(&k)?))?;
        }
        self.news_live.follow(k.symbols().into_iter().collect());
        if k.symbols() != was.symbols() {
            let _ = self.news_live.tx.send(json!({"list": k.symbols()}));
        }
        Ok(out)
    }

    /// The last trade known of a stock, its change since the close before, and its time. No
    /// source is asked: the loop's look, or Schwab's stream while it sends this stock.
    fn inplay_price(&self, symbol: &str) -> Value {
        let look = self.inplay.seen().looks.get(symbol).cloned();
        let looked = look.and_then(|l| {
            let num = |t: &Option<String>| t.as_deref().and_then(|t| t.parse::<f64>().ok());
            Some((l.last_ms?, num(&l.last)?, num(&l.prev_close)))
        });
        let streamed = (self.schwab.market.stream)
            .live_quote(symbol, std::time::Duration::from_secs(120))
            .and_then(|q| {
                let at = q["trade_time"].as_i64().or(q["quote_time"].as_i64())?;
                Some((at, q["last"].as_f64()?, q["close"].as_f64()))
            });
        let newest = looked.into_iter().chain(streamed).max_by_key(|p| p.0);
        let Some((at, price, close)) = newest else {
            return json!({"price": null, "change_pct": null, "price_at": null});
        };
        let change = close
            .filter(|c| *c > 0.0)
            .map(|c| (price / c - 1.0) * 100.0);
        json!({
            "price": price,
            "change_pct": change.map(|c| (c * 100.0).round() / 100.0),
            "price_at": DateTime::from_timestamp_millis(at).map(store::stamp),
        })
    }

    /// What the program can say of a stock now, in one short sentence. Shares sold short are not
    /// among what it keeps of an account.
    fn inplay_state(&self, symbol: &str, accounts: &[(Acct, Option<Unread>)]) -> String {
        let now = self.host.now();
        let (halt, list) = self.halt_now(symbol, now);
        if let Some(h) = halt
            && h["state"] != "resumed"
            && let Some(at) = h["halted_at"].as_str().and_then(|t| t.parse().ok())
        {
            return format!("Halted {}", clock(at, now));
        }
        for (mode, on) in [("live", ""), ("paper", " on paper")] {
            let (mut shares, mut read) = (0.0, now);
            for (a, _) in accounts.iter().filter(|(a, _)| a.mode == mode) {
                if let Some(l) = a.positions.iter().find(|l| l.symbol == symbol) {
                    shares += l.qty;
                    read = read.min(a.positions_at.or(a.read_at).unwrap_or(now));
                }
            }
            let held = lines::shares(shares);
            if shares > 0.0 && now - read > HELD_FOR {
                return format!("You held {held}{on} at {}", clock(read, now));
            }
            if shares > 0.0 {
                return format!("You hold {held}{on}");
            }
        }
        // What was not read is not told as nothing.
        let open = |u: &Option<Unread>| matches!(u, Some(Unread::Yet(_) | Unread::Failed(_)));
        let unread = accounts.iter().filter(|(_, u)| open(u));
        let unread: HashSet<&str> = unread.map(|(a, _)| a.broker).collect();
        match unread.iter().next() {
            Some(broker) if unread.len() == 1 => format!("{broker} not read"),
            Some(_) => "Holdings not read".into(),
            None if list["read"] == false => "Halts not read".into(),
            None => "Nothing yet".into(),
        }
    }

    /// The company's name, once it is known. Schwab is asked for it once, when somebody first
    /// looks at the stock.
    fn inplay_name(&self, symbol: &str) -> Option<String> {
        let mut seen = self.inplay.seen();
        if let Some(n) = seen.names.get(symbol) {
            return Some(n.clone());
        }
        if schwab::market::signed_in(&self.root, Utc::now()) && seen.named.insert(symbol.into()) {
            let (a, s) = (self.app(), symbol.to_string());
            tokio::spawn(async move {
                if let Some(n) = a.schwab_named(&s).await.and_then(|n| n.name) {
                    a.inplay.seen().names.insert(s, n);
                }
            });
        }
        None
    }

    fn inplay_json(&self) -> anyhow::Result<Value> {
        let accounts = self.accounts_shown();
        let rows = self.inplay_kept()?.list.into_iter().map(|l| {
            let mut v = self.inplay_price(&l.symbol);
            v["name"] = json!(self.inplay_name(&l.symbol));
            v["state"] = json!(self.inplay_state(&l.symbol, &accounts));
            v["symbol"] = json!(l.symbol);
            v["added_at"] = json!(store::stamp(l.added_at));
            v
        });
        Ok(json!({
            "max": MOST,
            "list": rows.collect::<Vec<_>>(),
            "cost": self.inplay_cost(),
        }))
    }
}

/// The turn of the list in the loop that looks at prices: the stocks to price in the same read,
/// from 4 AM to 8 PM. Their books and trades are kept coming as long.
pub(crate) fn turn<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Vec<String> {
    // Read and tidied, and written only when 8 PM ended it.
    let kept = match app.inplay_change(|k| k.clone()) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("screen: {e:#}");
            Kept::default()
        }
    };
    let trading = matches!(
        calendar::session_phase(app.host.now()),
        Phase::Pre | Phase::Regular | Phase::Post
    );
    let watched = if trading { kept.symbols() } else { vec![] };
    app.schwab_want_listed(&watched);
    for s in &watched {
        app.inplay_wall(s);
    }
    words::news_came(app, &kept);
    watched
}

/// What the loop's read gave for the stocks of the list.
pub(crate) fn saw<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    listed: &[String],
    looks: &HashMap<String, StockLook>,
) {
    let mut seen = app.inplay.seen();
    seen.looks.retain(|s, _| listed.contains(s));
    for s in listed {
        if let Some(l) = looks.get(s).filter(|l| l.last.is_some()) {
            seen.looks.insert(s.clone(), l.clone());
        }
    }
}

pub async fn inplay_get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(app.inplay_json()?))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Do {
    Add,
    Remove,
    Swap,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    #[serde(rename = "do")]
    to_do: Do,
    symbol: String,
    /// For a swap: the stock that makes room.
    #[serde(default)]
    out: Option<String>,
}

fn body<T>(b: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    b.map(|Json(b)| b).map_err(|e| ApiError::bad(e.body_text()))
}

/// The user's tap: the one way onto the list and off it.
pub async fn inplay_set<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<Change>, JsonRejection>,
) -> Result<Response, ApiError> {
    app.require(&headers)?;
    let b = body(b)?;
    let symbol = symbol_of(&b.symbol)?;
    let out = b.out.as_deref().map(symbol_of).transpose()?;
    if matches!(b.to_do, Do::Swap) && out.is_none() {
        return Err(ApiError::bad(
            "A swap names the stock to take off in \"out\".",
        ));
    }
    let new = Listed {
        symbol: symbol.clone(),
        added_at: app.host.now(),
    };
    // Whether the stock came onto the list, or the list it found full.
    let done = app.inplay_change(|k| {
        if matches!(b.to_do, Do::Remove) {
            k.list.retain(|l| l.symbol != symbol);
            return Ok(false);
        }
        if k.on(&symbol).is_some() {
            return Ok(false);
        }
        match k.list.iter().position(|l| Some(&l.symbol) == out.as_ref()) {
            Some(i) => k.list[i] = new,
            None if k.list.len() >= MOST => return Err(k.symbols()),
            None => k.list.push(new),
        }
        Ok(true)
    })?;
    match done {
        Err(list) => {
            let full = json!({"full": true, "list": list});
            return Ok((StatusCode::CONFLICT, Json(full)).into_response());
        }
        Ok(true) => words::added(&app, &symbol),
        Ok(false) => {}
    }
    let did = match b.to_do {
        Do::Add => "put on",
        Do::Remove => "taken off",
        Do::Swap => "swapped onto",
    };
    app.log("/api/inplay", peer, &format!("{symbol} {did} AskJ's list"));
    Ok(Json(app.inplay_json()?).into_response())
}
