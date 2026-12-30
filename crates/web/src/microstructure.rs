use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Value, json};

use alerts::Messenger;
use engine::OrderPort;

use super::Inner;

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

/// Every price of one side of a book, the best first: price, shares and orders of all exchanges.
pub(crate) fn levels(book: &Value, side: &str, descending: bool) -> Vec<(f64, f64, u64)> {
    // Key by price rounded to 4 decimals (0.0001) to merge NASDAQ + NYSE venues cleanly.
    let mut agg: BTreeMap<i64, (f64, f64, u64)> = BTreeMap::new();
    let mut ingest = |arr: &[Value]| {
        for lvl in arr {
            let Some(p) = lvl["price"].as_f64().filter(|x| x.is_finite() && *x > 0.0) else {
                continue;
            };
            let Some(sz) = lvl["size"].as_f64().filter(|x| x.is_finite() && *x > 0.0) else {
                continue;
            };
            let cnt = lvl["count"].as_u64().unwrap_or(1);
            let k = (p * 10_000.0).round() as i64;
            let e = agg.entry(k).or_insert((p, 0.0, 0));
            e.1 += sz;
            e.2 += cnt;
        }
    };
    if let Some(venues) = book["venues"].as_array() {
        for v in venues {
            if let Some(arr) = v[side].as_array() {
                ingest(arr);
            }
        }
    } else if let Some(arr) = book.as_array() {
        for v in arr {
            if let Some(levels) = v[side].as_array() {
                ingest(levels);
            }
        }
    } else if let Some(arr) = book[side].as_array() {
        ingest(arr);
    }
    let mut out: Vec<(f64, f64, u64)> = agg.into_values().collect();
    if descending {
        out.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    } else {
        out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    }
    out
}

fn merge_levels(book: &Value, side: &str, descending: bool) -> Vec<(f64, f64, u64)> {
    let mut out = levels(book, side, descending);
    out.truncate(10);
    out
}

fn obi(bids: &[(f64, f64, u64)], asks: &[(f64, f64, u64)], depth: usize) -> Option<f64> {
    let b: f64 = bids.iter().take(depth).map(|x| x.1).sum();
    let a: f64 = asks.iter().take(depth).map(|x| x.1).sum();
    let tot = b + a;
    if tot <= 0.0 {
        None
    } else {
        Some(round3((b - a) / tot))
    }
}

fn median(vals: &mut [f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = vals.len() / 2;
    if vals.len().is_multiple_of(2) {
        (vals[mid - 1] + vals[mid]) / 2.0
    } else {
        vals[mid]
    }
}

pub fn compute_microstructure(
    symbol: &str,
    quote: Option<&Value>,
    book: Option<&Value>,
    ticks: &[Value],
    hod_row: Option<&Value>,
    hod_alerts: &[Value],
    now_ms: i64,
) -> Value {
    let sym = symbol.trim().to_ascii_uppercase();
    let bids = book
        .map(|b| merge_levels(b, "bids", true))
        .unwrap_or_default();
    let asks = book
        .map(|b| merge_levels(b, "asks", false))
        .unwrap_or_default();

    let best_bid = bids
        .first()
        .map(|x| x.0)
        .or_else(|| quote.and_then(|q| q["bid"].as_f64()))
        .filter(|x| x.is_finite() && *x > 0.0);
    let best_ask = asks
        .first()
        .map(|x| x.0)
        .or_else(|| quote.and_then(|q| q["ask"].as_f64()))
        .filter(|x| x.is_finite() && *x > 0.0);
    let bid_sz1 = bids
        .first()
        .map(|x| x.1)
        .or_else(|| quote.and_then(|q| q["bid_size"].as_f64()))
        .unwrap_or(0.0);
    let ask_sz1 = asks
        .first()
        .map(|x| x.1)
        .or_else(|| quote.and_then(|q| q["ask_size"].as_f64()))
        .unwrap_or(0.0);

    let (mid_price, spread, spread_bps, micro_price) = match (best_bid, best_ask) {
        (Some(b), Some(a)) if a >= b => {
            let mid = (b + a) / 2.0;
            let sp = a - b;
            let bps = if mid > 0.0 { sp / mid * 10_000.0 } else { 0.0 };
            let mp = if bid_sz1 + ask_sz1 > 0.0 {
                (b * ask_sz1 + a * bid_sz1) / (bid_sz1 + ask_sz1)
            } else {
                mid
            };
            (
                Some(round4(mid)),
                Some(round4(sp)),
                Some(round2(bps)),
                Some(round4(mp)),
            )
        }
        _ => (None, None, None, None),
    };

    let last = quote
        .and_then(|q| q["last"].as_f64())
        .or_else(|| ticks.first().and_then(|t| t["price"].as_f64()))
        .or(mid_price)
        .filter(|x| x.is_finite() && *x > 0.0);

    let bid_depth_5: f64 = bids.iter().take(5).map(|x| x.1).sum();
    let ask_depth_5: f64 = asks.iter().take(5).map(|x| x.1).sum();
    let bid_depth_10: f64 = bids.iter().take(10).map(|x| x.1).sum();
    let ask_depth_10: f64 = asks.iter().take(10).map(|x| x.1).sum();

    let obi_1 = obi(&bids, &asks, 1);
    let obi_5 = obi(&bids, &asks, 5);
    let obi_10 = obi(&bids, &asks, 10);

    // Tape / Time-and-Sales analytics (ticks are newest-first or arbitrary order)
    let mut ordered: Vec<(i64, f64, f64, &str)> = ticks
        .iter()
        .filter_map(|t| {
            let ts = t["time_ms"]
                .as_i64()
                .or_else(|| t["ts_ms"].as_i64())
                .unwrap_or(now_ms);
            let px = t["price"].as_f64().filter(|x| x.is_finite() && *x > 0.0)?;
            let sz = t["size"].as_f64().filter(|x| x.is_finite() && *x > 0.0)?;
            let side = t["side"].as_str().unwrap_or("mid");
            Some((ts, px, sz, side))
        })
        .collect();
    ordered.sort_by_key(|x| x.0);

    let ref_ms = ordered.last().map(|x| x.0).unwrap_or(now_ms);
    let cut_15s = ref_ms - 15_000;
    let cut_60s = ref_ms - 60_000;

    let mut buy_15 = 0.0;
    let mut sell_15 = 0.0;
    let mut prints_15 = 0u64;
    let mut buy_60 = 0.0;
    let mut sell_60 = 0.0;
    let mut cvd = 0.0;
    let mut largest_print = 0.0f64;
    let mut pv = 0.0;
    let mut vol_all = 0.0;
    let mut first_15_px: Option<f64> = None;
    let mut last_15_px: Option<f64> = None;

    for (ts, px, sz, side) in &ordered {
        pv += px * sz;
        vol_all += sz;
        if *sz > largest_print {
            largest_print = *sz;
        }
        let s_up = side.to_ascii_lowercase();
        let is_buy = s_up == "buy" || s_up == "ask" || s_up == "b";
        let is_sell = s_up == "sell" || s_up == "bid" || s_up == "s";
        if is_buy {
            cvd += *sz;
        } else if is_sell {
            cvd -= *sz;
        }
        if *ts >= cut_60s {
            if is_buy {
                buy_60 += *sz;
            } else if is_sell {
                sell_60 += *sz;
            }
        }
        if *ts >= cut_15s {
            prints_15 += 1;
            if first_15_px.is_none() {
                first_15_px = Some(*px);
            }
            last_15_px = Some(*px);
            if is_buy {
                buy_15 += *sz;
            } else if is_sell {
                sell_15 += *sz;
            }
        }
    }

    let delta_15 = buy_15 - sell_15;
    let delta_60 = buy_60 - sell_60;
    let tot_15 = buy_15 + sell_15;
    let prints_per_s_15 = round2(prints_15 as f64 / 15.0);

    let vwap = if vol_all > 0.0 {
        Some(round4(pv / vol_all))
    } else {
        quote.and_then(|q| q["vwap"].as_f64()).map(round4)
    };
    let dist_vwap_pct = match (last, vwap) {
        (Some(p), Some(v)) if v > 0.0 => Some(round2((p - v) / v * 100.0)),
        _ => None,
    };

    let price_chg_15_pct = match (first_15_px, last_15_px) {
        (Some(a), Some(b)) if a > 0.0 => Some((b - a) / a * 100.0),
        _ => None,
    };

    let cvd_trend = match (delta_15, price_chg_15_pct) {
        (d, Some(ch)) if d > 250.0 && ch >= 0.05 => "rising_confirming",
        (d, Some(ch)) if d < -250.0 && ch <= -0.05 => "falling_confirming",
        (d, Some(ch)) if d > 500.0 && ch < -0.05 => "bullish_divergence",
        (d, Some(ch)) if d < -500.0 && ch > 0.05 => "bearish_divergence",
        (d, _) if d > 250.0 => "rising_confirming",
        (d, _) if d < -250.0 => "falling_confirming",
        _ => "neutral",
    };

    // Deterministic anomalies
    let mut anomalies: Vec<Value> = Vec::new();
    let mut top5_sizes: Vec<f64> = bids
        .iter()
        .take(5)
        .chain(asks.iter().take(5))
        .map(|x| x.1)
        .collect();
    let med = median(&mut top5_sizes);
    if med > 0.0 {
        for (px, sz, _) in asks.iter().take(5) {
            if *sz >= med * 4.0 && *sz >= 500.0 {
                anomalies.push(json!({
                    "kind": "ASK_WALL",
                    "price": round4(*px),
                    "size": sz.round(),
                    "note": format!("Ask wall {:.0} sh @ {:.2} ({:.1}x median)", sz, px, sz / med),
                }));
            }
        }
        for (px, sz, _) in bids.iter().take(5) {
            if *sz >= med * 4.0 && *sz >= 500.0 {
                anomalies.push(json!({
                    "kind": "BID_WALL",
                    "price": round4(*px),
                    "size": sz.round(),
                    "note": format!("Bid wall {:.0} sh @ {:.2} ({:.1}x median)", sz, px, sz / med),
                }));
            }
        }
    }

    if tot_15 >= 5_000.0
        && delta_15.abs() >= 0.6 * tot_15
        && price_chg_15_pct.is_some_and(|c| c.abs() < 0.15)
    {
        let kind = if delta_15 > 0.0 {
            "ABSORPTION_ASK"
        } else {
            "ABSORPTION_BID"
        };
        anomalies.push(json!({
            "kind": kind,
            "delta_15s": delta_15.round(),
            "note": if delta_15 > 0.0 {
                format!("Heavy buying ({:.0} net) stalled — hidden offer absorbing", delta_15)
            } else {
                format!("Heavy selling ({:.0} net) stalled — hidden bid absorbing", delta_15)
            },
        }));
    }

    if let Some(bps) = spread_bps
        && bps >= 40.0
    {
        anomalies.push(json!({
            "kind": "SPREAD_THIN",
            "spread_bps": bps,
            "note": format!("Wide spread ({bps:.1} bps) — slippage risk"),
        }));
    }

    if let Some(dist) = dist_vwap_pct
        && dist.abs() >= 8.0
    {
        anomalies.push(json!({
            "kind": "EXTENDED_VWAP",
            "dist_vwap_pct": dist,
            "note": format!("Extended {:+.1}% vs tape VWAP", dist),
        }));
    }

    if !hod_alerts.is_empty() {
        anomalies.push(json!({
            "kind": "HOD_SURGE",
            "count": hod_alerts.len(),
            "note": format!("{} recent HOD alert(s) on {sym}", hod_alerts.len()),
        }));
    }

    let has_kind = |k: &str| anomalies.iter().any(|a| a["kind"] == k);
    let state = if has_kind("HOD_SURGE") {
        "HOD_SURGE"
    } else if has_kind("EXTENDED_VWAP") {
        "EXTENDED"
    } else if has_kind("SPREAD_THIN") {
        "SPREAD_THIN"
    } else if has_kind("ABSORPTION_ASK") || has_kind("ABSORPTION_BID") {
        "ABSORPTION"
    } else if prints_15 >= 10 || tot_15 >= 2_000.0 || bid_depth_5 + ask_depth_5 >= 5_000.0 {
        "ACTIVE_FLOW"
    } else {
        "QUIET"
    };

    let fmt_lvl = |arr: &[(f64, f64, u64)]| -> Vec<Value> {
        arr.iter()
            .take(5)
            .map(|(p, s, c)| json!({"price": round4(*p), "size": s.round(), "count": c}))
            .collect()
    };

    json!({
        "symbol": sym,
        "ts_ms": now_ms,
        "state": state,
        "last": last,
        "best_bid": best_bid,
        "best_ask": best_ask,
        "mid_price": mid_price,
        "micro_price": micro_price,
        "spread": spread,
        "spread_bps": spread_bps,
        "obi_1": obi_1,
        "obi_5": obi_5,
        "obi_10": obi_10,
        "bid_depth_5": bid_depth_5.round(),
        "ask_depth_5": ask_depth_5.round(),
        "bid_depth_10": bid_depth_10.round(),
        "ask_depth_10": ask_depth_10.round(),
        "top_bids": fmt_lvl(&bids),
        "top_asks": fmt_lvl(&asks),
        "tape": {
            "buy_vol_15s": buy_15.round(),
            "sell_vol_15s": sell_15.round(),
            "delta_15s": delta_15.round(),
            "delta_60s": delta_60.round(),
            "cvd": cvd.round(),
            "prints_15s": prints_15,
            "prints_per_s_15s": prints_per_s_15,
            "largest_print": largest_print.round(),
            "cvd_trend": cvd_trend,
            "tick_count": ordered.len(),
        },
        "vwap": vwap,
        "dist_vwap_pct": dist_vwap_pct,
        "anomalies": anomalies,
        "hod": hod_row.cloned().unwrap_or(Value::Null),
        "hod_alerts": hod_alerts,
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn live_microstructure(&self, sym: &str) -> Value {
        let upper = sym.trim().to_ascii_uppercase();
        let now = self.host.now();
        let now_ms = now.timestamp_millis();

        let schwab_connected = self.schwab.market.stream.connected();
        let schwab_signed_in = schwab::market::signed_in(&self.root, chrono::Utc::now());
        if (schwab_connected || schwab_signed_in) && !upper.is_empty() {
            self.schwab_want_stream(&upper, true);
        }

        let quote = self
            .schwab
            .market
            .stream
            .live_quote(&upper, Duration::from_secs(180));
        let (book_val, book_src) = match self.schwab.market.stream.live_book(&upper) {
            Some((venues, _ts, src)) => (Some(json!({"venues": venues})), src),
            None => (None, "no live L2 book".to_string()),
        };
        let ticks = self.schwab.market.stream.recent_ticks(&upper);

        let (hod_row, hod_alerts) = self.scanner.hod.lock().expect("hod").symbol_summary(&upper);

        let mut out = compute_microstructure(
            &upper,
            quote.as_ref(),
            book_val.as_ref(),
            &ticks,
            hod_row.as_ref(),
            &hod_alerts,
            now_ms,
        );
        out["book_src"] = json!(book_src);
        out["schwab_stream_connected"] = json!(schwab_connected);
        out
    }

    /// `live_microstructure` as an AI or an MCP client may have it.
    pub(crate) fn microstructure_for_ai(&self, sym: &str) -> Value {
        self.without_screen_only_news(self.live_microstructure(sym))
    }

    fn without_screen_only_news(&self, mut v: Value) -> Value {
        if v["hod"].is_object() {
            let row = self.hod_row_for_ai(v["symbol"].as_str().unwrap_or(""));
            v["hod"] = json!(row);
        }
        for a in v["hod_alerts"].as_array_mut().into_iter().flatten() {
            *a = crate::scanner::wall::hod_alert_for_non_screen(a);
        }
        v
    }

    pub(crate) async fn wait_microstructure(&self, sym: &str) -> Value {
        let mut v = self.live_microstructure(sym);
        let can_wait = v["schwab_stream_connected"] == true
            || schwab::market::signed_in(&self.root, chrono::Utc::now());
        let had_quote = v.get("quote").is_some_and(|q| !q.is_null());
        if can_wait
            && v["book_src"] == "no live L2 book"
            && v["tick_count"].as_u64().unwrap_or(0) == 0
        {
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(150)).await;
                v = self.live_microstructure(sym);
                let has_quote = v.get("quote").is_some_and(|q| !q.is_null());
                if v["book_src"] != "no live L2 book"
                    || v["tick_count"].as_u64().unwrap_or(0) > 0
                    || (!had_quote && has_quote)
                {
                    break;
                }
            }
        }
        self.without_screen_only_news(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_obi_microprice_spread_and_walls() {
        let book = json!({
            "venues": [
                {
                    "exchange": "NASDAQ",
                    "bids": [
                        {"price": 10.00, "size": 1000, "count": 3},
                        {"price": 9.99, "size": 200, "count": 1},
                        {"price": 9.98, "size": 200, "count": 1},
                        {"price": 9.97, "size": 200, "count": 1},
                        {"price": 9.96, "size": 200, "count": 1},
                    ],
                    "asks": [
                        {"price": 10.02, "size": 200, "count": 1},
                        {"price": 10.03, "size": 200, "count": 1},
                        {"price": 10.04, "size": 200, "count": 1},
                        {"price": 10.05, "size": 200, "count": 1},
                        {"price": 10.06, "size": 2000, "count": 5},
                    ]
                }
            ]
        });
        let q = json!({"last": 10.01, "bid": 10.00, "ask": 10.02});
        let out = compute_microstructure("XYZ", Some(&q), Some(&book), &[], None, &[], 1_000_000);
        assert_eq!(out["best_bid"], 10.0);
        assert_eq!(out["best_ask"], 10.02);
        assert!(out["obi_1"].as_f64().unwrap() > 0.6);
        assert!(out["micro_price"].as_f64().unwrap() > 10.01);
        assert!((out["spread_bps"].as_f64().unwrap() - 19.98).abs() < 0.1);
        let kinds: Vec<&str> = out["anomalies"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a["kind"].as_str())
            .collect();
        assert!(kinds.contains(&"BID_WALL"));
        assert!(kinds.contains(&"ASK_WALL"));
    }

    #[test]
    fn detects_absorption_and_cvd_divergence() {
        let now = 100_000i64;
        let ticks = vec![
            json!({"time_ms": now - 10_000, "price": 5.00, "size": 3000, "side": "buy"}),
            json!({"time_ms": now - 5_000, "price": 5.00, "size": 3000, "side": "buy"}),
            json!({"time_ms": now - 1_000, "price": 5.00, "size": 500, "side": "sell"}),
        ];
        let out = compute_microstructure("ABS", None, None, &ticks, None, &[], now);
        assert_eq!(out["state"], "ABSORPTION");
        assert_eq!(out["tape"]["delta_15s"], 5500.0);
        assert!(
            out["anomalies"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["kind"] == "ABSORPTION_ASK")
        );

        let div_ticks = vec![
            json!({"time_ms": now - 8_000, "price": 5.00, "size": 1000, "side": "sell"}),
            json!({"time_ms": now - 1_000, "price": 5.05, "size": 100, "side": "buy"}),
        ];
        let div = compute_microstructure("DIV", None, None, &div_ticks, None, &[], now);
        assert_eq!(div["tape"]["cvd_trend"], "bearish_divergence");
    }

    #[test]
    fn empty_inputs_return_quiet_without_panics() {
        let out = compute_microstructure("spy", None, None, &[], None, &[], 0);
        assert_eq!(out["symbol"], "SPY");
        assert_eq!(out["state"], "QUIET");
        assert!(out["obi_5"].is_null());
        assert_eq!(out["tape"]["tick_count"], 0);
    }
}
