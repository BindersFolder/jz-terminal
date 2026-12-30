use alerts::Messenger;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use engine::OrderPort;
use qtmath::{Candle, Maths, series};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Answer, ApiError, App};

const MAX_BARS: usize = 50_000;

const OVERLAY_IDS: &[&str] = &[
    "sma",
    "ema",
    "wma",
    "vwma",
    "hma",
    "dema",
    "tema",
    "smma",
    "alma",
    "lsma",
    "mcginley",
    "macross",
    "ribbon",
    "guppy",
    "vwap",
    "avwap",
    "twap",
    "bb",
    "kc",
    "donchian",
    "envelope",
    "psar",
    "supertrend",
    "vstop",
    "cks",
    "ichimoku",
    "alligator",
    "pivots",
    "pdhl",
    "pivotshl",
    "zigzag",
    "vpvr",
    "svp",
    "frvp",
    "patterns",
    "fractals",
    "rsibars",
];

fn is_overlay(id: &str) -> bool {
    OVERLAY_IDS.contains(&id)
}

fn parse_bar_time(v: &Value) -> Option<f64> {
    if let Some(n) = v.as_f64().filter(|x| x.is_finite()) {
        return Some(n);
    }
    let s = v.as_str()?.trim();
    let mut parts = s.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((series::days_from_civil(y, m, d) * 86_400) as f64)
}

fn parse_qt_bars(bars: &[Value]) -> Result<Vec<Candle>, ApiError> {
    if bars.is_empty() {
        return Err(ApiError::bad("bars cannot be empty"));
    }
    if bars.len() > MAX_BARS {
        return Err(ApiError::bad(format!(
            "at most {MAX_BARS} bars per request"
        )));
    }
    let mut out = Vec::with_capacity(bars.len());
    for (idx, b) in bars.iter().enumerate() {
        let Some(obj) = b.as_object() else {
            return Err(ApiError::bad(format!("bar {idx} is not an object")));
        };
        let Some(time) = obj.get("time").and_then(parse_bar_time) else {
            return Err(ApiError::bad(format!("bar {idx} has an invalid time")));
        };
        let num = |k: &str| obj.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
        let (Some(open), Some(high), Some(low), Some(close)) =
            (num("open"), num("high"), num("low"), num("close"))
        else {
            return Err(ApiError::bad(format!(
                "bar {idx} is missing finite open/high/low/close"
            )));
        };
        let volume = obj
            .get("volume")
            .and_then(Value::as_f64)
            .filter(|x| x.is_finite() && *x >= 0.0)
            .unwrap_or(0.0);
        out.push(Candle {
            time,
            open,
            high,
            low,
            close,
            volume,
        });
    }
    Ok(out)
}

#[derive(Deserialize)]
pub struct ComputeReq {
    pub id: String,
    pub bars: Vec<Value>,
    #[serde(default)]
    pub params: Option<Value>,
}

pub async fn compute<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(req): Json<ComputeReq>,
) -> Answer {
    app.require(&headers)?;
    let id = req.id.trim().to_string();
    if id.is_empty() {
        return Err(ApiError::bad("indicator id is required"));
    }
    let candles = parse_qt_bars(&req.bars)?;
    let params_str = req
        .params
        .as_ref()
        .filter(|v| !v.is_null())
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| ApiError::bad(format!("bad indicator params: {e}")))?;
    let overlay = is_overlay(&id);
    let id_run = id.clone();
    let json_text = tokio::task::spawn_blocking(move || {
        Maths::new()
            .compute(&id_run, &candles, params_str.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| ApiError::bad("indicator computation cancelled"))?
    .map_err(ApiError::bad)?;
    let result: Value = serde_json::from_str(&json_text)
        .map_err(|e| ApiError::bad(format!("invalid indicator output JSON: {e}")))?;
    Ok(Json(json!({
        "id": id,
        "overlay": overlay,
        "result": result,
    })))
}

#[derive(Deserialize)]
pub struct BacktestReq {
    pub bars: Vec<Value>,
    pub strategy: Value,
    #[serde(default)]
    pub sub_bars: Option<Vec<Value>>,
    #[serde(default)]
    pub head: Option<Value>,
    #[serde(default = "default_true")]
    pub with_equity: bool,
    #[serde(default = "default_true")]
    pub with_quant: bool,
}

fn default_true() -> bool {
    true
}

pub async fn backtest<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(req): Json<BacktestReq>,
) -> Answer {
    app.require(&headers)?;
    let candles = parse_qt_bars(&req.bars)?;
    let sub_candles = req.sub_bars.as_deref().map(parse_qt_bars).transpose()?;
    let strat_text = serde_json::to_string(&req.strategy)
        .map_err(|e| ApiError::bad(format!("bad strategy JSON: {e}")))?;
    let head_text = serde_json::to_string(&req.head.unwrap_or_else(|| json!({})))
        .map_err(|e| ApiError::bad(format!("bad head JSON: {e}")))?;
    let with_equity = req.with_equity;
    let with_quant = req.with_quant;
    let json_text = tokio::task::spawn_blocking(move || {
        let strategy = qtmath::json::parse(&strat_text)
            .map_err(|e| format!("strategy could not parse: {e}"))?;
        let head =
            qtmath::json::parse(&head_text).map_err(|e| format!("head could not parse: {e}"))?;
        Maths::new()
            .backtest_reply(
                &head,
                &candles,
                &strategy,
                sub_candles.as_deref(),
                with_equity,
                with_quant,
            )
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| ApiError::bad("backtest task cancelled"))?
    .map_err(ApiError::bad)?;
    let parsed: Value = serde_json::from_str(&json_text)
        .map_err(|e| ApiError::bad(format!("invalid backtest output JSON: {e}")))?;
    Ok(Json(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_daily_bars(n: usize) -> Vec<Value> {
        (0..n)
            .map(|i| {
                let day = i + 1;
                let base = 100.0 + (i as f64) * 0.4 + if i % 5 == 0 { -1.2 } else { 0.8 };
                json!({
                    "time": format!("2026-01-{:02}", (day % 28) + 1),
                    "open": base,
                    "high": base + 1.5,
                    "low": base - 1.0,
                    "close": base + 0.5,
                    "volume": 10_000.0 + (i as f64) * 100.0,
                })
            })
            .collect()
    }

    fn sample_intraday_bars(n: usize) -> Vec<Value> {
        let t0 = 1_765_000_000.0;
        (0..n)
            .map(|i| {
                let base = 50.0 + ((i as f64) * 0.35).sin() * 2.5 + (i as f64) * 0.05;
                json!({
                    "time": t0 + (i as f64) * 60.0,
                    "open": base,
                    "high": base + 0.6,
                    "low": base - 0.5,
                    "close": base + 0.15,
                    "volume": 5000.0,
                })
            })
            .collect()
    }

    #[test]
    fn compute_runs_rsi_supertrend_and_daily_dates() {
        let raw_daily = sample_daily_bars(40);
        let daily_candles = parse_qt_bars(&raw_daily).unwrap();
        assert_eq!(daily_candles.len(), 40);
        assert!(daily_candles[0].time > 1_700_000_000.0);

        let rsi_out = Maths::new()
            .compute("rsi", &daily_candles, Some(r#"{"length":14}"#))
            .unwrap();
        let rsi_json: Value = serde_json::from_str(&rsi_out).unwrap();
        assert_eq!(rsi_json["value"].as_array().unwrap().len(), 40);

        let intra = parse_qt_bars(&sample_intraday_bars(60)).unwrap();
        let st_out = Maths::new().compute("supertrend", &intra, None).unwrap();
        let st_json: Value = serde_json::from_str(&st_out).unwrap();
        assert_eq!(st_json["up"].as_array().unwrap().len(), 60);
    }

    #[test]
    fn backtest_runs_strategy_and_quant_checks() {
        let candles = parse_qt_bars(&sample_intraday_bars(120)).unwrap();
        let strat_json = json!({
            "name": "EMA cross",
            "entry": {
                "all": [
                    { "left": "close", "op": ">", "right": "ema(9)" }
                ]
            },
            "exit": {
                "all": [
                    { "left": "close", "op": "<", "right": "ema(9)" }
                ]
            },
            "initialCapital": 10_000
        });
        let strat = qtmath::json::parse(&serde_json::to_string(&strat_json).unwrap()).unwrap();
        let head = qtmath::json::parse("{}").unwrap();
        let out = Maths::new()
            .backtest_reply(&head, &candles, &strat, None, true, true)
            .unwrap();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert!(parsed.get("stats").is_some());
        assert!(parsed.get("trades").is_some());
        assert!(parsed.get("quantChecks").is_some());
    }
}
