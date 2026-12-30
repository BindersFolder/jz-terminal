//! The paper API's codec and client: `{ret_code, ret_msg, data}`, numbers for sides and
//! statuses, symbols without a market.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::shapes::{self, AccId, Holding, Holdings, Order, Orders, Side};
use crate::{Call, Core, DOWN_COOL_S, Fail, Got, Lane, Mode, NOT_KNOWN, Pace, PaperKey, Resp};

/// The one paper account market this program trades: US margin.
pub const US_MARKET: i64 = 100;
/// A paper account of one's own (2 is a competition account).
pub const OWN_ACCOUNT: i64 = 1;

/// One paper account as Moomoo lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub id: AccId,
    pub market_id: i64,
    pub account_type: i64,
    pub title: String,
}

impl Account {
    /// The only paper account this program trades: one's own, US margin.
    pub fn usable(&self) -> bool {
        self.account_type == OWN_ACCOUNT && self.market_id == US_MARKET
    }

    pub fn kind(&self) -> &'static str {
        match self.account_type {
            1 => "own practice account",
            2 => "competition account",
            _ => "account of a kind this program does not know",
        }
    }
}

/// The paper account's money, in its market's currency (USD for the US account).
#[derive(Debug, Clone, PartialEq)]
pub struct Cash {
    pub balance: f64,
    pub max_power_long: f64,
    pub total_asset: f64,
    pub market_value: f64,
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)?.as_str()
}

fn i(v: &Value, k: &str) -> Option<i64> {
    v.get(k)?.as_i64()
}

/// Opens a paper answer: its `data` on success, else what Moomoo said, telling the pace.
pub(crate) fn open(resp: &Resp, pace: &Pace) -> Got<Value> {
    let v: Option<Value> = serde_json::from_str(&resp.body).ok();
    if let Some(f) = crate::gateway(resp, v.as_ref(), pace) {
        return Err(f);
    }
    let Some(v) = v.filter(Value::is_object) else {
        return Err(Fail::Unknown(NOT_KNOWN.into()));
    };
    if v.get("s").is_some() || v.get("d").is_some() {
        return Err(Fail::Unknown(NOT_KNOWN.into()));
    }
    let Some(code) = i(&v, "ret_code") else {
        return Err(Fail::Unknown(NOT_KNOWN.into()));
    };
    let ecode = v
        .get("error")
        .and_then(|e| s(e, "code"))
        .map(crate::words)
        .unwrap_or_default();
    let msg = s(&v, "ret_msg").map(crate::words).unwrap_or_default();
    match code {
        0 if (200..300).contains(&resp.status) && v.get("error").is_none() => v
            .get("data")
            .cloned()
            .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into())),
        -11 => {
            let wait = crate::cool_s(resp.retry_after, 2);
            pace.cool_for(Duration::from_secs(wait));
            Err(Fail::Busy(format!(
                "Moomoo asked to wait {wait} seconds (rate_limited); nothing more was asked"
            )))
        }
        -13 => {
            pace.cool_for(Duration::from_secs(DOWN_COOL_S));
            Err(Fail::Busy(format!(
                "Moomoo's limiter is down for now: reads wait {DOWN_COOL_S} seconds"
            )))
        }
        -9 if ecode == "permission_denied" => Err(Fail::Said(
            "Moomoo paper: permission denied (permission_denied)".into(),
        )),
        -3 | -5 if !ecode.is_empty() => Err(Fail::Said(format!(
            "Moomoo paper answered {code} ({ecode}): {msg}"
        ))),
        _ => Err(Fail::Unknown(format!(
            "{NOT_KNOWN} (paper ret_code {code}, HTTP {})",
            resp.status
        ))),
    }
}

pub fn accounts(data: &Value) -> Got<Vec<Account>> {
    let list = data
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))?;
    list.iter()
        .map(|a| {
            Some(Account {
                id: AccId::parse(s(a, "account_id")?)?,
                market_id: i(a, "market_id")?,
                account_type: i(a, "account_type")?,
                title: crate::words(s(a, "account_title").unwrap_or("")),
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            Fail::Unknown(format!(
                "{NOT_KNOWN}: an account without its id, market or type"
            ))
        })
}

/// An empty `data` (`[]`) is no paper account's money.
pub fn cash(data: &Value) -> Got<Option<Cash>> {
    if data.as_array().is_some_and(|a| a.is_empty()) {
        return Ok(None);
    }
    let n = |k: &str| data.get(k).and_then(shapes::decimal);
    match (n("balance"), n("max_power_long"), n("total_asset"), n("mv")) {
        (Some(balance), Some(max_power_long), Some(total_asset), Some(market_value)) => {
            Ok(Some(Cash {
                balance,
                max_power_long,
                total_asset,
                market_value,
            }))
        }
        _ => Err(Fail::Unknown(NOT_KNOWN.into())),
    }
}

pub fn holdings(data: &Value) -> Got<Holdings> {
    let list = data
        .get("positions")
        .and_then(Value::as_array)
        .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))?;
    let mut out = Holdings::default();
    for p in list {
        let (Some(kind), Some(market), Some(symbol), Some(qty)) = (
            i(p, "pstn_type"),
            i(p, "market"),
            s(p, "symbol"),
            p.get("qty").and_then(shapes::decimal),
        ) else {
            return Err(Fail::Unknown(format!(
                "{NOT_KNOWN}: a holding without its side, market, symbol or count"
            )));
        };
        if kind != 0 || market != US_MARKET || qty <= 0.0 || !shapes::plain_symbol(symbol) {
            out.left_out += 1;
            continue;
        }
        out.long.push(Holding {
            symbol: symbol.to_string(),
            qty,
            available: p
                .get("qty_avbl")
                .and_then(shapes::decimal)
                .map(|a| a.max(0.0)),
        });
    }
    Ok(out)
}

fn side(n: i64) -> Option<Side> {
    match n {
        1 => Some(Side::Buy),
        2 => Some(Side::Sell),
        _ => None,
    }
}

/// One listed order; none when it is not well formed.
fn order(o: &Value) -> Option<(Order, bool)> {
    let symbol = s(o, "symbol")?;
    let market_ok = match o.get("market") {
        None | Some(Value::Null) => true,
        Some(m) => m.as_i64() == Some(2),
    };
    let (status, ended) = shapes::paper_status(i(o, "status")?);
    let order = Order {
        order_id: s(o, "order_id").filter(|x| crate::id_ok(x))?.to_string(),
        symbol: symbol.to_string(),
        side: side(i(o, "side")?),
        qty: o.get("qty").and_then(shapes::decimal)?,
        filled: o.get("cum_qty").and_then(shapes::decimal)?,
        price: o.get("price").and_then(shapes::decimal),
        avg_price: None,
        status,
        ended,
        tag: s(o, "text")?.to_string(),
        exchange: None,
        created_us: s(o, "create_time")?.parse().ok()?,
    };
    Some((order, market_ok && shapes::plain_symbol(symbol)))
}

fn add_orders(list: &[Value], out: &mut Orders) -> Got<()> {
    for o in list {
        let Some((order, ours)) = order(o) else {
            return Err(Fail::Unknown(format!(
                "{NOT_KNOWN}: an order without its id, symbol, side, count, status, text or time"
            )));
        };
        if ours {
            out.orders.push(order);
        } else {
            out.left_out += 1;
        }
    }
    Ok(())
}

pub fn orders(data: &Value) -> Got<Orders> {
    let list = data
        .get("orders")
        .and_then(Value::as_array)
        .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))?;
    let mut out = Orders::default();
    add_orders(list, &mut out)?;
    Ok(out)
}

/// The paper client: the paper key, the paper paths, the paper pace.
pub struct Client {
    key: Arc<PaperKey>,
    core: Core,
}

impl Client {
    pub fn new(key: Arc<PaperKey>) -> Self {
        Self {
            key,
            core: Core {
                mode: Mode::Paper,
                transport: Arc::new(crate::Net),
                pace: crate::shared_pace(Mode::Paper),
            },
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(key: Arc<PaperKey>, transport: Arc<dyn crate::Transport>, pace: Arc<Pace>) -> Self {
        Self {
            key,
            core: Core {
                mode: Mode::Paper,
                transport,
                pace,
            },
        }
    }

    fn ask(&self, call: Call, lane: Lane, acc: Option<&AccId>, query: String) -> Got<Value> {
        let resp = self
            .core
            .ask(&self.key.0, call, lane, acc.map(AccId::path), None, query)?;
        open(&resp, &self.core.pace).map_err(|f| f.scrubbed(&self.key.0))
    }

    pub fn accounts(&self, lane: Lane) -> Got<Vec<Account>> {
        let mut list = accounts(&self.ask(Call::PaperAccounts, lane, None, String::new())?)?;
        for a in &mut list {
            a.title = self.key.0.scrub(&a.title);
        }
        Ok(list)
    }

    pub fn cash(&self, acc: &AccId, lane: Lane) -> Got<Option<Cash>> {
        cash(&self.ask(Call::PaperCash, lane, Some(acc), String::new())?)
    }

    pub fn holdings(&self, acc: &AccId, lane: Lane) -> Got<Holdings> {
        holdings(&self.ask(
            Call::PaperPositions,
            lane,
            Some(acc),
            format!("market={US_MARKET}"),
        )?)
    }

    /// Today's orders.
    pub fn orders(&self, acc: &AccId, lane: Lane) -> Got<Orders> {
        orders(&self.ask(
            Call::PaperOrders,
            lane,
            Some(acc),
            format!("market={US_MARKET}"),
        )?)
    }

    /// Past orders from an hour before `around_ms` to a day after, every page by its cursor. A
    /// cursor that is not plain, or more than the page cap, is a list not read in full.
    pub fn history(&self, acc: &AccId, around_ms: i64, lane: Lane) -> Got<Orders> {
        let (begin, end) = shapes::window_us(around_ms);
        let first = format!(
            "market={US_MARKET}&time_begin={begin}&time_end={end}&page_size={}",
            shapes::PAGE_SIZE
        );
        let mut query = first.clone();
        let mut out = Orders::default();
        for _ in 0..shapes::MOST_PAGES {
            let resp = self.core.ask(
                &self.key.0,
                Call::PaperHistory,
                lane,
                Some(acc.path()),
                None,
                query.clone(),
            )?;
            let whole: Value = serde_json::from_str(&resp.body).unwrap_or(Value::Null);
            let data = open(&resp, &self.core.pace).map_err(|f| f.scrubbed(&self.key.0))?;
            let list = data
                .get("orders")
                .and_then(Value::as_array)
                .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))?;
            add_orders(list, &mut out)?;
            let more = whole
                .get("pagination")
                .and_then(|p| p.get("has_more"))
                .and_then(Value::as_bool)
                .ok_or_else(|| {
                    Fail::Unknown(
                        "Moomoo gave no page flag (pagination.has_more): the list is not read in full"
                            .into(),
                    )
                })?;
            if !more {
                return Ok(out);
            }
            let next = whole["pagination"]["next_key"]
                .as_str()
                .filter(|k| crate::plain_value(k))
                .ok_or_else(|| {
                    Fail::Unknown(
                        "Moomoo's next page cursor was not plain: the list is not read in full"
                            .into(),
                    )
                })?;
            query = format!("{first}&next_key={next}");
        }
        Err(Fail::Unknown(format!(
            "more than {} pages of history: the list is not read in full",
            shapes::MOST_PAGES
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn resp(status: u16, body: &str) -> Resp {
        Resp {
            status,
            retry_after: None,
            body: body.into(),
        }
    }

    #[test]
    fn only_paper_s_own_shapes_open() {
        let p = Pace::new();
        let ok = r#"{"ret_code":0,"ret_msg":"success","data":{"accounts":[]}}"#;
        assert_eq!(open(&resp(200, ok), &p).unwrap(), json!({"accounts": []}));
        for (status, body) in [
            (200, r#"{"s":"ok","d":{"accounts":[]}}"#),
            (200, r#"{"ret_code":0,"s":"ok","data":{}}"#),
            (200, r#"{"ret_code":0,"ret_msg":"success"}"#),
            (500, ok),
            (200, "not json"),
            (200, r#"{"ret_code":-5,"ret_msg":"x"}"#),
            (
                200,
                r#"{"ret_code":-99,"ret_msg":"x","error":{"code":"what"}}"#,
            ),
        ] {
            let e = open(&resp(status, body), &p).unwrap_err();
            assert!(
                matches!(e, Fail::Unknown(_) | Fail::Said(_)),
                "{status} {body}: {e:?}"
            );
            assert!(
                !matches!(e, Fail::Said(ref w) if w.starts_with("Moomoo paper answered")),
                "{body}"
            );
        }
        let e = open(
            &resp(
                200,
                r#"{"ret_code":-5,"ret_msg":"acc","error":{"code":"backend_biz_error"}}"#,
            ),
            &p,
        )
        .unwrap_err();
        assert_eq!(
            e,
            Fail::Said("Moomoo paper answered -5 (backend_biz_error): acc".into())
        );
    }

    #[test]
    fn the_gateway_s_answers_are_the_key_or_the_scope_and_a_limit_cools_the_pace() {
        let p = Pace::new();
        let e = open(&resp(401, r#"{"code":-12006,"trace_id":"t"}"#), &p).unwrap_err();
        assert!(matches!(e, Fail::Key(_)), "{e:?}");
        let e = open(&resp(401, r#"{"code":-12102,"trace_id":"t"}"#), &p).unwrap_err();
        assert!(matches!(e, Fail::Key(_)), "{e:?}");
        let e = open(&resp(439, r#"{"code":-12009,"trace_id":"t"}"#), &p).unwrap_err();
        assert!(matches!(e, Fail::Scope(_)), "{e:?}");
        p.take_room(Lane::Read).unwrap();
        let e = open(
            &resp(
                200,
                r#"{"ret_code":-11,"ret_msg":"x","error":{"code":"rate_limited"}}"#,
            ),
            &p,
        )
        .unwrap_err();
        assert!(matches!(e, Fail::Busy(_)), "{e:?}");
        assert!(p.take_room(Lane::Read).is_err());
        p.take_room(Lane::Exit).unwrap();
    }

    #[test]
    fn only_one_s_own_us_paper_account_is_usable() {
        let data = json!({"accounts": [
            {"account_id": "10000001", "broker_id": 0, "market_id": 100, "intra_account_id": 0, "account_type": 1, "account_title": "US Margin Account [Paper Trading]"},
            {"account_id": "10000002", "broker_id": 0, "market_id": 3, "intra_account_id": 0, "account_type": 1, "account_title": "China"},
            {"account_id": "10000003", "broker_id": 0, "market_id": 100, "intra_account_id": 0, "account_type": 2, "account_title": "Contest"},
        ]});
        let a = accounts(&data).unwrap();
        assert_eq!(
            a.iter().map(Account::usable).collect::<Vec<_>>(),
            [true, false, false]
        );
        assert_eq!(a[0].id.short(), "…0001");
        assert!(accounts(&json!({"accounts": [{"account_id": 10000001, "market_id": 100, "account_type": 1}]})).is_err());
        assert!(accounts(&json!({"accounts": [{"account_id": "1", "account_type": 1}]})).is_err());
        assert!(accounts(&json!([])).is_err());
    }

    #[test]
    fn an_empty_cash_answer_is_no_paper_account() {
        assert_eq!(cash(&json!([])).unwrap(), None);
        let c = cash(&json!({"balance": "1000000.00", "hold": "0", "max_power_long": "2000000.00", "total_asset": "998000.00", "mv": "-2000.00"})).unwrap().unwrap();
        assert_eq!(c.max_power_long, 2_000_000.0);
        assert!(cash(&json!({"balance": 5})).is_err());
    }

    #[test]
    fn holdings_are_long_us_plain_symbols_only_and_available_never_below_zero() {
        let data = json!({"positions": [
            {"pstn_id": "1", "pstn_type": 0, "market": 100, "symbol": "AAPL", "qty": "10", "qty_avbl": "7"},
            {"pstn_id": "2", "pstn_type": 1, "market": 100, "symbol": "FUTU", "qty": "-50", "qty_avbl": "-50"},
            {"pstn_id": "3", "pstn_type": 0, "market": 1, "symbol": "00700", "qty": "100", "qty_avbl": "100"},
            {"pstn_id": "4", "pstn_type": 0, "market": 100, "symbol": "AAPL261120C275000", "qty": "1", "qty_avbl": "1"},
            {"pstn_id": "5", "pstn_type": 0, "market": 100, "symbol": "MSFT", "qty": "5", "qty_avbl": "-1"},
            {"pstn_id": "6", "pstn_type": 0, "market": 100, "symbol": "BRK.B", "qty": "2"},
        ]});
        let h = holdings(&data).unwrap();
        assert_eq!(h.left_out, 3);
        assert_eq!(
            h.long,
            [
                Holding {
                    symbol: "AAPL".into(),
                    qty: 10.0,
                    available: Some(7.0)
                },
                Holding {
                    symbol: "MSFT".into(),
                    qty: 5.0,
                    available: Some(0.0)
                },
                Holding {
                    symbol: "BRK.B".into(),
                    qty: 2.0,
                    available: None
                },
            ]
        );
        assert!(
            holdings(&json!({"positions": [{"pstn_type": 0, "market": 100, "qty": "1"}]})).is_err()
        );
    }

    #[test]
    fn orders_keep_their_text_and_only_a_plain_buy_or_sale_has_a_side() {
        let o = |side: i64, sym: &str, market: Value, status: i64| json!({"order_id": "9000001", "side": side, "market": market, "symbol": sym, "order_type": 1, "status": status, "qty": "10", "cum_qty": "4", "price": "11.50", "create_time": "1735689600000000", "text": "jz-mp-0123456789abcdef"});
        let data = json!({"orders": [
            o(2, "AAPL", json!(2), 3),
            o(1, "AAPL", json!(null), 5),
            o(3, "AAPL", json!(2), 2),
            o(4, "AAPL", json!(2), 2),
            o(2, "AAPL261120C275000", json!(2), 2),
            o(2, "00700", json!(1), 2),
            o(2, "TSLA", json!(3), 2),
        ]});
        let got = orders(&data).unwrap();
        assert_eq!(got.left_out, 3);
        let sides: Vec<_> = got.orders.iter().map(|o| o.side).collect();
        assert_eq!(sides, [Some(Side::Sell), Some(Side::Buy), None, None]);
        assert_eq!(got.orders[0].status, "partially_filled");
        assert!(!got.orders[0].ended);
        assert!(got.orders[1].ended);
        assert_eq!(got.orders[0].tag, "jz-mp-0123456789abcdef");
        assert_eq!(got.orders[0].filled, 4.0);
        assert_eq!(got.orders[0].created_us, 1_735_689_600_000_000);
        let mut bad = o(2, "AAPL", json!(2), 2);
        bad.as_object_mut().unwrap().remove("text");
        assert!(orders(&json!({"orders": [bad]})).is_err());
    }
}
