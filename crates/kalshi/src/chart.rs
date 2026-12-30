use serde_json::{Value, json};

use super::{Client, Result, cents, count, list};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    H4,
    D1,
    W1,
    M1,
}

impl Range {
    pub const ALL: [Range; 4] = [Range::H4, Range::D1, Range::W1, Range::M1];

    pub fn parse(s: &str) -> Option<Range> {
        Range::ALL.into_iter().find(|r| r.word() == s)
    }

    pub fn word(self) -> &'static str {
        match self {
            Range::H4 => "4h",
            Range::D1 => "1d",
            Range::W1 => "1w",
            Range::M1 => "1m",
        }
    }

    pub fn secs(self) -> i64 {
        match self {
            Range::H4 => 4 * 3600,
            Range::D1 => 86_400,
            Range::W1 => 7 * 86_400,
            Range::M1 => 30 * 86_400,
        }
    }

    pub fn period(self) -> i64 {
        match self {
            Range::H4 | Range::D1 => 1,
            Range::W1 => 60,
            Range::M1 => 1440,
        }
    }

    fn query(self, now: i64, from: Option<i64>) -> String {
        let start = from.map_or(now - self.secs(), |f| f.max(now - self.secs()));
        format!(
            "start_ts={start}&end_ts={now}&period_interval={}",
            self.period()
        )
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Candle {
    pub t: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_interest: Option<f64>,
}

fn amount(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => s.trim().parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn traded(r: &Value, volume: &str, oi: &str) -> (Option<f64>, Option<f64>) {
    (amount(&r[volume]), amount(&r[oi]))
}

pub const TRADES: &str = "last trade";
pub const MID: &str = "mid of YES bid and ask";

fn sorted(mut out: Vec<Candle>) -> Vec<Candle> {
    out.sort_by_key(|c| c.t);
    out.dedup_by_key(|c| c.t);
    out
}

pub fn prediction_candles(v: &Value) -> (Option<&'static str>, Vec<Candle>) {
    let rows = list(v, "candlesticks");
    let real = |x: &Value| cents(x).filter(|c| *c > 0.0 && *c < 100.0);
    let mut trades = vec![];
    for r in rows {
        let Some(t) = r["end_period_ts"].as_i64() else {
            continue;
        };
        let p = &r["price"];
        let (volume, open_interest) = traded(r, "volume_fp", "open_interest_fp");
        if let Some(close) = cents(&p["close_dollars"]) {
            let of = |k: &str| cents(&p[k]).unwrap_or(close);
            trades.push(Candle {
                t,
                open: of("open_dollars"),
                high: of("high_dollars"),
                low: of("low_dollars"),
                close,
                volume,
                open_interest,
            });
        } else if let Some(prev) = cents(&p["previous_dollars"]) {
            trades.push(Candle {
                t,
                open: prev,
                high: prev,
                low: prev,
                close: prev,
                volume,
                open_interest,
            });
        }
    }
    if !trades.is_empty() {
        return (Some(TRADES), sorted(trades));
    }
    let mut mids = vec![];
    for r in rows {
        let Some(t) = r["end_period_ts"].as_i64() else {
            continue;
        };
        let mid = |k: &str| Some((real(&r["yes_bid"][k])? + real(&r["yes_ask"][k])?) / 2.0);
        let (Some(open), Some(close)) = (mid("open_dollars"), mid("close_dollars")) else {
            continue;
        };
        let (volume, open_interest) = traded(r, "volume_fp", "open_interest_fp");
        mids.push(Candle {
            t,
            open,
            high: open.max(close),
            low: open.min(close),
            close,
            volume,
            open_interest,
        });
    }
    if mids.is_empty() {
        (None, mids)
    } else {
        (Some(MID), sorted(mids))
    }
}

fn dollars(v: &Value) -> Option<f64> {
    amount(v)
}

/// A perp's candles: its trade prices, in dollars (Kalshi's keys here have
/// no `_dollars`, and a price can be null).
pub fn perp_candles(v: &Value) -> Vec<Candle> {
    let out = list(v, "candlesticks")
        .iter()
        .filter_map(|r| {
            let t = r["end_period_ts"].as_i64()?;
            let p = &r["price"];
            let close = dollars(&p["close"])?;
            let of = |k: &str| dollars(&p[k]).unwrap_or(close);
            let (volume, open_interest) = traded(r, "volume", "open_interest");
            Some(Candle {
                t,
                open: of("open"),
                high: of("high"),
                low: of("low"),
                close,
                volume,
                open_interest,
            })
        })
        .collect();
    sorted(out)
}

/// The day's high and low from candles of the last 24 hours, and the
/// contracts traded in them; trade candles only.
pub fn day_of(candles: &[Candle], basis: Option<&str>, now: i64) -> Value {
    let day: Vec<&Candle> = candles.iter().filter(|c| c.t > now - 86_400).collect();
    if basis != Some(TRADES) || day.is_empty() {
        return json!({"high": null, "low": null, "volume": null});
    }
    let high = day.iter().map(|c| c.high).fold(f64::MIN, f64::max);
    let low = day.iter().map(|c| c.low).fold(f64::MAX, f64::min);
    let volume: Option<f64> = day.iter().map(|c| c.volume).sum();
    json!({"high": high, "low": low, "volume": volume})
}

/// [`day_of`] for a history answer already built.
pub fn day_of_answer(v: &Value, now: i64) -> Value {
    let candles: Vec<Candle> = list(v, "candles")
        .iter()
        .filter_map(|c| serde_json::from_value::<Candle>(c.clone()).ok())
        .collect();
    day_of(&candles, v["basis"].as_str(), now)
}

/// One trade, in the same shape for REST and the websocket: `yes` in
/// cents for predictions, dollars for perps.
pub fn trade_row(v: &Value, perp: bool) -> Option<Value> {
    let id = v["trade_id"].as_str()?;
    let ticker = v["market_ticker"].as_str().or(v["ticker"].as_str())?;
    let (price, size, side) = if perp {
        (
            amount(&v["price"])?,
            amount(&v["count"]).or(amount(&v["count_fp"]))?,
            v["taker_side"].as_str().unwrap_or(""),
        )
    } else {
        (
            cents(&v["yes_price_dollars"])?,
            amount(&v["count_fp"])?,
            v["taker_outcome_side"]
                .as_str()
                .or(v["taker_side"].as_str())
                .unwrap_or(""),
        )
    };
    let at = v["ts_ms"]
        .as_i64()
        .or_else(|| {
            v["created_time"]
                .as_str()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.timestamp_millis())
        })
        .or_else(|| v["ts"].as_i64().map(|s| s * 1000))?;
    Some(
        json!({"id": id, "ticker": ticker, "price": price, "size": size, "taker": side, "at_ms": at}),
    )
}

/// Kalshi's trades, newest first, at most `n`.
pub fn trades_of(v: &Value, perp: bool, n: usize) -> Vec<Value> {
    let mut out: Vec<Value> = list(v, "trades")
        .iter()
        .filter_map(|t| trade_row(t, perp))
        .collect();
    out.sort_by_key(|t| std::cmp::Reverse(t["at_ms"].as_i64().unwrap_or(0)));
    out.truncate(n);
    out
}

pub const TRADES_SHOWN: usize = 50;

/// The best five bids of each side, best first, from Kalshi's book (bids
/// only, lowest first): YES's, and NO's (a NO bid at P is a YES ask at
/// 100 − P).
pub fn best_five(v: &Value) -> Option<Value> {
    let b = v.get("orderbook_fp")?;
    let side = |k: &str| -> Vec<Value> {
        let mut rows: Vec<(f64, f64)> = list(b, k)
            .iter()
            .filter_map(|l| Some((cents(l.get(0)?)?, count(l.get(1)?))))
            .filter(|(p, n)| *p > 0.0 && *n > 0.0)
            .collect();
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        rows.into_iter()
            .take(5)
            .map(|(p, n)| json!({"price": p, "size": n}))
            .collect()
    };
    Some(json!({"yes": side("yes_dollars"), "no": side("no_dollars")}))
}

impl Client {
    pub fn market_history(&self, ticker: &str, r: Range, opened: Option<i64>) -> Result<Value> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let now = chrono::Utc::now().timestamp();
        let v = self.get(&format!(
            "/markets/candlesticks?market_tickers={ticker}&{}",
            r.query(now, opened)
        ))?;
        let own = list(&v, "markets")
            .iter()
            .find(|m| m["market_ticker"] == ticker)
            .cloned()
            .unwrap_or(Value::Null);
        let (basis, candles) = prediction_candles(&own);
        Ok(json!({"ticker": ticker, "range": r.word(), "basis": basis, "candles": candles}))
    }

    pub fn book(&self, ticker: &str) -> Result<Value> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let v = self.get(&format!("/markets/{ticker}/orderbook"))?;
        Ok(json!({"ticker": ticker, "book": best_five(&v)}))
    }

    pub fn trades(&self, ticker: &str) -> Result<Vec<Value>> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let v = self.get(&format!(
            "/markets/trades?ticker={ticker}&limit={TRADES_SHOWN}"
        ))?;
        Ok(trades_of(&v, false, TRADES_SHOWN))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prediction_history_reads_kalshis_shape_trades_then_previous_then_mid() {
        let busy = json!({"ticker": "KXDEMOFUTHOURLY-26NOV29H14-UP", "candlesticks": [
            {"end_period_ts": 1795957260, "open_interest_fp": "50.00", "price": {"close_dollars": "0.6500", "high_dollars": "0.6500", "low_dollars": "0.3500", "mean_dollars": "0.5667", "open_dollars": "0.6500"}, "volume_fp": "120.00",
             "yes_ask": {"close_dollars": "1.0000", "high_dollars": "1.0000", "low_dollars": "0.5500", "open_dollars": "1.0000"}, "yes_bid": {"close_dollars": "0.0000", "high_dollars": "0.6500", "low_dollars": "0.0000", "open_dollars": "0.6500"}},
            {"end_period_ts": 1795957200, "open_interest_fp": "30.00", "price": {"close_dollars": "0.6500", "high_dollars": "0.6500", "low_dollars": "0.3500", "mean_dollars": "0.5500", "open_dollars": "0.3500", "previous_dollars": "0.6500"}, "volume_fp": "150.00",
             "yes_ask": {"close_dollars": "1.0000", "high_dollars": "1.0000", "low_dollars": "0.3500", "open_dollars": "1.0000"}, "yes_bid": {"close_dollars": "0.0000", "high_dollars": "0.6500", "low_dollars": "0.0000", "open_dollars": "0.0000"}}]});
        let (basis, c) = prediction_candles(&busy);
        assert_eq!(basis, Some(TRADES));
        assert_eq!(c[0].t, 1795957200, "oldest first");
        assert_eq!(
            (c[0].open, c[0].high, c[0].low, c[0].close),
            (35.0, 65.0, 35.0, 65.0)
        );

        let live = json!({"candlesticks": [
            {"end_period_ts": 1795359600, "price": {"previous_dollars": "0.6800"}, "volume_fp": "0.00",
             "yes_ask": {"close_dollars": "0.6800", "high_dollars": "0.6800", "low_dollars": "0.6800", "open_dollars": "0.6800"}, "yes_bid": {"close_dollars": "0.6600", "high_dollars": "0.6600", "low_dollars": "0.6500", "open_dollars": "0.6600"}},
            {"end_period_ts": 1795377600, "price": {"close_dollars": "0.6600", "high_dollars": "0.6600", "low_dollars": "0.6600", "mean_dollars": "0.6600", "open_dollars": "0.6600", "previous_dollars": "0.6800"}, "volume_fp": "4.00",
             "yes_ask": {"close_dollars": "0.6800"}, "yes_bid": {"close_dollars": "0.6600"}},
            {"end_period_ts": 1795957200, "price": {"previous_dollars": "0.8600"}, "volume_fp": "0.00",
             "yes_ask": {"close_dollars": "0.9300", "open_dollars": "0.9300"}, "yes_bid": {"close_dollars": "0.8800", "open_dollars": "0.8900"}}]});
        let (basis, c) = prediction_candles(&live);
        assert_eq!(basis, Some(TRADES));
        assert_eq!(
            c.iter().map(|x| x.close).collect::<Vec<_>>(),
            vec![68.0, 66.0, 86.0]
        );

        let quiet = json!({"candlesticks": [
            {"end_period_ts": 1795955760, "open_interest_fp": "0.00", "price": {}, "volume_fp": "0.00",
             "yes_ask": {"close_dollars": "1.0000", "high_dollars": "1.0000", "low_dollars": "1.0000", "open_dollars": "1.0000"}, "yes_bid": {"close_dollars": "0.0000", "high_dollars": "0.0200", "low_dollars": "0.0000", "open_dollars": "0.0100"}},
            {"end_period_ts": 1795956180, "open_interest_fp": "0.00", "price": {}, "volume_fp": "0.00",
             "yes_ask": {"close_dollars": "0.9800", "high_dollars": "1.0000", "low_dollars": "0.9800", "open_dollars": "0.9800"}, "yes_bid": {"close_dollars": "0.0200", "high_dollars": "0.0200", "low_dollars": "0.0000", "open_dollars": "0.0400"}}]});
        let (basis, c) = prediction_candles(&quiet);
        assert_eq!(basis, Some(MID));
        assert_eq!(c.len(), 1);
        assert_eq!(
            (c[0].open, c[0].close, c[0].high, c[0].low),
            (51.0, 50.0, 51.0, 50.0)
        );

        let none = json!({"ticker": "X", "candlesticks": []});
        assert_eq!(prediction_candles(&none), (None, vec![]));
        assert_eq!(prediction_candles(&json!({})), (None, vec![]));
    }

    #[test]
    fn a_perp_history_reads_kalshis_unsuffixed_keys_and_nulls() {
        let v = json!({"ticker": "KXBTCPERP1", "candlesticks": [
            {"ask": {"close": "5.9077", "high": null, "low": "5.9030", "open": "5.9265"}, "bid": {"close": "5.9027"}, "end_period_ts": 1795945920,
             "price": {"close": "5.9027", "high": "5.9265", "low": "5.9026", "mean": "5.9041", "open": "5.9029", "previous": "5.9029"}, "volume": "430.00"},
            {"end_period_ts": 1795945860, "price": {"close": "5.9029", "high": null, "low": "5.9029", "open": "5.9103"}},
            {"end_period_ts": 1795945980, "price": {"close": null}}]});
        let c = perp_candles(&v);
        assert_eq!(c.len(), 2);
        assert_eq!(
            (c[0].t, c[0].open, c[0].high, c[0].close),
            (1795945860, 5.9103, 5.9029, 5.9029)
        );
        assert_eq!(c[1].high, 5.9265);
        assert!(perp_candles(&json!({"candlesticks": []})).is_empty());
    }

    #[test]
    fn the_book_is_the_best_five_bids_each_side_best_first() {
        let v = json!({"orderbook_fp": {"no_dollars": [["0.0100", "1.00"], ["0.0200", "2.00"]],
            "yes_dollars": [["0.0100", "11.00"], ["0.0200", "3.00"], ["0.0300", "1.00"], ["0.0400", "5.00"], ["0.0500", "2.00"], ["0.0600", "7.00"], ["0.0700", "0.00"]]}});
        let b = best_five(&v).unwrap();
        let prices: Vec<f64> = b["yes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["price"].as_f64().unwrap())
            .collect();
        assert_eq!(prices, vec![6.0, 5.0, 4.0, 3.0, 2.0]);
        assert_eq!(b["yes"][0]["size"], 7.0);
        assert_eq!(b["no"][0], json!({"price": 2.0, "size": 2.0}));
        let empty =
            best_five(&json!({"orderbook_fp": {"yes_dollars": [], "no_dollars": null}})).unwrap();
        assert_eq!(empty, json!({"yes": [], "no": []}));
        assert!(best_five(&json!({})).is_none());
    }

    #[test]
    fn candles_keep_kalshis_volume_and_open_interest_and_the_day_is_worked_from_them() {
        let v = json!({"candlesticks": [
            {"end_period_ts": 1000, "open_interest_fp": "50.00", "volume_fp": "120.00",
             "price": {"close_dollars": "0.6500", "high_dollars": "0.7000", "low_dollars": "0.3500", "open_dollars": "0.6000"}},
            {"end_period_ts": 1060, "open_interest_fp": "52.00", "volume_fp": "3.00",
             "price": {"close_dollars": "0.6600", "high_dollars": "0.6600", "low_dollars": "0.6400", "open_dollars": "0.6500"}}]});
        let (basis, c) = prediction_candles(&v);
        assert_eq!((c[0].volume, c[0].open_interest), (Some(120.0), Some(50.0)));
        let j = serde_json::to_value(&c[1]).unwrap();
        assert_eq!(
            (j["volume"].as_f64(), j["open_interest"].as_f64()),
            (Some(3.0), Some(52.0))
        );
        let d = day_of(&c, basis, 1100);
        assert_eq!(d, json!({"high": 70.0, "low": 35.0, "volume": 123.0}));
        assert_eq!(day_of(&c, basis, 1000 + 86_400 + 61)["high"], Value::Null);
        assert_eq!(day_of(&c, Some(MID), 1100)["low"], Value::Null);
        let p = perp_candles(
            &json!({"candlesticks": [{"end_period_ts": 5, "volume": "430.00", "open_interest": "12.00",
            "price": {"close": "5.9027"}}]}),
        );
        assert_eq!((p[0].volume, p[0].open_interest), (Some(430.0), Some(12.0)));
        let bare = serde_json::to_value(
            &perp_candles(
                &json!({"candlesticks": [{"end_period_ts": 5, "price": {"close": "1.0"}}]}),
            )[0],
        )
        .unwrap();
        assert!(bare.get("volume").is_none());
    }

    #[test]
    fn trades_read_kalshis_rest_and_websocket_shapes_newest_first() {
        let rest = json!({"cursor": "", "trades": [
            {"trade_id": "a", "ticker": "KXA-1", "count_fp": "136.00", "yes_price_dollars": "0.3600", "no_price_dollars": "0.6400",
             "taker_outcome_side": "no", "taker_book_side": "ask", "created_time": "2026-12-13T15:00:00Z", "is_block_trade": false},
            {"trade_id": "b", "ticker": "KXA-1", "count_fp": "2.00", "yes_price_dollars": "0.3700", "no_price_dollars": "0.6300",
             "taker_side": "yes", "created_time": "2026-12-13T15:00:05Z"},
            {"ticker": "KXA-1", "count_fp": "1.00"}]});
        let t = trades_of(&rest, false, 50);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0]["id"], "b");
        assert_eq!(
            (
                t[1]["price"].as_f64(),
                t[1]["size"].as_f64(),
                t[1]["taker"].as_str()
            ),
            (Some(36.0), Some(136.0), Some("no"))
        );
        let ws = json!({"trade_id": "d91b", "market_ticker": "HIGHNY-22DEC23-B53.5", "yes_price_dollars": "0.3600", "no_price_dollars": "0.6400",
            "count_fp": "136.00", "taker_side": "no", "taker_outcome_side": "no", "taker_book_side": "ask", "is_block_trade": false, "ts_ms": 1669149841000i64});
        let r = trade_row(&ws, false).unwrap();
        assert_eq!(
            (r["ticker"].as_str(), r["at_ms"].as_i64()),
            (Some("HIGHNY-22DEC23-B53.5"), Some(1669149841000))
        );
        let perp = json!({"trade_id": "p1", "market_ticker": "KXBTCPERP", "price": "1.2345", "count": "3.00", "taker_side": "bid", "ts_ms": 7});
        let r = trade_row(&perp, true).unwrap();
        assert_eq!(
            (r["price"].as_f64(), r["size"].as_f64(), r["taker"].as_str()),
            (Some(1.2345), Some(3.0), Some("bid"))
        );
        let perp_rest = json!({"trades": [{"trade_id": "p2", "ticker": "KXBTCPERP", "count": "1.00", "price": "1.2000", "created_time": "2026-12-13T15:00:00Z", "taker_side": "ask"}]});
        assert_eq!(
            trades_of(&perp_rest, true, 5)[0]["price"].as_f64(),
            Some(1.2)
        );
    }

    #[test]
    fn a_range_never_asks_for_more_than_five_thousand_candles_nor_before_the_market_opened() {
        for r in Range::ALL {
            assert!(r.secs() / 60 / r.period() <= 5000, "{r:?}");
            assert_eq!(Range::parse(r.word()), Some(r));
        }
        assert_eq!(Range::parse("3m"), None);
        assert_eq!(
            Range::D1.query(100_000, Some(90_000)),
            "start_ts=90000&end_ts=100000&period_interval=1"
        );
        assert_eq!(
            Range::H4.query(100_000, Some(10)),
            "start_ts=85600&end_ts=100000&period_interval=1"
        );
    }
}
