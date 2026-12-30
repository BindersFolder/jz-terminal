use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{Duration as ChronoDuration, Utc};
use serde_json::{Value, json};

use crate::{Call, Fail, Headers, Req, Resp, Transport};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub call: Call,
    pub method: String,
    pub url: String,
    pub body: Option<String>,
}

#[derive(Debug, Clone)]
pub enum NextOutcome {
    Refuse {
        status: u16,
        reason: String,
    },
    Penalty {
        wait_secs: u64,
        captcha: bool,
        message: String,
    },
    LostAfterAccept,
    LostBeforeAccept,
}

#[derive(Debug, Clone)]
struct FakeContract {
    id: i64,
    name: String,
    product_id: i64,
    product_name: String,
    description: String,
    tick_size: &'static str,
    value_per_point: &'static str,
}

#[derive(Debug, Clone)]
struct FakeOrder {
    id: i64,
    account_id: i64,
    contract_id: i64,
    cl_ord_id: String,
    action: String,
    ord_status: String,
    order_qty: i64,
    order_type: String,
    price: Option<f64>,
    stop_price: Option<f64>,
    time_in_force: String,
}

struct State {
    next_order_id: i64,
    token_seq: u64,
    active_token: Option<String>,
    accounts: Vec<Value>,
    balances: HashMap<i64, Value>,
    contracts: Vec<FakeContract>,
    orders: Vec<FakeOrder>,
    positions: Vec<Value>,
    fills: Vec<Value>,
    recorded: Vec<Recorded>,
    next_place: Option<NextOutcome>,
    next_auth: Option<NextOutcome>,
}

pub struct Fake {
    state: Mutex<State>,
}

impl Default for Fake {
    fn default() -> Self {
        Self::new()
    }
}

impl Fake {
    pub fn new() -> Self {
        let mut balances = HashMap::new();
        balances.insert(
            1001,
            json!({
                "accountId": 1001,
                "totalCashValue": 50000.0,
                "netLiq": 50000.0,
                "openPnL": 0.0,
                "realizedPnL": 0.0,
                "initialMargin": 0.0,
                "maintenanceMargin": 0.0
            }),
        );
        let contracts = vec![
            FakeContract {
                id: 9001,
                name: "NESZ6".into(),
                product_id: 701,
                product_name: "NES".into(),
                description: "CME E-nano S&P 500".into(),
                tick_size: "0.25",
                value_per_point: "0.5",
            },
            FakeContract {
                id: 9002,
                name: "NNQZ6".into(),
                product_id: 702,
                product_name: "NNQ".into(),
                description: "CME E-nano Nasdaq-100".into(),
                tick_size: "0.25",
                value_per_point: "0.2",
            },
            FakeContract {
                id: 9003,
                name: "NVDAZ6".into(),
                product_id: 703,
                product_name: "NVDA".into(),
                description: "CME Single Stock Future NVDA".into(),
                tick_size: "0.01",
                value_per_point: "100",
            },
            FakeContract {
                id: 9004,
                name: "BITZ6".into(),
                product_id: 704,
                product_name: "BIT".into(),
                description: "Coinbase Derivatives Nano Bitcoin".into(),
                tick_size: "5",
                value_per_point: "0.01",
            },
            FakeContract {
                id: 9005,
                name: "BIP".into(),
                product_id: 705,
                product_name: "BIP".into(),
                description: "Coinbase Derivatives Nano Bitcoin Perp".into(),
                tick_size: "5",
                value_per_point: "0.01",
            },
        ];
        Self {
            state: Mutex::new(State {
                next_order_id: 5000,
                token_seq: 0,
                active_token: None,
                accounts: vec![json!({
                    "id": 1001,
                    "name": "DEMO1001",
                    "accountType": "Customer",
                    "active": true,
                    "marginAccountType": "Speculator"
                })],
                balances,
                contracts,
                orders: Vec::new(),
                positions: Vec::new(),
                fills: Vec::new(),
                recorded: Vec::new(),
                next_place: None,
                next_auth: None,
            }),
        }
    }

    pub fn arc() -> Arc<Self> {
        Arc::new(Self::new())
    }

    pub fn set_next_place(&self, outcome: NextOutcome) {
        self.state.lock().expect("fake").next_place = Some(outcome);
    }

    pub fn set_next_auth(&self, outcome: NextOutcome) {
        self.state.lock().expect("fake").next_auth = Some(outcome);
    }

    pub fn recorded(&self) -> Vec<Recorded> {
        self.state.lock().expect("fake").recorded.clone()
    }

    fn issue_token(st: &mut State) -> Resp {
        st.token_seq += 1;
        let tok = format!("FAKE-DEMO-TOKEN-{}", st.token_seq);
        st.active_token = Some(tok.clone());
        let exp = (Utc::now() + ChronoDuration::minutes(80)).to_rfc3339();
        Resp {
            status: 200,
            body: json!({
                "accessToken": tok,
                "mdAccessToken": format!("FAKE-MD-TOKEN-{}", st.token_seq),
                "expirationTime": exp,
                "userId": 4242,
                "userStatus": "Active"
            })
            .to_string(),
        }
    }

    fn penalty_resp(wait_secs: u64, captcha: bool, message: String) -> Resp {
        Resp {
            status: 200,
            body: json!({
                "p-ticket": "fake-ticket-1",
                "p-time": wait_secs,
                "p-captcha": captcha,
                "p-message": message
            })
            .to_string(),
        }
    }
}

impl Transport for Fake {
    fn call(&self, req: &Req, headers: &Headers) -> Result<Resp, Fail> {
        let mut st = self.state.lock().expect("fake");
        let rec_body = if req.call == Call::AuthToken {
            None
        } else {
            req.body.as_ref().map(|b| b.as_str().to_string())
        };
        st.recorded.push(Recorded {
            call: req.call,
            method: req.method().into(),
            url: req.url(),
            body: rec_body,
        });

        match req.call {
            Call::AuthToken => {
                if let Some(next) = st.next_auth.take() {
                    return match next {
                        NextOutcome::Refuse { status, reason } => Ok(Resp {
                            status,
                            body: json!({"errorText": reason}).to_string(),
                        }),
                        NextOutcome::Penalty {
                            wait_secs,
                            captcha,
                            message,
                        } => Ok(Self::penalty_resp(wait_secs, captcha, message)),
                        NextOutcome::LostBeforeAccept | NextOutcome::LostAfterAccept => {
                            Err(Fail::Lost("simulated connection drop".into()))
                        }
                    };
                }
                return Ok(Self::issue_token(&mut st));
            }
            Call::RenewToken => {
                let want = st.active_token.as_deref().map(|t| format!("Bearer {t}"));
                if headers.get("Authorization") != want.as_deref() {
                    return Ok(Resp {
                        status: 401,
                        body: json!({"errorText": "unauthorized"}).to_string(),
                    });
                }
                return Ok(Self::issue_token(&mut st));
            }
            _ => {
                let want = st.active_token.as_deref().map(|t| format!("Bearer {t}"));
                if headers.get("Authorization") != want.as_deref() {
                    return Ok(Resp {
                        status: 401,
                        body: json!({"errorText": "unauthorized"}).to_string(),
                    });
                }
            }
        }

        match req.call {
            Call::Accounts => Ok(Resp {
                status: 200,
                body: Value::Array(st.accounts.clone()).to_string(),
            }),
            Call::CashBalance => {
                let v: Value =
                    serde_json::from_str(req.body.as_deref().map_or("{}", |s| s.as_str()))
                        .unwrap_or(Value::Null);
                let id = v.get("accountId").and_then(Value::as_i64).unwrap_or(0);
                match st.balances.get(&id) {
                    Some(b) => Ok(Resp {
                        status: 200,
                        body: b.to_string(),
                    }),
                    None => Ok(Resp {
                        status: 404,
                        body: json!({"errorText": "account not found"}).to_string(),
                    }),
                }
            }
            Call::ContractFind => {
                let name = req.query.first().map(|(_, v)| v.as_str()).unwrap_or("");
                match st.contracts.iter().find(|c| c.name == name) {
                    Some(c) => Ok(Resp {
                        status: 200,
                        body: json!({
                            "id": c.id,
                            "name": c.name,
                            "productId": c.product_id,
                            "status": "Verified",
                            "providerTickSize": c.tick_size
                        })
                        .to_string(),
                    }),
                    None => Ok(Resp {
                        status: 404,
                        body: json!({"errorText": "contract not found"}).to_string(),
                    }),
                }
            }
            Call::ContractSuggest => {
                let q = req
                    .query
                    .first()
                    .map(|(_, v)| v.to_ascii_uppercase())
                    .unwrap_or_default();
                let hits: Vec<Value> = st
                    .contracts
                    .iter()
                    .filter(|c| c.name.contains(&q) || c.product_name.contains(&q))
                    .map(|c| {
                        json!({
                            "id": c.id,
                            "name": c.name,
                            "productId": c.product_id,
                            "status": "Verified",
                            "providerTickSize": c.tick_size
                        })
                    })
                    .collect();
                Ok(Resp {
                    status: 200,
                    body: Value::Array(hits).to_string(),
                })
            }
            Call::ProductFind => {
                let name = req.query.first().map(|(_, v)| v.as_str()).unwrap_or("");
                match st.contracts.iter().find(|c| c.product_name == name) {
                    Some(c) => Ok(Resp {
                        status: 200,
                        body: json!({
                            "id": c.product_id,
                            "name": c.product_name,
                            "description": c.description,
                            "productType": "Futures",
                            "tickSize": c.tick_size,
                            "valuePerPoint": c.value_per_point,
                            "status": "Verified"
                        })
                        .to_string(),
                    }),
                    None => Ok(Resp {
                        status: 404,
                        body: json!({"errorText": "product not found"}).to_string(),
                    }),
                }
            }
            Call::Positions => Ok(Resp {
                status: 200,
                body: Value::Array(st.positions.clone()).to_string(),
            }),
            Call::Orders => {
                let list: Vec<Value> = st
                    .orders
                    .iter()
                    .map(|o| {
                        json!({
                            "id": o.id,
                            "accountId": o.account_id,
                            "contractId": o.contract_id,
                            "clOrdId": o.cl_ord_id,
                            "action": o.action,
                            "ordStatus": o.ord_status,
                            "orderQty": o.order_qty,
                            "orderType": o.order_type,
                            "price": o.price,
                            "stopPrice": o.stop_price,
                            "timeInForce": o.time_in_force
                        })
                    })
                    .collect();
                Ok(Resp {
                    status: 200,
                    body: Value::Array(list).to_string(),
                })
            }
            Call::OrderItem => {
                let id: i64 = req
                    .query
                    .first()
                    .and_then(|(_, v)| v.parse().ok())
                    .unwrap_or(0);
                match st.orders.iter().find(|o| o.id == id) {
                    Some(o) => Ok(Resp {
                        status: 200,
                        body: json!({
                            "id": o.id,
                            "accountId": o.account_id,
                            "contractId": o.contract_id,
                            "clOrdId": o.cl_ord_id,
                            "action": o.action,
                            "ordStatus": o.ord_status,
                            "orderQty": o.order_qty,
                            "orderType": o.order_type,
                            "price": o.price,
                            "stopPrice": o.stop_price,
                            "timeInForce": o.time_in_force
                        })
                        .to_string(),
                    }),
                    None => Ok(Resp {
                        status: 404,
                        body: json!({"errorText": "order not found"}).to_string(),
                    }),
                }
            }
            Call::Fills => Ok(Resp {
                status: 200,
                body: Value::Array(st.fills.clone()).to_string(),
            }),
            Call::Place => {
                let outcome = st.next_place.take();
                if let Some(NextOutcome::Refuse { status, reason }) = outcome {
                    return Ok(Resp {
                        status,
                        body: json!({"failureText": reason}).to_string(),
                    });
                }
                if let Some(NextOutcome::Penalty {
                    wait_secs,
                    captcha,
                    message,
                }) = outcome
                {
                    return Ok(Self::penalty_resp(wait_secs, captcha, message));
                }
                if matches!(outcome, Some(NextOutcome::LostBeforeAccept)) {
                    return Err(Fail::Lost("timed out before acceptance".into()));
                }
                let v: Value =
                    serde_json::from_str(req.body.as_deref().map_or("{}", |s| s.as_str()))
                        .unwrap_or(Value::Null);
                let sym = v.get("symbol").and_then(Value::as_str).unwrap_or("");
                let Some(contract_id) = st.contracts.iter().find(|c| c.name == sym).map(|c| c.id)
                else {
                    return Ok(Resp {
                        status: 200,
                        body: json!({"failureText": "unknown contract"}).to_string(),
                    });
                };
                st.next_order_id += 1;
                let id = st.next_order_id;
                let ord = FakeOrder {
                    id,
                    account_id: v.get("accountId").and_then(Value::as_i64).unwrap_or(1001),
                    contract_id,
                    cl_ord_id: v
                        .get("clOrdId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    action: v
                        .get("action")
                        .and_then(Value::as_str)
                        .unwrap_or("Buy")
                        .to_string(),
                    ord_status: "Working".into(),
                    order_qty: v.get("orderQty").and_then(Value::as_i64).unwrap_or(1),
                    order_type: v
                        .get("orderType")
                        .and_then(Value::as_str)
                        .unwrap_or("Market")
                        .to_string(),
                    price: v.get("price").and_then(Value::as_f64),
                    stop_price: v.get("stopPrice").and_then(Value::as_f64),
                    time_in_force: v
                        .get("timeInForce")
                        .and_then(Value::as_str)
                        .unwrap_or("Day")
                        .to_string(),
                };
                st.orders.push(ord);
                if matches!(outcome, Some(NextOutcome::LostAfterAccept)) {
                    return Err(Fail::Lost("timed out after acceptance".into()));
                }
                Ok(Resp {
                    status: 200,
                    body: json!({"orderId": id}).to_string(),
                })
            }
            Call::Cancel => {
                let v: Value =
                    serde_json::from_str(req.body.as_deref().map_or("{}", |s| s.as_str()))
                        .unwrap_or(Value::Null);
                let id = v.get("orderId").and_then(Value::as_i64).unwrap_or(0);
                match st.orders.iter_mut().find(|o| o.id == id) {
                    Some(o) => {
                        o.ord_status = "Canceled".into();
                        Ok(Resp {
                            status: 200,
                            body: json!({"commandId": id + 10000}).to_string(),
                        })
                    }
                    None => Ok(Resp {
                        status: 200,
                        body: json!({"failureText": "order not found"}).to_string(),
                    }),
                }
            }
            Call::AuthToken | Call::RenewToken => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Client;
    use crate::calls::{Cancel, Placed};
    use crate::shapes::{OrderStatus, Side};
    use crate::spec::{Draft, OrderSpec, OrderType, TimeInForce};
    use crate::testing::{PASS, SEC, creds};

    #[test]
    fn full_demo_lifecycle_through_fake_without_recording_secrets() {
        let fake = Fake::arc();
        let c = Client::with(creds(), fake.clone());

        let accts = c.accounts().unwrap();
        assert_eq!(accts[0].id, 1001);
        assert_eq!(
            c.cash_balance(1001).unwrap().net_liq.as_deref(),
            Some("50000.0")
        );

        assert_eq!(c.contract_find("NESZ6").unwrap().unwrap().id, 9001);
        assert_eq!(c.contract_find("NVDAZ6").unwrap().unwrap().id, 9003);
        assert_eq!(c.contract_find("BIP").unwrap().unwrap().id, 9005);
        assert_eq!(
            c.product_find("NES")
                .unwrap()
                .unwrap()
                .value_per_point
                .as_deref(),
            Some("0.5")
        );
        assert_eq!(c.contract_suggest("N").unwrap().len(), 3);

        let spec = OrderSpec::new(&Draft {
            symbol: "NESZ6",
            side: Side::Buy,
            order_type: OrderType::Limit,
            qty: 1,
            price: Some("5950.25"),
            stop_price: None,
            time_in_force: TimeInForce::Day,
            cl_ord_id: "me-demo-1",
        })
        .unwrap();
        let order_id = match c.place(1001, "DEMO1001", &spec) {
            Placed::Accepted {
                order_id: Some(id), ..
            } => id,
            other => panic!("expected Accepted, got {other:?}"),
        };
        assert_eq!(
            c.order_by_id(order_id).unwrap().unwrap().status,
            OrderStatus::Working
        );
        assert_eq!(c.cancel(order_id), Cancel::Asked);
        assert_eq!(
            c.order_by_id(order_id).unwrap().unwrap().status,
            OrderStatus::Canceled
        );

        fake.set_next_place(NextOutcome::LostAfterAccept);
        let spec2 = OrderSpec::new(&Draft {
            symbol: "NVDAZ6",
            side: Side::Buy,
            order_type: OrderType::Market,
            qty: 1,
            price: None,
            stop_price: None,
            time_in_force: TimeInForce::Day,
            cl_ord_id: "me-demo-2",
        })
        .unwrap();
        assert!(matches!(
            c.place(1001, "DEMO1001", &spec2),
            Placed::Unclear { .. }
        ));
        let found = c.order_by_cl_ord_id("me-demo-2").unwrap().unwrap();
        assert_eq!(found.contract_id, Some(9003));

        for rec in fake.recorded() {
            assert!(
                rec.url.starts_with("https://demo.tradovateapi.com/v1/"),
                "{}",
                rec.url
            );
            let body_s = rec.body.as_deref().unwrap_or("");
            assert!(!body_s.contains(PASS));
            assert!(!body_s.contains(SEC));
        }
    }
}
