use std::time::Duration;

use alerts::Messenger;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use engine::OrderPort;
use serde_json::{Value, json};
use station_core::{Mode, Side};

use crate::optionticket::{contract_words, dollars, where_words};
use crate::{Answer, App};

pub const PATH: &str = "/api/options/book";

pub const WORKING: &[&str] = &["sending", "working", "unknown"];

pub fn occ_symbol(root: &str, expiry: &str, right: &str, strike: f64) -> String {
    let ymd = expiry.replace('-', "");
    let yy = ymd.get(2..).unwrap_or("");
    format!(
        "{:<6}{yy}{right}{:08}",
        root.to_ascii_uppercase(),
        (strike * 1000.0).round() as i64
    )
}

fn ny_clock(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| {
            let (_, tm) = engine::calendar::ny(t.with_timezone(&chrono::Utc));
            tm.format("%-I:%M %P").to_string()
        })
        .unwrap_or_else(|_| at.to_string())
}

pub(crate) async fn read<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &crate::Inner<P, M>,
    mode: Mode,
) -> anyhow::Result<Value> {
    let s = app.store();
    let positions = s.option_positions("me", mode)?;
    let syms: Vec<String> = positions
        .iter()
        .filter(|p| p.contracts > 0.0)
        .map(|p| {
            occ_symbol(
                &p.contract.trading_class,
                &p.contract.expiry,
                &p.contract.right,
                p.contract.strike,
            )
        })
        .collect();
    let marks = if syms.is_empty() {
        Default::default()
    } else {
        app.rest_quotes(&syms, Duration::from_secs(15))
            .await
            .unwrap_or_default()
    };
    let mut total_value = 0.0;
    let mut total_cost = 0.0;
    let rows: Vec<Value> = positions
        .iter()
        .filter(|p| p.contracts > 0.0)
        .map(|p| {
            let k = &p.contract;
            let words = contract_words(&k.underlying, &k.expiry, k.strike, &k.right);
            let cost = p.contracts * p.avg_premium * k.multiplier;
            let sym = occ_symbol(&k.trading_class, &k.expiry, &k.right, k.strike);
            let mark = marks.get(&sym).and_then(|q| {
                q["mark"]
                    .as_f64()
                    .map(|m| (m, q["read_at"].as_str().unwrap_or("").to_string()))
            });
            let (value, how) = match &mark {
                Some((m, at)) => (
                    p.contracts * m * k.multiplier,
                    format!("mark {m:.2}, Schwab chain, read {}", ny_clock(at)),
                ),
                None => (cost, "at cost: no price read".to_string()),
            };
            total_value += value;
            total_cost += cost;
            json!({
                "con_id": k.con_id, "underlying": k.underlying, "words": words,
                "contracts": p.contracts, "avg_premium": p.avg_premium,
                "cost": cost, "value": value, "value_words": how,
                "line": format!(
                    "{words}: {} held, cost {} ({:.2} x 100 x {}), value {} ({how})",
                    p.contracts, dollars(cost), p.avg_premium, p.contracts, dollars(value)
                ),
                "src": format!("table option_positions, row strategy=me mode={mode} con_id={}", k.con_id),
            })
        })
        .collect();
    let orders: Vec<Value> = s
        .option_orders_with_status(mode, WORKING)?
        .into_iter()
        .filter(|o| o.strategy == "me")
        .map(|o| {
            let k = &o.contract;
            let side = match o.side {
                Side::Buy => "BUY TO OPEN",
                Side::Sell => "SELL TO CLOSE",
            };
            let words = format!(
                "{side} {} {} · LIMIT {:.2} · day · {} · {}",
                o.contracts,
                contract_words(&k.underlying, &k.expiry, k.strike, &k.right),
                o.limit_price,
                where_words(mode),
                o.status
            );
            json!({
                "order_ref": o.order_ref, "underlying": k.underlying, "con_id": k.con_id,
                "side": o.side.as_str(), "contracts": o.contracts, "limit": o.limit_price,
                "status": o.status, "working": true, "words": words,
                "premium_words": crate::optionticket::premium_words(o.limit_price, o.contracts as u32),
                "src": format!("table option_orders, row order_ref={} mode={mode}", o.order_ref),
            })
        })
        .collect();
    let halts: Vec<Value> = s
        .option_halts(Some("me"), mode)?
        .into_iter()
        .map(|x| {
            let what = x
                .con_id
                .and_then(|c| positions.iter().find(|p| p.contract.con_id == c))
                .map(|p| {
                    let k = &p.contract;
                    contract_words(&k.underlying, &k.expiry, k.strike, &k.right)
                })
                .or_else(|| x.con_id.map(|c| format!("contract {c}")))
                .unwrap_or_else(|| "the option book".into());
            json!({
                "id": x.id, "con_id": x.con_id, "reason": x.reason,
                "words": format!("Options halted: {what}: {}", x.detail),
                "since": x.since,
                "src": format!("table option_halts, row id={}", x.id),
            })
        })
        .collect();
    Ok(json!({
        "mode": mode.as_str(),
        "where": where_words(mode),
        "positions": rows,
        "orders": orders,
        "halts": halts,
        "value": total_value,
        "cost": total_cost,
        "src": format!("tables option_positions, option_orders and option_halts, rows strategy=me mode={mode}; marks from Schwab's quotes"),
    }))
}

pub(crate) async fn book<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let mode = app.host.engine.strategy_mode("me")?;
    Ok(Json(read(&app, mode).await?))
}
