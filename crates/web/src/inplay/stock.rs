//! One stock of the page In play: its book and trades with the program's line under each, what
//! the user holds of it, its news and what AskJ said of it.

use axum::extract::Query;

use super::*;
use crate::microstructure::levels;

/// A book older than this is not used for a line. Its age is told.
const BOOK_FOR_MS: i64 = 5_000;
/// How long an earlier book is kept to compare with.
const BOOKS_KEPT_MS: i64 = 30_000;
const BOOK_ROWS: usize = 10;
const TRADES: usize = 40;
const HEADLINES: usize = 10;

/// An open stop and target of the program's own.
struct Plan {
    /// As the start of the account's key says it: "alpaca:paper" or "webull:live:…".
    account: String,
    stop: Option<f64>,
    target: Option<f64>,
    why: Option<String>,
}

/// "partially_filled" as people say it.
fn said(word: &str) -> String {
    word.to_lowercase().replace('_', " ")
}

/// When the oldest of the books shown as one is from. None where one does not say.
fn oldest(venues: &Value) -> Option<i64> {
    let times = venues.as_array()?.iter().map(|v| v["time_ms"].as_i64());
    times.min()?
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// The line under a stock's book. The book is noted for the next ones to be compared with,
    /// so the loop reads it for each stock of the list. None while a part of it is old.
    pub(super) fn inplay_wall(&self, symbol: &str) -> Option<String> {
        let (venues, newest, _) = self.schwab.market.stream.live_book(symbol)?;
        let now = self.host.now().timestamp_millis();
        let (at, _) = newest.zip(oldest(&venues).filter(|t| now - t <= BOOK_FOR_MS))?;
        let asks = levels(&venues, "asks", false).into_iter();
        let book = lines::book(at, asks.map(|(price, size, _)| (price, size)));
        let mut seen = self.inplay.seen();
        let was = seen.asks.entry(symbol.to_string()).or_default();
        was.retain(|b| (0..=BOOKS_KEPT_MS).contains(&(at - b.at)));
        let earlier = was.iter().rfind(|b| at - b.at >= lines::APART_MS);
        let line = lines::sell_wall(&book, earlier);
        if was.back().is_none_or(|b| at - b.at >= 1_000) {
            was.push_back(book);
        }
        line
    }

    fn inplay_book(&self, symbol: &str, now: DateTime<Utc>) -> Option<Value> {
        let (venues, ..) = self.schwab.market.stream.live_book(symbol)?;
        let at = oldest(&venues);
        let side = |side: &str, descending: bool| -> Vec<Value> {
            (levels(&venues, side, descending).into_iter())
                .take(BOOK_ROWS)
                .map(|(price, size, _)| json!({"price": price, "size": size}))
                .collect()
        };
        Some(json!({
            "at": at.and_then(DateTime::from_timestamp_millis).map(store::stamp),
            "age_s": at.map(|t| (now.timestamp_millis() - t).max(0) / 1000),
            "bids": side("bids", true),
            "asks": side("asks", false),
            "line": self.inplay_wall(symbol),
        }))
    }

    fn inplay_tape(&self, symbol: &str, now: DateTime<Utc>) -> Option<Value> {
        let (stream, now) = (&self.schwab.market.stream, now.timestamp_millis());
        let trades = stream.recent_ticks(symbol);
        let newest = trades.first()?["time_ms"].as_i64()?;
        let stamp = |ms: Option<i64>| {
            ms.and_then(DateTime::from_timestamp_millis)
                .map(store::stamp)
        };
        let rows = trades.iter().take(TRADES).map(|t| {
            let side = match t["side"].as_str() {
                Some("BUY") => Some("buy"),
                Some("SELL") => Some("sell"),
                _ => None,
            };
            json!({
                "at": stamp(t["time_ms"].as_i64()), "price": t["price"], "size": t["size"],
                "side": side,
            })
        });
        let minute = stream.last_minute(symbol, now);
        Some(json!({
            "at": stamp(Some(newest)),
            "age_s": (now - newest).max(0) / 1000,
            "trades": rows.collect::<Vec<_>>(),
            "line": minute.and_then(|(t, heard)| lines::last_minute(&t, heard)),
        }))
    }

    /// Why Schwab's stream gave none of what it is asked for.
    fn inplay_silent(&self, none: &str) -> String {
        let stream = &self.schwab.market.stream;
        match stream.last_error() {
            _ if !schwab::market::signed_in(&self.root, Utc::now()) => {
                "Schwab is signed out".into()
            }
            Some((_, true)) => "Schwab is signed out".into(),
            Some((why, false)) => why,
            None if stream.connected() => none.into(),
            None => "Connecting to Schwab".into(),
        }
    }

    /// The order column's own looks at Alpaca and Webull, asked for while this page is. Each is
    /// kept ten seconds, and nobody waits for them here.
    fn inplay_look_again(&self) {
        let Ok(one) = self.inplay.looking.clone().try_lock_owned() else {
            return;
        };
        let a = self.app();
        tokio::spawn(async move {
            let _one = one;
            tokio::join!(a.alpaca_look_read(), a.webull_look_again());
        });
    }

    fn inplay_plans(&self, symbol: &str) -> anyhow::Result<Vec<Plan>> {
        let mut out = vec![];
        for (mode, live) in [("paper", false), ("live", true)] {
            let alpaca = self.open_alpaca_stops(live)?.into_iter();
            let alpaca = alpaca.map(|r| (format!("alpaca:{mode}"), r));
            let webull = self.open_webull_stops(live)?.into_iter();
            let webull = webull.map(|r| (format!("webull:{mode}:{}", r.account_key), r));
            let open = alpaca.chain(webull).filter(|(_, r)| r.symbol == symbol);
            out.extend(open.map(|(account, r)| Plan {
                account,
                stop: r.stop.filter(|_| r.why.is_none()),
                target: r.target.filter(|_| r.why.is_none()),
                why: r.why,
            }));
        }
        // One that would sell is told before one that would not.
        out.sort_by_key(|p| p.why.is_some());
        Ok(out)
    }

    /// What is held of a stock, its stop and target and its working orders, by account, as the
    /// program read them last. Then each account with when it was read or why it is not, and
    /// what went wrong in the reads, if anything did.
    fn inplay_yours(
        &self,
        symbol: &str,
        accounts: &[(Acct, Option<Unread>)],
        now: DateTime<Utc>,
    ) -> anyhow::Result<(Vec<Value>, Vec<Value>, Option<String>)> {
        let plans = self.inplay_plans(symbol)?;
        let (mut yours, mut rows, mut wrong) = (vec![], vec![], vec![]);
        for (a, unread) in accounts {
            let name = format!("{} {}", a.label, a.mode.to_uppercase());
            let at = (a.positions_at.or(a.read_at)).filter(|_| unread.is_none());
            // Schwab's read gives no working orders.
            let whole = a.working_read || a.broker == "Schwab" || a.figure("equity") == Some(0.0);
            let old = at.is_some_and(|at| now - at > HELD_FOR);
            let why = match unread {
                Some(Unread::Stands(w) | Unread::Yet(w)) => Some(*w),
                Some(Unread::Failed(w)) => {
                    wrong.push(format!("{name}: {w}."));
                    Some("not read")
                }
                None if !whole || old => {
                    let said = a
                        .problem
                        .as_deref()
                        .or((!whole).then_some("orders not read"));
                    wrong.extend(said.map(|w| format!("{name}: {}.", w.trim_end_matches('.'))));
                    None
                }
                None => None,
            };
            rows.push(json!({"name": name, "read_at": at.map(store::stamp), "why": why}));
            if unread.is_none() {
                let plan = plans.iter().find(|p| p.account == a.key);
                yours.extend(yours_in(a, plan, symbol, at));
            }
        }
        Ok((yours, rows, (!wrong.is_empty()).then(|| wrong.join(" "))))
    }

    fn inplay_stock_json(&self, symbol: &str) -> anyhow::Result<Value> {
        let now = self.host.now();
        let kept = self.inplay_kept()?;
        let news = crate::newsfeed::page_headlines(self, symbol, HEADLINES)?;
        let news = news.into_iter().map(|n| {
            json!({
                "id": n.id, "at": n.published_at, "headline": n.headline,
                "screen_only": store::is_screen_only_source(&n.source), "source": n.source,
                "link": n.link, "release": crate::no_news::press_release(&n),
            })
        });
        // Signed out nothing more comes: the last book and trades are no news of the stock.
        let (book, tape) = if schwab::market::signed_in(&self.root, Utc::now()) {
            (self.inplay_book(symbol, now), self.inplay_tape(symbol, now))
        } else {
            (None, None)
        };
        let accounts = self.accounts_shown();
        let (yours, rows, yours_why) = self.inplay_yours(symbol, &accounts, now)?;
        let words = kept.words.iter().rev().filter(|w| w.symbol == symbol);
        let mut v = self.inplay_price(symbol);
        v["symbol"] = json!(symbol);
        v["name"] = json!(self.inplay_name(symbol));
        v["listed"] = json!(kept.on(symbol).is_some());
        v["state"] = json!(self.inplay_state(symbol, &accounts));
        v["book_why"] = json!(book.is_none().then(|| self.inplay_silent("No book yet")));
        v["book"] = json!(book);
        v["tape_why"] = json!(tape.is_none().then(|| self.inplay_silent("No trades yet")));
        v["tape"] = json!(tape);
        v["yours"] = json!(yours);
        v["accounts"] = json!(rows);
        v["yours_why"] = json!(yours_why);
        v["news"] = json!(news.collect::<Vec<_>>());
        v["words"] = json!(words.map(Word::json).collect::<Vec<_>>());
        Ok(v)
    }
}

/// One account's part of a stock, read `at`. None without shares, a stop or an order there.
fn yours_in(
    a: &Acct,
    plan: Option<&Plan>,
    symbol: &str,
    at: Option<DateTime<Utc>>,
) -> Option<Value> {
    let held = a.positions.iter().find(|l| l.symbol == symbol);
    let orders: Vec<Value> = (a.working.iter())
        .filter(|w| w.symbol == symbol)
        .map(|w| {
            // No broker's read gives a stop price: the program watches the stops itself.
            json!({
                "side": said(&w.side), "shares": w.qty, "kind": said(&w.kind), "limit": w.price,
                "stop": null, "state": said(&w.status),
            })
        })
        .collect();
    (held.is_some() || plan.is_some() || !orders.is_empty()).then(|| {
        json!({
            "broker": a.broker, "mode": a.mode.to_uppercase(), "account": a.label,
            "shares": held.map_or(0.0, |l| l.qty), "average": held.and_then(|l| l.avg),
            "read_at": at.map(store::stamp),
            "stop": plan.and_then(|p| p.stop), "target": plan.and_then(|p| p.target),
            "stop_why": plan.and_then(|p| p.why.as_ref()),
            "orders": a.working_read.then_some(orders),
        })
    })
}

#[derive(Deserialize)]
pub struct StockQ {
    symbol: String,
}

pub async fn inplay_stock<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<StockQ>,
) -> Answer {
    app.require(&headers)?;
    let symbol = symbol_of(&q.symbol)?;
    app.schwab_want_stream(&symbol, true);
    app.inplay_look_again();
    Ok(Json(app.inplay_stock_json(&symbol)?))
}
