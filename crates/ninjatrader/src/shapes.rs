use chrono::{DateTime, Utc};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn word(self) -> &'static str {
        match self {
            Side::Buy => "Buy",
            Side::Sell => "Sell",
        }
    }

    pub(crate) fn read(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "buy" => Some(Side::Buy),
            "sell" => Some(Side::Sell),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrderStatus {
    PendingNew,
    Working,
    Accepted,
    Filled,
    Canceled,
    Rejected,
    Expired,
    PendingCancel,
    Suspended,
    Other(String),
}

impl OrderStatus {
    pub(crate) fn read(s: &str) -> Self {
        match s {
            "PendingNew" => OrderStatus::PendingNew,
            "Working" => OrderStatus::Working,
            "Accepted" => OrderStatus::Accepted,
            "Filled" => OrderStatus::Filled,
            "Canceled" | "Cancelled" => OrderStatus::Canceled,
            "Rejected" => OrderStatus::Rejected,
            "Expired" => OrderStatus::Expired,
            "PendingCancel" => OrderStatus::PendingCancel,
            "Suspended" => OrderStatus::Suspended,
            other => OrderStatus::Other(clip(other)),
        }
    }

    pub fn word(&self) -> String {
        let w = match self {
            OrderStatus::PendingNew => "PendingNew",
            OrderStatus::Working => "Working",
            OrderStatus::Accepted => "Accepted",
            OrderStatus::Filled => "Filled",
            OrderStatus::Canceled => "Canceled",
            OrderStatus::Rejected => "Rejected",
            OrderStatus::Expired => "Expired",
            OrderStatus::PendingCancel => "PendingCancel",
            OrderStatus::Suspended => "Suspended",
            OrderStatus::Other(o) => return format!("unknown: {o}"),
        };
        w.to_string()
    }

    pub fn ended(&self) -> bool {
        matches!(
            self,
            OrderStatus::Filled
                | OrderStatus::Canceled
                | OrderStatus::Rejected
                | OrderStatus::Expired
        )
    }
}

/// Rate-limit penalty response (`p-ticket` / `p-time` / `p-captcha`) that
/// NinjaTrader may return inside an HTTP 200 JSON body or HTTP 429 body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Penalty {
    pub ticket: Option<String>,
    pub wait_secs: u64,
    pub captcha: bool,
    pub message: Option<String>,
}

pub struct TokenResp {
    pub access_token: Zeroizing<String>,
    pub md_access_token: Option<Zeroizing<String>>,
    pub expires_at: DateTime<Utc>,
    pub user_id: Option<i64>,
    pub user_status: Option<String>,
}

impl std::fmt::Debug for TokenResp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenResp")
            .field("access_token", &"[hidden]")
            .field(
                "md_access_token",
                &self.md_access_token.as_ref().map(|_| "[hidden]"),
            )
            .field("expires_at", &self.expires_at)
            .field("user_id", &self.user_id)
            .field("user_status", &self.user_status)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub account_type: String,
    pub active: bool,
    pub margin_account_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CashBalance {
    pub account_id: Option<i64>,
    pub total_cash_value: Option<String>,
    pub net_liq: Option<String>,
    pub open_pnl: Option<String>,
    pub realized_pnl: Option<String>,
    pub initial_margin: Option<String>,
    pub maintenance_margin: Option<String>,
    pub week_realized_pnl: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contract {
    pub id: i64,
    pub name: String,
    pub contract_maturity_id: Option<i64>,
    pub product_id: Option<i64>,
    pub status: Option<String>,
    pub provider_tick_size: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub exchange_id: Option<i64>,
    pub product_type: Option<String>,
    pub tick_size: Option<String>,
    pub value_per_point: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub id: i64,
    pub account_id: i64,
    pub contract_id: i64,
    pub net_pos: i64,
    pub net_price: Option<String>,
    pub bought: i64,
    pub sold: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: i64,
    pub account_id: i64,
    pub contract_id: Option<i64>,
    pub cl_ord_id: Option<String>,
    pub side: Side,
    pub status: OrderStatus,
    pub order_qty: Option<i64>,
    pub order_type: Option<String>,
    pub price: Option<String>,
    pub stop_price: Option<String>,
    pub time_in_force: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fill {
    pub id: i64,
    pub order_id: i64,
    pub contract_id: Option<i64>,
    pub side: Option<Side>,
    pub qty: i64,
    pub price: String,
    pub timestamp: Option<String>,
}

pub(crate) fn clip(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(240)
        .collect();
    clean.trim().to_string()
}

pub(crate) fn words_full(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        for key in [
            "errorText",
            "p-message",
            "failureText",
            "message",
            "error",
            "failureReason",
        ] {
            if let Some(s) = v.get(key).and_then(Value::as_str)
                && !s.trim().is_empty()
            {
                return s.to_string();
            }
        }
    }
    body.to_string()
}

pub(crate) fn shape(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(_) => "bool".into(),
        Value::Number(_) => "number".into(),
        Value::String(_) => "string".into(),
        Value::Array(a) => match a.first() {
            Some(first) => format!("[{} (len {})]", shape(first), a.len()),
            None => "[]".into(),
        },
        Value::Object(m) => {
            let mut keys: Vec<&str> = m.keys().map(String::as_str).collect();
            keys.sort_unstable();
            let parts: Vec<String> = keys
                .into_iter()
                .take(16)
                .map(|k| format!("{k}:{}", kind(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "num",
        Value::String(_) => "str",
        Value::Array(_) => "arr",
        Value::Object(_) => "obj",
    }
}

fn text(v: &Value, k: &str) -> Option<String> {
    match &v[k] {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn int(v: &Value, k: &str) -> Option<i64> {
    match &v[k] {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn flag(v: &Value, k: &str) -> Option<bool> {
    v.get(k).and_then(Value::as_bool)
}

fn unread(what: &str, missing: &str, v: &Value) -> String {
    format!(
        "NinjaTrader's {what} was not in the form expected ({missing}); its shape: {}",
        shape(v)
    )
}

pub(crate) fn penalty(v: &Value) -> Option<Penalty> {
    let obj: &Map<String, Value> = v.as_object()?;
    let captcha = obj.get("p-captcha").and_then(Value::as_bool) == Some(true);
    let ticket = obj
        .get("p-ticket")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(clip);
    let p_time = obj.get("p-time").and_then(Value::as_u64);
    if !captcha && ticket.is_none() && p_time.is_none() {
        return None;
    }
    let message = obj
        .get("p-message")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(clip);
    Some(Penalty {
        ticket,
        wait_secs: p_time.unwrap_or(60).clamp(1, 3600),
        captcha,
        message,
    })
}

pub(crate) fn token(v: &Value) -> Result<TokenResp, String> {
    if let Some(err) = v.get("errorText").and_then(Value::as_str)
        && !err.trim().is_empty()
    {
        return Err(format!("NinjaTrader refused login: {}", clip(err)));
    }
    let access = v
        .get("accessToken")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| unread("token response", "accessToken", v))?;
    let exp_raw = v
        .get("expirationTime")
        .and_then(Value::as_str)
        .ok_or_else(|| unread("token response", "expirationTime", v))?;
    let expires_at = DateTime::parse_from_rfc3339(exp_raw)
        .map_err(|_| unread("token response", "expirationTime RFC3339", v))?
        .with_timezone(&Utc);
    let md_access_token = v
        .get("mdAccessToken")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| Zeroizing::new(s.to_string()));
    Ok(TokenResp {
        access_token: Zeroizing::new(access.to_string()),
        md_access_token,
        expires_at,
        user_id: int(v, "userId"),
        user_status: text(v, "userStatus").map(|s| clip(&s)),
    })
}

pub(crate) fn accounts(v: &Value) -> Result<Vec<Account>, String> {
    let arr = v
        .as_array()
        .ok_or_else(|| unread("account list", "array", v))?;
    arr.iter()
        .map(|item| {
            let id = int(item, "id").ok_or_else(|| unread("account", "id", item))?;
            let name = text(item, "name").ok_or_else(|| unread("account", "name", item))?;
            Ok(Account {
                id,
                name: clip(&name),
                account_type: text(item, "accountType")
                    .map(|s| clip(&s))
                    .unwrap_or_default(),
                active: flag(item, "active").unwrap_or(true),
                margin_account_type: text(item, "marginAccountType").map(|s| clip(&s)),
            })
        })
        .collect()
}

pub(crate) fn cash_balance(v: &Value) -> Result<CashBalance, String> {
    if !v.is_object() {
        return Err(unread("cash balance", "object", v));
    }
    Ok(CashBalance {
        account_id: int(v, "accountId"),
        total_cash_value: text(v, "totalCashValue").or_else(|| text(v, "amount")),
        net_liq: text(v, "netLiq"),
        open_pnl: text(v, "openPnL"),
        realized_pnl: text(v, "realizedPnL"),
        initial_margin: text(v, "initialMargin"),
        maintenance_margin: text(v, "maintenanceMargin"),
        week_realized_pnl: text(v, "weekRealizedPnL"),
    })
}

pub(crate) fn contract(v: &Value) -> Result<Contract, String> {
    let id = int(v, "id").ok_or_else(|| unread("contract", "id", v))?;
    let name = text(v, "name").ok_or_else(|| unread("contract", "name", v))?;
    Ok(Contract {
        id,
        name: clip(&name),
        contract_maturity_id: int(v, "contractMaturityId"),
        product_id: int(v, "productId"),
        status: text(v, "status").map(|s| clip(&s)),
        provider_tick_size: text(v, "providerTickSize"),
    })
}

pub(crate) fn contracts(v: &Value) -> Result<Vec<Contract>, String> {
    let arr = v
        .as_array()
        .ok_or_else(|| unread("contract list", "array", v))?;
    arr.iter().map(contract).collect()
}

pub(crate) fn product(v: &Value) -> Result<Product, String> {
    let id = int(v, "id").ok_or_else(|| unread("product", "id", v))?;
    let name = text(v, "name").ok_or_else(|| unread("product", "name", v))?;
    Ok(Product {
        id,
        name: clip(&name),
        description: text(v, "description").map(|s| clip(&s)),
        exchange_id: int(v, "exchangeId"),
        product_type: text(v, "productType").map(|s| clip(&s)),
        tick_size: text(v, "tickSize"),
        value_per_point: text(v, "valuePerPoint"),
        status: text(v, "status").map(|s| clip(&s)),
    })
}

pub(crate) fn positions(v: &Value) -> Result<Vec<Position>, String> {
    let arr = v
        .as_array()
        .ok_or_else(|| unread("position list", "array", v))?;
    arr.iter()
        .map(|item| {
            let id = int(item, "id").ok_or_else(|| unread("position", "id", item))?;
            let account_id =
                int(item, "accountId").ok_or_else(|| unread("position", "accountId", item))?;
            let contract_id =
                int(item, "contractId").ok_or_else(|| unread("position", "contractId", item))?;
            let net_pos = int(item, "netPos").unwrap_or(0);
            Ok(Position {
                id,
                account_id,
                contract_id,
                net_pos,
                net_price: text(item, "netPrice"),
                bought: int(item, "bought").unwrap_or(0),
                sold: int(item, "sold").unwrap_or(0),
            })
        })
        .collect()
}

pub(crate) fn order(v: &Value) -> Result<Order, String> {
    let id = int(v, "id").ok_or_else(|| unread("order", "id", v))?;
    let account_id = int(v, "accountId").ok_or_else(|| unread("order", "accountId", v))?;
    let side_raw = text(v, "action").ok_or_else(|| unread("order", "action", v))?;
    let side = Side::read(&side_raw).ok_or_else(|| unread("order", "action Buy/Sell", v))?;
    let status_raw = text(v, "ordStatus").ok_or_else(|| unread("order", "ordStatus", v))?;
    Ok(Order {
        id,
        account_id,
        contract_id: int(v, "contractId"),
        cl_ord_id: text(v, "clOrdId").map(|s| clip(&s)),
        side,
        status: OrderStatus::read(&status_raw),
        order_qty: int(v, "orderQty"),
        order_type: text(v, "ordType").or_else(|| text(v, "orderType")),
        price: text(v, "price"),
        stop_price: text(v, "stopPrice"),
        time_in_force: text(v, "timeInForce"),
    })
}

pub(crate) fn orders(v: &Value) -> Result<Vec<Order>, String> {
    let arr = v
        .as_array()
        .ok_or_else(|| unread("order list", "array", v))?;
    arr.iter().map(order).collect()
}

pub(crate) fn fills(v: &Value) -> Result<Vec<Fill>, String> {
    let arr = v
        .as_array()
        .ok_or_else(|| unread("fill list", "array", v))?;
    arr.iter()
        .map(|item| {
            let id = int(item, "id").ok_or_else(|| unread("fill", "id", item))?;
            let order_id = int(item, "orderId").ok_or_else(|| unread("fill", "orderId", item))?;
            let qty = int(item, "qty").ok_or_else(|| unread("fill", "qty", item))?;
            let price = text(item, "price").ok_or_else(|| unread("fill", "price", item))?;
            Ok(Fill {
                id,
                order_id,
                contract_id: int(item, "contractId"),
                side: text(item, "action").and_then(|s| Side::read(&s)),
                qty,
                price,
                timestamp: text(item, "timestamp").map(|s| clip(&s)),
            })
        })
        .collect()
}

pub(crate) fn place_answer(v: &Value) -> Result<Option<i64>, String> {
    if let Some(fail) = v.get("failureText").and_then(Value::as_str)
        && !fail.trim().is_empty()
    {
        return Err(clip(fail));
    }
    if let Some(fail) = v.get("failureReason").and_then(Value::as_str)
        && !fail.trim().is_empty()
    {
        return Err(clip(fail));
    }
    if let Some(err) = v.get("errorText").and_then(Value::as_str)
        && !err.trim().is_empty()
    {
        return Err(clip(err));
    }
    Ok(int(v, "orderId").or_else(|| int(v, "id")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn penalty_detects_ticket_and_captcha() {
        let p = penalty(&json!({
            "p-ticket": "abc123",
            "p-time": 45,
            "p-message": "Rate limit exceeded"
        }))
        .unwrap();
        assert_eq!(p.ticket.as_deref(), Some("abc123"));
        assert_eq!(p.wait_secs, 45);
        assert!(!p.captcha);

        let cap = penalty(&json!({
            "p-ticket": "xyz",
            "p-time": 120,
            "p-captcha": true
        }))
        .unwrap();
        assert!(cap.captcha);
        assert_eq!(cap.wait_secs, 120);

        assert!(penalty(&json!({"id": 1, "name": "DEMO1"})).is_none());
    }

    #[test]
    fn token_hides_secrets_in_debug_and_reads_rfc3339() {
        let t = token(&json!({
            "accessToken": "TOK-SECRET-1",
            "mdAccessToken": "MD-SECRET-2",
            "expirationTime": "2026-12-06T16:00:00.000Z",
            "userId": 42,
            "userStatus": "Active"
        }))
        .unwrap();
        let dbg = format!("{t:?}");
        assert!(!dbg.contains("TOK-SECRET-1"), "{dbg}");
        assert!(!dbg.contains("MD-SECRET-2"), "{dbg}");
        assert_eq!(t.user_id, Some(42));
        assert_eq!(t.user_status.as_deref(), Some("Active"));
    }

    #[test]
    fn parses_contracts_products_orders_positions_and_fills() {
        let c = contract(&json!({
            "id": 9001,
            "name": "NESZ6",
            "contractMaturityId": 301,
            "productId": 77,
            "status": "Verified",
            "providerTickSize": 0.25
        }))
        .unwrap();
        assert_eq!(c.name, "NESZ6");
        assert_eq!(c.provider_tick_size.as_deref(), Some("0.25"));

        let prod = product(&json!({
            "id": 77,
            "name": "NES",
            "description": "E-nano S&P 500",
            "productType": "Futures",
            "tickSize": 0.25,
            "valuePerPoint": 0.5
        }))
        .unwrap();
        assert_eq!(prod.name, "NES");
        assert_eq!(prod.value_per_point.as_deref(), Some("0.5"));

        let ord = order(&json!({
            "id": 501,
            "accountId": 10,
            "contractId": 9001,
            "clOrdId": "me-fut-1",
            "action": "Buy",
            "ordStatus": "Working",
            "orderQty": 2,
            "orderType": "Limit",
            "price": 5950.25,
            "timeInForce": "Day"
        }))
        .unwrap();
        assert_eq!(ord.side, Side::Buy);
        assert_eq!(ord.status, OrderStatus::Working);
        assert!(!ord.status.ended());
        assert_eq!(ord.cl_ord_id.as_deref(), Some("me-fut-1"));

        let pos = positions(&json!([{
            "id": 1,
            "accountId": 10,
            "contractId": 9001,
            "netPos": 2,
            "netPrice": 5950.25,
            "bought": 2,
            "sold": 0
        }]))
        .unwrap();
        assert_eq!(pos[0].net_pos, 2);

        let fs = fills(&json!([{
            "id": 88,
            "orderId": 501,
            "contractId": 9001,
            "action": "Buy",
            "qty": 2,
            "price": 5950.25,
            "timestamp": "2026-12-06T14:00:00Z"
        }]))
        .unwrap();
        assert_eq!(fs[0].price, "5950.25");
    }

    #[test]
    fn shape_never_echoes_values() {
        let err = account_err();
        assert!(!err.contains("SECRET-VAL"), "{err}");
        assert!(err.contains("foo:str"), "{err}");
    }

    fn account_err() -> String {
        accounts(&json!([{"foo": "SECRET-VAL"}])).unwrap_err()
    }
}
