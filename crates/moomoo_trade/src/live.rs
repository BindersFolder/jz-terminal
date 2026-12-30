//! The LIVE API's codec and client: `{s, d}` or `{s:"error", errcode, errmsg}`, words for sides
//! and statuses, `US.` codes.

use std::sync::Arc;

use serde_json::Value;

use crate::shapes::{self, AccId, Holding, Holdings, Order, Orders, Side};
use crate::{Call, Core, Fail, Got, Lane, LiveKey, Mode, NOT_KNOWN, Pace, Resp};

/// Moomoo's US broker entity.
pub const US_FIRM: &str = "FUTUINC";
/// `enable_market` for US stocks.
pub const US_MARKET: i64 = 2;
/// Moomoo's answer when a key asks for an account it is not authorized for.
pub const NOT_AUTHORIZED: i64 = 485_210_003;

/// One LIVE account as Moomoo lists it. Card numbers are never kept: `group` numbers the rows of
/// one read that are parts of one Moomoo account (1, 2, …), and is none for a row alone.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub id: AccId,
    pub firm: String,
    pub markets: Vec<i64>,
    pub acc_type: String,
    pub name: String,
    pub group: Option<u32>,
}

impl Account {
    /// A Moomoo US account that trades US stocks.
    pub fn usable(&self) -> bool {
        self.firm == US_FIRM && self.markets.contains(&US_MARKET)
    }

    /// Its markets in plain words, in Moomoo's order: "US stocks", "futures".
    pub fn market_words(&self) -> String {
        self.markets
            .iter()
            .map(|m| market_word(*m))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// One of Moomoo's `enable_market` numbers in plain words.
pub fn market_word(n: i64) -> String {
    match n {
        1 => "HK stocks",
        2 => "US stocks",
        4 => "China A-shares",
        5 => "futures",
        6 => "Singapore",
        7 => "crypto",
        8 => "Australia",
        9 => "forex",
        10 => "bonds",
        11 => "Malaysia",
        12 => "Canada",
        14 => "funds",
        15 => "Japan",
        16 => "structured notes",
        17 => "event contracts",
        18 => "Korea",
        other => return format!("market {other}"),
    }
    .to_string()
}

/// The accounts, and how many Moomoo listed whose two id forms did not agree (left out).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Accounts {
    pub accounts: Vec<Account>,
    pub refused: usize,
}

/// The LIVE account's money in USD. `cash_power` is the cash buying power, never the margin one.
#[derive(Debug, Clone, PartialEq)]
pub struct Funds {
    pub cash_power: f64,
    pub cash: f64,
    pub available: f64,
    pub total_assets: f64,
    pub frozen_cash: f64,
}

/// One fill of today, of a plain US symbol.
#[derive(Debug, Clone, PartialEq)]
pub struct Fill {
    pub order_id: String,
    pub symbol: String,
    pub side: Option<Side>,
    pub qty: f64,
    pub price: f64,
}

/// Today's fills of plain US symbols, and how many others Moomoo listed and this program left
/// out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Fills {
    pub fills: Vec<Fill>,
    pub left_out: usize,
}

/// An order's fees, as Moomoo charged them.
#[derive(Debug, Clone, PartialEq)]
pub struct Fees {
    pub currency: String,
    pub total: f64,
    pub parts: Vec<(String, f64)>,
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)?.as_str()
}

/// Opens a LIVE answer: its `d` on success, else what Moomoo said, telling the pace.
pub(crate) fn open(resp: &Resp, pace: &Pace) -> Got<Value> {
    let v: Option<Value> = serde_json::from_str(&resp.body).ok();
    if let Some(f) = crate::gateway(resp, v.as_ref(), pace) {
        return Err(f);
    }
    let Some(v) = v.filter(Value::is_object) else {
        return Err(Fail::Unknown(NOT_KNOWN.into()));
    };
    if v.get("ret_code").is_some() || v.get("data").is_some() {
        return Err(Fail::Unknown(NOT_KNOWN.into()));
    }
    match s(&v, "s") {
        Some("ok") if (200..300).contains(&resp.status) && v.get("errcode").is_none() => v
            .get("d")
            .filter(|d| !d.is_null())
            .cloned()
            .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into())),
        Some("error") => {
            let code = v.get("errcode").and_then(Value::as_i64);
            let msg = s(&v, "errmsg").map(crate::words).unwrap_or_default();
            match code {
                Some(NOT_AUTHORIZED) => Err(Fail::Said(
                    "Moomoo: this trade key is not authorized for that account (485210003)".into(),
                )),
                Some(c) if c != 0 && !msg.is_empty() => {
                    Err(Fail::Said(format!("Moomoo LIVE answered {c}: {msg}")))
                }
                _ => Err(Fail::Unknown(NOT_KNOWN.into())),
            }
        }
        _ => Err(Fail::Unknown(NOT_KNOWN.into())),
    }
}

pub fn accounts(d: &Value) -> Got<Accounts> {
    let list = d
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))?;
    let mut out = Accounts::default();
    let mut cards: Vec<Option<&str>> = vec![];
    for a in list {
        let (Some(text), Some(firm), Some(markets), Some(acc_type)) = (
            s(a, "account_id_str"),
            s(a, "security_firm"),
            a.get("enable_market").and_then(Value::as_array),
            s(a, "acc_type"),
        ) else {
            return Err(Fail::Unknown(format!(
                "{NOT_KNOWN}: an account without its id, firm, markets or type"
            )));
        };
        let number = a.get("account_id").and_then(Value::as_u64);
        let id = AccId::parse(text);
        let agree = matches!((number, text.parse::<u64>()), (Some(n), Ok(t)) if n == t);
        let (Some(id), true) = (id, agree) else {
            out.refused += 1;
            continue;
        };
        let markets = markets
            .iter()
            .map(Value::as_i64)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))?;
        cards.push(s(a, "univs_account_card_number").filter(|c| !c.trim().is_empty()));
        out.accounts.push(Account {
            id,
            firm: crate::words(firm),
            markets,
            acc_type: crate::words(acc_type),
            name: crate::words(s(a, "display_name").unwrap_or("")),
            group: None,
        });
    }
    let mut shared: Vec<&str> = vec![];
    for (i, c) in cards.iter().enumerate() {
        let Some(c) = c else { continue };
        if cards.iter().filter(|x| **x == Some(*c)).count() < 2 {
            continue;
        }
        let n = match shared.iter().position(|x| x == c) {
            Some(p) => p,
            None => {
                shared.push(c);
                shared.len() - 1
            }
        };
        out.accounts[i].group = Some(n as u32 + 1);
    }
    Ok(out)
}

/// The money read only when Moomoo says it is in USD.
pub fn funds(d: &Value) -> Got<Funds> {
    if s(d, "currency") != Some("USD") {
        return Err(Fail::Unknown(format!(
            "{NOT_KNOWN}: the money was not in USD"
        )));
    }
    let n = |k: &str| d.get(k).and_then(shapes::decimal);
    match (
        n("us_net_cash_power"),
        n("cash"),
        n("available_funds"),
        n("total_assets"),
        n("frozen_cash"),
    ) {
        (Some(cash_power), Some(cash), Some(available), Some(total_assets), Some(frozen_cash)) => {
            Ok(Funds {
                cash_power,
                cash,
                available,
                total_assets,
                frozen_cash,
            })
        }
        _ => Err(Fail::Unknown(NOT_KNOWN.into())),
    }
}

const TRADED_TYPES: [&str; 2] = ["STOCK", "FUND"];

pub fn holdings(d: &Value) -> Got<Holdings> {
    let list = d
        .as_array()
        .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))?;
    let mut out = Holdings::default();
    for p in list {
        let (Some(side), Some(kind), Some(code), Some(qty)) = (
            s(p, "position_side"),
            s(p, "security_type"),
            s(p, "code"),
            p.get("qty").and_then(shapes::decimal),
        ) else {
            return Err(Fail::Unknown(format!(
                "{NOT_KNOWN}: a holding without its side, type, code or count"
            )));
        };
        let symbol = shapes::us_code(code);
        let Some(symbol) =
            symbol.filter(|_| side == "LONG" && TRADED_TYPES.contains(&kind) && qty > 0.0)
        else {
            out.left_out += 1;
            continue;
        };
        out.long.push(Holding {
            symbol,
            qty,
            available: p
                .get("can_sell_qty")
                .and_then(shapes::decimal)
                .map(|a| a.max(0.0)),
        });
    }
    Ok(out)
}

fn side(w: &str) -> Side {
    match w {
        "BUY" => Side::Buy,
        "SELL" => Side::Sell,
        _ => Side::Other,
    }
}

fn order(o: &Value) -> Option<(Order, bool)> {
    let code = s(o, "code")?;
    let (status, ended) = shapes::live_status(s(o, "order_status")?);
    let traded = match o.get("security_type") {
        None | Some(Value::Null) => true,
        Some(t) => t.as_str().is_some_and(|t| TRADED_TYPES.contains(&t)),
    };
    let symbol = shapes::us_code(code);
    let order = Order {
        order_id: s(o, "order_id")
            .filter(|x| crate::order_id_ok(x))?
            .to_string(),
        symbol: symbol.clone().unwrap_or_else(|| crate::clip(code)),
        side: Some(side(s(o, "side")?)),
        qty: o.get("qty").and_then(shapes::decimal)?,
        filled: o.get("dealt_qty").and_then(shapes::decimal)?,
        price: o.get("price").and_then(shapes::decimal),
        avg_price: shapes::optional_price(o.get("dealt_avg_price")).ok()?,
        status,
        ended,
        tag: s(o, "remark")?.to_string(),
        exchange: s(o, "exchange")
            .filter(|x| crate::plain_value(x))
            .map(str::to_string),
        created_us: o.get("create_time")?.as_i64()?,
    };
    Some((order, symbol.is_some() && traded))
}

fn add_orders(list: &[Value], out: &mut Orders) -> Got<()> {
    for o in list {
        let Some((order, ours)) = order(o) else {
            return Err(Fail::Unknown(format!(
                "{NOT_KNOWN}: an order without its id, code, side, count, status, remark or time"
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

/// One page of a paged list: its rows, and the next page's flag while it is not complete.
fn page<'a>(d: &'a Value, rows: &str) -> Got<(&'a [Value], Option<String>)> {
    let list = d
        .get(rows)
        .and_then(Value::as_array)
        .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))?;
    let done = d
        .get("completed")
        .and_then(Value::as_bool)
        .ok_or_else(|| Fail::Unknown(format!("{NOT_KNOWN}: a page without completed")))?;
    if done {
        return Ok((list, None));
    }
    let flag = s(d, "page_flag")
        .filter(|f| crate::plain_value(f))
        .ok_or_else(|| {
            Fail::Unknown(
                "Moomoo's next page flag was not plain: the list is not read in full".into(),
            )
        })?;
    Ok((list, Some(flag.to_string())))
}

pub fn fills(list: &[Value]) -> Got<Fills> {
    let mut out = Fills::default();
    for f in list {
        let read = || {
            Some((
                s(f, "order_id").filter(|x| crate::order_id_ok(x))?,
                s(f, "code")?,
                side(s(f, "trd_side")?),
                f.get("qty").and_then(shapes::decimal)?,
                f.get("price").and_then(shapes::decimal)?,
            ))
        };
        let Some((order_id, code, side, qty, price)) = read() else {
            return Err(Fail::Unknown(format!(
                "{NOT_KNOWN}: a fill without its order, code, side, count or price"
            )));
        };
        let Some(symbol) = shapes::us_code(code) else {
            out.left_out += 1;
            continue;
        };
        out.fills.push(Fill {
            order_id: order_id.to_string(),
            symbol,
            side: Some(side),
            qty,
            price,
        });
    }
    Ok(out)
}

pub fn fees(d: &Value) -> Got<Fees> {
    let parts = d.get("fees").and_then(Value::as_array).map(|l| {
        l.iter()
            .map(|f| {
                Some((
                    crate::clip(s(f, "type")?),
                    f.get("amount").and_then(shapes::decimal)?,
                ))
            })
            .collect::<Option<Vec<_>>>()
    });
    match (
        s(d, "currency"),
        d.get("total_fee").and_then(shapes::decimal),
        parts,
    ) {
        (Some(c), Some(total), Some(Some(parts))) => Ok(Fees {
            currency: crate::clip(c),
            total,
            parts,
        }),
        _ => Err(Fail::Unknown(NOT_KNOWN.into())),
    }
}

/// The LIVE client: the live key, the LIVE paths, the LIVE pace.
pub struct Client {
    key: Arc<LiveKey>,
    core: Core,
}

impl Client {
    pub fn new(key: Arc<LiveKey>) -> Self {
        Self {
            key,
            core: Core {
                mode: Mode::Live,
                transport: Arc::new(crate::Net),
                pace: crate::shared_pace(Mode::Live),
            },
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn with(key: Arc<LiveKey>, transport: Arc<dyn crate::Transport>, pace: Arc<Pace>) -> Self {
        Self {
            key,
            core: Core {
                mode: Mode::Live,
                transport,
                pace,
            },
        }
    }

    fn ask(
        &self,
        call: Call,
        lane: Lane,
        acc: Option<&AccId>,
        order: Option<&str>,
        query: String,
    ) -> Got<Value> {
        let resp = self
            .core
            .ask(&self.key.0, call, lane, acc.map(AccId::path), order, query)?;
        open(&resp, &self.core.pace).map_err(|f| f.scrubbed(&self.key.0))
    }

    pub fn accounts(&self, lane: Lane) -> Got<Accounts> {
        let mut got = accounts(&self.ask(Call::LiveAccounts, lane, None, None, String::new())?)?;
        for a in &mut got.accounts {
            a.acc_type = self.key.0.scrub(&a.acc_type);
            a.name = self.key.0.scrub(&a.name);
        }
        Ok(got)
    }

    pub fn funds(&self, acc: &AccId, lane: Lane) -> Got<Funds> {
        funds(&self.ask(
            Call::LiveFunds,
            lane,
            Some(acc),
            None,
            "currency=USD".into(),
        )?)
    }

    pub fn holdings(&self, acc: &AccId, lane: Lane) -> Got<Holdings> {
        holdings(&self.ask(Call::LivePositions, lane, Some(acc), None, String::new())?)
    }

    /// The most shares cash buys at `price` (a limit; none for a market order). The ticket never
    /// borrows, so the margin figure is never read.
    pub fn max_cash_buy(
        &self,
        acc: &AccId,
        symbol: &str,
        price: Option<f64>,
        lane: Lane,
    ) -> Got<f64> {
        if !shapes::plain_symbol(symbol) {
            return Err(Fail::Said("not a US stock or fund symbol".into()));
        }
        let query = match price {
            Some(p) if p.is_finite() && p > 0.0 => {
                format!("code=US.{symbol}&order_type=LIMIT&price={p:.4}")
            }
            Some(_) => return Err(Fail::Said("not a price".into())),
            None => format!("code=US.{symbol}&order_type=MARKET"),
        };
        let d = self.ask(Call::LiveMaxQty, lane, Some(acc), None, query)?;
        d.get("max_cash_buy")
            .and_then(shapes::decimal)
            .map(|x| x.max(0.0))
            .ok_or_else(|| Fail::Unknown(NOT_KNOWN.into()))
    }

    fn paged(
        &self,
        call: Call,
        acc: &AccId,
        first: String,
        rows: &str,
        lane: Lane,
    ) -> Got<Vec<Value>> {
        let mut query = first.clone();
        let mut all = vec![];
        for _ in 0..shapes::MOST_PAGES {
            let d = self.ask(call, lane, Some(acc), None, query.clone())?;
            let (list, next) = page(&d, rows)?;
            all.extend(list.iter().cloned());
            match next {
                None => return Ok(all),
                Some(flag) => query = format!("{first}&page_flag={flag}"),
            }
        }
        Err(Fail::Unknown(format!(
            "more than {} pages: the list is not read in full",
            shapes::MOST_PAGES
        )))
    }

    /// Open orders and those ended in the last day, every page until Moomoo says complete.
    pub fn orders(&self, acc: &AccId, lane: Lane) -> Got<Orders> {
        let list = self.paged(
            Call::LiveOrders,
            acc,
            format!("trd_market=US&page_size={}", shapes::PAGE_SIZE),
            "orders",
            lane,
        )?;
        let mut out = Orders::default();
        add_orders(&list, &mut out)?;
        Ok(out)
    }

    /// One symbol's orders from an hour before `around_ms` to a day after, every page.
    pub fn history(&self, acc: &AccId, symbol: &str, around_ms: i64, lane: Lane) -> Got<Orders> {
        if !shapes::plain_symbol(symbol) {
            return Err(Fail::Said("not a US stock or fund symbol".into()));
        }
        let (start, end) = shapes::window_us(around_ms);
        let list = self.paged(
            Call::LiveHistory,
            acc,
            format!(
                "trd_market=US&code=US.{symbol}&start={start}&end={end}&page_size={}",
                shapes::PAGE_SIZE
            ),
            "orders",
            lane,
        )?;
        let mut out = Orders::default();
        add_orders(&list, &mut out)?;
        Ok(out)
    }

    /// Today's fills, every page.
    pub fn fills(&self, acc: &AccId, lane: Lane) -> Got<Fills> {
        let list = self.paged(
            Call::LiveFills,
            acc,
            format!("trd_market=US&page_size={}", shapes::PAGE_SIZE),
            "order_fills",
            lane,
        )?;
        fills(&list)
    }

    pub fn fees(&self, acc: &AccId, order_id: &str, lane: Lane) -> Got<Fees> {
        if !crate::order_id_ok(order_id) {
            return Err(Fail::Said("not an order id".into()));
        }
        fees(&self.ask(
            Call::LiveFees,
            lane,
            Some(acc),
            Some(order_id),
            String::new(),
        )?)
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
    fn only_live_s_own_shapes_open() {
        let p = Pace::new();
        assert_eq!(
            open(&resp(200, r#"{"s":"ok","d":{"accounts":[]}}"#), &p).unwrap(),
            json!({"accounts": []})
        );
        for body in [
            r#"{"ret_code":0,"ret_msg":"success","data":{"accounts":[]}}"#,
            r#"{"s":"ok","d":null}"#,
            r#"{"s":"ok"}"#,
            r#"{"s":"ok","d":{},"errcode":1}"#,
            r#"{"s":"error","errcode":0,"errmsg":"x"}"#,
            r#"{"s":"error","errcode":5}"#,
            r#"{"s":"maybe","d":{}}"#,
            "[]",
        ] {
            let e = open(&resp(200, body), &p).unwrap_err();
            assert!(matches!(e, Fail::Unknown(_)), "{body}: {e:?}");
        }
        let e = open(
            &resp(
                200,
                r#"{"s":"error","errcode":344,"errmsg":"Trading for this market not activated."}"#,
            ),
            &p,
        )
        .unwrap_err();
        assert_eq!(
            e,
            Fail::Said("Moomoo LIVE answered 344: Trading for this market not activated.".into())
        );
        let e = open(
            &resp(200, r#"{"s":"error","errcode":485210003,"errmsg":"no"}"#),
            &p,
        )
        .unwrap_err();
        assert!(e.words().contains("not authorized"), "{e:?}");
        let e = open(&resp(401, r#"{"code":-12006,"trace_id":"t"}"#), &p).unwrap_err();
        assert!(matches!(e, Fail::Key(_)));
    }

    #[test]
    fn an_account_whose_two_ids_differ_is_left_out_and_cards_are_never_kept() {
        let d = json!({"accounts": [
            {"account_id": 281756476993717634u64, "account_id_str": "281756476993717634", "security_firm": "FUTUINC", "enable_market": [2], "univs_account_card_number": "1001283068381087", "display_name": "Margin Account (1087)", "acc_type": "margin", "account_card_number": "1001305036210273"},
            {"account_id": 281756479194114175u64, "account_id_str": "281756479194114176", "security_firm": "FUTUINC", "enable_market": [2], "acc_type": "cash"},
            {"account_id_str": "5", "security_firm": "FUTUINC", "enable_market": [2], "acc_type": "cash"},
            {"account_id": 7, "account_id_str": "7", "security_firm": "FUTUSECURITIES", "enable_market": [1], "acc_type": "margin"},
        ]});
        let a = accounts(&d).unwrap();
        assert_eq!(a.refused, 2);
        assert_eq!(a.accounts.len(), 2);
        assert!(a.accounts[0].usable());
        assert!(!a.accounts[1].usable());
        assert_eq!(a.accounts[0].id.short(), "…7634");
        let shown = format!("{a:?}");
        assert!(
            !shown.contains("1001283068381087") && !shown.contains("281756476993717634"),
            "{shown}"
        );
    }

    #[test]
    fn money_is_the_cash_power_in_usd_only() {
        let d = json!({"currency": "USD", "power": "9000", "us_net_cash_power": "1200.50", "cash": "1300", "available_funds": "1250", "total_assets": "5000", "frozen_cash": "0"});
        assert_eq!(funds(&d).unwrap().cash_power, 1200.5);
        let mut hk = d.clone();
        hk["currency"] = json!("HKD");
        assert!(funds(&hk).is_err());
    }

    #[test]
    fn holdings_are_long_us_stocks_and_funds_with_us_taken_off_once() {
        let h = |side: &str, kind: &str, code: &str, qty: &str, can: Value| json!({"position_side": side, "security_type": kind, "code": code, "qty": qty, "can_sell_qty": can});
        let d = json!([
            h("LONG", "STOCK", "US.AAPL", "10", json!("7")),
            h("LONG", "FUND", "US.SPY", "3", json!("-2")),
            h("SHORT", "STOCK", "US.TSLA", "5", json!("0")),
            h("LONG", "FOREX", "US.EUR", "5", json!("5")),
            h("LONG", "EVENT_CONTRACT", "US.ABC", "5", json!("5")),
            h("LONG", "OPTION", "US.AAPL261120C275000", "1", json!("1")),
            h("LONG", "STOCK", "HK.00700", "100", json!("100")),
            h("LONG", "WARRANT", "US.XYZ", "1", json!("1")),
            h("LONG", "STOCK", "US.BRK.B", "2", json!(null)),
        ]);
        let got = holdings(&d).unwrap();
        assert_eq!(got.left_out, 6);
        assert_eq!(
            got.long,
            [
                Holding {
                    symbol: "AAPL".into(),
                    qty: 10.0,
                    available: Some(7.0)
                },
                Holding {
                    symbol: "SPY".into(),
                    qty: 3.0,
                    available: Some(0.0)
                },
                Holding {
                    symbol: "BRK.B".into(),
                    qty: 2.0,
                    available: None
                },
            ]
        );
    }

    #[test]
    fn orders_keep_their_remark_and_exchange_and_other_sides_read_as_other() {
        let o = |side: &str, code: &str, status: &str| json!({"side": side, "order_type": "LIMIT", "order_status": status, "order_id": "2024030100000001", "code": code, "exchange": "US", "security_type": "STOCK", "qty": "100", "price": "180.000", "create_time": 1709251200000000i64, "dealt_qty": "40", "remark": "jz-ml-0123456789abcdef", "session": "RTH"});
        let mut list = vec![
            o("SELL", "US.AAPL", "FILLED_PART"),
            o("BUY", "US.AAPL", "CANCELLED_ALL"),
            o("BUY", "US.AAPL", "SOMETHING_NEW"),
            o("SELL", "HK.00700", "SUBMITTED"),
        ];
        let mut odd = o("BUY", "US.AAPL", "SUBMITTED");
        odd["side"] = json!(["SELL", "SHORT"].join("_"));
        list.push(odd);
        let mut out = Orders::default();
        add_orders(&list, &mut out).unwrap();
        assert_eq!(out.left_out, 1);
        let sides: Vec<_> = out.orders.iter().map(|o| o.side).collect();
        assert_eq!(
            sides,
            [
                Some(Side::Sell),
                Some(Side::Buy),
                Some(Side::Buy),
                Some(Side::Other)
            ]
        );
        assert_eq!(out.orders[0].status, "partially_filled");
        assert!(out.orders[1].ended);
        assert_eq!(out.orders[2].status, "SOMETHING_NEW");
        assert!(!out.orders[2].ended);
        assert_eq!(out.orders[0].exchange.as_deref(), Some("US"));
        assert_eq!(out.orders[0].tag, "jz-ml-0123456789abcdef");
        assert_eq!(out.orders[0].symbol, "AAPL");
        let mut bad = o("SELL", "US.AAPL", "SUBMITTED");
        bad.as_object_mut().unwrap().remove("remark");
        assert!(add_orders(&[bad], &mut Orders::default()).is_err());
    }

    fn listed(extra: Value) -> Value {
        let mut o = json!({"side": "BUY", "order_type": "LIMIT", "order_status": "SUBMITTED", "order_id": "FH1D5B797DAC864000", "code": "US.AAPL", "exchange": "US", "qty": "10", "price": "180.000", "create_time": 1709251200000000i64, "dealt_qty": "0", "remark": "jz-ml-0123456789abcdef"});
        for (k, v) in extra.as_object().unwrap() {
            o[k] = v.clone();
        }
        o
    }

    #[test]
    fn an_order_of_another_security_type_is_left_out_and_one_without_a_type_is_kept() {
        let list = [
            listed(json!({"security_type": "STOCK"})),
            listed(json!({"security_type": "FUND"})),
            listed(json!({"security_type": "OPTION"})),
            listed(json!({"security_type": "WARRANT"})),
            listed(json!({})),
            listed(json!({"security_type": null})),
        ];
        let mut out = Orders::default();
        add_orders(&list, &mut out).unwrap();
        assert_eq!((out.orders.len(), out.left_out), (4, 2));
        assert_eq!(out.orders[0].order_id, "FH1D5B797DAC864000");
        let bad_id = listed(json!({"order_id": "a/b"}));
        assert!(add_orders(&[bad_id], &mut Orders::default()).is_err());
    }

    #[test]
    fn an_average_price_left_out_or_empty_never_fails_an_order_and_a_bad_one_does() {
        let mut out = Orders::default();
        add_orders(
            &[
                listed(json!({})),
                listed(json!({"dealt_avg_price": ""})),
                listed(json!({"dealt_avg_price": null})),
                listed(json!({"dealt_avg_price": "0.000"})),
                listed(json!({"dealt_qty": "4", "dealt_avg_price": "181.25"})),
            ],
            &mut out,
        )
        .unwrap();
        let shown: Vec<_> = out.orders.iter().map(Order::shown_avg).collect();
        assert_eq!(shown, [None, None, None, None, Some(181.25)]);
        assert_eq!(out.orders[3].avg_price, Some(0.0));
        let bad = listed(json!({"dealt_avg_price": "abc"}));
        assert!(add_orders(&[bad], &mut Orders::default()).is_err());
    }

    #[test]
    fn fills_keep_only_plain_us_symbols_and_count_the_rest() {
        let f = |code: &str, side: &str| json!({"order_id": "FH1", "code": code, "trd_side": side, "qty": "3", "price": "10.5"});
        let got = fills(&[
            f("US.AAPL", "BUY"),
            f("HK.00700", "SELL"),
            f("US.AAPL261120C275000", "SELL"),
            f("US.MSFT", "SOMETHING"),
        ])
        .unwrap();
        assert_eq!(got.left_out, 2);
        assert_eq!(got.fills.len(), 2);
        assert_eq!(got.fills[0].symbol, "AAPL");
        assert_eq!(got.fills[1].side, Some(Side::Other));
        assert!(got.fills.iter().all(|x| !x.symbol.starts_with("US.")));
        assert!(fills(&[json!({"order_id": "1", "code": "US.A"})]).is_err());
    }

    #[test]
    fn rows_sharing_a_card_number_are_grouped_and_the_number_is_never_kept() {
        let row = |id: u64, card: Value, markets: Value| json!({"account_id": id, "account_id_str": id.to_string(), "security_firm": "FUTUINC", "enable_market": markets, "univs_account_card_number": card, "acc_type": "margin"});
        let d = json!({"accounts": [
            row(281756476993718572, json!("1001283068381087"), json!([2])),
            row(281756476993711059, json!("1001283068381087"), json!([5, 99])),
            row(281756476993710001, json!(""), json!([1])),
            row(281756476993710002, json!(""), json!([1])),
            row(281756476993710003, json!(null), json!([2])),
            row(281756476993710004, json!("2002"), json!([2])),
            row(281756476993710005, json!("2002"), json!([2])),
        ]});
        let a = accounts(&d).unwrap();
        let groups: Vec<_> = a.accounts.iter().map(|x| x.group).collect();
        assert_eq!(
            groups,
            [Some(1), Some(1), None, None, None, Some(2), Some(2)]
        );
        assert_eq!(a.accounts[0].market_words(), "US stocks");
        assert_eq!(a.accounts[1].market_words(), "futures, market 99");
        assert!(a.accounts[0].usable() && !a.accounts[1].usable());
        let shown = format!("{a:?}");
        assert!(!shown.contains("1001283068381087") && !shown.contains("2002"));
        assert_eq!(market_word(17), "event contracts");
        assert_eq!(market_word(3), "market 3");
    }

    #[test]
    fn a_page_without_completed_or_with_an_odd_flag_is_not_whole() {
        assert!(page(&json!({"orders": []}), "orders").is_err());
        assert!(
            page(
                &json!({"orders": [], "completed": false, "page_flag": "a/b"}),
                "orders"
            )
            .is_err()
        );
        assert!(
            page(
                &json!({"orders": [], "completed": false, "page_flag": ""}),
                "orders"
            )
            .is_err()
        );
        let d = json!({"orders": [], "completed": false, "page_flag": "p2"});
        assert_eq!(page(&d, "orders").unwrap().1.as_deref(), Some("p2"));
        let d = json!({"orders": [], "completed": true, "page_flag": ""});
        assert_eq!(page(&d, "orders").unwrap().1, None);
    }

    #[test]
    fn fees_read_whole_or_not_at_all() {
        let d = json!({"order_id": "1", "currency": "USD", "total_fee": "0.01", "fees": [{"type": "SEC Fee", "amount": "0.01"}]});
        let f = fees(&d).unwrap();
        assert_eq!(f.total, 0.01);
        assert_eq!(f.parts, [("SEC Fee".to_string(), 0.01)]);
        assert!(fees(&json!({"currency": "USD", "total_fee": "0.01"})).is_err());
    }
}
