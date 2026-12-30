use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Value, json};

use store::picks::{Put, Role, To};

use super::{Answer, ApiError, App, Inner, calendar, kind_of, quote_json, symbol_ok};
use alerts::Messenger;
use engine::OrderPort;

const SCREEN_AUTHOR: &str = "jeszie";
pub const NAME_MAX: usize = 40;
pub const QUOTES_MAX: usize = 50;

pub fn clock_json(now: chrono::DateTime<chrono::Utc>) -> Value {
    use calendar::Phase;
    let (d, t) = calendar::ny(now);
    let open = calendar::is_open(now);
    let phase = calendar::session_phase(now);
    let words = match phase {
        Phase::Regular => format!(
            "NY OPEN · closes {}",
            calendar::close_time(d).format("%-I:%M %p")
        ),
        Phase::Pre => "NY PRE-MARKET · regular opens 9:30".to_string(),
        Phase::Post => "NY AFTER HOURS".to_string(),
        Phase::Night => "NY OVERNIGHT · regular opens 9:30".to_string(),
        Phase::Closed if calendar::is_trading_day(d) && t < calendar::open_time() => {
            "NY CLOSED · opens 9:30 AM".to_string()
        }
        Phase::Closed => match calendar::next_trading_day(d) {
            Some(n) => format!("NY CLOSED · opens {} 9:30 AM", n.format("%a %-d %b")),
            None => "NY CLOSED".to_string(),
        },
    };
    json!({
        "ny_date": d.to_string(),
        "ny_day": d.format("%a %-d %b").to_string().to_uppercase(),
        "ny_time": t.format("%H:%M").to_string(),
        "open": open,
        "phase": phase.word(),
        "words": words,
        "src": "the program's New York trading calendar (crates/engine/src/calendar.rs) and this server's clock",
    })
}

fn order_kind_words(order_type: &str) -> &'static str {
    match order_type {
        "MOO" => "at open",
        "LMT" => "limit",
        "STP" => "stop",
        "MKT" => "market",
        _ => "order",
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn kind_for(&self, lists: &[store::Watchlist], symbol: &str) -> String {
        lists
            .iter()
            .flat_map(|l| l.items.iter())
            .find(|i| i.symbol == symbol)
            .map(|i| i.kind.clone())
            .unwrap_or_else(|| "stock or fund".into())
    }

    pub(crate) fn orders_rows(&self, desk: &Value) -> Result<Vec<Value>, ApiError> {
        self.orders_rows_as(desk, false)
    }

    pub(crate) fn orders_rows_for_screen(&self, desk: &Value) -> Result<Vec<Value>, ApiError> {
        self.orders_rows_as(desk, true)
    }

    fn orders_rows_as(&self, desk: &Value, screen: bool) -> Result<Vec<Value>, ApiError> {
        let m = self.mode.as_str();
        let lists = self.store().watchlists()?;
        let mut rows = vec![];
        for p in desk["plans"].as_array().into_iter().flatten() {
            for i in p["intents"].as_array().into_iter().flatten() {
                let sym = i["symbol"].as_str().unwrap_or("");
                rows.push(json!({
                    "when": format!("{} open", p["session"].as_str().unwrap_or("")),
                    "book": p["strategy"], "side": i["side"], "shares": i["shares"],
                    "symbol": sym, "instrument": self.kind_for(&lists, sym),
                    "order_kind": "at open", "state": "saved",
                    "reason": p["text"], "src": p["src"],
                }));
            }
        }
        let mut orders = self.store().query_json(
            "SELECT id, strategy, mode, order_ref, side, symbol, shares, order_type, limit_price, stop_price, status, detail, parent_ref, session_day, created_at FROM orders WHERE mode = ?1 ORDER BY id DESC LIMIT 40",
            &[&m],
        )?;
        if screen {
            let o_m = engine::other(self.mode).as_str();
            let theirs = self.store().query_json(
                "SELECT id, strategy, mode, order_ref, side, symbol, shares, order_type, limit_price, stop_price, status, detail, parent_ref, session_day, created_at FROM orders WHERE mode = ?1 AND strategy = 'me' AND status IN ('sending','working','unknown') ORDER BY id DESC",
                &[&o_m],
            )?;
            orders.splice(0..0, theirs);
        }
        for o in orders {
            let strategy = o["strategy"].as_str().unwrap_or("");
            let sym = o["symbol"].as_str().unwrap_or("");
            let detail = o["detail"].as_str().unwrap_or("");
            let reason = if strategy == "me" {
                "your own trade from the order ticket".to_string()
            } else if o["parent_ref"].is_string() {
                "the stop under the sleeve's position, sent with its entry".to_string()
            } else if !detail.is_empty() {
                detail.to_string()
            } else {
                format!(
                    "{strategy}'s rules for the {} open (the evening report says why)",
                    o["session_day"].as_str().unwrap_or("")
                )
            };
            let mut row = json!({
                "when": o["created_at"], "book": strategy, "side": o["side"], "shares": o["shares"],
                "symbol": sym, "instrument": self.kind_for(&lists, sym),
                "order_kind": order_kind_words(o["order_type"].as_str().unwrap_or("")),
                "limit_price": o["limit_price"], "stop_price": o["stop_price"],
                "state": o["status"], "reason": reason,
                "src": format!("table orders, row id={}", o["id"]),
            });
            if screen {
                row["mode"] = o["mode"].clone();
                if strategy == "me" {
                    row["order_ref"] = o["order_ref"].clone();
                    row["order_type"] = o["order_type"].clone();
                    let om = if o["mode"] == self.mode.as_str() {
                        self.mode
                    } else {
                        engine::other(self.mode)
                    };
                    row["price_differs"] =
                        super::ownorders::mark_of_ref(self.store(), om, o["order_ref"].as_str());
                    row["ibkr_status"] =
                        super::ownorders::status_of_ref(self.store(), om, o["order_ref"].as_str());
                }
            }
            rows.push(row);
        }
        Ok(rows)
    }

    fn nudge_read_back(self: &Arc<Self>) {
        if engine::calendar::gateway_quiet(self.host.now()) {
            return;
        }
        {
            let mut last = self.poll_read_back.lock().expect("poll read-back");
            if last.is_some_and(|t| t.elapsed() < Duration::from_secs(300)) {
                return;
            }
            *last = Some(Instant::now());
        }
        let app = self.clone();
        tokio::spawn(async move {
            let _ = app.me_read_back().await;
        });
    }
}

pub async fn workspace<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    app.nudge_read_back();
    let conn = app.connection_cached();
    let mut v = app.desk_json(&conn)?;
    let system = app.system()?;
    let m = app.mode.as_str();
    if let Some(books) = v["books"].as_array_mut() {
        for b in books {
            let name = b["strategy"].as_str().unwrap_or("").to_string();
            let bm = match b["mode"].as_str() {
                Some("paper") => Some(station_core::Mode::Paper),
                Some("live") => Some(station_core::Mode::Live),
                _ => None,
            };
            if name == "me"
                && let Some(bm) = bm
            {
                for o in b["working"].as_array_mut().into_iter().flatten() {
                    o["price_differs"] =
                        super::ownorders::mark_of_ref(app.store(), bm, o["order_ref"].as_str());
                    o["ibkr_status"] =
                        super::ownorders::status_of_ref(app.store(), bm, o["order_ref"].as_str());
                }
            }
            let a = system.autonomy.get(&name).map(|a| a.paper.as_str());
            let held: f64 = b["positions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    let sh = p["shares"].as_f64().unwrap_or(0.0);
                    let px = p["last_close"]
                        .as_f64()
                        .or(p["avg_price"].as_f64())
                        .unwrap_or(0.0);
                    sh * px
                })
                .sum();
            let cash = b["cash"].as_f64().unwrap_or(0.0);
            b["autonomy"] = json!(a.unwrap_or("alerts"));
            b["autonomy_src"] = json!(format!(
                "table limit_settings, row key=autonomy_paper.{name}"
            ));
            b["value"] = json!(cash + held);
            b["value_src"] = json!(format!(
                "table books, row strategy={name} mode={m} (cash), plus table positions at the last close in table bars (or the average price where no close is kept)"
            ));
        }
    }
    v["orders"] = json!(app.orders_rows_for_screen(&v)?);
    v["clock"] = clock_json(app.host.now());
    Ok(Json(v))
}

pub async fn clock<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(clock_json(app.host.now())))
}

fn name_problem(name: &str) -> Option<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > NAME_MAX {
        return Some(format!("a watchlist name: 1 to {NAME_MAX} characters"));
    }
    if n.chars().any(|c| c.is_control()) {
        return Some("a watchlist name is plain text on one line".into());
    }
    None
}

pub async fn lists<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    app.day_list_tidy()?;
    Ok(Json(json!({
        "lists": app.lists_json()?,
        "max_lists": store::WATCHLISTS_MAX,
        "max_items": store::WATCH_ITEMS_MAX,
        "src": "tables watchlists and watchlist_items",
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameBody {
    name: String,
}

pub async fn create<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<NameBody>,
) -> Answer {
    app.require(&headers)?;
    if let Some(p) = name_problem(&b.name) {
        return Err(ApiError::bad(p));
    }
    let l = app
        .store()
        .create_watchlist(b.name.trim(), SCREEN_AUTHOR)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    app.log(
        "/api/watchlists",
        peer,
        &format!("created watchlist {}", l.id),
    );
    app.lists_changed();
    Ok(Json(json!(l)))
}

pub async fn delete<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Answer {
    app.require(&headers)?;
    let gone = app.store().delete_watchlist(id)?;
    app.log(
        "/api/watchlists/{id}/delete",
        peer,
        if gone { "deleted" } else { "no such list" },
    );
    app.lists_changed();
    Ok(Json(json!({"deleted": gone})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemBody {
    symbol: String,
    #[serde(default)]
    kind: Option<String>,
}

pub async fn add<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(b): Json<ItemBody>,
) -> Answer {
    app.require(&headers)?;
    let sym = b.symbol.trim().to_ascii_uppercase();
    if !symbol_ok(&sym) {
        return Err(ApiError::bad("a symbol: letters, digits, . or -, up to 12"));
    }
    let kind = match b.kind.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) if store::WATCH_KINDS.contains(&k) => k.to_string(),
        Some(k) => {
            return Err(ApiError::bad(format!(
                "{:?} is not a kind: stock, fund, option, future or other",
                k.chars().take(20).collect::<String>()
            )));
        }
        None => app.kind_from_ibkr(&sym).await,
    };
    // Typed onto Day or Keep it leaves the other one, and its price is kept, as with a tap.
    let role = (app.store().watch_roles()?.iter()).any(|r| r.1 == id);
    let l = if role {
        let off = Role::ALL.map(To::Role);
        app.as_pick(&sym, None, |st, p| {
            st.put_on_list(&Put { kind: &kind, ..*p }, To::List(id), &off)
        })
    } else {
        (app.store()).add_watch_item(id, &sym, &kind, SCREEN_AUTHOR)
    }
    .map_err(|e| ApiError::bad(e.to_string()))?;
    app.log(
        "/api/watchlists/{id}/add",
        peer,
        &format!("added {sym} ({kind}) to list {id}"),
    );
    app.lists_changed();
    Ok(Json(json!(l)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveBody {
    symbol: String,
}

pub async fn remove<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(b): Json<RemoveBody>,
) -> Answer {
    app.require(&headers)?;
    let sym = b.symbol.trim().to_ascii_uppercase();
    let l = app
        .store()
        .remove_watch_item(id, &sym)
        .map_err(|e| ApiError::bad(e.to_string()))?;
    app.log(
        "/api/watchlists/{id}/remove",
        peer,
        &format!("removed {sym} from list {id}"),
    );
    app.lists_changed();
    Ok(Json(json!(l)))
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) async fn kind_from_ibkr(&self, sym: &str) -> String {
        let d = tokio::time::timeout(
            Duration::from_secs(8),
            self.read("contract details", self.host.engine.details(sym, "STK")),
        )
        .await;
        match d {
            Ok(Ok(v)) => v
                .first()
                .map(|d| kind_of(&d.sec_type, &d.stock_type))
                .map(|k| if k == "unknown" { "other" } else { k })
                .unwrap_or("stock or fund")
                .to_string(),
            _ => "stock or fund".into(),
        }
    }
}

#[derive(Deserialize)]
pub struct QuotesQ {
    symbols: String,
}

fn quote_ttl(phase: calendar::Phase) -> Duration {
    if phase == calendar::Phase::Closed {
        Duration::from_secs(300)
    } else {
        Duration::from_secs(20)
    }
}

pub async fn quotes<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<QuotesQ>,
) -> Answer {
    app.require(&headers)?;
    let syms: Vec<String> = q
        .symbols
        .split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .take(QUOTES_MAX)
        .collect();
    if syms.iter().any(|s| !symbol_ok(s)) {
        return Err(ApiError::bad(
            "symbols: letters, digits, . or -, comma-separated",
        ));
    }
    let ttl = quote_ttl(calendar::session_phase(app.host.now()));
    let mut out = serde_json::Map::new();
    for s in syms {
        let cached = app.quotes.lock().expect("quotes").get(&s).cloned();
        let fresh = cached.as_ref().is_some_and(|(at, _)| at.elapsed() < ttl);
        if !fresh {
            app.refresh_quote(&s);
        }
        let mut v = match cached {
            Some((_, v)) => v,
            None => json!({"state": "reading", "words": format!("Reading {s} from IBKR…")}),
        };
        v["stale"] = json!(!fresh);
        out.insert(s, v);
    }
    let schwab = crate::schwab_market::overlay(app.as_ref(), &mut out, ttl).await;
    Ok(Json(
        json!({"quotes": out, "market_open": calendar::is_open(app.host.now()), "schwab": schwab}),
    ))
}

#[derive(Deserialize)]
pub struct TicketQuoteQ {
    symbol: String,
}

pub async fn ticket_quote<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<TicketQuoteQ>,
) -> Answer {
    app.require(&headers)?;
    let sym = q.symbol.trim().to_ascii_uppercase();
    if !symbol_ok(&sym) {
        return Err(ApiError::bad("not a symbol"));
    }
    let now = app.host.now();
    let quiet = engine::calendar::gateway_quiet(now);
    let cached = app.quotes.lock().expect("quotes").get(&sym).cloned();
    let fresh = cached
        .as_ref()
        .is_some_and(|(at, _)| at.elapsed() < quote_ttl(calendar::session_phase(now)));
    if !fresh {
        app.refresh_quote(&sym);
    }
    let quote = match cached {
        Some((_, mut v)) => {
            v["stale"] = json!(!fresh);
            v
        }
        None => json!({"state": "reading", "stale": true}),
    };
    let mode = app.host.engine.strategy_mode("me")?;
    let s = app.store();
    let held = s.position("me", mode, &sym)?;
    let selling = s.working_sell_shares("me", mode, &sym)?;
    Ok(Json(json!({
        "symbol": sym, "quote": quote, "quiet": quiet,
        "mode": mode.as_str(), "held": held, "selling": selling,
        "held_src": format!("table positions, row strategy=me mode={mode} symbol={sym}; table orders, working sales"),
    })))
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn refresh_quote(self: &Arc<Self>, sym: &str) {
        if engine::calendar::gateway_quiet(self.host.now()) {
            return;
        }
        if !self
            .quotes_reading
            .lock()
            .expect("quotes")
            .insert(sym.to_string())
        {
            return;
        }
        let app = self.clone();
        let sym = sym.to_string();
        tokio::spawn(async move {
            let at = chrono::Utc::now().to_rfc3339();
            let q = app.read("quote", app.host.engine.quote(&sym)).await;
            if let Ok(q) = &q {
                app.saw_quote(&sym, q.last, q.close, "IBKR quote, watchlist");
            }
            app.keep_quote(&sym, &q, &at);
            app.quotes_reading.lock().expect("quotes").remove(&sym);
        });
    }

    pub(crate) fn keep_quote(&self, sym: &str, q: &Result<broker::Quote, String>, at: &str) {
        let mut v = quote_json(sym, q, at);
        if let Ok(q) = q {
            let last = q.last.or(q.close);
            let change = match (q.last, q.close) {
                (Some(l), Some(c)) if c > 0.0 => Some((l - c, (l - c) / c * 100.0)),
                _ => None,
            };
            v["shown"] = json!(last);
            v["change"] = json!(change.map(|c| c.0));
            v["change_pct"] = json!(change.map(|c| c.1));
        }
        v["read_at"] = json!(at);
        let mut kept = self.quotes.lock().expect("quotes");
        kept.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(3600));
        kept.insert(sym.to_string(), (Instant::now(), v));
    }
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn the_clock_names_the_phase_and_quotes_stay_short_unless_closed() {
        let mon = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let at = |h, m| clock_json(calendar::ny_time(mon, h, m));
        assert_eq!(at(1, 0)["phase"], "night");
        assert_eq!(at(1, 0)["words"], "NY OVERNIGHT · regular opens 9:30");
        assert_eq!(at(5, 0)["words"], "NY PRE-MARKET · regular opens 9:30");
        assert_eq!(at(10, 0)["phase"], "regular");
        assert_eq!(at(10, 0)["words"], "NY OPEN · closes 4:00 PM");
        assert_eq!(at(17, 0)["words"], "NY AFTER HOURS");
        let sat = chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        let c = clock_json(calendar::ny_time(sat, 11, 0));
        assert_eq!(c["phase"], "closed");
        assert_eq!(c["words"], "NY CLOSED · opens Mon 7 Dec 9:30 AM");
        for p in [
            calendar::Phase::Pre,
            calendar::Phase::Regular,
            calendar::Phase::Post,
            calendar::Phase::Night,
        ] {
            assert_eq!(quote_ttl(p), Duration::from_secs(20));
        }
        assert_eq!(quote_ttl(calendar::Phase::Closed), Duration::from_secs(300));
    }
}
