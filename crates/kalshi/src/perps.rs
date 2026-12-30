use serde_json::{Value, json};

use super::{Client, Fail, Method, Result, Site, count};

pub(crate) const NOT_ENABLED: &str = "margin_not_enabled";

pub(crate) fn says_not_enabled(body_text: &str) -> bool {
    body_text
        .to_ascii_lowercase()
        .contains("not enabled for margin")
}

pub fn not_on(site: Site) -> String {
    format!(
        "Perps are not turned on for this Kalshi account ({})",
        site.word()
    )
}

fn usd(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => s.trim().parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn quote(m: &Value, price: &str, size: &str) -> Option<f64> {
    let p = usd(&m[price])?;
    let empty = !m[size].is_null() && count(&m[size]) <= 0.0;
    (p > 0.0 && p < 1e12 && !empty).then_some(p)
}

fn when(secs: &Value) -> Value {
    secs.as_i64()
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .map(|t| json!(t.to_rfc3339()))
        .unwrap_or(Value::Null)
}

fn market(m: &Value) -> Option<Value> {
    let ticker = m["ticker"].as_str()?;
    let active = m["status"] == "active";
    let open = match m["schedule"]["is_open"].as_bool() {
        Some(o) => active && o,
        None => active,
    };
    let title = m["title"].as_str().map(str::trim).filter(|t| !t.is_empty());
    let under = m["underlying_ticker"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let name = match (title, under) {
        (Some(t), Some(u)) => format!("{t} · {u} perpetual"),
        (Some(t), None) => format!("{t} perpetual"),
        (None, Some(u)) => format!("{u} perpetual"),
        (None, None) => ticker.to_string(),
    };
    let lev = m["leverage_estimate"].as_f64();
    let is_mock = title.is_some_and(|t| t.to_ascii_lowercase().contains("mock"))
        || ticker.to_ascii_lowercase().contains("mock")
        || lev.is_some_and(|l| l <= 0.0);
    Some(json!({
        "ticker": ticker,
        "name": name,
        "named": title.is_some() || under.is_some(),
        "underlying": under,
        "mock": is_mock,
        "reference_price": usd(&m["reference_price"]["price"]),
        "settlement_mark": usd(&m["settlement_mark_price"]["price"]),
        "bid_size": m["bid_size_fp"].as_str().map(|_| count(&m["bid_size_fp"])),
        "ask_size": m["ask_size_fp"].as_str().map(|_| count(&m["ask_size_fp"])),
        "title": m["title"].as_str().unwrap_or(ticker),
        "status": m["status"],
        "open": open,
        "next_open": when(&m["schedule"]["next_open_ts"]),
        "price": usd(&m["price"]),
        "bid": quote(m, "bid", "bid_size_fp"),
        "ask": quote(m, "ask", "ask_size_fp"),
        "leverage": m["leverage_estimate"].as_f64(),
        "contract_size": usd(&m["contract_size"]),
        "underlying_multiplier": usd(&m["underlying_multiplier"]),
        "funding_cap": m["funding_cap"],
        "funding_deadband": m["funding_deadband"],
        "funding_unit": m["funding_limit_unit"],
        "liquidation_mark": usd(&m["liquidation_mark_price"]["price"]),
        "volume_24h_usd": usd(&m["volume_24h_notional_value_dollars"]),
        "next_close": when(&m["schedule"]["next_close_ts"]),
        "open_interest": usd(&m["open_interest"]),
        "open_interest_usd": usd(&m["open_interest_notional_value_dollars"]),
    }))
}

pub const BOOK_LEVELS: usize = 10;

/// Levels of `[dollars, count]`, best first: bids high to low, asks low to high.
pub fn perp_levels(b: &Value) -> Value {
    let side = |k: &str, high_first: bool| -> Vec<Value> {
        let mut rows: Vec<(f64, f64)> = super::list(b, k)
            .iter()
            .filter_map(|l| Some((usd(l.get(0)?)?, count(l.get(1)?))))
            .filter(|(p, n)| *p > 0.0 && *n > 0.0)
            .collect();
        rows.sort_by(|a, b| {
            if high_first {
                b.0.total_cmp(&a.0)
            } else {
                a.0.total_cmp(&b.0)
            }
        });
        rows.into_iter()
            .take(BOOK_LEVELS)
            .map(|(p, n)| json!({"price": p, "size": n}))
            .collect()
    };
    json!({"bids": side("bids", true), "asks": side("asks", false)})
}

pub fn funding_rows(v: &Value, ticker: &str) -> Vec<Value> {
    let mut out: Vec<Value> = super::list(v, "funding_rates")
        .iter()
        .filter(|r| r["market_ticker"].as_str().is_none_or(|t| t == ticker))
        .filter_map(|r| {
            Some(json!({
                "at": r["funding_time"].as_str()?,
                "rate": r["funding_rate"].as_f64()?,
                "mark": usd(&r["mark_price"]),
            }))
        })
        .collect();
    out.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
    out
}

impl Client {
    fn margin(&self, path: &str) -> Result<Option<Value>> {
        match self.send(Method::Get, path, None) {
            Ok(v) => Ok(Some(v)),
            Err(Fail::No {
                status: 403, code, ..
            }) if code == NOT_ENABLED => Ok(None),
            Err(f) => Err(f.words()),
        }
    }

    pub fn perp_markets(&self) -> Result<Vec<Value>> {
        let v = self
            .margin("/margin/markets?status=active")?
            .ok_or_else(|| not_on(self.site()))?;
        let mut out: Vec<Value> = super::list(&v, "markets")
            .iter()
            .filter_map(market)
            .collect();
        out.sort_by(|a, b| {
            let v = |x: &Value| x["volume_24h_usd"].as_f64().unwrap_or(0.0);
            v(b).total_cmp(&v(a))
        });
        Ok(out)
    }

    fn perp_funding(&self, ticker: &str) -> Value {
        if !super::market::ticker_ok(ticker) {
            return Value::Null;
        }
        match self.margin(&format!("/margin/funding_rates/estimate?ticker={ticker}")) {
            Ok(Some(v)) if v["funding_rate"].is_number() => {
                json!({"rate": v["funding_rate"], "next": v["next_funding_time"]})
            }
            _ => Value::Null,
        }
    }

    pub fn perp_market(&self, ticker: &str) -> Result<Value> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let v = self
            .margin(&format!("/margin/markets/{ticker}"))?
            .ok_or_else(|| not_on(self.site()))?;
        let mut m =
            market(&v["market"]).ok_or_else(|| format!("Kalshi has no perps market {ticker}"))?;
        m["funding"] = self.perp_funding(ticker);
        Ok(m)
    }

    pub fn perp_history(&self, ticker: &str, r: super::chart::Range) -> Result<Value> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let now = chrono::Utc::now().timestamp();
        let v = self
            .margin(&format!(
                "/margin/markets/{ticker}/candlesticks?start_ts={}&end_ts={now}&period_interval={}",
                now - r.secs(),
                r.period()
            ))?
            .ok_or_else(|| not_on(self.site()))?;
        Ok(
            json!({"ticker": ticker, "range": r.word(), "basis": "last trade", "candles": super::chart::perp_candles(&v)}),
        )
    }

    /// The perp's book, best ten a side, best first, in dollars.
    pub fn perp_book(&self, ticker: &str) -> Result<Value> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let v = self
            .margin(&format!("/margin/markets/{ticker}/orderbook"))?
            .ok_or_else(|| not_on(self.site()))?;
        Ok(perp_levels(&v["orderbook"]))
    }

    pub fn perp_trades(&self, ticker: &str) -> Result<Vec<Value>> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let n = super::chart::TRADES_SHOWN;
        let v = self
            .margin(&format!("/margin/trades?ticker={ticker}&limit={n}"))?
            .ok_or_else(|| not_on(self.site()))?;
        Ok(super::chart::trades_of(&v, true, n))
    }

    /// Funding paid over the last week, newest first.
    pub fn perp_funding_history(&self, ticker: &str) -> Result<Vec<Value>> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        let now = chrono::Utc::now().timestamp();
        let v = self
            .margin(&format!(
                "/margin/funding_rates/historical?ticker={ticker}&start_ts={}&end_ts={now}",
                now - 7 * 86_400
            ))?
            .ok_or_else(|| not_on(self.site()))?;
        Ok(funding_rows(&v, ticker))
    }

    pub fn perp_balances(&self) -> Result<Option<Value>> {
        let Some(v) = self.margin("/margin/balance?compute_available_balance=true")? else {
            return Ok(None);
        };
        let subs: Vec<Value> = super::list(&v, "subaccount_balances")
            .iter()
            .map(|b| {
                json!({
                    "subaccount": b["subaccount"],
                    "kind": b["subaccount_type"],
                    "equity": usd(&b["account_equity"]),
                    "available": usd(&b["available_balance"]),
                    "initial_margin": usd(&b["initial_margin"]),
                    "maintenance_margin": usd(&b["maintenance_margin"]),
                    "position_value": usd(&b["position_value"]),
                    "resting_orders_margin": usd(&b["resting_orders_margin"]),
                })
            })
            .collect();
        Ok(Some(
            json!({"settled_funds": usd(&v["settled_funds"]), "subaccounts": subs}),
        ))
    }

    pub fn perp_positions(&self) -> Result<Option<Vec<Value>>> {
        let Some(v) = self.margin("/margin/positions")? else {
            return Ok(None);
        };
        let rows = super::list(&v, "positions");
        let risk = if rows.is_empty() {
            None
        } else {
            self.margin("/margin/risk")?
        };
        let risk = risk.as_ref().map(|r| super::list(r, "positions"));
        Ok(Some(
            rows.iter()
                .filter(|p| count(&p["position"]) != 0.0)
                .map(|p| {
                    let r = risk.and_then(|r| {
                        r.iter().find(|x| {
                            x["market_ticker"] == p["market_ticker"]
                                && x["subaccount"] == p["subaccount"]
                        })
                    });
                    let of = |k: &str| r.and_then(|r| usd(&r[k]));
                    json!({
                        "ticker": p["market_ticker"],
                        "subaccount": p["subaccount"],
                        "kind": p["subaccount_type"],
                        "position": count(&p["position"]),
                        "entry": usd(&p["entry_price"]),
                        "unrealized": usd(&p["unrealized_pnl"]),
                        "margin_used": usd(&p["margin_used"]),
                        "mark": of("mark_price"),
                        "liquidation": of("estimated_liquidation_price"),
                        "leverage": of("position_leverage"),
                    })
                })
                .collect(),
        ))
    }
}

const SHOWN: usize = 100;
const FUNDED: usize = 16;

pub fn view(c: &Client) -> Result<Value> {
    let site = c.site();
    let all = c.perp_markets()?;
    let balances = c.perp_balances()?;
    let positions = c.perp_positions()?;
    let held: Vec<String> = positions
        .iter()
        .flatten()
        .filter_map(|p| p["ticker"].as_str().map(str::to_string))
        .collect();
    let total = all.len();
    let mut markets: Vec<Value> = all
        .into_iter()
        .enumerate()
        .filter(|(i, m)| *i < SHOWN || held.iter().any(|t| m["ticker"] == t.as_str()))
        .map(|x| x.1)
        .collect();
    for (i, m) in markets.iter_mut().enumerate() {
        let ticker = m["ticker"].as_str().unwrap_or("").to_string();
        if i < FUNDED || held.contains(&ticker) {
            m["funding"] = c.perp_funding(&ticker);
        }
    }
    let src = |what: &str| format!("Kalshi {} site, {what}", site.word());
    Ok(json!({
        "site": site.dir(),
        "enabled": balances.is_some(),
        "not_on": balances.is_none().then(|| not_on(site)),
        "markets": markets,
        "markets_total": total,
        "markets_src": src("GET /margin/markets (funding from /margin/funding_rates/estimate)"),
        "balances": balances,
        "balances_src": src("GET /margin/balance"),
        "positions": positions,
        "positions_src": src("GET /margin/positions; mark and liquidation price from /margin/risk"),
        "read_at": chrono::Utc::now().to_rfc3339(),
    }))
}

pub fn prices(c: &Client) -> Result<Value> {
    Ok(json!({
        "site": c.site().dir(),
        "markets": c.perp_markets()?,
        "read_at": chrono::Utc::now().to_rfc3339(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;
    use crate::save_key;

    fn ed_pem() -> String {
        use ed25519_dalek::pkcs8::EncodePrivateKey as _;
        ed25519_dalek::SigningKey::from_bytes(&[7; 32])
            .to_pkcs8_pem(Default::default())
            .unwrap()
            .to_string()
    }

    fn world() -> (tempfile::TempDir, Fake, Client) {
        let d = tempfile::tempdir().unwrap();
        save_key(
            d.path(),
            Site::Demo,
            "0b5d3c1e-1111-4222-8333-444455556666",
            &ed_pem(),
        )
        .unwrap();
        let fake = Fake::start();
        fake.state.lock().unwrap().margin_markets = vec![
            json!({"ticker": "KXBTCPERP", "title": "Bitcoin", "status": "active", "price": "1.234500",
                "bid": "1.2300", "bid_size_fp": "5.00", "ask": "1.2400", "ask_size_fp": "3.00",
                "leverage_estimate": 10.0, "funding_cap": 0.75, "funding_deadband": 0.05, "funding_limit_unit": "percentage",
                "liquidation_mark_price": {"price": "1.2350", "ts_ms": 1}, "schedule": null,
                "volume_24h_notional_value_dollars": "5000.00"}),
            json!({"ticker": "KXGOLDPERP", "title": "Gold", "status": "active", "price": "40.0000",
                "bid": "0.0000", "bid_size_fp": "0.00", "ask": "922337203685477.5807", "ask_size_fp": "0.00",
                "leverage_estimate": 5.0, "schedule": {"is_open": false, "next_open_ts": 1796100000, "next_close_ts": null},
                "volume_24h_notional_value_dollars": "90000.00"}),
        ];
        let c = Client::fake(d.path(), Site::Demo, &fake.base);
        (d, fake, c)
    }

    #[test]
    fn the_perps_tab_reads_markets_balances_and_positions_with_liquidation_price() {
        let (_d, fake, c) = world();
        {
            let mut f = fake.state.lock().unwrap();
            f.margin_balances = vec![
                json!({"subaccount": 64, "subaccount_type": "isolated", "account_equity": "120.500000",
                "available_balance": "80.0000", "initial_margin": "30.0000", "maintenance_margin": "15.0000",
                "position_value": "300.0000", "resting_orders_margin": "0.0000"}),
            ];
            f.margin_positions = vec![
                json!({"subaccount": 64, "subaccount_type": "isolated", "market_ticker": "KXBTCPERP",
                "position": "-3.00", "entry_price": "1.3000", "unrealized_pnl": "0.1950", "fees": "0.0100",
                "margin_used": "15.0000", "is_portfolio": false}),
            ];
            f.margin_risk = vec![
                json!({"subaccount": 64, "subaccount_type": "isolated", "market_ticker": "KXBTCPERP",
                "position": "-3.00", "mark_price": "1.2350", "position_notional": "3.7050", "is_portfolio": false,
                "estimated_liquidation_price": "1.9000"}),
            ];
        }
        let v = view(&c).unwrap();
        assert_eq!(v["enabled"], true, "{v}");
        let m = &v["markets"];
        assert_eq!(m[0]["ticker"], "KXGOLDPERP");
        assert_eq!(
            (&m[0]["open"], &m[0]["bid"], &m[0]["ask"]),
            (&json!(false), &Value::Null, &Value::Null)
        );
        assert!(m[0]["next_open"].is_string());
        assert_eq!(
            (
                m[1]["price"].as_f64(),
                m[1]["bid"].as_f64(),
                m[1]["ask"].as_f64(),
                m[1]["leverage"].as_f64(),
                m[1]["open"].as_bool(),
                m[1]["funding"]["rate"].as_f64()
            ),
            (
                Some(1.2345),
                Some(1.23),
                Some(1.24),
                Some(10.0),
                Some(true),
                Some(0.0001)
            )
        );
        let b = &v["balances"];
        assert_eq!(b["settled_funds"].as_f64(), Some(100.0));
        assert_eq!(
            (
                b["subaccounts"][0]["subaccount"].as_i64(),
                b["subaccounts"][0]["kind"].as_str(),
                b["subaccounts"][0]["equity"].as_f64(),
                b["subaccounts"][0]["available"].as_f64()
            ),
            (Some(64), Some("isolated"), Some(120.5), Some(80.0))
        );
        let p = &v["positions"][0];
        assert_eq!(
            (
                p["ticker"].as_str(),
                p["position"].as_f64(),
                p["entry"].as_f64(),
                p["mark"].as_f64(),
                p["liquidation"].as_f64()
            ),
            (
                Some("KXBTCPERP"),
                Some(-3.0),
                Some(1.3),
                Some(1.235),
                Some(1.9)
            )
        );
        assert!(fake.state.lock().unwrap().log.iter().all(|l| l.0 == "GET"));
    }

    #[test]
    fn an_account_without_margin_is_said_in_one_line_and_the_key_is_not_marked() {
        let _one = crate::REFUSED_TESTS
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (d, fake, c) = world();
        fake.state.lock().unwrap().margin_off = true;
        let st = store::Store::open(&d.path().join("s.db")).unwrap();
        crate::mark_refusals(d.path(), &st);
        let v = view(&c).unwrap();
        assert_eq!(v["enabled"], false, "{v}");
        assert_eq!(
            v["not_on"],
            "Perps are not turned on for this Kalshi account (Demo)"
        );
        assert_eq!(v["markets"].as_array().unwrap().len(), 2);
        assert!(crate::mark_refusals(d.path(), &st).is_none());
        fake.state.lock().unwrap().margin_403 = Some("this key may not read margin".into());
        let e = view(&c).err().unwrap();
        assert_eq!(e, "Kalshi refused this key (403: permission_denied)");
        assert!(crate::mark_refusals(d.path(), &st).is_none());
    }

    #[test]
    fn market_forwards_contract_size_and_underlying_multiplier() {
        let parsed = market(&json!({
            "ticker": "KXETHPERP1",
            "title": ".01 ETH",
            "underlying_ticker": "ETHUSD_RTI",
            "status": "active",
            "price": "1.5634",
            "contract_size": "0.001000",
            "underlying_multiplier": "1.000000",
        }))
        .unwrap();
        assert_eq!(parsed["contract_size"].as_f64(), Some(0.001));
        assert_eq!(parsed["underlying_multiplier"].as_f64(), Some(1.0));

        let missing = market(&json!({
            "ticker": "KXLEGACY",
            "status": "active",
            "price": "1.0",
        }))
        .unwrap();
        assert!(missing["contract_size"].is_null());
        assert!(missing["underlying_multiplier"].is_null());
    }
}
