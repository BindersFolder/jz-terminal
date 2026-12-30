//! Level 2 from Moomoo's gateway program (OpenD), pushed to the screen: read only, never an order.

use std::sync::Arc;
use std::time::Duration;

use alerts::Messenger;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse as _, Response};
use engine::OrderPort;
use moomoo::gateway::{Book, Level, Look};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::moomoo_market::tickers;
use crate::{ApiError, App};

/// The screen gets a changed book at most this often (a builder default).
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// Price levels sent for each side; Moomoo gave NVDA about 110 overnight (a builder default).
const LEVELS_MOST: usize = 250;
const SRC: &str = "Moomoo's gateway (OpenD) on the Mac, pushed as it changes; each price level is Moomoo's total, with no venue named";

#[derive(Deserialize)]
pub struct One {
    symbol: String,
}

fn side(l: &[Level]) -> Vec<Value> {
    l.iter()
        .take(LEVELS_MOST)
        .map(|x| json!({"price": x.price, "size": x.size}))
        .collect()
}

fn look_json(sym: &str, l: &Look) -> Value {
    let b: Option<&Arc<Book>> = l.book.as_ref();
    json!({
        "symbol": sym,
        "connected": l.connected,
        "said": l.said,
        "venues": b.map(|b| json!([{"exchange": "MOOMOO", "bids": side(&b.bids), "asks": side(&b.asks)}])).unwrap_or(json!([])),
        "time_ms": b.and_then(|b| b.time_ms),
        "src": SRC,
    })
}

pub async fn stream<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<One>,
) -> Result<Response, ApiError> {
    app.require(&headers)?;
    let sym = tickers(&q.symbol, 1)?.remove(0);
    let (tx, out_rx) = tokio::sync::mpsc::channel(4);
    tokio::spawn(async move {
        let mut look_tick = tokio::time::interval(LOOK_EVERY);
        look_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut session_tick = tokio::time::interval(Duration::from_secs(15));
        let mut sent: Option<(bool, Option<String>, u64)> = None;
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = session_tick.tick() => {
                    if !app.logged_in(&headers) {
                        break;
                    }
                }
                _ = look_tick.tick() => {
                    app.moomoo.gateway.want(&sym);
                    let l = app.moomoo.gateway.look(&sym);
                    let now = (l.connected, l.said.clone(), l.turn);
                    if sent.as_ref() == Some(&now) {
                        continue;
                    }
                    let ev = Event::default().event("book").data(look_json(&sym, &l).to_string());
                    if tx.send(Ok(ev)).await.is_err() {
                        break;
                    }
                    sent = Some(now);
                }
            }
        }
    });
    let mut res = Sse::new(crate::newsfeed::SseRx(out_rx))
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(20))
                .text("keepalive"),
        )
        .into_response();
    res.headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    res.headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-cache"));
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_without_a_book_has_no_price_to_click() {
        let v = look_json(
            "ABCD",
            &Look {
                said: Some("away".into()),
                ..Look::default()
            },
        );
        assert_eq!(v["connected"], false);
        assert_eq!(v["venues"], json!([]));
        assert_eq!(v["said"], "away");
    }

    #[test]
    fn a_book_goes_out_as_one_venue_named_moomoo() {
        let l = |price, size| Level { price, size };
        let v = look_json(
            "ABCD",
            &Look {
                connected: true,
                turn: 3,
                book: Some(Arc::new(Book {
                    bids: vec![l(10.0, 300.0); LEVELS_MOST + 9],
                    asks: vec![l(10.01, 200.0)],
                    time_ms: Some(5),
                })),
                ..Look::default()
            },
        );
        assert_eq!(v["venues"][0]["exchange"], "MOOMOO");
        assert_eq!(
            v["venues"][0]["bids"].as_array().unwrap().len(),
            LEVELS_MOST
        );
        assert_eq!(
            v["venues"][0]["asks"][0],
            json!({"price": 10.01, "size": 200.0})
        );
        assert_eq!(v["time_ms"], 5);
    }
}
