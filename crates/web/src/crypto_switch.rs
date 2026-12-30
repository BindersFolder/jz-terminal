//! The four crypto switches: Webull and Alpaca, paper and LIVE. Each is off with no row or a bad
//! signature; on only with the screen password (or a key), off with one tap.

use std::net::SocketAddr;

use alerts::Messenger;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::Utc;
use engine::OrderPort;
use serde::Deserialize;
use serde_json::{Value, json};
use store::crypto::{CryptoTicket, SwitchRow};

use crate::vendors::WEBULL_VENDOR;
use crate::{Answer, ApiError, App, BY, Inner};

pub(crate) const SRC: &str = "table alpaca_webull_crypto, one row per ticket and mode (signed with the seal key; no row or a bad signature is off)";

/// What a crypto switch's signature covers: each ticket and mode its own text, so no row's
/// signature reads as another's, nor as a stock switch's.
pub(crate) fn text(t: CryptoTicket, live: bool, on: bool, by: &str, at: &str) -> String {
    let mode = if live { "live" } else { "paper" };
    format!("crypto_trading|{}|{mode}|{on}|{by}|{at}", t.word())
}

fn action(t: CryptoTicket, live: bool) -> &'static str {
    use crate::proof::action as a;
    match (t, live) {
        (CryptoTicket::Webull, false) => a::WEBULL_CRYPTO_PAPER_ON,
        (CryptoTicket::Webull, true) => a::WEBULL_CRYPTO_LIVE_ON,
        (CryptoTicket::Alpaca, false) => a::ALPACA_CRYPTO_PAPER_ON,
        (CryptoTicket::Alpaca, true) => a::ALPACA_CRYPTO_LIVE_ON,
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn crypto_on_row(&self, t: CryptoTicket, live: bool, r: SwitchRow) -> bool {
        let Some((on, by, at, sig)) = r else {
            return false;
        };
        on && engine::seal::row_signed(&self.root, &text(t, live, on, &by, &at), &sig)
    }

    pub(crate) fn crypto_trading_on(&self, t: CryptoTicket, live: bool) -> bool {
        let Ok(r) = self.store().crypto_trading(t, live) else {
            return false;
        };
        self.crypto_on_row(t, live, r)
    }
}

fn side_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    t: CryptoTicket,
    live: bool,
) -> Value {
    let set_at = app
        .store()
        .crypto_trading(t, live)
        .ok()
        .flatten()
        .map(|r| r.2);
    json!({"on": app.crypto_trading_on(t, live), "set_at": set_at})
}

pub async fn get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let both = |t| json!({"paper": side_json(&app, t, false), "live": side_json(&app, t, true)});
    let mut out = serde_json::Map::new();
    out.insert(WEBULL_VENDOR.into(), both(CryptoTicket::Webull));
    out.insert("alpaca".into(), both(CryptoTicket::Alpaca));
    out.insert("src".into(), SRC.into());
    Ok(Json(Value::Object(out)))
}

/// The mode a ticket's coin picker asks its list for.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoinsQuery {
    #[serde(default)]
    pub live: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwitchBody {
    ticket: String,
    live: bool,
    on: bool,
    #[serde(default)]
    confirm: bool,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

pub async fn set<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<SwitchBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    app.token(&headers)
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "log in first"))?;
    let b = b.map(|Json(x)| x).map_err(|_| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Reload this page: the program was updated",
        )
    })?;
    let t = match b.ticket.as_str() {
        WEBULL_VENDOR => CryptoTicket::Webull,
        "alpaca" => CryptoTicket::Alpaca,
        _ => return Err(ApiError::bad("the ticket is webull or alpaca")),
    };
    let path = "/api/crypto/trading";
    let name = match t {
        CryptoTicket::Webull => "Webull",
        CryptoTicket::Alpaca => "Alpaca",
    };
    let mode = if b.live { "LIVE" } else { "paper" };
    if b.on {
        if !b.confirm {
            return Err(ApiError::bad(format!(
                "Turning {name} crypto {mode} trading on needs its confirm: nothing was changed."
            )));
        }
        crate::proof::prove(
            &app,
            peer,
            &headers,
            action(t, b.live),
            crate::proof::Proof::new(b.password, b.key),
            path,
        )
        .await?;
    }
    let at = store::stamp(Utc::now());
    let words = text(t, b.live, b.on, BY, &at);
    let sig = if b.on {
        let key = engine::seal::key(&app.root)
            .map_err(|e| ApiError::bad(format!("the seal key could not be read: {e:#}")))?
            .0;
        engine::seal::hmac_hex(&key, words.as_bytes())
    } else {
        engine::seal::sign_row(&app.root, &words).unwrap_or_default()
    };
    app.store()
        .set_crypto_trading(t, b.live, b.on, BY, &at, &sig)?;
    let w = if b.on { "on" } else { "off" };
    app.log(path, peer, &format!("{name} crypto {mode} trading {w}"));
    // A coin Send taken while on may still reach the broker after Off: the screen says so.
    let sending = match t {
        CryptoTicket::Webull => app.coin_sends_webull(b.live),
        CryptoTicket::Alpaca => app.coin_sends_alpaca(b.live),
    };
    Ok(Json(
        json!({"saved": true, "on": app.crypto_trading_on(t, b.live), "sending": sending}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_switch_signs_its_own_text_and_asks_its_own_proof() {
        let mut seen = std::collections::HashSet::new();
        for t in [CryptoTicket::Webull, CryptoTicket::Alpaca] {
            for live in [false, true] {
                assert!(seen.insert(text(t, live, true, "screen", "t")));
                assert!(seen.insert(action(t, live).to_string()));
                assert!(crate::proof::action::well_formed(action(t, live)));
            }
        }
    }
}
