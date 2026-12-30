use std::net::SocketAddr;

use alerts::Messenger;
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use engine::OrderPort;
use serde::Deserialize;
use serde_json::{Value, json};
use station_core::Mode;
use store::OptionSettings;

use crate::optionticket::dollars;
use crate::proof::{Proof, action, prove};
use crate::{Answer, ApiError, App, BY};

pub const PATH: &str = "/api/limits/options";

pub fn proof_action() -> String {
    action::limits_live_money("me_options")
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct LinesBody {
    order_pct: f64,
    day_pct: f64,
    order_second_pct: f64,
    day_second_pct: f64,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    key: Option<crate::keys::Tap>,
}

fn bp(name: &str, pct: f64) -> Result<i64, ApiError> {
    let b = (pct * 100.0).round();
    if !(pct.is_finite() && (pct * 100.0 - b).abs() < 1e-6 && (1.0..=10000.0).contains(&b)) {
        return Err(ApiError::bad(format!(
            "{name}: a percent from 0.01 to 100, at most two decimals; nothing changed"
        )));
    }
    Ok(b as i64)
}

fn ny_clock(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| {
            let (d, tm) = engine::calendar::ny(t.with_timezone(&chrono::Utc));
            format!("{} on {d}", tm.format("%-I:%M %P"))
        })
        .unwrap_or_else(|_| at.to_string())
}

pub(crate) fn lines_json<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> anyhow::Result<Value> {
    let e = &app.host.engine;
    let mode = e.strategy_mode("me")?;
    let kept = e.store.option_settings()?;
    let live_down = mode == Mode::Live && app.live.host().is_none();
    let value = match (mode, app.live.host()) {
        (Mode::Live, Some((h, _))) => h.engine.option_day_value_kept(e.now()),
        (Mode::Live, None) => None,
        _ => e.option_day_value_kept(e.now()),
    };
    let set = value.and_then(|_| {
        e.store
            .host_state("me", mode, "option_day_value")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|v| v["set_at"].as_str().map(str::to_string))
    });
    let set_words = match &set {
        Some(at) => format!(
            "set at {} from the book's cash and yesterday's closes",
            ny_clock(at)
        ),
        None if live_down => {
            "not read: the live Gateway is not logged in (LOG IN LIVE or open the option ticket)"
                .into()
        }
        None => {
            "not set yet today (set at the 8:35 run, or at the first option Preview from 8:00 am)"
                .into()
        }
    };
    let row = |name: &str, what: &str, b: i64| {
        let pct = b as f64 / 100.0;
        let today = value.map(|v| v * b as f64 / 10000.0);
        json!({
            "name": name, "pct": pct, "bp": b,
            "dollars": today,
            "words": match today {
                Some(d) => format!("{pct}% {what} = {} today", dollars(d)),
                None => format!("{pct}% {what} (no value for today yet)"),
            },
        })
    };
    let Some((lines, by, at)) = kept else {
        return Ok(json!({
            "mode": mode.as_str(),
            "lines": [],
            "lines_words": "The lines are not in the store now: the next option Preview writes again the last numbers set, and says so.",
            "value": value,
            "proof_action": proof_action(),
            "live": mode == Mode::Live,
            "src": "table option_settings: no row",
        }));
    };
    Ok(json!({
        "mode": mode.as_str(),
        "lines": [
            row("order_pct", "an order", lines.order_pct_bp),
            row("day_pct", "a day", lines.day_pct_bp),
            row("order_second_pct", "an order, with a proof above it", lines.order_second_bp),
            row("day_second_pct", "a day, with a proof above it", lines.day_second_bp),
        ],
        "value": value,
        "value_words": match value {
            Some(v) => format!("Your book's value for today: {} ({set_words})", dollars(v)),
            None => format!("Your book's value for today: {set_words}"),
        },
        "set_by": by,
        "set_at": at,
        "removed_words": "If the lines are removed around the program, it writes again the last numbers set here and says so.",
        "proof_action": proof_action(),
        "live": mode == Mode::Live,
        "src": format!("table option_settings, row id=1 (set by {by} at {at}); the day's value: table host_state, row strategy=me mode={mode} key=option_day_value"),
    }))
}

pub(crate) async fn get<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    Ok(Json(lines_json(&app)?))
}

pub(crate) async fn set<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<LinesBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| {
        ApiError::bad(format!(
            "not the four option lines: {}; nothing changed",
            e.body_text()
        ))
    })?;
    let s = OptionSettings {
        order_pct_bp: bp("an order", b.order_pct)?,
        day_pct_bp: bp("a day", b.day_pct)?,
        order_second_bp: bp("an order's second line", b.order_second_pct)?,
        day_second_bp: bp("a day's second line", b.day_second_pct)?,
    };
    if s.order_pct_bp > s.order_second_bp || s.day_pct_bp > s.day_second_bp {
        return Err(ApiError::bad(
            "a first line is above its second line; nothing changed",
        ));
    }
    let mode = app.host.engine.strategy_mode("me")?;
    if mode == Mode::Live {
        if Proof::none_given(&b.password, &b.key) {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "your book is live: Touch ID, a key or the password to change the option lines; nothing changed",
            ));
        }
        prove(
            &app,
            peer,
            &headers,
            &proof_action(),
            Proof::new(b.password, b.key),
            PATH,
        )
        .await?;
    }
    app.host
        .engine
        .set_option_settings(&s, BY)
        .map_err(|e| ApiError::bad(format!("{e:#}")))?;
    app.log(PATH, peer, "option lines changed");
    Ok(Json(lines_json(&app)?))
}
