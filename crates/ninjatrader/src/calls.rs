use serde_json::{Value, json};

use crate::shapes::{self, Account, CashBalance, Contract, Fill, Order, Position, Product};
use crate::spec::{OrderSpec, account_spec_ok, cl_ord_id_ok, symbol_ok};
use crate::{Call, Client, Fail};

fn not_sent(f: Fail) -> String {
    match f {
        Fail::NotSent(w) => format!("not asked: {w}"),
        Fail::Lost(w) => format!("no answer from NinjaTrader: {w}"),
    }
}

fn positive_id(what: &str, id: i64) -> Result<(), String> {
    if id > 0 {
        Ok(())
    } else {
        Err(format!("{what} must be positive; not asked"))
    }
}

fn suggest_ok(q: &str) -> bool {
    (1..=32).contains(&q.len())
        && !q.contains("..")
        && q.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    Accepted {
        cl_ord_id: String,
        order_id: Option<i64>,
    },
    Refused {
        status: u16,
        words: String,
    },
    NotSent(String),
    Unclear {
        cl_ord_id: String,
        why: String,
    },
}

impl std::fmt::Display for Placed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Placed::Accepted { .. } => f.write_str("accepted by NinjaTrader demo"),
            Placed::Refused { status, words } => {
                write!(f, "refused: NinjaTrader answered {status}: {words}")
            }
            Placed::NotSent(w) => write!(f, "not sent: {w}"),
            Placed::Unclear { why, .. } => {
                write!(f, "unclear, read it by clOrdId: {why}")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cancel {
    Asked,
    Refused { status: u16, words: String },
    NotSent(String),
    Unclear(String),
}

impl std::fmt::Display for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Cancel::Asked => f.write_str("cancel asked"),
            Cancel::Refused { status, words } => {
                write!(f, "cancel refused: NinjaTrader answered {status}: {words}")
            }
            Cancel::NotSent(w) => write!(f, "cancel not asked: {w}"),
            Cancel::Unclear(w) => write!(f, "cancel unclear, read the order: {w}"),
        }
    }
}

impl Client {
    fn clean<T>(&self, r: Result<T, String>) -> Result<T, String> {
        r.map_err(|e| self.scrub(&e))
    }

    fn scrub_value(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.scrub(s),
            Value::Array(items) => {
                for x in items {
                    self.scrub_value(x);
                }
            }
            Value::Object(map) => {
                for x in map.values_mut() {
                    self.scrub_value(x);
                }
            }
            _ => {}
        }
    }

    fn read_json(
        &self,
        call: Call,
        query: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<Option<Value>, String> {
        let r = self.send(call, query, body).map_err(not_sent)?;
        if r.status == 404 {
            return Ok(None);
        }
        if r.status == 429 {
            return Err("NinjaTrader is busy, try again".into());
        }
        if !(200..300).contains(&r.status) {
            return Err(format!(
                "NinjaTrader answered {}: {}",
                r.status,
                self.said(&r.body)
            ));
        }
        let mut v: Value = serde_json::from_str(&r.body)
            .map_err(|_| "NinjaTrader's answer was not JSON".to_string())?;
        self.scrub_value(&mut v);
        Ok(Some(v))
    }

    fn read_found(
        &self,
        call: Call,
        query: &[(&str, &str)],
        body: Option<String>,
    ) -> Result<Value, String> {
        self.read_json(call, query, body)?
            .ok_or_else(|| format!("NinjaTrader answered 404 to {}", call.path()))
    }

    pub fn accounts(&self) -> Result<Vec<Account>, String> {
        self.clean(shapes::accounts(&self.read_found(
            Call::Accounts,
            &[],
            None,
        )?))
    }

    pub fn cash_balance(&self, account_id: i64) -> Result<CashBalance, String> {
        positive_id("account_id", account_id)?;
        let body = json!({ "accountId": account_id }).to_string();
        self.clean(shapes::cash_balance(&self.read_found(
            Call::CashBalance,
            &[],
            Some(body),
        )?))
    }

    pub fn contract_find(&self, name: &str) -> Result<Option<Contract>, String> {
        let sym = name.trim();
        if !symbol_ok(sym) {
            return Err("not a valid futures contract symbol; not asked".into());
        }
        let Some(v) = self.read_json(Call::ContractFind, &[("name", sym)], None)? else {
            return Ok(None);
        };
        if v.is_null() || v.as_object().is_some_and(|o| o.is_empty()) {
            return Ok(None);
        }
        self.clean(shapes::contract(&v)).map(Some)
    }

    pub fn contract_suggest(&self, query: &str) -> Result<Vec<Contract>, String> {
        let q = query.trim();
        if !suggest_ok(q) {
            return Err("not a valid contract search term; not asked".into());
        }
        self.clean(shapes::contracts(&self.read_found(
            Call::ContractSuggest,
            &[("t", q)],
            None,
        )?))
    }

    pub fn product_find(&self, name: &str) -> Result<Option<Product>, String> {
        let sym = name.trim();
        if !symbol_ok(sym) {
            return Err("not a valid product symbol; not asked".into());
        }
        let Some(v) = self.read_json(Call::ProductFind, &[("name", sym)], None)? else {
            return Ok(None);
        };
        if v.is_null() || v.as_object().is_some_and(|o| o.is_empty()) {
            return Ok(None);
        }
        self.clean(shapes::product(&v)).map(Some)
    }

    pub fn positions(&self) -> Result<Vec<Position>, String> {
        self.clean(shapes::positions(&self.read_found(
            Call::Positions,
            &[],
            None,
        )?))
    }

    pub fn orders(&self) -> Result<Vec<Order>, String> {
        self.clean(shapes::orders(&self.read_found(Call::Orders, &[], None)?))
    }

    pub fn order_by_id(&self, order_id: i64) -> Result<Option<Order>, String> {
        positive_id("order_id", order_id)?;
        let id_s = order_id.to_string();
        let Some(v) = self.read_json(Call::OrderItem, &[("id", &id_s)], None)? else {
            return Ok(None);
        };
        if v.is_null() || v.as_object().is_some_and(|o| o.is_empty()) {
            return Ok(None);
        }
        self.clean(shapes::order(&v)).map(Some)
    }

    pub fn order_by_cl_ord_id(&self, cl_ord_id: &str) -> Result<Option<Order>, String> {
        if !cl_ord_id_ok(cl_ord_id) {
            return Err("not a valid clOrdId; not asked".into());
        }
        let all = self.orders()?;
        Ok(all
            .into_iter()
            .find(|o| o.cl_ord_id.as_deref() == Some(cl_ord_id)))
    }

    pub fn fills(&self) -> Result<Vec<Fill>, String> {
        self.clean(shapes::fills(&self.read_found(Call::Fills, &[], None)?))
    }

    pub fn place(&self, account_id: i64, account_spec: &str, spec: &OrderSpec) -> Placed {
        if let Err(w) = positive_id("account_id", account_id) {
            return Placed::NotSent(w);
        }
        if !account_spec_ok(account_spec) {
            return Placed::NotSent("not a valid NinjaTrader account_spec; not asked".into());
        }
        let cid = spec.cl_ord_id().to_string();
        if !self.spend_cl_ord_id(&cid) {
            return Placed::NotSent(
                "this clOrdId was sent once already; read it by clOrdId".into(),
            );
        }
        let unclear = |why: String| Placed::Unclear {
            cl_ord_id: cid.clone(),
            why,
        };
        let body = spec.body(account_id, account_spec, self.creds().custom_tag50());
        let r = match self.send(Call::Place, &[], Some(body)) {
            Err(Fail::NotSent(w)) => return Placed::NotSent(w),
            Err(Fail::Lost(w)) => return unclear(w),
            Ok(r) => r,
        };
        let said = || self.said(&r.body);
        match r.status {
            200..=299 => match serde_json::from_str::<Value>(&r.body) {
                Ok(mut v) => {
                    self.scrub_value(&mut v);
                    match shapes::place_answer(&v) {
                        Ok(Some(order_id)) => Placed::Accepted {
                            cl_ord_id: cid,
                            order_id: Some(order_id),
                        },
                        Ok(None) => unclear(format!(
                            "NinjaTrader answered {} without an orderId: {}",
                            r.status,
                            said()
                        )),
                        Err(reason) => Placed::Refused {
                            status: r.status,
                            words: self.scrub(&reason),
                        },
                    }
                }
                Err(_) => unclear("NinjaTrader's answer to the order did not read".into()),
            },
            408 | 409 => unclear(format!("NinjaTrader answered {}: {}", r.status, said())),
            400..=499 => Placed::Refused {
                status: r.status,
                words: said(),
            },
            s => unclear(format!("NinjaTrader answered {s}: {}", said())),
        }
    }

    pub fn cancel(&self, order_id: i64) -> Cancel {
        if let Err(w) = positive_id("order_id", order_id) {
            return Cancel::NotSent(w);
        }
        let mut obj = json!({
            "orderId": order_id,
            "isAutomated": false,
        });
        if let (Value::Object(m), Some(tag)) = (&mut obj, self.creds().custom_tag50()) {
            m.insert("customTag50".into(), json!(tag));
        }
        let r = match self.send(Call::Cancel, &[], Some(obj.to_string())) {
            Err(Fail::NotSent(w)) => return Cancel::NotSent(w),
            Err(Fail::Lost(w)) => return Cancel::Unclear(w),
            Ok(r) => r,
        };
        let said = || self.said(&r.body);
        match r.status {
            200..=299 => {
                if let Ok(v) = serde_json::from_str::<Value>(&r.body)
                    && let Err(reason) = shapes::place_answer(&v)
                {
                    return Cancel::Refused {
                        status: r.status,
                        words: self.scrub(&reason),
                    };
                }
                Cancel::Asked
            }
            408 => Cancel::Unclear(format!("NinjaTrader answered 408: {}", said())),
            400..=499 => Cancel::Refused {
                status: r.status,
                words: said(),
            },
            s => Cancel::Unclear(format!("NinjaTrader answered {s}: {}", said())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::shapes::{OrderStatus, Side};
    use crate::spec::{Draft, OrderType, TimeInForce};
    use crate::testing::{Canned, FakeClock, PASS, SEC, creds, token_json};

    fn ready_client() -> (Client, Arc<Canned>) {
        let clock = Arc::new(FakeClock::new());
        let canned = Arc::new(Canned::default());
        canned.push(
            Call::AuthToken,
            200,
            &token_json("2026-12-06T16:00:00Z", "TOK-LIVE-TEST"),
        );
        (
            Client::with_clock(creds(), canned.clone(), clock, false),
            canned,
        )
    }

    fn sample_spec(cid: &str) -> OrderSpec {
        OrderSpec::new(&Draft {
            symbol: "NESZ6",
            side: Side::Buy,
            order_type: OrderType::Limit,
            qty: 2,
            price: Some("5950.25"),
            stop_price: None,
            time_in_force: TimeInForce::Day,
            cl_ord_id: cid,
        })
        .unwrap()
    }

    #[test]
    fn reads_accounts_balance_contracts_products_positions_orders_and_fills() {
        let (c, t) = ready_client();
        t.push(
            Call::Accounts,
            200,
            r#"[{"id":101,"name":"DEMO101","accountType":"Customer","active":true}]"#,
        );
        t.push(
            Call::CashBalance,
            200,
            r#"{"accountId":101,"totalCashValue":50000,"netLiq":50120.5,"openPnL":120.5}"#,
        );
        t.push(
            Call::ContractFind,
            200,
            r#"{"id":9001,"name":"NESZ6","productId":77,"providerTickSize":0.25}"#,
        );
        t.push(
            Call::ProductFind,
            200,
            r#"{"id":77,"name":"NES","description":"E-nano S&P 500","tickSize":0.25,"valuePerPoint":0.5}"#,
        );
        t.push(
            Call::Positions,
            200,
            r#"[{"id":1,"accountId":101,"contractId":9001,"netPos":2,"netPrice":5950.25,"bought":2,"sold":0}]"#,
        );
        t.push(
            Call::Fills,
            200,
            r#"[{"id":88,"orderId":501,"contractId":9001,"action":"Buy","qty":2,"price":5950.25}]"#,
        );

        let accts = c.accounts().unwrap();
        assert_eq!(accts.len(), 1);
        assert_eq!(accts[0].name, "DEMO101");

        let bal = c.cash_balance(101).unwrap();
        assert_eq!(bal.net_liq.as_deref(), Some("50120.5"));

        let con = c.contract_find("NESZ6").unwrap().unwrap();
        assert_eq!(con.id, 9001);

        let prod = c.product_find("NES").unwrap().unwrap();
        assert_eq!(prod.value_per_point.as_deref(), Some("0.5"));

        let pos = c.positions().unwrap();
        assert_eq!(pos[0].net_pos, 2);

        let fills = c.fills().unwrap();
        assert_eq!(fills[0].qty, 2);

        assert_eq!(t.count(Call::AuthToken), 1);
    }

    #[test]
    fn place_spends_cl_ord_id_and_never_resends() {
        let (c, t) = ready_client();
        t.push(Call::Place, 200, r#"{"orderId":501}"#);
        let spec = sample_spec("me-once-1");

        let first = c.place(101, "DEMO101", &spec);
        assert_eq!(
            first,
            Placed::Accepted {
                cl_ord_id: "me-once-1".into(),
                order_id: Some(501)
            }
        );

        let second = c.place(101, "DEMO101", &spec);
        assert!(matches!(second, Placed::NotSent(_)), "{second:?}");
        assert_eq!(t.count(Call::Place), 1);
    }

    #[test]
    fn unclear_place_reads_back_by_cl_ord_id_without_resending() {
        let (c, t) = ready_client();
        t.push_fail(Call::Place, Fail::Lost("timed out".into()));
        t.push(
            Call::Orders,
            200,
            r#"[{"id":502,"accountId":101,"contractId":9001,"clOrdId":"me-unclear-1","action":"Buy","ordStatus":"Working","orderQty":2}]"#,
        );
        let spec = sample_spec("me-unclear-1");

        let res = c.place(101, "DEMO101", &spec);
        assert!(matches!(res, Placed::Unclear { .. }), "{res:?}");

        assert!(matches!(c.place(101, "DEMO101", &spec), Placed::NotSent(_)));
        assert_eq!(t.count(Call::Place), 1);

        let found = c.order_by_cl_ord_id("me-unclear-1").unwrap().unwrap();
        assert_eq!(found.id, 502);
        assert_eq!(found.status, OrderStatus::Working);
    }

    #[test]
    fn http_409_on_place_is_unclear_and_requires_cl_ord_id_readback() {
        let (c, t) = ready_client();
        t.push(
            Call::Place,
            409,
            r#"{"errorText":"duplicate clOrdId conflict"}"#,
        );
        t.push(
            Call::Orders,
            200,
            r#"[{"id":509,"accountId":101,"contractId":9001,"clOrdId":"me-409-1","action":"Buy","ordStatus":"Working","orderQty":2}]"#,
        );
        let spec = sample_spec("me-409-1");

        let res = c.place(101, "DEMO101", &spec);
        match res {
            Placed::Unclear { cl_ord_id, why } => {
                assert_eq!(cl_ord_id, "me-409-1");
                assert!(why.contains("409"), "{why}");
            }
            other => panic!("expected Unclear on 409, got {other:?}"),
        }
        assert!(matches!(c.place(101, "DEMO101", &spec), Placed::NotSent(_)));
        assert_eq!(t.count(Call::Place), 1);

        let found = c.order_by_cl_ord_id("me-409-1").unwrap().unwrap();
        assert_eq!(found.id, 509);
    }

    #[test]
    fn place_and_cancel_scrub_secrets_and_handle_refusals_and_captcha() {
        let (c, t) = ready_client();
        t.push(
            Call::Place,
            200,
            &format!(r#"{{"failureText":"Insufficient margin for {PASS} {SEC}"}}"#),
        );
        let r = c.place(101, "DEMO101", &sample_spec("me-ref-1"));
        match r {
            Placed::Refused { status: 200, words } => {
                assert!(!words.contains(PASS), "{words}");
                assert!(!words.contains(SEC), "{words}");
                assert!(words.contains("Insufficient margin"), "{words}");
            }
            other => panic!("expected Refused, got {other:?}"),
        }

        t.push(Call::Cancel, 200, r#"{"commandId":900}"#);
        assert_eq!(c.cancel(501), Cancel::Asked);

        t.push(
            Call::Cancel,
            200,
            r#"{"p-ticket":"z","p-time":60,"p-captcha":true}"#,
        );
        let cap = c.cancel(502);
        assert!(
            matches!(cap, Cancel::NotSent(ref w) if w.contains("CAPTCHA")),
            "{cap:?}"
        );
        assert!(c.captcha_locked());
    }
}
