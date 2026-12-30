use std::collections::BTreeMap;

use serde_json::Value;

use super::{Client, Fail, Result, cents, count};

const PAGES: usize = 5;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Position {
    pub ticker: String,
    pub yes: f64,
    pub exposure_cents: f64,
    pub realized_cents: f64,
    pub fees_cents: f64,
}

impl Position {
    pub fn held(&self, yes: bool) -> f64 {
        if yes {
            self.yes.max(0.0)
        } else {
            (-self.yes).max(0.0)
        }
    }
    pub fn side(&self) -> &'static str {
        if self.yes >= 0.0 { "yes" } else { "no" }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Resting {
    pub order_id: String,
    pub client_order_id: String,
    pub ticker: String,
    pub book_side: String,
    pub yes_price_cents: f64,
    pub remaining: f64,
    pub filled: f64,
    pub created: String,
    pub seen: bool,
}

impl Resting {
    pub(crate) fn from_json(o: &Value) -> Option<Resting> {
        let book_side = if is_bid(o).unwrap_or(false) {
            "bid"
        } else {
            "ask"
        };
        Some(Resting {
            order_id: o["order_id"].as_str()?.to_string(),
            client_order_id: o["client_order_id"].as_str().unwrap_or("").to_string(),
            ticker: o["ticker"].as_str()?.to_string(),
            book_side: book_side.into(),
            yes_price_cents: cents(&o["yes_price_dollars"]).unwrap_or(0.0),
            remaining: count(&o["remaining_count_fp"]),
            filled: count(&o["fill_count_fp"]),
            created: o["created_time"].as_str().unwrap_or("").to_string(),
            seen: true,
        })
    }

    pub fn is_bid(&self) -> bool {
        self.book_side == "bid"
    }

    pub fn words_for(&self, held: Option<&Position>) -> String {
        let (side, yes, price) = if self.is_bid() {
            ("NO", false, 100.0 - self.yes_price_cents)
        } else {
            ("YES", true, self.yes_price_cents)
        };
        if held.is_some_and(|p| p.held(yes) >= self.remaining && self.remaining > 0.0) {
            return format!(
                "SELL {side} {} @ {}",
                self.remaining,
                super::cents_word(price)
            );
        }
        self.words()
    }

    pub fn words(&self) -> String {
        let (verb, side, price) = if self.is_bid() {
            ("BUY", "YES", self.yes_price_cents)
        } else {
            ("BUY", "NO", 100.0 - self.yes_price_cents)
        };
        format!(
            "{verb} {side} {} @ {}",
            self.remaining,
            super::cents_word(price)
        )
    }
}

fn is_bid(v: &Value) -> Option<bool> {
    let word = |k: &str| v[k].as_str().filter(|s| !s.is_empty());
    match word("book_side") {
        Some(s) => Some(s == "bid"),
        None => word("outcome_side")
            .or_else(|| word("side"))
            .map(|s| s == "yes"),
    }
}

pub fn status_of(order: &Value) -> Option<&'static str> {
    match order["status"].as_str()? {
        "resting" => Some("resting"),
        "executed" => Some("executed"),
        "canceled" => Some("canceled"),
        _ => None,
    }
}

impl Client {
    fn pages(&self, path: &str, key: &str) -> Result<(Vec<Value>, bool)> {
        let mut out = vec![];
        let mut cursor = String::new();
        let join = if path.contains('?') { '&' } else { '?' };
        for _ in 0..PAGES {
            let p = if cursor.is_empty() {
                path.to_string()
            } else {
                format!("{path}{join}cursor={cursor}")
            };
            let v = self.get(&p)?;
            out.extend(super::list(&v, key).iter().cloned());
            match v["cursor"].as_str() {
                Some(n)
                    if !n.is_empty()
                        && n.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "-_=".contains(c)) =>
                {
                    cursor = n.to_string()
                }
                _ => return Ok((out, false)),
            }
        }
        Ok((out, true))
    }

    pub fn open_positions(&self) -> Result<Vec<Position>> {
        let (rows, _) = self.pages(
            "/portfolio/positions?limit=1000&count_filter=position&settlement_status=unsettled",
            "market_positions",
        )?;
        Ok(rows
            .iter()
            .filter_map(|p| {
                let yes = count(&p["position_fp"]);
                (yes != 0.0).then(|| Position {
                    ticker: p["ticker"].as_str().unwrap_or("").to_string(),
                    yes,
                    exposure_cents: cents(&p["market_exposure_dollars"]).unwrap_or(0.0),
                    realized_cents: cents(&p["realized_pnl_dollars"]).unwrap_or(0.0),
                    fees_cents: cents(&p["fees_paid_dollars"]).unwrap_or(0.0),
                })
            })
            .collect())
    }

    pub fn resting(&self) -> Result<Vec<Resting>> {
        let (rows, _) = self.pages("/portfolio/orders?status=resting&limit=1000", "orders")?;
        Ok(rows.iter().filter_map(Resting::from_json).collect())
    }

    pub fn orders_since(&self, ticker: &str, min_ts: i64) -> Result<Vec<Value>> {
        if !super::market::ticker_ok(ticker) {
            return Err("that is not a Kalshi ticker".into());
        }
        Ok(self
            .pages(
                &format!("/portfolio/orders?ticker={ticker}&min_ts={min_ts}&limit=1000"),
                "orders",
            )?
            .0)
    }

    pub fn order(&self, order_id: &str) -> Result<Value> {
        self.order_read(order_id).map_err(|f| f.words())
    }

    pub(crate) fn order_read(&self, order_id: &str) -> std::result::Result<Value, Fail> {
        if order_id.is_empty()
            || !order_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(Fail::No {
                status: 0,
                code: "not_sent".into(),
                words: "that is not a Kalshi order id".into(),
            });
        }
        Ok(self.read(&format!("/portfolio/orders/{order_id}"))?["order"].clone())
    }

    pub fn transfer(&self, transfer_id: &str) -> Result<Value> {
        if transfer_id.is_empty()
            || !transfer_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err("that is not a Kalshi transfer id".into());
        }
        Ok(self.get(&format!(
            "/portfolio/intra_exchange_instance_transfers/{transfer_id}"
        ))?["transfer"]
            .clone())
    }

    pub fn transfers(&self) -> Result<Vec<Value>> {
        let v = self.get("/portfolio/intra_exchange_instance_transfers?limit=100")?;
        Ok(super::list(&v, "transfers").to_vec())
    }

    pub fn fills_since(&self, min_ts: i64) -> Result<Vec<Fill>> {
        Ok(self.fills_since_counted(min_ts)?.0)
    }

    pub fn fills_since_counted(&self, min_ts: i64) -> Result<(Vec<Fill>, usize)> {
        let (rows, _) = self.pages(
            &format!("/portfolio/fills?min_ts={min_ts}&limit=1000"),
            "fills",
        )?;
        let fills: Vec<Fill> = rows.iter().filter_map(Fill::from_json).collect();
        let unread = rows.len() - fills.len();
        Ok((fills, unread))
    }

    /// The contracts one order filled, by the fills listed for its market, and whether all of
    /// those came and could be read.
    pub(crate) fn filled_by(&self, ticker: &str, order_id: &str) -> Result<(f64, bool)> {
        let (rows, cut) = self.pages(
            &format!("/portfolio/fills?ticker={ticker}&limit=1000"),
            "fills",
        )?;
        let fills: Vec<Fill> = rows.iter().filter_map(Fill::from_json).collect();
        let own = fills.iter().filter(|f| f.order_id == order_id);
        Ok((
            own.map(|f| f.yes_count.abs()).sum(),
            !cut && fills.len() == rows.len(),
        ))
    }

    pub fn fills_of(&self, tickers: &[String]) -> Result<Vec<Fill>> {
        let mut out = vec![];
        for chunk in tickers.chunks(100) {
            let (rows, _) = self.pages(
                &format!("/portfolio/fills?ticker={}&limit=1000", chunk.join(",")),
                "fills",
            )?;
            out.extend(rows.iter().filter_map(Fill::from_json));
        }
        Ok(out)
    }

    pub fn money_history(&self) -> Result<Vec<serde_json::Value>> {
        let mut out = vec![];
        for (path, key, kind) in [
            ("/portfolio/deposits?limit=50", "deposits", "deposit"),
            (
                "/portfolio/withdrawals?limit=50",
                "withdrawals",
                "withdrawal",
            ),
        ] {
            let v = self.get(path)?;
            for r in super::list(&v, key) {
                out.push(serde_json::json!({
                    "kind": kind,
                    "status": r["status"],
                    "type": r["type"],
                    "amount_cents": r["amount_cents"],
                    "fee_cents": r["fee_cents"],
                    "created": r["created_ts"],
                }));
            }
        }
        out.sort_by(|a, b| b["created"].to_string().cmp(&a["created"].to_string()));
        Ok(out)
    }

    pub fn settlements_since(&self, min_ts: i64) -> Result<Vec<Settlement>> {
        let (rows, _) = self.pages(
            &format!("/portfolio/settlements?min_ts={min_ts}&limit=1000"),
            "settlements",
        )?;
        Ok(rows.iter().map(Settlement::from_json).collect())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub fill_id: String,
    pub order_id: String,
    pub ticker: String,
    pub yes_count: f64,
    pub yes_price_cents: f64,
    pub fee_cents: f64,
    pub at: chrono::DateTime<chrono::Utc>,
}

impl Fill {
    fn from_json(f: &Value) -> Option<Fill> {
        let n = count(&f["count_fp"]);
        let bid = is_bid(f)?;
        let at = f["created_time"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&chrono::Utc))
            .or_else(|| {
                f["ts"]
                    .as_i64()
                    .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
            })?;
        Some(Fill {
            fill_id: f["fill_id"]
                .as_str()
                .or_else(|| f["trade_id"].as_str())?
                .to_string(),
            order_id: f["order_id"].as_str().unwrap_or("").to_string(),
            ticker: f["ticker"]
                .as_str()
                .or_else(|| f["market_ticker"].as_str())?
                .to_string(),
            yes_count: if bid { n } else { -n },
            yes_price_cents: cents(&f["yes_price_dollars"]).unwrap_or(0.0),
            fee_cents: cents(&f["fee_cost"]).unwrap_or(0.0),
            at,
        })
    }

    pub fn words(&self) -> (&'static str, &'static str, f64) {
        if self.yes_count >= 0.0 {
            ("buy", "yes", self.yes_price_cents)
        } else {
            ("buy", "no", 100.0 - self.yes_price_cents)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settlement {
    pub ticker: String,
    pub revenue_cents: f64,
    pub cost_cents: f64,
    pub fee_cents: f64,
}

impl Settlement {
    fn from_json(s: &Value) -> Settlement {
        Settlement {
            ticker: s["ticker"].as_str().unwrap_or("").to_string(),
            revenue_cents: s["revenue"].as_f64().unwrap_or(0.0),
            cost_cents: cents(&s["yes_total_cost_dollars"]).unwrap_or(0.0)
                + cents(&s["no_total_cost_dollars"]).unwrap_or(0.0),
            fee_cents: cents(&s["fee_cost"]).unwrap_or(0.0),
        }
    }
}

pub fn realised(
    history: &[Fill],
    since: chrono::DateTime<chrono::Utc>,
    settlements: &[Settlement],
) -> f64 {
    let mut by: BTreeMap<&str, Vec<&Fill>> = BTreeMap::new();
    for f in history {
        by.entry(f.ticker.as_str()).or_default().push(f);
    }
    let mut total = 0.0;
    for fills in by.values_mut() {
        fills.sort_by_key(|f| f.at);
        let (mut pos, mut avg) = (0.0_f64, 0.0_f64);
        for f in fills.iter() {
            let q = f.yes_count;
            let p = f.yes_price_cents;
            let today = f.at >= since;
            if today {
                total -= f.fee_cents;
            }
            if pos == 0.0 || pos.signum() == q.signum() {
                let n = pos + q;
                avg = (avg * pos.abs() + p * q.abs()) / n.abs();
                pos = n;
                continue;
            }
            let closed = q.abs().min(pos.abs());
            if today {
                total += closed * (p - avg) * pos.signum();
            }
            let left = q.abs() - closed;
            pos += q.signum() * closed;
            if pos.abs() < 1e-9 {
                pos = 0.0;
                avg = 0.0;
            }
            if left > 0.0 {
                pos = q.signum() * left;
                avg = p;
            }
        }
    }
    for s in settlements {
        total += s.revenue_cents - s.cost_cents - s.fee_cents;
    }
    (total * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    fn f(ticker: &str, q: f64, p: f64, fee: f64, hour: u32) -> Fill {
        Fill {
            fill_id: format!("{ticker}{hour}{q}"),
            order_id: String::new(),
            ticker: ticker.into(),
            yes_count: q,
            yes_price_cents: p,
            fee_cents: fee,
            at: chrono::Utc
                .with_ymd_and_hms(2026, 11, 30, hour, 0, 0)
                .unwrap(),
        }
    }

    #[test]
    fn a_sale_today_realises_against_the_average_cost_and_fees_count() {
        let since = chrono::Utc.with_ymd_and_hms(2026, 11, 30, 5, 0, 0).unwrap();
        let h = [
            f("A", 10.0, 40.0, 2.0, 1),
            f("A", 10.0, 60.0, 1.0, 9),
            f("A", -5.0, 30.0, 2.0, 10),
        ];
        assert_eq!(realised(&h, since, &[]), -103.0);
        let h = [f("B", -4.0, 70.0, 0.0, 9), f("B", 4.0, 80.0, 0.0, 10)];
        assert_eq!(realised(&h, since, &[]), -40.0);
        assert_eq!(realised(&[f("C", 3.0, 50.0, 4.0, 9)], since, &[]), -4.0);
        let s = Settlement {
            ticker: "D".into(),
            revenue_cents: 0.0,
            cost_cents: 630.0,
            fee_cents: 0.0,
        };
        assert_eq!(realised(&[], since, &[s]), -630.0);
    }

    #[test]
    fn a_fill_flipping_the_position_starts_a_new_cost() {
        let since = chrono::Utc.with_ymd_and_hms(2026, 11, 30, 5, 0, 0).unwrap();
        let h = [
            f("A", 2.0, 50.0, 0.0, 9),
            f("A", -5.0, 60.0, 0.0, 10),
            f("A", 3.0, 50.0, 0.0, 11),
        ];
        assert_eq!(realised(&h, since, &[]), 50.0);
    }

    #[test]
    fn resting_and_fills_read_the_v2_fields_and_the_old_ones() {
        let r = Resting::from_json(&serde_json::json!({"order_id": "o1", "ticker": "T", "book_side": "ask", "yes_price_dollars": "0.4000", "remaining_count_fp": "10.00"})).unwrap();
        assert_eq!(r.words(), "BUY NO 10 @ 60¢");
        let held = |yes: f64| Position {
            ticker: "T".into(),
            yes,
            exposure_cents: 0.0,
            realized_cents: 0.0,
            fees_cents: 0.0,
        };
        assert_eq!(r.words_for(Some(&held(10.0))), "SELL YES 10 @ 40¢");
        assert_eq!(r.words_for(Some(&held(4.0))), "BUY NO 10 @ 60¢");
        assert_eq!(r.words_for(Some(&held(-10.0))), "BUY NO 10 @ 60¢");
        assert_eq!(r.words_for(None), "BUY NO 10 @ 60¢");
        let old = Resting::from_json(&serde_json::json!({"order_id": "o2", "ticker": "T", "action": "buy", "side": "yes", "yes_price_dollars": "0.4000", "remaining_count_fp": "1.00"})).unwrap();
        assert!(old.is_bid());
        let old = Resting::from_json(&serde_json::json!({"order_id": "o3", "ticker": "T", "action": "sell", "side": "no", "yes_price_dollars": "0.4000", "remaining_count_fp": "1.00"})).unwrap();
        assert!(!old.is_bid());
        let fl = Fill::from_json(&serde_json::json!({"fill_id": "f", "ticker": "T", "book_side": "ask", "count_fp": "2.00", "yes_price_dollars": "0.3000", "fee_cost": "0.0200", "created_time": "2026-11-30T15:00:00Z"})).unwrap();
        assert_eq!(
            (fl.yes_count, fl.yes_price_cents, fl.fee_cents),
            (-2.0, 30.0, 2.0)
        );
        assert_eq!(fl.words(), ("buy", "no", 70.0));
    }

    #[test]
    fn a_fill_with_no_book_side_reads_a_sale_of_yes_as_kalshis_real_fill_named_it() {
        let fill = |sides: Value| {
            let mut f = serde_json::json!({"fill_id": "f", "ticker": "T", "count_fp": "1.00", "yes_price_dollars": "0.2100", "fee_cost": "0.0119", "created_time": "2026-11-29T07:43:00Z"});
            f.as_object_mut()
                .unwrap()
                .extend(sides.as_object().unwrap().clone());
            Fill::from_json(&f).map(|f| f.yes_count)
        };
        let real = serde_json::json!({"action": "sell", "side": "no", "outcome_side": "no", "book_side": "ask"});
        assert_eq!(fill(real), Some(-1.0));
        assert_eq!(
            fill(serde_json::json!({"action": "sell", "side": "no", "outcome_side": "no"})),
            Some(-1.0)
        );
        assert_eq!(
            fill(serde_json::json!({"action": "sell", "side": "no"})),
            Some(-1.0)
        );
        assert_eq!(
            fill(serde_json::json!({"action": "buy", "side": "yes"})),
            Some(1.0)
        );
        assert_eq!(
            fill(serde_json::json!({"action": "buy", "side": "no"})),
            Some(-1.0)
        );
        assert_eq!(fill(serde_json::json!({})), None);
        let at = |h: u32| chrono::Utc.with_ymd_and_hms(2026, 11, 29, h, 0, 0).unwrap();
        let read = |id: &str, sides: Value, price: &str, h: u32| {
            let mut f = serde_json::json!({"fill_id": id, "ticker": "T", "count_fp": "1.00", "yes_price_dollars": price, "created_time": at(h).to_rfc3339()});
            f.as_object_mut()
                .unwrap()
                .extend(sides.as_object().unwrap().clone());
            Fill::from_json(&f).unwrap()
        };
        let h = [
            read(
                "a",
                serde_json::json!({"action": "buy", "side": "yes"}),
                "0.2200",
                7,
            ),
            read(
                "b",
                serde_json::json!({"action": "sell", "side": "no"}),
                "0.2100",
                8,
            ),
        ];
        assert_eq!(realised(&h, at(5), &[]), -1.0);
    }
}
