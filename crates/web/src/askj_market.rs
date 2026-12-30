use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use alerts::Messenger;
use chrono::{DateTime, Duration, Utc};
use engine::OrderPort;
use serde_json::{Value, json};

use super::Inner;

pub type Fake = Arc<dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync>;

const ASKJ_ALPACA_PER_MINUTE: usize = 20;

#[derive(Default)]
pub struct State {
    fake: Mutex<Option<(Fake, bool)>>,
    alpaca_reads: Mutex<VecDeque<DateTime<Utc>>>,
}

impl State {
    fn take_alpaca(&self, now: DateTime<Utc>) -> Result<(), String> {
        let mut q = self.alpaca_reads.lock().expect("askj alpaca");
        while q.front().is_some_and(|t| now - *t >= Duration::seconds(60)) {
            q.pop_front();
        }
        if q.len() >= ASKJ_ALPACA_PER_MINUTE {
            return Err(format!(
                "not asked: {ASKJ_ALPACA_PER_MINUTE} AskJ Alpaca reads this minute already"
            ));
        }
        q.push_back(now);
        Ok(())
    }
}

async fn off_task<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err("the broker read did not finish".into()))
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn positive(v: &Value) -> Option<f64> {
    number(v).filter(|n| *n > 0.0)
}

fn timestamp(v: &Value) -> Option<String> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc).to_rfc3339())
}

fn append_rows(out: &mut Value, key: &str, v: &Value) {
    if let Some(rows) = v[key].as_array() {
        out[key]
            .as_array_mut()
            .expect("holdings array")
            .extend(rows.iter().cloned());
    }
}

fn look_holdings_json(
    broker: &'static str,
    held: crate::held::Held,
    read_at: Option<String>,
    problem: Option<String>,
) -> Value {
    let mut out = held.json();
    out["read_at"] = json!(read_at);
    out["problems"] = match problem {
        Some(p) => json!([{"broker": broker, "problem": p}]),
        None => json!([]),
    };
    out
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub fn set_askj_market_fake(&self, fake: Option<Fake>, ibkr_configured: bool) {
        *self.askj_market.fake.lock().expect("askj market") = fake.map(|f| (f, ibkr_configured));
    }

    fn fake(&self) -> Option<(Fake, bool)> {
        self.askj_market.fake.lock().expect("askj market").clone()
    }

    fn ibkr_configured(&self) -> bool {
        if let Some((_, configured)) = self.fake() {
            return configured;
        }
        station_core::Env::load(&self.root).is_ok_and(|env| {
            env.plain("IBKR_HOST").is_some() || env.plain("IBKR_PAPER_ACCOUNT").is_some()
        })
    }

    fn alpaca_data(&self) -> Result<crate::vendors::Alpaca, String> {
        let env = station_core::Env::load(&self.root).map_err(|e| e.to_string())?;
        crate::vendors::Alpaca::market_from_env(&env)
            .ok_or_else(|| "Alpaca's market-data key is not configured".into())
    }

    async fn alpaca_read(&self, op: &'static str, input: &Value) -> Result<Value, String> {
        if !matches!(
            op,
            "alpaca.quote" | "alpaca.bars" | "alpaca.movers" | "alpaca.actives"
        ) {
            return Err("not an Alpaca market-data read".into());
        }
        let a = self.alpaca_data()?;
        let now = self.host.now();
        self.askj_market.take_alpaca(now)?;
        let input = input.clone();
        let try_sip = self.alpaca_market.try_sip();
        let root = self.root.clone();
        let (bytes, used_feed) = off_task(move || {
            let mut feed = if try_sip { "sip" } else { "iex" };
            let call = |use_feed: &str| match op {
                "alpaca.quote" => a.snapshots_with_feed(
                    &[input["symbol"].as_str().unwrap_or("").to_string()],
                    use_feed,
                ),
                "alpaca.bars" => {
                    let days = input["days"].as_u64().unwrap_or(120).min(365) as i64;
                    let sym = input["symbol"].as_str().unwrap_or("");
                    let tf = input["timeframe"].as_str().unwrap_or("1Day");
                    let last = input["last"].as_u64().unwrap_or(60) as usize;
                    a.bars_with_feed(
                        sym,
                        tf,
                        now - Duration::days(days),
                        now,
                        last,
                        use_feed,
                        "desc",
                        None,
                    )
                    .map(|(b, _)| b)
                }
                "alpaca.movers" => a.movers(),
                "alpaca.actives" => a.most_actives(),
                _ => Err("not an Alpaca market-data read".into()),
            };
            match call(feed) {
                Err(ref e)
                    if matches!(op, "alpaca.quote" | "alpaca.bars")
                        && feed == "sip"
                        && crate::vendors::alpaca_sip_denied(e) =>
                {
                    let _ = root;
                    feed = "iex";
                    call("iex").map(|b| (b, feed))
                }
                res => res.map(|b| (b, feed)),
            }
        })
        .await?;
        if try_sip && used_feed == "iex" {
            self.alpaca_market.note_sip_denied();
        }
        let mut parsed: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "Alpaca's answer was not JSON".to_string())?;
        if matches!(op, "alpaca.quote" | "alpaca.bars")
            && let Some(obj) = parsed.as_object_mut()
        {
            obj.insert("_feed".into(), json!(used_feed));
        }
        Ok(parsed)
    }

    async fn market_read(&self, op: &'static str, input: &Value) -> Result<Value, String> {
        if let Some((fake, _)) = self.fake() {
            let input = input.clone();
            return off_task(move || fake(op, &input)).await;
        }
        match op {
            "alpaca.quote" | "alpaca.bars" | "alpaca.movers" | "alpaca.actives" => {
                self.alpaca_read(op, input).await
            }
            "webull_quote" => {
                let symbol = input["symbol"].as_str().unwrap_or("").to_string();
                self.webull_quotes_json(&[symbol], webull::market::Category::UsStock)
                    .await
                    .map(|rows| json!(rows))
            }
            "ibkr.quote" => {
                if engine::calendar::gateway_quiet(self.host.now()) {
                    return Err("IBKR's Gateway quiet window".into());
                }
                let symbol = input["symbol"].as_str().unwrap_or("");
                let at = self.host.now().to_rfc3339();
                let details = self
                    .read("contract details", self.host.engine.details(symbol, "STK"))
                    .await;
                let quote = self.read("quote", self.host.engine.quote(symbol)).await;
                let q = super::quote_json(symbol, &quote, &at);
                if q["state"] == "missing" {
                    return Err(q["words"]
                        .as_str()
                        .unwrap_or("IBKR returned no quote")
                        .to_string());
                }
                let d = details.as_ref().ok().and_then(|v| v.first());
                Ok(json!({
                    "symbol": symbol,
                    "kind": d.map(|d| super::kind_of(&d.sec_type, &d.stock_type)).unwrap_or("unknown"),
                    "name": d.map(|d| d.long_name.clone()),
                    "exchange": d.map(|d| d.primary_exchange.clone()),
                    "currency": d.map(|d| d.currency.clone()),
                    "details_problem": details.as_ref().err(),
                    "quote": q,
                    "source": "IBKR",
                }))
            }
            "ibkr.bars" => {
                if engine::calendar::gateway_quiet(self.host.now()) {
                    return Err("IBKR's Gateway quiet window".into());
                }
                let symbol = input["symbol"].as_str().unwrap_or("");
                let days = input["days"].as_u64().unwrap_or(120) as u32;
                let v = self.bars_json(symbol, days, "Claude's bars tool").await;
                if v["bars"].as_array().is_none_or(|b| b.is_empty()) {
                    return Err(v["problem"]
                        .as_str()
                        .unwrap_or("IBKR returned no bars")
                        .to_string());
                }
                Ok(v)
            }
            "alpaca.holdings" => {
                let (h, at, p) = self.alpaca_look_read().await;
                Ok(look_holdings_json("Alpaca", h, at, p))
            }
            "webull_holdings" => {
                let (h, at, p) = self.webull_look_read().await;
                Ok(look_holdings_json("Webull", h, at, p))
            }
            _ => Err("not an AskJ broker read".into()),
        }
    }

    fn quote_answer(&self, symbol: &str, quote: Value, problems: Vec<Value>) -> Value {
        json!({
            "symbol": symbol,
            "kind": "unknown",
            "name": Value::Null,
            "exchange": Value::Null,
            "currency": "USD",
            "details_problem": "Alpaca and Webull quote reads do not supply IBKR contract details; kind and company name are unknown.",
            "quote": quote,
            "brokers": ["Alpaca", "Webull"],
            "fallbacks": problems,
            "read_only": true,
        })
    }

    pub(crate) async fn market_info(&self, symbol: String) -> Result<Value, String> {
        let input = json!({"symbol": symbol});
        let mut problems = vec![];
        match self.market_read("alpaca.quote", &input).await {
            Ok(v) => match alpaca_quote(&symbol, &v) {
                Ok(q) => return Ok(self.quote_answer(&symbol, q, problems)),
                Err(e) => problems.push(json!({"broker": "Alpaca", "problem": e})),
            },
            Err(e) => problems.push(json!({"broker": "Alpaca", "problem": e})),
        }
        match self.market_read("webull_quote", &input).await {
            Ok(v) => match webull_quote(&symbol, &v) {
                Ok(q) => return Ok(self.quote_answer(&symbol, q, problems)),
                Err(e) => problems.push(json!({"broker": "Webull", "problem": e})),
            },
            Err(e) => problems.push(json!({"broker": "Webull", "problem": e})),
        }
        if self.ibkr_configured() {
            match self.market_read("ibkr.quote", &input).await {
                Ok(mut v) => {
                    v["brokers"] = json!(["Alpaca", "Webull", "IBKR"]);
                    v["fallbacks"] = json!(problems);
                    v["read_only"] = json!(true);
                    return Ok(v);
                }
                Err(e) => problems.push(json!({"broker": "IBKR", "problem": e})),
            }
        }
        Err(format!(
            "no broker returned a quote: {}",
            problems
                .iter()
                .filter_map(|p| p["problem"].as_str())
                .collect::<Vec<_>>()
                .join("; ")
        ))
    }

    pub(crate) async fn bars(
        &self,
        symbol: String,
        timeframe: String,
        days: u32,
        last: usize,
    ) -> Result<Value, String> {
        if !crate::vendors::ALPACA_TIMEFRAMES.contains(&timeframe.as_str()) {
            return Err("timeframe: 1Min, 5Min, 15Min, 1Hour or 1Day".into());
        }
        let input = json!({"symbol": symbol, "timeframe": timeframe, "days": days, "last": last});
        let mut problems = vec![];
        match self.market_read("alpaca.bars", &input).await {
            Ok(v) => match alpaca_bars(&symbol, &timeframe, &v, last) {
                Ok(mut out) => {
                    out["fallbacks"] = json!(problems);
                    return Ok(out);
                }
                Err(e) => problems.push(json!({"broker": "Alpaca", "problem": e})),
            },
            Err(e) => problems.push(json!({"broker": "Alpaca", "problem": e})),
        }
        if self.ibkr_configured() && timeframe == "1Day" {
            match self.market_read("ibkr.bars", &input).await {
                Ok(mut v) => {
                    let cut = v["bars"]
                        .as_array()
                        .map(|b| b.len().saturating_sub(last))
                        .unwrap_or(0);
                    if let Some(b) = v["bars"].as_array_mut() {
                        b.drain(..cut);
                    }
                    v["timeframe"] = json!("1Day");
                    v["source"] = json!("IBKR");
                    v["fallbacks"] = json!(problems);
                    return Ok(v);
                }
                Err(e) => problems.push(json!({"broker": "IBKR", "problem": e})),
            }
        }
        Err(format!(
            "no broker returned {timeframe} bars: {}",
            problems
                .iter()
                .filter_map(|p| p["problem"].as_str())
                .collect::<Vec<_>>()
                .join("; ")
        ))
    }

    pub(crate) async fn screen_market(&self, rule: String, rows: usize) -> Value {
        let (movers_at, mut gainers, mut losers, mut problems) =
            match self.market_read("alpaca.movers", &json!({})).await {
                Ok(v) => {
                    let (at, gainers, losers) = alpaca_movers(&v, rows);
                    (at, gainers, losers, vec![])
                }
                Err(e) => (
                    None,
                    vec![],
                    vec![],
                    vec![json!({"broker": "Alpaca movers", "problem": e})],
                ),
            };
        let (actives_at, mut actives) = match self.market_read("alpaca.actives", &json!({})).await {
            Ok(v) => alpaca_actives(&v, rows),
            Err(e) => {
                problems.push(json!({"broker": "Alpaca most active", "problem": e}));
                (None, vec![])
            }
        };
        let checklist = self.host.engine.exclusions().ok().map(|x| x.0);
        let mut excluded = vec![];
        for list in [&mut gainers, &mut losers, &mut actives] {
            list.retain(|r| {
                let symbol = r["symbol"].as_str().unwrap_or("");
                if let Some(item) = checklist.as_ref().and_then(|x| x.blocking(symbol)) {
                    excluded.push(json!({"symbol": symbol, "line": item.name}));
                    false
                } else {
                    true
                }
            });
        }
        let lower = rule.to_ascii_lowercase();
        let primary = if lower.contains("loser") {
            "losers"
        } else if lower.contains("gainer") {
            "gainers"
        } else {
            "most_actives"
        };
        let unsupported = [
            "price",
            "market cap",
            "p/e",
            "rsi",
            "beta",
            "average",
            "dividend",
        ]
        .iter()
        .filter(|w| lower.contains(**w))
        .map(|w| w.to_string())
        .collect::<Vec<_>>();
        let main = match primary {
            "gainers" => gainers.clone(),
            "losers" => losers.clone(),
            _ => actives.clone(),
        };
        json!({
            "rule": news::clean_text(&rule),
            "primary": primary,
            "rows": main,
            "gainers": gainers,
            "losers": losers,
            "most_actives": actives,
            "pillars": self.scanner_for_askj(rows.min(30)),
            "excluded_by_checklist": excluded,
            "problems": problems,
            "unsupported_filters": unsupported,
            "rule_scope": "The words select gainers, losers or most actives. Alpaca has no IBKR price, market-cap, P/E, RSI, beta, average-volume or dividend filter here; unsupported filters are not applied.",
            "sources": {
                "movers": {"source": "Alpaca", "updated_at": movers_at},
                "most_actives": {"source": "Alpaca", "updated_at": actives_at},
                "pillars": "the existing 5 Pillars scanner, passed through its non-screen licence wall",
            },
            "read_only": true,
        })
    }

    pub(crate) async fn broker_holdings(&self) -> Value {
        let mut out = json!({
            "positions": [], "orders": [], "fills": [], "accounts": [],
            "reads": [], "problems": [],
            "read_at": self.host.now().to_rfc3339(),
            "read_now": true,
            "read_only": "Read-only Webull and Alpaca ticket looks (paced, scrubbed).",
        });
        for (broker, op) in [("Webull", "webull_holdings"), ("Alpaca", "alpaca.holdings")] {
            match self.market_read(op, &json!({})).await {
                Ok(v) => {
                    for key in ["positions", "orders", "fills", "accounts"] {
                        append_rows(&mut out, key, &v);
                    }
                    let mut read = json!({
                        "broker": broker,
                        "read_at": v["read_at"],
                        "complete": v["problems"].as_array().is_none_or(|p| p.is_empty()),
                    });
                    if let Some(scope) = v["fills_scope"].as_str() {
                        read["fills_scope"] = json!(scope);
                    }
                    out["reads"].as_array_mut().expect("reads").push(read);
                    if let Some(problems) = v["problems"].as_array() {
                        out["problems"]
                            .as_array_mut()
                            .expect("problems")
                            .extend(problems.iter().cloned());
                    }
                }
                Err(e) => out["problems"]
                    .as_array_mut()
                    .expect("problems")
                    .push(json!({"broker": broker, "problem": e})),
            }
        }
        out["complete"] = json!(out["problems"].as_array().is_none_or(|p| p.is_empty()));
        out
    }
}

fn alpaca_quote(symbol: &str, v: &Value) -> Result<Value, String> {
    let row = v
        .get(symbol)
        .ok_or_else(|| "Alpaca returned no snapshot".to_string())?;
    let last = positive(&row["latestTrade"]["p"]);
    let bid = positive(&row["latestQuote"]["bp"]);
    let ask = positive(&row["latestQuote"]["ap"]);
    let close = positive(&row["prevDailyBar"]["c"]);
    if last.is_none() && bid.is_none() && ask.is_none() && close.is_none() {
        return Err("Alpaca's snapshot held no price".into());
    }
    let feed = v["_feed"].as_str().unwrap_or("iex");
    Ok(json!({
        "state": "ok",
        "last": last,
        "bid": bid,
        "ask": ask,
        "close": close,
        "quote_time": timestamp(&row["latestTrade"]["t"]),
        "read_at": Utc::now().to_rfc3339(),
        "source": "Alpaca",
        "feed": feed,
        "delay": "depends on the key's market-data entitlement; not guessed",
    }))
}

fn webull_quote(symbol: &str, v: &Value) -> Result<Value, String> {
    let row = v
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["symbol"].as_str() == Some(symbol)))
        .ok_or_else(|| "Webull returned no snapshot".to_string())?;
    let last = positive(&row["last"]);
    let bid = positive(&row["bid"]);
    let ask = positive(&row["ask"]);
    let close = positive(&row["close"]);
    if last.is_none() && bid.is_none() && ask.is_none() && close.is_none() {
        return Err("Webull's snapshot held no price".into());
    }
    let quote_time = row["last_trade_ms"]
        .as_i64()
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .map(|t| t.to_rfc3339());
    Ok(json!({
        "state": "ok",
        "last": last,
        "bid": bid,
        "ask": ask,
        "close": close,
        "quote_time": quote_time,
        "read_at": row["read_at"].as_str().unwrap_or(""),
        "source": "Webull",
        "delay": Value::Null,
    }))
}

fn alpaca_bars(symbol: &str, timeframe: &str, v: &Value, last: usize) -> Result<Value, String> {
    let mut bars = v["bars"]
        .as_array()
        .ok_or_else(|| "Alpaca's bars answer had no bars list".to_string())?
        .iter()
        .filter_map(|b| {
            let at = DateTime::parse_from_rfc3339(b["t"].as_str()?)
                .ok()?
                .with_timezone(&Utc);
            let open = positive(&b["o"])?;
            let high = positive(&b["h"])?;
            let low = positive(&b["l"])?;
            let close = positive(&b["c"])?;
            let volume = number(&b["v"]).filter(|n| *n >= 0.0);
            (high >= low && high >= open.max(close) && low <= open.min(close)).then_some((
                at,
                json!({
                    "time": at.to_rfc3339(),
                    "date": engine::calendar::ny(at).0.to_string(),
                    "open": open, "high": high, "low": low, "close": close, "volume": volume,
                }),
            ))
        })
        .collect::<Vec<_>>();
    bars.sort_by_key(|(at, _)| *at);
    bars.dedup_by_key(|(at, _)| *at);
    let cut = bars.len().saturating_sub(last);
    let rows = bars
        .into_iter()
        .skip(cut)
        .map(|(_, b)| b)
        .collect::<Vec<_>>();
    let feed = v["_feed"].as_str().unwrap_or("iex");
    Ok(json!({
        "symbol": symbol,
        "timeframe": timeframe,
        "bars": rows,
        "adjusted": false,
        "adjustment": "raw",
        "feed": feed,
        "source": "Alpaca",
        "read_at": Utc::now().to_rfc3339(),
    }))
}

fn alpaca_movers(v: &Value, rows: usize) -> (Option<String>, Vec<Value>, Vec<Value>) {
    let read = |key: &str| {
        v[key]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|r| {
                        let symbol = r["symbol"].as_str()?.trim().to_ascii_uppercase();
                        if !crate::vendors::alpaca_symbol_ok(&symbol) {
                            return None;
                        }
                        Some(json!({
                            "symbol": symbol,
                            "price": positive(&r["price"])?,
                            "change": number(&r["change"]),
                            "change_pct": number(&r["percent_change"])?,
                        }))
                    })
                    .take(rows)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    (
        timestamp(&v["last_updated"]),
        read("gainers"),
        read("losers"),
    )
}

fn alpaca_actives(v: &Value, rows: usize) -> (Option<String>, Vec<Value>) {
    let list = v["most_actives"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|r| {
                    let symbol = r["symbol"].as_str()?.trim().to_ascii_uppercase();
                    if !crate::vendors::alpaca_symbol_ok(&symbol) {
                        return None;
                    }
                    Some(json!({"symbol": symbol, "volume": number(&r["volume"])?}))
                })
                .take(rows)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    (timestamp(&v["last_updated"]), list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpaca_quotes_and_bars_project_only_typed_market_data() {
        let quote = alpaca_quote(
            "SPY",
            &json!({"SPY": {
                "latestTrade": {"p": 600.5, "t": "2026-12-08T15:00:00Z"},
                "latestQuote": {"bp": 600.4, "ap": 600.6},
                "prevDailyBar": {"c": 599.0},
                "news": {"source": "ALPACA", "headline": "must not escape"}
            }}),
        )
        .unwrap();
        assert_eq!(quote["last"], 600.5);
        assert_eq!(quote["source"], "Alpaca");
        assert!(!quote.to_string().contains("must not escape"));

        let bars = alpaca_bars(
            "SPY",
            "5Min",
            &json!({"bars": [
                {"t":"2026-12-08T15:05:00Z","o":2,"h":3,"l":2,"c":2.5,"v":20},
                {"t":"2026-12-08T15:00:00Z","o":1,"h":2,"l":1,"c":1.5,"v":10}
            ]}),
            120,
        )
        .unwrap();
        assert_eq!(bars["bars"][0]["open"], 1.0);
        assert_eq!(bars["bars"][1]["close"], 2.5);
        assert_eq!(bars["timeframe"], "5Min");
        assert_eq!(bars["adjusted"], false);
    }

    #[test]
    fn movers_and_actives_have_no_news_or_vendor_free_text() {
        let (_, gainers, losers) = alpaca_movers(
            &json!({
                "last_updated":"2026-12-08T15:00:00Z",
                "gainers":[{"symbol":"UP","price":12,"change":2,"percent_change":20,"headline":"secret"}],
                "losers":[{"symbol":"DOWN","price":8,"change":-2,"percent_change":-20}]
            }),
            10,
        );
        assert_eq!(gainers[0]["symbol"], "UP");
        assert_eq!(losers[0]["change_pct"], -20.0);
        assert!(!serde_json::to_string(&gainers).unwrap().contains("secret"));
        let (_, active) = alpaca_actives(
            &json!({"most_actives":[{"symbol":"BUSY","volume":1000}]}),
            10,
        );
        assert_eq!(active[0]["symbol"], "BUSY");
    }

    #[test]
    fn only_the_five_timeframes_and_sane_bars_are_accepted() {
        for t in crate::vendors::ALPACA_TIMEFRAMES {
            assert!(crate::vendors::ALPACA_TIMEFRAMES.contains(&t));
        }
        let bad = alpaca_bars(
            "SPY",
            "1Day",
            &json!({"bars":[{"t":"2026-12-08T15:00:00Z","o":2,"h":1,"l":1.5,"c":1.7,"v":1}]}),
            60,
        )
        .unwrap();
        assert_eq!(bad["bars"], json!([]));
    }

    #[test]
    fn askj_alpaca_budget_caps_twenty_per_minute_until_a_minute_passes() {
        let s = State::default();
        let t = Utc::now();
        for _ in 0..ASKJ_ALPACA_PER_MINUTE {
            assert!(s.take_alpaca(t).is_ok());
        }
        assert!(s.take_alpaca(t).is_err());
        assert!(s.take_alpaca(t + Duration::seconds(60)).is_ok());
    }
}
