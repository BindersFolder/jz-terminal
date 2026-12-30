//! Market-data reads that keep their connections open. The agent here sends
//! a GET to a path on [`allowed`]'s list and nothing else; each read still
//! waits its turn in the pace behind the stops' look, a Send or a cancel.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::chart::Range;
use super::market::{Market, ticker_ok};
use super::{BALANCE_GAP, Balance, Client, Key, Result, Site, TIMEOUT, UNTIL, pace};

const KEPT_PER_HOST: usize = 8;

pub const READ_ONLY: &str = "read_only";

static AGENTS: Mutex<Option<HashMap<(Site, String), ureq::Agent>>> = Mutex::new(None);

/// The market-data paths, after `/trade-api/v2`.
pub fn allowed(path: &str) -> bool {
    let Some(rest) = path.strip_prefix(super::PREFIX) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix('/') else {
        return false;
    };
    let s: Vec<&str> = rest.split('/').collect();
    match s.as_slice() {
        ["markets"] | ["markets", "candlesticks"] | ["events"] | ["series"] => true,
        ["search", "tags_by_categories"] => true,
        ["markets", t] | ["events", t] | ["series", t] => ticker_ok(t),
        ["markets", t, "orderbook"] => ticker_ok(t),
        ["margin", "markets"] | ["margin", "funding_rates", "estimate"] => true,
        ["margin", "markets", t] => ticker_ok(t),
        ["margin", "markets", t, "candlesticks"] => ticker_ok(t),
        ["margin", "markets", t, "orderbook"] => ticker_ok(t),
        ["margin", "trades"] | ["margin", "funding_rates", "historical"] => true,
        _ => false,
    }
}

struct ReadOnly;

impl ureq::Middleware for ReadOnly {
    fn handle(
        &self,
        req: ureq::Request,
        next: ureq::MiddlewareNext,
    ) -> std::result::Result<ureq::Response, ureq::Error> {
        let ok = req.method() == "GET" && req.request_url().is_ok_and(|u| allowed(u.path()));
        if ok {
            return next.handle(req);
        }
        let body = json!({"error": {"code": READ_ONLY}}).to_string();
        Err(ureq::Response::new(405, "Not sent", &body)
            .map(ureq::Error::from)
            .unwrap_or_else(|e| e))
    }
}

fn agent(site: Site, base: &str) -> ureq::Agent {
    AGENTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry((site, base.to_string()))
        .or_insert_with(|| {
            ureq::AgentBuilder::new()
                .timeout(TIMEOUT)
                .redirects(0)
                .resolver(super::lookup(Arc::new(Mutex::new(None))))
                .max_idle_connections_per_host(KEPT_PER_HOST)
                .middleware(ReadOnly)
                .build()
        })
        .clone()
}

/// A client for market data on the site's one kept agent. The key is read
/// from its files each time, as [`Client::open`] does.
pub fn open(root: &Path, site: Site) -> Result<Client> {
    let base = site.base_at(root);
    let until = UNTIL.with(|u| u.get());
    Ok(Client {
        site,
        agent: agent(site, &base),
        base,
        margin_base: site.margin_base_at(root),
        key: Key::load(root, site)?,
        waits: super::waits(),
        balance_gap: if cfg!(any(test, feature = "fake")) {
            Duration::ZERO
        } else {
            BALANCE_GAP
        },
        until: std::cell::Cell::new(until),
        ends: Arc::new(Mutex::new(until)),
        paced: pace::current(),
        gives_way: pace::gives_way(),
        too_many: Default::default(),
    })
}

/// What one pick of a market read, all started together.
pub struct Pick {
    pub market: Result<(Market, Value)>,
    pub event: Option<(String, Result<String>)>,
    pub history: Result<Value>,
    pub book: Result<Value>,
    pub cash: Option<Balance>,
    pub took: Vec<(&'static str, Duration)>,
}

fn take<T>(m: Mutex<Option<T>>) -> Option<T> {
    m.into_inner().unwrap_or_else(|p| p.into_inner())
}

fn guess_event(ticker: &str) -> Option<String> {
    ticker
        .rsplit_once('-')
        .map(|(e, _)| e.to_string())
        .filter(|e| ticker_ok(e))
}

/// The market, its event's title, a day of one-minute history and the book,
/// read side by side, each in the pace like any read; the cash beside them
/// is read as the page reads it.
pub fn pick(root: &Path, site: Site, ticker: &str) -> Pick {
    let paced = pace::current();
    let until = UNTIL.with(|u| u.get());
    let took = Mutex::new(vec![]);
    let carried = |what: &'static str, f: &dyn Fn()| {
        pace::paced_as(paced.clone(), || {
            let t0 = Instant::now();
            match until {
                Some(u) => super::until(u, f),
                None => f(),
            }
            took.lock()
                .unwrap_or_else(|p| p.into_inner())
                .push((what, t0.elapsed()));
        })
    };
    let guess = guess_event(ticker);
    let market = Mutex::new(None);
    let event = Mutex::new(None);
    let history = Mutex::new(None);
    let book = Mutex::new(None);
    let cash = Mutex::new(None);
    std::thread::scope(|s| {
        s.spawn(|| {
            carried("market", &|| {
                *market.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(open(root, site).and_then(|c| c.instrument(ticker)))
            })
        });
        if let Some(e) = &guess {
            s.spawn(|| {
                carried("event", &|| {
                    *event.lock().unwrap_or_else(|p| p.into_inner()) =
                        Some(open(root, site).and_then(|c| c.event_title(e)))
                })
            });
        }
        s.spawn(|| {
            carried("history", &|| {
                *history.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(open(root, site).and_then(|c| c.market_history(ticker, Range::D1, None)))
            })
        });
        s.spawn(|| {
            carried("book", &|| {
                *book.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(open(root, site).and_then(|c| c.book(ticker)))
            })
        });
        s.spawn(|| {
            carried("cash", &|| {
                *cash.lock().unwrap_or_else(|p| p.into_inner()) = Client::open(root, site)
                    .and_then(|c| c.balance_recent())
                    .ok()
            })
        });
    });
    let stopped = || Err::<Value, String>("the read stopped".into());
    let market = take(market).unwrap_or_else(|| Err("the market read stopped".into()));
    let mut event = take(event).and_then(|r| guess.clone().map(|e| (e, r)));
    let mut history = take(history).unwrap_or_else(stopped);
    let book = take(book).unwrap_or_else(stopped);
    let cash = take(cash);
    if let Ok((m, more)) = &market {
        let own = m.event_ticker.as_str();
        if own.is_empty() {
            event = None;
        } else if event.as_ref().is_none_or(|(e, _)| e != own) {
            event = Some((
                own.to_string(),
                open(root, site).and_then(|c| c.event_title(own)),
            ));
        }
        if history.is_err()
            && let Some(opened) = more["open_ts"].as_i64()
        {
            history =
                open(root, site).and_then(|c| c.market_history(&m.ticker, Range::D1, Some(opened)));
        }
    }
    Pick {
        market,
        event,
        history,
        book,
        cash,
        took: took.into_inner().unwrap_or_else(|p| p.into_inner()),
    }
}

/// What one pick of a perp read, all started together.
pub struct PerpPick {
    pub market: Result<Value>,
    pub book: Result<Value>,
    pub trades: Result<Vec<Value>>,
    pub funding: Result<Vec<Value>>,
    pub day: Result<Value>,
}

/// A perp's market, book, trades, funding of the last week and a day of
/// one-minute candles, side by side, each in the pace like any read.
pub fn perp_pick(root: &Path, site: Site, ticker: &str) -> PerpPick {
    let paced = pace::current();
    let until = UNTIL.with(|u| u.get());
    let carried = |f: &dyn Fn()| {
        pace::paced_as(paced.clone(), || match until {
            Some(u) => super::until(u, f),
            None => f(),
        })
    };
    let market = Mutex::new(None);
    let book = Mutex::new(None);
    let trades = Mutex::new(None);
    let funding = Mutex::new(None);
    let day = Mutex::new(None);
    let put = |m: &Mutex<Option<_>>, v| *m.lock().unwrap_or_else(|p| p.into_inner()) = Some(v);
    std::thread::scope(|s| {
        s.spawn(|| {
            carried(&|| {
                put(
                    &market,
                    open(root, site).and_then(|c| c.perp_market(ticker)),
                )
            })
        });
        s.spawn(|| carried(&|| put(&book, open(root, site).and_then(|c| c.perp_book(ticker)))));
        s.spawn(|| {
            carried(&|| {
                *trades.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(open(root, site).and_then(|c| c.perp_trades(ticker)))
            })
        });
        s.spawn(|| {
            carried(&|| {
                *funding.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(open(root, site).and_then(|c| c.perp_funding_history(ticker)))
            })
        });
        s.spawn(|| {
            carried(&|| {
                put(
                    &day,
                    open(root, site).and_then(|c| c.perp_history(ticker, Range::D1)),
                )
            })
        });
    });
    let stopped = || Err::<Value, String>("the read stopped".into());
    PerpPick {
        market: take(market).unwrap_or_else(stopped),
        book: take(book).unwrap_or_else(stopped),
        trades: take(trades).unwrap_or_else(|| Err("the read stopped".into())),
        funding: take(funding).unwrap_or_else(|| Err("the read stopped".into())),
        day: take(day).unwrap_or_else(stopped),
    }
}

/// Strictly read-only Kalshi market list summary for AskJ & MCP (never orders or balances).
pub fn askj_markets_summary(
    root: &Path,
    site: Site,
    kind: &str,
    query: &str,
    open_only: bool,
    limit: usize,
) -> std::result::Result<Value, String> {
    let c = open(root, site)?;
    let ql = query.trim().to_ascii_lowercase();
    let mut out = json!({
        "site": site.dir(),
        "read_only": true,
        "src": format!("Kalshi {} read-only market data", site.word()),
    });
    if kind == "perps" || kind == "both" {
        match c.perp_markets() {
            Ok(rows) => {
                let filtered: Vec<Value> = rows
                    .into_iter()
                    .filter(|m| m["mock"].as_bool() != Some(true))
                    .filter(|m| !open_only || m["open"].as_bool() == Some(true))
                    .filter(|m| {
                        if ql.is_empty() {
                            return true;
                        }
                        ["ticker", "name", "title", "underlying"].iter().any(|k| {
                            m[k].as_str()
                                .is_some_and(|s| s.to_ascii_lowercase().contains(&ql))
                        })
                    })
                    .take(limit)
                    .collect();
                out["perps"] = json!(filtered);
            }
            Err(e) => {
                out["perps_error"] = json!(e);
            }
        }
    }
    if kind == "predictions" || kind == "both" {
        let res = if query.trim().is_empty() {
            super::market::open_markets_all(&c)
        } else {
            super::market::search_markets(&c, query.trim()).map(|(m, _)| m)
        };
        match res {
            Ok(rows) => {
                let filtered: Vec<Value> = rows
                    .into_iter()
                    .filter(|m| !open_only || m.open())
                    .take(limit)
                    .map(|m| m.to_json())
                    .collect();
                out["predictions"] = json!(filtered);
            }
            Err(e) => {
                out["predictions_error"] = json!(e);
            }
        }
    }
    Ok(out)
}

/// Strictly read-only Kalshi L2 orderbook summary for AskJ & MCP (never orders or balances).
pub fn askj_orderbook_summary(
    root: &Path,
    site: Site,
    ticker: &str,
    kind: &str,
) -> std::result::Result<Value, String> {
    let try_perp = |t: &str| -> std::result::Result<Value, String> {
        let p = perp_pick(root, site, t);
        let market = p.market?;
        let book = p.book.unwrap_or_else(|e| json!({"error": e}));
        let best_bid = book["bids"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|l| l["price"].as_f64());
        let best_ask = book["asks"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|l| l["price"].as_f64());
        let (spread, mid) = match (best_bid, best_ask) {
            (Some(b), Some(a)) if a >= b => (Some(a - b), Some((a + b) / 2.0)),
            _ => (None, None),
        };
        let trades: Vec<Value> = p.trades.unwrap_or_default().into_iter().take(15).collect();
        let day_high = p.day.as_ref().ok().and_then(|d| {
            d["candles"]
                .as_array()
                .and_then(|a| a.iter().filter_map(|c| c["high"].as_f64()).reduce(f64::max))
        });
        let day_low = p.day.as_ref().ok().and_then(|d| {
            d["candles"]
                .as_array()
                .and_then(|a| a.iter().filter_map(|c| c["low"].as_f64()).reduce(f64::min))
        });
        Ok(json!({
            "kind": "perp",
            "site": site.dir(),
            "ticker": t,
            "market": market,
            "book": book,
            "best_bid": best_bid,
            "best_ask": best_ask,
            "spread": spread,
            "mid": mid,
            "day_high": day_high,
            "day_low": day_low,
            "trades": trades,
            "funding_history": p.funding.unwrap_or_default().into_iter().take(8).collect::<Vec<_>>(),
            "src": format!("Kalshi {} read-only GET /margin/markets/{t}", site.word()),
        }))
    };
    let try_pred = |t: &str| -> std::result::Result<Value, String> {
        let p = pick(root, site, t);
        let (m, _) = p.market?;
        let book = p.book.unwrap_or_else(|e| json!({"error": e}));
        let yes_bid = m.bid(true);
        let yes_ask = m.ask(true);
        let spread = match (yes_bid, yes_ask) {
            (Some(b), Some(a)) if a >= b => Some(a - b),
            _ => None,
        };
        let mid = match (yes_bid, yes_ask) {
            (Some(b), Some(a)) if a >= b => Some((a + b) / 2.0),
            _ => None,
        };
        let event_title = p.event.and_then(|(_, r)| r.ok());
        Ok(json!({
            "kind": "prediction",
            "site": site.dir(),
            "ticker": t,
            "event_title": event_title,
            "market": m.to_json(),
            "book": book,
            "yes_bid": yes_bid,
            "yes_ask": yes_ask,
            "spread": spread,
            "mid": mid,
            "src": format!("Kalshi {} read-only GET /markets/{t}/orderbook", site.word()),
        }))
    };
    match kind {
        "perp" => try_perp(ticker),
        "prediction" => try_pred(ticker),
        _ => {
            if ticker.contains("PERP") {
                try_perp(ticker).or_else(|_| try_pred(ticker))
            } else {
                try_pred(ticker).or_else(|_| try_perp(ticker))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;

    fn world() -> (tempfile::TempDir, Fake) {
        use ed25519_dalek::pkcs8::EncodePrivateKey as _;
        let d = tempfile::tempdir().unwrap();
        let pem = ed25519_dalek::SigningKey::from_bytes(&[9; 32])
            .to_pkcs8_pem(Default::default())
            .unwrap()
            .to_string();
        crate::save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &pem,
        )
        .unwrap();
        let fake = Fake::start();
        crate::fake::point(d.path(), &fake.base);
        fake.instrument();
        (d, fake)
    }

    const T: &str = "KXNBAGAME-26NOV29MIACLE-MIA";

    fn arrived(fake: &Fake) -> Vec<String> {
        let s = fake.state.lock().unwrap();
        s.arrived
            .iter()
            .map(|(m, p, _)| format!("{m} {p}"))
            .collect()
    }

    #[test]
    fn the_list_holds_market_data_paths_only() {
        for p in [
            "/markets",
            "/markets/candlesticks",
            "/markets/KXA-1",
            "/markets/KXA-1/orderbook",
            "/events",
            "/events/KXA",
            "/series",
            "/series/KXA",
            "/search/tags_by_categories",
            "/margin/markets",
            "/margin/markets/KXBTCPERP",
            "/margin/markets/KXBTCPERP/candlesticks",
            "/margin/funding_rates/estimate",
        ] {
            assert!(allowed(&format!("/trade-api/v2{p}")), "{p}");
        }
        for p in [
            "/portfolio/balance",
            "/portfolio/orders",
            "/portfolio/orders/x",
            "/portfolio/positions",
            "/portfolio/transfers",
            "/margin/balance",
            "/margin/positions",
            "/margin/orders",
            "/markets/KXA-1/orders",
            "/markets/../portfolio",
            "/markets/",
            "",
        ] {
            assert!(!allowed(&format!("/trade-api/v2{p}")), "{p}");
        }
        assert!(!allowed("/markets/KXA-1"));
    }

    #[test]
    fn the_reader_sends_a_get_to_a_listed_path_and_nothing_else() {
        let (d, fake) = world();
        let base = Site::Demo.base_at(d.path());
        let a = agent(Site::Demo, &base);
        for (m, p) in [
            ("POST", "/portfolio/orders"),
            ("DELETE", "/portfolio/orders/x"),
            ("PUT", "/portfolio/orders/x/amend"),
            ("POST", &format!("/markets/{T}") as &str),
            ("GET", "/portfolio/balance"),
            ("GET", "/portfolio/positions"),
            (
                "GET",
                &format!("/markets/{T}/../../portfolio/balance") as &str,
            ),
        ] {
            let r = a.request(m, &format!("{base}{p}")).call();
            assert!(matches!(r, Err(ureq::Error::Status(405, _))), "{m} {p}");
        }
        let c = open(d.path(), Site::Demo).unwrap();
        assert!(c.balance().unwrap_err().contains("405"));
        assert!(c.positions().is_err());
        assert!(arrived(&fake).is_empty(), "{:?}", arrived(&fake));
        assert_eq!(c.market(T).unwrap().yes_bid, Some(41.0));
        assert_eq!(arrived(&fake), vec![format!("GET /markets/{T}")]);
    }

    #[test]
    fn a_reader_read_waits_its_turn_behind_a_stop_look() {
        let (d, fake) = world();
        let p = Arc::new(pace::Pace::default());
        let look = p.first();
        let soon = || Instant::now() + Duration::from_millis(150);
        let one = pace::paced(&p, || {
            crate::until(soon(), || open(d.path(), Site::Demo).unwrap().market(T))
        });
        assert!(one.unwrap_err().contains("held back"));
        let all = pace::paced(&p, || {
            crate::until(soon(), || pick(d.path(), Site::Demo, T))
        });
        assert!(all.market.is_err() && all.history.is_err() && all.book.is_err());
        assert!(all.cash.is_none());
        assert!(arrived(&fake).is_empty(), "{:?}", arrived(&fake));
        drop(look);
        let all = pace::paced(&p, || {
            crate::until(soon(), || pick(d.path(), Site::Demo, T))
        });
        assert!(all.market.is_ok() && all.history.is_ok() && all.book.is_ok());
    }

    #[test]
    fn the_reader_keeps_its_connection_from_one_read_to_the_next() {
        let (d, fake) = world();
        fake.state.lock().unwrap().keep_alive = true;
        for _ in 0..3 {
            open(d.path(), Site::Demo).unwrap().market(T).unwrap();
        }
        assert_eq!(fake.state.lock().unwrap().accepted, 1);
        for _ in 0..2 {
            Client::open(d.path(), Site::Demo)
                .unwrap()
                .market(T)
                .unwrap();
        }
        assert_eq!(fake.state.lock().unwrap().accepted, 3);
    }

    #[test]
    fn a_pick_reads_the_market_its_event_history_and_book_side_by_side() {
        let (d, fake) = world();
        fake.state.lock().unwrap().delay_ms = 150;
        let t0 = Instant::now();
        let p = pick(d.path(), Site::Demo, T);
        let took = t0.elapsed();
        let (m, more) = p.market.unwrap();
        assert_eq!(m.event_ticker, "KXNBAGAME-26NOV29MIACLE");
        assert!(more["open_ts"].is_i64());
        assert!(more["result"].is_null());
        let (e, title) = p.event.unwrap();
        assert_eq!(
            (e.as_str(), title.unwrap().as_str()),
            ("KXNBAGAME-26NOV29MIACLE", "Miami at Cleveland")
        );
        assert!(!p.history.unwrap()["candles"].as_array().unwrap().is_empty());
        assert_eq!(p.book.unwrap()["book"]["yes"][0]["price"], 41.0);
        assert!(p.cash.is_some());
        assert!(took < Duration::from_millis(500), "{took:?}");
        let mut steps: Vec<&str> = p.took.iter().map(|(w, _)| *w).collect();
        steps.sort();
        assert_eq!(steps, ["book", "cash", "event", "history", "market"]);
    }

    #[test]
    fn the_list_holds_trades_and_the_perps_book_trades_and_funding_and_a_perp_pick_reads_them() {
        for p in [
            "/markets/trades",
            "/margin/markets/KXETHPERP/orderbook",
            "/margin/trades",
            "/margin/funding_rates/historical",
        ] {
            assert!(allowed(&format!("/trade-api/v2{p}")), "{p}");
        }
        for p in [
            "/margin/markets/KXETHPERP/orderbook/x",
            "/margin/trades/x",
            "/margin/funding_rates",
            "/margin/fills",
        ] {
            assert!(!allowed(&format!("/trade-api/v2{p}")), "{p}");
        }
        let (d, fake) = world();
        let rows = open(d.path(), Site::Demo).unwrap().trades(T).unwrap();
        assert_eq!(rows.len(), 3);
        let p = perp_pick(d.path(), Site::Demo, "KXETHPERP");
        assert_eq!(p.market.unwrap()["underlying"], "ETH");
        let b = p.book.unwrap();
        assert_eq!(b["bids"][0]["price"], 1655.2);
        assert_eq!(b["asks"][0]["price"], 1656.1);
        let t = p.trades.unwrap();
        assert_eq!(
            (t[0]["id"].as_str(), t[0]["size"].as_f64()),
            (Some("perp-1"), Some(0.5))
        );
        assert_eq!(p.funding.unwrap()[0]["rate"], 0.00012);
        assert!(!p.day.unwrap()["candles"].as_array().unwrap().is_empty());
        let a = arrived(&fake);
        assert!(a.iter().all(|x| x.starts_with("GET ")), "{a:?}");
        assert!(
            a.contains(&"GET /margin/markets/KXETHPERP/orderbook".to_string()),
            "{a:?}"
        );
    }

    #[test]
    fn a_pick_whose_event_is_not_its_tickers_reads_the_markets_own() {
        let (d, fake) = world();
        {
            let mut s = fake.state.lock().unwrap();
            let mut m = s.markets[T].clone();
            m["ticker"] = json!("ODD");
            s.markets.insert("ODD".into(), m);
        }
        let p = pick(d.path(), Site::Demo, "ODD");
        let (e, title) = p.event.unwrap();
        assert_eq!(e, "KXNBAGAME-26NOV29MIACLE");
        assert_eq!(title.unwrap(), "Miami at Cleveland");
        assert_eq!(
            arrived(&fake)
                .iter()
                .filter(|a| a.starts_with("GET /events/"))
                .count(),
            1
        );
    }
}
