use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use strategies::candles::{self, Candle};

use super::{Answer, ApiError, App, Inner, calendar, symbol_ok};
use alerts::Messenger;
use engine::OrderPort;

pub const SCAN_MAX: usize = 30;
pub const SCAN_DAYS: u32 = 120;

pub fn bar_to_scan(
    dates: &[NaiveDate],
    now: DateTime<Utc>,
    forming: bool,
) -> Option<(usize, bool)> {
    let last = dates.len().checked_sub(1)?;
    let (today, t) = calendar::ny(now);
    let still_forming =
        dates[last] == today && calendar::is_trading_day(today) && t < calendar::close_time(today);
    if forming {
        return Some((last, !still_forming));
    }
    if still_forming {
        last.checked_sub(1).map(|i| (i, true))
    } else {
        Some((last, true))
    }
}

/// The newest session that is over.
fn last_finished(now: DateTime<Utc>) -> NaiveDate {
    let (mut d, t) = calendar::ny(now);
    if calendar::is_trading_day(d) && t >= calendar::close_time(d) {
        return d;
    }
    for _ in 0..15 {
        d = d.pred_opt().unwrap_or(d);
        if calendar::is_trading_day(d) {
            break;
        }
    }
    d
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Candles { neutral: bool },
    Volume { threshold: f64 },
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn scan_target(
        &self,
        target: Option<&str>,
    ) -> Result<(String, Vec<String>), String> {
        let lists = self.store().watchlists().map_err(|e| e.to_string())?;
        let t = target.map(str::trim).unwrap_or("");
        let pick = |l: &store::Watchlist| {
            (
                format!("watchlist \"{}\"", l.name),
                l.items
                    .iter()
                    .filter(|i| i.kind != "option" && i.kind != "future")
                    .map(|i| i.symbol.clone())
                    .collect::<Vec<_>>(),
            )
        };
        if t.is_empty() {
            return lists
                .first()
                .map(pick)
                .ok_or_else(|| "there is no watchlist to scan".into());
        }
        if let Some(l) = lists.iter().find(|l| l.name.eq_ignore_ascii_case(t)) {
            return Ok(pick(l));
        }
        if t.eq_ignore_ascii_case("held") {
            let syms: Vec<String> = self
                .held_rows()
                .symbols()
                .into_iter()
                .filter(|s| symbol_ok(s))
                .collect();
            if syms.is_empty() {
                return Err("nothing is held at Alpaca or Webull to scan".into());
            }
            return Ok(("held at Alpaca and Webull".into(), syms));
        }
        let syms: Vec<String> = t
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_uppercase())
            .collect();
        if syms.is_empty() || syms.iter().any(|s| !symbol_ok(s)) {
            return Err(format!(
                "\"{}\" is neither a watchlist nor a list of symbols",
                t.chars().take(40).collect::<String>()
            ));
        }
        Ok((syms.join(", "), syms))
    }

    /// Daily candles from the scanner's own sources, in the shape of `bars_json`.
    async fn bars_elsewhere(&self, sym: &str, now: DateTime<Utc>, forming: bool) -> Value {
        let over = last_finished(now);
        let want = if forming && calendar::is_open(now) {
            calendar::ny(now).0
        } else {
            over
        };
        let (feed, s) = (self.app().market_reader(), sym.to_ascii_uppercase());
        let got =
            tokio::task::spawn_blocking(move || feed.day_volumes_to(&s, want, Utc::now())).await;
        let none = |why: String| json!({"bars": [], "problem": why});
        match got {
            Ok(Ok(d)) => match d.candles.last().map(|c| c.date) {
                None => none(format!("no bars from {}", d.source)),
                Some(last) if last < over => none(format!(
                    "{} has no bar for {over} yet; its last is {last}",
                    d.source
                )),
                Some(_) => json!({"source": d.source, "bars": d.candles.iter().map(|c| json!({
                    "time": c.date.to_string(), "open": c.open, "high": c.high,
                    "low": c.low, "close": c.close, "volume": c.volume,
                })).collect::<Vec<_>>()}),
            },
            Ok(Err(e)) => none(e),
            Err(_) => none("the read did not finish".into()),
        }
    }

    pub(crate) async fn run_scan(
        &self,
        label: &str,
        symbols: &[String],
        kind: Kind,
        forming: bool,
    ) -> Value {
        let now = self.host.now();
        let mut hits = vec![];
        let mut scanned = vec![];
        let mut problems = vec![];
        if calendar::gateway_quiet(now) {
            return json!({
                "scan": match kind { Kind::Candles { .. } => "candlestick patterns", Kind::Volume { .. } => "volume spikes" },
                "of": label, "hits": [], "scanned": [],
                "problems": ["not run: the Gateway's quiet window (8:20 to 9:35 am New York), around the pre-open run and the open; try after 9:35"],
                "src": "crates/engine/src/calendar.rs, gateway_quiet",
            });
        }
        let off = station_core::ibkr_off(&self.root);
        let mut sources: Vec<String> = vec![];
        for s in symbols.iter().take(SCAN_MAX) {
            let mut v = Value::Null;
            if !off {
                v = self.bars_json(s, SCAN_DAYS, "scan").await;
            }
            if v["bars"].as_array().is_none_or(|b| b.is_empty()) {
                let other = self.bars_elsewhere(s, now, forming).await;
                if off || other["source"].is_string() {
                    v = other;
                }
            }
            let rows = v["bars"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                problems.push(format!(
                    "{s}: {}",
                    v["problem"].as_str().unwrap_or("no bars")
                ));
                continue;
            }
            let dates: Vec<NaiveDate> = rows
                .iter()
                .filter_map(|b| b["time"].as_str().and_then(|t| t.parse().ok()))
                .collect();
            let bars: Vec<Candle> = rows
                .iter()
                .map(|b| Candle {
                    open: b["open"].as_f64().unwrap_or(0.0),
                    high: b["high"].as_f64().unwrap_or(0.0),
                    low: b["low"].as_f64().unwrap_or(0.0),
                    close: b["close"].as_f64().unwrap_or(0.0),
                    volume: b["volume"].as_f64().unwrap_or(0.0),
                })
                .collect();
            let Some((i, completed)) = bar_to_scan(&dates, now, forming) else {
                problems.push(format!("{s}: no completed bar"));
                continue;
            };
            let b = bars[i];
            let ctx = candles::context(&bars, i, candles::LOOK);
            let bar = json!({
                "date": dates[i].to_string(), "completed": completed,
                "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume,
            });
            scanned.push(json!({"symbol": s, "bar": dates[i].to_string(), "completed": completed}));
            let source = v["source"].as_str().unwrap_or("IBKR");
            if !sources.iter().any(|x| x == source) {
                sources.push(source.to_string());
            }
            let rel = ctx.rel_volume.map(candles::round2);
            match kind {
                Kind::Candles { neutral } => {
                    for (pattern, bias) in candles::detect(&bars, i) {
                        if !neutral && candles::NEUTRAL_ONLY_WHEN_ASKED.contains(&pattern) {
                            continue;
                        }
                        hits.push(json!({
                            "symbol": s, "pattern": pattern, "bias": bias, "zone": ctx.zone,
                            "range_pos": candles::round2(ctx.range_pos), "rel_volume": rel,
                            "in_position": candles::in_position(bias, ctx.zone), "bar": bar,
                        }));
                    }
                }
                Kind::Volume { threshold } => {
                    if let Some(r) = candles::volume_spike(&bars, i, threshold) {
                        hits.push(json!({
                            "symbol": s, "rel_volume": candles::round2(r), "zone": ctx.zone, "bar": bar,
                        }));
                    }
                }
            }
        }
        hits.sort_by_key(|h| {
            (
                !h["in_position"].as_bool().unwrap_or(false),
                std::cmp::Reverse((h["rel_volume"].as_f64().unwrap_or(0.0) * 100.0) as i64),
            )
        });
        let any_forming = scanned.iter().any(|x| x["completed"] == false);
        let (today, t) = calendar::ny(now);
        let session_on = calendar::is_open(now);
        let only_ibkr = !off && sources.iter().all(|s| s == "IBKR");
        let from = if only_ibkr {
            "IBKR".to_string()
        } else if sources.is_empty() {
            "Schwab, Webull or Alpaca".to_string()
        } else {
            sources.join(" and ")
        };
        let bar_scanned = if forming {
            if any_forming {
                "the forming bar (today's session is still on: its numbers will change)".to_string()
            } else if session_on {
                format!(
                    "the last completed bar: {from} has no bar for today's session yet, so there is no forming bar to scan"
                )
            } else {
                "the last bar (today's session is over, so it is complete)".to_string()
            }
        } else {
            "the last completed bar".to_string()
        };
        let close = calendar::close_time(today);
        let after_close = calendar::is_trading_day(today)
            && t >= close
            && t < close + chrono::Duration::minutes(15)
            && scanned.iter().any(|x| x["bar"] == today.to_string());
        if after_close {
            problems.push("today's bar was read within 15 minutes of the close: its volume may not yet include the closing auction".to_string());
        }
        json!({
            "scan": match kind { Kind::Candles { .. } => "candlestick patterns", Kind::Volume { .. } => "volume spikes" },
            "of": label,
            "bar_scanned": bar_scanned,
            "threshold": match kind { Kind::Volume { threshold } => json!(threshold), _ => Value::Null },
            "neutral_included": matches!(kind, Kind::Candles { neutral: true }),
            "hits": hits,
            "scanned": scanned,
            "problems": problems,
            "words": "A pattern or a spike is a fact about the bars, not a buy or sell call. Volume spike: a session's volume over the average of the 10 sessions before it; it shows attention, not direction.",
            "src": format!("{} through the detector ported from your candlestick-scanner and volume-spike-scanner skills (crates/strategies/src/candles.rs)", if only_ibkr {
                format!("IBKR daily bars ({SCAN_DAYS} days, as traded)")
            } else {
                format!("daily bars from {from} (the last months; adjusted or as traded not stated)")
            }),
        })
    }
}

#[derive(Deserialize)]
pub struct ScanQ {
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    forming: Option<bool>,
}

pub async fn scan<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ScanQ>,
) -> Answer {
    app.require(&headers)?;
    let (label, symbols) = app
        .scan_target(q.target.as_deref())
        .map_err(ApiError::bad)?;
    let forming = q.forming.unwrap_or(false);
    let kind = q.kind.as_deref().unwrap_or("both");
    let mut out = vec![];
    if kind == "candles" || kind == "both" {
        out.push(
            app.run_scan(&label, &symbols, Kind::Candles { neutral: false }, forming)
                .await,
        );
    }
    if kind == "volume" || kind == "both" {
        out.push(
            app.run_scan(&label, &symbols, Kind::Volume { threshold: 2.0 }, forming)
                .await,
        );
    }
    if out.is_empty() {
        return Err(ApiError::bad("kind: candles, volume or both"));
    }
    for s in &out {
        app.looks_for_hits(s);
    }
    Ok(Json(json!({"scans": out})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn the_last_completed_bar_depends_on_the_clock() {
        let dates = [d("2026-11-25"), d("2026-11-27"), d("2026-11-30")];
        let mon = |h, m| calendar::ny_time(d("2026-11-30"), h, m);
        assert_eq!(bar_to_scan(&dates, mon(11, 0), false), Some((1, true)));
        assert_eq!(bar_to_scan(&dates, mon(11, 0), true), Some((2, false)));
        assert_eq!(bar_to_scan(&dates, mon(16, 30), false), Some((2, true)));
        let fri = [d("2026-11-25"), d("2026-11-27")];
        assert_eq!(
            bar_to_scan(&fri, calendar::ny_time(d("2026-11-28"), 10, 0), false),
            Some((1, true))
        );
        assert_eq!(bar_to_scan(&[], mon(11, 0), false), None);
    }
}
