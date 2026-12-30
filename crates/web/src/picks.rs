//! The user's own two lists. Day holds what they look at now: a stock drops off after two trading
//! days. Keep holds what they stay with. Both are ordinary watchlists, and nothing here reads an
//! account or an order.

use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use store::picks::{Put, Role, To};

use super::{Answer, ApiError, App, Inner, calendar, symbol_ok};
use alerts::Messenger;
use engine::OrderPort;

const NOTE_MAX: usize = 200;
const BY: &str = "jeszie";

/// The trading day the Day list was last cleared for.
#[derive(Default)]
pub struct Picks(Mutex<Option<NaiveDate>>);

/// Since when a stock may be on the Day list: the evening before the last trading day began, so
/// it stands there the day it was added and the next one, until 8 PM New York.
fn day_list_from(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let today = calendar::limit_day_start(now)?;
    calendar::limit_day_start(today - chrono::Duration::seconds(1))
}

fn role_of(key: &str) -> Option<Role> {
    Role::ALL.into_iter().find(|r| r.key() == key)
}

/// A price as text, or none for what is no price.
fn price_text(price: Option<f64>) -> Option<String> {
    price
        .filter(|p| p.is_finite() && *p > 0.0 && *p < 1e7)
        .map(|p| format!("{}", (p * 1e6).round() / 1e6))
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// Takes off the Day list what is over, and tells every window when something went.
    pub(crate) fn day_list_tidy(&self) -> anyhow::Result<()> {
        let now = self.host.now();
        let Some(from) = day_list_from(now) else {
            return Ok(());
        };
        let gone = (self.store()).day_list_over(&store::stamp(from), &store::stamp(now))?;
        if !gone.is_empty() {
            self.lists_changed();
        }
        Ok(())
    }

    /// Every open window hears what is on the two lists, and reads its lists again.
    pub(crate) fn lists_changed(&self) {
        match self.picks_json() {
            Ok(v) => {
                self.tell_screens(json!({ "picks": v }));
            }
            Err(e) => eprintln!("screen: the lists could not be told: {e:#}"),
        }
    }

    fn picks_json(&self) -> anyhow::Result<Value> {
        let st = self.store();
        let mut v = json!({"notes": st.stock_notes()?});
        for role in Role::ALL {
            let l = st.role_list(role)?;
            v[role.key()] = json!({
                "id": l.as_ref().map(|l| l.id),
                "symbols": l.iter().flat_map(|l| &l.items).map(|i| &i.symbol).collect::<Vec<_>>(),
            });
        }
        Ok(v)
    }

    /// Every watchlist, each with what it is: Day, Keep, or a day of the scanner's.
    pub(crate) fn lists_json(&self) -> anyhow::Result<Vec<Value>> {
        let st = self.store();
        let roles = st.watch_roles()?;
        let days = st.daily_lists()?;
        let of = |id: i64| {
            let role = roles.iter().find(|r| r.1 == id).map(|r| r.0.key());
            role.or(days
                .iter()
                .any(|d| d.watchlist_id == Some(id))
                .then_some("scanner"))
        };
        let lists = st.watchlists()?;
        Ok(lists
            .into_iter()
            .map(|l| {
                let role = of(l.id);
                let mut v = json!(l);
                v["role"] = json!(role);
                v
            })
            .collect())
    }

    /// What a stock trades at, from what is streaming anyway. Nothing is asked for it.
    fn pick_price(&self, symbol: &str) -> Option<f64> {
        let q = (self.schwab.market.stream).live_quote(symbol, Duration::from_secs(120))?;
        q["last"].as_f64()
    }

    /// Runs `f` with the stock as the store takes it: its kind, the time, the trading day it
    /// counts for and its price now. Interactive Brokers is not asked: a tap never waits.
    pub(crate) fn as_pick<T>(
        &self,
        symbol: &str,
        price: Option<f64>,
        f: impl FnOnce(&store::Store, &Put) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let now = self.host.now();
        let st = self.store();
        let kind = self.kind_for(&st.watchlists()?, symbol);
        let day = calendar::limit_day(now).unwrap_or(calendar::ny(now).0);
        let price = price_text(price).or_else(|| price_text(self.pick_price(symbol)));
        let put = Put {
            symbol,
            kind: &kind,
            by: BY,
            at: &store::stamp(now),
            day: &day.to_string(),
            price: price.as_deref(),
        };
        f(st, &put)
    }
}

/// The two lists' turn in the loop that looks at prices: once for each trading day.
pub(crate) fn turn<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let day = calendar::limit_day(app.host.now());
    let mut last = app.picks.0.lock().unwrap_or_else(|e| e.into_inner());
    if *last == day {
        return;
    }
    match app.day_list_tidy() {
        Ok(()) => *last = day,
        Err(e) => eprintln!("screen: the Day list was not cleared: {e:#}"),
    }
}

pub async fn picks_get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    app.day_list_tidy()?;
    Ok(Json(app.picks_json()?))
}

/// "day", "keep", or the number of a list.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Where {
    List(i64),
    Role(String),
}

impl Where {
    fn to(&self) -> Result<To, ApiError> {
        match self {
            Where::List(id) => Ok(To::List(*id)),
            Where::Role(key) => role_of(key)
                .map(To::Role)
                .ok_or_else(|| ApiError::bad("A list is \"day\", \"keep\" or its number.")),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase", deny_unknown_fields)]
pub enum Change {
    /// Onto a list: Day when none is named. `from` is the user's list it leaves; Day and Keep
    /// never hold the same stock.
    Put {
        symbol: String,
        #[serde(default)]
        to: Option<Where>,
        #[serde(default)]
        from: Option<i64>,
        #[serde(default)]
        price: Option<f64>,
    },
    /// Off one list, or off Day and Keep when none is named.
    Remove {
        symbol: String,
        #[serde(default)]
        from: Option<i64>,
    },
    /// An empty text takes the note away.
    Note { symbol: String, text: String },
}

pub async fn picks_set<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<Change>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = b.map_err(|e| ApiError::bad(e.body_text()))?;
    let (Change::Put { symbol, .. } | Change::Remove { symbol, .. } | Change::Note { symbol, .. }) =
        &b;
    let symbol = symbol.trim().to_ascii_uppercase();
    if !symbol_ok(&symbol) || !symbol.starts_with(|c: char| c.is_ascii_uppercase()) {
        return Err(ApiError::bad("That is not a stock symbol."));
    }
    let words = |e: anyhow::Error| ApiError::bad(e.to_string());
    // What is over goes first: a stock put back today starts its two days anew.
    app.day_list_tidy()?;
    let did = match &b {
        Change::Put {
            to, from, price, ..
        } => {
            let to = to.as_ref().map_or(Ok(To::Role(Role::Day)), Where::to)?;
            let mut off: Vec<To> = from.iter().map(|id| To::List(*id)).collect();
            if from.is_none() || matches!(to, To::Role(_)) {
                off.extend(Role::ALL.map(To::Role));
            }
            let l = app
                .as_pick(&symbol, *price, |st, p| st.put_on_list(p, to, &off))
                .map_err(words)?;
            format!("{symbol} put on {}", l.id)
        }
        Change::Remove { from, .. } => {
            app.as_pick(&symbol, None, |st, p| st.take_off_list(p, *from))
                .map_err(words)?;
            match from {
                Some(id) => format!("{symbol} taken off {id}"),
                None => format!("{symbol} taken off Day and Keep"),
            }
        }
        Change::Note { text, .. } => {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.chars().count() > NOTE_MAX || text.chars().any(char::is_control) {
                return Err(ApiError::bad(format!(
                    "A note is at most {NOTE_MAX} characters."
                )));
            }
            (app.store()).set_stock_note(&symbol, &text, &store::stamp(app.host.now()))?;
            format!("{symbol} noted")
        }
    };
    app.log("/api/picks", peer, &did);
    app.lists_changed();
    Ok(Json(app.picks_json()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: &str) -> DateTime<Utc> {
        t.parse().unwrap()
    }

    /// Whether a stock added at `added` still stands on the Day list at `now`.
    fn stands(added: &str, now: &str) -> bool {
        at(added) >= day_list_from(at(now)).unwrap()
    }

    #[test]
    fn a_stock_stands_two_trading_days_until_8_pm() {
        // Added Monday Dec 28 at 10 AM: Monday and Tuesday.
        let monday = "2026-12-28T15:00:00Z";
        assert!(stands(monday, "2026-12-28T23:00:00Z"));
        assert!(stands(monday, "2026-12-30T00:59:00Z"), "Tuesday 7:59 PM");
        assert!(!stands(monday, "2026-12-30T01:00:00Z"), "Tuesday 8 PM");
        // Added on a Sunday, or Friday after 8 PM: it counts from Monday.
        for t in ["2026-12-27T17:00:00Z", "2026-12-26T01:30:00Z"] {
            assert!(stands(t, "2026-12-30T00:59:00Z"), "{t}");
            assert!(!stands(t, "2026-12-30T01:00:00Z"), "{t}");
        }
        // Over the New Year: added Thursday Dec 31, it stands until Monday Jan 4, 8 PM.
        let eve = "2026-12-31T15:00:00Z";
        assert!(stands(eve, "2027-01-03T15:00:00Z"));
        assert!(stands(eve, "2027-01-05T00:59:00Z"));
        assert!(!stands(eve, "2027-01-05T01:00:00Z"));
    }

    #[test]
    fn a_price_is_kept_as_it_was_shown() {
        assert_eq!(price_text(Some(3.42)).as_deref(), Some("3.42"));
        assert_eq!(price_text(Some(0.4213)).as_deref(), Some("0.4213"));
        for bad in [None, Some(0.0), Some(-1.0), Some(f64::NAN), Some(1e9)] {
            assert_eq!(price_text(bad), None);
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FocusBody {
    symbol: String,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    tile: Option<u8>,
}

/// Sends a symbol from another device (such as the iPhone scanner) to open desktop windows.
/// UI navigation only: never reads or writes any broker account or order.
pub async fn focus_symbol<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    body: Result<Json<Value>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(raw) = body.map_err(|_| ApiError::bad("Need JSON with symbol."))?;
    let req: FocusBody =
        serde_json::from_value(raw).map_err(|e| ApiError::bad(format!("Invalid focus: {e}")))?;
    let sym = req.symbol.trim().to_ascii_uppercase();
    if !symbol_ok(&sym) {
        return Err(ApiError::bad("Invalid symbol."));
    }
    let target = match req.target.as_deref() {
        None | Some("") | Some("trade") => "trade",
        Some("tile") => "tile",
        _ => return Err(ApiError::bad("Target must be \"trade\" or \"tile\".")),
    };
    let tile = if target == "tile" {
        let idx = req.tile.unwrap_or(0);
        if idx > 2 {
            return Err(ApiError::bad("Tile must be 0, 1, or 2."));
        }
        Some(idx)
    } else {
        None
    };
    app.tell_screens(json!({
        "focus": {
            "symbol": sym,
            "target": target,
            "tile": tile,
        }
    }));
    Ok(Json(json!({
        "ok": true,
        "symbol": sym,
        "target": target,
        "tile": tile,
    })))
}
