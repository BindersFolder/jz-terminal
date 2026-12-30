//! Post-scanner candlestick pattern paper bot.
//! Evaluates live scanner hits + 1m/5m candlestick patterns, simulates live ask entries and
//! bid stop/target exits in SQLite, and builds a real-time accuracy scorecard.
//! Sends zero broker orders; UI rows offer one-tap staging into paper tickets.

use std::collections::{BTreeMap, HashSet};

use alerts::Messenger;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Timelike, Utc};
use engine::{OrderPort, calendar};
use serde::Deserialize;
use serde_json::{Value, json};
use store::{ClosePatternTrade, NewPatternTrade, PatternBotTrade};

use crate::scanner::engine as sc_engine;
use crate::{Answer, ApiError, App, Inner};

const MAX_CANDLE_AGE_SECS: i64 = 900;

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

#[derive(Debug, Default)]
struct BucketStats {
    trades: usize,
    wins: usize,
    losses: usize,
    gross_win: f64,
    gross_loss: f64,
    total_pnl: f64,
    total_r: f64,
    total_mfe: f64,
    total_mae: f64,
}

impl BucketStats {
    fn add(&mut self, t: &PatternBotTrade) {
        self.trades += 1;
        let pnl = t.pnl_dollars.unwrap_or(0.0);
        let r = t.r_multiple.unwrap_or(0.0);
        self.total_pnl += pnl;
        self.total_r += r;
        self.total_mfe += t.mfe_pct;
        self.total_mae += t.mae_pct;
        if pnl > 0.0 {
            self.wins += 1;
            self.gross_win += pnl;
        } else if pnl < 0.0 {
            self.losses += 1;
            self.gross_loss += -pnl;
        }
    }

    fn to_json(&self) -> Value {
        let n = self.trades as f64;
        let win_pct = if self.trades > 0 {
            round2(self.wins as f64 / n * 100.0)
        } else {
            0.0
        };
        let avg_r = if self.trades > 0 {
            round2(self.total_r / n)
        } else {
            0.0
        };
        let pf = if self.gross_loss > 1e-6 {
            Some(round2(self.gross_win / self.gross_loss))
        } else if self.gross_win > 0.0 {
            Some(99.0)
        } else {
            None
        };
        json!({
            "trades": self.trades,
            "wins": self.wins,
            "losses": self.losses,
            "win_pct": win_pct,
            "total_pnl": round2(self.total_pnl),
            "avg_r": avg_r,
            "profit_factor": pf,
            "avg_mfe_pct": if self.trades > 0 { round2(self.total_mfe / n) } else { 0.0 },
            "avg_mae_pct": if self.trades > 0 { round2(self.total_mae / n) } else { 0.0 },
        })
    }
}

pub fn build_scorecard(trades: &[PatternBotTrade]) -> Value {
    let mut overall = BucketStats::default();
    let mut by_pattern: BTreeMap<String, BucketStats> = BTreeMap::new();
    let mut by_scanner: BTreeMap<String, BucketStats> = BTreeMap::new();
    for t in trades {
        if t.status == "open" {
            continue;
        }
        overall.add(t);
        by_pattern.entry(t.pattern.clone()).or_default().add(t);
        by_scanner.entry(t.scanner.clone()).or_default().add(t);
    }
    let pat_rows: Vec<Value> = by_pattern
        .into_iter()
        .map(|(k, b)| {
            let mut v = b.to_json();
            v["key"] = json!(k);
            v
        })
        .collect();
    let scan_rows: Vec<Value> = by_scanner
        .into_iter()
        .map(|(k, b)| {
            let mut v = b.to_json();
            v["key"] = json!(k);
            v
        })
        .collect();
    json!({
        "overall": overall.to_json(),
        "by_pattern": pat_rows,
        "by_scanner": scan_rows,
    })
}

fn compute_stop_target(
    entry: f64,
    pattern_stop: f64,
    stop_mode: &str,
    stop_pct: f64,
    target_r: f64,
) -> (f64, f64) {
    let pct_stop = entry * (1.0 - stop_pct / 100.0);
    let stop = if stop_mode == "pattern_low"
        && pattern_stop.is_finite()
        && pattern_stop > 0.0
        && pattern_stop < entry
    {
        let min_stop = entry * 0.92;
        let max_stop = entry * 0.99;
        pattern_stop.clamp(min_stop, max_stop)
    } else {
        pct_stop
    };
    let risk = (entry - stop).max(entry * 0.005);
    let target = entry + risk * target_r;
    (round4(stop), round4(target))
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn pattern_bot_step(&self, st: &sc_engine::State, now: DateTime<Utc>) {
        let Ok(cfg) = self.store().pattern_bot_config_get() else {
            return;
        };
        let today = calendar::scanner_day(now);
        let today_str = today.to_string();
        let (_, ny_time) = calendar::ny(now);
        let is_eod = ny_time.hour() > 19 || (ny_time.hour() == 19 && ny_time.minute() >= 55);

        let open_trades = self.store().pattern_bot_trades_open().unwrap_or_default();
        let mut open_syms: HashSet<String> = HashSet::new();
        let mut still_open = 0usize;
        for tr in &open_trades {
            let live_print = st.syms.get(&tr.symbol).and_then(|s| s.print.as_ref());
            let bid = live_print
                .and_then(|p| p.bid.or(p.last))
                .filter(|v| v.is_finite() && *v > 0.0);
            let Some(px) = bid else {
                open_syms.insert(tr.symbol.clone());
                still_open += 1;
                continue;
            };
            let move_pct = (px / tr.entry_price - 1.0) * 100.0;
            let mfe = tr.mfe_pct.max(move_pct);
            let mae = tr.mae_pct.min(move_pct);
            let risk = (tr.entry_price - tr.stop_price).max(0.0001);

            let close_hit = if px <= tr.stop_price {
                Some(("lost", "STOP", px))
            } else if px >= tr.target_price {
                Some(("won", "TARGET", px))
            } else if tr.day != today_str || is_eod {
                let status = if px >= tr.entry_price { "won" } else { "lost" };
                Some((status, "EOD", px))
            } else {
                None
            };

            if let Some((status, reason, exit_px)) = close_hit {
                let pnl = round2((exit_px - tr.entry_price) * tr.shares as f64);
                let r_mult = round2((exit_px - tr.entry_price) / risk);
                let _ = self.store().pattern_bot_trade_close(&ClosePatternTrade {
                    id: tr.id,
                    status,
                    exit_price: round4(exit_px),
                    exit_reason: reason,
                    pnl_dollars: pnl,
                    r_multiple: r_mult,
                    mfe_pct: round2(mfe),
                    mae_pct: round2(mae),
                    closed_at: now,
                });
            } else {
                if (mfe - tr.mfe_pct).abs() >= 0.05 || (mae - tr.mae_pct).abs() >= 0.05 {
                    let _ =
                        self.store()
                            .pattern_bot_trade_excursion(tr.id, round2(mfe), round2(mae));
                }
                open_syms.insert(tr.symbol.clone());
                still_open += 1;
            }
        }

        if !cfg.enabled || is_eod || still_open >= cfg.max_open {
            return;
        }
        let day_pnl = self.store().pattern_bot_day_pnl(&today_str).unwrap_or(0.0);
        if day_pnl <= -cfg.daily_loss_dollars {
            return;
        }

        let candidates = self
            .scanner
            .hod
            .lock()
            .expect("hod")
            .pattern_bot_candidates(now, &cfg.scanners);
        let broker_tag = if cfg.brokers.is_empty() {
            "internal".to_string()
        } else {
            cfg.brokers.join(",")
        };
        let now_secs = now.timestamp();

        for (scanner_key, sym, pats) in candidates {
            if still_open >= cfg.max_open {
                break;
            }
            if open_syms.contains(&sym) {
                continue;
            }
            let Some(hit) = pats.into_iter().find(|h| {
                h.bullish
                    && cfg.patterns.iter().any(|p| p == &h.key)
                    && (cfg.timeframe == "both" || cfg.timeframe == h.timeframe)
                    && (now_secs - h.bar_at_secs).abs() <= MAX_CANDLE_AGE_SECS
            }) else {
                continue;
            };
            let Some(print) = st.syms.get(&sym).and_then(|s| s.print.as_ref()) else {
                continue;
            };
            let Some(entry_ask) = print
                .ask
                .or(print.last)
                .filter(|v| v.is_finite() && *v >= 0.50)
            else {
                continue;
            };
            let shares = ((cfg.size_dollars / entry_ask).floor() as i64).max(1);
            let (stop_price, target_price) = compute_stop_target(
                entry_ask,
                hit.stop_price,
                &cfg.stop_mode,
                cfg.stop_pct,
                cfg.target_r,
            );
            if let Ok(Some(_id)) = self.store().pattern_bot_trade_open(&NewPatternTrade {
                day: today_str.clone(),
                symbol: sym.clone(),
                scanner: scanner_key,
                pattern: hit.key,
                timeframe: hit.timeframe,
                broker_tag: broker_tag.clone(),
                shares,
                entry_price: round4(entry_ask),
                stop_price,
                target_price,
                opened_at: now,
                bar_at_secs: hit.bar_at_secs,
            }) {
                open_syms.insert(sym);
                still_open += 1;
            }
        }
    }
}

pub async fn view<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let cfg = app
        .store()
        .pattern_bot_config_get()
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let all = app
        .store()
        .pattern_bot_trades_recent(300)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let st = app.scanner.state.lock().expect("scanner");
    let open_trades: Vec<Value> = all
        .iter()
        .filter(|t| t.status == "open")
        .map(|t| {
            let live_px = st
                .syms
                .get(&t.symbol)
                .and_then(|s| s.print.as_ref())
                .and_then(|p| p.bid.or(p.last));
            let unreal = live_px.map(|px| round2((px - t.entry_price) * t.shares as f64));
            let mut v = json!(t);
            v["live_price"] = json!(live_px.map(round4));
            v["unrealized_pnl"] = json!(unreal);
            v
        })
        .collect();
    drop(st);
    let closed_trades: Vec<&PatternBotTrade> = all
        .iter()
        .filter(|t| t.status != "open")
        .take(120)
        .collect();
    let scorecard = build_scorecard(&all);
    let today_str = calendar::scanner_day(app.host.now()).to_string();
    let day_pnl = app.store().pattern_bot_day_pnl(&today_str).unwrap_or(0.0);
    Ok(Json(json!({
        "config": cfg,
        "day_pnl": round2(day_pnl),
        "open_trades": open_trades,
        "closed_trades": closed_trades,
        "scorecard": scorecard,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigPatch {
    pub enabled: Option<bool>,
    pub scanners: Option<Vec<String>>,
    pub patterns: Option<Vec<String>>,
    pub timeframe: Option<String>,
    pub brokers: Option<Vec<String>>,
    pub size_dollars: Option<f64>,
    pub stop_mode: Option<String>,
    pub stop_pct: Option<f64>,
    pub target_r: Option<f64>,
    pub max_open: Option<usize>,
    pub daily_loss_dollars: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyBody {}

fn parse_body<T: for<'de> Deserialize<'de>>(raw: Value) -> Result<T, ApiError> {
    serde_json::from_value(raw)
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, format!("invalid request: {e}")))
}

pub async fn set_config<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(raw): Json<Value>,
) -> Answer {
    app.require(&headers)?;
    let patch: ConfigPatch = parse_body(raw)?;
    let mut cfg = app
        .store()
        .pattern_bot_config_get()
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if let Some(v) = patch.enabled {
        cfg.enabled = v;
    }
    if let Some(v) = patch.scanners {
        cfg.scanners = v;
    }
    if let Some(v) = patch.patterns {
        cfg.patterns = v;
    }
    if let Some(v) = patch.timeframe {
        cfg.timeframe = v;
    }
    if let Some(v) = patch.brokers {
        cfg.brokers = v;
    }
    if let Some(v) = patch.size_dollars {
        cfg.size_dollars = v;
    }
    if let Some(v) = patch.stop_mode {
        cfg.stop_mode = v;
    }
    if let Some(v) = patch.stop_pct {
        cfg.stop_pct = v;
    }
    if let Some(v) = patch.target_r {
        cfg.target_r = v;
    }
    if let Some(v) = patch.max_open {
        cfg.max_open = v;
    }
    if let Some(v) = patch.daily_loss_dollars {
        cfg.daily_loss_dollars = v;
    }
    let saved = app
        .store()
        .pattern_bot_config_save(&cfg)
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({ "config": saved })))
}

pub async fn close_trade<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(raw): Json<Value>,
) -> Answer {
    app.require(&headers)?;
    let _: EmptyBody = parse_body(raw)?;
    let open = app
        .store()
        .pattern_bot_trades_open()
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let Some(tr) = open.into_iter().find(|t| t.id == id) else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Open trade not found.",
        ));
    };
    let exit_px = app
        .scanner
        .state
        .lock()
        .expect("scanner")
        .syms
        .get(&tr.symbol)
        .and_then(|s| s.print.as_ref())
        .and_then(|p| p.bid.or(p.last))
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(tr.entry_price);
    let risk = (tr.entry_price - tr.stop_price).max(0.0001);
    let pnl = round2((exit_px - tr.entry_price) * tr.shares as f64);
    let r_mult = round2((exit_px - tr.entry_price) / risk);
    let status = if pnl >= 0.0 { "won" } else { "lost" };
    app.store()
        .pattern_bot_trade_close(&ClosePatternTrade {
            id: tr.id,
            status,
            exit_price: round4(exit_px),
            exit_reason: "MANUAL",
            pnl_dollars: pnl,
            r_multiple: r_mult,
            mfe_pct: tr.mfe_pct,
            mae_pct: tr.mae_pct,
            closed_at: app.host.now(),
        })
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({ "ok": true, "id": id, "pnl_dollars": pnl })))
}

pub async fn reset<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Json(raw): Json<Value>,
) -> Answer {
    app.require(&headers)?;
    let _: EmptyBody = parse_body(raw)?;
    let removed = app
        .store()
        .pattern_bot_trades_clear()
        .map_err(|e| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({ "ok": true, "removed": removed })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scorecard_computes_win_rate_and_profit_factor() {
        let now = Utc::now();
        let mk = |id: i64, pat: &str, pnl: f64, r: f64| PatternBotTrade {
            id,
            day: "2026-12-28".into(),
            symbol: "CRML".into(),
            scanner: "five_pillars".into(),
            pattern: pat.into(),
            timeframe: "5m".into(),
            broker_tag: "wb,alp".into(),
            status: if pnl >= 0.0 {
                "won".into()
            } else {
                "lost".into()
            },
            shares: 100,
            entry_price: 3.5,
            stop_price: 3.4,
            target_price: 3.7,
            exit_price: Some(if pnl >= 0.0 { 3.7 } else { 3.4 }),
            exit_reason: Some(if pnl >= 0.0 {
                "TARGET".into()
            } else {
                "STOP".into()
            }),
            pnl_dollars: Some(pnl),
            r_multiple: Some(r),
            mfe_pct: 5.0,
            mae_pct: -1.0,
            opened_at: now,
            closed_at: Some(now),
            bar_at_secs: id,
        };
        let sc = build_scorecard(&[
            mk(1, "pullback_bull_flag", 40.0, 2.0),
            mk(2, "pullback_bull_flag", -20.0, -1.0),
            mk(3, "hammer", 30.0, 1.5),
        ]);
        assert_eq!(sc["overall"]["trades"], 3);
        assert_eq!(sc["overall"]["wins"], 2);
        assert_eq!(sc["overall"]["total_pnl"], 50.0);
        assert_eq!(sc["overall"]["profit_factor"], 3.5);
    }
}
